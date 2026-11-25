//! Importe für die Einrichtung: Ferien (ics), Stundenplan (WebUntis-ics), Namenslisten (Text).
//!
//! Jeder Import liefert **Vorschläge** mit Hinweisen. Gespeichert wird erst, wenn die Lehrkraft
//! die Vorschau bestätigt hat (UX-Konzept, Abschnitt 8).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{Date, Time, Weekday};
use uuid::Uuid;

use crate::calendar::{
    week_type, BellSchedule, CalendarException, ExceptionKind, WeekPattern, WeekType,
};
use crate::ical::{IcsEvent, IcsTime};

// ---------------------------------------------------------------- Ferien

/// Ganztägige Termine (Ferien-ics des Ministeriums) → Ferien-Ausnahmen.
/// DTEND ist in iCalendar ausschließlich; hier wird es zum letzten Ferientag.
pub fn holidays_from_ics(events: &[IcsEvent]) -> Vec<CalendarException> {
    events
        .iter()
        .filter_map(|e| match (e.start, e.end) {
            (IcsTime::Date(start), IcsTime::Date(end_excl)) => {
                let end = end_excl.previous_day().unwrap_or(start).max(start);
                Some(CalendarException {
                    id: Uuid::now_v7(),
                    kind: ExceptionKind::Holiday,
                    start,
                    end,
                    label: e.summary.trim().to_string(),
                    course_ids: vec![],
                })
            }
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------- Stundenplan

/// Ein aus dem Kalender erkannter Stundenplan-Slot – zur Bestätigung in der Vorschau.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotCandidate {
    /// Titel aus WebUntis, z. B. „D 9b“ – wird in der Vorschau einer Lerngruppe zugeordnet
    pub summary: String,
    pub location: String,
    pub weekday: Weekday,
    pub start: Time,
    pub end: Time,
    pub periods: Vec<u8>,
    pub pattern: WeekPattern,
    /// Anzahl gefundener Termine
    pub occurrences: usize,
    pub first: Date,
    pub last: Date,
    /// Hinweise für die Vorschau (z. B. unregelmäßige Termine)
    pub notes: Vec<String>,
}

/// Erkennt aus einzelnen Unterrichtsterminen (WebUntis liefert jede Stunde als eigenen Termin)
/// die wiederkehrenden Slots und ihr Wochenmuster (jede Woche, nur uW, nur gW).
///
/// Termine ab `from` werden berücksichtigt (z. B. Gültigkeitsbeginn eines neuen Plans).
pub fn slots_from_ics(events: &[IcsEvent], bell: &BellSchedule, from: Date) -> Vec<SlotCandidate> {
    type Key = (String, u8, Time, Time);
    let mut groups: BTreeMap<Key, Vec<(Date, String)>> = BTreeMap::new();
    for e in events {
        let (IcsTime::Local(s), IcsTime::Local(en)) = (e.start, e.end) else {
            continue;
        };
        if s.date() < from || s.date() != en.date() {
            continue;
        }
        let key = (
            e.summary.trim().to_string(),
            s.weekday().number_days_from_monday(),
            s.time(),
            en.time(),
        );
        groups
            .entry(key)
            .or_default()
            .push((s.date(), e.location.trim().to_string()));
    }

    let mut out: Vec<SlotCandidate> = groups
        .into_iter()
        .map(|((summary, _, start, end), mut dates)| {
            dates.sort();
            let odd = dates
                .iter()
                .filter(|(d, _)| week_type(*d) == WeekType::Odd)
                .count();
            let even = dates.len() - odd;
            let pattern = match (odd, even) {
                (_, 0) => WeekPattern::Odd,
                (0, _) => WeekPattern::Even,
                _ => WeekPattern::All,
            };
            let mut notes = Vec::new();
            // Nur ein einzelner Termin: Muster unsicher (könnte Vertretung oder Sondertermin sein)
            if dates.len() == 1 {
                notes.push("Nur ein Termin gefunden – Wochenmuster unsicher.".to_string());
            } else if pattern == WeekPattern::All && odd.min(even) * 3 < odd.max(even) {
                notes.push(format!(
                    "Unregelmäßig: {odd} Termine in ungeraden, {even} in geraden Wochen."
                ));
            }
            let mut rooms: Vec<&String> = dates.iter().map(|(_, r)| r).collect();
            rooms.sort();
            rooms.dedup();
            if rooms.len() > 1 {
                notes.push(format!(
                    "Wechselnde Räume: {}",
                    rooms
                        .iter()
                        .map(|r| r.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let location = most_common(dates.iter().map(|(_, r)| r.clone()));
            SlotCandidate {
                weekday: dates[0].0.weekday(),
                periods: bell.periods_for(start, end),
                first: dates[0].0,
                last: dates[dates.len() - 1].0,
                occurrences: dates.len(),
                summary,
                location,
                start,
                end,
                pattern,
                notes,
            }
        })
        .collect();
    out.sort_by_key(|c| {
        (
            c.weekday.number_days_from_monday(),
            c.start,
            c.summary.clone(),
        )
    });
    out
}

fn most_common(items: impl Iterator<Item = String>) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for i in items {
        *counts.entry(i).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(_, c)| *c)
        .map(|(k, _)| k)
        .unwrap_or_default()
}

// ---------------------------------------------------------------- Namenslisten

/// Reihenfolge der Namen in einer eingefügten Liste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameOrder {
    /// „Nachname, Vorname“ oder „Nachname Vorname“
    LastFirst,
    /// „Vorname Nachname“
    FirstLast,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameCandidate {
    pub last_name: String,
    pub first_name: String,
    /// Zeile in der Eingabe (1-basiert)
    pub line: usize,
    pub notes: Vec<String>,
}

/// Liest eine eingefügte Namensliste (aus WebUntis, Excel, Word …).
///
/// - Leere Zeilen, Nummerierungen („1.“, „12)“) und Kopfzeilen („Name“, „Nachname“) werden übersprungen.
/// - Tabulatoren trennen Spalten: Die ersten beiden nicht leeren Spalten gelten als Namen.
/// - Ein Komma bedeutet immer „Nachname, Vorname“.
/// - Ohne Komma entscheidet `order`; bei mehr als zwei Wörtern gibt es einen Hinweis.
pub fn parse_name_list(text: &str, order: NameOrder) -> Vec<NameCandidate> {
    let mut out: Vec<NameCandidate> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || is_header(line) {
            continue;
        }
        let mut notes = Vec::new();
        let (last, first) = if line.contains('\t') {
            let cols: Vec<&str> = line
                .split('\t')
                .map(str::trim)
                .filter(|c| !c.is_empty() && !is_number(c))
                .collect();
            match (order, cols.as_slice()) {
                (_, [a]) => split_words(a, order, &mut notes),
                (NameOrder::LastFirst, [a, b, ..]) => (a.to_string(), b.to_string()),
                (NameOrder::FirstLast, [a, b, ..]) => (b.to_string(), a.to_string()),
                (_, []) => continue,
            }
        } else if let Some((a, b)) = strip_number(line).split_once(',') {
            (a.trim().to_string(), b.trim().to_string())
        } else {
            split_words(strip_number(line), order, &mut notes)
        };
        if last.is_empty() || first.is_empty() {
            notes.push("Vor- oder Nachname fehlt.".into());
        }
        if out
            .iter()
            .any(|c| c.last_name == last && c.first_name == first)
        {
            notes.push("Doppelt in der Liste.".into());
        }
        out.push(NameCandidate {
            last_name: last,
            first_name: first,
            line: i + 1,
            notes,
        });
    }
    out
}

fn is_header(line: &str) -> bool {
    let l = line.to_lowercase();
    matches!(
        l.split(['\t', ',', ' ']).next().unwrap_or(""),
        "name" | "nachname" | "vorname" | "schüler" | "schülerin" | "nr" | "nr."
    )
}

fn is_number(s: &str) -> bool {
    s.trim_end_matches(['.', ')'])
        .chars()
        .all(|c| c.is_ascii_digit())
        && !s.is_empty()
}

fn strip_number(line: &str) -> &str {
    let mut parts = line.splitn(2, char::is_whitespace);
    match (parts.next(), parts.next()) {
        (Some(first), Some(rest)) if is_number(first) => rest.trim(),
        _ => line,
    }
}

fn split_words(s: &str, order: NameOrder, notes: &mut Vec<String>) -> (String, String) {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.len() > 2 {
        notes.push(format!(
            "Mehr als zwei Wörter – bitte prüfen, was Vor- und was Nachname ist: „{s}“"
        ));
    }
    match (order, words.as_slice()) {
        (_, []) => (String::new(), String::new()),
        (_, [one]) => (one.to_string(), String::new()),
        // Nachname zuerst: erstes Wort Nachname, Rest Vorname(n)
        (NameOrder::LastFirst, [last, rest @ ..]) => (last.to_string(), rest.join(" ")),
        // Vorname zuerst: letztes Wort Nachname, davor Vorname(n)
        (NameOrder::FirstLast, [rest @ .., last]) => (last.to_string(), rest.join(" ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical;
    use time::macros::{date, time};

    fn ev(summary: &str, room: &str, day: &str, from: &str, to: &str) -> String {
        format!(
            "BEGIN:VEVENT\nUID:{summary}{day}{from}\nSUMMARY:{summary}\nLOCATION:{room}\n\
DTSTART;TZID=Europe/Berlin:{day}T{from}00\nDTEND;TZID=Europe/Berlin:{day}T{to}00\nEND:VEVENT\n"
        )
    }

    /// Erfundener Ausschnitt nach dem Muster des echten Plans ab 02.11.2026 (KW 45 = ungerade).
    fn plan() -> Vec<IcsEvent> {
        let mut s = String::from("BEGIN:VCALENDAR\n");
        // 9b D: Fr 3./4. jede Woche, Mi 3./4. nur gW
        for d in ["20261106", "20261113", "20261120", "20261127"] {
            s += &ev("D 9b", "B104", d, "0945", "1115");
        }
        for d in ["20261111", "20261125"] {
            s += &ev("D 9b", "B104", d, "0945", "1115");
        }
        // 10d GE: Mo 7./8. nur uW (Sek I 13:50–15:20)
        for d in ["20261102", "20261116", "20261130"] {
            s += &ev("GE 10d", "B204", d, "1350", "1520");
        }
        // Termin vor Gültigkeitsbeginn wird ignoriert
        s += &ev("D 9b", "B104", "20261028", "0945", "1115");
        s += "END:VCALENDAR\n";
        ical::parse(&s).unwrap()
    }

    #[test]
    fn slots_und_wochenmuster_erkennen() {
        let c = slots_from_ics(&plan(), &BellSchedule::asgsg(), date!(2026 - 11 - 02));
        assert_eq!(c.len(), 3);

        let mo = &c[0];
        assert_eq!(
            (mo.summary.as_str(), mo.weekday),
            ("GE 10d", Weekday::Monday)
        );
        assert_eq!(mo.pattern, WeekPattern::Odd);
        assert_eq!(mo.periods, vec![7, 8]);

        let mi = &c[1];
        assert_eq!(mi.weekday, Weekday::Wednesday);
        assert_eq!(mi.pattern, WeekPattern::Even);
        assert_eq!(mi.periods, vec![3, 4]);

        let fr = &c[2];
        assert_eq!(fr.weekday, Weekday::Friday);
        assert_eq!(fr.pattern, WeekPattern::All);
        assert_eq!(fr.occurrences, 4);
        assert_eq!((fr.start, fr.end), (time!(9:45), time!(11:15)));
        assert!(fr.notes.is_empty());
    }

    #[test]
    fn ferien_aus_ics_mit_letztem_ferientag() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:w\nSUMMARY:Weihnachtsferien\n\
DTSTART;VALUE=DATE:20261223\nDTEND;VALUE=DATE:20270107\nEND:VEVENT\nEND:VCALENDAR\n";
        let h = holidays_from_ics(&ical::parse(ics).unwrap());
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].start, date!(2026 - 12 - 23));
        assert_eq!(h[0].end, date!(2027 - 01 - 06));
        assert_eq!(h[0].kind, ExceptionKind::Holiday);
    }

    #[test]
    fn namenslisten_in_verschiedenen_formen() {
        let text = "Name\n1. Muster, Anna\n\n2. Beispiel, Ben Luca\nTest\tClara\n";
        let n = parse_name_list(text, NameOrder::LastFirst);
        assert_eq!(n.len(), 3);
        assert_eq!(
            (n[0].last_name.as_str(), n[0].first_name.as_str()),
            ("Muster", "Anna")
        );
        assert_eq!(n[1].first_name, "Ben Luca");
        assert_eq!(
            (n[2].last_name.as_str(), n[2].first_name.as_str()),
            ("Test", "Clara")
        );
        assert!(n.iter().all(|c| c.notes.is_empty()));
    }

    #[test]
    fn namen_vorname_zuerst_und_hinweise() {
        let n = parse_name_list(
            "Anna Maria Muster\nBen Beispiel\nBen Beispiel\n",
            NameOrder::FirstLast,
        );
        assert_eq!(
            (n[0].last_name.as_str(), n[0].first_name.as_str()),
            ("Muster", "Anna Maria")
        );
        assert_eq!(n[0].notes.len(), 1, "mehr als zwei Wörter → Hinweis");
        assert_eq!(n[2].notes, vec!["Doppelt in der Liste.".to_string()]);
    }
}
