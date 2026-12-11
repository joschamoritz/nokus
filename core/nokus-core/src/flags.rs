//! Notenvermerke je Person und Halbjahr, Noten42-Spalte je Klausur und zurückgestellte Löschung
//! (Entscheidungen vom 10.12.2026, Format 25).
//!
//! - „In diesem Halbjahr nicht benotet“ (`ungraded`): Gast, Austausch. Die Person bleibt in
//!   Anwesenheit und Sitzplan, fällt aber aus Prüfliste und Noten42-Export.
//! - „mündlich“ (`oral`): Oberstufe ohne Klausuren. Klausuren entfallen in Prüfliste und Export,
//!   der Vorschlag rechnet nur mit der Sonstigen Mitarbeit.
//! - Noten42-Spalte einer Klausur: nach Datum (Vorgabe), K1, K2 oder keine.
//! - Löschung zurückstellen: bis zu einem Datum, mit Grund; danach gilt die Frist wieder.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::setup::{d, pd, pu, record};
use crate::store::Store;
use crate::CoreError;

/// Art eines Notenvermerks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum GradeFlag {
    Ungraded,
    Oral,
}

impl GradeFlag {
    pub fn as_str(self) -> &'static str {
        match self {
            GradeFlag::Ungraded => "ungraded",
            GradeFlag::Oral => "oral",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ungraded" => Some(GradeFlag::Ungraded),
            "oral" => Some(GradeFlag::Oral),
            _ => None,
        }
    }
}

/// Zurückgestellte Löschung einer Person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetentionHold {
    pub person_id: Uuid,
    pub last_name: String,
    pub first_name: String,
    pub until: Date,
    pub reason: String,
    /// `until` ist erreicht: Die Frist gilt wieder
    pub expired: bool,
}

fn data(m: impl Into<String>) -> CoreError {
    CoreError::Data(m.into())
}

impl Store {
    /// Notenvermerk setzen oder entfernen.
    pub fn set_grade_flag(
        &mut self,
        course: Uuid,
        half: u8,
        person: Uuid,
        flag: GradeFlag,
        on: bool,
    ) -> Result<(), CoreError> {
        if !(1..=2).contains(&half) {
            return Err(data("Halbjahr 1 oder 2."));
        }
        let device = self.device_id()?;
        let key = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("grade_flag|{course}|{half}|{person}|{}", flag.as_str()).as_bytes(),
        );
        let tx = self.conn_mut().transaction()?;
        if on {
            tx.execute(
                "INSERT OR IGNORE INTO grade_flag(course, half, person, kind) VALUES (?1, ?2, ?3, ?4)",
                params![course.to_string(), half, person.to_string(), flag.as_str()],
            )?;
            record(&tx, &device, "grade_flag", &key, Some(&1))?;
        } else {
            tx.execute(
                "DELETE FROM grade_flag WHERE course = ?1 AND half = ?2 AND person = ?3 AND kind = ?4",
                params![course.to_string(), half, person.to_string(), flag.as_str()],
            )?;
            record::<()>(&tx, &device, "grade_flag", &key, None)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Notenvermerke eines Halbjahres je Person.
    pub fn grade_flags(
        &self,
        course: Uuid,
        half: u8,
    ) -> Result<HashMap<Uuid, HashSet<GradeFlag>>, CoreError> {
        let mut st = self
            .conn()
            .prepare("SELECT person, kind FROM grade_flag WHERE course = ?1 AND half = ?2")?;
        let rows = st.query_map(params![course.to_string(), half], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out: HashMap<Uuid, HashSet<GradeFlag>> = HashMap::new();
        for row in rows {
            let (p, k) = row?;
            if let Some(f) = GradeFlag::parse(&k) {
                out.entry(pu(&p)?).or_default().insert(f);
            }
        }
        Ok(out)
    }

    /// Noten42-Spalte einer Klausur: 0 = nach Datum, 1 = K1, 2 = K2, 3 = keine.
    pub fn set_assessment_n42(&mut self, assessment: Uuid, slot: u8) -> Result<(), CoreError> {
        if slot > 3 {
            return Err(data("Noten42-Spalte: nach Datum, K1, K2 oder keine."));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE assessment SET n42 = ?2 WHERE id = ?1",
            params![assessment.to_string(), slot],
        )?;
        if n == 0 {
            return Err(data("Leistung nicht gefunden."));
        }
        record(&tx, &device, "assessment", &assessment, Some(&slot))?;
        tx.commit()?;
        Ok(())
    }

    /// Noten42-Spalte einer Klausur (0 = nach Datum).
    pub fn assessment_n42(&self, assessment: Uuid) -> Result<u8, CoreError> {
        Ok(self.conn().query_row(
            "SELECT n42 FROM assessment WHERE id = ?1",
            [assessment.to_string()],
            |r| r.get(0),
        )?)
    }

    /// Löschung einer Person zurückstellen bis `until` (Grund ist Pflicht); `None` hebt es auf.
    pub fn set_retention_hold(
        &mut self,
        person: Uuid,
        until: Option<Date>,
        reason: &str,
        today: Date,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let key = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("retention_hold|{person}").as_bytes(),
        );
        let reason = reason.trim();
        if let Some(u) = until {
            if u <= today {
                return Err(data("Das Datum muss in der Zukunft liegen."));
            }
            if reason.is_empty() {
                return Err(data(
                    "Bitte einen Grund angeben, z. B. „Widerspruch gegen die Zeugnisnote“.",
                ));
            }
        }
        let tx = self.conn_mut().transaction()?;
        match until {
            Some(u) => {
                tx.execute(
                    "INSERT INTO retention_hold(person, until, reason) VALUES (?1, ?2, ?3)
                     ON CONFLICT(person) DO UPDATE SET until = excluded.until, reason = excluded.reason",
                    params![person.to_string(), d(&u), reason],
                )?;
                record(&tx, &device, "retention_hold", &key, Some(&1))?;
            }
            None => {
                tx.execute(
                    "DELETE FROM retention_hold WHERE person = ?1",
                    [person.to_string()],
                )?;
                record::<()>(&tx, &device, "retention_hold", &key, None)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Zurückgestellte Löschung einer Person, falls vorhanden.
    pub fn retention_hold(&self, person: Uuid) -> Result<Option<(Date, String)>, CoreError> {
        let row: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT until, reason FROM retention_hold WHERE person = ?1",
                [person.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(u, r)| Ok((pd(&u)?, r))).transpose()
    }

    /// Alle zurückgestellten Löschungen, früheste zuerst.
    pub fn retention_holds(&self, today: Date) -> Result<Vec<RetentionHold>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT h.person, p.last_name, p.first_name, h.until, h.reason
               FROM retention_hold h JOIN person p ON p.id = h.person
              ORDER BY h.until, nokus_name_key(p.last_name), nokus_name_key(p.first_name)",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (p, last, first, until, reason) = row?;
            let until = pd(&until)?;
            out.push(RetentionHold {
                person_id: pu(&p)?,
                last_name: last,
                first_name: first,
                until,
                reason,
                expired: until <= today,
            });
        }
        Ok(out)
    }

    /// Personen, deren Löschung heute noch zurückgestellt ist.
    pub(crate) fn held_persons(&self, today: Date) -> Result<HashSet<String>, CoreError> {
        let mut st = self
            .conn()
            .prepare("SELECT person FROM retention_hold WHERE until > ?1")?;
        let rows = st.query_map([d(&today)], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::closing::ClosingKind;
    use crate::grades::{Scale, ScoreStatus};
    use crate::setup::ImportPerson;
    use time::macros::date;

    #[test]
    fn teilnoten_muendlich_und_nicht_benotet() {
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
        s.set_periods(
            y.id,
            None,
            [
                (date!(2026 - 08 - 01), date!(2027 - 01 - 31)),
                (date!(2027 - 02 - 01), date!(2027 - 07 - 31)),
            ],
            None,
        )
        .unwrap();
        let c = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        let p = |l: &str, f: &str| ImportPerson {
            last_name: l.into(),
            first_name: f.into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(
            c.id,
            &[p("Muster", "Anna"), p("Gast", "Gina")],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let today = date!(2027 - 01 - 20);
        let members = s.members(c.id, today).unwrap();
        let id = |f: &str| {
            members
                .iter()
                .find(|m| m.first_name == f)
                .unwrap()
                .person_id
        };
        let (anna, gina) = (id("Anna"), id("Gina"));
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let klaus = b.nodes.iter().find(|n| n.label == "Klausuren").unwrap().id;
        let k = s
            .add_assessment(klaus, "Klausur 1", date!(2026 - 10 - 01), Scale::Points)
            .unwrap();
        s.set_score(k, anna, "6", ScoreStatus::Value).unwrap();

        // Prüfliste meldet fehlende Teilnoten
        let check = s.closing_check(c.id, 1, today).unwrap();
        let part = |check: &crate::closing::ClosingCourse, p: Uuid| {
            check
                .items
                .iter()
                .find(|i| i.person == Some(p) && i.kind == ClosingKind::PartMissing)
                .map(|i| i.detail.clone())
        };
        let d = part(&check, anna).unwrap();
        assert!(d.contains("SoMi") && d.contains("KG"), "{d}");

        // Gesetzte SoMi-Note zählt im Vorschlag: (12 + 6) / 2 = 9 Punkte
        s.set_part_grade(c.id, 1, "somi", anna, Some("12")).unwrap();
        let row = |s: &mut Store| {
            s.gradebook(c.id, 1, 0, today)
                .unwrap()
                .rows
                .into_iter()
                .find(|r| r.person_id == anna)
                .unwrap()
        };
        let r = row(&mut s);
        assert_eq!(r.proposal.unwrap().label, "9");
        assert!(r
            .evaluation
            .explanation
            .iter()
            .any(|l| l.contains("von Hand gesetzt 12")));

        // mündlich: nur Sonstige Mitarbeit; KG wird nicht mehr verlangt, Klausur nicht fällig
        s.set_grade_flag(c.id, 1, anna, GradeFlag::Oral, true)
            .unwrap();
        let r = row(&mut s);
        assert!(r.oral);
        assert_eq!(r.proposal.unwrap().label, "12");
        let check = s.closing_check(c.id, 1, today).unwrap();
        assert!(part(&check, anna).is_none());

        // Gina ohne Werte: offen; nicht benotet: nichts mehr in der Prüfliste, kein Vorschlag
        assert!(s
            .closing_check(c.id, 1, today)
            .unwrap()
            .items
            .iter()
            .any(|i| i.person == Some(gina)));
        s.set_grade_flag(c.id, 1, gina, GradeFlag::Ungraded, true)
            .unwrap();
        let check = s.closing_check(c.id, 1, today).unwrap();
        assert!(!check.items.iter().any(|i| i.person == Some(gina)));
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let g = b.rows.iter().find(|r| r.person_id == gina).unwrap();
        assert!(g.ungraded && g.proposal.is_none());
        // Vermerk gilt nur für dieses Halbjahr
        assert!(s.grade_flags(c.id, 2).unwrap().is_empty());
        s.set_grade_flag(c.id, 1, gina, GradeFlag::Ungraded, false)
            .unwrap();
        assert!(!s.grade_flags(c.id, 1).unwrap().contains_key(&gina));
    }
}
