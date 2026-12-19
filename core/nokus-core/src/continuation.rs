//! Lerngruppe ins neue Schuljahr fortführen (9b → 10b, EF → Q1).
//!
//! Die neue Lerngruppe ist ein eigener Datensatz im neuen Schuljahr (Noten, Stunden, Fehlzeiten
//! bleiben beim alten). Mitgenommen werden: Fach, Stufe, Kursart, Prüfungsordnung, Notenskala,
//! das Kürzel-Präfix und die Personen, die am letzten Tag des alten Schuljahres noch dabei waren,
//! jeweils **mit ihrem Dauerkürzel** (Datenmodell 3a, Punkt 6). Gibt es die Lerngruppe im neuen
//! Jahr schon (z. B. aus dem Stundenplan-Import mit gleichem Namen), werden die Personen dort
//! ergänzt. Welche Lerngruppe wohin fortgeführt wurde, steht in `continued:<alte Lerngruppe>`.
//!
//! Für die Löschfristen zählt danach das neue Schuljahr (zuletzt unterrichtet).

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::Date;
use uuid::Uuid;

use crate::setup::{d, pu, record};
use crate::store::Store;
use crate::CoreError;

fn continued_key(course: Uuid) -> String {
    format!("continued:{course}")
}

/// Vorschlag für den Namen im nächsten Jahr: „9b Deutsch“ → „10b Deutsch“, „EF …“ → „Q1 …“,
/// „Q1 …“ → „Q2 …“. Was nicht passt, bleibt.
pub fn next_label(label: &str) -> String {
    next_label_for(label, "NW")
}

/// Wie [`next_label`], aber nach dem Land des alten Schuljahres. In Niedersachsen heißen die
/// Jahrgänge der Oberstufe 11, 12, 13 (§ 1 VO-GO): „10b“ → „11b“ → „12b“ → „13b“; in Bayern
/// ebenso (Gymnasium G9), dort auch „Q12“ → „Q13“. In Baden-Württemberg gilt schon die
/// G9-Fassung (Regelform seit 2025/26, aufwachsend): Klasse 11 ist Einführungsphase, danach
/// die Jahrgangsstufen 1 und 2 (§ 2 Abs. 1 AGVO): „10b“ → „11b“ → „J1“ → „J2“, „12“ → „13“.
/// Hessen (G9, § 8 Abs. 1 OAVO): „10b“ → „11b“ → „12b“ → „13b“; nach Halbjahren benannte
/// Kurse „E1“/„E2“ → „Q1“, „Q1“/„Q2“ → „Q3“. Rheinland-Pfalz (G9, § 80 Abs. 4 ÜSchO):
/// „10b“ → „11b“ → „12b“ → „13b“. Saarland (G9, § 3 Abs. 4 GymZeugnO): ebenso.
/// Sachsen (G8, § 2 Abs. 2 SOGYA): „10b“ → „11b“ → „12b“; die 12 ist der letzte Jahrgang.
/// Schleswig-Holstein (G9, § 2 Abs. 1 GymVO): „10b“ → „11b“ → „12b“ → „13b“.
/// Thüringen (G8, § 7 Abs. 4 ThürSchulG): wie Sachsen, „10b“ → „11b“ → „12b“.
/// Brandenburg (§ 1 Abs. 2 GOSTV, Abitur nach Jg. 12): ebenso.
/// Berlin (§ 28 Abs. 3 SchulG, Gymnasium mit Qualifikationsphase 11/12): ebenso.
/// Hamburg (§ 17 Abs. 1 HmbSG, Studienstufe 11/12): ebenso.
/// Bremen (Gymnasium achtjährig, § 20 Abs. 3 und 4 BremSchulG: Einführungsphase 10,
/// Qualifikationsphase 11/12): ebenso.
/// Mecklenburg-Vorpommern (§ 21 Abs. 1 SchulG M-V: Einführungsphase 10, Qualifikationsphase
/// 11/12): ebenso.
/// Sachsen-Anhalt (§ 2 Abs. 2 OberStV, § 6 Abs. 3 SchulG LSA: Einführungsphase 10,
/// Qualifikationsphase 11/12): ebenso.
pub fn next_label_for(label: &str, land: &str) -> String {
    let bw = crate::laender::code(land) == "BW";
    let he = crate::laender::code(land) == "HE";
    let sn = matches!(
        crate::laender::code(land).as_str(),
        "SN" | "TH" | "BB" | "BE" | "HH" | "HB" | "MV" | "ST"
    );
    let ni = matches!(
        crate::laender::code(land).as_str(),
        "NI" | "BY" | "HE" | "RP" | "SL" | "SH"
    );
    let mut words: Vec<String> = label.split_whitespace().map(String::from).collect();
    let Some(first) = words.first_mut() else {
        return label.to_string();
    };
    let up = first.to_ascii_uppercase();
    let next = match up.as_str() {
        "EF" => Some("Q1".to_string()),
        "E" | "E1" | "E2" if he => Some("Q1".to_string()),
        "Q1" | "Q2" if he => Some("Q3".to_string()),
        "Q1" => Some("Q2".to_string()),
        "Q12" if ni => Some("Q13".to_string()),
        "J1" if bw => Some("J2".to_string()),
        _ => {
            let digits: String = first.chars().take_while(|c| c.is_ascii_digit()).collect();
            let rest = &first[digits.len()..];
            match digits.parse::<u32>() {
                Ok(n) if (5..=9).contains(&n) => Some(format!("{}{rest}", n + 1)),
                Ok(n) if ni && (10..=12).contains(&n) => Some(format!("{}{rest}", n + 1)),
                Ok(n) if sn && (10..=11).contains(&n) => Some(format!("{}{rest}", n + 1)),
                Ok(10) if bw => Some(format!("11{rest}")),
                // G8-Restjahrgang (B24): 11 → 12, die 12 ist dann das letzte Jahr
                Ok(11) if bw && crate::laender::g8_stage(land, "11").is_some() => {
                    Some(format!("12{rest}"))
                }
                Ok(11) if bw => Some("J1".to_string()),
                Ok(12) if bw => Some(format!("13{rest}")),
                // nach der 10 (G9): Einführungsphase
                Ok(10) => Some("EF".to_string()),
                _ => None,
            }
        }
    };
    if let Some(n) = next {
        *first = n;
    }
    words.join(" ")
}

/// Letztes Schuljahr vor dem Abitur: NRW Q2 (C-Punkt, zweite Runde: vorher „Q2 → Q2“),
/// Hessen Q3/Q4, Bayern Q13, Baden-Württemberg J2, Jahrgangsstufe 13 in den G9-Ländern und
/// Baden-Württemberg, Jahrgangsstufe 12 in den G8-Ländern. Solche Lerngruppen bietet die
/// Fortführung nicht an (vorher erschien „12 → 12“).
pub fn is_final_year(label: &str, land: &str) -> bool {
    let code = crate::laender::code(land);
    let g8 = matches!(
        code.as_str(),
        "SN" | "TH" | "BB" | "BE" | "HH" | "HB" | "MV" | "ST"
    );
    let g9 = matches!(
        code.as_str(),
        "NI" | "BY" | "HE" | "RP" | "SL" | "SH" | "BW"
    );
    let Some(first) = label.split_whitespace().next() else {
        return false;
    };
    let up = first.to_ascii_uppercase();
    match up.as_str() {
        "Q2" => code == "NW",
        "Q3" | "Q4" => code == "HE",
        "Q13" => code == "BY",
        "J2" => code == "BW",
        _ => {
            let digits: String = up.chars().take_while(|c| c.is_ascii_digit()).collect();
            match digits.parse::<u32>() {
                Ok(13) => g9,
                Ok(12) => g8 || crate::laender::g8_final_twelve(land),
                _ => false,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContinuationCandidate {
    pub course: Uuid,
    pub label: String,
    pub school_year_label: String,
    /// am letzten Tag des alten Schuljahres dabei
    pub members: u32,
    pub suggestion: String,
    /// schon fortgeführt nach (Name im neuen Jahr), sonst leer
    pub continued_to: String,
}

impl Store {
    /// Lerngruppen des Schuljahres vor `to_year`, die sich fortführen lassen.
    pub fn continuation_candidates(
        &self,
        to_year: Uuid,
    ) -> Result<Vec<ContinuationCandidate>, CoreError> {
        let years = self.school_years()?;
        let Some(to) = years.iter().find(|y| y.id == to_year) else {
            return Err(CoreError::Data("Schuljahr nicht gefunden.".into()));
        };
        let Some(prev) = years
            .iter()
            .filter(|y| y.start < to.start)
            .max_by_key(|y| y.start)
        else {
            return Ok(vec![]);
        };
        let mut out = Vec::new();
        for c in self.courses(prev.id)? {
            // Abiturjahrgang: kein Folgejahr
            let land = crate::laender::in_year(&prev.land, prev.start);
            if is_final_year(&c.label, &land) {
                continue;
            }
            let members = self.members(c.id, prev.end)?.len() as u32;
            let continued_to = match self.setting(&continued_key(c.id))? {
                Some(id) => self
                    .conn()
                    .query_row("SELECT label FROM course WHERE id = ?1", [id], |r| {
                        r.get::<_, String>(0)
                    })
                    .optional()?
                    .unwrap_or_default(),
                None => String::new(),
            };
            out.push(ContinuationCandidate {
                course: c.id,
                suggestion: next_label_for(&c.label, &land),
                label: c.label,
                school_year_label: prev.label.clone(),
                members,
                continued_to,
            });
        }
        Ok(out)
    }

    /// Führt `from` als `label` im Schuljahr `to_year` fort (Personen ab `valid_from`).
    /// Liefert die neue (oder vorhandene) Lerngruppe und die Zahl übernommener Personen.
    pub fn continue_course(
        &mut self,
        from: Uuid,
        to_year: Uuid,
        label: &str,
        valid_from: Date,
    ) -> Result<(Uuid, u32), CoreError> {
        // ganz oder gar nicht (M5)
        self.atomic(|s| s.continue_course_steps(from, to_year, label, valid_from))
    }

    fn continue_course_steps(
        &mut self,
        from: Uuid,
        to_year: Uuid,
        label: &str,
        valid_from: Date,
    ) -> Result<(Uuid, u32), CoreError> {
        let label = label.trim();
        if label.is_empty() {
            return Err(CoreError::Data(
                "Bitte einen Namen für die Lerngruppe angeben.".into(),
            ));
        }
        let (old_year, old_prefix): (String, String) = self.conn().query_row(
            "SELECT school_year, code_prefix FROM course WHERE id = ?1",
            [from.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let old_year = pu(&old_year)?;
        if old_year == to_year {
            return Err(CoreError::Data(
                "Die Lerngruppe gehört schon zu diesem Schuljahr.".into(),
            ));
        }
        let old_end = self
            .school_years()?
            .into_iter()
            .find(|y| y.id == old_year)
            .map(|y| y.end)
            .ok_or_else(|| CoreError::Data("Schuljahr der Lerngruppe nicht gefunden.".into()))?;
        let members = self.members(from, old_end)?;
        let codes = self.course_codes(from, old_end)?;
        let target = crate::syncmeta::stable_id(&format!("course|{to_year}|{label}"));
        let target_codes = self
            .conn()
            .query_row(
                "SELECT count(*) FROM membership WHERE course = ?1 AND permanent_code <> ''",
                [target.to_string()],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0);
        let device = self.device_id()?;
        // savepoint statt transaction: läuft innerhalb von `atomic` (M5)
        let tx = self.conn_mut().savepoint()?;
        let exists: bool = tx
            .query_row(
                "SELECT 1 FROM course WHERE id = ?1",
                [target.to_string()],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if exists {
            // Vorhandene Lerngruppe (z. B. aus dem Stundenplan): Präfix übernehmen, solange sie
            // noch keine eigenen Kürzel hat.
            if target_codes == 0 {
                tx.execute(
                    "UPDATE course SET code_prefix = ?2 WHERE id = ?1",
                    params![target.to_string(), old_prefix],
                )?;
            }
        } else {
            tx.execute(
                "INSERT INTO course(id, school_year, label, subject, level, course_type, exam_regime, scale, code_prefix)
                 SELECT ?2, ?3, ?4, subject, level, course_type, exam_regime, scale, code_prefix
                 FROM course WHERE id = ?1",
                params![from.to_string(), target.to_string(), to_year.to_string(), label],
            )?;
        }
        record(&tx, &device, "course", &target, Some(&label))?;
        let already: Vec<String> = {
            let mut st = tx.prepare("SELECT person FROM membership WHERE course = ?1")?;
            let rows = st.query_map([target.to_string()], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut added = 0;
        for m in &members {
            if already.contains(&m.person_id.to_string()) {
                continue;
            }
            let code = codes
                .entries
                .iter()
                .find(|e| e.membership == m.membership_id)
                .map(|e| e.code.clone())
                .unwrap_or_default();
            let mid = crate::syncmeta::stable_id(&format!("membership|{}|{target}", m.person_id));
            tx.execute(
                "INSERT INTO membership(id, person, course, valid_from, reason, permanent_code)
                 VALUES (?1, ?2, ?3, ?4, 'continued', ?5)",
                params![
                    mid.to_string(),
                    m.person_id.to_string(),
                    target.to_string(),
                    d(&valid_from),
                    code
                ],
            )?;
            record(
                &tx,
                &device,
                "membership",
                &mid,
                Some(&(m.person_id, target, d(&valid_from))),
            )?;
            added += 1;
        }
        tx.commit()?;
        // Kürzel: nie eine Nummer vergeben, die es in der alten Lerngruppe schon gab
        let high = codes.high.max(
            codes
                .entries
                .iter()
                .filter_map(|e| crate::codes::number_of(&e.code))
                .max()
                .unwrap_or(0),
        );
        let key = format!("code_high:{target}");
        let now: u32 = self
            .setting(&key)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        // einzeln vergebene Nummern und die Grenze für ältere Daten mitnehmen (vor dem Erhöhen)
        self.carry_issued_codes(from, target, now)?;
        if high > now {
            self.set_setting(&key, Some(&high.to_string()))?;
        }
        self.set_setting(&continued_key(from), Some(&target.to_string()))?;
        Ok((target, added))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::ImportPerson;
    use time::macros::date;

    #[test]
    fn namen_fuers_naechste_jahr() {
        assert_eq!(next_label("9b Deutsch"), "10b Deutsch");
        assert_eq!(next_label("5a Geschichte"), "6a Geschichte");
        assert_eq!(next_label("10c Deutsch"), "EF Deutsch");
        assert_eq!(next_label("EF Deutsch G2"), "Q1 Deutsch G2");
        assert_eq!(next_label("Q1 Deutsch GK"), "Q2 Deutsch GK");
        assert_eq!(next_label("Q2 Geschichte Z2"), "Q2 Geschichte Z2");
        assert_eq!(next_label("AG Theater"), "AG Theater");
        // Niedersachsen: Jahrgänge 11–13 statt EF/Q1/Q2
        assert_eq!(next_label_for("10b Deutsch", "NI"), "11b Deutsch");
        assert_eq!(next_label_for("11 Geschichte", "NI"), "12 Geschichte");
        assert_eq!(next_label_for("12 Deutsch eA", "NI"), "13 Deutsch eA");
        assert_eq!(next_label_for("13 Deutsch eA", "NI"), "13 Deutsch eA");
        assert_eq!(next_label_for("10b Deutsch", "NRW"), "EF Deutsch");
        // Bayern (G9): 10 → 11 → 12 → 13, Q12 → Q13
        assert_eq!(next_label_for("10a Deutsch", "BY"), "11a Deutsch");
        // Baden-Württemberg (G9): 10 → 11 → J1 → J2
        assert_eq!(next_label_for("10b Deutsch", "BW"), "11b Deutsch");
        assert_eq!(next_label_for("11b Deutsch", "BW"), "J1 Deutsch");
        assert_eq!(next_label_for("J1 Deutsch", "BW"), "J2 Deutsch");
        assert_eq!(next_label_for("12 Deutsch", "BW"), "13 Deutsch");
        assert_eq!(next_label_for("9c Deutsch", "BW"), "10c Deutsch");
        assert_eq!(next_label_for("10b Deutsch", "HE"), "11b Deutsch");
        assert_eq!(next_label_for("11 Deutsch", "HE"), "12 Deutsch");
        assert_eq!(next_label_for("E2 Deutsch", "HE"), "Q1 Deutsch");
        assert_eq!(next_label_for("Q2 Deutsch LK", "HE"), "Q3 Deutsch LK");
        assert_eq!(next_label_for("Q1 Deutsch", "NW"), "Q2 Deutsch");
        assert_eq!(next_label_for("10b Deutsch", "RP"), "11b Deutsch");
        assert_eq!(next_label_for("12 Deutsch LK", "RP"), "13 Deutsch LK");
        assert_eq!(next_label_for("10a Deutsch", "SL"), "11a Deutsch");
        assert_eq!(next_label_for("11 Deutsch", "SL"), "12 Deutsch");
        // Sachsen (G8): 10 → 11 → 12, danach Abitur
        assert_eq!(next_label_for("10b Deutsch", "SN"), "11b Deutsch");
        assert_eq!(next_label_for("11 Deutsch LK", "SN"), "12 Deutsch LK");
        assert_eq!(next_label_for("12 Deutsch LK", "SN"), "12 Deutsch LK");
        // Schleswig-Holstein (G9): 10 → 11 → 12 → 13
        assert_eq!(next_label_for("10b Deutsch", "SH"), "11b Deutsch");
        assert_eq!(next_label_for("12 Deutsch eA", "SH"), "13 Deutsch eA");
        // Thüringen (G8): 10 → 11 → 12, danach Abitur
        assert_eq!(next_label_for("10b Deutsch", "TH"), "11b Deutsch");
        assert_eq!(next_label_for("11 Deutsch eA", "TH"), "12 Deutsch eA");
        assert_eq!(next_label_for("12 Deutsch eA", "TH"), "12 Deutsch eA");
        assert_eq!(next_label_for("10b Deutsch", "BB"), "11b Deutsch");
        assert_eq!(next_label_for("12 Deutsch LK", "BB"), "12 Deutsch LK");
        assert_eq!(next_label_for("10c Deutsch", "BE"), "11c Deutsch");
        assert_eq!(next_label_for("12 Deutsch LK", "BE"), "12 Deutsch LK");
        assert_eq!(next_label_for("10a Deutsch", "HH"), "11a Deutsch");
        assert_eq!(next_label_for("12 Deutsch", "HH"), "12 Deutsch");
        assert_eq!(next_label_for("9a Deutsch", "HB"), "10a Deutsch");
        assert_eq!(next_label_for("10a Deutsch", "HB"), "11a Deutsch");
        assert_eq!(next_label_for("10a Deutsch", "MV"), "11a Deutsch");
        assert_eq!(next_label_for("12 Deutsch LK", "MV"), "12 Deutsch LK");
        assert_eq!(next_label_for("10a Deutsch", "ST"), "11a Deutsch");
        assert_eq!(next_label_for("12 Deutsch eA", "ST"), "12 Deutsch eA");
        assert_eq!(next_label_for("11a Deutsch", "BY"), "12a Deutsch");
        assert_eq!(next_label_for("Q12 Deutsch", "BY"), "Q13 Deutsch");
        // Abiturjahrgänge: keine Fortführung
        for (label, land) in [
            ("Q2 Deutsch LK", "NW"),
            ("Q2 Deutsch", "NRW"),
            ("12 Deutsch LK", "SN"),
            ("12 Deutsch eA", "TH"),
            ("13 Deutsch eA", "NI"),
            ("Q13 Deutsch", "BY"),
            ("J2 Deutsch", "BW"),
            ("Q4 Deutsch LK", "HE"),
        ] {
            assert!(is_final_year(label, land), "{label} {land}");
        }
        for (label, land) in [
            ("12 Deutsch", "NI"),
            ("11 Deutsch", "SN"),
            ("Q1 Deutsch", "NW"),
            ("Q2 Deutsch", "HE"),
            ("AG Theater", "SN"),
        ] {
            assert!(!is_final_year(label, land), "{label} {land}");
        }
    }

    /// B24: G8-Restjahrgänge in Baden-Württemberg und im Saarland nach Schuljahr
    #[test]
    fn g8_restjahrgaenge_bw_und_sl() {
        use crate::laender::{in_year, stage, Stage};
        let y = |land: &str, year: i32| {
            in_year(
                land,
                time::Date::from_calendar_date(year, time::Month::August, 1).unwrap(),
            )
        };
        // Andere Länder bleiben beim Kürzel, das Jahr hängt nur an BW und SL
        assert_eq!(y("NRW", 2026), "NW");
        assert_eq!(crate::laender::code(&y("BW", 2026)), "BW");
        // BW 2026/27: 10 Einführung, 11/12 Qualifikation, 12 ist das letzte Jahr
        let bw26 = y("BW", 2026);
        assert_eq!(stage(&bw26, "10a Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage(&bw26, "11 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage(&bw26, "J1 Deutsch"), Stage::Qualifikation);
        assert!(is_final_year("12 Deutsch", &bw26));
        assert_eq!(next_label_for("11 Deutsch", &bw26), "12 Deutsch");
        assert_eq!(next_label_for("10a Deutsch", &bw26), "11a Deutsch");
        // BW 2029/30: 10 schon G9 (Sek I), 11 noch G8
        let bw29 = y("BW", 2029);
        assert_eq!(stage(&bw29, "10a Deutsch"), Stage::SekI);
        assert_eq!(stage(&bw29, "11 Deutsch"), Stage::Qualifikation);
        // BW 2030/31: 11 ist G9-Einführungsphase, 12 noch letztes G8-Jahr
        let bw30 = y("BW", 2030);
        assert_eq!(stage(&bw30, "11 Deutsch"), Stage::Einfuehrung);
        assert!(is_final_year("12 Deutsch", &bw30));
        assert_eq!(next_label_for("11 Deutsch", &bw30), "J1 Deutsch");
        // BW 2031/32: G9, die 12 geht weiter
        assert!(!is_final_year("12 Deutsch", &y("BW", 2031)));
        // SL 2026/27: 10 Sek I (G9), 11/12 Hauptphase, 12 letztes Jahr
        let sl26 = y("SL", 2026);
        assert_eq!(stage(&sl26, "10a Deutsch"), Stage::SekI);
        assert_eq!(stage(&sl26, "11 Deutsch"), Stage::Qualifikation);
        assert!(is_final_year("12 Deutsch", &sl26));
        // SL 2027/28: 11 ist G9-Einführungsphase, 12 noch letztes G8-Jahr
        let sl27 = y("SL", 2027);
        assert_eq!(stage(&sl27, "11 Deutsch"), Stage::Einfuehrung);
        assert!(is_final_year("12 Deutsch", &sl27));
        // SL 2028/29: G9
        assert!(!is_final_year("12 Deutsch", &y("SL", 2028)));
        // Ohne Jahr (alte Aufrufe) wie bisher G9
        assert_eq!(stage("BW", "11 Deutsch"), Stage::Einfuehrung);
    }

    /// B24: Sachsen 12 braucht eine eigene Halbjahresgrenze; Hinweis bis sie gesetzt ist
    #[test]
    fn sachsen_zwoelf_hinweis() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[12; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "SN",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 15)).unwrap();
        let z = s.create_course(y.id, "12 Deutsch LK", "", "", "").unwrap();
        s.create_course(y.id, "11 Deutsch GK", "", "", "").unwrap();
        let h = s.period_hints(y.id).unwrap();
        assert_eq!(h.len(), 1, "{h:?}");
        assert!(h[0].starts_with("12 Deutsch LK:"));
        let o = s.open_overview(y.id, date!(2026 - 09 - 10)).unwrap();
        assert_eq!(o.setup_hints.len(), 1);
        assert!(o.open >= 1);
        // Eigene Grenze gesetzt: Hinweis weg
        s.set_periods(
            y.id,
            Some(z.id),
            [
                (date!(2026 - 08 - 01), date!(2026 - 12 - 22)),
                (date!(2027 - 01 - 04), date!(2027 - 07 - 31)),
            ],
            None,
        )
        .unwrap();
        assert!(s.period_hints(y.id).unwrap().is_empty());
        // Andere Länder: nie
        s.set_school_year_land(y.id, "NRW").unwrap();
        assert!(s.period_hints(y.id).unwrap().is_empty());
    }

    fn p(l: &str, f: &str) -> ImportPerson {
        ImportPerson {
            last_name: l.into(),
            first_name: f.into(),
            gender: String::new(),
            source_ref: String::new(),
        }
    }

    #[test]
    fn fortfuehren_mit_kuerzeln() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[9; 32]).unwrap();
        let y1 = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let y2 = s
            .create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let c = s
            .create_course(y1.id, "9b Deutsch", "Deutsch", "", "")
            .unwrap();
        s.add_people(
            c.id,
            &[p("Muster", "Anna"), p("Probe", "Ben"), p("Weg", "Udo")],
            date!(2026 - 08 - 10),
        )
        .unwrap();
        s.assign_codes(c.id, date!(2026 - 09 - 01)).unwrap();
        // Udo geht im Mai
        let udo = s.members(c.id, date!(2026 - 09 - 01)).unwrap()[2].membership_id;
        s.conn()
            .execute(
                "UPDATE membership SET valid_to = '2027-05-01' WHERE id = ?1",
                [udo.to_string()],
            )
            .unwrap();

        let cand = s.continuation_candidates(y2.id).unwrap();
        assert_eq!(cand.len(), 1);
        assert_eq!(cand[0].suggestion, "10b Deutsch");
        assert_eq!(cand[0].members, 2);
        assert!(cand[0].continued_to.is_empty());

        let (t, n) = s
            .continue_course(c.id, y2.id, "10b Deutsch", date!(2027 - 08 - 01))
            .unwrap();
        assert_eq!(n, 2);
        let codes = s.course_codes(t, date!(2027 - 09 - 01)).unwrap();
        assert_eq!(codes.prefix, "9b", "Präfix wandert mit");
        let long: Vec<_> = codes.entries.iter().map(|e| e.long.as_str()).collect();
        assert_eq!(long, ["9b_K01", "9b_K02"]);
        assert_eq!(codes.high, 3, "K03 (Udo) bleibt gesperrt");
        // einzeln vergebene Nummern wandern mit (K03 gesperrt), Grenze aus der alten Lerngruppe
        assert_eq!(
            s.setting(&format!("code_used:{t}:3")).unwrap().as_deref(),
            Some("1")
        );
        assert_eq!(
            s.setting(&format!("code_floor:{t}")).unwrap().as_deref(),
            Some("0")
        );
        // Neue Person im neuen Jahr bekommt K04
        s.add_people(t, &[p("Neu", "Nina")], date!(2027 - 08 - 20))
            .unwrap();
        s.assign_codes(t, date!(2027 - 09 - 01)).unwrap();
        let nina = s
            .course_codes(t, date!(2027 - 09 - 01))
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.first_name == "Nina")
            .unwrap();
        assert_eq!(nina.code, "K04");
        // Zweimal fortführen legt nichts doppelt an
        let (t2, n2) = s
            .continue_course(c.id, y2.id, "10b Deutsch", date!(2027 - 08 - 01))
            .unwrap();
        assert_eq!((t2, n2), (t, 0));
        assert_eq!(
            s.continuation_candidates(y2.id).unwrap()[0].continued_to,
            "10b Deutsch"
        );
        // Fach und Skala übernommen
        let c2 = s.courses(y2.id).unwrap();
        assert_eq!(c2[0].subject, "Deutsch");
        // Alte Lerngruppe unverändert
        assert_eq!(s.members(c.id, date!(2027 - 07 - 31)).unwrap().len(), 2);
    }
}
