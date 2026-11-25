//! Schulkalender: Wochentypen (uW/gW), Ausnahmen (Ferien, Feiertage, bewegliche Tage, Fahrten)
//! und Stundenraster.
//!
//! Siehe 20 Konzept/Datenmodell.md, Abschnitt 2.

use serde::{Deserialize, Serialize};
use time::{Date, Time, Weekday};
use uuid::Uuid;

/// Wochentyp nach Parität der ISO-Kalenderwoche (ASGSG: „uW“ = ungerade, „gW“ = gerade).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeekType {
    Odd,
    Even,
}

/// Wochentyp eines Datums nach ISO-Kalenderwoche.
///
/// 2026 hat 53 Kalenderwochen: KW 53 und KW 01/2027 sind beide ungerade.
/// Am ASGSG fällt KW 53 in die Weihnachtsferien, der Wechsel läuft daher ohne Bruch weiter.
pub fn week_type(date: Date) -> WeekType {
    if date.iso_week().is_multiple_of(2) {
        WeekType::Even
    } else {
        WeekType::Odd
    }
}

/// In welchen Wochen ein Stundenplan-Slot gilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeekPattern {
    All,
    Odd,
    Even,
}

impl WeekPattern {
    pub fn matches(self, date: Date) -> bool {
        match self {
            WeekPattern::All => true,
            WeekPattern::Odd => week_type(date) == WeekType::Odd,
            WeekPattern::Even => week_type(date) == WeekType::Even,
        }
    }
}

/// Art einer Kalenderausnahme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExceptionKind {
    /// Schulferien (aus der ics-Datei des Ministeriums)
    Holiday,
    /// Gesetzlicher Feiertag
    PublicHoliday,
    /// Beweglicher Ferientag der Schule
    MovableDay,
    /// Pädagogischer Tag
    PedagogicalDay,
    /// Ereignis wie Klassenfahrt, Praktikum, Exkursion – betrifft ggf. nur einzelne Lerngruppen
    Event,
}

impl ExceptionKind {
    /// Kein Unterricht für alle (Ferien, Feiertage, bewegliche und pädagogische Tage).
    pub fn is_school_free(self) -> bool {
        !matches!(self, ExceptionKind::Event)
    }
}

/// Ein Zeitraum ohne regulären Unterricht. `end` ist einschließlich.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarException {
    pub id: Uuid,
    pub kind: ExceptionKind,
    pub start: Date,
    pub end: Date,
    pub label: String,
    /// Nur für `Event`: betroffene Lerngruppen. Leer = alle.
    pub course_ids: Vec<Uuid>,
}

impl CalendarException {
    pub fn contains(&self, date: Date) -> bool {
        self.start <= date && date <= self.end
    }

    fn affects(&self, course: Uuid) -> bool {
        self.course_ids.is_empty() || self.course_ids.contains(&course)
    }
}

/// Wie ein Tag für eine Lerngruppe aussieht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayStatus<'a> {
    /// Normaler Schultag
    School,
    /// Wochenende
    Weekend,
    /// Schulfrei für alle (Ferien, Feiertag, beweglicher oder pädagogischer Tag)
    Free(&'a CalendarException),
    /// Schultag, aber die Lerngruppe ist durch ein Ereignis gebunden (Fahrt, Praktikum)
    Blocked(&'a CalendarException),
}

/// Status eines Tages für eine Lerngruppe. Schulfreie Ausnahmen haben Vorrang vor Ereignissen.
pub fn day_status(date: Date, course: Uuid, exceptions: &[CalendarException]) -> DayStatus<'_> {
    if matches!(date.weekday(), Weekday::Saturday | Weekday::Sunday) {
        return DayStatus::Weekend;
    }
    if let Some(e) = exceptions
        .iter()
        .find(|e| e.kind.is_school_free() && e.contains(date))
    {
        return DayStatus::Free(e);
    }
    if let Some(e) = exceptions
        .iter()
        .find(|e| !e.kind.is_school_free() && e.contains(date) && e.affects(course))
    {
        return DayStatus::Blocked(e);
    }
    DayStatus::School
}

/// Eine Einzelstunde im Stundenraster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BellPeriod {
    pub number: u8,
    pub start: Time,
    pub end: Time,
}

/// Stundenraster der Schule (Einzelstunden). Doppelstunden ergeben sich aus der Überlappung.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BellSchedule {
    pub periods: Vec<BellPeriod>,
}

impl BellSchedule {
    /// Alle Einzelstunden, die sich mit dem Zeitraum überschneiden – z. B. 13:50–15:20 → [7, 8].
    pub fn periods_for(&self, start: Time, end: Time) -> Vec<u8> {
        self.periods
            .iter()
            .filter(|p| p.start < end && start < p.end)
            .map(|p| p.number)
            .collect()
    }

    /// Stundenraster des ASGSG (Stand Stundenplan 2026/27). Dient als Vorlage in der Einrichtung.
    pub fn asgsg() -> Self {
        use time::macros::time;
        let p = |number, start, end| BellPeriod { number, start, end };
        BellSchedule {
            periods: vec![
                p(1, time!(7:55), time!(8:40)),
                p(2, time!(8:40), time!(9:25)),
                p(3, time!(9:45), time!(10:30)),
                p(4, time!(10:30), time!(11:15)),
                p(5, time!(11:35), time!(12:20)),
                p(6, time!(12:20), time!(13:05)),
                p(7, time!(13:30), time!(14:15)),
                p(8, time!(14:15), time!(15:20)),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, time};

    fn exc(kind: ExceptionKind, start: Date, end: Date, courses: Vec<Uuid>) -> CalendarException {
        CalendarException {
            id: Uuid::now_v7(),
            kind,
            start,
            end,
            label: "Test".into(),
            course_ids: courses,
        }
    }

    #[test]
    fn wochentyp_nach_iso_kalenderwoche() {
        // Erste Schulwoche 2026/27: KW 36 = gerade
        assert_eq!(week_type(date!(2026 - 09 - 02)), WeekType::Even);
        // Neuer Plan ab 02.11.2026: KW 45 = ungerade
        assert_eq!(week_type(date!(2026 - 11 - 02)), WeekType::Odd);
        // KW 53 (28.12.2026) und KW 01/2027 (04.01.2027) sind beide ungerade
        assert_eq!(date!(2026 - 12 - 28).iso_week(), 53);
        assert_eq!(week_type(date!(2026 - 12 - 28)), WeekType::Odd);
        assert_eq!(week_type(date!(2027 - 01 - 04)), WeekType::Odd);
    }

    #[test]
    fn ferien_haben_vorrang_vor_ereignissen() {
        let kurs = Uuid::now_v7();
        let ex = vec![
            exc(
                ExceptionKind::Event,
                date!(2026 - 12 - 21),
                date!(2026 - 12 - 23),
                vec![kurs],
            ),
            exc(
                ExceptionKind::Holiday,
                date!(2026 - 12 - 23),
                date!(2027 - 01 - 06),
                vec![],
            ),
        ];
        assert!(matches!(
            day_status(date!(2026 - 12 - 22), kurs, &ex),
            DayStatus::Blocked(_)
        ));
        assert!(matches!(
            day_status(date!(2026 - 12 - 23), kurs, &ex),
            DayStatus::Free(_)
        ));
        // Andere Lerngruppe ist vom Ereignis nicht betroffen
        assert_eq!(
            day_status(date!(2026 - 12 - 22), Uuid::now_v7(), &ex),
            DayStatus::School
        );
        // Wochenende
        assert_eq!(
            day_status(date!(2026 - 11 - 28), kurs, &ex),
            DayStatus::Weekend
        );
    }

    #[test]
    fn rosenmontag_ist_schulfrei() {
        let ex = vec![exc(
            ExceptionKind::MovableDay,
            date!(2027 - 02 - 08),
            date!(2027 - 02 - 08),
            vec![],
        )];
        assert!(matches!(
            day_status(date!(2027 - 02 - 08), Uuid::now_v7(), &ex),
            DayStatus::Free(_)
        ));
    }

    #[test]
    fn stundenraster_doppelstunden_und_sek1_nachmittag() {
        let b = BellSchedule::asgsg();
        assert_eq!(b.periods_for(time!(9:45), time!(11:15)), vec![3, 4]);
        // Sek II nachmittags 13:30–15:00, Sek I 13:50–15:20: beides 7./8.
        assert_eq!(b.periods_for(time!(13:30), time!(15:00)), vec![7, 8]);
        assert_eq!(b.periods_for(time!(13:50), time!(15:20)), vec![7, 8]);
        // Pause allein ergibt keine Stunde
        assert!(b.periods_for(time!(9:25), time!(9:45)).is_empty());
    }
}
