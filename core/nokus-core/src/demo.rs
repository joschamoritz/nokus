//! Testdatensatz für den Probelauf (v0.1 Umfang, M4): ein vollständig **erfundenes** Schuljahr
//! mit Lerngruppen, Personen, Stundenplan, Eindrücken, Fehlzeiten, Leistungen und Noten.
//! Wird als Sicherungsdatei ausgegeben und am iPad über „Sicherung wiederherstellen“ eingespielt.

use time::macros::{date, time};
use time::{Date, Time, Weekday};
use uuid::Uuid;

use crate::calendar::WeekPattern;
use crate::grades::{NodeKind, Scale, ScoreStatus};
use crate::nrw;
use crate::schedule::{LessonStatus, Slot};
use crate::setup::ImportPerson;
use crate::store::Store;
use crate::CoreError;

/// Einfacher, reproduzierbarer Zufall (immer derselbe Datensatz).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const FIRST: [&str; 24] = [
    "Mila", "Jonas", "Emir", "Lea", "Paul", "Hanna", "Noah", "Lina", "Mark", "Sophie", "Ben",
    "Ella", "Tim", "Zoe", "Finn", "Clara", "Luis", "Amira", "Jakob", "Nele", "Can", "Ida", "Mats",
    "Frieda",
];
const LAST: [&str; 24] = [
    "Ahrens", "Becker", "Celik", "Dorn", "Engel", "Fischer", "Gruber", "Hoffmann", "Iwanow",
    "Jansen", "Krüger", "Lorenz", "Meyer", "Nowak", "Otto", "Peters", "Quast", "Roth", "Simon",
    "Thiel", "Uhl", "Vogel", "Weber", "Yilmaz",
];

/// (Wochentag, Beginn, Ende, Stunden, Muster, Raum)
type DemoSlot = (
    Weekday,
    Time,
    Time,
    &'static [u8],
    WeekPattern,
    &'static str,
);

struct DemoCourse {
    label: &'static str,
    size: usize,
    slots: &'static [DemoSlot],
}

const COURSES: [DemoCourse; 5] = [
    DemoCourse {
        label: "9b Deutsch",
        size: 24,
        slots: &[
            (
                Weekday::Wednesday,
                time!(9:45),
                time!(11:15),
                &[3, 4],
                WeekPattern::Even,
                "B104",
            ),
            (
                Weekday::Friday,
                time!(9:45),
                time!(11:15),
                &[3, 4],
                WeekPattern::All,
                "B104",
            ),
        ],
    },
    DemoCourse {
        label: "8a Geschichte",
        size: 22,
        slots: &[(
            Weekday::Thursday,
            time!(11:35),
            time!(13:05),
            &[5, 6],
            WeekPattern::All,
            "B208",
        )],
    },
    DemoCourse {
        label: "10c Deutsch",
        size: 23,
        slots: &[
            (
                Weekday::Tuesday,
                time!(9:45),
                time!(11:15),
                &[3, 4],
                WeekPattern::Odd,
                "B048",
            ),
            (
                Weekday::Wednesday,
                time!(7:55),
                time!(9:25),
                &[1, 2],
                WeekPattern::All,
                "B047",
            ),
        ],
    },
    DemoCourse {
        label: "Q1 Deutsch G3",
        size: 18,
        slots: &[
            (
                Weekday::Wednesday,
                time!(11:35),
                time!(13:05),
                &[5, 6],
                WeekPattern::All,
                "D315",
            ),
            (
                Weekday::Friday,
                time!(11:35),
                time!(13:05),
                &[5, 6],
                WeekPattern::All,
                "D315",
            ),
        ],
    },
    DemoCourse {
        label: "Q2 Geschichte Z2",
        size: 14,
        slots: &[(
            Weekday::Monday,
            time!(9:45),
            time!(11:15),
            &[3, 4],
            WeekPattern::All,
            "C104",
        )],
    },
];

/// Baut den Testdatensatz in einen leeren Speicher. `today` = Stichtag, bis zu dem es Einträge gibt.
pub fn build(store: &mut Store, today: Date) -> Result<(), CoreError> {
    let mut rng = Rng(20261130);
    let y = store.create_school_year(
        "2026/27",
        date!(2026 - 08 - 01),
        date!(2027 - 07 - 31),
        "NRW",
    )?;
    store.set_periods(
        y.id,
        None,
        [
            (date!(2026 - 08 - 01), date!(2027 - 01 - 31)),
            (date!(2027 - 02 - 01), date!(2027 - 07 - 31)),
        ],
        Some([date!(2026 - 11 - 13), date!(2027 - 04 - 16)]),
    )?;
    if let Some(h) = nrw::holidays(y.start, y.end) {
        store.add_exceptions(y.id, &h, "nrw")?;
    }
    store.add_exceptions(y.id, &nrw::public_holidays(y.start, y.end), "ftg-nrw")?;
    for (day, label) in nrw::movable_day_suggestions(y.start, y.end, &store.exceptions(y.id)?) {
        store.add_exceptions(
            y.id,
            &[crate::calendar::CalendarException {
                id: crate::syncmeta::stable_id(&format!("free_day|{}|{day}", y.id)),
                kind: crate::calendar::ExceptionKind::MovableDay,
                start: day,
                end: day,
                label,
                course_ids: vec![],
            }],
            "demo",
        )?;
    }

    let mut slots = Vec::new();
    let mut courses = Vec::new();
    for (ci, dc) in COURSES.iter().enumerate() {
        let c = store.create_course(y.id, dc.label, "", "", "")?;
        let is_q2 = dc.label.starts_with("Q2");
        let people: Vec<ImportPerson> = (0..dc.size)
            .map(|i| {
                // Q2: dieselben erfundenen Namen und Kennungen wie die Noten42-Testdatei
                let (first, last) = if is_q2 {
                    (FIRST[i], LAST[i])
                } else {
                    (FIRST[(i * 7 + ci * 5) % 24], LAST[(i * 11 + ci * 3) % 24])
                };
                ImportPerson {
                    last_name: last.into(),
                    first_name: first.into(),
                    gender: String::new(),
                    source_ref: if is_q2 {
                        format!("noten42:{}", 500 + i)
                    } else {
                        String::new()
                    },
                }
            })
            .collect();
        store.add_people(c.id, &people, date!(2026 - 09 - 02))?;
        for (wd, s, e, p, pat, room) in dc.slots {
            slots.push(Slot {
                id: Uuid::now_v7(),
                course_id: c.id,
                weekday: *wd,
                start: *s,
                end: *e,
                periods: p.to_vec(),
                pattern: *pat,
                room: (*room).into(),
            });
        }
        courses.push(c);
    }
    store.save_timetable(y.id, date!(2026 - 09 - 02), &slots, "demo")?;
    store.apply_schedule(&y, y.start)?;

    // Eindrücke und Fehlzeiten bis zum Stichtag; jede Person hat eine eigene „Grundtendenz“
    let symbols = ["++", "+", "o", "-", "--"];
    let mut day = date!(2026 - 09 - 02);
    while day < today {
        for l in store.lessons_on(day)? {
            if l.status == LessonStatus::Cancelled {
                continue;
            }
            for (pi, m) in store.members(l.course_id, day)?.iter().enumerate() {
                let r = rng.below(100);
                if r < 4 {
                    store.cycle_attendance(l.id, m.person_id, 0)?;
                    continue;
                }
                if r < 50 {
                    let base = (pi % 4) as i64; // 0 = stark … 3 = schwächer
                    let v = (base + rng.below(3) as i64 - 1).clamp(0, 4) as usize;
                    store.set_impression(l.id, m.person_id, Some(symbols[v]), None)?;
                }
            }
        }
        day = day.next_day().expect("Datum");
    }

    // Leistungen und gesetzte Noten im 1. Halbjahr
    for c in &courses {
        let book = store.gradebook(c.id, 1, 0, today)?;
        let leaves: Vec<_> = book
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Assessments)
            .map(|n| (n.id, n.label.clone()))
            .collect();
        let members = store.members(c.id, today)?;
        let oberstufe = book.scale == Scale::Points;
        for (node, label) in leaves.iter().take(2) {
            let (name, when, scale) = match label.as_str() {
                "Schriftlich" => ("KA 1", date!(2026 - 10 - 09), Scale::GradesTendency),
                "Klausuren" => ("Klausur 1", date!(2026 - 10 - 14), Scale::Points),
                _ if oberstufe => ("Referat", date!(2026 - 11 - 18), Scale::Points),
                _ => ("Abgabe 1", date!(2026 - 11 - 20), Scale::GradesTendency),
            };
            let a = store.add_assessment(*node, name, when, scale)?;
            for (pi, m) in members.iter().enumerate() {
                if pi == 3 {
                    store.set_score(a, m.person_id, "", ScoreStatus::MakeupPending)?;
                    continue;
                }
                let base = (pi % 4) as u64;
                let raw = match scale {
                    Scale::Percent => format!("{}", 92 - base * 12 - rng.below(10)),
                    Scale::Points => format!("{}", 13 - base as i64 * 2 - rng.below(3) as i64),
                    Scale::GradesTendency => ["1-", "2+", "2", "2-", "3+", "3", "3-", "4"]
                        [(base * 2 + rng.below(2)) as usize]
                        .to_string(),
                };
                store.set_score(a, m.person_id, &raw, ScoreStatus::Value)?;
            }
        }
        // Für die ersten Personen schon eine gesetzte Note (zum Vergleich mit dem Vorschlag)
        for m in members.iter().take(3) {
            let v = if oberstufe { "11" } else { "2-" };
            store.set_grade(c.id, 1, m.person_id, Some(v))?;
            if c.label.starts_with("Q2") {
                store.set_part_grade(c.id, 1, "somi_q1", m.person_id, Some("12"))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn testdatensatz_aufbauen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("demo.db"), &[4; 32]).unwrap();
        build(&mut s, date!(2026 - 12 - 01)).unwrap();
        let y = s.school_years().unwrap().remove(0);
        assert_eq!(s.courses(y.id).unwrap().len(), 5);
        // Eine Stunde mit Eindrücken, Feiertag ohne Stunde
        let l = s.lessons_on(date!(2026 - 11 - 27)).unwrap();
        assert!(l.iter().any(|x| x.course_label == "9b Deutsch"));
        assert!(s.lessons_on(date!(2026 - 12 - 25)).unwrap().is_empty());
        let c = s
            .courses(y.id)
            .unwrap()
            .into_iter()
            .find(|c| c.label == "9b Deutsch")
            .unwrap();
        let book = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(book.rows.len(), 24);
        assert!(book.rows.iter().filter(|r| r.proposal.is_some()).count() > 20);
        assert!(book.rows.iter().any(|r| r.set_grade.is_some()));
    }

    /// Schreibt die Sicherungsdatei: `NOKUS_DEMO_OUT=pfad cargo test -- --ignored testdaten_schreiben`
    #[test]
    #[ignore]
    fn testdaten_schreiben() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("demo.db"), &[4; 32]).unwrap();
        build(&mut s, date!(2026 - 12 - 01)).unwrap();
        let out = std::env::var("NOKUS_DEMO_OUT").expect("NOKUS_DEMO_OUT setzen");
        s.export_backup(std::path::Path::new(&out), "NoKuS-Probe")
            .unwrap();
    }
}
