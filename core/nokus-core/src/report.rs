//! Auskunft je Person (§ 120 Abs. 9 SchulG, Art. 15 DSGVO): alles, was NoKuS zu einer Person in
//! einer Lerngruppe gespeichert hat – Mitgliedschaft, Eindrücke mit Kommentaren, Leistungen,
//! gesetzte Noten, Fehlzeiten, Vermerke. Daraus erzeugt die App ein PDF für Eltern bzw. Schüler.

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::absences::{AbsenceEntry, AbsenceTotals};
use crate::setup::pd;
use crate::store::Store;
use crate::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImpressionLine {
    pub date: Date,
    pub value: String,
    pub comment: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScoreLine {
    pub label: String,
    pub area: String,
    pub date: Date,
    /// Wert wie eingegeben, „nachschreiben“ oder „befreit“
    pub value: String,
    pub counts: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HalfReport {
    pub half: u8,
    pub start: Date,
    pub end: Date,
    pub impressions: Vec<ImpressionLine>,
    pub scores: Vec<ScoreLine>,
    pub set_grade: Option<String>,
    /// (Teil, Wert), z. B. ("somi_q1", "11")
    pub part_grades: Vec<(String, String)>,
    pub absences: Vec<AbsenceEntry>,
    pub absence_totals: AbsenceTotals,
    pub feedback_given: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PersonReport {
    pub last_name: String,
    pub first_name: String,
    pub course_label: String,
    pub member_from: Date,
    pub member_to: Option<Date>,
    /// Pausen (gegangen und wiedergekommen), erster und letzter Tag
    pub pauses: Vec<(Date, Date)>,
    pub halves: Vec<HalfReport>,
    pub year_grade: Option<String>,
    /// (Art, Halbjahr, erledigt am)
    pub warnings: Vec<(String, u8, Date)>,
    /// Gesprächsnotizen, neueste zuerst
    pub notes: Vec<crate::profile::PersonNote>,
    /// Häkchen in den Listen der Lerngruppe: (Liste, Tag)
    pub checks: Vec<(String, Date)>,
    /// Weitere gespeicherte Angaben als fertige Zeilen: Geschlecht, Kennungen, Sitzplatz,
    /// Vermerke, Verspätungen, Einträge in entfallenen Stunden, HA/Material, zurückgestellte
    /// Löschung, andere Lerngruppen derselben Person
    pub extra: Vec<String>,
}

/// „2026-12-08“ → „08.12.2026“
fn de(iso: &str) -> String {
    let p: Vec<&str> = iso.split('-').collect();
    if p.len() == 3 {
        format!("{}.{}.{}", p[2], p[1], p[0])
    } else {
        iso.to_string()
    }
}

impl Store {
    pub fn person_report(&mut self, course: Uuid, person: Uuid) -> Result<PersonReport, CoreError> {
        let course_label: String = self.conn().query_row(
            "SELECT label FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let m = self
            .memberships(course)?
            .into_iter()
            .find(|m| m.person_id == person)
            .ok_or_else(|| CoreError::Data("Person ist nicht in der Lerngruppe.".into()))?;
        let periods = self.periods_for(course)?;
        let mut halves = Vec::new();
        for half in [1u8, 2] {
            let (start, end) = periods.halves[half as usize - 1];
            let impressions = {
                let mut st = self.conn().prepare(
                    "SELECT l.date, i.value, i.comment FROM impression i JOIN lesson l ON l.id = i.lesson
                     WHERE l.course = ?1 AND i.person = ?2 AND l.date >= ?3 AND l.date <= ?4
                     ORDER BY l.date, l.start",
                )?;
                let rows = st.query_map(
                    params![
                        course.to_string(),
                        person.to_string(),
                        start.to_string(),
                        end.to_string()
                    ],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )?;
                rows.map(|row| {
                    let (d, v, c) = row?;
                    Ok(ImpressionLine {
                        date: pd(&d)?,
                        value: v,
                        comment: c,
                    })
                })
                .collect::<Result<Vec<_>, CoreError>>()?
            };
            let scores = {
                let mut st = self.conn().prepare(
                    "SELECT a.label, g.label, a.date, s.raw, s.status, a.counts FROM score s
                     JOIN assessment a ON a.id = s.assessment JOIN grade_node g ON g.id = a.node
                     WHERE g.course = ?1 AND g.half = ?2 AND s.person = ?3 ORDER BY a.date, a.position",
                )?;
                let rows =
                    st.query_map(params![course.to_string(), half, person.to_string()], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, i64>(5)?,
                        ))
                    })?;
                rows.map(|row| {
                    let (label, area, d, raw, status, counts) = row?;
                    let value = match status.as_str() {
                        "makeup_pending" => "nachschreiben".to_string(),
                        "exempt" => "befreit".to_string(),
                        _ => raw,
                    };
                    Ok(ScoreLine {
                        label,
                        area,
                        date: pd(&d)?,
                        value,
                        counts: counts != 0,
                    })
                })
                .collect::<Result<Vec<_>, CoreError>>()?
            };
            let set_grade: Option<String> = self
                .conn()
                .query_row(
                    "SELECT value FROM set_grade WHERE course = ?1 AND half = ?2 AND person = ?3",
                    params![course.to_string(), half, person.to_string()],
                    |r| r.get(0),
                )
                .ok();
            let mut part_grades: Vec<(String, String)> = self
                .part_grades(course, half)?
                .into_iter()
                .filter(|((p, _), _)| *p == person)
                .map(|((_, part), v)| (part, v))
                .collect();
            part_grades.sort();
            let absences = self.absence_entries(course, person, start, end)?;
            let absence_totals = self
                .absence_totals(course, start, end)?
                .remove(&person)
                .unwrap_or_default();
            let feedback_given = self.feedback_given(course, half)?.remove(&person);
            halves.push(HalfReport {
                half,
                start,
                end,
                impressions,
                scores,
                set_grade,
                part_grades,
                absences,
                absence_totals,
                feedback_given,
            });
        }
        let year_grade: Option<String> = self
            .conn()
            .query_row(
                "SELECT value FROM year_grade WHERE course = ?1 AND person = ?2",
                params![course.to_string(), person.to_string()],
                |r| r.get(0),
            )
            .ok();
        let warnings = {
            let mut st = self.conn().prepare(
                "SELECT kind, half, done_on FROM warning WHERE course = ?1 AND person = ?2 ORDER BY done_on",
            )?;
            let rows = st.query_map(params![course.to_string(), person.to_string()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u8>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            rows.map(|row| {
                let (k, h, d) = row?;
                Ok((k, h, pd(&d)?))
            })
            .collect::<Result<Vec<_>, CoreError>>()?
        };
        let notes = self.person_notes(course, person)?;
        let checks = self.person_checks(course, person)?;
        let extra = self.report_extra(course, person)?;
        Ok(PersonReport {
            notes,
            checks,
            extra,
            last_name: m.last_name,
            first_name: m.first_name,
            course_label,
            member_from: m.valid_from,
            member_to: m.valid_to,
            pauses: self.pauses(course)?.remove(&person).unwrap_or_default(),
            halves,
            year_grade,
            warnings,
        })
    }
}

impl Store {
    /// Alles, was die Abschnitte der Auskunft nicht schon zeigen (A10, zweite Runde).
    fn report_extra(&self, course: Uuid, person: Uuid) -> Result<Vec<String>, CoreError> {
        let c = self.conn();
        let (p, cs) = (person.to_string(), course.to_string());
        let mut out = Vec::new();
        let (gender, source_ref): (String, String) = c.query_row(
            "SELECT gender, source_ref FROM person WHERE id = ?1",
            [&p],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if !gender.is_empty() {
            out.push(format!("Geschlecht: {gender}"));
        }
        if !source_ref.is_empty() {
            out.push(format!(
                "Kennung aus dem Schulverwaltungsprogramm: {source_ref}"
            ));
        }
        let codes: Vec<String> = {
            let mut st = c.prepare(
                "SELECT permanent_code FROM membership WHERE course = ?1 AND person = ?2 AND permanent_code <> ''",
            )?;
            let v = st
                .query_map(params![cs, p], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        for k in codes {
            out.push(format!("Dauerkürzel in dieser Lerngruppe: {k}"));
        }
        if let Some((col, row)) = c
            .query_row(
                "SELECT col, row FROM seat WHERE course = ?1 AND person = ?2",
                params![cs, p],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?
        {
            out.push(format!("Sitzplatz: Reihe {}, Platz {}", row + 1, col + 1));
        }
        {
            let mut st = c.prepare(
                "SELECT half, kind FROM grade_flag WHERE course = ?1 AND person = ?2 ORDER BY half, kind",
            )?;
            let rows = st.query_map(params![cs, p], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (h, k) = row?;
                let what = match k.as_str() {
                    "ungraded" => "nicht benotet",
                    "oral" => "nur mündliche Leistungen",
                    other => other,
                };
                out.push(format!("Vermerk {h}. Halbjahr: {what}"));
            }
        }
        {
            let mut st = c.prepare(
                "SELECT l.date, a.state, a.late_minutes, l.status FROM attendance a JOIN lesson l ON l.id = a.lesson
                 WHERE l.course = ?1 AND a.person = ?2
                   AND (a.state = 'late' OR (a.state = 'absent' AND l.status IN ('cancelled', 'moved')))
                 ORDER BY l.date, l.start",
            )?;
            let rows = st.query_map(params![cs, p], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (d, state, min, status) = row?;
                let gone = if status == "cancelled" {
                    " (Stunde entfallen)"
                } else if status == "moved" {
                    " (Stunde verlegt)"
                } else {
                    ""
                };
                out.push(if state == "late" {
                    if min > 0 {
                        format!("Verspätet am {} ({min} Min.){gone}", de(&d))
                    } else {
                        format!("Verspätet am {}{gone}", de(&d))
                    }
                } else {
                    format!("Als fehlend erfasst am {}{gone}", de(&d))
                });
            }
        }
        {
            let mut st = c.prepare(
                "SELECT l.date, q.kind FROM quick_mark q JOIN lesson l ON l.id = q.lesson
                 WHERE l.course = ?1 AND q.person = ?2 ORDER BY l.date, q.kind",
            )?;
            let rows = st.query_map(params![cs, p], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (d, k) = row?;
                let what = match k.as_str() {
                    "homework_missing" => "Hausaufgabe fehlt",
                    "material_missing" => "Material fehlt",
                    other => other,
                };
                out.push(format!("{what} am {}", de(&d)));
            }
        }
        {
            // Mahnungen und Vermerke aus Lerngruppen, aus denen die Person gewechselt ist
            let mut st = c.prepare(&format!(
                "SELECT w.kind, w.half, w.done_on, oc.label FROM warning w JOIN course oc ON oc.id = w.course
                 WHERE w.person = ?2 AND w.course IN ({}) ORDER BY w.done_on",
                crate::profile::SOURCE_COURSES
            ))?;
            let rows = st.query_map(params![cs, p], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (kind, h, on, label) = row?;
                let what = match kind.as_str() {
                    "mahnung" => "Mahnung",
                    "vermerk" => "Zeugnisvermerk",
                    "rueckmeldung" => "Quartalsrückmeldung",
                    other => other,
                };
                out.push(format!("{what} ({h}. Halbjahr) am {} in {label}", de(&on)));
            }
        }
        if let Some((until, reason)) = self.retention_hold(person)? {
            let until = until.to_string();
            out.push(if reason.is_empty() {
                format!("Löschung zurückgestellt bis {}", de(&until))
            } else {
                format!("Löschung zurückgestellt bis {}: {reason}", de(&until))
            });
        }
        {
            let mut st = c.prepare(
                "SELECT DISTINCT c.label, y.label FROM membership m JOIN course c ON c.id = m.course
                 JOIN school_year y ON y.id = c.school_year
                 WHERE m.person = ?1 AND m.course <> ?2 ORDER BY y.start, c.label",
            )?;
            let rows = st.query_map(params![p, cs], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (label, year) = row?;
                out.push(format!(
                    "Weitere Lerngruppe: {label} ({year}) – dazu eine eigene Auskunft erzeugen"
                ));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::grades::{NodeKind, Scale, ScoreStatus};
    use crate::schedule::Slot;
    use crate::setup::ImportPerson;
    use time::macros::{date, time};
    use time::Weekday;

    #[test]
    fn auskunft_enthaelt_alles() {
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
            room: "B104".into(),
        };
        s.save_timetable(y.id, date!(2026 - 11 - 02), &[slot], "t")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 02)).unwrap();
        let l1 = s.lessons_on(date!(2026 - 11 - 06)).unwrap()[0].id;
        let l2 = s.lessons_on(date!(2026 - 11 - 13)).unwrap()[0].id;
        s.set_impression(
            l1,
            anna,
            Some("+"),
            Some("gute Beiträge zur Figurenanalyse"),
        )
        .unwrap();
        s.cycle_attendance(l2, anna, 0).unwrap();
        let b = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        let node = b
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(node, "KA 1", date!(2026 - 11 - 20), Scale::Percent)
            .unwrap();
        s.set_score(ka, anna, "73", ScoreStatus::Value).unwrap();
        s.set_grade(c.id, 1, anna, Some("2-")).unwrap();

        let r = s.person_report(c.id, anna).unwrap();
        assert_eq!(
            (r.first_name.as_str(), r.course_label.as_str()),
            ("Anna", "9b Deutsch")
        );
        let h1 = &r.halves[0];
        assert_eq!(h1.impressions.len(), 1);
        assert_eq!(
            h1.impressions[0].comment,
            "gute Beiträge zur Figurenanalyse"
        );
        assert_eq!(h1.scores[0].value, "73");
        assert_eq!(h1.scores[0].area, "Schriftlich");
        assert_eq!(h1.set_grade.as_deref(), Some("2-"));
        assert_eq!(h1.absence_totals.total, 2);
        assert!(r.halves[1].impressions.is_empty());
        assert!(r.extra.is_empty(), "{:?}", r.extra);

        // Weitere Angaben (A10 der zweiten Runde)
        s.toggle_mark(l1, anna, "homework_missing").unwrap();
        s.set_grade_flag(c.id, 1, anna, crate::flags::GradeFlag::Oral, true)
            .unwrap();
        s.move_seat(c.id, anna, 1, 0, date!(2026 - 11 - 01))
            .unwrap();
        s.set_retention_hold(
            anna,
            Some(date!(2030 - 07 - 31)),
            "Widerspruchsverfahren",
            date!(2026 - 12 - 01),
        )
        .unwrap();
        let c2 = s.create_course(y.id, "9b Geschichte", "", "", "").unwrap();
        s.conn()
            .execute(
                "INSERT INTO membership(id, person, course, valid_from, reason)
                 VALUES (?1, ?2, ?3, '2026-09-01', 'import')",
                params![
                    Uuid::now_v7().to_string(),
                    anna.to_string(),
                    c2.id.to_string()
                ],
            )
            .unwrap();
        let r = s.person_report(c.id, anna).unwrap();
        let all = r.extra.join("\n");
        for want in [
            "Hausaufgabe fehlt am 06.11.2026",
            "Vermerk 1. Halbjahr: nur mündliche Leistungen",
            "Sitzplatz: Reihe 1, Platz 2",
            "Löschung zurückgestellt bis 31.07.2030: Widerspruchsverfahren",
            "Weitere Lerngruppe: 9b Geschichte (2026/27)",
        ] {
            assert!(all.contains(want), "fehlt „{want}“ in:\n{all}");
        }
    }
}
