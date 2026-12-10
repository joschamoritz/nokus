//! Lerngruppe im Alltag: Sitzplan-Raum (Rastergröße, Tafel, Pult), Personen pflegen
//! (umbenennen, austragen, alle Mitgliedschaften) und Markierungen an Stunden
//! (Eindrücke erfasst, Arbeiten/Klausuren an diesem Tag).

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::setup::{d, pd, pu, record, Member};
use crate::store::Store;
use crate::CoreError;

/// Raum für den Sitzplan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SeatLayout {
    pub cols: u32,
    pub rows: u32,
    /// "top" oder "bottom"
    pub board: String,
    /// "left", "center", "right" – das Pult steht auf der Seite der Tafel
    pub desk: String,
}

impl Default for SeatLayout {
    fn default() -> Self {
        SeatLayout {
            cols: crate::teaching::DEFAULT_SEAT_COLUMNS,
            rows: 5,
            board: "top".into(),
            desk: "right".into(),
        }
    }
}

/// Markierungen einer Stunde für die Übersichten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LessonMarks {
    pub impressions: u32,
    pub absent: u32,
    /// Leistungen der Lerngruppe mit Datum dieses Tages (z. B. „KA 2“)
    pub assessments: Vec<String>,
}

impl Store {
    pub fn seat_layout(&self, course: Uuid) -> Result<SeatLayout, CoreError> {
        let row: Option<(i64, i64, String, String)> = self
            .conn()
            .query_row(
                "SELECT cols, rows, board, desk FROM seat_layout WHERE course = ?1",
                [course.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        Ok(match row {
            Some((cols, rows, board, desk)) => SeatLayout {
                cols: cols as u32,
                rows: rows as u32,
                board,
                desk,
            },
            None => SeatLayout::default(),
        })
    }

    pub fn set_seat_layout(&mut self, course: Uuid, layout: &SeatLayout) -> Result<(), CoreError> {
        if !(2..=12).contains(&layout.cols) || !(1..=12).contains(&layout.rows) {
            return Err(CoreError::Data("Raster: 2–12 Spalten, 1–12 Reihen.".into()));
        }
        if !["top", "bottom"].contains(&layout.board.as_str())
            || !["left", "center", "right"].contains(&layout.desk.as_str())
        {
            return Err(CoreError::Data(
                "Unbekannte Lage von Tafel oder Pult.".into(),
            ));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "INSERT INTO seat_layout(course, cols, rows, board, desk) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(course) DO UPDATE SET cols = excluded.cols, rows = excluded.rows,
             board = excluded.board, desk = excluded.desk",
            params![
                course.to_string(),
                layout.cols,
                layout.rows,
                layout.board,
                layout.desk
            ],
        )?;
        // Plätze außerhalb des neuen Rasters zurücksetzen (werden neu verteilt)
        tx.execute(
            "DELETE FROM seat WHERE course = ?1 AND (col >= ?2 OR row >= ?3)",
            params![course.to_string(), layout.cols, layout.rows],
        )?;
        record(&tx, &device, "seat_layout", &course, Some(layout))?;
        tx.commit()?;
        Ok(())
    }

    /// Alle Mitgliedschaften einer Lerngruppe, auch beendete (für die Personenpflege).
    pub fn memberships(&self, course: Uuid) -> Result<Vec<Member>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT p.id, m.id, p.last_name, p.first_name, m.valid_from, m.valid_to
             FROM membership m JOIN person p ON p.id = m.person
             WHERE m.course = ?1 ORDER BY p.last_name, p.first_name",
        )?;
        let rows = st.query_map([course.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (p, m, last, first, from, to) = row?;
            Ok(Member {
                person_id: pu(&p)?,
                membership_id: pu(&m)?,
                last_name: last,
                first_name: first,
                valid_from: pd(&from)?,
                valid_to: to.map(|t| pd(&t)).transpose()?,
            })
        })
        .collect()
    }

    /// Person ab einem Tag austragen (letzter Tag in der Lerngruppe). `None` trägt wieder ein.
    /// In früheren Stunden und im Notenbuch bis dahin bleibt sie sichtbar.
    pub fn end_membership(
        &mut self,
        course: Uuid,
        person: Uuid,
        last_day: Option<Date>,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE membership SET valid_to = ?3 WHERE course = ?1 AND person = ?2",
            params![
                course.to_string(),
                person.to_string(),
                last_day.map(|x| d(&x))
            ],
        )?;
        if n == 0 {
            return Err(CoreError::Data(
                "Person ist nicht in der Lerngruppe.".into(),
            ));
        }
        record(
            &tx,
            &device,
            "membership_end",
            &person,
            Some(&(course, last_day.map(|x| d(&x)))),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Ersten Tag in der Lerngruppe korrigieren (z. B. Liste im Juni mit „heute“ eingelesen, oder
    /// späterer Eintritt). Vorher liegende Stunden und Leistungen zählen für sie dann nicht.
    pub fn start_membership(
        &mut self,
        course: Uuid,
        person: Uuid,
        first_day: Date,
    ) -> Result<(), CoreError> {
        let to: Option<Option<String>> = self
            .conn()
            .query_row(
                "SELECT valid_to FROM membership WHERE course = ?1 AND person = ?2",
                params![course.to_string(), person.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(to) = to else {
            return Err(CoreError::Data(
                "Person ist nicht in der Lerngruppe.".into(),
            ));
        };
        if to.is_some_and(|t| t < d(&first_day)) {
            return Err(CoreError::Data(
                "Der erste Tag liegt nach dem Austritt.".into(),
            ));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "UPDATE membership SET valid_from = ?3 WHERE course = ?1 AND person = ?2",
            params![course.to_string(), person.to_string(), d(&first_day)],
        )?;
        record(
            &tx,
            &device,
            "membership_start",
            &person,
            Some(&(course, d(&first_day))),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Einträge zu einer Person (Anwesenheit, Eindrücke, Noten, Notizen …) über alle Tabellen mit
    /// Spalte `person` – ohne Person, Mitgliedschaft und Sitzplatz, die zur Person selbst gehören.
    pub fn person_entry_count(&self, person: Uuid) -> Result<i64, CoreError> {
        let tables: Vec<String> = {
            let mut st = self.conn().prepare(
                "SELECT m.name FROM sqlite_master m, pragma_table_info(m.name) c
                 WHERE m.type = 'table' AND c.name = 'person'
                   AND m.name NOT IN ('person', 'membership', 'seat', 'tombstone')",
            )?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut n = 0;
        for t in tables {
            n += self.conn().query_row(
                &format!("SELECT count(*) FROM \"{t}\" WHERE person = ?1"),
                [person.to_string()],
                |r| r.get::<_, i64>(0),
            )?;
        }
        Ok(n)
    }

    /// Person aus einer Lerngruppe löschen, z. B. ein falsch erkannter Name nach dem Einlesen.
    /// Nur ohne Einträge; sonst austragen (`end_membership`). Ist die Person in keiner anderen
    /// Lerngruppe, wird sie ganz gelöscht. Der Abgleich überträgt das über Löschmarken.
    pub fn delete_person(&mut self, course: Uuid, person: Uuid) -> Result<(), CoreError> {
        if self.person_entry_count(person)? > 0 {
            return Err(CoreError::Data(
                "Zu dieser Person gibt es schon Einträge. Trage sie stattdessen aus, dann bleiben die Einträge erhalten.".into(),
            ));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let (c, p) = (course.to_string(), person.to_string());
        let n = tx.execute(
            "DELETE FROM membership WHERE course = ?1 AND person = ?2",
            params![c, p],
        )?;
        if n == 0 {
            return Err(CoreError::Data(
                "Person ist nicht in der Lerngruppe.".into(),
            ));
        }
        tx.execute(
            "DELETE FROM seat WHERE course = ?1 AND person = ?2",
            params![c, p],
        )?;
        let elsewhere: i64 = tx.query_row(
            "SELECT count(*) FROM membership WHERE person = ?1",
            [&p],
            |r| r.get(0),
        )?;
        if elsewhere == 0 {
            tx.execute("DELETE FROM seat WHERE person = ?1", [&p])?;
            tx.execute("DELETE FROM person WHERE id = ?1", [&p])?;
        }
        record::<()>(&tx, &device, "person", &person, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Namen korrigieren.
    pub fn rename_person(
        &mut self,
        person: Uuid,
        last: &str,
        first: &str,
    ) -> Result<(), CoreError> {
        let (last, first) = (last.trim(), first.trim());
        if last.is_empty() || first.is_empty() {
            return Err(CoreError::Data("Vor- und Nachname angeben.".into()));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "UPDATE person SET last_name = ?2, first_name = ?3 WHERE id = ?1",
            params![person.to_string(), last, first],
        )?;
        record(&tx, &device, "person", &person, Some(&(last, first)))?;
        tx.commit()?;
        Ok(())
    }

    /// Eindrücke, Fehlende und Leistungen am Tag einer Stunde.
    pub fn lesson_marks(&self, lesson: Uuid) -> Result<LessonMarks, CoreError> {
        let id = lesson.to_string();
        let (impressions, absent): (i64, i64) = self.conn().query_row(
            "SELECT (SELECT count(*) FROM impression WHERE lesson = ?1),
                    (SELECT count(*) FROM attendance WHERE lesson = ?1 AND state = 'absent')",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut st = self.conn().prepare(
            "SELECT a.label FROM assessment a JOIN grade_node g ON g.id = a.node
             JOIN lesson l ON l.course = g.course AND l.date = a.date
             WHERE l.id = ?1 ORDER BY a.position",
        )?;
        let assessments = st
            .query_map([&id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(LessonMarks {
            impressions: impressions as u32,
            absent: absent as u32,
            assessments,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::grades::Scale;
    use crate::schedule::Slot;
    use crate::setup::ImportPerson;
    use time::macros::{date, time};
    use time::Weekday;

    #[test]
    fn personen_sitzplan_und_markierungen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[8; 32]).unwrap();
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
        let p = |l: &str, f: &str| ImportPerson {
            last_name: l.into(),
            first_name: f.into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(
            c.id,
            &[p("Muster", "Anna"), p("Beispiel", "Ben")],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let ben = s.members(c.id, date!(2026 - 11 - 01)).unwrap()[0].person_id;

        // Austragen zum 30.11.: im Dezember nicht mehr dabei, im November schon
        s.end_membership(c.id, ben, Some(date!(2026 - 11 - 30)))
            .unwrap();
        assert_eq!(s.members(c.id, date!(2026 - 12 - 01)).unwrap().len(), 1);
        assert_eq!(s.members(c.id, date!(2026 - 11 - 30)).unwrap().len(), 2);
        assert_eq!(s.memberships(c.id).unwrap().len(), 2);
        s.end_membership(c.id, ben, None).unwrap();
        assert_eq!(s.members(c.id, date!(2026 - 12 - 01)).unwrap().len(), 2);

        s.rename_person(ben, "Beispiel-Neu", "Ben").unwrap();
        assert!(s.rename_person(ben, "", "Ben").is_err());

        // Sitzplan-Raum
        assert_eq!(s.seat_layout(c.id).unwrap(), SeatLayout::default());
        let l = SeatLayout {
            cols: 4,
            rows: 3,
            board: "bottom".into(),
            desk: "left".into(),
        };
        s.set_seat_layout(c.id, &l).unwrap();
        assert_eq!(s.seat_layout(c.id).unwrap(), l);
        assert!(s
            .set_seat_layout(
                c.id,
                &SeatLayout {
                    cols: 1,
                    ..l.clone()
                }
            )
            .is_err());

        // Markierungen: Eindruck und Klassenarbeit am Tag der Stunde
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c.id,
            weekday: Weekday::Friday,
            start: time!(9:45),
            end: time!(11:15),
            periods: vec![3, 4],
            pattern: WeekPattern::All,
            room: "B104".into(),
        };
        s.save_timetable(y.id, date!(2026 - 11 - 02), &[slot], "t")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 02)).unwrap();
        let lesson = s.lessons_on(date!(2026 - 12 - 04)).unwrap()[0].id;
        assert_eq!(s.lesson_marks(lesson).unwrap().impressions, 0);
        s.set_impression(lesson, ben, Some("+"), None).unwrap();
        let book = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 04)).unwrap();
        let node = book
            .nodes
            .iter()
            .find(|n| n.label == "Schriftlich")
            .unwrap()
            .id;
        s.add_assessment(node, "KA 2", date!(2026 - 12 - 04), Scale::Percent)
            .unwrap();
        let m = s.lesson_marks(lesson).unwrap();
        assert_eq!(
            (m.impressions, m.assessments.clone()),
            (1, vec!["KA 2".to_string()])
        );

        // Löschen: Ben hat einen Eindruck → nur austragen; Anna ohne Einträge → ganz weg
        assert_eq!(s.person_entry_count(ben).unwrap(), 1);
        assert!(s.delete_person(c.id, ben).is_err());
        let anna = s
            .memberships(c.id)
            .unwrap()
            .into_iter()
            .find(|m| m.first_name == "Anna")
            .unwrap()
            .person_id;
        assert_eq!(s.person_entry_count(anna).unwrap(), 0);
        s.delete_person(c.id, anna).unwrap();
        assert_eq!(s.memberships(c.id).unwrap().len(), 1);
        let left: i64 = s
            .conn()
            .query_row(
                "SELECT count(*) FROM person WHERE id = ?1",
                [anna.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        assert!(s.delete_person(c.id, anna).is_err());
    }
}

/// Matrix einer Lerngruppe für die Desktop-Ansicht: eine Spalte je Stunde, je Person Eindruck
/// bzw. Anwesenheit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LessonMatrix {
    /// (Stunde, Datum, Beginn, Status)
    pub lessons: Vec<(Uuid, Date, String, String)>,
    /// (Person, Stunde) → Eindruck („++“ …), „fehlt“ oder „verspätet“
    pub cells: Vec<(Uuid, Uuid, String)>,
}

impl Store {
    pub fn lesson_matrix(
        &self,
        course: Uuid,
        start: Date,
        end: Date,
    ) -> Result<LessonMatrix, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT id, date, start, status FROM lesson WHERE course = ?1 AND date >= ?2 AND date <= ?3
             ORDER BY date, start",
        )?;
        let lessons = st
            .query_map(params![course.to_string(), d(&start), d(&end)], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(|(id, date, s, status)| {
                Ok((pu(&id)?, pd(&date)?, s.chars().take(5).collect(), status))
            })
            .collect::<Result<Vec<_>, CoreError>>()?;
        let mut cells = Vec::new();
        for (sql, fixed) in [
            (
                "SELECT i.person, i.lesson, i.value FROM impression i JOIN lesson l ON l.id = i.lesson
                 WHERE l.course = ?1 AND l.date >= ?2 AND l.date <= ?3",
                None,
            ),
            (
                "SELECT a.person, a.lesson, a.state FROM attendance a JOIN lesson l ON l.id = a.lesson
                 WHERE l.course = ?1 AND l.date >= ?2 AND l.date <= ?3",
                Some(()),
            ),
        ] {
            let mut st = self.conn().prepare(sql)?;
            let rows = st.query_map(params![course.to_string(), d(&start), d(&end)], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (p, l, v) = row?;
                let v = match (fixed, v.as_str()) {
                    (Some(()), "absent") => "fehlt".to_string(),
                    (Some(()), "late") => "verspätet".to_string(),
                    (Some(()), _) => continue,
                    (None, _) => v,
                };
                cells.push((pu(&p)?, pu(&l)?, v));
            }
        }
        Ok(LessonMatrix { lessons, cells })
    }
}
