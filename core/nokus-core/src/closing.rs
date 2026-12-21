//! Abschluss-Prüfliste (20 Konzept/Abschluss-Prüfliste.md, entschieden 07.12.2026).
//!
//! Vor dem **Notenschluss** eines Halbjahres zeigt NoKuS je Lerngruppe, was vor der
//! Zeugniskonferenz noch fehlt. NoKuS prüft nur und setzt nichts selbst.
//!
//! - „muss“-Punkte verschwinden erst, wenn die Ursache behoben ist (Note gesetzt, Wert
//!   eingetragen, Fehlstunde entschieden …).
//! - „prüfen“-Punkte (wenige Eindrücke, starke Abweichung) lassen sich je Person als „gesehen“
//!   abhaken. Der Haken liegt in `closing_mark` und wandert mit dem Abgleich.
//! - Der Notenschluss ist ein optionales Datum je Halbjahr (Tabelle `period`, Art `grade_close`,
//!   für das Schuljahr oder abweichend je Lerngruppe). Ohne Eintrag gilt Halbjahresende − 14 Tage.
//! - In der Oberstufe merkt sich NoKuS, wann Noten42 zuletzt gefüllt wurde, und meldet danach
//!   geänderte Noten.

use std::collections::HashSet;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::{Date, Duration};
use uuid::Uuid;

use crate::deadlines::DeadlineKind;
use crate::grades::{self, ScoreStatus, Template};
use crate::setup::{d, pd};
use crate::store::Store;
use crate::CoreError;

/// So lange vor dem Notenschluss erscheint die Liste unter „Offen“.
pub const LEAD_DAYS: i64 = 21;
/// So lange vor dem Quartalsende erinnert „Offen“ an fehlende Quartalsnoten; viele Schulen
/// setzen die Frist zum Eintragen etwas früher (Entscheidung 21.12.2026).
pub const QUARTER_LEAD_DAYS: i64 = 14;
/// Notenschluss ohne eigenes Datum: so viele Tage vor dem Halbjahresende.
pub const DEFAULT_CLOSE_DAYS: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum ClosingKind {
    /// Halbjahresnote nicht gesetzt (mit Vorschlag, ggf. Grenzfall/unsicher)
    GradeMissing,
    /// „nachschr.“ in einer zählenden Leistung
    MakeupPending,
    /// kein Wert in einer zählenden Leistung
    ScoreMissing,
    /// Zeugnisvermerk (1. Hj., Sek I/EF) nicht als erledigt vermerkt
    Vermerk,
    /// Fehlstunden weder entschuldigt noch unentschuldigt
    AbsenceOpen,
    /// Oberstufe: Noten42 noch nicht gefüllt (Lerngruppe)
    Noten42NotFilled,
    /// Oberstufe: Note nach dem letzten Füllen geändert (Lerngruppe)
    Noten42Changed,
    /// 2. Hj. Sek I/EF: Jahresnote nicht gesetzt
    YearGradeMissing,
    /// prüfen: weniger Eindrücke als die Mindestzahl der Kennlinie
    FewImpressions,
    /// prüfen: gesetzte Note weicht um mindestens eine ganze Note vom Vorschlag ab
    Deviation,
    /// Oberstufe: Teilnote (SoMi-Halbjahresnote oder Klausurnote KG) nicht gesetzt
    PartMissing,
    /// prüfen: Note nach dem Notenschluss geändert (Sek I/EF ohne Noten42) – weitergeben
    ChangedAfterClose,
}

impl ClosingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ClosingKind::GradeMissing => "grade_missing",
            ClosingKind::MakeupPending => "makeup_pending",
            ClosingKind::ScoreMissing => "score_missing",
            ClosingKind::Vermerk => "vermerk",
            ClosingKind::AbsenceOpen => "absence_open",
            ClosingKind::Noten42NotFilled => "noten42_not_filled",
            ClosingKind::Noten42Changed => "noten42_changed",
            ClosingKind::YearGradeMissing => "year_grade_missing",
            ClosingKind::FewImpressions => "few_impressions",
            ClosingKind::Deviation => "deviation",
            ClosingKind::PartMissing => "part_missing",
            ClosingKind::ChangedAfterClose => "changed_after_close",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            ClosingKind::GradeMissing,
            ClosingKind::MakeupPending,
            ClosingKind::ScoreMissing,
            ClosingKind::Vermerk,
            ClosingKind::AbsenceOpen,
            ClosingKind::Noten42NotFilled,
            ClosingKind::Noten42Changed,
            ClosingKind::YearGradeMissing,
            ClosingKind::FewImpressions,
            ClosingKind::Deviation,
            ClosingKind::PartMissing,
            ClosingKind::ChangedAfterClose,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }

    /// „prüfen“-Punkte lassen sich abhaken; alle anderen sind „muss“.
    pub fn is_check(self) -> bool {
        matches!(
            self,
            ClosingKind::FewImpressions | ClosingKind::Deviation | ClosingKind::ChangedAfterClose
        )
    }
}

/// Merker-Art für das letzte Füllen von Noten42 (Zeile ohne Person).
const MARK_NOTEN42: &str = "noten42_filled";
/// Fingerabdruck der beim Füllen geschriebenen Werte (Teilnoten, Klausurpunkte, Fehlstunden)
const MARK_NOTEN42_SIG: &str = "noten42_sig";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClosingItem {
    /// `None` = betrifft die ganze Lerngruppe (Noten42)
    pub person: Option<Uuid>,
    pub last_name: String,
    pub first_name: String,
    pub kind: ClosingKind,
    /// Kurzer Text, z. B. „Note nicht gesetzt (Vorschlag 2, Grenzfall 2/2+)“
    pub detail: String,
    /// Leistung, auf die der Punkt zeigt (Nachschreiben, fehlender Wert)
    pub assessment: Option<Uuid>,
    /// nur bei „prüfen“-Punkten: als gesehen abgehakt
    pub seen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClosingCourse {
    pub course: Uuid,
    pub course_label: String,
    pub half: u8,
    /// 0 = Halbjahr, 1/2 = erstes/zweites Quartal darin (dann ist `grade_close` das Quartalsende)
    pub part: u8,
    pub grade_close: Date,
    /// Notenschluss ist eingetragen (sonst Halbjahresende − 14 Tage)
    pub grade_close_set: bool,
    /// „muss“-Punkte zuerst, dann „prüfen“; innerhalb nach Name
    pub items: Vec<ClosingItem>,
    /// offene Punkte: alle „muss“ und die nicht abgehakten „prüfen“
    pub open: u32,
}

fn data(m: &str) -> CoreError {
    CoreError::Data(m.into())
}

impl Store {
    /// Notenschluss eines Halbjahres für eine Lerngruppe: eigenes Datum der Lerngruppe, sonst das
    /// des Schuljahres, sonst Halbjahresende − 14 Tage. Zweiter Wert: eingetragen ja/nein.
    pub fn grade_close(&self, course: Uuid, half: u8) -> Result<(Date, bool), CoreError> {
        let periods = self.periods_for(course)?;
        let (_, end) = periods
            .range(half, 0)
            .ok_or_else(|| data("Halbjahresgrenzen fehlen."))?;
        let year: String = self.conn().query_row(
            "SELECT school_year FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let pick = |scope: Option<String>| -> Result<Option<Date>, CoreError> {
            let v: Option<String> = self
                .conn()
                .query_row(
                    "SELECT end FROM period WHERE school_year = ?1 AND kind = 'grade_close' AND idx = ?2 AND course IS ?3",
                    params![year, half, scope],
                    |r| r.get(0),
                )
                .optional()?;
            v.map(|s| pd(&s)).transpose()
        };
        // Lerngruppen mit eigenen Halbjahren nehmen nur ihr eigenes Datum
        let own = pick(Some(course.to_string()))?;
        let general = if periods.course_specific {
            None
        } else {
            pick(None)?
        };
        Ok(match own.or(general) {
            Some(dt) => (dt, true),
            None => (end - Duration::days(DEFAULT_CLOSE_DAYS), false),
        })
    }

    /// Eingetragener Notenschluss genau dieser Ebene (Schuljahr oder Lerngruppe), für die Einstellungen.
    pub fn grade_close_entry(
        &self,
        school_year: Uuid,
        course: Option<Uuid>,
        half: u8,
    ) -> Result<Option<Date>, CoreError> {
        let v: Option<String> = self
            .conn()
            .query_row(
                "SELECT end FROM period WHERE school_year = ?1 AND kind = 'grade_close' AND idx = ?2 AND course IS ?3",
                params![school_year.to_string(), half, course.map(|c| c.to_string())],
                |r| r.get(0),
            )
            .optional()?;
        v.map(|s| pd(&s)).transpose()
    }

    /// Notenschluss eintragen oder entfernen (`date` = None) – für das Schuljahr oder eine Lerngruppe.
    pub fn set_grade_close(
        &mut self,
        school_year: Uuid,
        course: Option<Uuid>,
        half: u8,
        date: Option<Date>,
    ) -> Result<(), CoreError> {
        if !(1..=2).contains(&half) {
            return Err(data("Halbjahr muss 1 oder 2 sein."));
        }
        let scope = course.map(|c| c.to_string());
        if let Some(dt) = date {
            let periods = match course {
                Some(c) => self.periods_for(c)?,
                None => self.school_periods(school_year)?,
            };
            let (s, e) = periods.range(half, 0).expect("Halbjahr 1 oder 2");
            if dt < s || dt > e {
                return Err(data("Der Notenschluss muss im Halbjahr liegen."));
            }
        }
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "DELETE FROM period WHERE school_year = ?1 AND kind = 'grade_close' AND idx = ?2 AND course IS ?3",
            params![school_year.to_string(), half, scope],
        )?;
        if let Some(dt) = date {
            let id = crate::syncmeta::stable_id(&format!(
                "period|{school_year}|{}|grade_close|{half}",
                scope.as_deref().unwrap_or("global")
            ));
            tx.execute(
                "INSERT INTO period(id, school_year, kind, idx, start, end, course) VALUES (?1, ?2, 'grade_close', ?3, ?4, ?4, ?5)",
                params![id.to_string(), school_year.to_string(), half, d(&dt), scope],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// „prüfen“-Punkt einer Person als gesehen abhaken oder den Haken entfernen.
    pub fn set_closing_seen(
        &mut self,
        course: Uuid,
        half: u8,
        person: Uuid,
        kind: ClosingKind,
        seen: bool,
        today: Date,
    ) -> Result<(), CoreError> {
        if !kind.is_check() {
            return Err(data("Nur „prüfen“-Punkte lassen sich abhaken."));
        }
        if seen {
            self.conn().execute(
                "INSERT INTO closing_mark(course, half, person, kind, value) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(course, half, person, kind) DO UPDATE SET value = excluded.value",
                params![course.to_string(), half, person.to_string(), kind.as_str(), d(&today)],
            )?;
        } else {
            self.conn().execute(
                "DELETE FROM closing_mark WHERE course = ?1 AND half = ?2 AND person = ?3 AND kind = ?4",
                params![course.to_string(), half, person.to_string(), kind.as_str()],
            )?;
        }
        Ok(())
    }

    /// Nach dem Speichern einer gefüllten Noten42-Kopie aufrufen: merkt den Zeitpunkt.
    pub fn mark_noten42_filled(&mut self, course: Uuid, half: u8) -> Result<(), CoreError> {
        // ganz oder gar nicht (M5)
        self.atomic(|s| s.mark_noten42_filled_steps(course, half))
    }

    fn mark_noten42_filled_steps(&mut self, course: Uuid, half: u8) -> Result<(), CoreError> {
        self.refuse_in_demo("das Füllen einer Noten42-Datei")?;
        let sig = self.noten42_signature(course, half)?;
        self.conn().execute(
            "INSERT INTO closing_mark(course, half, person, kind, value) VALUES (?1, ?2, '', ?3, ?4)
             ON CONFLICT(course, half, person, kind) DO UPDATE SET value = excluded.value",
            params![course.to_string(), half, MARK_NOTEN42_SIG, sig],
        )?;
        self.conn().execute(
            "INSERT INTO closing_mark(course, half, person, kind, value) VALUES (?1, ?2, '', ?3, ?4)
             ON CONFLICT(course, half, person, kind) DO UPDATE SET value = excluded.value",
            params![
                course.to_string(),
                half,
                MARK_NOTEN42,
                crate::timestamp::now()
            ],
        )?;
        Ok(())
    }

    fn closing_marks(
        &self,
        course: Uuid,
        half: u8,
    ) -> Result<HashSet<(String, String)>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT person, kind FROM closing_mark WHERE course = ?1 AND half = ?2 AND person <> ''",
        )?;
        let rows = st.query_map(params![course.to_string(), half], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Prüfliste einer Lerngruppe für ein Halbjahr (jederzeit, „Abschluss prüfen“ im Notenbuch).
    pub fn closing_check(
        &mut self,
        course: Uuid,
        half: u8,
        today: Date,
    ) -> Result<ClosingCourse, CoreError> {
        self.closing_check_part(course, half, 0, today)
    }

    /// „Was ist noch offen?“ für alle Lerngruppen eines Schuljahres, jederzeit (Knopf unter
    /// „Offen“): `part` 0 = Halbjahr (im zweiten mit Jahresnote), 1/2 = Quartal darin. Auch
    /// Lerngruppen ohne offene Punkte kommen mit. Lerngruppen ohne Quartalsgrenze fehlen bei
    /// einem Quartal; hat keine eine Grenze, kommt eine Meldung statt einer leeren Liste.
    pub fn closing_for(
        &mut self,
        school_year: Uuid,
        half: u8,
        part: u8,
        today: Date,
    ) -> Result<Vec<ClosingCourse>, CoreError> {
        let courses = self.courses(school_year)?;
        let none = courses.is_empty();
        let mut out = Vec::new();
        for c in courses {
            if self.periods_for(c.id)?.range(half, part).is_some() {
                out.push(self.closing_check_part(c.id, half, part, today)?);
            }
        }
        if out.is_empty() && !none && matches!(part, 1 | 2) {
            return Err(data(
                "Für Quartale zuerst die Quartalsgrenzen festlegen (Einstellungen → Schuljahr einrichten → Halbjahre und Quartale).",
            ));
        }
        out.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        Ok(out)
    }

    /// Quartal (`part` 1/2): Quartalsnote der Oberstufe, Nachschreiben, fehlende Werte,
    /// Fehlstunden und wenige Eindrücke in diesem Zeitraum. Alles, was erst zum Zeugnis gehört
    /// (Note, Vermerk, Jahresnote, Noten42), bleibt dem Halbjahr vorbehalten.
    fn closing_check_part(
        &mut self,
        course: Uuid,
        half: u8,
        part: u8,
        today: Date,
    ) -> Result<ClosingCourse, CoreError> {
        let whole = part == 0;
        let label: String = self.conn().query_row(
            "SELECT label FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let periods = self.periods_for(course)?;
        let (hs, he) = periods
            .range(half, part)
            .ok_or_else(|| data("Halbjahres- oder Quartalsgrenzen fehlen."))?;
        let (close, close_set) = if whole {
            self.grade_close(course, half)?
        } else {
            (he, true)
        };
        let book = self.gradebook(course, half, part, today)?;
        let key = self.grading_key(course)?;
        // Haken gelten für das Halbjahr, nicht für den Zwischenstand
        let seen = if whole {
            self.closing_marks(course, half)?
        } else {
            HashSet::new()
        };
        // Noten42 und die Teilnoten SoMi/KG gibt es nur in NRW (B5, zweite Runde)
        let nrw = self.course_land(course)? == "NW";
        let mut items: Vec<ClosingItem> = Vec::new();
        let item = |r: &crate::gradebook::GradeRow, kind, detail: String, a: Option<Uuid>| {
            let seen = kind_is_seen(&seen, r.person_id, kind);
            ClosingItem {
                person: Some(r.person_id),
                last_name: r.last_name.clone(),
                first_name: r.first_name.clone(),
                kind,
                detail,
                assessment: a,
                seen,
            }
        };

        // Leistungen, die zählen und schon stattgefunden haben
        let due: Vec<_> = book
            .assessments
            .iter()
            .filter(|(a, dt)| a.counts && *dt <= today)
            .collect();
        // Oberstufe: Teilnoten für Noten42 (SoMi-Halbjahresnote, bei Klausuren auch KG)
        let (klausur_node, somi_node) = crate::gradebook::part_nodes(&book.nodes);
        let oberstufe =
            whole && nrw && book.template == crate::grades::Template::OberstufeSchriftlich;
        // Quartalsnote: in allen Kursen der Oberstufe (Noten42 So1/So2)
        let quarter_grade = !whole
            && nrw
            && somi_node.is_some()
            && matches!(
                book.template,
                Template::OberstufeSchriftlich | Template::OberstufeMuendlich
            );
        // Sek I: Quartalsnote als Gesamtnote (Entscheidung 21.12.2026). Nur im 1. und 3. Quartal;
        // das 2. und 4. enden mit der Halbjahres- bzw. Zeugnisnote
        let quarter_total = part == 1
            && nrw
            && matches!(
                book.template,
                Template::DeutschSek1 | Template::GeschichteSek1
            );
        let parts = if oberstufe || quarter_grade || quarter_total {
            self.part_grades(course, half)?
        } else {
            Default::default()
        };
        let quarters = oberstufe && self.periods_for(course)?.range(half, 1).is_some();
        for r in &book.rows {
            // In diesem Halbjahr nicht benotet oder gewechselt: nichts zu prüfen
            if !r.graded() {
                continue;
            }
            if quarter_grade
                && !parts.contains_key(&(
                    r.person_id,
                    if part == 1 { "somi_q1" } else { "somi_q2" }.to_string(),
                ))
            {
                items.push(item(
                    r,
                    ClosingKind::PartMissing,
                    "Quartalsnote (SoMi) nicht gesetzt".into(),
                    None,
                ));
            }
            if quarter_total && !parts.contains_key(&(r.person_id, "note_q1".to_string())) {
                items.push(item(
                    r,
                    ClosingKind::PartMissing,
                    "Quartalsnote nicht gesetzt".into(),
                    None,
                ));
            }
            if oberstufe {
                let mut missing = Vec::new();
                // Mit Quartalsgrenze: SoMi je Quartal (Noten42 So1/So2)
                if somi_node.is_some() && quarters {
                    if !parts.contains_key(&(r.person_id, "somi_q1".to_string())) {
                        missing.push("SoMi 1. Quartal");
                    }
                    if !parts.contains_key(&(r.person_id, "somi_q2".to_string())) {
                        missing.push("SoMi 2. Quartal");
                    }
                }
                if somi_node.is_some() && !parts.contains_key(&(r.person_id, "somi".to_string())) {
                    missing.push("SoMi (Halbjahr)");
                }
                if !r.oral
                    && klausur_node.is_some()
                    && !parts.contains_key(&(r.person_id, "klausur".to_string()))
                {
                    missing.push("Klausurnote (KG)");
                }
                if !missing.is_empty() {
                    items.push(item(
                        r,
                        ClosingKind::PartMissing,
                        format!("Teilnote nicht gesetzt: {}", missing.join(", ")),
                        None,
                    ));
                }
            }
            // 1 Note nicht gesetzt (mit Vorschlag, Grenzfall, unsicher)
            if whole && r.set_grade.is_none() {
                let mut detail = String::from("Note nicht gesetzt");
                let mut extra = Vec::new();
                if let Some(p) = &r.proposal {
                    extra.push(format!("Vorschlag {}", p.label));
                    if let Some(alt) = &p.alternative {
                        extra.push(format!("Grenzfall {}/{}", p.label, alt));
                    }
                } else {
                    extra.push("kein Vorschlag".into());
                }
                if r.evaluation.uncertain {
                    extra.push("unsicher".into());
                }
                detail.push_str(&format!(" ({})", extra.join(", ")));
                items.push(item(r, ClosingKind::GradeMissing, detail, None));
            }
            // 2/3 Nachschreiben offen, Wert fehlt
            // Nur Leistungen aus der Zeit, in der die Person in der Lerngruppe war
            for (a, dt) in &due {
                if r.joined.is_some_and(|j| *dt < j)
                    || r.left.is_some_and(|l| *dt > l)
                    || r.pauses.iter().any(|(s, e)| s <= dt && dt <= e)
                {
                    continue;
                }
                // mündlich: Klausuren entfallen
                if r.oral && Some(a.node) == klausur_node {
                    continue;
                }
                match r.scores.get(&a.id) {
                    Some((_, ScoreStatus::MakeupPending)) => items.push(item(
                        r,
                        ClosingKind::MakeupPending,
                        format!("{}: nachschreiben", a.label),
                        Some(a.id),
                    )),
                    None => items.push(item(
                        r,
                        ClosingKind::ScoreMissing,
                        format!("{}: kein Wert", a.label),
                        Some(a.id),
                    )),
                    Some(_) => {}
                }
            }
            // prüfen: wenige Eindrücke
            if let Some(ir) = &r.impression_result {
                if ir.below_threshold {
                    items.push(item(
                        r,
                        ClosingKind::FewImpressions,
                        format!(
                            "nur {} Eindrücke (Mindestzahl {})",
                            ir.count, book.curve.min_count
                        ),
                        None,
                    ));
                }
            } else if book
                .nodes
                .iter()
                .any(|n| n.kind == crate::grades::NodeKind::Impressions && n.weight > 0.0)
            {
                // gar keine Eindrücke: der Vorschlag beruht dann nur auf den übrigen Bereichen
                items.push(item(
                    r,
                    ClosingKind::FewImpressions,
                    "keine Eindrücke – Vorschlag nur aus den übrigen Bereichen".into(),
                    None,
                ));
            }
            // prüfen: starke Abweichung vom Vorschlag
            if let (true, Some(set), Some(v)) = (whole, &r.set_grade, r.evaluation.value) {
                if let Some(sv) = grades::score_value(set, book.scale, &key) {
                    if (sv - v).abs() >= 1.0 - 1e-9 {
                        let prop = r
                            .proposal
                            .as_ref()
                            .map(|p| p.label.clone())
                            .unwrap_or_default();
                        items.push(item(
                            r,
                            ClosingKind::Deviation,
                            format!("gesetzt {set}, Vorschlag {prop}"),
                            None,
                        ));
                    }
                }
            }
        }

        // 6 Fehlstunden offen
        let totals = self.absence_totals(course, hs, he)?;
        let ungraded: HashSet<Uuid> = book
            .rows
            .iter()
            .filter(|r| !r.graded())
            .map(|r| r.person_id)
            .collect();
        for r in book.rows.iter().filter(|r| r.graded()) {
            if let Some(t) = totals.get(&r.person_id) {
                if t.open > 0 {
                    let n = t.open;
                    items.push(item(
                        r,
                        ClosingKind::AbsenceOpen,
                        format!(
                            "{n} {} weder entschuldigt noch unentschuldigt",
                            if n == 1 { "Fehlstunde" } else { "Fehlstunden" }
                        ),
                        None,
                    ));
                }
            }
        }

        let sek1 = matches!(
            book.template,
            Template::DeutschSek1 | Template::GeschichteSek1
        );
        // 5 Zeugnisvermerk (nur im laufenden 1. Halbjahr bekannt)
        if whole && sek1 && half == 1 {
            let year: String = self.conn().query_row(
                "SELECT school_year FROM course WHERE id = ?1",
                [course.to_string()],
                |r| r.get(0),
            )?;
            let year = crate::setup::pu(&year)?;
            for dl in self.deadlines(year, today)? {
                if dl.course == course
                    && !ungraded.contains(&dl.person)
                    && dl.half == 1
                    && dl.kind == DeadlineKind::Vermerk
                    && dl.done_on.is_none()
                {
                    items.push(ClosingItem {
                        person: Some(dl.person),
                        last_name: dl.last_name,
                        first_name: dl.first_name,
                        kind: ClosingKind::Vermerk,
                        detail: format!(
                            "{} (steht auf {})",
                            crate::deadlines::vermerk_label(&dl.norm),
                            dl.current
                        ),
                        assessment: None,
                        seen: false,
                    });
                }
            }
        }

        // 10 Jahresnote (2. Hj. Sek I/EF)
        if whole && half == 2 {
            let yo = self.year_overview(course, today)?;
            if yo.applicable {
                for r in yo
                    .rows
                    .iter()
                    .filter(|r| r.year_grade.is_none() && !ungraded.contains(&r.person))
                {
                    let prop = r
                        .proposal
                        .as_ref()
                        .map(|p| format!("Vorschlag {}", p.label))
                        .unwrap_or_else(|| "kein Vorschlag".into());
                    items.push(ClosingItem {
                        person: Some(r.person),
                        last_name: r.last_name.clone(),
                        first_name: r.first_name.clone(),
                        kind: ClosingKind::YearGradeMissing,
                        detail: format!("Jahresnote nicht gesetzt ({prop})"),
                        assessment: None,
                        seen: false,
                    });
                }
            }
        }

        // 7 Noten42 (Oberstufe in NRW)
        if !whole {
            // Noten42 und Änderungen nach dem Notenschluss gehören zum Halbjahr
        } else if nrw
            && matches!(
                book.template,
                Template::OberstufeSchriftlich | Template::OberstufeMuendlich
            )
        {
            let filled: Option<String> = self
                .conn()
                .query_row(
                    "SELECT value FROM closing_mark WHERE course = ?1 AND half = ?2 AND person = '' AND kind = ?3",
                    params![course.to_string(), half, MARK_NOTEN42],
                    |r| r.get(0),
                )
                .optional()?;
            let group = |kind, detail: String| ClosingItem {
                person: None,
                last_name: String::new(),
                first_name: String::new(),
                kind,
                detail,
                assessment: None,
                seen: false,
            };
            match filled {
                None => items.push(group(
                    ClosingKind::Noten42NotFilled,
                    "Noten42 noch nicht gefüllt".into(),
                )),
                Some(ts) => {
                    let sig: Option<String> = self
                        .conn()
                        .query_row(
                            "SELECT value FROM closing_mark WHERE course = ?1 AND half = ?2 AND person = '' AND kind = ?3",
                            params![course.to_string(), half, MARK_NOTEN42_SIG],
                            |r| r.get(0),
                        )
                        .optional()?;
                    // Mit Fingerabdruck: Vergleich der Werte selbst (auch Klausurpunkte, Fehlstunden,
                    // Vermerke, K-Spalte, gelöschte Noten); ältere Merker nur über Zeitstempel
                    let changed: u32 = if let Some(sig) = sig {
                        u32::from(self.noten42_signature(course, half)? != sig)
                    } else {
                        self.conn().query_row(
                        "SELECT (SELECT count(*) FROM set_grade WHERE course = ?1 AND half = ?2 AND set_at > ?3)
                              + (SELECT count(*) FROM set_part_grade WHERE course = ?1 AND half = ?2 AND set_at > ?3)",
                        params![course.to_string(), half, ts],
                        |r| r.get(0),
                    )?
                    };
                    if changed > 0 {
                        // Zeitpunkt wie `set_at`: „2027-01-12 10:00:00.1 +00:00:00“
                        let when = ts
                            .get(..10)
                            .and_then(|s| pd(s).ok())
                            .map(|w| format!(" am {:02}.{:02}.", w.day(), u8::from(w.month())))
                            .unwrap_or_default();
                        items.push(group(
                            ClosingKind::Noten42Changed,
                            format!("Noten seit dem Füllen{when} geändert – Noten42 neu füllen"),
                        ));
                    }
                }
            }
        } else if today > close {
            // 8 Sek I/EF und Oberstufe außerhalb NRW: Note nach dem Notenschluss geändert (z. B. nach
            // einem Widerspruch).
            // Abgehakt („weitergegeben“) gilt bis zur nächsten Änderung.
            let mut st = self.conn().prepare(
                "SELECT g.person, substr(g.set_at, 1, 10), g.value, m.value
                 FROM set_grade g
                 LEFT JOIN closing_mark m ON m.course = g.course AND m.half = g.half
                      AND m.person = g.person AND m.kind = ?4
                 WHERE g.course = ?1 AND g.half = ?2 AND substr(g.set_at, 1, 10) > ?3",
            )?;
            let changed: Vec<(String, String, String, Option<String>)> = st
                .query_map(
                    params![
                        course.to_string(),
                        half,
                        d(&close),
                        ClosingKind::ChangedAfterClose.as_str()
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?
                .collect::<Result<_, _>>()?;
            for (pid, on, value, mark) in changed {
                let Some(r) = book.rows.iter().find(|r| r.person_id.to_string() == pid) else {
                    continue;
                };
                let when = pd(&on)
                    .map(|w| format!("{:02}.{:02}.", w.day(), u8::from(w.month())))
                    .unwrap_or_default();
                let mut it = item(
                    r,
                    ClosingKind::ChangedAfterClose,
                    format!("Note am {when} nach dem Notenschluss geändert ({value}) – an Zeugnis bzw. Schulverwaltung weitergeben"),
                    None,
                );
                it.seen = mark.is_some_and(|m| m >= on);
                items.push(it);
            }
        }

        items.sort_by(|a, b| {
            (
                a.kind.is_check(),
                a.person.is_some(),
                &a.last_name,
                &a.first_name,
            )
                .cmp(&(
                    b.kind.is_check(),
                    b.person.is_some(),
                    &b.last_name,
                    &b.first_name,
                ))
        });
        let open = items
            .iter()
            .filter(|i| !(i.kind.is_check() && i.seen))
            .count() as u32;
        Ok(ClosingCourse {
            course,
            course_label: label,
            half,
            part,
            grade_close: close,
            grade_close_set: close_set,
            items,
            open,
        })
    }

    /// Abschnitt „Halbjahresabschluss“ unter „Offen“: Lerngruppen ab drei Wochen vor ihrem
    /// Notenschluss bis zum Halbjahresende, nur mit offenen Punkten.
    pub fn closing_overview(
        &mut self,
        school_year: Uuid,
        today: Date,
    ) -> Result<Vec<ClosingCourse>, CoreError> {
        let mut out = Vec::new();
        for c in self.courses(school_year)? {
            let periods = self.periods_for(c.id)?;
            let [(s1, e1), (s2, e2)] = periods.halves;
            let half = if today >= s2 && today <= e2 {
                2
            } else if today >= s1 && today <= e1 {
                1
            } else {
                continue;
            };
            // Offene Punkte des 1. Halbjahres bleiben im 2. Halbjahr stehen, bis sie erledigt
            // oder als gesehen abgehakt sind (Entscheidung 11.12.2026; vorher nur „geändert
            // nach Notenschluss“)
            if half == 2 {
                let mut prev = self.closing_check(c.id, 1, today)?;
                prev.items.retain(|i| !(i.kind.is_check() && i.seen));
                if !prev.items.is_empty() {
                    prev.open = prev.items.len() as u32;
                    out.push(prev);
                }
            }
            let end = if half == 1 { e1 } else { e2 };
            let (close, _) = self.grade_close(c.id, half)?;
            if today < close - Duration::days(LEAD_DAYS) || today > end {
                continue;
            }
            let check = self.closing_check(c.id, half, today)?;
            if check.open > 0 {
                out.push(check);
            }
        }
        out.sort_by_key(|c| (c.grade_close, c.course_label.clone()));
        Ok(out)
    }

    /// Abschnitt „Quartalsnoten“ unter „Offen“: Lerngruppen, denen Quartalsnoten
    /// fehlen, ab zwei Wochen vor dem Quartalsende, bis sie gesetzt sind oder das Halbjahr
    /// endet; in der Sek I nur, bis der Halbjahresabschluss beginnt (dann zählt die Halbjahres-
    /// note). Ohne Quartalsgrenzen erscheint nichts.
    pub fn quarter_overview(
        &mut self,
        school_year: Uuid,
        today: Date,
    ) -> Result<Vec<ClosingCourse>, CoreError> {
        let mut out = Vec::new();
        for c in self.courses(school_year)? {
            let periods = self.periods_for(c.id)?;
            for (half, part) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
                let Some((_, end)) = periods.range(half, part) else {
                    continue;
                };
                let half_end = periods.halves[half as usize - 1].1;
                if today < end - Duration::days(QUARTER_LEAD_DAYS) || today > half_end {
                    continue;
                }
                let mut check = self.closing_check_part(c.id, half, part, today)?;
                check.items.retain(|i| i.kind == ClosingKind::PartMissing);
                let sek1 = matches!(
                    self.book_meta(c.id, half)?.0,
                    Template::DeutschSek1 | Template::GeschichteSek1
                );
                let (close, _) = self.grade_close(c.id, half)?;
                if sek1 && today >= close - Duration::days(LEAD_DAYS) {
                    continue;
                }
                check.open = check.items.len() as u32;
                if check.open > 0 {
                    out.push(check);
                }
            }
        }
        out.sort_by_key(|c| (c.grade_close, c.course_label.clone()));
        Ok(out)
    }
}

fn kind_is_seen(seen: &HashSet<(String, String)>, person: Uuid, kind: ClosingKind) -> bool {
    kind.is_check() && seen.contains(&(person.to_string(), kind.as_str().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grades::NodeKind;
    use crate::setup::ImportPerson;
    use time::macros::date;

    fn p(l: &str) -> ImportPerson {
        ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        }
    }

    #[test]
    fn notenschluss_eigenes_datum_und_standard() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[3; 32]).unwrap();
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
        let (_, e1) = s.periods_for(c.id).unwrap().halves[0];
        // ohne Eintrag: Halbjahresende − 14 Tage
        assert_eq!(
            s.grade_close(c.id, 1).unwrap(),
            (e1 - Duration::days(14), false)
        );
        // Schuljahr, dann Lerngruppe
        s.set_grade_close(y.id, None, 1, Some(date!(2027 - 01 - 20)))
            .unwrap();
        assert_eq!(
            s.grade_close(c.id, 1).unwrap(),
            (date!(2027 - 01 - 20), true)
        );
        s.set_grade_close(y.id, Some(c.id), 1, Some(date!(2027 - 01 - 15)))
            .unwrap();
        assert_eq!(
            s.grade_close(c.id, 1).unwrap(),
            (date!(2027 - 01 - 15), true)
        );
        s.set_grade_close(y.id, Some(c.id), 1, None).unwrap();
        assert_eq!(
            s.grade_close(c.id, 1).unwrap(),
            (date!(2027 - 01 - 20), true)
        );
        // außerhalb des Halbjahres abgelehnt; Halbjahre bleiben unberührt
        assert!(s
            .set_grade_close(y.id, None, 1, Some(date!(2027 - 03 - 01)))
            .is_err());
        assert_eq!(s.periods_for(c.id).unwrap().halves[0].1, e1);
    }

    #[test]
    fn pruefliste_sek1() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[4; 32]).unwrap();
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
            &[p("Anna"), p("Ben"), p("Cem")],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let today = date!(2027 - 01 - 12);
        let m = s.members(c.id, today).unwrap();
        let id = |l: &str| m.iter().find(|x| x.last_name == l).unwrap().person_id;
        let (anna, ben, cem) = (id("Anna"), id("Ben"), id("Cem"));
        let book = s.gradebook(c.id, 1, 0, today).unwrap();
        let node = book
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(
                node,
                "KA 2",
                date!(2026 - 12 - 10),
                crate::grades::Scale::GradesTendency,
            )
            .unwrap();
        s.set_score(ka, anna, "2", ScoreStatus::Value).unwrap();
        s.set_score(ka, ben, "", ScoreStatus::MakeupPending)
            .unwrap();
        // Cem: kein Wert
        s.set_grade(c.id, 1, anna, Some("5")).unwrap(); // weit weg vom Vorschlag 2

        let check = s.closing_check(c.id, 1, today).unwrap();
        let has = |who: Uuid, k: ClosingKind| {
            check
                .items
                .iter()
                .any(|i| i.person == Some(who) && i.kind == k)
        };
        assert!(has(ben, ClosingKind::MakeupPending));
        assert!(has(ben, ClosingKind::GradeMissing));
        assert!(has(cem, ClosingKind::ScoreMissing));
        assert!(!has(anna, ClosingKind::GradeMissing));
        assert!(has(anna, ClosingKind::Deviation));
        // „muss“ vor „prüfen“
        assert!(!check.items[0].kind.is_check());
        assert!(check.items.last().unwrap().kind.is_check());
        let open_before = check.open;

        // Abweichung abhaken → zählt nicht mehr als offen, bleibt aber sichtbar
        s.set_closing_seen(c.id, 1, anna, ClosingKind::Deviation, true, today)
            .unwrap();
        let check = s.closing_check(c.id, 1, today).unwrap();
        assert_eq!(check.open, open_before - 1);
        assert!(check
            .items
            .iter()
            .any(|i| i.person == Some(anna) && i.kind == ClosingKind::Deviation && i.seen));
        // „muss“-Punkte lassen sich nicht abhaken
        assert!(s
            .set_closing_seen(c.id, 1, ben, ClosingKind::GradeMissing, true, today)
            .is_err());

        // Unter „Offen“ erst ab drei Wochen vor dem Notenschluss
        s.set_grade_close(y.id, None, 1, Some(date!(2027 - 01 - 22)))
            .unwrap();
        assert!(s
            .closing_overview(y.id, date!(2026 - 12 - 31))
            .unwrap()
            .is_empty());
        let ov = s.closing_overview(y.id, date!(2027 - 01 - 01)).unwrap();
        assert_eq!(ov.len(), 1);
        assert_eq!(ov[0].course_label, "9b Deutsch");
    }

    /// Knopf unter „Offen“ (21.12.2026): alle Lerngruppen, für ein Quartal oder Halbjahr.
    #[test]
    fn was_ist_zum_quartalsende_offen() {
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
        let today = date!(2026 - 11 - 12);
        // Ohne Lerngruppen: leer, ohne Meldung
        assert!(s.closing_for(y.id, 1, 1, today).unwrap().is_empty());
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        let k = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        for c in [q.id, k.id] {
            s.add_people(c, &[p("Anna"), p("Ben")], date!(2026 - 09 - 01))
                .unwrap();
        }
        // Ohne Quartalsgrenze eine Meldung statt „nichts offen“
        assert!(s.closing_for(y.id, 1, 1, today).is_err());
        assert_eq!(s.closing_for(y.id, 1, 0, today).unwrap().len(), 2);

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
        // Klassenarbeiten im 1. und im 2. Quartal, niemand hat einen Wert
        let node = s
            .gradebook(k.id, 1, 0, today)
            .unwrap()
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        for (label, day) in [
            ("KA 1", date!(2026 - 10 - 30)),
            ("KA 2", date!(2026 - 12 - 04)),
        ] {
            s.add_assessment(node, label, day, crate::grades::Scale::GradesTendency)
                .unwrap();
        }
        s.gradebook(q.id, 1, 0, today).unwrap();
        let anna = s.members(q.id, today).unwrap()[0].person_id;
        s.set_part_grade(q.id, 1, "somi_q1", anna, Some("11"))
            .unwrap();

        let list = s.closing_for(y.id, 1, 1, date!(2026 - 12 - 21)).unwrap();
        assert_eq!(
            list.iter().map(|c| &c.course_label[..]).collect::<Vec<_>>(),
            ["9b Deutsch", "Q1 Deutsch G3"]
        );
        assert!(list
            .iter()
            .all(|c| c.part == 1 && c.grade_close == date!(2026 - 11 - 13)));
        // Sek I: nur die Arbeit aus dem 1. Quartal, keine Zeugnisnote
        let missing: Vec<_> = list[0]
            .items
            .iter()
            .filter(|i| i.kind == ClosingKind::ScoreMissing)
            .collect();
        assert_eq!(missing.len(), 2);
        assert!(missing.iter().all(|i| i.detail.starts_with("KA 1")));
        // Sek I: Gesamtnote des Quartals, aus dem 2. Quartal wird nichts verlangt
        let totals = |s: &mut Store, part: u8, day: Date| {
            let list = s.closing_for(y.id, 1, part, day).unwrap();
            let it = list[0].items.iter();
            it.filter(|i| i.kind == ClosingKind::PartMissing).count()
        };
        assert_eq!(totals(&mut s, 1, today), 2);
        assert_eq!(totals(&mut s, 2, date!(2027 - 01 - 20)), 0);
        let anna_k = s.members(k.id, today).unwrap()[0].person_id;
        s.set_part_grade(k.id, 1, "note_q1", anna_k, Some("2-"))
            .unwrap();
        assert_eq!(totals(&mut s, 1, today), 1);
        // Oberstufe: Quartalsnote fehlt nur noch bei Ben, sonst nichts vom Zeugnis
        let must = |c: &ClosingCourse| {
            c.items
                .iter()
                .filter(|i| !i.kind.is_check())
                .map(|i| (i.kind, i.last_name.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            must(&list[1]),
            [(ClosingKind::PartMissing, "Ben".to_string())]
        );
        // Von selbst unter „Offen“: ab zwei Wochen vor dem Quartalsende, nur die Quartalsnote,
        // bis sie gesetzt ist
        assert!(s
            .quarter_overview(y.id, date!(2026 - 10 - 29))
            .unwrap()
            .is_empty());
        let open = |s: &mut Store, day: Date| {
            let ov = s.open_overview(y.id, day).unwrap();
            ov.quarters
                .iter()
                .map(|c| (c.course_label.clone(), c.half, c.part, c.open))
                .collect::<Vec<_>>()
        };
        let sek1 = ("9b Deutsch".to_string(), 1, 1, 1);
        let q1 = ("Q1 Deutsch G3".to_string(), 1, 1, 1);
        assert_eq!(
            open(&mut s, date!(2026 - 10 - 30)),
            [sek1.clone(), q1.clone()]
        );
        assert_eq!(open(&mut s, date!(2026 - 12 - 01)), [sek1.clone(), q1]);
        // Sobald der Halbjahresabschluss dieselbe Lücke nennt, steht sie nicht doppelt da
        assert!(open(&mut s, date!(2027 - 01 - 20)).is_empty());
        let ov = s.open_overview(y.id, date!(2027 - 01 - 20)).unwrap();
        assert!(ov
            .closing
            .iter()
            .flat_map(|c| &c.items)
            .any(|i| { i.last_name == "Ben" && i.detail.contains("SoMi 1. Quartal") }));
        let ben = s.members(q.id, today).unwrap()[1].person_id;
        s.set_part_grade(q.id, 1, "somi_q1", ben, Some("8"))
            .unwrap();
        assert_eq!(open(&mut s, date!(2026 - 12 - 01)), [sek1]);
        s.set_part_grade(q.id, 1, "somi_q1", ben, None).unwrap();
        // Im 2. Quartal fehlt sie bei beiden; das Halbjahr verlangt zusätzlich die Note
        let q2 = s.closing_for(y.id, 1, 2, date!(2027 - 01 - 20)).unwrap();
        assert_eq!(must(&q2[1]).len(), 2);
        let hj = s.closing_for(y.id, 1, 0, date!(2027 - 01 - 20)).unwrap();
        assert!(must(&hj[1])
            .iter()
            .any(|(k, _)| *k == ClosingKind::GradeMissing));
        assert_eq!(
            hj[1],
            s.closing_check(q.id, 1, date!(2027 - 01 - 20)).unwrap()
        );
    }

    #[test]
    fn note_nach_dem_notenschluss_geaendert() {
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
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        s.gradebook(c.id, 1, 0, date!(2026 - 10 - 01)).unwrap();
        // Notenschluss liegt vor dem Setzen der Note (gesetzt wird mit der echten Uhrzeit)
        s.set_grade_close(y.id, None, 1, Some(date!(2026 - 10 - 01)))
            .unwrap();
        s.set_grade(c.id, 1, anna, Some("3")).unwrap();
        let changed = |s: &mut Store, today| {
            s.closing_check(c.id, 1, today)
                .unwrap()
                .items
                .into_iter()
                .find(|i| i.kind == ClosingKind::ChangedAfterClose)
        };
        let it = changed(&mut s, date!(2027 - 01 - 20)).expect("Änderung gemeldet");
        assert!(it.kind.is_check());
        assert!(!it.seen);
        // Im 2. Halbjahr steht die Änderung am 1. Halbjahr weiter unter „Offen“
        let after_close = |s: &mut Store| {
            s.closing_overview(y.id, date!(2027 - 02 - 10))
                .unwrap()
                .iter()
                .filter(|o| o.half == 1)
                .flat_map(|o| o.items.iter())
                .any(|i| i.kind == ClosingKind::ChangedAfterClose)
        };
        assert!(after_close(&mut s));
        // Als weitergegeben abhaken: verschwindet aus „Offen“
        s.set_closing_seen(
            c.id,
            1,
            anna,
            ClosingKind::ChangedAfterClose,
            true,
            date!(2099 - 01 - 01),
        )
        .unwrap();
        assert!(changed(&mut s, date!(2027 - 01 - 20)).unwrap().seen);
        assert!(!after_close(&mut s));
    }

    /// Entscheidung 11.12.2026: Offene Punkte des 1. Halbjahres bleiben im 2. Halbjahr stehen,
    /// bis sie erledigt sind.
    #[test]
    fn erstes_halbjahr_bleibt_bis_erledigt() {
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
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        s.gradebook(c.id, 1, 0, date!(2026 - 10 - 01)).unwrap();
        let hard = |s: &mut Store| -> usize {
            s.closing_overview(y.id, date!(2027 - 03 - 15))
                .unwrap()
                .iter()
                .filter(|o| o.half == 1)
                .flat_map(|o| o.items.iter())
                .filter(|i| i.person == Some(anna) && !i.kind.is_check())
                .count()
        };
        // Note des 1. Halbjahres fehlt: steht im März noch unter „Offen“
        assert!(hard(&mut s) >= 1);
        s.set_grade(c.id, 1, anna, Some("3")).unwrap();
        assert_eq!(hard(&mut s), 0);
    }

    #[test]
    fn noten42_merker_oberstufe() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[5; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        s.add_people(q.id, &[p("Dora")], date!(2026 - 09 - 01))
            .unwrap();
        let today = date!(2027 - 01 - 12);
        let dora = s.members(q.id, today).unwrap()[0].person_id;
        let kinds = |s: &mut Store| -> Vec<ClosingKind> {
            s.closing_check(q.id, 1, today)
                .unwrap()
                .items
                .into_iter()
                .filter(|i| i.person.is_none())
                .map(|i| i.kind)
                .collect()
        };
        assert_eq!(kinds(&mut s), vec![ClosingKind::Noten42NotFilled]);
        s.set_grade(q.id, 1, dora, Some("10")).unwrap();
        s.mark_noten42_filled(q.id, 1).unwrap();
        assert!(kinds(&mut s).is_empty());
        // Die Kursnote steht nicht in Noten42: keine Aufforderung zum Neufüllen
        s.set_grade(q.id, 1, dora, Some("11")).unwrap();
        assert!(kinds(&mut s).is_empty());
        // Eine Teilnote schon
        s.set_part_grade(q.id, 1, "somi", dora, Some("11")).unwrap();
        assert_eq!(kinds(&mut s), vec![ClosingKind::Noten42Changed]);
        s.mark_noten42_filled(q.id, 1).unwrap();
        assert!(kinds(&mut s).is_empty());
        // Gelöscht ebenso
        s.set_part_grade(q.id, 1, "somi", dora, None).unwrap();
        assert_eq!(kinds(&mut s), vec![ClosingKind::Noten42Changed]);
    }

    /// B5/B8 (zweite Runde): Noten42 und Teilnoten nur in NRW; Land und Name ändern die Rechnung
    /// nicht still.
    #[test]
    fn oberstufe_ausserhalb_nrw_und_folgen_von_land_und_name() {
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
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        s.add_people(q.id, &[p("Dora")], date!(2026 - 09 - 01))
            .unwrap();
        let today = date!(2027 - 01 - 12);
        let dora = s.members(q.id, today).unwrap()[0].person_id;

        // B8: Umbenennen in einen Sek-I-Namen wird angekündigt, ein neutraler Name nicht
        let fx = s.rename_effects(q.id, "Deutsch G3").unwrap();
        assert_eq!(fx.len(), 1, "{fx:?}");
        assert!(fx[0].contains("Sek I statt Qualifikationsphase"), "{fx:?}");
        assert!(s.rename_effects(q.id, "Q1 Deutsch GK3").unwrap().is_empty());
        assert!(s.land_change_effects(y.id, "NRW").unwrap().is_empty());

        // B5: in Hessen weder Noten42 noch fehlende SoMi/KG …
        s.set_school_year_land(y.id, "HE").unwrap();
        assert!(!s.gradebook(q.id, 1, 0, today).unwrap().nrw);
        let items = s.closing_check(q.id, 1, today).unwrap().items;
        assert!(
            items.iter().all(|i| !matches!(
                i.kind,
                ClosingKind::Noten42NotFilled
                    | ClosingKind::Noten42Changed
                    | ClosingKind::PartMissing
            )),
            "{items:?}"
        );
        // … dafür „nach dem Notenschluss geändert“ wie in der Sek I
        s.set_grade(q.id, 1, dora, Some("10")).unwrap();
        let (close, _) = s.grade_close(q.id, 1).unwrap();
        let after = close + time::Duration::days(1);
        s.conn()
            .execute(
                "UPDATE set_grade SET set_at = ?2 WHERE course = ?1",
                params![q.id.to_string(), format!("{after} 10:00:00")],
            )
            .unwrap();
        let items = s.closing_check(q.id, 1, after).unwrap().items;
        assert!(items
            .iter()
            .any(|i| i.kind == ClosingKind::ChangedAfterClose && i.person == Some(dora)));
    }

    /// A13 (zweite Runde): In Thüringen und Bayern, Qualifikationsphase, keine gesetzten
    /// Teilnoten (Zwischenrundung); in der Sek I und in NRW schon.
    #[test]
    fn keine_teilnoten_bei_rundungsverbot() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[7; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "TH",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        let k = s.create_course(y.id, "8a Deutsch", "", "", "").unwrap();
        s.add_people(q.id, &[p("Dora")], date!(2026 - 09 - 01))
            .unwrap();
        let dora = s.members(q.id, date!(2026 - 10 - 01)).unwrap()[0].person_id;
        s.gradebook(q.id, 1, 0, date!(2026 - 10 - 01)).unwrap();
        assert!(s.no_rounded_parts(q.id).unwrap());
        assert!(!s.no_rounded_parts(k.id).unwrap());
        let e = s
            .set_part_grade(q.id, 1, "somi", dora, Some("10"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("Zwischenrundung"), "{e}");
        // Entfernen geht immer (z. B. nach einem Landwechsel)
        s.set_part_grade(q.id, 1, "somi", dora, None).unwrap();
        s.set_school_year_land(y.id, "BY").unwrap();
        let q12 = s.create_course(y.id, "Q12 Deutsch", "", "", "").unwrap();
        assert!(s.no_rounded_parts(q12.id).unwrap());
        s.set_school_year_land(y.id, "NRW").unwrap();
        let q1 = s.create_course(y.id, "Q1 Deutsch", "", "", "").unwrap();
        assert!(!s.no_rounded_parts(q1.id).unwrap());
    }
}
