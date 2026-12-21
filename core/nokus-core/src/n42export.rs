//! Noten42-Export (Notenbuch.md, Abschnitt 5): gesetzte Teilnoten der Oberstufe und Fehlstunden
//! in eine **Kopie** der importierten Noten42-Datei schreiben.
//!
//! Zuordnung: Noten42 → NoKuS über die interne Kennung, die beim Import als `noten42:<ID>`
//! gespeichert wurde. Geschrieben werden nur **gesetzte** Noten, nie Vorschläge.
//! Felder (bestätigt 08.12.2026): So1, So2, SoG, K1, K2, KG, Fehl1, Fehl.
//! K1/K2 sind die eingetragenen Punkte der ersten beiden zählenden Klausuren des Halbjahres
//! (Bereich „Klausuren“, nach Datum); KG ist eine gesetzte Teilnote wie die SoMi-Noten.
//! Unentschuldigte Fehlstunden und die Spalte „Note“ schreibt NoKuS nicht.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::grades::{self, GradingKey, Scale, Template};
use crate::noten42::{self, N42Values};
use crate::setup::{d, pu, record};
use crate::store::Store;
use crate::CoreError;

/// Klausur mit Noten42-Spalte: (Kennung, Name, Skala, gewählt, tatsächlich K1/K2 oder keine).
pub type KlausurSlot = (Uuid, String, Scale, u8, Option<u8>);

/// Teilnoten, die gesetzt werden können.
pub const PARTS: [&str; 6] = [
    "somi_q1", "somi_q2", "somi", "klausur", "note_q1", "note_q2",
];

/// Quartal im Schuljahr (1–4) einer Quartalsnote: SoMi (Oberstufe) oder Gesamtnote (Sek I).
pub fn quarter_of(part: &str, half: u8) -> Option<u8> {
    let q = match part {
        "somi_q1" | "note_q1" => 1,
        "somi_q2" | "note_q2" => 2,
        _ => return None,
    };
    Some((half.max(1) - 1) * 2 + q)
}

/// Name einer Teilnote für Tabellen, z. B. „Quartalsnote 3. Quartal“.
pub fn part_label(part: &str, half: u8) -> String {
    match (part, quarter_of(part, half)) {
        (p, Some(q)) if p.starts_with("note") => format!("Quartalsnote {q}. Quartal"),
        (_, Some(q)) => format!("SoMi {q}. Quartal"),
        ("klausur", _) => "Klausurnote (KG)".into(),
        _ => "SoMi Halbjahr".into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct N42Row {
    pub person_id: Uuid,
    pub last_name: String,
    pub first_name: String,
    /// Noten42-Kennung, falls die Person aus Noten42 importiert wurde
    pub internal_id: Option<u32>,
    pub values: N42Values,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct N42Export {
    /// Kursbezeichnung in der Datei, in die geschrieben wird (z. B. „GE-ZK2“)
    pub file_course: String,
    pub rows: Vec<N42Row>,
    /// Personen ohne Noten42-Kennung (von Hand oder aus einer Liste aufgenommen)
    pub without_id: Vec<String>,
    /// Kennungen aus NoKuS, die in der Datei fehlen
    pub not_in_file: Vec<u32>,
    /// Hinweise, z. B. fehlende Quartalsgrenze
    pub notes: Vec<String>,
    /// Gefüllte Kopie
    pub data: Vec<u8>,
}

fn data_err(m: impl Into<String>) -> CoreError {
    CoreError::Data(m.into())
}

/// Note (Rohwert in der Skala des Notenbuchs) → Punkte 0–15.
fn to_points(raw: &str, scale: Scale) -> Option<u8> {
    let v = grades::score_value(raw, scale, &GradingKey::deutsch_sek1())?;
    Some((17.0 - 3.0 * v).round().clamp(0.0, 15.0) as u8)
}

impl Store {
    pub(crate) fn book_meta(&self, course: Uuid, half: u8) -> Result<(Template, Scale), CoreError> {
        let (t, s): (String, String) = self
            .conn()
            .query_row(
                "SELECT template, scale FROM grade_book WHERE course = ?1 AND half = ?2",
                params![course.to_string(), half],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| data_err("Das Notenbuch dieses Halbjahres ist noch nicht angelegt."))?;
        Ok((
            Template::parse(&t).unwrap_or(Template::DeutschSek1),
            Scale::parse(&s).unwrap_or(Scale::GradesTendency),
        ))
    }

    /// Werte je Person für Noten42, ohne Datei: `students` aus der Datei ordnet die Kennungen zu
    /// (leer: keine Zuordnung, z. B. für die Prüfung „seit dem Füllen geändert“).
    #[allow(clippy::type_complexity)]
    fn n42_build(
        &self,
        course: Uuid,
        half: u8,
        students: &[noten42::N42Student],
        notes: &mut Vec<String>,
    ) -> Result<(Vec<N42Row>, Vec<String>, BTreeMap<u32, N42Values>), CoreError> {
        let (template, scale) = self.book_meta(course, half)?;
        let periods = self.periods_for(course)?;
        let (hs, he) = periods
            .range(half, 0)
            .ok_or_else(|| data_err("Halbjahresgrenzen fehlen."))?;
        // Ohne erfasste Anwesenheit im Halbjahr bleiben die Fehlstunden in Noten42 unverändert:
        // Sonst überschriebe NoKuS dort geführte Zahlen mit 0
        let tracked: bool = self
            .conn()
            .query_row(
                "SELECT 1 FROM attendance a JOIN lesson l ON l.id = a.lesson
                 WHERE l.course = ?1 AND l.date >= ?2 AND l.date <= ?3 LIMIT 1",
                params![course.to_string(), d(&hs), d(&he)],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !tracked {
            notes.push("In NoKuS ist für dieses Halbjahr keine Anwesenheit erfasst: Fehl und Fehl1 bleiben in Noten42 unverändert.".into());
        }
        let fehl = self.absences(course, hs, he)?;
        let fehl1 = match periods.range(half, 1) {
            _ if !tracked => None,
            Some((qs, qe)) => Some(self.absences(course, qs, qe)?),
            None => {
                notes.push("Ohne Quartalsgrenze werden die Fehlstunden des 1. Quartals (Fehl1) nicht geschrieben.".into());
                None
            }
        };
        let parts = self.part_grades(course, half)?;
        let klausuren = self.klausur_points(course, half, notes)?;
        let flags = self.grade_flags(course, half)?;
        // Vor dem Notenschluss gewechselt: Die neue Lerngruppe gibt die Note
        let moved = self.moved_away(course, half)?;
        let has =
            |p: Uuid, f: crate::flags::GradeFlag| flags.get(&p).is_some_and(|s| s.contains(&f));
        let set: HashMap<Uuid, String> = {
            let mut st = self
                .conn()
                .prepare("SELECT person, value FROM set_grade WHERE course = ?1 AND half = ?2")?;
            let rows = st.query_map(params![course.to_string(), half], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            let mut m = HashMap::new();
            for row in rows {
                let (p, v) = row?;
                m.insert(pu(&p)?, v);
            }
            m
        };

        let mut rows = Vec::new();
        let mut without_id = Vec::new();
        let mut values: BTreeMap<u32, N42Values> = BTreeMap::new();
        // Alle, die im Halbjahr Mitglied waren – auch wer kurz vor Notenschluss ausgetreten ist
        let upto = he.min(crate::ical::today_berlin()).max(hs);
        let norm = |s: &str| s.trim().to_lowercase();
        let in_file = |id: u32| students.iter().find(|s| s.internal_id == id);
        for m in self.members_between(course, hs, upto)? {
            // In diesem Halbjahr nicht benotet: nichts schreiben
            if has(m.person_id, crate::flags::GradeFlag::Ungraded) {
                continue;
            }
            if let Some(to) = moved.get(&m.person_id) {
                notes.push(format!(
                    "{} {}: nach {to} gewechselt, Note dort – hier nichts geschrieben.",
                    m.first_name, m.last_name
                ));
                continue;
            }
            let oral = has(m.person_id, crate::flags::GradeFlag::Oral);
            let source: String = self.conn().query_row(
                "SELECT source_ref FROM person WHERE id = ?1",
                [m.person_id.to_string()],
                |r| r.get(0),
            )?;
            let same_name = |s: &noten42::N42Student| {
                norm(&s.last_name) == norm(&m.last_name)
                    && norm(&s.first_name) == norm(&m.first_name)
            };
            // Kennung nur, wenn der Name in der Datei dazu passt (die Kennung muss nicht über
            // Dateien hinweg gleich sein); sonst über den Namen, wenn er genau einmal vorkommt
            let by_id = source
                .strip_prefix("noten42:")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|id| in_file(*id).is_some_and(same_name));
            let internal_id = by_id.or_else(|| {
                let hits: Vec<_> = students.iter().filter(|s| same_name(s)).collect();
                (hits.len() == 1).then(|| hits[0].internal_id)
            });
            let part = |p: &str| {
                parts
                    .get(&(m.person_id, p.to_string()))
                    .and_then(|v| to_points(v, scale))
            };
            // Zusatzkurs: die SoMi-Note ist die Kursabschlussnote (§ 13 Abs. 1 APO-GOSt)
            let sog = part("somi").or_else(|| {
                (template == Template::OberstufeMuendlich)
                    .then(|| set.get(&m.person_id).and_then(|v| to_points(v, scale)))
                    .flatten()
            });
            // mündlich: ohne Klausuren
            let [k1, k2] = if oral {
                [None, None]
            } else {
                klausuren.get(&m.person_id).copied().unwrap_or_default()
            };
            let v = N42Values {
                so1: part("somi_q1"),
                so2: part("somi_q2"),
                sog,
                k1,
                k2,
                kg: if oral { None } else { part("klausur") },
                fehl1: fehl1
                    .as_ref()
                    .map(|f| f.get(&m.person_id).copied().unwrap_or(0).min(255) as u8),
                fehl: tracked.then(|| fehl.get(&m.person_id).copied().unwrap_or(0).min(255) as u8),
            };
            match internal_id {
                Some(id) => {
                    values.insert(id, v.clone());
                }
                None => without_id.push(format!("{}, {}", m.last_name, m.first_name)),
            }
            rows.push(N42Row {
                person_id: m.person_id,
                last_name: m.last_name,
                first_name: m.first_name,
                internal_id,
                values: v,
            });
        }
        Ok((rows, without_id, values))
    }

    /// Fingerabdruck der Werte, die Noten42 bekäme (Personenkennung und Werte, keine Namen).
    pub(crate) fn noten42_signature(&self, course: Uuid, half: u8) -> Result<String, CoreError> {
        let (rows, _, _) = self.n42_build(course, half, &[], &mut Vec::new())?;
        let mut parts: Vec<String> = rows
            .iter()
            .map(|r| format!("{}:{:?}", r.person_id, r.values))
            .collect();
        parts.sort();
        Ok(crate::folder::sha_hex(parts.join("|").as_bytes()))
    }

    /// Klausuren im Bereich „Klausuren“ (oberste Ebene, zählend, nach Datum) mit ihrer
    /// Noten42-Spalte: gewählt (1 = K1, 2 = K2, 3 = keine) oder nach Datum (0). Rückgabe je
    /// Klausur: (Kennung, Name, Skala, gewählt, tatsächlich K1/K2 oder keine).
    pub fn klausur_slots(&self, course: Uuid, half: u8) -> Result<Vec<KlausurSlot>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT a.id, a.label, a.scale, a.n42 FROM assessment a JOIN grade_node g ON g.id = a.node
             WHERE g.course = ?1 AND g.half = ?2 AND g.parent IS NULL AND g.label = 'Klausuren'
               AND a.counts = 1
             ORDER BY a.date, a.position",
        )?;
        let list: Vec<(String, String, String, u8)> = st
            .query_map(params![course.to_string(), half], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        // Gewählte Spalten zuerst, dann die übrigen nach Datum in die freien
        let mut taken = [false; 2];
        for (_, _, _, n) in &list {
            if (1..=2).contains(n) {
                taken[(*n - 1) as usize] = true;
            }
        }
        let mut out = Vec::new();
        for (id, label, scale, n) in list {
            let slot = match n {
                1 | 2 => Some(n),
                3 => None,
                _ => match taken.iter().position(|t| !t) {
                    Some(i) => {
                        taken[i] = true;
                        Some(i as u8 + 1)
                    }
                    None => None,
                },
            };
            out.push((
                pu(&id)?,
                label,
                Scale::parse(&scale).unwrap_or(Scale::Points),
                n,
                slot,
            ));
        }
        Ok(out)
    }

    /// Eingetragene Punkte der Klausuren für K1 und K2 (siehe [`Store::klausur_slots`]):
    /// Person → [K1, K2]. Nachschreiben und Befreiung zählen als leer; Prozente über den
    /// Notenschlüssel der Lerngruppe (Oberstufe: Abiturschlüssel).
    fn klausur_points(
        &self,
        course: Uuid,
        half: u8,
        notes: &mut Vec<String>,
    ) -> Result<HashMap<Uuid, [Option<u8>; 2]>, CoreError> {
        let slots = self.klausur_slots(course, half)?;
        let unused: Vec<&str> = slots
            .iter()
            .filter(|s| s.4.is_none() && s.3 == 0)
            .map(|s| s.1.as_str())
            .collect();
        if !unused.is_empty() {
            notes.push(format!(
                "Nicht geschrieben (K1 und K2 sind belegt): {}. Die Spalte lässt sich je Klausur wählen.",
                unused.join(", ")
            ));
        }
        let key = self.grading_key(course)?;
        let mut out: HashMap<Uuid, [Option<u8>; 2]> = HashMap::new();
        for (id, _, scale, _, slot) in &slots {
            let Some(slot) = slot else { continue };
            let i = (*slot - 1) as usize;
            let mut st = self.conn().prepare(
                "SELECT person, raw FROM score WHERE assessment = ?1 AND status = 'value'",
            )?;
            let rows = st.query_map([id.to_string()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (p, raw) = row?;
                let pts = grades::score_value(&raw, *scale, &key)
                    .map(|v| (17.0 - 3.0 * v).round().clamp(0.0, 15.0) as u8);
                if let Some(pts) = pts {
                    out.entry(pu(&p)?).or_default()[i] = Some(pts);
                }
            }
        }
        Ok(out)
    }

    /// Teilnote setzen (`part`: "somi_q1", "somi_q2", "somi", "klausur"; Sek I: "note_q1", "note_q2"); `None` entfernt sie.
    pub fn set_part_grade(
        &mut self,
        course: Uuid,
        half: u8,
        part: &str,
        person: Uuid,
        value: Option<&str>,
    ) -> Result<(), CoreError> {
        if !PARTS.contains(&part) {
            return Err(data_err("Unbekannte Teilnote."));
        }
        let (_, scale) = self.book_meta(course, half)?;
        let key = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("{course}{half}{part}{person}").as_bytes(),
        );
        let device = self.device_id()?;
        let v = value.map(str::trim).filter(|v| !v.is_empty());
        if v.is_some() && self.no_rounded_parts(course)? {
            return Err(data_err(
                "In der Qualifikationsphase dieses Landes gehen die Teilleistungen ungerundet in die Kursnote ein (keine Zwischenrundung). Eine gesetzte Teilnote ist hier nicht vorgesehen; setze die Kursnote selbst.",
            ));
        }
        if let Some(v) = v {
            if grades::score_value(v, scale, &GradingKey::deutsch_sek1()).is_none() {
                return Err(data_err(format!("„{v}“ ist keine gültige Note.")));
            }
        }
        let tx = self.conn_mut().transaction()?;
        match v {
            None => {
                tx.execute(
                    "DELETE FROM set_part_grade WHERE course = ?1 AND half = ?2 AND part = ?3 AND person = ?4",
                    params![course.to_string(), half, part, person.to_string()],
                )?;
                record::<()>(&tx, &device, "set_part_grade", &key, None)?;
            }
            Some(v) => {
                tx.execute(
                    "INSERT INTO set_part_grade(course, half, part, person, value, set_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(course, half, part, person) DO UPDATE SET value = excluded.value, set_at = excluded.set_at",
                    params![course.to_string(), half, part, person.to_string(), v, crate::timestamp::now()],
                )?;
                record(&tx, &device, "set_part_grade", &key, Some(&v))?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Alle gesetzten Teilnoten eines Halbjahres: (Person, Teil) → Wert.
    pub fn part_grades(
        &self,
        course: Uuid,
        half: u8,
    ) -> Result<HashMap<(Uuid, String), String>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT person, part, value FROM set_part_grade WHERE course = ?1 AND half = ?2",
        )?;
        let rows = st.query_map(params![course.to_string(), half], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (p, part, v) = row?;
            out.insert((pu(&p)?, part), v);
        }
        Ok(out)
    }

    /// Fehlstunden (Einzelstunden) je Person in einem Zeitraum; Doppelstunde = zwei.
    pub fn absences(
        &self,
        course: Uuid,
        start: Date,
        end: Date,
    ) -> Result<HashMap<Uuid, u32>, CoreError> {
        let mut st = self.conn().prepare(&format!(
            "SELECT a.person, a.periods_missed, l.periods FROM attendance a JOIN lesson l ON l.id = a.lesson
             WHERE l.course = ?1 AND l.date >= ?2 AND l.date <= ?3 AND a.state = 'absent' AND l.status NOT IN ('cancelled', 'moved') {}",
            crate::absences::IN_MEMBERSHIP
        ))?;
        let rows = st.query_map(params![course.to_string(), d(&start), d(&end)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out: HashMap<Uuid, u32> = HashMap::new();
        for row in rows {
            let (p, missed, periods) = row?;
            let count = |s: &str| {
                serde_json::from_str::<Vec<u8>>(s)
                    .map(|v| v.len())
                    .unwrap_or(0)
            };
            let n = match count(&missed) {
                0 => count(&periods),
                n => n,
            };
            *out.entry(pu(&p)?).or_default() += n as u32;
        }
        Ok(out)
    }

    /// Füllt eine Kopie der Noten42-Datei mit den gesetzten Teilnoten und Fehlstunden eines Halbjahres.
    pub fn noten42_export(
        &self,
        course: Uuid,
        half: u8,
        file: &[u8],
        file_course: &str,
    ) -> Result<N42Export, CoreError> {
        self.refuse_in_demo("das Füllen einer Noten42-Datei")?;
        let parsed = noten42::parse(file).map_err(|e| data_err(e.to_string()))?;
        if !parsed.courses.iter().any(|(c, _)| c == file_course) {
            return Err(data_err(format!(
                "Der Kurs „{file_course}“ steht nicht in der Datei."
            )));
        }
        let mut notes = Vec::new();
        if let Some((_, h)) = parsed.term {
            if h != half {
                notes.push(format!(
                    "Die Datei gehört zum {h}. Halbjahr, geschrieben werden die Noten des {half}. Halbjahres."
                ));
            }
        }
        let (rows, without_id, values) =
            self.n42_build(course, half, &parsed.students, &mut notes)?;
        let (data, report) =
            noten42::fill(file, file_course, &values).map_err(|e| data_err(e.to_string()))?;
        Ok(N42Export {
            file_course: file_course.to_string(),
            rows,
            without_id,
            not_in_file: report.not_in_file,
            notes,
            data,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::grades::ScoreStatus;
    use crate::schedule::Slot;
    use crate::setup::ImportPerson;
    use time::macros::{date, time};
    use time::Weekday;

    #[test]
    fn noten42_kopie_aus_dem_notenbuch() {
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
            Some([date!(2026 - 11 - 13), date!(2027 - 04 - 16)]),
        )
        .unwrap();
        let c = s
            .create_course(y.id, "Q2 Geschichte Z2", "", "", "")
            .unwrap();
        // Erfundene Personen wie aus Noten42 importiert (Kennungen 101, 103) und eine von Hand
        let p = |l: &str, f: &str, r: &str| ImportPerson {
            last_name: l.into(),
            first_name: f.into(),
            gender: String::new(),
            source_ref: r.into(),
        };
        s.add_people(
            c.id,
            &[
                p("Muster", "Anna", "noten42:101"),
                p("Probe", "Clara", "noten42:103"),
                p("Neu", "Nina", ""),
            ],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let members = s.members(c.id, date!(2026 - 12 - 01)).unwrap();
        let anna = members
            .iter()
            .find(|m| m.first_name == "Anna")
            .unwrap()
            .person_id;
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c.id,
            weekday: Weekday::Monday,
            start: time!(9:45),
            end: time!(11:15),
            periods: vec![3, 4],
            pattern: WeekPattern::All,
            room: "C104".into(),
        };
        s.save_timetable(y.id, date!(2026 - 11 - 02), &[slot], "t")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 02)).unwrap();
        // Anna fehlt am 09.11. (1. Quartal) und 30.11. (2. Quartal): je Doppelstunde = 2
        for day in [date!(2026 - 11 - 09), date!(2026 - 11 - 30)] {
            let l = s.lessons_on(day).unwrap()[0].id;
            s.cycle_attendance(l, anna, 0).unwrap();
        }
        s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        assert!(s
            .set_part_grade(c.id, 1, "somi_q1", anna, Some("16"))
            .is_err());
        s.set_part_grade(c.id, 1, "somi_q1", anna, Some("11"))
            .unwrap();
        s.set_grade(c.id, 1, anna, Some("12")).unwrap(); // Zusatzkurs: Kursnote → SoG

        let file = noten42::fixture(&[
            ("Muster", "Anna", 4, 101, &["GE-ZK2"]),
            ("Beispiel", "Ben", 3, 102, &["GE-ZK2"]),
            ("Probe", "Clara", 4, 103, &["GE-ZK2"]),
        ]);
        let e = s.noten42_export(c.id, 1, &file, "GE-ZK2").unwrap();
        assert_eq!(e.without_id, vec!["Neu, Nina".to_string()]);
        assert!(e.not_in_file.is_empty());
        let a = noten42::read_values(&e.data, "GE-ZK2", 101).unwrap();
        assert_eq!(
            (a.so1, a.so2, a.sog, a.fehl1, a.fehl),
            (Some(11), None, Some(12), Some(2), Some(4))
        );
        // Clara ohne Noten: nur Fehlstunden 0; Ben (nicht in NoKuS) unverändert
        let cl = noten42::read_values(&e.data, "GE-ZK2", 103).unwrap();
        assert_eq!((cl.so1, cl.sog, cl.fehl), (None, None, Some(0)));
        assert_eq!(
            noten42::read_values(&e.data, "GE-ZK2", 102),
            noten42::read_values(&file, "GE-ZK2", 102)
        );
        assert!(s.noten42_export(c.id, 1, &file, "D-GK9").is_err());
        // 2. Halbjahr ohne erfasste Anwesenheit: Fehlstunden in Noten42 bleiben unverändert
        s.gradebook(c.id, 2, 0, date!(2027 - 02 - 10)).unwrap();
        let e2 = s.noten42_export(c.id, 2, &file, "GE-ZK2").unwrap();
        let before = noten42::read_values(&file, "GE-ZK2", 101).unwrap();
        let after = noten42::read_values(&e2.data, "GE-ZK2", 101).unwrap();
        assert_eq!((after.fehl1, after.fehl), (before.fehl1, before.fehl));
        assert!(e2.notes.iter().any(|n| n.contains("keine Anwesenheit")));
    }

    /// Schriftlicher GK: K1/K2 aus den ersten beiden Klausuren nach Datum, KG nur gesetzt.
    #[test]
    fn klausuren_k1_k2_kg() {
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
        let p = |l: &str, f: &str, r: &str| ImportPerson {
            last_name: l.into(),
            first_name: f.into(),
            gender: String::new(),
            source_ref: r.into(),
        };
        s.add_people(
            c.id,
            &[
                p("Muster", "Anna", "noten42:101"),
                p("Probe", "Clara", "noten42:103"),
            ],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let members = s.members(c.id, date!(2026 - 12 - 01)).unwrap();
        let id_of = |f: &str| {
            members
                .iter()
                .find(|m| m.first_name == f)
                .unwrap()
                .person_id
        };
        let (anna, clara) = (id_of("Anna"), id_of("Clara"));
        let b = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        let klaus = b.nodes.iter().find(|n| n.label == "Klausuren").unwrap().id;
        // Absichtlich in falscher Reihenfolge angelegt: K1 ist die frühere
        let ka2 = s
            .add_assessment(klaus, "Klausur 2", date!(2026 - 12 - 01), Scale::Points)
            .unwrap();
        let ka1 = s
            .add_assessment(klaus, "Klausur 1", date!(2026 - 10 - 01), Scale::Points)
            .unwrap();
        let ka3 = s
            .add_assessment(klaus, "Klausur 3", date!(2027 - 01 - 10), Scale::Points)
            .unwrap();
        s.set_score(ka3, anna, "13", ScoreStatus::Value).unwrap();
        s.set_score(ka1, anna, "11", ScoreStatus::Value).unwrap();
        s.set_score(ka2, anna, "8", ScoreStatus::Value).unwrap();
        s.set_score(ka1, clara, "", ScoreStatus::MakeupPending)
            .unwrap();
        s.set_score(ka2, clara, "0", ScoreStatus::Value).unwrap();
        s.set_part_grade(c.id, 1, "klausur", anna, Some("10"))
            .unwrap();

        let file = noten42::fixture(&[
            ("Muster", "Anna", 4, 101, &["D-GK3"]),
            ("Probe", "Clara", 4, 103, &["D-GK3"]),
        ]);
        let e = s.noten42_export(c.id, 1, &file, "D-GK3").unwrap();
        let a = noten42::read_values(&e.data, "D-GK3", 101).unwrap();
        assert_eq!((a.k1, a.k2, a.kg), (Some(11), Some(8), Some(10)));
        let cl = noten42::read_values(&e.data, "D-GK3", 103).unwrap();
        assert_eq!((cl.k1, cl.k2, cl.kg), (None, Some(0), None));
        assert!(e.notes.iter().any(|n| n.contains("Klausur 3")));

        // Klausur 2 war eine Nachschreibklausur: keine Spalte; Klausur 3 rückt nach Datum auf K2
        s.set_assessment_n42(ka2, 3).unwrap();
        let slots = s.klausur_slots(c.id, 1).unwrap();
        let slot_of = |id: Uuid| slots.iter().find(|x| x.0 == id).unwrap().4;
        assert_eq!(
            (slot_of(ka1), slot_of(ka2), slot_of(ka3)),
            (Some(1), None, Some(2))
        );
        // Klausur 3 ausdrücklich K1: Klausur 1 rückt auf K2
        s.set_assessment_n42(ka3, 1).unwrap();
        let slots = s.klausur_slots(c.id, 1).unwrap();
        let slot_of = |id: Uuid| slots.iter().find(|x| x.0 == id).unwrap().4;
        assert_eq!((slot_of(ka1), slot_of(ka3)), (Some(2), Some(1)));
        let e = s.noten42_export(c.id, 1, &file, "D-GK3").unwrap();
        let a = noten42::read_values(&e.data, "D-GK3", 101).unwrap();
        assert_eq!((a.k1, a.k2), (Some(13), Some(11)));

        // mündlich: keine Klausurwerte; nicht benotet: nichts geschrieben
        s.set_grade_flag(c.id, 1, anna, crate::flags::GradeFlag::Oral, true)
            .unwrap();
        s.set_grade_flag(c.id, 1, clara, crate::flags::GradeFlag::Ungraded, true)
            .unwrap();
        let e = s.noten42_export(c.id, 1, &file, "D-GK3").unwrap();
        let a = noten42::read_values(&e.data, "D-GK3", 101).unwrap();
        assert_eq!((a.k1, a.k2, a.kg), (None, None, None));
        assert_eq!(
            noten42::read_values(&e.data, "D-GK3", 103),
            noten42::read_values(&file, "D-GK3", 103)
        );
    }
}
