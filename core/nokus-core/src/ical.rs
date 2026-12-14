//! Schlanker iCalendar-Leser (RFC 5545) für zwei Quellen:
//! - den WebUntis-Kalender einer Lehrkraft (Termine je Unterrichtsstunde),
//! - die Ferien-ics des Schulministeriums NRW (ganztägige Termine).
//!
//! Bewusst ohne fremde Bibliothek: Es werden nur VEVENT mit DTSTART/DTEND/SUMMARY/LOCATION/DESCRIPTION/UID
//! gebraucht. Wiederholungsregeln (RRULE) werden erkannt und abgelehnt, statt falsch gelesen.

use serde::{Deserialize, Serialize};
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset, Weekday};

/// Beginn oder Ende eines Termins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IcsTime {
    /// Ganztägig (`VALUE=DATE`)
    Date(Date),
    /// Ortszeit Europe/Berlin
    Local(PrimitiveDateTime),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IcsEvent {
    pub uid: String,
    pub summary: String,
    pub location: String,
    /// Beschreibung (WebUntis: Klasse und Lehrkraft, z. B. „10d Abc“)
    pub description: String,
    pub start: IcsTime,
    pub end: IcsTime,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IcsError {
    #[error("Die Datei enthält keinen Kalender (BEGIN:VCALENDAR fehlt).")]
    NotACalendar,
    #[error("Termin ohne Beginn (Zeile {line}).")]
    MissingStart { line: usize },
    #[error("Unlesbares Datum „{value}“ (Zeile {line}).")]
    BadDate { value: String, line: usize },
    #[error("Wiederholende Termine (RRULE) werden noch nicht unterstützt (Zeile {line}).")]
    RecurrenceUnsupported { line: usize },
}

/// Liest alle Termine einer ics-Datei. Zeitangaben werden nach Europe/Berlin umgerechnet.
pub fn parse(text: &str) -> Result<Vec<IcsEvent>, IcsError> {
    let lines = unfold(text);
    if !lines
        .iter()
        .any(|(_, l)| l.eq_ignore_ascii_case("BEGIN:VCALENDAR"))
    {
        return Err(IcsError::NotACalendar);
    }

    let mut events = Vec::new();
    let mut current: Option<Draft> = None;
    for (line_no, line) in &lines {
        let (name, params, value) = split_property(line);
        match (name.as_str(), current.as_mut()) {
            ("BEGIN", _) if value.eq_ignore_ascii_case("VEVENT") => {
                current = Some(Draft {
                    begin_line: *line_no,
                    ..Draft::default()
                })
            }
            ("END", Some(_)) if value.eq_ignore_ascii_case("VEVENT") => {
                let d = current.take().expect("geprüft");
                let start = d
                    .start
                    .ok_or(IcsError::MissingStart { line: d.begin_line })?;
                let end = d.end.unwrap_or(match start {
                    IcsTime::Date(day) => IcsTime::Date(day.next_day().unwrap_or(day)),
                    t => t,
                });
                events.push(IcsEvent {
                    uid: d.uid,
                    summary: d.summary,
                    location: d.location,
                    description: d.description,
                    start,
                    end,
                });
            }
            ("UID", Some(d)) => d.uid = unescape(&value),
            ("SUMMARY", Some(d)) => d.summary = unescape(&value),
            ("LOCATION", Some(d)) => d.location = unescape(&value),
            ("DESCRIPTION", Some(d)) => d.description = unescape(&value),
            ("DTSTART", Some(d)) => d.start = Some(parse_time(&params, &value, *line_no)?),
            ("DTEND", Some(d)) => d.end = Some(parse_time(&params, &value, *line_no)?),
            ("RRULE", Some(_)) => return Err(IcsError::RecurrenceUnsupported { line: *line_no }),
            _ => {}
        }
    }
    Ok(events)
}

#[derive(Default)]
struct Draft {
    begin_line: usize,
    uid: String,
    summary: String,
    location: String,
    description: String,
    start: Option<IcsTime>,
    end: Option<IcsTime>,
}

/// Fortsetzungszeilen (beginnen mit Leerzeichen/Tab) an die vorige Zeile hängen.
fn unfold(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    // Byte-Order-Mark (C-Punkt, zweite Runde: sonst fehlte „BEGIN:VCALENDAR“)
    let text = text.trim_start_matches('\u{feff}');
    for (i, raw) in text.lines().enumerate() {
        let raw = raw.trim_end_matches('\r');
        if let Some(rest) = raw.strip_prefix([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                last.1.push_str(rest);
                continue;
            }
        }
        if !raw.is_empty() {
            out.push((i + 1, raw.to_string()));
        }
    }
    out
}

/// `DTSTART;TZID=Europe/Berlin:20261102T094500` → ("DTSTART", ["TZID=Europe/Berlin"], "20261102T094500")
fn split_property(line: &str) -> (String, Vec<String>, String) {
    let (head, value) = line.split_once(':').unwrap_or((line, ""));
    let mut parts = head.split(';');
    let name = parts.next().unwrap_or("").to_ascii_uppercase();
    let params = parts.map(|p| p.to_ascii_uppercase()).collect();
    (name, params, value.to_string())
}

fn unescape(v: &str) -> String {
    v.replace("\\n", " ")
        .replace("\\N", " ")
        .replace("\\,", ",")
        .replace("\\;", ";")
        .replace("\\\\", "\\")
}

fn parse_time(params: &[String], value: &str, line: usize) -> Result<IcsTime, IcsError> {
    let bad = || IcsError::BadDate {
        value: value.to_string(),
        line,
    };
    // Die Zerlegung unten schneidet Bytes ab; mit Nicht-ASCII-Zeichen (z. B. „２０２６“ oder
    // „2026–11“) träfe ein Schnitt mitten in ein Zeichen und bräche ab. Deshalb vorher ablehnen.
    if !value.is_ascii() {
        return Err(bad());
    }
    let date = |s: &str| -> Option<Date> {
        if s.len() != 8 {
            return None;
        }
        let y: i32 = s[0..4].parse().ok()?;
        let m: u8 = s[4..6].parse().ok()?;
        let d: u8 = s[6..8].parse().ok()?;
        Date::from_calendar_date(y, Month::try_from(m).ok()?, d).ok()
    };

    if params.iter().any(|p| p == "VALUE=DATE") || value.len() == 8 {
        return date(value).map(IcsTime::Date).ok_or_else(bad);
    }
    // 20261102T094500 oder 20261102T084500Z
    let (d, t) = value.split_once('T').ok_or_else(bad)?;
    let day = date(d).ok_or_else(bad)?;
    let utc = t.ends_with('Z');
    let t = t.trim_end_matches('Z');
    if t.len() < 4 {
        return Err(bad());
    }
    let h: u8 = t[0..2].parse().map_err(|_| bad())?;
    let mi: u8 = t[2..4].parse().map_err(|_| bad())?;
    let s: u8 = t.get(4..6).and_then(|x| x.parse().ok()).unwrap_or(0);
    let time = Time::from_hms(h, mi, s).map_err(|_| bad())?;
    let pdt = PrimitiveDateTime::new(day, time);
    // 99991231T233000Z läge nach der Umrechnung im Jahr 10000: Fehler statt Absturz
    // (Sicherheitsprüfung 14.12.2026)
    Ok(IcsTime::Local(if utc {
        checked_utc_to_berlin(pdt).ok_or_else(bad)?
    } else {
        pdt
    }))
}

/// Umrechnung UTC → Europe/Berlin (MEZ/MESZ, EU-Regel: letzter Sonntag im März bzw. Oktober, 01:00 UTC).
/// Am Rand des darstellbaren Bereichs (31.12.9999 ab 23:00 UTC) bleibt die Zeit unverändert;
/// für Werte von außen `checked_utc_to_berlin` nehmen.
pub fn utc_to_berlin(utc: PrimitiveDateTime) -> PrimitiveDateTime {
    checked_utc_to_berlin(utc).unwrap_or(utc)
}

/// Wie `utc_to_berlin`, aber `None`, wenn das Ergebnis nach dem Jahr 9999 läge.
pub fn checked_utc_to_berlin(utc: PrimitiveDateTime) -> Option<PrimitiveDateTime> {
    let year = utc.year();
    let switch = |month: Month| -> PrimitiveDateTime {
        let last = Date::from_calendar_date(year, month, 31).expect("März/Oktober haben 31 Tage");
        let back = (last.weekday().number_days_from_sunday()) as i64;
        let sunday = last - Duration::days(back);
        PrimitiveDateTime::new(sunday, Time::from_hms(1, 0, 0).expect("gültig"))
    };
    let summer = utc >= switch(Month::March) && utc < switch(Month::October);
    let offset = UtcOffset::from_hms(if summer { 2 } else { 1 }, 0, 0).expect("gültig");
    let odt: OffsetDateTime = utc.assume_utc().checked_to_offset(offset)?;
    Some(PrimitiveDateTime::new(odt.date(), odt.time()))
}

/// Heutiges Datum in Deutschland (nicht UTC: zwischen 0 und 2 Uhr wäre das noch der Vortag).
pub fn today_berlin() -> Date {
    let now = OffsetDateTime::now_utc();
    utc_to_berlin(PrimitiveDateTime::new(now.date(), now.time())).date()
}

/// Wochentag eines lokalen Termins.
pub fn weekday_of(t: &IcsTime) -> Weekday {
    match t {
        IcsTime::Date(d) => d.weekday(),
        IcsTime::Local(dt) => dt.weekday(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, datetime};

    const WEBUNTIS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:test\r\n\
BEGIN:VEVENT\r\nUID:a1\r\nDTSTART;TZID=Europe/Berlin:20261104T094500\r\n\
DTEND;TZID=Europe/Berlin:20261104T111500\r\nSUMMARY:D 9b\r\nLOCATION:B104\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:a2\r\nDTSTART:20261102T104500Z\r\nDTEND:20261102T121500Z\r\n\
SUMMARY:GE Q2 Z\r\n mit Fortsetzung\r\nLOCATION:C104\\, Geschichtsraum\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn webuntis_termine_mit_zeitzone_und_utc() {
        let ev = parse(WEBUNTIS).unwrap();
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].summary, "D 9b");
        assert_eq!(ev[0].start, IcsTime::Local(datetime!(2026 - 11 - 04 9:45)));
        // 10:45 UTC im November (Winterzeit, UTC+1) = 11:45 Ortszeit
        assert_eq!(ev[1].start, IcsTime::Local(datetime!(2026 - 11 - 02 11:45)));
        // Zeilenfortsetzung und Escapes
        assert_eq!(ev[1].summary, "GE Q2 Zmit Fortsetzung");
        assert_eq!(ev[1].location, "C104, Geschichtsraum");
    }

    #[test]
    fn sommerzeit_wird_beachtet() {
        // 07:55 MESZ = 05:55 UTC (September)
        assert_eq!(
            utc_to_berlin(datetime!(2026 - 09 - 02 5:55)),
            datetime!(2026 - 09 - 02 7:55)
        );
        // Umstellung 2026: Sonntag, 25.10., 01:00 UTC
        assert_eq!(
            utc_to_berlin(datetime!(2026 - 10 - 25 0:59)),
            datetime!(2026 - 10 - 25 2:59)
        );
        assert_eq!(
            utc_to_berlin(datetime!(2026 - 10 - 25 1:00)),
            datetime!(2026 - 10 - 25 2:00)
        );
    }

    #[test]
    fn ganztaegige_ferientermine() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:f1\nSUMMARY:Weihnachtsferien\n\
DTSTART;VALUE=DATE:20261223\nDTEND;VALUE=DATE:20270107\nEND:VEVENT\nEND:VCALENDAR\n";
        let ev = parse(ics).unwrap();
        assert_eq!(ev[0].start, IcsTime::Date(date!(2026 - 12 - 23)));
        assert_eq!(ev[0].end, IcsTime::Date(date!(2027 - 01 - 07)));
    }

    #[test]
    fn fehler_werden_benannt() {
        assert_eq!(parse("kein Kalender"), Err(IcsError::NotACalendar));
        let rrule = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20261102T080000\nRRULE:FREQ=WEEKLY\nEND:VEVENT\nEND:VCALENDAR";
        assert!(matches!(
            parse(rrule),
            Err(IcsError::RecurrenceUnsupported { .. })
        ));
        let bad = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:2026-11-02\nEND:VEVENT\nEND:VCALENDAR";
        assert!(matches!(parse(bad), Err(IcsError::BadDate { .. })));
    }

    #[test]
    fn utc_am_ende_des_jahres_9999_ohne_absturz() {
        // Sicherheitsprüfung 14.12.2026: nach Berliner Zeit läge das im Jahr 10000
        let ics =
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:99991231T233000Z\nEND:VEVENT\nEND:VCALENDAR";
        assert_eq!(
            parse(ics),
            Err(IcsError::BadDate {
                value: "99991231T233000Z".into(),
                line: 3
            })
        );
        assert_eq!(checked_utc_to_berlin(datetime!(9999 - 12 - 31 23:30)), None);
        assert_eq!(
            checked_utc_to_berlin(datetime!(9999 - 12 - 31 22:30)),
            Some(datetime!(9999 - 12 - 31 23:30))
        );
    }

    #[test]
    fn nicht_ascii_und_kurze_werte_ohne_absturz() {
        let ics = |v: &str| {
            format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20261102T080000\nDTEND:{v}\nEND:VEVENT\nEND:VCALENDAR")
        };
        // Mehrbyte-Zeichen genau an den Schnittstellen (Jahr, Monat, Stunde) und kurze Werte
        for v in [
            "2026ä102T080000",
            "２０２６1102",
            "20261102T0ü0000",
            "20261102Tä",
            "20261102T08–",
            "202611ü",
            "2026€1",
            "ü",
            "T",
            "",
            "20261102T",
            "20261102T0",
        ] {
            let err = parse(&ics(v)).unwrap_err();
            assert_eq!(
                err,
                IcsError::BadDate {
                    value: v.to_string(),
                    line: 4
                },
                "Wert {v:?}"
            );
            assert!(err.to_string().contains("(Zeile 4)"), "{err}");
        }
    }
}
