//! Schulkalender NRW ohne Netz: Ferien laut Ferienordnung (ics des Schulministeriums, in der App
//! hinterlegt), gesetzliche Feiertage (Feiertagsgesetz NRW, aus dem Osterdatum berechnet) und
//! Vorschläge für bewegliche Ferientage.

use time::{Date, Duration, Month, Weekday};

use crate::calendar::{CalendarException, ExceptionKind};
use crate::{ical, import};

/// Ferien-ics des Schulministeriums NRW, je Schuljahr (Beginn-Jahr, Datei).
const FERIEN: [(i32, &str); 4] = [
    (2026, include_str!("../data/ferien_nrw_2026-27.ics")),
    (2027, include_str!("../data/ferien_nrw_2027-28.ics")),
    (2028, include_str!("../data/ferien_nrw_2028-29.ics")),
    (2029, include_str!("../data/ferien_nrw_2029-30.ics")),
];

/// Jahr, in dem das Schuljahr beginnt (Schuljahre beginnen im Sommer).
fn school_year_start(start: Date) -> i32 {
    if start.month() as u8 >= 7 {
        start.year()
    } else {
        start.year() - 1
    }
}

/// Ferien, die den Zeitraum berühren. `None`, wenn für dieses Schuljahr keine Datei hinterlegt ist.
pub fn holidays(start: Date, end: Date) -> Option<Vec<CalendarException>> {
    let year = school_year_start(start);
    FERIEN.iter().find(|(y, _)| *y == year)?;
    let mut out = Vec::new();
    for (_, text) in FERIEN {
        let events = ical::parse(text).ok()?;
        out.extend(
            import::holidays_from_ics(&events)
                .into_iter()
                .filter(|h| h.end >= start && h.start <= end)
                .map(|mut h| {
                    h.label = h.label.trim_end_matches(" NRW").to_string();
                    h.id = crate::syncmeta::stable_id(&format!("holiday|{}|{}", h.start, h.end));
                    h
                }),
        );
    }
    // Pfingstferien in NRW: ein Tag, der Dienstag nach Pfingstmontag. In den hinterlegten
    // Dateien für 2027/28 und 2029/30 fehlt er – dann nach dieser Regel ergänzen.
    for y in start.year()..=end.year() {
        let tuesday = easter(y) + Duration::days(51);
        let present = out.iter().any(|h| h.contains(tuesday));
        if tuesday >= start && tuesday <= end && !present {
            out.push(CalendarException {
                id: crate::syncmeta::stable_id(&format!("holiday|{tuesday}|{tuesday}")),
                kind: ExceptionKind::Holiday,
                start: tuesday,
                end: tuesday,
                label: "Pfingstferien".to_string(),
                course_ids: vec![],
            });
        }
    }
    out.sort_by_key(|h| h.start);
    out.dedup_by_key(|h| (h.start, h.end));
    Some(out)
}

/// Ostersonntag (gregorianisch, Algorithmus nach Meeus/Jones/Butcher).
pub fn easter(year: i32) -> Date {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    Date::from_calendar_date(
        year,
        Month::try_from(month as u8).expect("3 oder 4"),
        day as u8,
    )
    .expect("gültiges Osterdatum")
}

fn day(year: i32, month: Month, d: u8) -> Date {
    Date::from_calendar_date(year, month, d).expect("festes Datum")
}

/// Gesetzliche Feiertage in NRW (§ 2 FTG NRW) im Zeitraum.
pub fn public_holidays(start: Date, end: Date) -> Vec<CalendarException> {
    let mut out = Vec::new();
    for year in start.year()..=end.year() {
        let e = easter(year);
        let days = [
            (day(year, Month::January, 1), "Neujahr"),
            (e - Duration::days(2), "Karfreitag"),
            (e + Duration::days(1), "Ostermontag"),
            (day(year, Month::May, 1), "Tag der Arbeit"),
            (e + Duration::days(39), "Christi Himmelfahrt"),
            (e + Duration::days(50), "Pfingstmontag"),
            (e + Duration::days(60), "Fronleichnam"),
            (day(year, Month::October, 3), "Tag der Deutschen Einheit"),
            (day(year, Month::November, 1), "Allerheiligen"),
            (day(year, Month::December, 25), "1. Weihnachtstag"),
            (day(year, Month::December, 26), "2. Weihnachtstag"),
        ];
        out.extend(
            days.into_iter()
                .filter(|(d, _)| *d >= start && *d <= end)
                .map(|(d, label)| CalendarException {
                    id: crate::syncmeta::stable_id(&format!("public_holiday|{d}")),
                    kind: ExceptionKind::PublicHoliday,
                    start: d,
                    end: d,
                    label: label.to_string(),
                    course_ids: vec![],
                }),
        );
    }
    out.sort_by_key(|h| h.start);
    out
}

/// Vorschläge für bewegliche Ferientage, die an fast allen Schulen gelten:
/// Rosenmontag und die Freitage nach Christi Himmelfahrt und Fronleichnam.
/// Tage, die schon schulfrei sind (z. B. in Ferien), entfallen.
pub fn movable_day_suggestions(
    start: Date,
    end: Date,
    existing: &[CalendarException],
) -> Vec<(Date, String)> {
    let mut out = Vec::new();
    for year in start.year()..=end.year() {
        let e = easter(year);
        for (d, label) in [
            (e - Duration::days(48), "Rosenmontag"),
            (e + Duration::days(40), "Freitag nach Christi Himmelfahrt"),
            (e + Duration::days(61), "Freitag nach Fronleichnam"),
        ] {
            let free = existing
                .iter()
                .any(|x| x.kind.is_school_free() && x.course_ids.is_empty() && x.contains(d));
            if d >= start && d <= end && !free && d.weekday() != Weekday::Saturday {
                out.push((d, label.to_string()));
            }
        }
    }
    out.sort_by_key(|(d, _)| *d);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn ostern_bekannte_jahre() {
        assert_eq!(easter(2026), date!(2026 - 04 - 05));
        assert_eq!(easter(2027), date!(2027 - 03 - 28));
        assert_eq!(easter(2028), date!(2028 - 04 - 16));
        assert_eq!(easter(2030), date!(2030 - 04 - 21));
    }

    #[test]
    fn feiertage_2026_27() {
        let f = public_holidays(date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        let days: Vec<_> = f.iter().map(|h| (h.start, h.label.as_str())).collect();
        assert_eq!(days.len(), 11);
        assert!(days.contains(&(date!(2026 - 11 - 01), "Allerheiligen")));
        assert!(days.contains(&(date!(2027 - 05 - 06), "Christi Himmelfahrt")));
        assert!(days.contains(&(date!(2027 - 05 - 27), "Fronleichnam")));
        assert!(days.contains(&(date!(2027 - 03 - 26), "Karfreitag")));
    }

    #[test]
    fn ferien_aus_hinterlegten_dateien() {
        let h = holidays(date!(2026 - 08 - 01), date!(2027 - 07 - 31)).unwrap();
        // Sommer 2026 (ragt hinein), Herbst, Weihnachten, Ostern, Pfingsten, Sommer 2027
        assert_eq!(h.len(), 6);
        let herbst = h.iter().find(|x| x.label == "Herbstferien").unwrap();
        assert_eq!(
            (herbst.start, herbst.end),
            (date!(2026 - 10 - 17), date!(2026 - 10 - 31))
        );
        let pfingsten = h.iter().find(|x| x.label == "Pfingstferien").unwrap();
        assert_eq!(pfingsten.start, date!(2027 - 05 - 18));
        assert!(holidays(date!(2030 - 08 - 01), date!(2031 - 07 - 31)).is_none());

        // 2027/28: Pfingstferien fehlen in der Datei → Dienstag nach Pfingstmontag (06.06.2028)
        let h = holidays(date!(2027 - 08 - 01), date!(2028 - 07 - 31)).unwrap();
        let p: Vec<_> = h.iter().filter(|x| x.label == "Pfingstferien").collect();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].start, date!(2028 - 06 - 06));
    }

    #[test]
    fn bewegliche_tage_vorschlagen() {
        let (s, e) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        let mut free = holidays(s, e).unwrap();
        free.extend(public_holidays(s, e));
        let v = movable_day_suggestions(s, e, &free);
        assert_eq!(
            v,
            vec![
                (date!(2027 - 02 - 08), "Rosenmontag".to_string()),
                (
                    date!(2027 - 05 - 07),
                    "Freitag nach Christi Himmelfahrt".to_string()
                ),
                (
                    date!(2027 - 05 - 28),
                    "Freitag nach Fronleichnam".to_string()
                ),
            ]
        );
    }
}
