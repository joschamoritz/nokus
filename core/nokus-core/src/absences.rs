//! Fehlzeiten pflegen (Datenmodell „Attendance“): entschuldigt ja/nein/offen je Fehlen,
//! Übersicht je Person. **Kein Feld für Gründe oder Atteste** (Anlage 3 VO-DV I, Fußnote:
//! medizinische Gutachten und Atteste dürfen nicht automatisiert verarbeitet werden).

use std::collections::HashMap;

use rusqlite::params;
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::setup::{d, pd, pu, record};
use crate::store::Store;
use crate::CoreError;

/// Entschuldigt-Status eines Fehlens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Excused {
    Open,
    Yes,
    No,
}

impl Excused {
    pub fn as_str(self) -> &'static str {
        match self {
            Excused::Open => "open",
            Excused::Yes => "yes",
            Excused::No => "no",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Excused::Open),
            "yes" => Some(Excused::Yes),
            "no" => Some(Excused::No),
            _ => None,
        }
    }
}

/// Ein Fehlen (eine Stunde, ggf. Doppelstunde).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AbsenceEntry {
    pub lesson: Uuid,
    pub date: Date,
    pub start: String,
    /// Einzelstunden
    pub periods: u32,
    pub excused: Excused,
}

/// Summen je Person (in Einzelstunden).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AbsenceTotals {
    pub total: u32,
    pub excused: u32,
    pub unexcused: u32,
    pub open: u32,
}

fn count(missed: &str, periods: &str) -> u32 {
    let n = |s: &str| {
        serde_json::from_str::<Vec<u8>>(s)
            .map(|v| v.len())
            .unwrap_or(0)
    };
    match n(missed) {
        0 => n(periods) as u32,
        k => k as u32,
    }
}

/// SQL-Zusatz für Fehlen (`a` = attendance, `l` = lesson): nur Stunden, in denen die Person
/// Mitglied war und nicht pausierte. Fehlen nach einem Wechsel oder in einer Pause zählt hier nicht
/// (B12, zweite Runde) – es ist in der Stunde ja auch nicht mehr zu sehen.
pub(crate) const IN_MEMBERSHIP: &str = "AND EXISTS (SELECT 1 FROM membership mm
    WHERE mm.course = l.course AND mm.person = a.person AND l.date >= mm.valid_from
      AND (mm.valid_to IS NULL OR l.date <= mm.valid_to))
  AND NOT EXISTS (SELECT 1 FROM membership_pause pp
    WHERE pp.course = l.course AND pp.person = a.person AND l.date >= pp.start AND l.date <= pp.end)";

impl Store {
    /// Entschuldigt-Status eines Fehlens setzen.
    pub fn set_excused(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        excused: Excused,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE attendance SET excused = ?3 WHERE lesson = ?1 AND person = ?2 AND state = 'absent'",
            params![lesson.to_string(), person.to_string(), excused.as_str()],
        )?;
        if n == 0 {
            return Err(CoreError::Data(
                "Die Person fehlt in dieser Stunde nicht.".into(),
            ));
        }
        let key = Uuid::new_v5(&Uuid::NAMESPACE_OID, format!("{lesson}{person}").as_bytes());
        record(
            &tx,
            &device,
            "attendance_excused",
            &key,
            Some(&excused.as_str()),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Alle Fehlen einer Person in einer Lerngruppe im Zeitraum, chronologisch.
    pub fn absence_entries(
        &self,
        course: Uuid,
        person: Uuid,
        start: Date,
        end: Date,
    ) -> Result<Vec<AbsenceEntry>, CoreError> {
        let mut st = self.conn().prepare(&format!(
            "SELECT l.id, l.date, l.start, a.periods_missed, l.periods, a.excused
             FROM attendance a JOIN lesson l ON l.id = a.lesson
             WHERE l.course = ?1 AND a.person = ?2 AND a.state = 'absent' AND l.status NOT IN ('cancelled', 'moved') AND l.date >= ?3 AND l.date <= ?4 {IN_MEMBERSHIP}
             ORDER BY l.date, l.start"
        ))?;
        let rows = st.query_map(
            params![course.to_string(), person.to_string(), d(&start), d(&end)],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        )?;
        rows.map(|row| {
            let (id, date, start, missed, periods, excused) = row?;
            Ok(AbsenceEntry {
                lesson: pu(&id)?,
                date: pd(&date)?,
                start: start.chars().take(5).collect(),
                periods: count(&missed, &periods),
                excused: Excused::parse(&excused).unwrap_or(Excused::Open),
            })
        })
        .collect()
    }

    /// Summen je Person (Einzelstunden) im Zeitraum.
    pub fn absence_totals(
        &self,
        course: Uuid,
        start: Date,
        end: Date,
    ) -> Result<HashMap<Uuid, AbsenceTotals>, CoreError> {
        let mut st = self.conn().prepare(&format!(
            "SELECT a.person, a.periods_missed, l.periods, a.excused
             FROM attendance a JOIN lesson l ON l.id = a.lesson
             WHERE l.course = ?1 AND a.state = 'absent' AND l.status NOT IN ('cancelled', 'moved') AND l.date >= ?2 AND l.date <= ?3 {IN_MEMBERSHIP}"
        ))?;
        let rows = st.query_map(params![course.to_string(), d(&start), d(&end)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out: HashMap<Uuid, AbsenceTotals> = HashMap::new();
        for row in rows {
            let (p, missed, periods, excused) = row?;
            let n = count(&missed, &periods);
            let t = out.entry(pu(&p)?).or_default();
            t.total += n;
            match Excused::parse(&excused).unwrap_or(Excused::Open) {
                Excused::Yes => t.excused += n,
                Excused::No => t.unexcused += n,
                Excused::Open => t.open += n,
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::schedule::Slot;
    use crate::setup::ImportPerson;
    use time::macros::{date, time};
    use time::Weekday;

    #[test]
    fn fehlzeiten_entschuldigen_und_zaehlen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[2; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        s.add_people(
            c.id,
            &[ImportPerson {
                last_name: "Muster".into(),
                first_name: "Anna".into(),
                gender: String::new(),
                source_ref: String::new(),
            }],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let anna = s.members(c.id, date!(2026 - 11 - 01)).unwrap()[0].person_id;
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
        let days = [
            date!(2026 - 11 - 06),
            date!(2026 - 11 - 13),
            date!(2026 - 11 - 20),
        ];
        let lessons: Vec<Uuid> = days
            .iter()
            .map(|d| s.lessons_on(*d).unwrap()[0].id)
            .collect();
        for l in &lessons {
            s.cycle_attendance(*l, anna, 0).unwrap();
        }
        s.set_excused(lessons[0], anna, Excused::Yes).unwrap();
        s.set_excused(lessons[1], anna, Excused::No).unwrap();
        let (a, b) = (date!(2026 - 11 - 01), date!(2026 - 11 - 30));
        let t = &s.absence_totals(c.id, a, b).unwrap()[&anna];
        assert_eq!((t.total, t.excused, t.unexcused, t.open), (6, 2, 2, 2));
        let e = s.absence_entries(c.id, anna, a, b).unwrap();
        assert_eq!(e.len(), 3);
        assert_eq!((e[0].periods, e[0].excused), (2, Excused::Yes));
        assert_eq!(e[0].start, "09:45");
        // Nur bei Fehlen möglich
        let other = s.lessons_on(date!(2026 - 11 - 27)).unwrap()[0].id;
        assert!(s.set_excused(other, anna, Excused::Yes).is_err());
        // Stunde fällt nachträglich aus: das Fehlen darin zählt nicht mehr
        s.set_lesson_status(
            lessons[2],
            crate::schedule::LessonStatus::Cancelled,
            Some("Exkursion"),
        )
        .unwrap();
        let t = &s.absence_totals(c.id, a, b).unwrap()[&anna];
        assert_eq!((t.total, t.open), (4, 0));
        assert_eq!(s.absence_entries(c.id, anna, a, b).unwrap().len(), 2);
    }
}
