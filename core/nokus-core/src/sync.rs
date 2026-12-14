//! Abgleich mit dem WebUntis-Kalender: Abweichungen zwischen den gespeicherten Stunden und den
//! aktuellen Terminen (Entfall, Raumänderung, Vertretung, Klausuraufsicht).
//!
//! WebUntis vermerkt Entfall nicht, entfallene Stunden fehlen einfach im Kalender. Deshalb wird
//! nichts automatisch geändert: Jede Abweichung ist ein Vorschlag, den die Lehrkraft bestätigt
//! oder ausblendet.

use rusqlite::params;
use serde::Serialize;
use time::{Date, OffsetDateTime, Time};
use uuid::Uuid;

use crate::ical::{IcsEvent, IcsTime};
use crate::import;
use crate::schedule::LessonStatus;
use crate::setup::{record, Lesson};
use crate::store::Store;
use crate::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DeviationKind {
    /// Gespeicherte Stunde steht nicht mehr in WebUntis → entfällt sie?
    Missing,
    /// Als entfallen markierte Stunde steht wieder in WebUntis → findet sie statt?
    Back,
    /// Anderer Raum laut WebUntis
    Room,
    /// Termin in WebUntis ohne gespeicherte Stunde (Vertretung, Verlegung, Klausuraufsicht)
    Extra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Deviation {
    /// Stabiler Schlüssel zum Ausblenden
    pub key: String,
    pub kind: DeviationKind,
    pub date: Date,
    pub start: Time,
    pub end: Time,
    pub lesson_id: Option<Uuid>,
    /// Lerngruppe der gespeicherten Stunde bzw. Vorschlag aus WebUntis
    pub title: String,
    /// Raum laut WebUntis (bei `Room` der neue Raum)
    pub room: String,
    pub detail: String,
}

struct Ev<'a> {
    e: &'a IcsEvent,
    date: Date,
    start: Time,
    end: Time,
}

impl Ev<'_> {
    fn minutes(&self) -> i64 {
        (self.end - self.start).whole_minutes()
    }
    /// Unterricht oder längerer Termin ohne Fach (z. B. Klausuraufsicht), keine Pausenaufsicht/Bereitschaft
    fn relevant(&self) -> bool {
        self.minutes() >= 30 && !import::is_duty_title(&self.e.summary)
    }
    fn teaching(&self) -> bool {
        self.relevant() && !self.e.summary.trim().is_empty()
    }
    /// Unterrichtstermin, der zu dieser gespeicherten Stunde gehört: gleiche Anfangszeit und
    /// keine erkennbar andere Klasse oder anderes Fach. Eine Vertretung in einer anderen Klasse
    /// zur Zeit einer entfallenen Stunde ist damit nicht „die Stunde findet doch statt“.
    fn belongs_to(&self, l: &Lesson) -> bool {
        self.teaching() && self.start == l.start && same_group(self.e, &l.course_label)
    }
}

/// Passt der Termin zur Lerngruppe? Nur ein klarer Widerspruch (andere Klasse, anderes Fach)
/// trennt; fehlt eine Angabe auf einer Seite, gilt der Termin als passend.
fn same_group(e: &IcsEvent, course_label: &str) -> bool {
    let (class, subject, _) = import::split_title(&e.summary, &e.description);
    let label: Vec<String> = course_label
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .collect();
    let course_classes: Vec<&String> = label.iter().filter(|t| import::is_class(t)).collect();
    let event_classes: Vec<String> = class
        .split('/')
        .filter(|c| !c.is_empty())
        .map(|c| c.to_lowercase())
        .collect();
    if !course_classes.is_empty()
        && !event_classes.is_empty()
        && !event_classes.iter().any(|c| course_classes.contains(&c))
    {
        return false;
    }
    if !subject.is_empty() {
        let code = subject.to_lowercase();
        let name = import::subject_name(&subject).to_lowercase();
        // Steht im Kursnamen ein bekanntes Fach, muss es das des Termins sein.
        let course_subject = label
            .iter()
            .find(|t| import::subject_name(t).to_lowercase() != t.as_str() || is_subject_name(t));
        if let Some(cs) = course_subject {
            let cs_name = import::subject_name(cs).to_lowercase();
            if *cs != code && *cs != name && cs_name != name {
                return false;
            }
        }
    }
    true
}

/// Ausgeschriebener Fachname wie „deutsch“ oder „geschichte“.
fn is_subject_name(t: &str) -> bool {
    [
        "D", "GE", "E", "M", "F", "L", "S", "BI", "CH", "PH", "EK", "PK", "SW", "PL", "PP", "KR",
        "ER", "KU", "MU", "SP", "IF",
    ]
    .iter()
    .any(|c| import::subject_name(c).to_lowercase() == t)
}

/// So viele Tage ab heute werden mit WebUntis verglichen (ein Schuljahr und etwas Rand).
pub const WEBUNTIS_HORIZON_DAYS: i64 = 400;

impl Store {
    /// Vergleicht die Stunden ab `today` bis zum letzten Termin im Kalender (höchstens
    /// [`WEBUNTIS_HORIZON_DAYS`] Tage voraus) mit den Terminen.
    pub fn compare_webuntis(
        &self,
        events: &[IcsEvent],
        today: Date,
    ) -> Result<Vec<Deviation>, CoreError> {
        // Nur bis zu einem Jahr voraus: Ein Termin im Jahr 9999 ließe die Schleife sonst über
        // Millionen Tage laufen, während die Datenbank gesperrt ist (Sicherheitsprüfung
        // 14.12.2026, X-14a45f2000).
        let horizon = today.saturating_add(time::Duration::days(WEBUNTIS_HORIZON_DAYS));
        let evs: Vec<Ev> = events
            .iter()
            .filter_map(|e| match (e.start, e.end) {
                (IcsTime::Local(s), IcsTime::Local(en))
                    if s.date() >= today && s.date() <= horizon =>
                {
                    Some(Ev {
                        e,
                        date: s.date(),
                        start: s.time(),
                        end: en.time(),
                    })
                }
                _ => None,
            })
            .collect();
        let Some(last) = evs.iter().map(|e| e.date).max() else {
            return Ok(Vec::new());
        };
        let mut by_day: std::collections::HashMap<Date, Vec<&Ev>> =
            std::collections::HashMap::new();
        for e in &evs {
            by_day.entry(e.date).or_default().push(e);
        }
        let dismissed = self.dismissed_keys()?;
        let mut out = Vec::new();

        let mut day = today;
        while day <= last {
            let lessons: Vec<Lesson> = self.lessons_on(day)?;
            let todays: Vec<&Ev> = by_day.get(&day).cloned().unwrap_or_default();

            for l in &lessons {
                let matched = todays.iter().find(|e| e.belongs_to(l));
                let cancelled = l.status == LessonStatus::Cancelled;
                let base = |kind, key: String, room: String, detail: &str| Deviation {
                    key,
                    kind,
                    date: day,
                    start: l.start,
                    end: l.end,
                    lesson_id: Some(l.id),
                    title: l.course_label.clone(),
                    room,
                    detail: detail.to_string(),
                };
                match (matched, cancelled) {
                    (Some(_), true) => out.push(base(
                        DeviationKind::Back,
                        format!("back:{}", l.id),
                        l.room.clone(),
                        "Als entfallen markiert, steht aber wieder in WebUntis.",
                    )),
                    (None, false) => out.push(base(
                        DeviationKind::Missing,
                        format!("missing:{}", l.id),
                        l.room.clone(),
                        "Steht nicht mehr in WebUntis – entfällt die Stunde oder ist sie verlegt?",
                    )),
                    (Some(e), false) => {
                        let room = e.e.location.trim();
                        if !room.is_empty() && room != l.room {
                            out.push(base(
                                DeviationKind::Room,
                                format!("room:{}:{room}", l.id),
                                room.to_string(),
                                &format!("Raum laut WebUntis: {room} (gespeichert: {})", l.room),
                            ));
                        }
                    }
                    (None, true) => {}
                }
            }

            for e in todays.iter().filter(|e| e.relevant()) {
                // Unterrichtstermin zur Zeit einer gespeicherten Stunde = diese Stunde.
                // Termine ohne Fach (z. B. Klausuraufsicht) werden immer gemeldet, auch parallel.
                if lessons.iter().any(|l| e.belongs_to(l)) {
                    continue;
                }
                let summary = e.e.summary.trim();
                // Andere Lerngruppe zur Zeit einer eigenen Stunde: fast immer eine Vertretung.
                let instead = lessons.iter().find(|l| l.start == e.start);
                let (title, detail) = if summary.is_empty() {
                    (
                        "Termin ohne Fach".to_string(),
                        "Zusätzlicher Termin, z. B. Klausuraufsicht.".to_string(),
                    )
                } else if let Some(l) = instead {
                    let state = if l.status == LessonStatus::Cancelled {
                        "entfällt"
                    } else {
                        "steht noch im Plan"
                    };
                    (
                        import::label_for(summary, &e.e.description),
                        format!("Vertretung zur Zeit von {} ({state}).", l.course_label),
                    )
                } else {
                    (
                        import::label_for(summary, &e.e.description),
                        "Zusätzlicher Termin: Vertretung, Verlegung oder Sondertermin.".to_string(),
                    )
                };
                out.push(Deviation {
                    key: format!(
                        "extra:{}T{}:{summary}:{}",
                        e.date,
                        e.start,
                        e.e.location.trim()
                    ),
                    kind: DeviationKind::Extra,
                    date: e.date,
                    start: e.start,
                    end: e.end,
                    lesson_id: None,
                    title,
                    room: e.e.location.trim().to_string(),
                    detail,
                });
            }
            day = match day.next_day() {
                Some(d) => d,
                None => break,
            };
        }
        out.retain(|d| !dismissed.contains(&d.key));
        out.sort_by_key(|d| (d.date, d.start));
        Ok(out)
    }

    fn dismissed_keys(&self) -> Result<Vec<String>, CoreError> {
        let mut st = self.conn().prepare("SELECT key FROM sync_dismissed")?;
        let keys = st
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(keys)
    }

    /// Blendet eine Abweichung dauerhaft aus.
    pub fn dismiss_deviation(&mut self, key: &str) -> Result<(), CoreError> {
        self.conn().execute(
            "INSERT OR IGNORE INTO sync_dismissed(key, dismissed_at) VALUES (?1, ?2)",
            params![key, OffsetDateTime::now_utc().to_string()],
        )?;
        Ok(())
    }

    /// Ändert den Raum einer einzelnen Stunde.
    pub fn set_lesson_room(&mut self, lesson: Uuid, room: &str) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE lesson SET room = ?2, manually_changed = 1 WHERE id = ?1",
            params![lesson.to_string(), room],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Stunde nicht gefunden.".into()));
        }
        record(&tx, &device, "lesson_room", &lesson, Some(&room))?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::ical;
    use crate::schedule::Slot;
    use time::macros::{date, time};
    use time::Weekday;

    fn ev(summary: &str, desc: &str, room: &str, day: &str, from: &str, to: &str) -> String {
        format!(
            "BEGIN:VEVENT\nUID:{summary}{day}{from}\nSUMMARY:{summary}\nLOCATION:{room}\n\
DESCRIPTION:{desc}\nDTSTART;TZID=Europe/Vienna:{day}T{from}00\n\
DTEND;TZID=Europe/Vienna:{day}T{to}00\nEND:VEVENT\n"
        )
    }

    #[test]
    fn abweichungen_erkennen_und_ausblenden() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[5; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let c = s.create_course(y.id, "6e Geschichte", "", "", "").unwrap();
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c.id,
            weekday: Weekday::Thursday,
            start: time!(9:45),
            end: time!(11:15),
            periods: vec![3, 4],
            pattern: WeekPattern::All,
            room: "B045".into(),
        };
        s.save_timetable(y.id, date!(2026 - 11 - 23), &[slot], "test")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 23)).unwrap();

        // 26.11. normal, 03.12. fehlt (Entfall), 10.12. anderer Raum, dazu eine Vertretung
        // und ein Termin ohne Fach (Klausuraufsicht); Pausenaufsicht und V-Ber zählen nicht.
        let mut t = String::from("BEGIN:VCALENDAR\n");
        t += &ev("GE", "6e Abc", "B045", "20261126", "0945", "1115");
        t += &ev("GE", "6e Abc", "C101", "20261210", "0945", "1115");
        t += &ev("PH G1", "Q2 Abc", "C004", "20261204", "1135", "1305");
        t += "BEGIN:VEVENT\nUID:k\nLOCATION:C008\nDESCRIPTION:Q1 Abc\n\
DTSTART;TZID=Europe/Vienna:20261211T113500\nDTEND;TZID=Europe/Vienna:20261211T130500\nEND:VEVENT\n";
        t += "BEGIN:VEVENT\nUID:p\nLOCATION:Hof B\nDESCRIPTION:Abc\n\
DTSTART;TZID=Europe/Vienna:20261211T092500\nDTEND;TZID=Europe/Vienna:20261211T094500\nEND:VEVENT\n";
        t += &ev("V-Ber", "Abc", "", "20261208", "0755", "0925");
        t += "END:VCALENDAR\n";
        let events = ical::parse(&t).unwrap();

        let d = s.compare_webuntis(&events, date!(2026 - 11 - 23)).unwrap();
        let kinds: Vec<_> = d.iter().map(|x| (x.date, x.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                (date!(2026 - 12 - 03), DeviationKind::Missing),
                (date!(2026 - 12 - 04), DeviationKind::Extra),
                (date!(2026 - 12 - 10), DeviationKind::Room),
                (date!(2026 - 12 - 11), DeviationKind::Extra),
            ]
        );
        assert_eq!(d[1].title, "Q2 Physik G1");
        assert_eq!(d[3].title, "Termin ohne Fach");
        assert_eq!(d[2].room, "C101");

        // Entfall bestätigen → Stunde entfällt, keine Abweichung mehr
        let missing = d[0].lesson_id.unwrap();
        s.set_lesson_status(missing, LessonStatus::Cancelled, Some("laut WebUntis"))
            .unwrap();
        // Raum übernehmen, Vertretung ausblenden
        s.set_lesson_room(d[2].lesson_id.unwrap(), "C101").unwrap();
        s.dismiss_deviation(&d[1].key).unwrap();
        let d2 = s.compare_webuntis(&events, date!(2026 - 11 - 23)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(d2[0].kind, DeviationKind::Extra);

        // Entfallene Stunde taucht wieder auf → „findet statt?“
        let mut t2 = t.replace("END:VCALENDAR\n", "");
        t2 += &ev("GE", "6e Abc", "B045", "20261203", "0945", "1115");
        t2 += "END:VCALENDAR\n";
        let d3 = s
            .compare_webuntis(&ical::parse(&t2).unwrap(), date!(2026 - 11 - 23))
            .unwrap();
        assert!(d3.iter().any(|x| x.kind == DeviationKind::Back));
    }

    #[test]
    fn termine_weit_in_der_zukunft_werden_nicht_durchlaufen() {
        // Sicherheitsprüfung 14.12.2026 (X-14a45f2000)
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db"), &[5; 32]).unwrap();
        let mut t = String::from("BEGIN:VCALENDAR\n");
        t += &ev("PH G1", "Q2 Abc", "C004", "20261204", "1135", "1305");
        t += &ev("PH G1", "Q2 Abc", "C004", "99991231", "1135", "1305");
        t += "END:VCALENDAR\n";
        let events = ical::parse(&t).unwrap();
        let started = std::time::Instant::now();
        let d = s.compare_webuntis(&events, date!(2026 - 11 - 23)).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].date, date!(2026 - 12 - 04));
    }

    #[test]
    fn vertretung_in_entfallener_stunde_ist_keine_rueckkehr() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[5; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let c = s
            .create_course(y.id, "Q2 Geschichte Z2", "", "", "")
            .unwrap();
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c.id,
            weekday: Weekday::Monday,
            start: time!(9:45),
            end: time!(11:15),
            periods: vec![3, 4],
            pattern: WeekPattern::All,
            room: "C104".into(),
        };
        s.save_timetable(y.id, date!(2026 - 12 - 14), &[slot], "test")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 12 - 14)).unwrap();
        let lesson = s.lessons_on(date!(2026 - 12 - 14)).unwrap()[0].id;
        s.set_lesson_status(lesson, LessonStatus::Cancelled, Some("laut WebUntis"))
            .unwrap();

        // Zur selben Zeit eine Vertretung in der 6d, anderer Raum
        let mut t = String::from("BEGIN:VCALENDAR\n");
        t += &ev("D", "6d Abc", "A110", "20261214", "0945", "1030");
        t += "END:VCALENDAR\n";
        let d = s
            .compare_webuntis(&ical::parse(&t).unwrap(), date!(2026 - 12 - 14))
            .unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].kind, DeviationKind::Extra);
        assert_eq!(d[0].title, "6d Deutsch");
        assert_eq!(d[0].room, "A110");
        assert!(d[0].detail.contains("Q2 Geschichte Z2 (entfällt)"));

        // Die eigene Stunde selbst steht wieder drin → weiterhin „findet statt?“
        let mut t2 = String::from("BEGIN:VCALENDAR\n");
        t2 += &ev("GE Z2", "Q2 Abc", "C104", "20261214", "0945", "1115");
        t2 += "END:VCALENDAR\n";
        let d2 = s
            .compare_webuntis(&ical::parse(&t2).unwrap(), date!(2026 - 12 - 14))
            .unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(d2[0].kind, DeviationKind::Back);
    }
}

#[cfg(test)]
mod real {
    use super::*;
    use crate::calendar::BellSchedule;
    use crate::ical;
    use crate::schedule::Slot;
    use time::macros::date;

    /// Lokal: `NOKUS_ICS_REAL=pfad cargo test -- --ignored echter_abgleich --nocapture`
    #[test]
    #[ignore]
    fn echter_abgleich() {
        let text = std::fs::read_to_string(std::env::var("NOKUS_ICS_REAL").unwrap()).unwrap();
        let events = ical::parse(&text).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[5; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let from = date!(2026 - 11 - 23);
        let mut slots = Vec::new();
        let mut courses: Vec<(String, Uuid)> = Vec::new();
        for c in import::slots_from_ics(&events, &BellSchedule::asgsg(), from) {
            if c.skip_reason.is_some() {
                continue;
            }
            let id = match courses.iter().find(|(l, _)| *l == c.course_label) {
                Some((_, id)) => *id,
                None => {
                    let id = s
                        .create_course(y.id, &c.course_label, "", "", "")
                        .unwrap()
                        .id;
                    courses.push((c.course_label.clone(), id));
                    id
                }
            };
            slots.push(Slot {
                id: Uuid::now_v7(),
                course_id: id,
                weekday: c.weekday,
                start: c.start,
                end: c.end,
                periods: c.periods,
                pattern: c.pattern,
                room: c.location,
            });
        }
        s.save_timetable(y.id, from, &slots, "test").unwrap();
        s.apply_schedule(&y, from).unwrap();
        for d in s.compare_webuntis(&events, from).unwrap() {
            println!(
                "{} {} {:?} {} {} – {}",
                d.date, d.start, d.kind, d.title, d.room, d.detail
            );
        }
    }
}
