//! „Offen“ – Sammelstelle für Liegengebliebenes (20 Konzept/Offen.md, entschieden 07.12.2026).
//!
//! Abschnitte in fester Reihenfolge: Fristen · Wiedervorlage · Quartalsnoten · Halbjahresabschluss ·
//! Nachschreiben · Häkchen · Stunden ohne Eintrag · Kursbuch fehlt. NoKuS prüft nur und setzt nichts selbst.
//!
//! - **Häkchen:** Listen mit Frist ≤ heute, je Liste die aktuellen Mitglieder ohne Häkchen.
//!
//! - **Fristen:** nur noch nicht vermerkte (Quelle `deadlines`).
//! - **Wiedervorlage:** Gesprächsnotizen mit `follow_up` ≤ heute, bis sie erledigt sind.
//! - **Quartalsnoten:** fehlende Quartalsnoten der Oberstufe ab zwei Wochen vor dem Quartalsende
//!   (`quarter_overview`), ohne die, die der Halbjahresabschluss schon nennt.
//! - **Halbjahresabschluss:** wie `closing_overview`, aber ohne Nachschreiben und Zeugnisvermerk –
//!   die stehen in eigenen Abschnitten.
//! - **Nachschreiben:** ganzjährig, je zählende Leistung mit Datum ≤ heute.
//! - **Stunden ohne Eintrag:** letzte sieben Tage vor heute, nicht entfallen, Lerngruppe mit
//!   Personen, ohne Eindruck, Fehlen oder Schnellmarkierung. NoKuS speichert nur Abweichungen; eine
//!   Stunde ohne Besonderheiten lässt sich deshalb mit „nichts einzutragen“ abhaken (`lesson_mark`).
//! - **Kursbuch fehlt:** nur mit der Einstellung `course_book` = `on`; Stunden des laufenden
//!   Halbjahres vor heute ohne Thema.

use std::collections::HashMap;

use rusqlite::params;
use serde::Serialize;
use time::{Date, Duration};
use uuid::Uuid;

use crate::closing::{ClosingCourse, ClosingKind};
use crate::deadlines::DeadlineItem;
use crate::grades::ScoreStatus;
use crate::setup::{d, pd, pu, record};
use crate::store::Store;
use crate::CoreError;

/// So weit zurück erscheinen Stunden ohne Eintrag.
pub const UNRECORDED_DAYS: i64 = 7;
/// Einstellung „Kursbuch in NoKuS führen“ (Wert `on`).
pub const SETTING_COURSE_BOOK: &str = "course_book";
/// Merker an einer Stunde: „nichts einzutragen“.
const MARK_NOTHING: &str = "nothing_to_record";
/// Merker an einer Stunde: „Thema bleibt leer“ (Kursbuch fehlt nicht).
const MARK_NO_TOPIC: &str = "no_topic";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MakeupPerson {
    pub person: Uuid,
    pub last_name: String,
    pub first_name: String,
}

/// Eine Leistung mit offenem Nachschreiben.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MakeupGroup {
    pub course: Uuid,
    pub course_label: String,
    pub half: u8,
    pub assessment: Uuid,
    pub assessment_label: String,
    pub date: Date,
    pub persons: Vec<MakeupPerson>,
}

/// Eine Stunde unter „Stunden ohne Eintrag“ oder „Kursbuch fehlt“.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenLesson {
    pub lesson: Uuid,
    pub course: Uuid,
    pub course_label: String,
    pub date: Date,
    pub start: String,
    pub end: String,
    pub periods: Vec<u32>,
}

/// Eine fällige Wiedervorlage (Gesprächsnotiz mit Datum ≤ heute).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FollowUp {
    pub note: Uuid,
    pub course: Uuid,
    pub course_label: String,
    pub person: Uuid,
    pub last_name: String,
    pub first_name: String,
    /// Tag des Gesprächs
    pub date: Date,
    pub follow_up: Date,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OpenOverview {
    pub deadlines: Vec<DeadlineItem>,
    /// Wiedervorlagen aus Gesprächsnotizen, fällig bis heute
    pub follow_ups: Vec<FollowUp>,
    /// fehlende Quartalsnoten (`part` 1/2)
    pub quarters: Vec<ClosingCourse>,
    pub closing: Vec<ClosingCourse>,
    pub makeups: Vec<MakeupGroup>,
    /// Häkchen-Listen nach ihrer Frist mit Personen ohne Häkchen
    pub checklists: Vec<crate::checklists::OverdueChecklist>,
    pub unrecorded: Vec<OpenLesson>,
    pub course_book: Vec<OpenLesson>,
    /// Kursbuch wird in NoKuS geführt (Abschnitt „Kursbuch fehlt“ aktiv)
    pub course_book_on: bool,
    /// Einrichtung, die noch fehlt (z. B. Halbjahresgrenze Sachsen 12)
    pub setup_hints: Vec<String>,
    /// alle offenen Punkte zusammen (Zahl neben „Offen“)
    pub open: u32,
    /// Abschnitte, die sich nicht prüfen ließen (z. B. ein beschädigtes Notenbuch). Sie stehen
    /// oben unter „Offen“, statt dass ein einzelner Fehler alles als „nichts offen“ zeigt.
    pub errors: Vec<String>,
}

/// Ergebnis eines Abschnitts oder leer mit vermerktem Fehler.
fn keep<T: Default>(errors: &mut Vec<String>, what: &str, r: Result<T, CoreError>) -> T {
    r.unwrap_or_else(|e| {
        errors.push(format!("{what} ließ sich nicht prüfen: {e}"));
        T::default()
    })
}

impl Store {
    /// Kursbuch in NoKuS führen (Thema von Hand, „Kursbuch fehlt“ unter „Offen“).
    pub fn course_book_on(&self) -> Result<bool, CoreError> {
        Ok(self.setting(SETTING_COURSE_BOOK)?.as_deref() == Some("on"))
    }

    pub fn set_course_book_on(&mut self, on: bool) -> Result<(), CoreError> {
        self.set_setting(SETTING_COURSE_BOOK, on.then_some("on"))
    }

    /// Thema einer Stunde von Hand setzen (leer = entfernen). Obsidian überschreibt es danach nicht.
    pub fn set_topic(&mut self, lesson: Uuid, topic: &str) -> Result<(), CoreError> {
        let topic = topic.trim();
        let source = if topic.is_empty() { "" } else { "manual" };
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE lesson SET topic = ?2, topic_source = ?3 WHERE id = ?1",
            params![lesson.to_string(), topic, source],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Stunde nicht gefunden.".into()));
        }
        record(&tx, &device, "lesson_topic", &lesson, Some(&topic))?;
        tx.commit()?;
        Ok(())
    }

    /// „nichts einzutragen“ an einer Stunde setzen oder entfernen.
    pub fn set_nothing_to_record(
        &mut self,
        lesson: Uuid,
        on: bool,
        today: Date,
    ) -> Result<(), CoreError> {
        self.set_lesson_mark(lesson, MARK_NOTHING, on, today)
    }

    /// „Thema bleibt leer“ an einer Stunde setzen oder entfernen: Sie erscheint dann nicht
    /// mehr unter „Kursbuch fehlt“.
    pub fn set_no_topic(&mut self, lesson: Uuid, on: bool, today: Date) -> Result<(), CoreError> {
        self.set_lesson_mark(lesson, MARK_NO_TOPIC, on, today)
    }

    fn set_lesson_mark(
        &mut self,
        lesson: Uuid,
        kind: &str,
        on: bool,
        today: Date,
    ) -> Result<(), CoreError> {
        if on {
            self.conn().execute(
                "INSERT INTO lesson_mark(lesson, kind, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(lesson, kind) DO UPDATE SET value = excluded.value",
                params![lesson.to_string(), kind, d(&today)],
            )?;
        } else {
            self.conn().execute(
                "DELETE FROM lesson_mark WHERE lesson = ?1 AND kind = ?2",
                params![lesson.to_string(), kind],
            )?;
        }
        Ok(())
    }

    /// Alles, was unter „Offen“ steht.
    pub fn open_overview(
        &mut self,
        school_year: Uuid,
        today: Date,
    ) -> Result<OpenOverview, CoreError> {
        let mut errors = Vec::new();
        // 1 Fristen: nur noch nicht vermerkte
        let deadlines: Vec<DeadlineItem> = keep(
            &mut errors,
            "Fristen (Mahnung, Vermerk)",
            self.deadlines(school_year, today),
        )
        .into_iter()
        .filter(|i| i.done_on.is_none())
        .collect();

        // 2 Halbjahresabschluss ohne Nachschreiben und Vermerk (eigene Abschnitte)
        let mut closing = Vec::new();
        for mut c in keep(
            &mut errors,
            "Halbjahresabschluss",
            self.closing_overview(school_year, today),
        ) {
            c.items
                .retain(|i| !matches!(i.kind, ClosingKind::MakeupPending | ClosingKind::Vermerk));
            c.open = c
                .items
                .iter()
                .filter(|i| !(i.kind.is_check() && i.seen))
                .count() as u32;
            if c.open > 0 {
                closing.push(c);
            }
        }

        // Quartalsnoten; was der Halbjahresabschluss schon nennt, nicht doppelt
        let mut quarters = Vec::new();
        for mut q in keep(
            &mut errors,
            "Quartalsnoten",
            self.quarter_overview(school_year, today),
        ) {
            q.items.retain(|i| {
                !closing
                    .iter()
                    .filter(|c| c.course == q.course && c.half == q.half)
                    .flat_map(|c| &c.items)
                    .any(|c| c.kind == ClosingKind::PartMissing && c.person == i.person)
            });
            q.open = q.items.len() as u32;
            if q.open > 0 {
                quarters.push(q);
            }
        }

        // 3 Nachschreiben: alle Halbjahre, die schon begonnen haben
        let mut makeups = Vec::new();
        let courses = self.courses(school_year)?;
        for c in &courses {
            let periods = self.periods_for(c.id)?;
            for half in 1..=2u8 {
                let (hs, _) = periods.halves[half as usize - 1];
                if hs > today {
                    continue;
                }
                let book = match self.gradebook(c.id, half, 0, today) {
                    Ok(b) => b,
                    Err(e) => {
                        errors.push(format!(
                            "Nachschreiben in {} ({half}. Halbjahr) ließ sich nicht prüfen: {e}",
                            c.label
                        ));
                        continue;
                    }
                };
                for (a, dt) in &book.assessments {
                    if !a.counts || *dt > today {
                        continue;
                    }
                    let persons: Vec<MakeupPerson> = book
                        .rows
                        .iter()
                        .filter(|r| {
                            matches!(r.scores.get(&a.id), Some((_, ScoreStatus::MakeupPending)))
                        })
                        .map(|r| MakeupPerson {
                            person: r.person_id,
                            last_name: r.last_name.clone(),
                            first_name: r.first_name.clone(),
                        })
                        .collect();
                    if !persons.is_empty() {
                        makeups.push(MakeupGroup {
                            course: c.id,
                            course_label: c.label.clone(),
                            half,
                            assessment: a.id,
                            assessment_label: a.label.clone(),
                            date: *dt,
                            persons,
                        });
                    }
                }
            }
        }
        makeups.sort_by(|a, b| (a.date, &a.course_label).cmp(&(b.date, &b.course_label)));

        // 4 Stunden ohne Eintrag (letzte sieben Tage)
        let from = today - Duration::days(UNRECORDED_DAYS);
        let mut unrecorded = Vec::new();
        let mut has_members: HashMap<(Uuid, Date), bool> = HashMap::new();
        for l in self.open_lessons(
            school_year,
            from,
            today,
            "AND NOT EXISTS (SELECT 1 FROM impression i WHERE i.lesson = l.id)
             AND NOT EXISTS (SELECT 1 FROM attendance a WHERE a.lesson = l.id)
             AND NOT EXISTS (SELECT 1 FROM quick_mark q WHERE q.lesson = l.id)
             AND NOT EXISTS (SELECT 1 FROM lesson_mark m WHERE m.lesson = l.id AND m.kind = 'nothing_to_record')",
        )? {
            let key = (l.course, l.date);
            let members = match has_members.get(&key) {
                Some(v) => *v,
                None => {
                    let v = !self.members(l.course, l.date)?.is_empty();
                    has_members.insert(key, v);
                    v
                }
            };
            if members {
                unrecorded.push(l);
            }
        }

        // 5 Kursbuch fehlt (nur mit Einstellung): laufendes Halbjahr je Lerngruppe
        let course_book_on = self.course_book_on()?;
        let mut course_book = Vec::new();
        if course_book_on {
            let mut start: HashMap<Uuid, Date> = HashMap::new();
            for c in &courses {
                let periods = self.periods_for(c.id)?;
                let [(s1, e1), (s2, e2)] = periods.halves;
                if today > s2 && today <= e2 + Duration::days(1) {
                    start.insert(c.id, s2);
                } else if today > s1 && today <= e1 + Duration::days(1) {
                    start.insert(c.id, s1);
                }
            }
            let earliest = start.values().min().copied();
            if let Some(earliest) = earliest {
                for l in self.open_lessons(
                    school_year,
                    earliest,
                    today,
                    "AND l.topic = ''
                     AND NOT EXISTS (SELECT 1 FROM lesson_mark m WHERE m.lesson = l.id AND m.kind = 'no_topic')",
                )? {
                    if start.get(&l.course).is_some_and(|s| l.date >= *s) {
                        course_book.push(l);
                    }
                }
            }
        }

        // Wiedervorlagen, fällig bis heute
        let follow_ups = keep(&mut errors, "Wiedervorlagen", self.due_follow_ups(today));
        // Häkchen-Listen nach der Frist
        let checklists = keep(
            &mut errors,
            "Häkchen-Listen",
            self.overdue_checklists(school_year, today),
        );

        let setup_hints = keep(&mut errors, "Einrichtung", self.period_hints(school_year));
        let open = deadlines.len() as u32
            + setup_hints.len() as u32
            + follow_ups.len() as u32
            + checklists
                .iter()
                .map(|c| c.missing.len() as u32)
                .sum::<u32>()
            + quarters.iter().map(|c| c.open).sum::<u32>()
            + closing.iter().map(|c| c.open).sum::<u32>()
            + makeups.iter().map(|m| m.persons.len() as u32).sum::<u32>()
            + unrecorded.len() as u32
            + course_book.len() as u32
            + errors.len() as u32;
        Ok(OpenOverview {
            deadlines,
            follow_ups,
            quarters,
            closing,
            makeups,
            checklists,
            unrecorded,
            course_book,
            course_book_on,
            setup_hints,
            open,
            errors,
        })
    }

    /// Stunden des Schuljahres in [from, until), nicht entfallen, mit Zusatzbedingung.
    fn open_lessons(
        &self,
        school_year: Uuid,
        from: Date,
        until: Date,
        extra: &str,
    ) -> Result<Vec<OpenLesson>, CoreError> {
        let sql = format!(
            "SELECT l.id, l.course, c.label, l.date, l.start, l.end, l.periods
             FROM lesson l JOIN course c ON c.id = l.course
             WHERE c.school_year = ?1 AND l.date >= ?2 AND l.date < ?3 AND l.status NOT IN ('cancelled', 'moved')
             {extra}
             ORDER BY l.date, l.start, c.label"
        );
        let mut st = self.conn().prepare(&sql)?;
        let rows = st.query_map(params![school_year.to_string(), d(&from), d(&until)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, course, label, date, start, end, periods) = row?;
            out.push(OpenLesson {
                lesson: pu(&id)?,
                course: pu(&course)?,
                course_label: label,
                date: pd(&date)?,
                start,
                end,
                periods: serde_json::from_str(&periods)
                    .map_err(|e| CoreError::Data(e.to_string()))?,
            });
        }
        Ok(out)
    }

    /// Fällige Wiedervorlagen, älteste zuerst. Unabhängig vom Schuljahr: eine Erinnerung aus dem
    /// Vorjahr soll nicht verschwinden, nur weil das neue Schuljahr gewählt ist.
    pub fn due_follow_ups(&self, today: Date) -> Result<Vec<FollowUp>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT n.id, n.course, coalesce(c.label, ''), n.person, coalesce(p.last_name, ''),
                    coalesce(p.first_name, ''), n.date, n.follow_up, n.text
             FROM person_note n
             LEFT JOIN course c ON c.id = n.course
             LEFT JOIN person p ON p.id = n.person
             WHERE n.follow_up <> '' AND n.follow_up <= ?1
             ORDER BY n.follow_up, c.label, nokus_name_key(p.last_name)",
        )?;
        let rows = st.query_map([d(&today)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, course, course_label, person, last, first, date, follow, text) = row?;
            out.push(FollowUp {
                note: pu(&id)?,
                course: pu(&course)?,
                course_label,
                person: pu(&person)?,
                last_name: last,
                first_name: first,
                date: pd(&date)?,
                follow_up: pd(&follow)?,
                text,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::grades::{NodeKind, Scale};
    use crate::schedule::Slot;
    use crate::setup::ImportPerson;
    use time::macros::{date, time};
    use time::Weekday;

    /// Rechenzeit von „Offen“ mit dem Beispieldatensatz (C-Punkt, zweite Runde).
    /// Aufruf: `cargo test -p nokus-core --release -- --ignored offen_rechenzeit --nocapture`
    #[test]
    #[ignore]
    fn offen_rechenzeit() {
        for today in [date!(2027 - 01 - 20), date!(2027 - 03 - 15)] {
            let dir = tempfile::tempdir().unwrap();
            let mut s = Store::open(&dir.path().join("t.db"), &[9; 32]).unwrap();
            crate::demo::build_unmarked(&mut s, today).unwrap();
            let y = s.school_years().unwrap()[0].id;
            let courses = s.courses(y).unwrap().len();
            s.open_overview(y, today).unwrap(); // Notenbücher einmal anlegen
            let n = 5;
            let t = std::time::Instant::now();
            for _ in 0..n {
                s.open_overview(y, today).unwrap();
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
            println!(
                "{today}: {courses} Lerngruppen, {ms:.0} ms je Aufruf, {:.0} ms je Lerngruppe",
                ms / courses as f64
            );
        }
    }

    fn p(l: &str) -> ImportPerson {
        ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        }
    }

    #[test]
    fn offen_sammelt_alle_abschnitte() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[7; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        s.add_people(c.id, &[p("Anna"), p("Ben")], date!(2026 - 08 - 10))
            .unwrap();
        s.save_timetable(
            y.id,
            date!(2026 - 08 - 10),
            &[Slot {
                id: Uuid::now_v7(),
                course_id: c.id,
                weekday: Weekday::Tuesday,
                start: time!(8:00),
                end: time!(9:30),
                periods: vec![1, 2],
                pattern: WeekPattern::All,
                room: String::new(),
            }],
            "t",
        )
        .unwrap();
        s.apply_schedule(&y, date!(2026 - 08 - 10)).unwrap();
        let today = date!(2026 - 12 - 03); // Donnerstag
        let ben = s
            .members(c.id, today)
            .unwrap()
            .into_iter()
            .find(|m| m.last_name == "Ben")
            .unwrap()
            .person_id;

        // Nachschreiben (ganzjährig, nicht erst vor dem Notenschluss)
        let book = s.gradebook(c.id, 1, 0, today).unwrap();
        let node = book
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(node, "KA 2", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, ben, "", ScoreStatus::MakeupPending)
            .unwrap();

        let ov = s.open_overview(y.id, today).unwrap();
        assert!(ov.closing.is_empty(), "noch weit vor dem Notenschluss");
        assert_eq!(ov.makeups.len(), 1);
        assert_eq!(ov.makeups[0].persons[0].person, ben);
        // Dienstag 01.12. liegt in den letzten 7 Tagen und hat keinen Eintrag
        assert_eq!(ov.unrecorded.len(), 1);
        let tue = ov.unrecorded[0].clone();
        assert_eq!(tue.date, date!(2026 - 12 - 01));
        assert!(!ov.course_book_on && ov.course_book.is_empty());
        assert_eq!(ov.open, 2);

        // „nichts einzutragen“ abhaken
        s.set_nothing_to_record(tue.lesson, true, today).unwrap();
        assert!(s.open_overview(y.id, today).unwrap().unrecorded.is_empty());
        s.set_nothing_to_record(tue.lesson, false, today).unwrap();
        assert_eq!(s.open_overview(y.id, today).unwrap().unrecorded.len(), 1);

        // Kursbuch: mit Einstellung alle Stunden des Halbjahres ohne Thema
        s.set_course_book_on(true).unwrap();
        let ov = s.open_overview(y.id, today).unwrap();
        assert!(ov.course_book_on);
        let n = ov.course_book.len();
        assert!(n > 10);
        s.set_topic(tue.lesson, "Erörterung: Gliederung").unwrap();
        let ov = s.open_overview(y.id, today).unwrap();
        assert_eq!(ov.course_book.len(), n - 1);
        // „Thema bleibt leer“: Stunde fällt aus „Kursbuch fehlt“, zurücknehmen bringt sie wieder
        let other = ov.course_book[0].lesson;
        s.set_no_topic(other, true, today).unwrap();
        assert_eq!(
            s.open_overview(y.id, today).unwrap().course_book.len(),
            n - 2
        );
        s.set_no_topic(other, false, today).unwrap();
        assert_eq!(
            s.open_overview(y.id, today).unwrap().course_book.len(),
            n - 1
        );
        // Thema von Hand gesetzt, Obsidian überschreibt es nicht
        let src: String = s
            .conn()
            .query_row(
                "SELECT topic_source FROM lesson WHERE id = ?1",
                [tue.lesson.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(src, "manual");

        // Im Abschluss-Abschnitt kein doppeltes Nachschreiben
        let ov = s.open_overview(y.id, date!(2027 - 01 - 10)).unwrap();
        assert!(!ov.closing.is_empty());
        assert!(ov
            .closing
            .iter()
            .flat_map(|c| &c.items)
            .all(|i| !matches!(i.kind, ClosingKind::MakeupPending | ClosingKind::Vermerk)));
        assert_eq!(ov.makeups.len(), 1);
    }
}
