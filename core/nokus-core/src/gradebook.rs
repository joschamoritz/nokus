//! Notenbuch je Lerngruppe und Halbjahr: Speicherung von Baum, Leistungen, Werten und
//! gesetzten Noten; Aufbereitung einer Notenbuch-Ansicht mit Vorschlag und Rechenweg.
//! Gerechnet wird in `grades.rs`; der Vorschlag wird nie gespeichert (Datenmodell, SetGrade).

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::grades::{
    self, evaluate, evaluate_impressions, Assessment, Curve, Evaluation, GradingKey,
    ImpressionResult, Method, Node, NodeKind, Proposal, Scale, ScoreStatus, Template,
};
use crate::setup::{d, pd, pu, record};
use crate::store::Store;
use crate::CoreError;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GradeRow {
    pub person_id: Uuid,
    pub last_name: String,
    pub first_name: String,
    /// Eindrücke des Halbjahres, chronologisch
    pub impressions: Vec<String>,
    pub impression_result: Option<ImpressionResult>,
    /// Rohwert und Status je Leistung
    pub scores: HashMap<Uuid, (String, ScoreStatus)>,
    /// Errechnete Note mit Tendenz für Leistungen in Prozent (über den Notenschlüssel)
    pub percent_grades: HashMap<Uuid, String>,
    pub evaluation: Evaluation,
    pub proposal: Option<Proposal>,
    pub set_grade: Option<String>,
    /// Im Halbjahr ausgetreten (letzter Tag) – bleibt bis Notenschluss in der Liste
    pub left: Option<Date>,
    /// Im Halbjahr dazugekommen (erster Tag) – frühere Leistungen sind für sie nicht fällig
    pub joined: Option<Date>,
    /// Pausen im Halbjahr (gegangen und wiedergekommen): Leistungen darin sind nicht fällig
    pub pauses: Vec<(Date, Date)>,
    /// In diesem Halbjahr nicht benotet (Gast, Austausch)
    pub ungraded: bool,
    /// mündlich: ohne Klausuren, der Vorschlag rechnet nur mit der Sonstigen Mitarbeit
    pub oral: bool,
    /// Vorher im Halbjahr in einer anderen Lerngruppe (Kurswechsel, Teilung, Zusammenlegung):
    /// die Noten dort zum Nachsehen. Verrechnet wird nichts.
    pub earlier: Vec<Earlier>,
    /// Vor dem Notenschluss in eine andere Lerngruppe desselben Schuljahres gewechselt (deren
    /// Name): Die Note bildet die neue Gruppe, hier entfallen Prüfliste, Fristen und Export.
    pub moved_to: Option<String>,
}

impl GradeRow {
    /// Braucht die Person in diesem Halbjahr hier eine Note? Nicht bei „nicht benotet“ und nicht
    /// nach einem Wechsel vor dem Notenschluss (Entscheidung 11.12.2026).
    pub fn graded(&self) -> bool {
        !self.ungraded && self.moved_to.is_none()
    }
}

/// Noten einer Person aus einer Lerngruppe, aus der sie im Halbjahr gewechselt ist.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Earlier {
    pub course: Uuid,
    pub course_label: String,
    /// letzter Tag dort
    pub left: Date,
    /// gesetzte Note, sonst der Vorschlag
    pub grade: Option<String>,
    /// Leistungen mit Wert: Bezeichnung, Datum, Wert (bei Prozent mit Note)
    pub entries: Vec<(String, Date, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GradeBook {
    pub course: Uuid,
    pub half: u8,
    pub start: Date,
    pub end: Date,
    pub template: Template,
    pub scale: Scale,
    pub curve: Curve,
    pub nodes: Vec<Node>,
    pub assessments: Vec<(Assessment, Date)>,
    pub rows: Vec<GradeRow>,
    /// Stellen gelöschter Personen in der Liste (ausgegraute Zeilen, siehe `retention::merge_gaps`)
    pub gaps: Vec<u32>,
    /// Farben der Bereiche und Spalten (nur Darstellung)
    pub colors: crate::colors::BookColors,
    /// Lerngruppe in NRW: nur dort gibt es Noten42 und die Teilnoten SoMi/KG (B5)
    pub nrw: bool,
    /// Kursdurchschnitt der gerechneten Werte (nur zur Übersicht, keine Note)
    pub mean: Option<CourseMean>,
}

/// Kursdurchschnitt: Mittel der gerechneten Werte (`evaluation.value`) aller, die hier eine Note
/// brauchen und noch in der Lerngruppe sind (wie TeacherTool je Klasse, Vergleich 22.12.2026).
/// Nur zur Übersicht: ein Notenwert, kein Vorschlag und keine Note.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CourseMean {
    /// Notenwert (1,0 = sehr gut … 6,0)
    pub value: f64,
    /// Personen mit gerechnetem Wert
    pub n: u32,
    /// Personen, die eine Note brauchen
    pub of: u32,
}

/// Kursdurchschnitt aus den Zeilen; `None`, solange niemand einen gerechneten Wert hat.
pub fn course_mean(rows: &[GradeRow]) -> Option<CourseMean> {
    let due: Vec<&GradeRow> = rows
        .iter()
        .filter(|r| r.graded() && r.left.is_none())
        .collect();
    let values: Vec<f64> = due.iter().filter_map(|r| r.evaluation.value).collect();
    let d = grades::distribution(&values);
    d.mean.map(|value| CourseMean {
        value,
        n: d.n,
        of: due.len() as u32,
    })
}

fn method_str(m: Method) -> &'static str {
    match m {
        Method::Mean => "mean",
        Method::MeanDropWorst => "mean_drop_worst",
    }
}
fn method_from(s: &str) -> Method {
    if s == "mean_drop_worst" {
        Method::MeanDropWorst
    } else {
        Method::Mean
    }
}
fn kind_str(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Group => "group",
        NodeKind::Impressions => "impressions",
        NodeKind::Assessments => "assessments",
    }
}
fn kind_from(s: &str) -> NodeKind {
    match s {
        "group" => NodeKind::Group,
        "impressions" => NodeKind::Impressions,
        _ => NodeKind::Assessments,
    }
}
fn status_str(s: ScoreStatus) -> &'static str {
    match s {
        ScoreStatus::Value => "value",
        ScoreStatus::MakeupPending => "makeup_pending",
        ScoreStatus::Exempt => "exempt",
    }
}
fn status_from(s: &str) -> ScoreStatus {
    match s {
        "makeup_pending" => ScoreStatus::MakeupPending,
        "exempt" => ScoreStatus::Exempt,
        _ => ScoreStatus::Value,
    }
}
fn data(e: impl ToString) -> CoreError {
    CoreError::Data(e.to_string())
}

impl Store {
    /// Zeitraum eines Halbjahres (1 oder 2) für die Lerngruppe.
    pub fn half_range(&self, course: Uuid, half: u8) -> Result<(Date, Date), CoreError> {
        let row: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT p.start, p.end FROM period p JOIN course c ON c.school_year = p.school_year
                 WHERE c.id = ?1 AND p.kind = 'half' AND p.idx = ?2
                 AND (p.course IS NULL OR p.course = ?1)
                 ORDER BY p.course IS NULL LIMIT 1",
                params![course.to_string(), half],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (s, e) = row.ok_or_else(|| data("Halbjahresgrenzen fehlen."))?;
        Ok((pd(&s)?, pd(&e)?))
    }

    /// Legt das Notenbuch beim ersten Öffnen nach der passenden Vorlage an.
    pub fn ensure_gradebook(&mut self, course: Uuid, half: u8) -> Result<(), CoreError> {
        // ganz oder gar nicht (M5)
        self.atomic(|s| s.ensure_gradebook_steps(course, half))
    }

    fn ensure_gradebook_steps(&mut self, course: Uuid, half: u8) -> Result<(), CoreError> {
        let exists: Option<String> = self
            .conn()
            .query_row(
                "SELECT template FROM grade_book WHERE course = ?1 AND half = ?2",
                params![course.to_string(), half],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Ok(());
        }
        let label: String = self.conn().query_row(
            "SELECT label FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let (land, _) = self.land_and_label(course)?;
        let template = Template::suggest_for_half(&label, &land, half);
        self.apply_template(course, half, template)?;
        // 2. Halbjahr mit derselben Vorlage: Gewichte und Kennlinie aus dem 1. übernehmen, damit
        // Einstellungen vom September nicht im Februar still auf die Vorlage zurückfallen
        if half == 2 {
            let first: Option<String> = self
                .conn()
                .query_row(
                    "SELECT template FROM grade_book WHERE course = ?1 AND half = 1",
                    [course.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            if first.as_deref() == Some(template.as_str()) {
                let c = course.to_string();
                self.conn().execute(
                    "UPDATE grade_book SET curve = (SELECT curve FROM grade_book WHERE course = ?1 AND half = 1)
                      WHERE course = ?1 AND half = 2",
                    [&c],
                )?;
                // Rechenart ebenso (z. B. „schlechteste zählt nicht“)
                self.conn().execute(
                    "UPDATE grade_node SET weight = (
                        SELECT g1.weight FROM grade_node g1
                         WHERE g1.course = grade_node.course AND g1.half = 1
                           AND g1.label = grade_node.label AND g1.kind = grade_node.kind LIMIT 1),
                        method = (
                        SELECT g1.method FROM grade_node g1
                         WHERE g1.course = grade_node.course AND g1.half = 1
                           AND g1.label = grade_node.label AND g1.kind = grade_node.kind LIMIT 1)
                      WHERE course = ?1 AND half = 2 AND EXISTS (
                        SELECT 1 FROM grade_node g1
                         WHERE g1.course = grade_node.course AND g1.half = 1
                           AND g1.label = grade_node.label AND g1.kind = grade_node.kind)",
                    [&c],
                )?;
                // Berlin, 4. Kurshalbjahr: Die Klausur zählt dort stets ein Drittel (§ 15 Abs. 4
                // Satz 7 VO-GO), auch wenn der LK im 1. Halbjahr mit der Hälfte gerechnet hat
                if crate::grades::berlin_fourth_half(&land, &label, 2) {
                    let course_type: String = self.conn().query_row(
                        "SELECT course_type FROM course WHERE id = ?1",
                        [&c],
                        |r| r.get(0),
                    )?;
                    for nd in template
                        .nodes_for_book(&format!("{course}|2"), &land, &label, &course_type, 2)
                        .into_iter()
                        .filter(|n| n.parent.is_none())
                    {
                        self.conn().execute(
                            "UPDATE grade_node SET weight = ?2 WHERE id = ?1",
                            params![nd.id.to_string(), nd.weight],
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Hinweis zu den Gewichten für den Dialog „Gewichte, Eindrücke und Vorlage“
    /// ([`crate::grades::weights_hint`]); `None`, wo es keinen gibt.
    pub fn weights_hint(&self, course: Uuid, half: u8) -> Result<Option<String>, CoreError> {
        let (land, label) = self.land_and_label(course)?;
        Ok(crate::grades::weights_hint(&land, &label, half))
    }

    /// Leistung ins Halbjahr ihres Datums legen (z. B. die Arbeit vom 26.01., die erst im Februar
    /// eingetragen wurde, als das Notenbuch schon das 2. Halbjahr zeigte). Ziel ist der Bereich
    /// gleichen Namens im anderen Halbjahr, sonst der erste Bereich mit Leistungen. Gibt das neue
    /// Halbjahr zurück, wenn die Leistung umgezogen ist.
    pub fn place_by_date(&mut self, assessment: Uuid) -> Result<Option<u8>, CoreError> {
        let (course, half, label, date): (String, u8, String, String) = self.conn().query_row(
            "SELECT g.course, g.half, g.label, a.date FROM assessment a
               JOIN grade_node g ON g.id = a.node WHERE a.id = ?1",
            [assessment.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let course = pu(&course)?;
        let date = pd(&date)?;
        let periods = self.periods_for(course)?;
        let Some(target) = [1u8, 2].into_iter().find(|h| {
            periods
                .range(*h, 0)
                .is_some_and(|(s, e)| date >= s && date <= e)
        }) else {
            return Ok(None);
        };
        if target == half {
            return Ok(None);
        }
        self.ensure_gradebook(course, target)?;
        let node: Option<String> = self
            .conn()
            .query_row(
                "SELECT id FROM grade_node WHERE course = ?1 AND half = ?2 AND kind = 'assessments'
                  ORDER BY (label = ?3) DESC, position LIMIT 1",
                params![course.to_string(), target, label],
                |r| r.get(0),
            )
            .optional()?;
        let Some(node) = node else { return Ok(None) };
        self.conn().execute(
            "UPDATE assessment SET node = ?2,
                position = (SELECT coalesce(max(position) + 1, 0) FROM assessment WHERE node = ?2)
              WHERE id = ?1",
            params![assessment.to_string(), node],
        )?;
        Ok(Some(target))
    }

    /// Setzt den Baum auf eine Vorlage zurück – nur, solange es keine Leistungen gibt.
    pub fn apply_template(
        &mut self,
        course: Uuid,
        half: u8,
        template: Template,
    ) -> Result<(), CoreError> {
        let n: i64 = self.conn().query_row(
            "SELECT count(*) FROM assessment a JOIN grade_node g ON g.id = a.node
             WHERE g.course = ?1 AND g.half = ?2",
            params![course.to_string(), half],
            |r| r.get(0),
        )?;
        if n > 0 {
            return Err(data(
                "Die Vorlage lässt sich nur ändern, solange es keine Leistungen gibt.",
            ));
        }
        let curve = serde_json::to_string(&Curve::linear()).map_err(data)?;
        // Ganze Noten bleiben beim Wechsel der Vorlage und im 2. Halbjahr erhalten: maßgeblich ist
        // dieses Notenbuch, sonst das andere Halbjahr derselben Lerngruppe
        let kept: Option<String> = self
            .conn()
            .query_row(
                "SELECT scale FROM grade_book WHERE course = ?1 ORDER BY (half = ?2) DESC, half LIMIT 1",
                params![course.to_string(), half],
                |r| r.get(0),
            )
            .optional()?;
        let scale = match template.scale() {
            Scale::GradesTendency if kept.as_deref() == Some(Scale::Grades.as_str()) => {
                Scale::Grades
            }
            s => s,
        };
        let land = self.course_land(course)?;
        let label: String = self.conn().query_row(
            "SELECT label FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let device = self.device_id()?;
        // Sicherungspunkt statt Transaktion: läuft auch innerhalb von `gradebook_peek`
        let tx = self.conn_mut().savepoint()?;
        tx.execute(
            "DELETE FROM grade_node WHERE course = ?1 AND half = ?2",
            params![course.to_string(), half],
        )?;
        tx.execute(
            "INSERT INTO grade_book(course, half, template, scale, curve) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(course, half) DO UPDATE SET template = excluded.template, scale = excluded.scale",
            params![
                course.to_string(),
                half,
                template.as_str(),
                scale.as_str(),
                curve
            ],
        )?;
        let course_type: String = tx.query_row(
            "SELECT course_type FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        for nd in template.nodes_for_book(
            &format!("{course}|{half}"),
            &land,
            &label,
            &course_type,
            half,
        ) {
            tx.execute(
                "INSERT INTO grade_node(id, course, half, parent, label, weight, method, kind, locked, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    nd.id.to_string(),
                    course.to_string(),
                    half,
                    nd.parent.map(|p| p.to_string()),
                    nd.label,
                    nd.weight,
                    method_str(nd.method),
                    kind_str(nd.kind),
                    nd.locked as i64,
                    nd.position
                ],
            )?;
            record(&tx, &device, "grade_node", &nd.id, Some(&nd))?;
        }
        tx.commit()?;
        Ok(())
    }

    fn nodes(&self, course: Uuid, half: u8) -> Result<Vec<Node>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT id, parent, label, weight, method, kind, locked, position FROM grade_node
             WHERE course = ?1 AND half = ?2 ORDER BY position",
        )?;
        let rows = st.query_map(params![course.to_string(), half], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, u32>(7)?,
            ))
        })?;
        rows.map(|row| {
            let (id, parent, label, weight, method, kind, locked, position) = row?;
            Ok(Node {
                id: pu(&id)?,
                parent: parent.map(|p| pu(&p)).transpose()?,
                label,
                weight,
                method: method_from(&method),
                kind: kind_from(&kind),
                locked: locked != 0,
                position,
            })
        })
        .collect()
    }

    fn assessments_of(&self, course: Uuid, half: u8) -> Result<Vec<(Assessment, Date)>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT a.id, a.node, a.label, a.date, a.scale, a.counts, a.position FROM assessment a
             JOIN grade_node g ON g.id = a.node WHERE g.course = ?1 AND g.half = ?2
             ORDER BY a.date, a.position",
        )?;
        let rows = st.query_map(params![course.to_string(), half], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, u32>(6)?,
            ))
        })?;
        rows.map(|row| {
            let (id, node, label, date, scale, counts, position) = row?;
            Ok((
                Assessment {
                    id: pu(&id)?,
                    node: pu(&node)?,
                    label,
                    scale: Scale::parse(&scale).unwrap_or(Scale::GradesTendency),
                    counts: counts != 0,
                    position,
                },
                pd(&date)?,
            ))
        })
        .collect()
    }

    /// Neue Leistungsspalte in einem Blatt des Baums.
    pub fn add_assessment(
        &mut self,
        node: Uuid,
        label: &str,
        date: Date,
        scale: Scale,
    ) -> Result<Uuid, CoreError> {
        let kind: String = self
            .conn()
            .query_row(
                "SELECT kind FROM grade_node WHERE id = ?1",
                [node.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| data("Bereich nicht gefunden."))?;
        if kind != "assessments" {
            return Err(data("Leistungen gehören in einen Bereich mit Leistungen."));
        }
        let pos: u32 = self.conn().query_row(
            "SELECT coalesce(max(position) + 1, 0) FROM assessment WHERE node = ?1",
            [node.to_string()],
            |r| r.get(0),
        )?;
        let id = Uuid::now_v7();
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "INSERT INTO assessment(id, node, label, date, scale, counts, position)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
            params![
                id.to_string(),
                node.to_string(),
                label,
                d(&date),
                scale.as_str(),
                pos
            ],
        )?;
        record(
            &tx,
            &device,
            "assessment",
            &id,
            Some(&(node, label, d(&date), scale.as_str())),
        )?;
        tx.commit()?;
        self.place_by_date(id)?;
        Ok(id)
    }

    /// Name, Datum und „zählt nicht“ einer Leistung ändern.
    pub fn update_assessment(
        &mut self,
        id: Uuid,
        label: &str,
        date: Date,
        counts: bool,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE assessment SET label = ?2, date = ?3, counts = ?4 WHERE id = ?1",
            params![id.to_string(), label, d(&date), counts as i64],
        )?;
        if n == 0 {
            return Err(data("Leistung nicht gefunden."));
        }
        record(
            &tx,
            &device,
            "assessment",
            &id,
            Some(&(label, d(&date), counts)),
        )?;
        tx.commit()?;
        self.place_by_date(id)?;
        Ok(())
    }

    /// Leistung samt Werten löschen.
    pub fn delete_assessment(&mut self, id: Uuid) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        crate::trash::keep_assessment(&tx, &id)?;
        tx.execute("DELETE FROM score WHERE assessment = ?1", [id.to_string()])?;
        tx.execute("DELETE FROM assessment WHERE id = ?1", [id.to_string()])?;
        record::<()>(&tx, &device, "assessment", &id, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Wert einer Person setzen. Leer ohne Status löscht den Wert; ungültige Eingaben werden abgelehnt.
    pub fn set_score(
        &mut self,
        assessment: Uuid,
        person: Uuid,
        raw: &str,
        status: ScoreStatus,
    ) -> Result<(), CoreError> {
        let scale: String = self
            .conn()
            .query_row(
                "SELECT scale FROM assessment WHERE id = ?1",
                [assessment.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| data("Leistung nicht gefunden."))?;
        let scale = Scale::parse(&scale).unwrap_or(Scale::GradesTendency);
        // Prozent ohne Zeichen speichern: die Oberflächen hängen „%“ selbst an („73 % %“)
        let raw = match scale {
            Scale::Percent => raw.trim().trim_end_matches('%').trim(),
            _ => raw.trim(),
        };
        let clear = raw.is_empty() && status == ScoreStatus::Value;
        if !clear
            && status == ScoreStatus::Value
            && grades::score_value(raw, scale, &GradingKey::deutsch_sek1()).is_none()
        {
            return Err(data(match scale {
                Scale::GradesTendency => format!("„{raw}“ ist keine Note (z. B. 2−, 3+, 4)."),
                Scale::Grades => format!("„{raw}“ ist keine ganze Note (1 bis 6, ohne Tendenz)."),
                Scale::Points => format!("„{raw}“ ist kein Punktwert (0–15)."),
                Scale::Percent => format!("„{raw}“ ist kein Prozentwert (0–100)."),
            }));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let key = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("{assessment}{person}").as_bytes(),
        );
        if clear {
            tx.execute(
                "DELETE FROM score WHERE assessment = ?1 AND person = ?2",
                params![assessment.to_string(), person.to_string()],
            )?;
            record::<()>(&tx, &device, "score", &key, None)?;
        } else {
            tx.execute(
                "INSERT INTO score(assessment, person, raw, status) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(assessment, person) DO UPDATE SET raw = excluded.raw, status = excluded.status",
                params![assessment.to_string(), person.to_string(), raw, status_str(status)],
            )?;
            record(
                &tx,
                &device,
                "score",
                &key,
                Some(&(raw, status_str(status))),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Gewicht eines Bereichs (nicht bei durch Vorschrift gesperrten Gewichten).
    pub fn set_node_weight(&mut self, node: Uuid, weight: f64) -> Result<(), CoreError> {
        let (locked, course): (i64, String) = self
            .conn()
            .query_row(
                "SELECT locked, course FROM grade_node WHERE id = ?1",
                [node.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| data("Bereich nicht gefunden."))?;
        if locked != 0 {
            // Norm je Land (C-Punkt, zweite Runde: vorher außer Bayern immer NRW); Quellen wie
            // in `Template::nodes_for`
            let land = crate::laender::code(&self.course_land(pu(&course)?)?);
            return Err(data(match land.as_str() {
                "BY" => "Dieses Gewicht ist vorgeschrieben (Bayern · § 29 Abs. 2 GSO: Endpunktzahl aus Schulaufgabe und kleinen Leistungsnachweisen je zur Hälfte).",
                "NW" => "Dieses Gewicht ist vorgeschrieben (NRW · § 13 Abs. 1 APO-GOSt: Klausuren und sonstige Mitarbeit gleichwertig).",
                "TH" => "Dieses Gewicht ist vorgeschrieben (Thüringen · § 74 Abs. 11 ThürSchulO: Die Klausur zählt ein Drittel).",
                "ST" => "Dieses Gewicht ist vorgeschrieben (Sachsen-Anhalt · RdErl. Leistungsbewertung Nr. 4.1.11: Die Klausur zählt 40 %).",
                _ => "Dieses Gewicht ist für dieses Land vorgeschrieben.",
            }));
        }
        if !(0.0..=100.0).contains(&weight) {
            return Err(data("Gewicht zwischen 0 und 100 %."));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "UPDATE grade_node SET weight = ?2 WHERE id = ?1",
            params![node.to_string(), weight],
        )?;
        record(&tx, &device, "grade_node_weight", &node, Some(&weight))?;
        tx.commit()?;
        Ok(())
    }

    /// Rechenart eines Leistungsbereichs (Mittelwert oder „schlechteste zählt nicht“).
    pub fn set_node_method(&mut self, node: Uuid, method: Method) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "UPDATE grade_node SET method = ?2 WHERE id = ?1",
            params![node.to_string(), method_str(method)],
        )?;
        record(
            &tx,
            &device,
            "grade_node_method",
            &node,
            Some(&method_str(method)),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Ganze Noten ohne Tendenz (`whole`) oder wieder Noten mit Tendenz – nur für Notenbücher mit
    /// Noten, nicht mit Punkten. Vorschlag und neue Leistungen folgen der Einstellung; vorhandene
    /// Leistungen behalten ihre Skala und ihre Werte, es geht nichts verloren.
    pub fn set_whole_grades(
        &mut self,
        course: Uuid,
        half: u8,
        whole: bool,
    ) -> Result<(), CoreError> {
        let scale: String = self
            .conn()
            .query_row(
                "SELECT scale FROM grade_book WHERE course = ?1 AND half = ?2",
                params![course.to_string(), half],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| data("Notenbuch nicht gefunden."))?;
        if !matches!(
            Scale::parse(&scale),
            Some(Scale::GradesTendency | Scale::Grades)
        ) {
            return Err(data(
                "Ganze Noten gibt es nur in Notenbüchern mit Noten, nicht mit Punkten.",
            ));
        }
        let new = if whole {
            Scale::Grades
        } else {
            Scale::GradesTendency
        };
        self.conn().execute(
            "UPDATE grade_book SET scale = ?3 WHERE course = ?1 AND half = ?2",
            params![course.to_string(), half, new.as_str()],
        )?;
        Ok(())
    }

    /// Kennlinie und Schwelle des Notenbuchs.
    pub fn set_curve(&mut self, course: Uuid, half: u8, curve: &Curve) -> Result<(), CoreError> {
        let json = serde_json::to_string(curve).map_err(data)?;
        let n = self.conn().execute(
            "UPDATE grade_book SET curve = ?3 WHERE course = ?1 AND half = ?2",
            params![course.to_string(), half, json],
        )?;
        if n == 0 {
            return Err(data("Notenbuch nicht gefunden."));
        }
        Ok(())
    }

    /// Note setzen (nur durch die Lehrkraft). `None` entfernt sie.
    pub fn set_grade(
        &mut self,
        course: Uuid,
        half: u8,
        person: Uuid,
        value: Option<&str>,
    ) -> Result<(), CoreError> {
        let scale: String = self.conn().query_row(
            "SELECT scale FROM grade_book WHERE course = ?1 AND half = ?2",
            params![course.to_string(), half],
            |r| r.get(0),
        )?;
        let scale = Scale::parse(&scale).unwrap_or(Scale::GradesTendency);
        let device = self.device_id()?;
        let key = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("{course}{half}{person}").as_bytes(),
        );
        match value.map(str::trim).filter(|v| !v.is_empty()) {
            None => {
                let tx = self.conn_mut().transaction()?;
                tx.execute(
                    "DELETE FROM set_grade WHERE course = ?1 AND half = ?2 AND person = ?3",
                    params![course.to_string(), half, person.to_string()],
                )?;
                record::<()>(&tx, &device, "set_grade", &key, None)?;
                tx.commit()?;
            }
            Some(v) => {
                if grades::score_value(v, scale, &GradingKey::deutsch_sek1()).is_none() {
                    return Err(data(format!("„{v}“ ist keine gültige Note.")));
                }
                let tx = self.conn_mut().transaction()?;
                tx.execute(
                    "INSERT INTO set_grade(course, half, person, value, set_at) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(course, half, person) DO UPDATE SET value = excluded.value, set_at = excluded.set_at",
                    params![
                        course.to_string(),
                        half,
                        person.to_string(),
                        v,
                        crate::timestamp::now()
                    ],
                )?;
                record(&tx, &device, "set_grade", &key, Some(&v))?;
                tx.commit()?;
            }
        }
        Ok(())
    }

    /// Das Notenbuch mit allen Personen, Eindrücken, Werten, Vorschlag und Rechenweg.
    /// `part`: 0 = ganzes Halbjahr, 1/2 = erstes/zweites Quartal darin (Zwischenstand desselben
    /// Baums: nur Eindrücke und Leistungen aus diesem Zeitraum).
    pub fn gradebook(
        &mut self,
        course: Uuid,
        half: u8,
        part: u8,
        today: Date,
    ) -> Result<GradeBook, CoreError> {
        let mut book = self.gradebook_inner(course, half, part, today)?;
        // Wer vor dem Notenschluss in eine andere Lerngruppe gewechselt ist
        let moved = self.moved_away(course, half)?;
        for r in &mut book.rows {
            r.moved_to = moved.get(&r.person_id).cloned();
        }
        // Wer im Halbjahr aus einer anderen Lerngruppe gewechselt ist: Noten von dort
        let earlier = self.earlier_courses(course, book.start, book.end)?;
        let mut cache: HashMap<Uuid, Option<GradeBook>> = HashMap::new();
        for (person, other, label, left) in earlier {
            if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(other) {
                let has_book: bool = self.conn().query_row(
                    "SELECT EXISTS(SELECT 1 FROM grade_book WHERE course = ?1 AND half = ?2)",
                    params![other.to_string(), half],
                    |r| r.get(0),
                )?;
                slot.insert(if has_book {
                    self.gradebook_inner(other, half, 0, today).ok()
                } else {
                    None
                });
            }
            let Some(Some(ob)) = cache.get(&other) else {
                continue;
            };
            let Some(orow) = ob.rows.iter().find(|r| r.person_id == person) else {
                continue;
            };
            let entries = ob
                .assessments
                .iter()
                .filter_map(|(asm, dt)| {
                    let (raw, st) = orow.scores.get(&asm.id)?;
                    if *st != ScoreStatus::Value {
                        return None;
                    }
                    let v = match orow.percent_grades.get(&asm.id) {
                        Some(g) => format!("{raw} % ({g})"),
                        None => raw.clone(),
                    };
                    Some((asm.label.clone(), *dt, v))
                })
                .collect();
            let grade = orow
                .set_grade
                .clone()
                .or_else(|| orow.proposal.as_ref().map(|p| p.label.clone()));
            if let Some(row) = book.rows.iter_mut().find(|r| r.person_id == person) {
                row.earlier.push(Earlier {
                    course: other,
                    course_label: label,
                    left,
                    grade,
                    entries,
                });
            }
        }
        Ok(book)
    }

    /// Halbjahresnote 1 einer Person, die erst im 2. Halbjahr in `course` kam (Wechsel zum
    /// Halbjahr): aus der Lerngruppe desselben Schuljahres, in der sie zuletzt war – gesetzte Note,
    /// sonst der Vorschlag dort. (Name der alten Lerngruppe, Note, Skala.) Entscheidung 11.12.2026.
    pub fn half1_elsewhere(
        &mut self,
        course: Uuid,
        person: Uuid,
        today: Date,
    ) -> Result<Option<(String, String, Scale)>, CoreError> {
        let old: Option<(String, String)> = self
            .conn()
            .query_row(
                &format!(
                    "SELECT o.course, c.label FROM membership o JOIN course c ON c.id = o.course
                     WHERE o.person = ?2 AND o.course IN ({})
                     ORDER BY o.valid_to DESC LIMIT 1",
                    crate::profile::SOURCE_COURSES
                ),
                params![course.to_string(), person.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((old, label)) = old else {
            return Ok(None);
        };
        let Ok(book) = self.gradebook_peek(pu(&old)?, 1, 0, today) else {
            return Ok(None);
        };
        let Some(row) = book.rows.iter().find(|r| r.person_id == person) else {
            return Ok(None);
        };
        let grade = row
            .set_grade
            .clone()
            .or_else(|| row.proposal.as_ref().map(|p| p.label.clone()));
        Ok(grade.map(|g| (label, g, book.scale)))
    }

    /// Personen, die im Halbjahr vor dem Notenschluss aus `course` in eine andere Lerngruppe
    /// desselben Schuljahres gewechselt sind (dort danach im Halbjahr begonnen): Person → Name
    /// der neuen Lerngruppe. Ein Austritt ohne neue Lerngruppe zählt nicht (Abgangszeugnis).
    pub fn moved_away(&self, course: Uuid, half: u8) -> Result<HashMap<Uuid, String>, CoreError> {
        let periods = self.periods_for(course)?;
        let (start, end) = periods.halves[half as usize - 1];
        let (close, _) = self.grade_close(course, half)?;
        let mut st = self.conn().prepare(
            "SELECT m.person, c.label FROM membership m
             JOIN membership n ON n.person = m.person AND n.course <> m.course
             JOIN course c ON c.id = n.course
             JOIN course here ON here.id = m.course
             WHERE m.course = ?1 AND c.school_year = here.school_year
               AND m.valid_to IS NOT NULL AND m.valid_to >= ?2 AND m.valid_to < ?3
               AND n.valid_from <= ?4
               AND (n.valid_from = date(m.valid_to, '+1 day')
                    -- zurückgewechselt: Die Pause dort endet mit dem letzten Tag hier
                    OR EXISTS (SELECT 1 FROM membership_pause x
                               WHERE x.course = n.course AND x.person = m.person
                                 AND x.end = m.valid_to))
             ORDER BY n.valid_from",
        )?;
        let rows = st.query_map(
            params![course.to_string(), d(&start), d(&close.min(end)), d(&end)],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        let mut out = HashMap::new();
        for row in rows {
            let (p, l) = row?;
            out.entry(pu(&p)?).or_insert(l);
        }
        Ok(out)
    }

    /// Andere Lerngruppen desselben Schuljahres, aus denen Mitglieder von `course` im Zeitraum
    /// gewechselt sind (dort ausgetreten, bevor sie hier begannen): (Person, Lerngruppe, Name,
    /// letzter Tag dort).
    fn earlier_courses(
        &self,
        course: Uuid,
        start: Date,
        end: Date,
    ) -> Result<Vec<(Uuid, Uuid, String, Date)>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT o.person, o.course, c.label, o.valid_to, c.subject, here.label, here.subject
             FROM membership m
             JOIN membership o ON o.person = m.person AND o.course <> m.course
             JOIN course c ON c.id = o.course
             JOIN course here ON here.id = m.course
             WHERE m.course = ?1 AND c.school_year = here.school_year
               AND o.valid_to IS NOT NULL AND o.valid_to >= ?2 AND o.valid_to <= ?3
               AND (o.valid_to < m.valid_from
                    -- zurückgekommen: die Pause hier endet mit dem letzten Tag dort
                    OR EXISTS (SELECT 1 FROM membership_pause x
                               WHERE x.course = m.course AND x.person = m.person
                                 AND x.end = o.valid_to))
             ORDER BY o.valid_to",
        )?;
        let rows = st.query_map(params![course.to_string(), d(&start), d(&end)], |r| {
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
            let (p, c, l, t, subj, here_label, here_subj) = row?;
            // Nur dasselbe Fach (C-Punkt, zweite Runde: sonst stand 9a Geschichte im Notenbuch
            // 9b Deutsch). Ist ein Fach nicht zu erkennen, bleibt die Gruppe drin.
            if let (Some(a), Some(b)) =
                (subject_key(&subj, &l), subject_key(&here_subj, &here_label))
            {
                if a != b {
                    continue;
                }
            }
            out.push((pu(&p)?, pu(&c)?, l, pd(&t)?));
        }
        Ok(out)
    }

    /// Notenbuch lesen, ohne es anzulegen: Fehlt es (z. B. 2. Halbjahr im Oktober beim Export
    /// oder bei der Jahresnote), wird es nur zur Ansicht gebaut und wieder verworfen. Sonst
    /// übernähme das 2. Halbjahr Gewichte und Rechenart vom Oktober statt vom Halbjahreswechsel.
    pub fn gradebook_peek(
        &mut self,
        course: Uuid,
        half: u8,
        part: u8,
        today: Date,
    ) -> Result<GradeBook, CoreError> {
        let exists: bool = self
            .conn()
            .query_row(
                "SELECT 1 FROM grade_book WHERE course = ?1 AND half = ?2",
                params![course.to_string(), half],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if exists {
            return self.gradebook(course, half, part, today);
        }
        self.conn().execute_batch("SAVEPOINT nokus_peek")?;
        let res = self.gradebook(course, half, part, today);
        self.conn()
            .execute_batch("ROLLBACK TO nokus_peek; RELEASE nokus_peek")?;
        res
    }

    fn gradebook_inner(
        &mut self,
        course: Uuid,
        half: u8,
        part: u8,
        today: Date,
    ) -> Result<GradeBook, CoreError> {
        self.ensure_gradebook(course, half)?;
        let (start, end) = self.periods_for(course)?.range(half, part).ok_or_else(|| {
            data("Für Quartale zuerst die Quartalsgrenzen festlegen (Einstellungen → Zeiträume).")
        })?;
        let (template, scale, curve): (String, String, String) = self.conn().query_row(
            "SELECT template, scale, curve FROM grade_book WHERE course = ?1 AND half = ?2",
            params![course.to_string(), half],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let template = Template::parse(&template).unwrap_or(Template::DeutschSek1);
        let scale = Scale::parse(&scale).unwrap_or(Scale::GradesTendency);
        // Bayern: keine Aufrundung zur Endpunktzahl 1 (§ 29 Abs. 2 Satz 5 GSO)
        let by = self.course_land(course)? == "BY";
        let curve: Curve = serde_json::from_str(&curve).map_err(data)?;
        let nodes = self.nodes(course, half)?;
        let assessments: Vec<(Assessment, Date)> = self
            .assessments_of(course, half)?
            .into_iter()
            .filter(|(_, d)| part == 0 || (*d >= start && *d <= end))
            .collect();
        let plain: Vec<Assessment> = assessments.iter().map(|(a, _)| a.clone()).collect();
        let key = self.grading_key(course)?;

        // Eindrücke des Halbjahres je Person, chronologisch
        let mut impressions: HashMap<Uuid, Vec<String>> = HashMap::new();
        {
            let mut st = self.conn().prepare(
                "SELECT i.person, i.value FROM impression i JOIN lesson l ON l.id = i.lesson
                 WHERE l.course = ?1 AND l.date >= ?2 AND l.date <= ?3 ORDER BY l.date, l.start",
            )?;
            let rows = st.query_map(params![course.to_string(), d(&start), d(&end)], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (p, v) = row?;
                impressions.entry(pu(&p)?).or_default().push(v);
            }
        }
        let mut scores: HashMap<Uuid, HashMap<Uuid, (String, ScoreStatus)>> = HashMap::new();
        {
            let mut st = self.conn().prepare(
                "SELECT s.assessment, s.person, s.raw, s.status FROM score s
                 JOIN assessment a ON a.id = s.assessment JOIN grade_node g ON g.id = a.node
                 WHERE g.course = ?1 AND g.half = ?2",
            )?;
            let rows = st.query_map(params![course.to_string(), half], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (a, p, raw, status) = row?;
                scores
                    .entry(pu(&p)?)
                    .or_default()
                    .insert(pu(&a)?, (raw, status_from(&status)));
            }
        }
        let mut set: HashMap<Uuid, String> = HashMap::new();
        {
            let mut st = self
                .conn()
                .prepare("SELECT person, value FROM set_grade WHERE course = ?1 AND half = ?2")?;
            let rows = st.query_map(params![course.to_string(), half], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (p, v) = row?;
                set.insert(pu(&p)?, v);
            }
        }

        // Von Hand gesetzte Teilnoten (Oberstufe) zählen im Vorschlag statt der Einzelwerte –
        // nicht in TH/BY-Qualifikationsphase, dort wäre das eine Zwischenrundung (A13)
        let part_set = if self.no_rounded_parts(course)? {
            Default::default()
        } else {
            self.part_grades(course, half)?
        };
        let (klausur_node, somi_node) = part_nodes(&nodes);
        let flags = self.grade_flags(course, half)?;
        // Für „mündlich“: derselbe Baum ohne den Bereich Klausuren (Gewicht verteilt sich um)
        let oral_nodes: Vec<grades::Node> = nodes
            .iter()
            .filter(|n| Some(n.id) != klausur_node)
            .cloned()
            .collect();
        let somi_part = match part {
            1 => "somi_q1",
            2 => "somi_q2",
            _ => "somi",
        };
        let part_value = |person: Uuid, p: &str| {
            let raw = part_set.get(&(person, p.to_string()))?;
            Some((raw, grades::score_value(raw, scale, &key)?))
        };
        let fixed_for = |person: Uuid| -> HashMap<Uuid, grades::FixedPart> {
            let mut m = HashMap::new();
            for (node, p) in [(klausur_node, "klausur"), (somi_node, somi_part)] {
                // Die Klausurnote KG gilt nur für das ganze Halbjahr
                if p == "klausur" && part != 0 {
                    continue;
                }
                let Some(node) = node else { continue };
                if let Some((raw, value)) = part_value(person, p) {
                    let detail = "von Hand gesetzt";
                    let raw = raw.clone();
                    m.insert(node, grades::FixedPart { detail, raw, value });
                } else if p == "somi" {
                    // Halbjahr ohne gesetzte SoMi-Note: Mittel der beiden Quartalsnoten
                    // (Entscheidung 21.12.2026). Mit nur einer zählen die Einzelwerte.
                    if let (Some((r1, v1)), Some((r2, v2))) =
                        (part_value(person, "somi_q1"), part_value(person, "somi_q2"))
                    {
                        let fixed = grades::FixedPart {
                            detail: "Mittel der Quartalsnoten",
                            raw: format!("{r1} und {r2}"),
                            value: (v1 + v2) / 2.0,
                        };
                        m.insert(node, fixed);
                    }
                }
            }
            m
        };

        // Alle, die im Halbjahr (bis heute) Mitglied waren: Wer vor Notenschluss austritt,
        // braucht trotzdem eine Note; wer erst ab nächster Woche kommt, noch nicht.
        let upto = today.clamp(start, end);
        let mut all_pauses = self.pauses(course)?;
        let mut rows = Vec::new();
        for m in self.members_between(course, start, upto)? {
            let left = m.valid_to.filter(|t| *t < end);
            let joined = Some(m.valid_from).filter(|f| *f > start);
            let pauses: Vec<(Date, Date)> = all_pauses
                .remove(&m.person_id)
                .unwrap_or_default()
                .into_iter()
                .filter(|(s, e)| *s <= end && *e >= start)
                .collect();
            let imps = impressions.remove(&m.person_id).unwrap_or_default();
            let symbols: Vec<&str> = imps.iter().map(String::as_str).collect();
            let imp = evaluate_impressions(&symbols, &curve);
            let own = scores.remove(&m.person_id).unwrap_or_default();
            let percent_grades = own
                .iter()
                .filter_map(|(a, (raw, st))| {
                    let asm = plain.iter().find(|x| x.id == *a)?;
                    if asm.scale != Scale::Percent || *st != ScoreStatus::Value {
                        return None;
                    }
                    grades::score_value(raw, Scale::Percent, &key)
                        .map(|v| (*a, grades::tendency_label(v)))
                })
                .collect();
            let my_flags = flags.get(&m.person_id);
            let oral = my_flags.is_some_and(|f| f.contains(&crate::flags::GradeFlag::Oral))
                && klausur_node.is_some();
            let ungraded = my_flags.is_some_and(|f| f.contains(&crate::flags::GradeFlag::Ungraded));
            let mut evaluation = grades::evaluate_fixed(
                if oral { &oral_nodes } else { &nodes },
                &plain,
                &|a| own.get(&a).cloned(),
                imp.as_ref(),
                &key,
                &fixed_for(m.person_id),
            );
            if oral {
                evaluation.explanation.insert(
                    0,
                    "mündlich: Klausuren entfallen, nur Sonstige Mitarbeit".into(),
                );
                evaluation.notes.insert(
                    0,
                    "Mündlich: Die Klausuren entfallen, es zählt nur die Sonstige Mitarbeit."
                        .into(),
                );
            }
            let proposal = (!ungraded)
                .then_some(())
                .and(evaluation.value)
                .map(|v| match scale {
                    Scale::Points if by => grades::propose_points_by(v),
                    Scale::Points => grades::propose_points(v),
                    Scale::Grades => grades::propose_whole(v),
                    _ => grades::propose_tendency(v),
                });
            rows.push(GradeRow {
                person_id: m.person_id,
                last_name: m.last_name,
                first_name: m.first_name,
                impressions: imps,
                impression_result: imp,
                scores: own,
                percent_grades,
                evaluation,
                proposal,
                set_grade: set.remove(&m.person_id),
                left,
                joined,
                pauses,
                ungraded,
                oral,
                earlier: Vec::new(),
                moved_to: None,
            });
        }
        let colors = self.book_colors(&nodes, &assessments)?;
        let shown: Vec<Uuid> = rows.iter().map(|r| r.person_id).collect();
        Ok(GradeBook {
            course,
            half,
            start,
            end,
            template,
            scale,
            curve,
            nodes,
            assessments,
            gaps: self.gaps_for(course, &shown)?,
            colors,
            nrw: self.course_land(course)? == "NW",
            mean: course_mean(&rows),
            rows,
        })
    }

    /// Rechnung über das ganze Schuljahr (Bayern, Jahresfortgangsnote nach § 28 GSO): alle
    /// Leistungen beider Halbjahre und alle Eindrücke des Jahres im Notenbaum des 2. Halbjahres.
    /// Leistungen des 1. Halbjahres zählen in dem Bereich mit gleichem Namen (und gleichem
    /// übergeordnetem Bereich); gibt es ihn im 2. Halbjahr nicht, zählen sie nicht. Liefert je
    /// Person die Rechnung und die Zahl nicht zuordenbarer Leistungen.
    pub fn year_evaluations(
        &mut self,
        course: Uuid,
        today: Date,
    ) -> Result<(Vec<(Uuid, Evaluation)>, usize), CoreError> {
        self.ensure_gradebook(course, 1)?;
        self.ensure_gradebook(course, 2)?;
        let periods = self.periods_for(course)?;
        let (Some((start, _)), Some((_, end))) = (periods.range(1, 0), periods.range(2, 0)) else {
            return Ok((Vec::new(), 0));
        };
        let curve: String = self.conn().query_row(
            "SELECT curve FROM grade_book WHERE course = ?1 AND half = 2",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let curve: Curve = serde_json::from_str(&curve).map_err(data)?;
        let nodes2 = self.nodes(course, 2)?;
        let nodes1 = self.nodes(course, 1)?;
        let path = |nodes: &[Node], n: &Node| -> String {
            let parent = n
                .parent
                .and_then(|p| nodes.iter().find(|x| x.id == p))
                .map(|p| p.label.clone())
                .unwrap_or_default();
            format!("{parent}/{}", n.label)
        };
        let mut to2: HashMap<Uuid, Uuid> = HashMap::new();
        for n in &nodes1 {
            let p = path(&nodes1, n);
            if let Some(m) = nodes2.iter().find(|m| path(&nodes2, m) == p) {
                to2.insert(n.id, m.id);
            }
        }
        let mut plain: Vec<Assessment> = Vec::new();
        let mut unmapped = 0;
        for (mut a, _) in self.assessments_of(course, 1)? {
            match to2.get(&a.node) {
                Some(n) => {
                    a.node = *n;
                    plain.push(a);
                }
                None => unmapped += 1,
            }
        }
        plain.extend(self.assessments_of(course, 2)?.into_iter().map(|(a, _)| a));
        let key = self.grading_key(course)?;
        let mut impressions: HashMap<Uuid, Vec<String>> = HashMap::new();
        {
            let mut st = self.conn().prepare(
                "SELECT i.person, i.value FROM impression i JOIN lesson l ON l.id = i.lesson
                 WHERE l.course = ?1 AND l.date >= ?2 AND l.date <= ?3 ORDER BY l.date, l.start",
            )?;
            let rows = st.query_map(params![course.to_string(), d(&start), d(&end)], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (p, v) = row?;
                impressions.entry(pu(&p)?).or_default().push(v);
            }
        }
        let mut scores: HashMap<Uuid, HashMap<Uuid, (String, ScoreStatus)>> = HashMap::new();
        {
            let mut st = self.conn().prepare(
                "SELECT s.assessment, s.person, s.raw, s.status FROM score s
                 JOIN assessment a ON a.id = s.assessment JOIN grade_node g ON g.id = a.node
                 WHERE g.course = ?1",
            )?;
            let rows = st.query_map([course.to_string()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (a, p, raw, status) = row?;
                scores
                    .entry(pu(&p)?)
                    .or_default()
                    .insert(pu(&a)?, (raw, status_from(&status)));
            }
        }
        let mut out = Vec::new();
        for m in self.members_between(course, start, today.clamp(start, end))? {
            let imps = impressions.remove(&m.person_id).unwrap_or_default();
            let symbols: Vec<&str> = imps.iter().map(String::as_str).collect();
            let imp = evaluate_impressions(&symbols, &curve);
            let own = scores.remove(&m.person_id).unwrap_or_default();
            let ev = evaluate(
                &nodes2,
                &plain,
                &|a| own.get(&a).cloned(),
                imp.as_ref(),
                &key,
            );
            out.push((m.person_id, ev));
        }
        Ok((out, unmapped))
    }

    /// Notenspiegel einer Leistung: Verteilung auf die Notenstufen 1–6, Durchschnitt,
    /// Nachschreiben, Befreite und Fehlende (Mitglieder am Tag der Leistung ohne Wert).
    pub fn assessment_stats(&self, assessment: Uuid) -> Result<AssessmentStats, CoreError> {
        let (label, date, scale, course, course_label): (String, String, String, String, String) =
            self.conn()
                .query_row(
                    "SELECT a.label, a.date, a.scale, g.course, c.label FROM assessment a
                     JOIN grade_node g ON g.id = a.node JOIN course c ON c.id = g.course
                     WHERE a.id = ?1",
                    [assessment.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?
                .ok_or_else(|| data("Leistung nicht gefunden."))?;
        let scale = Scale::parse(&scale).unwrap_or(Scale::GradesTendency);
        let date = pd(&date)?;
        let key = self.grading_key(Uuid::parse_str(&course).map_err(data)?)?;
        let mut st = self
            .conn()
            .prepare("SELECT person, raw, status FROM score WHERE assessment = ?1")?;
        let rows = st
            .query_map([assessment.to_string()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut values = Vec::new();
        let (mut makeup, mut exempt) = (0, 0);
        let mut with_entry = Vec::new();
        for (p, raw, status) in rows {
            with_entry.push(p);
            match status_from(&status) {
                ScoreStatus::Value => {
                    if let Some(v) = grades::score_value(&raw, scale, &key) {
                        values.push(v);
                    }
                }
                ScoreStatus::MakeupPending => makeup += 1,
                ScoreStatus::Exempt => exempt += 1,
            }
        }
        let missing = self
            .members(pu(&course)?, date)?
            .iter()
            .filter(|m| !with_entry.contains(&m.person_id.to_string()))
            .count() as u32;
        Ok(AssessmentStats {
            label,
            course_label,
            date,
            scale,
            distribution: grades::distribution(&values),
            makeup,
            exempt,
            missing,
        })
    }
}

/// Notenspiegel einer Leistung.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AssessmentStats {
    pub label: String,
    pub course_label: String,
    pub date: Date,
    pub scale: Scale,
    pub distribution: grades::Distribution,
    pub makeup: u32,
    pub exempt: u32,
    pub missing: u32,
}

/// Bereiche, für die Teilnoten gesetzt werden: (Klausuren, Sonstige Mitarbeit). Klausuren ist
/// der oberste Bereich „Klausuren“; Sonstige Mitarbeit der einzige andere oberste Bereich.
pub(crate) fn part_nodes(nodes: &[grades::Node]) -> (Option<Uuid>, Option<Uuid>) {
    let top: Vec<&grades::Node> = nodes.iter().filter(|n| n.parent.is_none()).collect();
    let klausur = top.iter().find(|n| n.label == "Klausuren").map(|n| n.id);
    let rest: Vec<&&grades::Node> = top.iter().filter(|n| Some(n.id) != klausur).collect();
    let somi = (rest.len() == 1).then(|| rest[0].id);
    (klausur, somi)
}

#[cfg(test)]
mod subject_tests {
    use super::subject_key;
    #[test]
    fn fach_aus_name_oder_feld() {
        assert_eq!(subject_key("", "9b Deutsch").as_deref(), Some("deutsch"));
        assert_eq!(subject_key("", "Q1 D LK").as_deref(), Some("deutsch"));
        assert_eq!(
            subject_key("GE", "9a irgendwas").as_deref(),
            Some("geschichte")
        );
        assert_eq!(subject_key("", "Deutsch AG").as_deref(), Some("deutsch"));
        assert_eq!(subject_key("", "9b").as_deref(), None);
        assert_ne!(
            subject_key("", "9a Geschichte"),
            subject_key("", "9b Deutsch")
        );
    }
}

/// Fach einer Lerngruppe zum Vergleichen: das Fachfeld, sonst das Wort nach der Klasse im Namen
/// („9b Deutsch“ → deutsch, „Q1 D LK“ → deutsch). `None`, wenn nichts zu erkennen ist.
pub(crate) fn subject_key(subject: &str, label: &str) -> Option<String> {
    let pick = if !subject.trim().is_empty() {
        subject.trim().to_string()
    } else {
        let t: Vec<&str> = label.split_whitespace().collect();
        let first = t.first()?.to_uppercase();
        let class = first.starts_with(|c: char| c.is_ascii_digit())
            || [
                "EF", "E1", "E2", "Q1", "Q2", "Q3", "Q4", "J1", "J2", "S1", "S2", "S3", "S4",
            ]
            .contains(&first.as_str());
        if class {
            t.get(1)?.to_string()
        } else {
            t[0].to_string()
        }
    };
    Some(crate::import::subject_name(&pick).to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::schedule::Slot;
    use crate::setup::ImportPerson;
    use time::macros::{date, time};
    use time::Weekday;

    /// Berlin (Entscheidung 11.12.2026): LK im 1.–3. Kurshalbjahr Klausuren ½, GK ⅓,
    /// 4. Kurshalbjahr stets ⅓ – auch wenn das 2. Halbjahr die Gewichte des 1. übernimmt.
    #[test]
    fn berlin_klausuranteil_nach_kursart() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[8; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BE",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2026 - 10 - 01);
        let klausuren = |s: &mut Store, c: Uuid, half: u8| -> f64 {
            s.gradebook(c, half, 0, today)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.label == "Klausuren" && n.parent.is_none())
                .unwrap()
                .weight
        };
        let third = 100.0 / 3.0;
        let lk11 = s.create_course(y.id, "11 Deutsch LK", "", "", "").unwrap();
        assert_eq!(klausuren(&mut s, lk11.id, 1), 50.0);
        assert_eq!(klausuren(&mut s, lk11.id, 2), 50.0);
        // Kursart aus dem Feld statt aus dem Namen
        let lk_feld = s
            .create_course(y.id, "11 Geschichte", "", "", "LK")
            .unwrap();
        assert_eq!(klausuren(&mut s, lk_feld.id, 1), 50.0);
        let gk11 = s.create_course(y.id, "11 Deutsch GK", "", "", "").unwrap();
        assert!((klausuren(&mut s, gk11.id, 1) - third).abs() < 1e-9);
        // 4. Kurshalbjahr: stets ein Drittel, obwohl das 1. Halbjahr die Hälfte hatte
        let lk12 = s.create_course(y.id, "12 Deutsch LK", "", "", "").unwrap();
        assert_eq!(klausuren(&mut s, lk12.id, 1), 50.0);
        assert!((klausuren(&mut s, lk12.id, 2) - third).abs() < 1e-9);
        // Hinweis im Dialog
        assert!(s
            .weights_hint(lk11.id, 1)
            .unwrap()
            .unwrap()
            .contains("Projektarbeit"));
        assert!(s
            .weights_hint(lk12.id, 2)
            .unwrap()
            .unwrap()
            .contains("stets"));
        let sek1 = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        assert_eq!(s.weights_hint(sek1.id, 1).unwrap(), None);
    }

    #[test]
    fn notenbuch_durchlauf() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[6; 32]).unwrap();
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
                ImportPerson {
                    last_name: "Muster".into(),
                    first_name: "Anna".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                },
                ImportPerson {
                    last_name: "Beispiel".into(),
                    first_name: "Ben".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                },
            ],
            date!(2026 - 09 - 01),
        )
        .unwrap();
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
        s.save_timetable(y.id, date!(2026 - 11 - 02), &[slot], "test")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 02)).unwrap();

        let today = date!(2026 - 12 - 01);
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        assert_eq!(b.template, Template::DeutschSek1);
        assert_eq!(b.rows.len(), 2);
        assert!(b.rows.iter().all(|r| r.proposal.is_none()));
        let anna = b
            .rows
            .iter()
            .find(|r| r.first_name == "Anna")
            .unwrap()
            .person_id;

        // Eindrücke in zwei Stunden
        for day in [date!(2026 - 11 - 06), date!(2026 - 11 - 13)] {
            let l = s.lessons_on(day).unwrap()[0].id;
            s.set_impression(l, anna, Some("+"), None).unwrap();
        }
        let schriftlich = b
            .nodes
            .iter()
            .find(|n| n.label == "Schriftlich")
            .unwrap()
            .id;
        let ka1 = s
            .add_assessment(schriftlich, "KA 1", date!(2026 - 11 - 20), Scale::Percent)
            .unwrap();
        assert!(s.set_score(ka1, anna, "abc", ScoreStatus::Value).is_err());
        // mit Prozentzeichen eingegeben: gespeichert wird nur die Zahl (sonst „73 % %“)
        s.set_score(ka1, anna, " 73 %", ScoreStatus::Value).unwrap(); // 2−
        let raw: String = s
            .conn()
            .query_row(
                "SELECT raw FROM score WHERE assessment = ?1",
                [ka1.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(raw, "73");

        // Notenspiegel: Anna 2−, Ben fehlt noch
        let st = s.assessment_stats(ka1).unwrap();
        assert_eq!(st.distribution.counts, [0, 1, 0, 0, 0, 0]);
        assert_eq!((st.distribution.n, st.missing, st.makeup), (1, 1, 0));
        assert_eq!(st.course_label, "9b Deutsch");

        // befreit und nachschreiben zählen getrennt und nicht als fehlend; „befreit“ steht so
        // auch im Rechenweg (nicht „unlesbar“)
        let ben = b
            .rows
            .iter()
            .find(|r| r.first_name == "Ben")
            .unwrap()
            .person_id;
        s.set_score(ka1, ben, "", ScoreStatus::Exempt).unwrap();
        let st = s.assessment_stats(ka1).unwrap();
        assert_eq!(
            (st.distribution.n, st.makeup, st.exempt, st.missing),
            (1, 0, 1, 0)
        );
        let bb = s.gradebook(c.id, 1, 0, today).unwrap();
        let ben_row = bb.rows.iter().find(|r| r.person_id == ben).unwrap();
        let item = &ben_row
            .evaluation
            .breakdown
            .iter()
            .find(|r| r.label == "Schriftlich")
            .unwrap()
            .items[0];
        assert_eq!(
            (item.counts, item.note.as_deref()),
            (false, Some("befreit"))
        );
        s.set_score(ka1, ben, "", ScoreStatus::MakeupPending)
            .unwrap();
        let st = s.assessment_stats(ka1).unwrap();
        assert_eq!(
            (st.distribution.n, st.makeup, st.exempt, st.missing),
            (1, 1, 0, 0)
        );
        // wieder leer: fehlt
        s.set_score(ka1, ben, "", ScoreStatus::Value).unwrap();
        assert_eq!(s.assessment_stats(ka1).unwrap().missing, 1);

        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let r = b.rows.iter().find(|r| r.person_id == anna).unwrap();
        assert_eq!(r.impressions, vec!["+", "+"]);
        // Schriftlich 2,33 · SoMi nur Eindrücke 2,0 → 2,17 → 2 (nächste Drittelstufe)
        let v = r.evaluation.value.unwrap();
        assert!((v - (7.0 / 3.0 + 2.0) / 2.0).abs() < 0.01);
        assert!(r.evaluation.uncertain, "nur 2 Eindrücke");
        assert!(r.proposal.is_some());

        // Gesperrtes Gewicht in der Oberstufe, Vorlage nur ohne Leistungen
        // eigene Meldung statt eines Fehlers der Datenbank, und der Baum bleibt
        let err = s
            .apply_template(c.id, 1, Template::GeschichteSek1)
            .unwrap_err();
        assert!(
            matches!(&err, CoreError::Data(m) if m.contains("keine Leistungen")),
            "{err:?}"
        );
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        assert_eq!(b.template, Template::DeutschSek1);
        assert_eq!(b.assessments.len(), 1);
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        let qb = s.gradebook(q.id, 1, 0, today).unwrap();
        assert_eq!(qb.scale, Scale::Points);
        let klaus = qb.nodes.iter().find(|n| n.label == "Klausuren").unwrap().id;
        assert!(s.set_node_weight(klaus, 60.0).is_err());
        // die Sperre kommt auch in der Ansicht an: Q-Phase gesperrt, Sek I frei
        assert!(qb
            .nodes
            .iter()
            .filter(|n| n.parent.is_none())
            .all(|n| n.locked));
        assert!(b.nodes.iter().all(|n| !n.locked));

        // Note setzen und entfernen
        s.set_grade(c.id, 1, anna, Some("2")).unwrap();
        assert!(s.set_grade(c.id, 1, anna, Some("x")).is_err());
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        assert_eq!(
            b.rows
                .iter()
                .find(|r| r.person_id == anna)
                .unwrap()
                .set_grade
                .as_deref(),
            Some("2")
        );
        s.set_grade(c.id, 1, anna, None).unwrap();
        s.delete_assessment(ka1).unwrap();
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        assert!(b.assessments.is_empty());
    }

    fn person(first: &str) -> ImportPerson {
        ImportPerson {
            last_name: "Muster".into(),
            first_name: first.into(),
            gender: String::new(),
            source_ref: String::new(),
        }
    }

    /// Jahresnote über das ganze Schuljahr: Leistungen des 1. Halbjahres zählen im Bereich
    /// gleichen Namens im 2.; ohne Gegenstück werden sie gezählt und nicht eingerechnet.
    #[test]
    fn jahresnote_ordnet_bereiche_nach_namen_zu() {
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
        s.add_people(c.id, &[person("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 06 - 01);
        let b1 = s.gradebook(c.id, 1, 0, today).unwrap();
        let node = |l: &str| b1.nodes.iter().find(|n| n.label == l).unwrap().id;
        let ka = s
            .add_assessment(
                node("Schriftlich"),
                "KA 1",
                date!(2026 - 10 - 01),
                Scale::GradesTendency,
            )
            .unwrap();
        let su = s
            .add_assessment(
                node("Abgaben/SÜ"),
                "SÜ 1",
                date!(2026 - 10 - 02),
                Scale::GradesTendency,
            )
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        s.set_score(su, anna, "2", ScoreStatus::Value).unwrap();
        s.gradebook(c.id, 2, 0, today).unwrap();
        let (ev, unmapped) = s.year_evaluations(c.id, today).unwrap();
        assert_eq!(unmapped, 0);
        let mit_ka = ev[0].1.value.unwrap();
        assert!(mit_ka > 2.0 + 1e-9, "KA 1 zählt mit: {mit_ka}");
        // „Schriftlich“ heißt im 1. Halbjahr anders: KA 1 fällt heraus und wird gemeldet
        s.conn()
            .execute(
                "UPDATE grade_node SET label = 'Klassenarbeiten'
                  WHERE course = ?1 AND half = 1 AND label = 'Schriftlich'",
                [c.id.to_string()],
            )
            .unwrap();
        let (ev, unmapped) = s.year_evaluations(c.id, today).unwrap();
        assert_eq!(unmapped, 1);
        assert!((ev[0].1.value.unwrap() - 2.0).abs() < 1e-9);
    }

    /// Von Hand gesetzte Teilnoten zählen im richtigen Abschnitt: im Quartal die SoMi des
    /// Quartals, im Halbjahr die SoMi und die Klausurnote des Halbjahres; die gesetzte
    /// Klausurnote nie im Quartal.
    #[test]
    fn gesetzte_teilnoten_je_abschnitt() {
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
        s.set_periods(
            y.id,
            None,
            [
                (date!(2026 - 08 - 01), date!(2027 - 01 - 31)),
                (date!(2027 - 02 - 01), date!(2027 - 07 - 31)),
            ],
            Some([date!(2026 - 11 - 15), date!(2027 - 04 - 15)]),
        )
        .unwrap();
        let c = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        s.add_people(c.id, &[person("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 01 - 20);
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let klaus = b.nodes.iter().find(|n| n.label == "Klausuren").unwrap().id;
        let k1 = s
            .add_assessment(klaus, "Klausur 1", date!(2026 - 10 - 01), Scale::Points)
            .unwrap();
        let k2 = s
            .add_assessment(klaus, "Klausur 2", date!(2026 - 12 - 10), Scale::Points)
            .unwrap();
        s.set_score(k1, anna, "6", ScoreStatus::Value).unwrap();
        s.set_score(k2, anna, "10", ScoreStatus::Value).unwrap();
        for (part, v) in [
            ("somi_q1", "12"),
            ("somi_q2", "4"),
            ("somi", "8"),
            ("klausur", "12"),
        ] {
            s.set_part_grade(c.id, 1, part, anna, Some(v)).unwrap();
        }
        let label = |s: &mut Store, part: u8| {
            s.gradebook(c.id, 1, part, today).unwrap().rows[0]
                .proposal
                .clone()
                .unwrap()
                .label
        };
        // 50 : 50, Punkte linear: 1. Quartal (6 + 12) / 2, 2. Quartal (10 + 4) / 2,
        // Halbjahr gesetzte Klausurnote und SoMi (12 + 8) / 2
        assert_eq!(label(&mut s, 1), "9");
        assert_eq!(label(&mut s, 2), "7");
        assert_eq!(label(&mut s, 0), "10");
        // ohne gesetzte Klausurnote zählen im Halbjahr die Klausuren selbst: (8 + 8) / 2
        s.set_part_grade(c.id, 1, "klausur", anna, None).unwrap();
        assert_eq!(label(&mut s, 0), "8");
    }

    /// Entscheidung 21.12.2026: Quartalsnoten der Sek I (Gesamtnote) stehen im Profil und im
    /// Export, ändern aber den Vorschlag des Halbjahres nicht.
    #[test]
    fn quartalsnoten_sek1_nur_zur_uebersicht() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[8; 32]).unwrap();
        let (a, b) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        let y = s.create_school_year("2026/27", a, b, "NRW").unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        s.add_people(c.id, &[person("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 03 - 20);
        let book = s.gradebook(c.id, 2, 0, today).unwrap();
        let mut areas = book.nodes.iter();
        let node = areas.find(|n| n.kind == grades::NodeKind::Assessments);
        let day = date!(2027 - 03 - 01);
        let ka = s
            .add_assessment(node.unwrap().id, "KA 1", day, Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "2", ScoreStatus::Value).unwrap();
        let before = s.gradebook(c.id, 2, 0, today).unwrap().rows.remove(0);
        for (part, v) in [("note_q1", "4-"), ("note_q2", "5")] {
            s.set_part_grade(c.id, 2, part, anna, Some(v)).unwrap();
        }
        assert!(s
            .set_part_grade(c.id, 2, "note_q1", anna, Some("7"))
            .is_err());
        let after = s.gradebook(c.id, 2, 0, today).unwrap().rows.remove(0);
        assert!(before.proposal.is_some());
        assert_eq!(before.proposal, after.proposal);
        assert_eq!(before.evaluation, after.evaluation);
        // 2. Halbjahr: 3. und 4. Quartal
        let p = s.person_profile(c.id, anna, 2, today).unwrap();
        assert_eq!(p.quarter_grades, [(3, "4-".into()), (4, "5".into())]);
        assert_eq!(
            crate::n42export::part_label("note_q1", 2),
            "Quartalsnote 3. Quartal"
        );
    }

    /// Entscheidung 21.12.2026: Ohne gesetzte SoMi-Halbjahresnote zählt im Halbjahr das Mittel
    /// der beiden Quartalsnoten; mit nur einer zählen die Einzelwerte, eine gesetzte geht vor.
    #[test]
    fn quartalsnoten_im_halbjahresvorschlag() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[8; 32]).unwrap();
        let (a, b) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        let y = s.create_school_year("2026/27", a, b, "NRW").unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        s.add_people(c.id, &[person("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 01 - 20);
        let book = s.gradebook(c.id, 1, 0, today).unwrap();
        let (klaus, somi) = part_nodes(&book.nodes);
        let k1 = s
            .add_assessment(klaus.unwrap(), "K1", date!(2026 - 10 - 01), Scale::Points)
            .unwrap();
        s.set_score(k1, anna, "6", ScoreStatus::Value).unwrap();
        let mut set = |part: &str, v: Option<&str>| {
            s.set_part_grade(c.id, 1, part, anna, v).unwrap();
            let r = s.gradebook(c.id, 1, 0, today).unwrap().rows.remove(0);
            let row = r
                .evaluation
                .breakdown
                .into_iter()
                .find(|x| Some(x.node) == somi)
                .unwrap();
            // Der Kern rechnet in Notenwerten; hier zurück in Punkte
            let points = |v: f64| ((17.0 - 3.0 * v) * 1e6).round() / 1e6;
            let total = points(r.evaluation.value.unwrap());
            (total, row.value.map(points), row.detail, row.fixed)
        };
        // Nur eine Quartalsnote: SoMi bleibt leer, es zählt die Klausur allein
        let (v, somi_value, _, fixed) = set("somi_q1", Some("12"));
        assert_eq!((v, somi_value, fixed), (6.0, None, None));
        // Beide: (12 + 9) / 2 = 10,5 ungerundet, 50 : 50 mit der Klausur
        let (v, somi_value, detail, fixed) = set("somi_q2", Some("9"));
        assert_eq!((v, somi_value), (8.25, Some(10.5)));
        assert_eq!(detail.as_deref(), Some("Mittel der Quartalsnoten"));
        assert_eq!(fixed.as_deref(), Some("12 und 9"));
        // Gesetzte Halbjahresnote geht vor
        let (v, somi_value, detail, _) = set("somi", Some("14"));
        assert_eq!((v, somi_value), (10.0, Some(14.0)));
        assert_eq!(detail.as_deref(), Some("von Hand gesetzt"));
    }

    /// Bayern: keine Aufrundung zur Endpunktzahl 1 (§ 29 Abs. 2 Satz 5 GSO) – auch im
    /// Notenbuch; in NRW wird 0,5 Punkte zu 1 gerundet.
    #[test]
    fn bayern_keine_aufrundung_im_notenbuch() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[8; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BY",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "Q12 Deutsch", "", "", "").unwrap();
        s.add_people(c.id, &[person("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        let today = date!(2026 - 12 - 01);
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let node = b
            .nodes
            .iter()
            .find(|n| n.kind == grades::NodeKind::Assessments)
            .unwrap()
            .id;
        for (i, raw) in ["0", "1"].into_iter().enumerate() {
            let a = s
                .add_assessment(
                    node,
                    &format!("Nachweis {i}"),
                    date!(2026 - 10 - 01),
                    Scale::Points,
                )
                .unwrap();
            s.set_score(a, anna, raw, ScoreStatus::Value).unwrap();
        }
        let label = |s: &mut Store| {
            s.gradebook(c.id, 1, 0, today).unwrap().rows[0]
                .proposal
                .clone()
                .unwrap()
                .label
        };
        assert_eq!(label(&mut s), "0");
        s.set_school_year_land(y.id, "NRW").unwrap();
        assert_eq!(label(&mut s), "1");
    }

    /// Ganze Noten ohne Tendenz (Vergleich mit TeacherTool, 22.12.2026): Umschalten je Notenbuch,
    /// Vorschlag ohne Tendenz, Eingabe nur 1–6, vorhandene Leistungen behalten ihre Werte, das
    /// 2. Halbjahr übernimmt die Einstellung, Notenbücher mit Punkten lehnen sie ab.
    #[test]
    fn ganze_noten_im_notenbuch() {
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
        let c = s.create_course(y.id, "7a Deutsch", "", "", "").unwrap();
        s.add_people(c.id, &[person("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        let today = date!(2026 - 12 - 01);
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        assert_eq!(b.scale, Scale::GradesTendency);
        let node = |l: &str| b.nodes.iter().find(|n| n.label == l).unwrap().id;
        // Vorher eingetragen, mit Tendenz: bleibt erhalten
        let alt = s
            .add_assessment(
                node("Schriftlich"),
                "KA 1",
                date!(2026 - 10 - 01),
                Scale::GradesTendency,
            )
            .unwrap();
        s.set_score(alt, anna, "2-", ScoreStatus::Value).unwrap();

        s.set_whole_grades(c.id, 1, true).unwrap();
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        assert_eq!(b.scale, Scale::Grades);
        let neu = s
            .add_assessment(
                node("Schriftlich"),
                "KA 2",
                date!(2026 - 11 - 01),
                Scale::Grades,
            )
            .unwrap();
        assert!(s.set_score(neu, anna, "3+", ScoreStatus::Value).is_err());
        s.set_score(neu, anna, "3", ScoreStatus::Value).unwrap();
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let row = b.rows.iter().find(|r| r.person_id == anna).unwrap();
        assert_eq!(row.scores.len(), 2, "KA 1 mit Tendenz zählt weiter");
        let p = row.proposal.as_ref().unwrap();
        // 2− (2,33) und 3 → 2,67: ganze Note 3, ohne Grenzfall
        assert_eq!(p.label, "3");
        assert!(p.alternative.is_none());
        // Gesetzt wird ebenfalls nur eine ganze Note
        assert!(s.set_grade(c.id, 1, anna, Some("3+")).is_err());
        s.set_grade(c.id, 1, anna, Some("3")).unwrap();

        // 2. Halbjahr: übernimmt die ganzen Noten aus dem 1.
        assert_eq!(s.gradebook(c.id, 2, 0, today).unwrap().scale, Scale::Grades);
        // Zurück auf Tendenzen
        s.set_whole_grades(c.id, 2, false).unwrap();
        assert_eq!(
            s.gradebook(c.id, 2, 0, today).unwrap().scale,
            Scale::GradesTendency
        );

        // Punkte (Oberstufe): keine ganzen Noten
        let q = s.create_course(y.id, "Q1 Deutsch GK", "", "", "").unwrap();
        s.gradebook(q.id, 1, 0, today).unwrap();
        s.apply_template(q.id, 1, Template::OberstufeSchriftlich)
            .unwrap();
        assert!(s.set_whole_grades(q.id, 1, true).is_err());
        assert!(s.set_whole_grades(Uuid::nil(), 1, true).is_err());
    }

    /// Kursdurchschnitt: Mittel der gerechneten Werte; wer (noch) keinen Wert hat, zählt nicht
    /// mit, steht aber in „von“. Wer nicht benotet wird, zählt gar nicht.
    #[test]
    fn kursdurchschnitt() {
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
        let c = s.create_course(y.id, "8c Deutsch", "", "", "").unwrap();
        s.add_people(
            c.id,
            &[person("Anna"), person("Ben"), person("Cem")],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let today = date!(2026 - 12 - 01);
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        assert_eq!(b.mean, None, "ohne Werte kein Durchschnitt");
        let id = |n: &str| b.rows.iter().find(|r| r.first_name == n).unwrap().person_id;
        let (anna, ben) = (id("Anna"), id("Ben"));
        let node = b
            .nodes
            .iter()
            .find(|n| n.label == "Schriftlich")
            .unwrap()
            .id;
        let ka = s
            .add_assessment(node, "KA 1", date!(2026 - 10 - 01), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "2", ScoreStatus::Value).unwrap();
        s.set_score(ka, ben, "3-", ScoreStatus::Value).unwrap();
        let m = s.gradebook(c.id, 1, 0, today).unwrap().mean.unwrap();
        assert_eq!((m.n, m.of), (2, 3));
        let erwartet = (2.0 + 10.0 / 3.0) / 2.0;
        assert!((m.value - erwartet).abs() < 1e-9, "{}", m.value);
        // Die gerechneten Werte selbst ergeben denselben Durchschnitt
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let vals: Vec<f64> = b.rows.iter().filter_map(|r| r.evaluation.value).collect();
        assert!((vals.iter().sum::<f64>() / vals.len() as f64 - m.value).abs() < 1e-9);
    }
}
