//! Lerngruppe im Alltag: Sitzplan-Raum (Rastergröße, Tafel, Pult), Personen pflegen
//! (umbenennen, austragen, alle Mitgliedschaften) und Markierungen an Stunden
//! (Eindrücke erfasst, Arbeiten/Klausuren an diesem Tag).

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::{Date, Duration};
use uuid::Uuid;

use crate::setup::{d, pd, pu, record, Member};
use crate::store::Store;
use crate::CoreError;

/// Zeitraum, in dem eine Person zwischendurch nicht in der Lerngruppe war (erster und letzter
/// Tag der Pause). Stunden und Leistungen darin zählen für sie nicht.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pause {
    pub person: Uuid,
    pub start: Date,
    pub end: Date,
}

/// Ist die Person an jedem Tag von `from` bis `to` in einer Pause?
pub fn paused_throughout(pauses: &[(Date, Date)], from: Date, to: Date) -> bool {
    let mut day = from;
    while day <= to {
        match pauses.iter().find(|(s, e)| *s <= day && day <= *e) {
            Some((_, e)) => match e.next_day() {
                Some(n) => day = n,
                None => return true,
            },
            None => return false,
        }
    }
    true
}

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
             WHERE m.course = ?1 ORDER BY nokus_name_key(p.last_name), nokus_name_key(p.first_name)",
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
        let mine = self.pauses(course)?.remove(&person).unwrap_or_default();
        if let Some(l) = last_day {
            let from: Option<String> = self
                .conn()
                .query_row(
                    "SELECT valid_from FROM membership WHERE course = ?1 AND person = ?2",
                    params![course.to_string(), person.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(f) = from.as_deref().map(pd).transpose()? {
                if l < f {
                    return Err(CoreError::Data(format!(
                        "Der letzte Tag liegt vor „Mitglied ab“ ({}). Ist die Person nie gekommen, lösche sie aus der Lerngruppe.",
                        d(&f)
                    )));
                }
            }
            if mine.iter().any(|(s, e)| *s <= l && l <= *e) {
                return Err(CoreError::Data(
                    "Der letzte Tag liegt in einer Pause. Wähle den Tag vor der Pause oder hebe die Pause auf.".into(),
                ));
            }
        }
        // „Austritt zurücknehmen“ nach einem Wechsel = Wechsel rückgängig (B16): Die Mitgliedschaft
        // in der Ziel-Lerngruppe entfällt, sonst wäre die Person in beiden aktiv. Nur solange es
        // dort noch keine Einträge gibt.
        let target = if last_day.is_none() {
            self.transfer_target(course, person)?
        } else {
            None
        };
        if let Some((t, label)) = &target {
            let n = self.person_entry_count_in(*t, person)?;
            if n > 0 {
                return Err(CoreError::Data(format!(
                    "Die Person ist nach {label} gewechselt und hat dort schon {n} Einträge. Wechsle sie von {label} aus zurück („In andere Lerngruppe wechseln …“)."
                )));
            }
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().savepoint()?;
        if let Some((t, _)) = &target {
            let (tc, p) = (t.to_string(), person.to_string());
            let mid: String = tx.query_row(
                "SELECT id FROM membership WHERE course = ?1 AND person = ?2",
                params![tc, p],
                |r| r.get(0),
            )?;
            tx.execute(
                "DELETE FROM membership_pause WHERE course = ?1 AND person = ?2",
                params![tc, p],
            )?;
            tx.execute("DELETE FROM membership WHERE id = ?1", [&mid])?;
            tx.execute(
                "DELETE FROM seat WHERE course = ?1 AND person = ?2",
                params![tc, p],
            )?;
            record::<()>(&tx, &device, "membership", &pu(&mid)?, None)?;
        }
        // Pausen nach dem neuen letzten Tag entfallen (danach ist sie ohnehin nicht mehr da)
        if let Some(l) = last_day {
            for (s, _) in mine.iter().filter(|(s, _)| *s > l) {
                let id = crate::syncmeta::stable_id(&format!(
                    "membership_pause|{course}|{person}|{}",
                    d(s)
                ));
                tx.execute(
                    "DELETE FROM membership_pause WHERE id = ?1",
                    [id.to_string()],
                )?;
                record::<()>(&tx, &device, "membership_pause", &id, None)?;
            }
        }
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

    /// Lerngruppe, in die die Person aus `course` gewechselt ist und in der sie noch ist: dort
    /// begann sie am Tag nach ihrem letzten Tag hier (Grund `transfer`). (Lerngruppe, Name.)
    fn transfer_target(
        &self,
        course: Uuid,
        person: Uuid,
    ) -> Result<Option<(Uuid, String)>, CoreError> {
        let r: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT t.course, c.label FROM membership m
                 JOIN membership t ON t.person = m.person AND t.course <> m.course
                 JOIN course c ON c.id = t.course JOIN course here ON here.id = m.course
                 WHERE m.course = ?1 AND m.person = ?2 AND m.valid_to IS NOT NULL
                   AND t.reason = 'transfer' AND t.valid_to IS NULL
                   AND t.valid_from = date(m.valid_to, '+1 day')
                   AND c.school_year = here.school_year
                 LIMIT 1",
                params![course.to_string(), person.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        r.map(|(c, l)| Ok((pu(&c)?, l))).transpose()
    }

    /// Pausen einer Lerngruppe (Gehen und Wiederkommen), je Person nach Beginn.
    pub fn pauses(&self, course: Uuid) -> Result<HashMap<Uuid, Vec<(Date, Date)>>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT person, start, end FROM membership_pause WHERE course = ?1 ORDER BY start",
        )?;
        let rows = st.query_map([course.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out: HashMap<Uuid, Vec<(Date, Date)>> = HashMap::new();
        for row in rows {
            let (p, s, e) = row?;
            out.entry(pu(&p)?).or_default().push((pd(&s)?, pd(&e)?));
        }
        Ok(out)
    }

    /// Ausgetretene Person ab `first_day` wieder eintragen. Die Zeit zwischen Austritt und
    /// Wiedereintritt wird eine Pause: Stunden und Leistungen darin zählen für sie nicht.
    /// Folgt der erste Tag direkt auf den Austritt, entsteht keine Pause (wie „Austritt
    /// zurücknehmen“).
    pub fn rejoin_membership(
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
        let Some(left) = to.as_deref().map(pd).transpose()? else {
            return Err(CoreError::Data("Die Person ist nicht ausgetreten.".into()));
        };
        if first_day <= left {
            return Err(CoreError::Data(
                "Der Wiedereintritt muss nach dem Austritt liegen. Zum Zurücknehmen des Austritts „Austritt zurücknehmen“ wählen.".into(),
            ));
        }
        // Nach einem Wechsel noch in der neuen Lerngruppe: hier wieder eintragen hieße, in beiden
        // aktiv zu sein (B16). Zurück geht es über einen Wechsel von dort.
        if let Some((_, label)) = self.transfer_target(course, person)? {
            return Err(CoreError::Data(format!(
                "Die Person ist gerade in {label}. Wechsle sie von dort zurück („In andere Lerngruppe wechseln …“)."
            )));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().savepoint()?;
        let start = left + Duration::days(1);
        let end = first_day - Duration::days(1);
        if start <= end {
            let id = crate::syncmeta::stable_id(&format!(
                "membership_pause|{course}|{person}|{}",
                d(&start)
            ));
            tx.execute(
                "INSERT INTO membership_pause(id, course, person, start, end) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET end = excluded.end",
                params![
                    id.to_string(),
                    course.to_string(),
                    person.to_string(),
                    d(&start),
                    d(&end)
                ],
            )?;
            record(
                &tx,
                &device,
                "membership_pause",
                &id,
                Some(&(course, person, d(&start), d(&end))),
            )?;
        }
        tx.execute(
            "UPDATE membership SET valid_to = NULL WHERE course = ?1 AND person = ?2",
            params![course.to_string(), person.to_string()],
        )?;
        record(
            &tx,
            &device,
            "membership_end",
            &person,
            Some(&(course, None::<String>)),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Pause aufheben (falsch eingetragen): Die Person gilt dann auch in dieser Zeit als Mitglied.
    pub fn delete_pause(
        &mut self,
        course: Uuid,
        person: Uuid,
        start: Date,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let id = crate::syncmeta::stable_id(&format!(
            "membership_pause|{course}|{person}|{}",
            d(&start)
        ));
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "DELETE FROM membership_pause WHERE course = ?1 AND person = ?2 AND start = ?3",
            params![course.to_string(), person.to_string(), d(&start)],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Diese Pause gibt es nicht.".into()));
        }
        record::<()>(&tx, &device, "membership_pause", &id, None)?;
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
        if self
            .pauses(course)?
            .get(&person)
            .is_some_and(|ps| ps.iter().any(|(s, _)| *s <= first_day))
        {
            return Err(CoreError::Data(
                "Der erste Tag liegt nach einer Pause. Hebe zuerst die Pause auf.".into(),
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

    /// Kurswechsel, Teilung, Zusammenlegung: Personen wechseln ab `first_day` aus `from` in `to`
    /// (dasselbe Schuljahr). Es bleibt dieselbe Person: In `from` endet die Mitgliedschaft am
    /// Vortag, in `to` beginnt sie am `first_day` (war sie dort schon und ist ausgetreten, kommt
    /// sie wieder, mit Pause dazwischen). Noten bleiben in `from`; das Notenbuch von `to` zeigt
    /// sie unter „vorher“. Rückgabe: Zahl der gewechselten Personen.
    pub fn transfer_members(
        &mut self,
        from: Uuid,
        to: Uuid,
        persons: &[Uuid],
        first_day: Date,
    ) -> Result<u32, CoreError> {
        if from == to {
            return Err(CoreError::Data("Ziel ist dieselbe Lerngruppe.".into()));
        }
        let year = |c: Uuid| -> Result<Option<String>, CoreError> {
            Ok(self
                .conn()
                .query_row(
                    "SELECT school_year FROM course WHERE id = ?1",
                    [c.to_string()],
                    |r| r.get(0),
                )
                .optional()?)
        };
        match (year(from)?, year(to)?) {
            (Some(a), Some(b)) if a == b => {}
            (Some(_), Some(_)) => {
                return Err(CoreError::Data(
                    "Wechsel nur innerhalb eines Schuljahres. Ins neue Schuljahr geht es über „Fortführen“.".into(),
                ))
            }
            _ => return Err(CoreError::Data("Lerngruppe nicht gefunden.".into())),
        }
        let last_day = first_day - Duration::days(1);
        let src: HashMap<Uuid, Member> = self
            .memberships(from)?
            .into_iter()
            .map(|m| (m.person_id, m))
            .collect();
        let dst: HashMap<Uuid, Member> = self
            .memberships(to)?
            .into_iter()
            .map(|m| (m.person_id, m))
            .collect();
        let src_pauses = self.pauses(from)?;
        // Erst alles prüfen, dann ändern: ein Fehler lässt alle Personen, wie sie sind
        for p in persons {
            let Some(m) = src.get(p) else {
                return Err(CoreError::Data(
                    "Person ist nicht in der Lerngruppe.".into(),
                ));
            };
            let name = format!("{} {}", m.first_name, m.last_name);
            if m.valid_from >= first_day {
                return Err(CoreError::Data(format!(
                    "{name}: Der Wechsel muss nach dem ersten Tag in der alten Lerngruppe liegen."
                )));
            }
            if m.valid_to.is_some_and(|t| t < last_day) {
                return Err(CoreError::Data(format!(
                    "{name} ist dort schon vorher ausgetreten. Trage sie in der neuen Lerngruppe direkt ein."
                )));
            }
            if src_pauses
                .get(p)
                .is_some_and(|ps| ps.iter().any(|(s, e)| *s <= last_day && last_day <= *e))
            {
                return Err(CoreError::Data(format!(
                    "{name}: Der Tag vor dem Wechsel liegt in einer Pause."
                )));
            }
            if let Some(t) = dst.get(p) {
                match t.valid_to {
                    None => {
                        return Err(CoreError::Data(format!(
                            "{name} ist schon in der neuen Lerngruppe."
                        )))
                    }
                    Some(l) if l >= first_day => {
                        return Err(CoreError::Data(format!(
                            "{name} ist am {} noch in der neuen Lerngruppe.",
                            d(&first_day)
                        )))
                    }
                    _ => {}
                }
            }
        }
        // Alles in einem Zug: Bricht ein Schritt ab, bleibt jede Person, wie sie war (C-Punkt,
        // zweite Runde: sonst fehlte sie nach einem Absturz in beiden Lerngruppen)
        self.conn().execute_batch("SAVEPOINT nokus_transfer")?;
        let res = self.transfer_apply(from, to, persons, first_day, last_day, &dst);
        match res {
            Ok(_) => self.conn().execute_batch("RELEASE nokus_transfer")?,
            Err(_) => self
                .conn()
                .execute_batch("ROLLBACK TO nokus_transfer; RELEASE nokus_transfer")?,
        }
        res
    }

    fn transfer_apply(
        &mut self,
        from: Uuid,
        to: Uuid,
        persons: &[Uuid],
        first_day: Date,
        last_day: Date,
        dst: &HashMap<Uuid, Member>,
    ) -> Result<u32, CoreError> {
        let mut n = 0;
        for p in persons {
            self.end_membership(from, *p, Some(last_day))?;
            if dst.contains_key(p) {
                self.rejoin_membership(to, *p, first_day)?;
            } else {
                let device = self.device_id()?;
                let tx = self.conn_mut().savepoint()?;
                let mid = crate::syncmeta::stable_id(&format!("membership|{p}|{to}"));
                tx.execute(
                    "INSERT INTO membership(id, person, course, valid_from, reason) VALUES (?1, ?2, ?3, ?4, 'transfer')",
                    params![mid.to_string(), p.to_string(), to.to_string(), d(&first_day)],
                )?;
                record(
                    &tx,
                    &device,
                    "membership",
                    &mid,
                    Some(&(p, to, d(&first_day))),
                )?;
                tx.commit()?;
            }
            n += 1;
        }
        Ok(n)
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

    /// Einträge einer Person, die zu einer Lerngruppe gehören (über Spalte `course`, die Stunde,
    /// die Leistung oder die Häkchen-Liste). Einträge aus anderen Lerngruppen oder dem Vorjahr
    /// zählen nicht (B17): Eine fortgeführte Person lässt sich in der neuen Gruppe löschen.
    pub fn person_entry_count_in(&self, course: Uuid, person: Uuid) -> Result<i64, CoreError> {
        let tables: Vec<(String, String)> = {
            let mut st = self.conn().prepare(
                "SELECT m.name, group_concat(c2.name, ',') FROM sqlite_master m
                 JOIN pragma_table_info(m.name) c ON c.name = 'person'
                 JOIN pragma_table_info(m.name) c2
                 WHERE m.type = 'table'
                   AND m.name NOT IN ('person', 'membership', 'membership_pause', 'seat', 'tombstone')
                 GROUP BY m.name",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut n = 0;
        for (t, cols) in tables {
            let has = |c: &str| cols.split(',').any(|x| x == c);
            let filter = if has("course") {
                "x.course = ?2"
            } else if has("lesson") {
                "x.lesson IN (SELECT id FROM lesson WHERE course = ?2)"
            } else if has("assessment") {
                "x.assessment IN (SELECT a.id FROM assessment a JOIN grade_node g ON g.id = a.node WHERE g.course = ?2)"
            } else if has("checklist") {
                "x.checklist IN (SELECT id FROM checklist WHERE course = ?2)"
            } else {
                // ohne Bezug zu einer Lerngruppe (z. B. zurückgestellte Löschung): gehört zur Person
                continue;
            };
            n += self.conn().query_row(
                &format!("SELECT count(*) FROM \"{t}\" x WHERE x.person = ?1 AND {filter}"),
                params![person.to_string(), course.to_string()],
                |r| r.get::<_, i64>(0),
            )?;
        }
        Ok(n)
    }

    /// Person aus einer Lerngruppe löschen, z. B. ein falsch erkannter Name nach dem Einlesen.
    /// Nur ohne Einträge; sonst austragen (`end_membership`). Ist die Person in keiner anderen
    /// Lerngruppe, wird sie ganz gelöscht. Der Abgleich überträgt das über Löschmarken.
    pub fn delete_person(&mut self, course: Uuid, person: Uuid) -> Result<(), CoreError> {
        if self.person_entry_count_in(course, person)? > 0 {
            return Err(CoreError::Data(
                "Zu dieser Person gibt es in dieser Lerngruppe schon Einträge. Trage sie stattdessen aus, dann bleiben die Einträge erhalten.".into(),
            ));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let (c, p) = (course.to_string(), person.to_string());
        tx.execute(
            "DELETE FROM membership_pause WHERE course = ?1 AND person = ?2",
            params![c, p],
        )?;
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
        let (last, first) = (
            crate::names::nfc(last.trim()),
            crate::names::nfc(first.trim()),
        );
        let (last, first) = (last.as_str(), first.as_str());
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

    /// Folgen eines Kurswechsels (B12–B17, Entscheidung 11.12.2026)
    #[test]
    fn folgen_eines_wechsels() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[11; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let a = s.create_course(y.id, "9a Deutsch", "", "", "").unwrap();
        let b = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        let g = s.create_course(y.id, "9a Geschichte", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(a.id, &[p("Anna"), p("Ben")], date!(2026 - 09 - 01))
            .unwrap();
        let ben = s.members(a.id, date!(2026 - 09 - 01)).unwrap()[1].person_id;
        let anna = s.members(a.id, date!(2026 - 09 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 01 - 20);
        // Ben auch in Geschichte, dort ausgetreten: kein Wechsel, zählt nirgends als „vorher“
        s.conn()
            .execute(
                "INSERT INTO membership(id, person, course, valid_from, valid_to, reason)
                 VALUES (?1, ?2, ?3, '2026-09-01', '2026-10-01', 'import')",
                params![
                    Uuid::now_v7().to_string(),
                    ben.to_string(),
                    g.id.to_string()
                ],
            )
            .unwrap();
        s.save_person_note(None, g.id, ben, date!(2026 - 09 - 20), "Geschichte-Notiz")
            .unwrap();

        // In 9a: Note und Notiz
        s.gradebook(a.id, 1, 0, today).unwrap();
        s.set_grade(a.id, 1, ben, Some("4")).unwrap();
        s.save_person_note(None, a.id, ben, date!(2026 - 10 - 05), "Elterngespräch")
            .unwrap();
        s.transfer_members(a.id, b.id, &[ben], date!(2026 - 11 - 02))
            .unwrap();

        // B13: 9a verlangt für Ben nichts mehr, Anna schon
        assert_eq!(
            s.moved_away(a.id, 1).unwrap().get(&ben).map(String::as_str),
            Some("9b Deutsch")
        );
        let check = s.closing_check(a.id, 1, today).unwrap();
        assert!(check.items.iter().all(|i| i.person != Some(ben)));
        assert!(check.items.iter().any(|i| i.person == Some(anna)));
        let row = s.gradebook(a.id, 1, 0, today).unwrap();
        assert!(!row
            .rows
            .iter()
            .find(|r| r.person_id == ben)
            .unwrap()
            .graded());

        // B12: Fehlen in 9a nach dem Wechsel zählt nicht
        let lesson = Uuid::now_v7();
        s.conn()
            .execute(
                "INSERT INTO lesson(id, course, date, start, end, periods, status)
                 VALUES (?1, ?2, '2026-11-10', '08:00', '09:30', '[1,2]', 'planned')",
                params![lesson.to_string(), a.id.to_string()],
            )
            .unwrap();
        s.conn()
            .execute(
                "INSERT INTO attendance(lesson, person, state) VALUES (?1, ?2, 'absent')",
                params![lesson.to_string(), ben.to_string()],
            )
            .unwrap();
        let t = s
            .absence_totals(a.id, date!(2026 - 08 - 01), date!(2027 - 01 - 31))
            .unwrap();
        assert!(t.get(&ben).is_none_or(|x| x.total == 0));

        // B15: 9b zeigt die Notiz aus 9a, nicht die aus Geschichte; bearbeiten nur in 9a
        let notes = s.person_notes(b.id, ben).unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].from.as_deref(), Some("9a Deutsch"));
        assert!(s
            .save_person_note(Some(notes[0].id), b.id, ben, date!(2026 - 10 - 05), "neu")
            .is_err());

        // B17: in 9b ohne Einträge, also löschbar, obwohl es in 9a Einträge gibt
        assert_eq!(s.person_entry_count_in(b.id, ben).unwrap(), 0);
        assert!(s.person_entry_count_in(a.id, ben).unwrap() > 0);
        // letzter Tag vor „Mitglied ab“ geht nicht
        assert!(s
            .end_membership(b.id, ben, Some(date!(2026 - 10 - 01)))
            .is_err());

        // B16: „Wieder eintragen“ in 9a geht nicht, solange Ben in 9b ist …
        assert!(s
            .rejoin_membership(a.id, ben, date!(2026 - 12 - 01))
            .is_err());
        // … „Austritt zurücknehmen“ in 9a macht den Wechsel rückgängig
        s.end_membership(a.id, ben, None).unwrap();
        assert!(!s
            .members(b.id, date!(2026 - 11 - 10))
            .unwrap()
            .iter()
            .any(|m| m.person_id == ben));
        assert!(s.moved_away(a.id, 1).unwrap().is_empty());

        // B14: Wechsel zum Halbjahr – Jahresnote mit der Halbjahresnote aus 9a
        s.transfer_members(a.id, b.id, &[ben], date!(2027 - 02 - 01))
            .unwrap();
        let yo = s.year_overview(b.id, date!(2027 - 06 - 01)).unwrap();
        let r = yo.rows.iter().find(|r| r.person == ben).unwrap();
        assert_eq!(r.half1.as_deref(), Some("4"));
    }

    #[test]
    fn gehen_und_wiederkommen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[9; 32]).unwrap();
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
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p("Anna"), p("Ben")], date!(2026 - 09 - 01))
            .unwrap();
        let ben = s.members(c.id, date!(2026 - 09 - 01)).unwrap()[1].person_id;
        // Ohne Austritt kein Wiedereintritt
        assert!(s
            .rejoin_membership(c.id, ben, date!(2026 - 11 - 01))
            .is_err());
        // Ben geht am 30.09. und kommt am 02.11. wieder
        s.end_membership(c.id, ben, Some(date!(2026 - 09 - 30)))
            .unwrap();
        assert!(s
            .rejoin_membership(c.id, ben, date!(2026 - 09 - 30))
            .is_err());
        s.rejoin_membership(c.id, ben, date!(2026 - 11 - 02))
            .unwrap();
        let n = |s: &Store, on| s.members(c.id, on).unwrap().len();
        assert_eq!(n(&s, date!(2026 - 09 - 30)), 2);
        assert_eq!(n(&s, date!(2026 - 10 - 15)), 1, "in der Pause nicht dabei");
        assert_eq!(n(&s, date!(2026 - 11 - 02)), 2);
        assert_eq!(
            s.pauses(c.id).unwrap()[&ben],
            vec![(date!(2026 - 10 - 01), date!(2026 - 11 - 01))]
        );
        // Im Halbjahr dabei (nicht durchgehend pausiert), nur im Oktober nicht
        assert_eq!(
            s.members_between(c.id, date!(2026 - 08 - 01), date!(2027 - 01 - 31))
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            s.members_between(c.id, date!(2026 - 10 - 05), date!(2026 - 10 - 20))
                .unwrap()
                .len(),
            1
        );

        // Notenbuch: Pause steht in der Zeile, Leistung darin ist in der Prüfliste nicht fällig
        let today = date!(2027 - 01 - 20);
        let book = s.gradebook(c.id, 1, 0, today).unwrap();
        let row = book.rows.iter().find(|r| r.person_id == ben).unwrap();
        assert_eq!(row.pauses.len(), 1);
        assert_eq!(row.left, None);
        let node = book
            .nodes
            .iter()
            .find(|n| n.kind == crate::grades::NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(
                node,
                "KA Oktober",
                date!(2026 - 10 - 20),
                crate::grades::Scale::GradesTendency,
            )
            .unwrap();
        let check = s.closing_check(c.id, 1, today).unwrap();
        assert!(!check
            .items
            .iter()
            .any(|i| i.person == Some(ben) && i.assessment == Some(ka)));
        assert!(check
            .items
            .iter()
            .any(|i| i.person != Some(ben) && i.assessment == Some(ka)));

        // Austritt in der Pause geht nicht; danach fallen spätere Pausen weg
        assert!(s
            .end_membership(c.id, ben, Some(date!(2026 - 10 - 10)))
            .is_err());
        assert!(s
            .start_membership(c.id, ben, date!(2026 - 10 - 15))
            .is_err());
        s.end_membership(c.id, ben, Some(date!(2026 - 09 - 30)))
            .unwrap();
        assert!(s.pauses(c.id).unwrap().is_empty());
        // Pause aufheben
        s.rejoin_membership(c.id, ben, date!(2026 - 11 - 02))
            .unwrap();
        s.delete_pause(c.id, ben, date!(2026 - 10 - 01)).unwrap();
        assert_eq!(n(&s, date!(2026 - 10 - 15)), 2);
        assert!(s.delete_pause(c.id, ben, date!(2026 - 10 - 01)).is_err());
        // Auskunft nennt Pausen
        s.end_membership(c.id, ben, Some(date!(2026 - 09 - 30)))
            .unwrap();
        s.rejoin_membership(c.id, ben, date!(2026 - 11 - 02))
            .unwrap();
        assert_eq!(s.person_report(c.id, ben).unwrap().pauses.len(), 1);
    }

    #[test]
    fn kurswechsel_mit_verlauf() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[10; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let a = s.create_course(y.id, "9a Deutsch", "", "", "").unwrap();
        let b = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(a.id, &[p("Anna"), p("Ben")], date!(2026 - 09 - 01))
            .unwrap();
        s.add_people(b.id, &[p("Cem")], date!(2026 - 09 - 01))
            .unwrap();
        let ben = s.members(a.id, date!(2026 - 09 - 01)).unwrap()[1].person_id;
        let today = date!(2027 - 01 - 20);

        // In 9a eine Klassenarbeit mit Note für Ben
        let book = s.gradebook(a.id, 1, 0, today).unwrap();
        let node = book
            .nodes
            .iter()
            .find(|n| n.kind == crate::grades::NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(
                node,
                "KA 1",
                date!(2026 - 10 - 01),
                crate::grades::Scale::GradesTendency,
            )
            .unwrap();
        s.set_score(ka, ben, "2-", crate::grades::ScoreStatus::Value)
            .unwrap();

        // Ungültige Wechsel
        assert!(s
            .transfer_members(a.id, a.id, &[ben], date!(2026 - 11 - 02))
            .is_err());
        assert!(s
            .transfer_members(a.id, b.id, &[ben], date!(2026 - 09 - 01))
            .is_err());
        let other_year = s
            .create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let z = s
            .create_course(other_year.id, "10a Deutsch", "", "", "")
            .unwrap();
        assert!(s
            .transfer_members(a.id, z.id, &[ben], date!(2026 - 11 - 02))
            .is_err());

        // Ben wechselt am 02.11. nach 9b: dieselbe Person, in 9a bis 01.11.
        assert_eq!(
            s.transfer_members(a.id, b.id, &[ben], date!(2026 - 11 - 02))
                .unwrap(),
            1
        );
        assert_eq!(s.members(a.id, date!(2026 - 11 - 02)).unwrap().len(), 1);
        let in_b = s.members(b.id, date!(2026 - 11 - 02)).unwrap();
        assert!(in_b.iter().any(|m| m.person_id == ben));
        assert!(!s
            .members(b.id, date!(2026 - 11 - 01))
            .unwrap()
            .iter()
            .any(|m| m.person_id == ben));
        // Zweimal geht nicht
        assert!(s
            .transfer_members(a.id, b.id, &[ben], date!(2026 - 11 - 02))
            .is_err());

        // Notenbuch 9b: Ben mit „vorher in 9a“, Note und KA 1
        let bb = s.gradebook(b.id, 1, 0, today).unwrap();
        let row = bb.rows.iter().find(|r| r.person_id == ben).unwrap();
        assert_eq!(row.joined, Some(date!(2026 - 11 - 02)));
        assert_eq!(row.earlier.len(), 1);
        let e = &row.earlier[0];
        assert_eq!(e.course_label, "9a Deutsch");
        assert_eq!(e.left, date!(2026 - 11 - 01));
        assert_eq!(e.entries.len(), 1);
        assert_eq!(e.entries[0].2, "2-");
        // Cem hat keinen Verweis; 9a selbst zeigt Ben ohne Verweis bis 01.11.
        assert!(bb
            .rows
            .iter()
            .all(|r| r.person_id == ben || r.earlier.is_empty()));
        let ab = s.gradebook(a.id, 1, 0, today).unwrap();
        let in_a = ab.rows.iter().find(|r| r.person_id == ben).unwrap();
        assert_eq!(in_a.left, Some(date!(2026 - 11 - 01)));
        assert!(in_a.earlier.is_empty());
        // Im 2. Halbjahr kein Verweis mehr
        let b2 = s.gradebook(b.id, 2, 0, date!(2027 - 03 - 01)).unwrap();
        assert!(b2.rows.iter().all(|r| r.earlier.is_empty()));

        // Zurück nach 9a am 01.12.: Wiedereintritt mit Pause in 9a
        s.transfer_members(b.id, a.id, &[ben], date!(2026 - 12 - 01))
            .unwrap();
        assert_eq!(
            s.pauses(a.id).unwrap()[&ben],
            vec![(date!(2026 - 11 - 02), date!(2026 - 11 - 30))]
        );
        // 9a zeigt jetzt die Zeit in 9b unter „vorher“
        let ab = s.gradebook(a.id, 1, 0, today).unwrap();
        let in_a = ab.rows.iter().find(|r| r.person_id == ben).unwrap();
        assert_eq!(in_a.earlier.len(), 1);
        assert_eq!(in_a.earlier[0].course_label, "9b Deutsch");
        assert_eq!(in_a.earlier[0].left, date!(2026 - 11 - 30));
    }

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
