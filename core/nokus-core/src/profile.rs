//! Personenprofil (20 Konzept/Personenprofil, Startansicht, Bundesländer.md, entschieden
//! 07.12.2026): alles zu einer Person in einer Lerngruppe und einem Halbjahr auf einen Blick –
//! für Notenbesprechung und Elternsprechtag. Eindrücke tragen ihre Stunde, damit sie sich im
//! Profil nachträglich ändern lassen. Dazu Gesprächsnotizen (`person_note`).

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::absences::{AbsenceEntry, AbsenceTotals};
use crate::report::ScoreLine;
use crate::setup::{d, pd, pu};
use crate::store::Store;
use crate::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileImpression {
    pub lesson: Uuid,
    pub date: Date,
    pub value: String,
    pub comment: String,
}

/// Schnellmarkierung (HA fehlt, Material fehlt) an einem Tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileMark {
    pub lesson: Uuid,
    pub date: Date,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonNote {
    pub id: Uuid,
    pub date: Date,
    pub text: String,
    /// Wiedervorlage: ab diesem Tag unter „Offen“
    pub follow_up: Option<Date>,
    /// Aus einer früheren Lerngruppe (Kurswechsel): deren Name; dort zu bearbeiten
    pub from: Option<String>,
}

/// Unterabfrage: Lerngruppen desselben Schuljahres, aus denen die Person `?2` in die Lerngruppe
/// `?1` gewechselt ist – dort endete sie am Tag vor dem Beginn hier (oder vor dem Ende einer
/// Pause hier, bei Rückkehr). Ein beendeter Parallelkurs zählt nicht. Entscheidung 11.12.2026.
pub(crate) const SOURCE_COURSES: &str = "SELECT o.course FROM membership o
    JOIN course oc ON oc.id = o.course JOIN course here ON here.id = ?1
    JOIN membership h ON h.course = ?1 AND h.person = ?2
    WHERE o.person = ?2 AND o.course <> ?1 AND oc.school_year = here.school_year
      AND o.valid_to IS NOT NULL
      AND (date(o.valid_to, '+1 day') = h.valid_from
           OR EXISTS (SELECT 1 FROM membership_pause x
                      WHERE x.course = ?1 AND x.person = ?2 AND x.end = o.valid_to))";

/// Eine Leistung als Notenwert für die Verlaufsgrafik im Profil.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProfileGradePoint {
    pub date: Date,
    pub label: String,
    /// Oberster Bereich (z. B. „Schriftlich“), nach ihm wird gefärbt
    pub area: String,
    /// Notenwert (1,0 = 1; 2/3 = 1+ …), auch bei Punkten und Prozent
    pub value: f64,
    pub counts: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PersonProfile {
    pub person: Uuid,
    pub last_name: String,
    pub first_name: String,
    pub course_label: String,
    pub half: u8,
    pub start: Date,
    pub end: Date,
    pub proposal: Option<String>,
    pub proposal_alternative: Option<String>,
    pub set_grade: Option<String>,
    /// gesetzte Quartalsnoten: (Quartal im Schuljahr 1–4, Wert)
    pub quarter_grades: Vec<(u8, String)>,
    pub impressions: Vec<ProfileImpression>,
    pub marks: Vec<ProfileMark>,
    pub scores: Vec<ScoreLine>,
    pub absences: Vec<AbsenceEntry>,
    pub absence_totals: AbsenceTotals,
    /// (Art, Halbjahr, erledigt am), alle Halbjahre
    pub warnings: Vec<(String, u8, Date)>,
    /// Gesprächsnotizen, neueste zuerst
    pub notes: Vec<PersonNote>,
    /// Leistungen mit Wert, chronologisch (Grafik)
    pub grade_points: Vec<ProfileGradePoint>,
    /// Gesamtwert und Werte der obersten Bereiche als Notenwert
    pub total_value: Option<f64>,
    pub area_values: Vec<(String, f64)>,
    pub scale: crate::grades::Scale,
}

impl Store {
    pub fn person_profile(
        &mut self,
        course: Uuid,
        person: Uuid,
        half: u8,
        today: Date,
    ) -> Result<PersonProfile, CoreError> {
        let report = self.person_report(course, person)?;
        let h = report
            .halves
            .into_iter()
            .find(|x| x.half == half)
            .ok_or_else(|| CoreError::Data("Halbjahr unbekannt.".into()))?;
        let (start, end) = (h.start, h.end);
        let book = self.gradebook(course, half, 0, today)?;
        let row = book.rows.iter().find(|r| r.person_id == person).cloned();
        let proposal = row.as_ref().and_then(|r| r.proposal.clone());
        // oberster Bereich eines Knotens
        let top_of = |mut id: Uuid| -> String {
            while let Some(n) = book.nodes.iter().find(|n| n.id == id) {
                match n.parent {
                    Some(p) => id = p,
                    None => return n.label.clone(),
                }
            }
            String::new()
        };
        let key = self.grading_key(course)?;
        let grade_points: Vec<ProfileGradePoint> = match &row {
            None => Vec::new(),
            Some(r) => book
                .assessments
                .iter()
                .filter_map(|(a, date)| {
                    let (raw, status) = r.scores.get(&a.id)?;
                    if *status != crate::grades::ScoreStatus::Value {
                        return None;
                    }
                    let value = match r.percent_grades.get(&a.id) {
                        Some(g) => crate::grades::parse_tendency(&g.replace('\u{2212}', "-")),
                        None => crate::grades::score_value(raw, a.scale, &key),
                    }?;
                    Some(ProfileGradePoint {
                        date: *date,
                        label: a.label.clone(),
                        area: top_of(a.node),
                        value,
                        counts: a.counts,
                    })
                })
                .collect(),
        };
        let total_value = row.as_ref().and_then(|r| r.evaluation.value);
        let area_values: Vec<(String, f64)> = row
            .as_ref()
            .map(|r| {
                book.nodes
                    .iter()
                    .filter(|n| n.parent.is_none())
                    .filter_map(|n| {
                        let v = r.evaluation.nodes.iter().find(|x| x.node == n.id)?.value?;
                        Some((n.label.clone(), v))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let impressions = {
            let mut st = self.conn().prepare(
                "SELECT l.id, l.date, i.value, i.comment FROM impression i JOIN lesson l ON l.id = i.lesson
                 WHERE l.course = ?1 AND i.person = ?2 AND l.date >= ?3 AND l.date <= ?4
                 ORDER BY l.date DESC, l.start DESC",
            )?;
            let rows = st.query_map(
                params![course.to_string(), person.to_string(), d(&start), d(&end)],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )?;
            rows.map(|row| {
                let (l, date, value, comment) = row?;
                Ok(ProfileImpression {
                    lesson: pu(&l)?,
                    date: pd(&date)?,
                    value,
                    comment,
                })
            })
            .collect::<Result<Vec<_>, CoreError>>()?
        };
        let marks = {
            let mut st = self.conn().prepare(
                "SELECT l.id, l.date, q.kind FROM quick_mark q JOIN lesson l ON l.id = q.lesson
                 WHERE l.course = ?1 AND q.person = ?2 AND l.date >= ?3 AND l.date <= ?4
                 ORDER BY l.date DESC, q.kind",
            )?;
            let rows = st.query_map(
                params![course.to_string(), person.to_string(), d(&start), d(&end)],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )?;
            rows.map(|row| {
                let (l, date, kind) = row?;
                Ok(ProfileMark {
                    lesson: pu(&l)?,
                    date: pd(&date)?,
                    kind,
                })
            })
            .collect::<Result<Vec<_>, CoreError>>()?
        };
        let notes = self.person_notes(course, person)?;
        let mut absences = h.absences;
        absences.reverse();
        Ok(PersonProfile {
            person,
            last_name: report.last_name,
            first_name: report.first_name,
            course_label: report.course_label,
            half,
            start,
            end,
            proposal: proposal.as_ref().map(|p| p.label.clone()),
            proposal_alternative: proposal.and_then(|p| p.alternative),
            set_grade: h.set_grade,
            quarter_grades: h
                .part_grades
                .into_iter()
                .filter_map(|(p, v)| Some((crate::n42export::quarter_of(&p, half)?, v)))
                .collect(),
            impressions,
            marks,
            scores: h.scores,
            absences,
            absence_totals: h.absence_totals,
            warnings: report.warnings,
            notes,
            grade_points,
            total_value,
            area_values,
            scale: book.scale,
        })
    }

    /// Gesprächsnotizen einer Person in einer Lerngruppe, neueste zuerst. Dazu, nur zum Lesen, die
    /// Notizen aus Lerngruppen desselben Schuljahres, aus denen sie gewechselt ist (mit `from`).
    pub fn person_notes(&self, course: Uuid, person: Uuid) -> Result<Vec<PersonNote>, CoreError> {
        let mut st = self.conn().prepare(&format!(
            "SELECT n.id, n.date, n.text, n.follow_up, CASE WHEN n.course = ?1 THEN '' ELSE c.label END
             FROM person_note n JOIN course c ON c.id = n.course
             WHERE n.person = ?2 AND (n.course = ?1 OR n.course IN ({SOURCE_COURSES}))
             ORDER BY n.date DESC, n.id DESC"
        ))?;
        let rows = st.query_map(params![course.to_string(), person.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        rows.map(|row| {
            let (id, date, text, follow_up, from) = row?;
            Ok(PersonNote {
                id: pu(&id)?,
                date: pd(&date)?,
                text,
                from: (!from.is_empty()).then_some(from),
                follow_up: if follow_up.is_empty() {
                    None
                } else {
                    Some(pd(&follow_up)?)
                },
            })
        })
        .collect()
    }

    /// Wiedervorlage einer Notiz setzen oder entfernen (`None` = erledigt).
    pub fn set_note_follow_up(&mut self, id: Uuid, on: Option<Date>) -> Result<(), CoreError> {
        let n = self.conn().execute(
            "UPDATE person_note SET follow_up = ?2 WHERE id = ?1",
            params![id.to_string(), on.map(|x| d(&x)).unwrap_or_default()],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Notiz nicht gefunden.".into()));
        }
        Ok(())
    }

    /// Legt eine Gesprächsnotiz an (`id = None`) oder ändert sie. Leerer Text löscht sie.
    pub fn save_person_note(
        &mut self,
        id: Option<Uuid>,
        course: Uuid,
        person: Uuid,
        date: Date,
        text: &str,
    ) -> Result<Option<Uuid>, CoreError> {
        let text = text.trim();
        if text.is_empty() {
            if let Some(id) = id {
                self.delete_person_note(id)?;
            }
            return Ok(None);
        }
        let id = id.unwrap_or_else(Uuid::now_v7);
        let known: Option<String> = self
            .conn()
            .query_row(
                "SELECT course FROM person_note WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        if known.is_some_and(|c| c != course.to_string()) {
            return Err(CoreError::Data(
                "Notiz gehört zu einer anderen Lerngruppe.".into(),
            ));
        }
        self.conn().execute(
            "INSERT INTO person_note(id, course, person, date, text) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET date = excluded.date, text = excluded.text",
            params![
                id.to_string(),
                course.to_string(),
                person.to_string(),
                d(&date),
                text
            ],
        )?;
        Ok(Some(id))
    }

    /// Löscht eine Gesprächsnotiz; sie bleibt 30 Tage im Papierkorb.
    pub fn delete_person_note(&mut self, id: Uuid) -> Result<(), CoreError> {
        let tx = self.conn_mut().transaction()?;
        crate::trash::keep_person_note(&tx, &id)?;
        tx.execute("DELETE FROM person_note WHERE id = ?1", [id.to_string()])?;
        tx.commit()?;
        Ok(())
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
    fn profil_mit_stunden_markierungen_und_notizen() {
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
            room: String::new(),
        };
        s.save_timetable(y.id, date!(2026 - 11 - 02), &[slot], "t")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 02)).unwrap();
        let l1 = s.lessons_on(date!(2026 - 11 - 06)).unwrap()[0].id;
        let l2 = s.lessons_on(date!(2026 - 11 - 13)).unwrap()[0].id;
        s.set_impression(l1, anna, Some("+"), Some("gute Beiträge"))
            .unwrap();
        s.set_impression(l2, anna, Some("-"), None).unwrap();
        s.toggle_mark(l2, anna, "homework_missing").unwrap();

        let p = s
            .person_profile(c.id, anna, 1, date!(2026 - 12 - 01))
            .unwrap();
        assert_eq!(p.impressions.len(), 2);
        assert_eq!(p.impressions[0].lesson, l2, "neueste zuerst");
        assert_eq!(p.impressions[1].comment, "gute Beiträge");
        assert_eq!(p.marks[0].kind, "homework_missing");
        assert!(p.proposal.is_some());

        // Eindruck aus dem Profil ändern: dieselbe Stunde, neuer Wert
        s.set_impression(p.impressions[0].lesson, anna, Some("o"), None)
            .unwrap();
        let p = s
            .person_profile(c.id, anna, 1, date!(2026 - 12 - 01))
            .unwrap();
        assert_eq!(p.impressions[0].value, "o");
        assert!(p.grade_points.is_empty(), "noch keine Leistung");

        // Leistung in Prozent → Notenwert für die Verlaufsgrafik, mit oberstem Bereich
        let book = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        let schriftlich = book
            .nodes
            .iter()
            .find(|n| n.label == "Schriftlich")
            .unwrap()
            .id;
        let ka = s
            .add_assessment(
                schriftlich,
                "KA 1",
                date!(2026 - 11 - 20),
                crate::grades::Scale::Percent,
            )
            .unwrap();
        s.set_score(ka, anna, "73", crate::grades::ScoreStatus::Value)
            .unwrap();
        let p = s
            .person_profile(c.id, anna, 1, date!(2026 - 12 - 01))
            .unwrap();
        assert_eq!(p.grade_points.len(), 1);
        let g = &p.grade_points[0];
        assert_eq!((g.label.as_str(), g.area.as_str()), ("KA 1", "Schriftlich"));
        assert_eq!(crate::grades::tendency_label(g.value), "2\u{2212}");
        assert!(p.total_value.is_some());
        assert!(p.area_values.iter().any(|(l, _)| l == "Schriftlich"));

        // Notizen: anlegen, ändern, leerer Text löscht
        let n = s
            .save_person_note(
                None,
                c.id,
                anna,
                date!(2026 - 11 - 20),
                "Elternsprechtag: Mutter da",
            )
            .unwrap()
            .unwrap();
        s.save_person_note(
            Some(n),
            c.id,
            anna,
            date!(2026 - 11 - 21),
            "Elternsprechtag",
        )
        .unwrap();
        let notes = s.person_notes(c.id, anna).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            (notes[0].date, notes[0].text.as_str()),
            (date!(2026 - 11 - 21), "Elternsprechtag")
        );

        // Wiedervorlage: erst ab dem Tag unter „Offen“, erledigt verschwindet sie
        s.set_note_follow_up(n, Some(date!(2026 - 12 - 07)))
            .unwrap();
        assert!(s.due_follow_ups(date!(2026 - 12 - 06)).unwrap().is_empty());
        let due = s.due_follow_ups(date!(2026 - 12 - 08)).unwrap();
        assert_eq!(
            (
                due.len(),
                due[0].first_name.as_str(),
                due[0].course_label.as_str()
            ),
            (1, "Anna", "9b Deutsch")
        );
        assert_eq!(
            s.open_overview(y.id, date!(2026 - 12 - 08))
                .unwrap()
                .follow_ups
                .len(),
            1
        );
        s.set_note_follow_up(n, None).unwrap();
        assert!(s.due_follow_ups(date!(2026 - 12 - 08)).unwrap().is_empty());

        s.save_person_note(Some(n), c.id, anna, date!(2026 - 11 - 21), "  ")
            .unwrap();
        assert!(s.person_notes(c.id, anna).unwrap().is_empty());
    }
}
