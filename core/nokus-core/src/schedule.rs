//! Stundengenerator: erzeugt aus Stundenplan-Versionen, Wochenmuster und Kalender
//! die Unterrichtsstunden eines Zeitraums – und gleicht einen neuen Plan mit
//! vorhandenen Stunden ab, ohne Eingaben der Lehrkraft zu verlieren.
//!
//! Regeln (Datenmodell, Abschnitt 2 und 4):
//! - An schulfreien Tagen (Ferien, Feiertage, bewegliche und pädagogische Tage) entsteht keine Stunde.
//! - An Tagen mit einem Ereignis für die Lerngruppe (Fahrt, Praktikum) entsteht die Stunde
//!   als „entfällt“ mit Grund – so bleibt sichtbar, was ausfiel.
//! - Ein neuer Plan gilt ab seinem Datum. Davor bleibt alles, wie es ist.
//! - Manuell geänderte Stunden und Stunden mit Einträgen werden nie automatisch gelöscht.

use serde::{Deserialize, Serialize};
use time::{Date, Time, Weekday};
use uuid::Uuid;

use crate::calendar::{day_status, CalendarException, DayStatus, WeekPattern};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub id: Uuid,
    pub course_id: Uuid,
    pub weekday: Weekday,
    pub start: Time,
    pub end: Time,
    pub periods: Vec<u8>,
    pub pattern: WeekPattern,
    pub room: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimetableVersion {
    pub id: Uuid,
    pub valid_from: Date,
    pub slots: Vec<Slot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LessonStatus {
    Planned,
    Held,
    Cancelled,
    Moved,
    Special,
}

/// Eine vom Generator vorgeschlagene Stunde.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedLesson {
    pub course_id: Uuid,
    pub date: Date,
    pub start: Time,
    pub end: Time,
    pub periods: Vec<u8>,
    pub slot_id: Uuid,
    pub room: String,
    pub status: LessonStatus,
    /// Grund bei „entfällt“ (z. B. „Klassenfahrt“)
    pub status_note: Option<String>,
}

impl PlannedLesson {
    /// Schlüssel für den Abgleich alter und neuer Stunden.
    pub fn key(&self) -> (Uuid, Date, Time) {
        (self.course_id, self.date, self.start)
    }
}

/// Gültige Version an einem Tag: die mit dem spätesten `valid_from` ≤ Datum. Bei gleichem
/// `valid_from` gilt die zuletzt eingelesene (Kennung ist UUIDv7, zeitlich geordnet) – auf
/// allen Geräten gleich, auch nach dem Abgleich.
pub fn version_at(versions: &[TimetableVersion], date: Date) -> Option<&TimetableVersion> {
    versions
        .iter()
        .filter(|v| v.valid_from <= date)
        .max_by_key(|v| (v.valid_from, v.id))
}

/// Erzeugt alle Stunden von `from` bis `to` (einschließlich), sortiert nach Datum und Beginn.
pub fn generate(
    versions: &[TimetableVersion],
    exceptions: &[CalendarException],
    from: Date,
    to: Date,
) -> Vec<PlannedLesson> {
    let mut out = Vec::new();
    let mut day = from;
    while day <= to {
        if let Some(v) = version_at(versions, day) {
            for slot in v
                .slots
                .iter()
                .filter(|s| s.weekday == day.weekday() && s.pattern.matches(day))
            {
                let (status, note) = match day_status(day, slot.course_id, exceptions) {
                    DayStatus::School => (LessonStatus::Planned, None),
                    DayStatus::Blocked(e) => (LessonStatus::Cancelled, Some(e.label.clone())),
                    DayStatus::Weekend | DayStatus::Free(_) => continue,
                };
                out.push(PlannedLesson {
                    course_id: slot.course_id,
                    date: day,
                    start: slot.start,
                    end: slot.end,
                    periods: slot.periods.clone(),
                    slot_id: slot.id,
                    room: slot.room.clone(),
                    status,
                    status_note: note,
                });
            }
        }
        match day.next_day() {
            Some(d) => day = d,
            None => break,
        }
    }
    out.sort_by_key(|l| (l.date, l.start, l.course_id));
    out
}

/// Eine bereits gespeicherte Stunde, wie der Abgleich sie braucht.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingLesson {
    pub id: Uuid,
    pub course_id: Uuid,
    pub date: Date,
    pub start: Time,
    /// Von der Lehrkraft verändert (verlegt, Status gesetzt, Thema …)
    pub manually_changed: bool,
    /// Es gibt Einträge (Eindrücke, Fehlzeiten, Markierungen, Leistungen)
    pub has_entries: bool,
}

/// Ergebnis des Abgleichs nach einer Stundenplanänderung ab `from`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reconciliation {
    /// Neu anzulegen
    pub add: Vec<PlannedLesson>,
    /// Bleiben unverändert (alt und neu deckungsgleich)
    pub keep: Vec<Uuid>,
    /// Ohne Einträge und nicht manuell geändert, im neuen Plan nicht mehr vorhanden → löschen
    pub remove: Vec<Uuid>,
    /// Im neuen Plan nicht mehr vorhanden, aber mit Einträgen oder manuell geändert →
    /// bleiben erhalten und werden der Lehrkraft zur Prüfung gezeigt
    pub review: Vec<Uuid>,
    /// Im neuen Plan an anderer Uhrzeit, aber mit Einträgen: Die Einträge wandern in die neue
    /// Stunde derselben Lerngruppe am selben Tag (Index in `add`), die alte Stunde entfällt.
    /// So entstehen nach einem spät eingelesenen Planwechsel keine doppelten Stunden.
    pub moved: Vec<(Uuid, usize)>,
}

/// Gleicht vorhandene Stunden ab `from` mit einem neu erzeugten Plan ab.
/// Stunden vor `from` werden nicht angefasst.
pub fn reconcile(
    existing: &[ExistingLesson],
    planned: &[PlannedLesson],
    from: Date,
) -> Reconciliation {
    let mut r = Reconciliation::default();
    let relevant: Vec<&ExistingLesson> = existing.iter().filter(|e| e.date >= from).collect();
    for p in planned.iter().filter(|p| p.date >= from) {
        if let Some(e) = relevant
            .iter()
            .find(|e| (e.course_id, e.date, e.start) == p.key())
        {
            r.keep.push(e.id);
        } else {
            r.add.push(p.clone());
        }
    }
    for e in relevant {
        if r.keep.contains(&e.id) {
            continue;
        }
        if e.manually_changed {
            r.review.push(e.id);
        } else if e.has_entries {
            // neue Stunde derselben Lerngruppe am selben Tag, die noch frei ist (nächste Uhrzeit)
            let target = r
                .add
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    p.course_id == e.course_id
                        && p.date == e.date
                        && !r.moved.iter().any(|(_, j)| j == i)
                })
                .min_by_key(|(_, p)| (p.start - e.start).abs())
                .map(|(i, _)| i);
            match target {
                Some(i) => r.moved.push((e.id, i)),
                None => r.review.push(e.id),
            }
        } else {
            r.remove.push(e.id);
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::ExceptionKind;
    use time::macros::{date, time};

    struct Fixture {
        d9b: Uuid,
        ge10d: Uuid,
        alt: TimetableVersion,
        neu: TimetableVersion,
        ferien: Vec<CalendarException>,
    }

    fn slot(course: Uuid, wd: Weekday, s: Time, e: Time, p: &[u8], pat: WeekPattern) -> Slot {
        Slot {
            id: Uuid::now_v7(),
            course_id: course,
            weekday: wd,
            start: s,
            end: e,
            periods: p.to_vec(),
            pattern: pat,
            room: "B104".into(),
        }
    }

    fn exc(
        kind: ExceptionKind,
        s: Date,
        e: Date,
        label: &str,
        courses: Vec<Uuid>,
    ) -> CalendarException {
        CalendarException {
            id: Uuid::now_v7(),
            kind,
            start: s,
            end: e,
            label: label.into(),
            course_ids: courses,
        }
    }

    /// Erfundene Pläne nach dem Muster 2026/27: Wechsel am 02.11.
    fn fixture() -> Fixture {
        let d9b = Uuid::now_v7();
        let ge10d = Uuid::now_v7();
        let alt = TimetableVersion {
            id: Uuid::now_v7(),
            valid_from: date!(2026 - 09 - 02),
            slots: vec![
                slot(
                    d9b,
                    Weekday::Friday,
                    time!(9:45),
                    time!(11:15),
                    &[3, 4],
                    WeekPattern::All,
                ),
                slot(
                    ge10d,
                    Weekday::Tuesday,
                    time!(7:55),
                    time!(9:25),
                    &[1, 2],
                    WeekPattern::All,
                ),
            ],
        };
        let neu = TimetableVersion {
            id: Uuid::now_v7(),
            valid_from: date!(2026 - 11 - 02),
            slots: vec![
                slot(
                    d9b,
                    Weekday::Friday,
                    time!(9:45),
                    time!(11:15),
                    &[3, 4],
                    WeekPattern::All,
                ),
                slot(
                    d9b,
                    Weekday::Wednesday,
                    time!(9:45),
                    time!(11:15),
                    &[3, 4],
                    WeekPattern::Even,
                ),
                slot(
                    ge10d,
                    Weekday::Monday,
                    time!(13:50),
                    time!(15:20),
                    &[7, 8],
                    WeekPattern::Odd,
                ),
                slot(
                    ge10d,
                    Weekday::Monday,
                    time!(7:55),
                    time!(9:25),
                    &[1, 2],
                    WeekPattern::Even,
                ),
            ],
        };
        let ferien = vec![
            exc(
                ExceptionKind::Holiday,
                date!(2026 - 12 - 23),
                date!(2027 - 01 - 06),
                "Weihnachtsferien",
                vec![],
            ),
            exc(
                ExceptionKind::MovableDay,
                date!(2027 - 02 - 08),
                date!(2027 - 02 - 08),
                "Rosenmontag",
                vec![],
            ),
        ];
        Fixture {
            d9b,
            ge10d,
            alt,
            neu,
            ferien,
        }
    }

    #[test]
    fn version_wechselt_am_02_11() {
        let f = fixture();
        let v = [f.alt.clone(), f.neu.clone()];
        let vor = generate(&v, &f.ferien, date!(2026 - 10 - 26), date!(2026 - 10 - 30));
        let nach = generate(&v, &f.ferien, date!(2026 - 11 - 02), date!(2026 - 11 - 06));
        // Vorher: 10d dienstags
        assert!(vor
            .iter()
            .any(|l| l.course_id == f.ge10d && l.date.weekday() == Weekday::Tuesday));
        // Nachher: 10d montags (KW 45 ungerade → 7./8.), kein Dienstag mehr
        assert!(nach
            .iter()
            .any(|l| l.course_id == f.ge10d && l.periods == vec![7, 8]));
        assert!(!nach
            .iter()
            .any(|l| l.course_id == f.ge10d && l.date.weekday() == Weekday::Tuesday));
        // KW 45 ungerade: kein Mittwoch für 9b
        assert!(!nach
            .iter()
            .any(|l| l.course_id == f.d9b && l.date.weekday() == Weekday::Wednesday));
    }

    #[test]
    fn gleiches_gilt_ab_die_spaetere_version_gilt() {
        let f = fixture();
        let mut erste = f.alt.clone();
        erste.id = Uuid::now_v7();
        // UUIDv7 ordnet nach Millisekunden; zwei Einlesevorgänge liegen weiter auseinander
        std::thread::sleep(std::time::Duration::from_millis(3));
        let mut zweite = f.neu.clone();
        zweite.valid_from = f.alt.valid_from;
        zweite.id = Uuid::now_v7();
        // Reihenfolge der Liste spielt keine Rolle: es gilt die zuletzt eingelesene
        for v in [
            [erste.clone(), zweite.clone()],
            [zweite.clone(), erste.clone()],
        ] {
            assert_eq!(version_at(&v, f.alt.valid_from).unwrap().id, zweite.id);
        }
    }

    #[test]
    fn kw53_ferien_und_ab_wechsel_danach() {
        let f = fixture();
        let v = [f.neu.clone()];
        let l = generate(&v, &f.ferien, date!(2026 - 12 - 21), date!(2027 - 01 - 15));
        // Mo 21.12. (KW 52 gerade): 10d in 1./2.
        assert!(l
            .iter()
            .any(|x| x.date == date!(2026 - 12 - 21) && x.periods == vec![1, 2]));
        // Ferien 23.12.–06.01.: nichts, auch nicht in KW 53
        assert!(!l
            .iter()
            .any(|x| x.date >= date!(2026 - 12 - 23) && x.date <= date!(2027 - 01 - 06)));
        // Mo 11.01.2027 = KW 02 gerade → 1./2.; KW 01 (ungerade) hatte keinen Montag ohne Ferien
        assert!(l
            .iter()
            .any(|x| x.date == date!(2027 - 01 - 11) && x.periods == vec![1, 2]));
    }

    #[test]
    fn rosenmontag_keine_stunde() {
        let f = fixture();
        let l = generate(
            std::slice::from_ref(&f.neu),
            &f.ferien,
            date!(2027 - 02 - 08),
            date!(2027 - 02 - 08),
        );
        assert!(l.is_empty());
    }

    #[test]
    fn klassenfahrt_ergibt_entfall_mit_grund_nur_fuer_betroffene() {
        let f = fixture();
        let mut ex = f.ferien.clone();
        ex.push(exc(
            ExceptionKind::Event,
            date!(2026 - 11 - 16),
            date!(2026 - 11 - 20),
            "Klassenfahrt",
            vec![f.d9b],
        ));
        let l = generate(
            std::slice::from_ref(&f.neu),
            &ex,
            date!(2026 - 11 - 16),
            date!(2026 - 11 - 20),
        );
        let fr = l
            .iter()
            .find(|x| x.course_id == f.d9b && x.date == date!(2026 - 11 - 20))
            .unwrap();
        assert_eq!(fr.status, LessonStatus::Cancelled);
        assert_eq!(fr.status_note.as_deref(), Some("Klassenfahrt"));
        let mo = l.iter().find(|x| x.course_id == f.ge10d).unwrap();
        assert_eq!(mo.status, LessonStatus::Planned);
    }

    #[test]
    fn abgleich_schuetzt_eintraege_und_manuelle_aenderungen() {
        let f = fixture();
        // Alter Plan wurde bis Ende November erzeugt und teils benutzt
        let alt = generate(
            std::slice::from_ref(&f.alt),
            &f.ferien,
            date!(2026 - 10 - 26),
            date!(2026 - 11 - 13),
        );
        let existing: Vec<ExistingLesson> = alt
            .iter()
            .map(|l| ExistingLesson {
                id: Uuid::now_v7(),
                course_id: l.course_id,
                date: l.date,
                start: l.start,
                manually_changed: l.date == date!(2026 - 11 - 10),
                has_entries: l.date == date!(2026 - 11 - 03),
            })
            .collect();
        let neu = generate(
            &[f.alt.clone(), f.neu.clone()],
            &f.ferien,
            date!(2026 - 10 - 26),
            date!(2026 - 11 - 13),
        );
        let r = reconcile(&existing, &neu, date!(2026 - 11 - 02));

        let id_am = |d: Date| {
            existing
                .iter()
                .find(|e| e.date == d && e.course_id == f.ge10d)
                .unwrap()
                .id
        };
        // Di 03.11. (alter 10d-Termin) hat Einträge → bleibt zur Prüfung
        assert!(r.review.contains(&id_am(date!(2026 - 11 - 03))));
        // Di 10.11. manuell geändert → bleibt zur Prüfung
        assert!(r.review.contains(&id_am(date!(2026 - 11 - 10))));
        // Freitage der 9b sind deckungsgleich → bleiben
        assert!(existing
            .iter()
            .filter(|e| e.course_id == f.d9b && e.date >= date!(2026 - 11 - 02))
            .all(|e| r.keep.contains(&e.id)));
        // Neue Montagstermine der 10d werden angelegt
        assert!(r
            .add
            .iter()
            .any(|l| l.course_id == f.ge10d && l.date == date!(2026 - 11 - 02)));
        // Stunden vor dem 02.11. werden nicht angefasst
        assert!(!r.remove.iter().chain(&r.review).any(|id| existing
            .iter()
            .find(|e| e.id == *id)
            .unwrap()
            .date
            < date!(2026 - 11 - 02)));
    }
}
