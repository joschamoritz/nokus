//! Häkchen-Listen je Lerngruppe: alles, was man je Person abhakt, das aber keine Note ist –
//! Einverständnis zurück, Exkursionsgeld abgegeben, Lektüre gekauft, Referat gehalten.
//!
//! Eine Liste hat einen Titel und optional eine Frist. Nach der Frist stehen alle aktuellen
//! Mitglieder ohne Häkchen unter „Offen“. Häkchen sind Personendaten: Sie stehen in der Auskunft
//! und verschwinden mit der Löschfrist. Mit Noten haben sie nichts zu tun.

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::error::CoreError;
use crate::setup::{d, pd, pu};
use crate::store::Store;

const MAX_LABEL_CHARS: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checklist {
    pub id: Uuid,
    pub label: String,
    pub due: Option<Date>,
    /// Häkchen bei aktuellen Mitgliedern
    pub done: u32,
    /// aktuelle Mitglieder
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckRow {
    pub person: Uuid,
    pub last_name: String,
    pub first_name: String,
    /// je Liste (Reihenfolge wie `lists`): Tag des Häkchens oder None
    pub marks: Vec<Option<Date>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckBoard {
    pub lists: Vec<Checklist>,
    pub rows: Vec<CheckRow>,
}

/// Eine Liste nach ihrer Frist mit Personen ohne Häkchen (für „Offen“).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OverdueChecklist {
    pub checklist: Uuid,
    pub course: Uuid,
    pub course_label: String,
    pub label: String,
    pub due: Date,
    /// (Person, Nachname, Vorname)
    pub missing: Vec<(Uuid, String, String)>,
}

fn clean_label(label: &str) -> Result<String, CoreError> {
    let l = label.trim();
    if l.is_empty() {
        return Err(CoreError::Data(
            "Titel fehlt, z. B. „Einverständnis zurück“.".into(),
        ));
    }
    if l.chars().count() > MAX_LABEL_CHARS {
        return Err(CoreError::Data(format!(
            "Titel zu lang (höchstens {MAX_LABEL_CHARS} Zeichen)."
        )));
    }
    Ok(l.to_string())
}

fn opt_date(s: &str) -> Result<Option<Date>, CoreError> {
    if s.is_empty() {
        Ok(None)
    } else {
        pd(s).map(Some)
    }
}

impl Store {
    fn checklist_rows(&self, course: Uuid) -> Result<Vec<(Uuid, String, Option<Date>)>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT id, label, due FROM checklist WHERE course = ?1 ORDER BY position, id",
        )?;
        let rows = st.query_map([course.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        rows.map(|row| {
            let (id, label, due) = row?;
            Ok((pu(&id)?, label, opt_date(&due)?))
        })
        .collect()
    }

    fn marks_of(&self, checklist: Uuid) -> Result<Vec<(Uuid, Date)>, CoreError> {
        let mut st = self
            .conn()
            .prepare("SELECT person, done_on FROM check_mark WHERE checklist = ?1")?;
        let rows = st.query_map([checklist.to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (p, on) = row?;
            Ok((pu(&p)?, pd(&on)?))
        })
        .collect()
    }

    /// Alle Häkchen-Listen einer Lerngruppe mit den aktuellen Mitgliedern (Reihenfolge wie die
    /// Kursliste).
    pub fn check_board(&self, course: Uuid, today: Date) -> Result<CheckBoard, CoreError> {
        let members = self.members(course, today)?;
        let mut lists = Vec::new();
        let mut marks = Vec::new();
        for (id, label, due) in self.checklist_rows(course)? {
            let m = self.marks_of(id)?;
            let done = members
                .iter()
                .filter(|p| m.iter().any(|(x, _)| *x == p.person_id))
                .count() as u32;
            lists.push(Checklist {
                id,
                label,
                due,
                done,
                total: members.len() as u32,
            });
            marks.push(m);
        }
        let rows = members
            .into_iter()
            .map(|p| CheckRow {
                marks: marks
                    .iter()
                    .map(|m| m.iter().find(|(x, _)| *x == p.person_id).map(|(_, on)| *on))
                    .collect(),
                person: p.person_id,
                last_name: p.last_name,
                first_name: p.first_name,
            })
            .collect();
        Ok(CheckBoard { lists, rows })
    }

    /// Neue Liste am Ende.
    pub fn add_checklist(
        &mut self,
        course: Uuid,
        label: &str,
        due: Option<Date>,
    ) -> Result<Uuid, CoreError> {
        let label = clean_label(label)?;
        let next: i64 = self.conn().query_row(
            "SELECT coalesce(max(position), -1) + 1 FROM checklist WHERE course = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let id = Uuid::now_v7();
        self.conn().execute(
            "INSERT INTO checklist(id, course, label, due, position) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id.to_string(),
                course.to_string(),
                label,
                due.map(|x| d(&x)).unwrap_or_default(),
                next
            ],
        )?;
        Ok(id)
    }

    /// Titel und Frist ändern.
    pub fn update_checklist(
        &mut self,
        id: Uuid,
        label: &str,
        due: Option<Date>,
    ) -> Result<(), CoreError> {
        let label = clean_label(label)?;
        let n = self.conn().execute(
            "UPDATE checklist SET label = ?2, due = ?3 WHERE id = ?1",
            params![
                id.to_string(),
                label,
                due.map(|x| d(&x)).unwrap_or_default()
            ],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Liste nicht gefunden.".into()));
        }
        Ok(())
    }

    /// Liste samt Häkchen löschen.
    pub fn delete_checklist(&mut self, id: Uuid) -> Result<(), CoreError> {
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "DELETE FROM check_mark WHERE checklist = ?1",
            [id.to_string()],
        )?;
        tx.execute("DELETE FROM checklist WHERE id = ?1", [id.to_string()])?;
        tx.commit()?;
        Ok(())
    }

    /// Häkchen setzen (mit Tag) oder entfernen.
    pub fn set_check(
        &mut self,
        checklist: Uuid,
        person: Uuid,
        on: bool,
        today: Date,
    ) -> Result<(), CoreError> {
        let known: Option<String> = self
            .conn()
            .query_row(
                "SELECT id FROM checklist WHERE id = ?1",
                [checklist.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        if known.is_none() {
            return Err(CoreError::Data("Liste nicht gefunden.".into()));
        }
        if on {
            self.conn().execute(
                "INSERT INTO check_mark(checklist, person, done_on) VALUES (?1, ?2, ?3)
                 ON CONFLICT(checklist, person) DO NOTHING",
                params![checklist.to_string(), person.to_string(), d(&today)],
            )?;
        } else {
            self.conn().execute(
                "DELETE FROM check_mark WHERE checklist = ?1 AND person = ?2",
                params![checklist.to_string(), person.to_string()],
            )?;
        }
        Ok(())
    }

    /// Alle für eine Liste auf einmal abhaken (nur aktuelle Mitglieder ohne Häkchen).
    pub fn check_all(&mut self, checklist: Uuid, today: Date) -> Result<u32, CoreError> {
        let course: String = self
            .conn()
            .query_row(
                "SELECT course FROM checklist WHERE id = ?1",
                [checklist.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| CoreError::Data("Liste nicht gefunden.".into()))?;
        let members = self.members(pu(&course)?, today)?;
        let tx = self.conn_mut().transaction()?;
        let mut n = 0;
        for p in members {
            n += tx.execute(
                "INSERT INTO check_mark(checklist, person, done_on) VALUES (?1, ?2, ?3)
                 ON CONFLICT(checklist, person) DO NOTHING",
                params![checklist.to_string(), p.person_id.to_string(), d(&today)],
            )? as u32;
        }
        tx.commit()?;
        Ok(n)
    }

    /// Listen des Schuljahres, deren Frist erreicht ist und bei denen noch Häkchen fehlen.
    pub fn overdue_checklists(
        &self,
        school_year: Uuid,
        today: Date,
    ) -> Result<Vec<OverdueChecklist>, CoreError> {
        let mut out = Vec::new();
        for c in self.courses(school_year)? {
            for (id, label, due) in self.checklist_rows(c.id)? {
                let Some(due) = due.filter(|x| *x <= today) else {
                    continue;
                };
                let marks = self.marks_of(id)?;
                let missing: Vec<(Uuid, String, String)> = self
                    .members(c.id, today)?
                    .into_iter()
                    .filter(|p| !marks.iter().any(|(x, _)| *x == p.person_id))
                    .map(|p| (p.person_id, p.last_name, p.first_name))
                    .collect();
                if !missing.is_empty() {
                    out.push(OverdueChecklist {
                        checklist: id,
                        course: c.id,
                        course_label: c.label.clone(),
                        label,
                        due,
                        missing,
                    });
                }
            }
        }
        out.sort_by(|a, b| (a.due, &a.course_label).cmp(&(b.due, &b.course_label)));
        Ok(out)
    }

    /// Häkchen einer Person in einer Lerngruppe (für die Auskunft): (Liste, Tag). Häkchen aus
    /// Lerngruppen, aus denen sie gewechselt ist, mit „(aus 9a)“.
    pub fn person_checks(
        &self,
        course: Uuid,
        person: Uuid,
    ) -> Result<Vec<(String, Date)>, CoreError> {
        let mut st = self.conn().prepare(&format!(
            "SELECT CASE WHEN l.course = ?1 THEN l.label ELSE l.label || ' (aus ' || c.label || ')' END,
                    m.done_on
             FROM check_mark m JOIN checklist l ON l.id = m.checklist JOIN course c ON c.id = l.course
             WHERE m.person = ?2 AND (l.course = ?1 OR l.course IN ({}))
             ORDER BY l.course = ?1 DESC, l.position, l.id",
            crate::profile::SOURCE_COURSES
        ))?;
        let rows = st.query_map(params![course.to_string(), person.to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (l, on) = row?;
            Ok((l, pd(&on)?))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::setup::ImportPerson;
    use crate::store::Store;
    use time::macros::date;

    fn person(last: &str, first: &str) -> ImportPerson {
        ImportPerson {
            last_name: last.into(),
            first_name: first.into(),
            gender: String::new(),
            source_ref: String::new(),
        }
    }

    #[test]
    fn haekchen_listen() {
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
        s.add_people(
            c.id,
            &[
                person("Test", "Tim"),
                person("Muster", "Anna"),
                person("Probe", "Clara"),
            ],
            date!(2026 - 08 - 10),
        )
        .unwrap();
        let today = date!(2026 - 12 - 08);
        assert!(s.add_checklist(c.id, "  ", None).is_err());
        let ex = s
            .add_checklist(c.id, "Exkursion: Geld", Some(date!(2026 - 12 - 10)))
            .unwrap();
        let book = s.add_checklist(c.id, "Lektüre gekauft", None).unwrap();

        let b = s.check_board(c.id, today).unwrap();
        assert_eq!(b.lists.len(), 2);
        assert_eq!(b.lists[0].label, "Exkursion: Geld");
        let names: Vec<_> = b.rows.iter().map(|r| r.last_name.as_str()).collect();
        assert_eq!(names, ["Muster", "Probe", "Test"]);
        let anna = b.rows[0].person;

        s.set_check(ex, anna, true, today).unwrap();
        s.set_check(ex, anna, true, date!(2026 - 12 - 09)).unwrap(); // Tag bleibt
        let b = s.check_board(c.id, today).unwrap();
        assert_eq!((b.lists[0].done, b.lists[0].total), (1, 3));
        assert_eq!(b.rows[0].marks, vec![Some(today), None]);

        // Vor der Frist nichts offen, danach die beiden ohne Häkchen
        assert!(s.overdue_checklists(y.id, today).unwrap().is_empty());
        let o = s.overdue_checklists(y.id, date!(2026 - 12 - 10)).unwrap();
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].missing.len(), 2);
        assert_eq!(
            s.open_overview(y.id, date!(2026 - 12 - 10))
                .unwrap()
                .checklists
                .len(),
            1
        );

        assert_eq!(s.check_all(ex, today).unwrap(), 2);
        assert!(s
            .overdue_checklists(y.id, date!(2026 - 12 - 10))
            .unwrap()
            .is_empty());
        s.set_check(ex, anna, false, today).unwrap();
        assert_eq!(s.check_board(c.id, today).unwrap().lists[0].done, 2);

        s.update_checklist(book, "Lektüre da", Some(date!(2027 - 01 - 15)))
            .unwrap();
        s.set_check(book, anna, true, today).unwrap();
        assert_eq!(
            s.person_checks(c.id, anna).unwrap(),
            vec![("Lektüre da".to_string(), today)]
        );
        s.delete_checklist(book).unwrap();
        assert!(s.person_checks(c.id, anna).unwrap().is_empty());
        let marks: i64 = s
            .conn()
            .query_row("SELECT count(*) FROM check_mark", [], |r| r.get(0))
            .unwrap();
        assert_eq!(marks, 2);
    }
}
