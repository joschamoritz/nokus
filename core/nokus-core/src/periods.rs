//! Zeiträume: Halbjahre und Quartale, für das ganze Schuljahr oder abweichend je Lerngruppe
//! (Datenmodell „Period“: z. B. Q2 mit Notenschluss im Januar und Schuljahresende vor dem Abitur).
//! Quartale sind Zwischenstände desselben Notenbaums, keine eigenen Bäume.

use std::collections::HashMap;

use rusqlite::params;
use time::Date;
use uuid::Uuid;

use crate::setup::{d, pd, pu, record};
use crate::store::Store;
use crate::CoreError;

/// Zeile der Tabelle `period`: Art, Nummer, Beginn, Ende, Lerngruppe (leer = Schuljahr).
type PeriodRow = (String, i64, Date, Date, Option<Uuid>);

/// Wirksame Zeiträume einer Lerngruppe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Periods {
    pub halves: [(Date, Date); 2],
    /// Letzter Tag des 1. bzw. 3. Quartals; `None`, solange keine Grenze festgelegt ist
    pub quarter_split: Option<[Date; 2]>,
    /// Halbjahre weichen für diese Lerngruppe vom Schuljahr ab
    pub course_specific: bool,
}

impl Periods {
    /// Zeitraum eines Teils: `part` 0 = ganzes Halbjahr, 1 = erstes, 2 = zweites Quartal darin.
    pub fn range(&self, half: u8, part: u8) -> Option<(Date, Date)> {
        let (s, e) = *self.halves.get(half.checked_sub(1)? as usize)?;
        match part {
            0 => Some((s, e)),
            1 | 2 => {
                let split = self.quarter_split?[half as usize - 1];
                if part == 1 {
                    Some((s, split))
                } else {
                    Some((split.next_day()?, e))
                }
            }
            _ => None,
        }
    }
}

fn data(m: &str) -> CoreError {
    CoreError::Data(m.into())
}

impl Store {
    fn period_rows(&self, school_year: Uuid) -> Result<Vec<PeriodRow>, CoreError> {
        let mut st = self
            .conn()
            .prepare("SELECT kind, idx, start, end, course FROM period WHERE school_year = ?1")?;
        let rows = st.query_map([school_year.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        rows.map(|row| {
            let (kind, idx, s, e, c) = row?;
            Ok((kind, idx, pd(&s)?, pd(&e)?, c.map(|c| pu(&c)).transpose()?))
        })
        .collect()
    }

    fn course_year(&self, course: Uuid) -> Result<Uuid, CoreError> {
        let y: String = self.conn().query_row(
            "SELECT school_year FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        pu(&y)
    }

    /// Wirksame Halbjahre und Quartale einer Lerngruppe (eigene vor allgemeinen).
    pub fn periods_for(&self, course: Uuid) -> Result<Periods, CoreError> {
        let rows = self.period_rows(self.course_year(course)?)?;
        let pick = |kind: &str, idx: i64| {
            rows.iter()
                .find(|r| r.0 == kind && r.1 == idx && r.4 == Some(course))
                .or_else(|| {
                    rows.iter()
                        .find(|r| r.0 == kind && r.1 == idx && r.4.is_none())
                })
        };
        let h1 = pick("half", 1).ok_or_else(|| data("Halbjahresgrenzen fehlen."))?;
        let h2 = pick("half", 2).ok_or_else(|| data("Halbjahresgrenzen fehlen."))?;
        let course_specific = rows.iter().any(|r| r.0 == "half" && r.4 == Some(course));
        // Quartale gehören zu den Halbjahren derselben Ebene
        let scope = if course_specific { Some(course) } else { None };
        let q = |idx: i64| {
            rows.iter()
                .find(|r| r.0 == "quarter" && r.1 == idx && r.4 == scope)
                .map(|r| r.3)
        };
        let quarter_split = match (q(1), q(3)) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        };
        Ok(Periods {
            halves: [(h1.2, h1.3), (h2.2, h2.3)],
            quarter_split,
            course_specific,
        })
    }

    /// Halbjahre und Quartale des Schuljahres (ohne Abweichungen einzelner Lerngruppen).
    pub fn school_periods(&self, school_year: Uuid) -> Result<Periods, CoreError> {
        let rows = self.period_rows(school_year)?;
        let get = |kind: &str, idx: i64| {
            rows.iter()
                .find(|r| r.0 == kind && r.1 == idx && r.4.is_none())
        };
        let h1 = get("half", 1).ok_or_else(|| data("Halbjahresgrenzen fehlen."))?;
        let h2 = get("half", 2).ok_or_else(|| data("Halbjahresgrenzen fehlen."))?;
        let quarter_split = match (get("quarter", 1), get("quarter", 3)) {
            (Some(a), Some(b)) => Some([a.3, b.3]),
            _ => None,
        };
        Ok(Periods {
            halves: [(h1.2, h1.3), (h2.2, h2.3)],
            quarter_split,
            course_specific: false,
        })
    }

    /// Letzter Unterrichtstag je Lerngruppe mit eigenem Schuljahresende.
    pub(crate) fn course_year_ends(
        &self,
        school_year: Uuid,
    ) -> Result<HashMap<Uuid, Date>, CoreError> {
        Ok(self
            .period_rows(school_year)?
            .into_iter()
            .filter(|r| r.0 == "half" && r.1 == 2)
            .filter_map(|r| r.4.map(|c| (c, r.3)))
            .collect())
    }

    /// Legt Halbjahre (und optional Quartalsgrenzen) fest – für das Schuljahr (`course` = None)
    /// oder abweichend für eine Lerngruppe. `quarter_split`: letzter Tag des 1. und des 3. Quartals.
    /// Danach werden die Stunden abgeglichen (kürzeres Schuljahr → spätere Stunden entfallen).
    pub fn set_periods(
        &mut self,
        school_year: Uuid,
        course: Option<Uuid>,
        halves: [(Date, Date); 2],
        quarter_split: Option<[Date; 2]>,
    ) -> Result<(), CoreError> {
        let [(s1, e1), (s2, e2)] = halves;
        if !(s1 <= e1 && e1 < s2 && s2 <= e2) {
            return Err(data("Die Halbjahre müssen nacheinander liegen."));
        }
        if let Some([a, b]) = quarter_split {
            if !(s1 <= a && a < e1 && s2 <= b && b < e2) {
                return Err(data(
                    "Die Quartalsgrenze muss innerhalb des Halbjahres liegen.",
                ));
            }
        }
        let year = self
            .school_years()?
            .into_iter()
            .find(|y| y.id == school_year)
            .ok_or_else(|| data("Schuljahr nicht gefunden."))?;
        if s1 < year.start || e2 > year.end {
            return Err(data("Die Zeiträume müssen im Schuljahr liegen."));
        }
        let device = self.device_id()?;
        let scope = course.map(|c| c.to_string());
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "DELETE FROM period WHERE school_year = ?1 AND kind IN ('half', 'quarter') AND course IS ?2",
            params![school_year.to_string(), scope],
        )?;
        let mut rows: Vec<(&str, i64, Date, Date)> = vec![("half", 1, s1, e1), ("half", 2, s2, e2)];
        if let Some([a, b]) = quarter_split {
            rows.extend([
                ("quarter", 1, s1, a),
                ("quarter", 2, a.next_day().unwrap_or(a), e1),
                ("quarter", 3, s2, b),
                ("quarter", 4, b.next_day().unwrap_or(b), e2),
            ]);
        }
        for (kind, idx, s, e) in rows {
            let id = crate::syncmeta::stable_id(&format!(
                "period|{school_year}|{}|{kind}|{idx}",
                scope.as_deref().unwrap_or("global")
            ));
            tx.execute(
                "INSERT INTO period(id, school_year, kind, idx, start, end, course) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id.to_string(), school_year.to_string(), kind, idx, d(&s), d(&e), scope],
            )?;
            record(
                &tx,
                &device,
                "period",
                &id,
                Some(&(kind, idx, d(&s), d(&e), &scope)),
            )?;
        }
        tx.commit()?;
        self.apply_schedule(&year, year.start)?;
        Ok(())
    }

    /// Entfernt die abweichenden Zeiträume einer Lerngruppe (dann gelten die des Schuljahres).
    pub fn clear_course_periods(&mut self, course: Uuid) -> Result<(), CoreError> {
        let y = self.course_year(course)?;
        self.conn()
            .execute("DELETE FROM period WHERE course = ?1", [course.to_string()])?;
        let year = self
            .school_years()?
            .into_iter()
            .find(|s| s.id == y)
            .ok_or_else(|| data("Schuljahr nicht gefunden."))?;
        self.apply_schedule(&year, year.start)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::schedule::Slot;
    use time::macros::{date, time};
    use time::Weekday;

    #[test]
    fn q2_mit_kuerzerem_schuljahr_und_quartale() {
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
        let q2 = s
            .create_course(y.id, "Q2 Geschichte Z2", "", "", "")
            .unwrap();
        let d9 = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        let slot = |c: Uuid| Slot {
            id: Uuid::now_v7(),
            course_id: c,
            weekday: Weekday::Monday,
            start: time!(9:45),
            end: time!(11:15),
            periods: vec![3, 4],
            pattern: WeekPattern::All,
            room: "C104".into(),
        };
        s.save_timetable(
            y.id,
            date!(2026 - 11 - 02),
            &[slot(q2.id), slot(d9.id)],
            "t",
        )
        .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 02)).unwrap();
        let mondays_may = date!(2027 - 05 - 10);
        assert_eq!(s.lessons_on(mondays_may).unwrap().len(), 2);

        // Ohne Quartalsgrenze keine Quartale
        let p = s.periods_for(q2.id).unwrap();
        assert!(!p.course_specific && p.quarter_split.is_none());
        assert_eq!(p.range(1, 1), None);

        // Q2: Notenschluss 1. Hj. im Januar, Unterricht bis 23.04.
        s.set_periods(
            y.id,
            Some(q2.id),
            [
                (date!(2026 - 08 - 01), date!(2027 - 01 - 15)),
                (date!(2027 - 01 - 18), date!(2027 - 04 - 23)),
            ],
            Some([date!(2026 - 10 - 31), date!(2027 - 03 - 05)]),
        )
        .unwrap();
        let p = s.periods_for(q2.id).unwrap();
        assert!(p.course_specific);
        assert_eq!(
            p.range(2, 2),
            Some((date!(2027 - 03 - 06), date!(2027 - 04 - 23)))
        );
        // Nach dem Q2-Ende keine Q2-Stunden mehr, die 9b bleibt
        let after = s.lessons_on(mondays_may).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].course_id, d9.id);
        assert_eq!(s.half_range(q2.id, 1).unwrap().1, date!(2027 - 01 - 15));
        assert_eq!(s.half_range(d9.id, 1).unwrap().1, date!(2027 - 01 - 31));

        // Allgemeine Quartale für alle anderen
        s.set_periods(
            y.id,
            None,
            [
                (date!(2026 - 08 - 01), date!(2027 - 01 - 31)),
                (date!(2027 - 02 - 01), date!(2027 - 07 - 31)),
            ],
            Some([date!(2026 - 11 - 13), date!(2027 - 04 - 16)]),
        )
        .unwrap();
        assert_eq!(
            s.periods_for(d9.id).unwrap().range(1, 1),
            Some((date!(2026 - 08 - 01), date!(2026 - 11 - 13)))
        );
        assert!(s
            .set_periods(
                y.id,
                None,
                [
                    (date!(2026 - 08 - 01), date!(2027 - 01 - 31)),
                    (date!(2027 - 02 - 01), date!(2027 - 07 - 31)),
                ],
                Some([date!(2027 - 03 - 01), date!(2027 - 04 - 16)]),
            )
            .is_err());

        // Zurück auf das Schuljahr: Q2-Stunden im Mai wieder da
        s.clear_course_periods(q2.id).unwrap();
        assert_eq!(s.lessons_on(mondays_may).unwrap().len(), 2);
    }
}
