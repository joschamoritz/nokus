//! Jahresnote Sek I und EF. Die Regeln je Land stehen bei `year_rule`; NRW (Notenbuch.md,
//! Abschnitt 3, „Zeugnisnote am Schuljahresende“):
//! Grundlage ist das 2. Halbjahr; die Gesamtentwicklung und die Zeugnisnote des 1. Halbjahres sind
//! zu berücksichtigen (§ 22 Abs. 2 APO-S I, VV 21.1.2; EF: § 9 Abs. 2–3 APO-GOSt).
//!
//! Umsetzung: Regler „Anteil 2. Halbjahr“ zwischen 1/2 und 2/3, **einmal je Lerngruppe von der
//! Lehrkraft gesetzt** (keine stille Voreinstellung). Der Rest ist die **gesetzte**
//! Halbjahresnote, nicht ihr Vorschlag. Die Jahresnote setzt die Lehrkraft.

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::grades::{self, Proposal, Template};
use crate::setup::{d, pd, pu, record};
use crate::store::Store;
use crate::CoreError;

pub const MIN_SHARE: f64 = 0.5;
pub const MAX_SHARE: f64 = 2.0 / 3.0;

/// Kleinster Anteil des 2. Halbjahres je Land. Hessen (§ 19 Abs. 1 VOGSV: der Leistungsstand am
/// Ende des Schuljahres „bildet den Schwerpunkt“) und Rheinland-Pfalz (§ 61 Abs. 6 ÜSchO:
/// „stärkere Berücksichtigung“ des 2. Halbjahres) verlangen ein spürbares Übergewicht des
/// 2. Halbjahres: ab 55 % (Nutzerentscheidung 09.12.2026). Sonst ab 1/2.
pub fn min_share(land: &str) -> f64 {
    if matches!(crate::laender::code(land).as_str(), "HE" | "RP") {
        0.55
    } else {
        MIN_SHARE
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct YearRow {
    pub person: Uuid,
    pub last_name: String,
    pub first_name: String,
    /// Gesetzte Note des 1. Halbjahres (Zeugnisnote)
    pub half1: Option<String>,
    /// 2. Halbjahr: gesetzte Note, sonst Vorschlag
    pub half2: Option<String>,
    pub half2_is_set: bool,
    pub proposal: Option<Proposal>,
    pub year_grade: Option<String>,
    pub explanation: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct YearOverview {
    /// Nur Sek I und EF; in der Q-Phase gilt das Halbjahresprinzip
    pub applicable: bool,
    /// Ob der Regler „Anteil 2. Halbjahr“ gilt (nicht in Bayern: Jahresfortgangsnote aus allen
    /// Leistungsnachweisen des Schuljahres, § 28 GSO)
    pub uses_share: bool,
    /// Kleinster zulässiger Anteil des 2. Halbjahres (`min_share`)
    pub min_share: f64,
    /// Anteil des 2. Halbjahres und Datum der Festlegung
    pub share: Option<(f64, Date)>,
    pub norm_title: String,
    pub norm_text: String,
    pub rows: Vec<YearRow>,
}

fn fmt2(v: f64) -> String {
    format!("{v:.2}").replace('.', ",")
}

fn pct(v: f64) -> String {
    format!("{:.0} %", v * 100.0)
}

impl Store {
    /// Anteil des 2. Halbjahres festlegen (`min_share` des Landes bis 2/3).
    pub fn set_year_share(
        &mut self,
        course: Uuid,
        share: f64,
        today: Date,
    ) -> Result<(), CoreError> {
        let min = min_share(&self.course_land(course)?);
        if !(min - 1e-9..=MAX_SHARE + 1e-9).contains(&share) {
            return Err(CoreError::Data(format!(
                "Der Anteil des 2. Halbjahres liegt zwischen {} und 2/3.",
                if min == MIN_SHARE {
                    "1/2".to_string()
                } else {
                    pct(min)
                }
            )));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "INSERT INTO year_share(course, share, set_on) VALUES (?1, ?2, ?3)
             ON CONFLICT(course) DO UPDATE SET share = excluded.share, set_on = excluded.set_on",
            params![course.to_string(), share, d(&today)],
        )?;
        record(
            &tx,
            &device,
            "year_share",
            &course,
            Some(&(share, d(&today))),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Jahresnote setzen (Notenskala mit Tendenz); `None` entfernt sie.
    pub fn set_year_grade(
        &mut self,
        course: Uuid,
        person: Uuid,
        value: Option<&str>,
    ) -> Result<(), CoreError> {
        let key = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("{course}{person}year").as_bytes(),
        );
        let device = self.device_id()?;
        let v = value.map(str::trim).filter(|v| !v.is_empty());
        if let Some(v) = v {
            if grades::parse_tendency(v).is_none() {
                return Err(CoreError::Data(format!("„{v}“ ist keine gültige Note.")));
            }
        }
        let tx = self.conn_mut().transaction()?;
        match v {
            None => {
                tx.execute(
                    "DELETE FROM year_grade WHERE course = ?1 AND person = ?2",
                    params![course.to_string(), person.to_string()],
                )?;
                record::<()>(&tx, &device, "year_grade", &key, None)?;
            }
            Some(v) => {
                tx.execute(
                    "INSERT INTO year_grade(course, person, value, set_at) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(course, person) DO UPDATE SET value = excluded.value, set_at = excluded.set_at",
                    params![course.to_string(), person.to_string(), v, OffsetDateTime::now_utc().to_string()],
                )?;
                record(&tx, &device, "year_grade", &key, Some(&v))?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Übersicht Jahresnote einer Lerngruppe.
    pub fn year_overview(&mut self, course: Uuid, today: Date) -> Result<YearOverview, CoreError> {
        let label: String = self.conn().query_row(
            "SELECT label FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        let land = self.course_land(course)?;
        let ef = crate::laender::stage(&self.land_and_label(course)?.0, &label)
            == crate::laender::Stage::Einfuehrung;
        let by = land == "BY";
        // Bayern, Baden-Württemberg, Sachsen und Schleswig-Holstein: Jahresnote aus allen
        // Leistungen des Schuljahres
        // Hamburg: Zeugnis am Ende der Jahrgangsstufen 6, 9 und 10 über das gesamte Schuljahr
        // (§ 9 Abs. 1 Satz 5, § 10 Abs. 1 Satz 3 APO-GrundStGy), in 5, 7 und 8 über das
        // vorangegangene Halbjahr, außer die Lehrerkonferenz verzichtet auf das
        // Halbjahreszeugnis (§ 9 Abs. 1 Satz 4, Abs. 2)
        let hh_grade: String = label
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let hh_whole = land == "HH" && matches!(hh_grade.as_str(), "6" | "9" | "10");
        let whole_year = by
            || land == "BW"
            || land == "SN"
            || land == "SH"
            || land == "TH"
            || land == "BB"
            || land == "BE"
            || land == "HB"
            || land == "MV"
            || land == "ST"
            || hh_whole;
        let (norm_title, norm_text) = if land == "MV" && ef {
            // Mecklenburg-Vorpommern, Einführungsphase (Jg. 10, Noten): Anteil der Klausuren nach
            // ihrer Zahl „im Schuljahr“ (§ 21 Abs. 4 APVO M-V), Gesamtnoten aus dem dezimalen
            // Notendurchschnitt (§ 15 Abs. 1)
            (
                "Mecklenburg-Vorpommern · § 15 Abs. 1, § 21 Abs. 4 APVO M-V".to_string(),
                "„Werden im Schuljahr in einem Unterrichtsfach mindestens drei Klausuren oder komplexe Leistungen eingebracht, gehen diese mit einem Anteil von 50 Prozent in die Gesamtbewertung ein. Bei zwei Klausuren oder komplexen Leistungen in einem Unterrichtsfach beträgt der Anteil 40 Prozent der Gesamtbewertung.“ Bei einer Klausur ist es ein Drittel (§ 21 Abs. 4 APVO M-V). Gesamtnoten werden aus den dezimalen Durchschnitten gebildet (§ 15 Abs. 1). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; den Anteil der Klausuren stellst du dort nach ihrer Zahl ein.".to_string(),
            )
        } else if land == "MV" {
            // Mecklenburg-Vorpommern: Schuljahreszeugnis über alle Leistungen des Schuljahres
            // (§ 14 Abs. 1 LeistBewVO M-V); Rundung nach § 14 Abs. 11
            (
                "Mecklenburg-Vorpommern · § 14 Abs. 1 und 11 LeistBewVO M-V".to_string(),
                "„Das Halbjahreszeugnis enthält das Ergebnis der bis dahin erreichten Leistungsbewertung. Das Schuljahreszeugnis enthält die abschließende Leistungsbewertung aller Leistungen des Schuljahres.“ (§ 14 Abs. 1 LeistBewVO M-V) Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres. Gesamtnoten werden aus dem dezimalen Durchschnitt gebildet; bei einer Fünf nach dem Komma darfst du „unter Berücksichtigung der Lernentwicklung“ abrunden (§ 14 Abs. 11).".to_string(),
            )
        } else if land == "ST" && ef {
            // Sachsen-Anhalt, Einführungsphase (Jg. 10, Noten): Halbjahres- und Jahreszeugnis
            // (§ 7 Abs. 1 OberStV); Zeugnisnote aus allen Noten unter Berücksichtigung der
            // Leistungsentwicklung im Verlaufe des Schuljahres (RdErl. Leistungsbewertung Nr. 8.1)
            (
                "Sachsen-Anhalt · Nr. 8.1 und 8.2 RdErl. Leistungsbewertung, § 7 Abs. 1 OberStV".to_string(),
                "„Zur Bildung der Zeugnisnoten werden alle Noten eines Faches unter Berücksichtigung der jeweiligen Notentendenz sowie der Leistungsentwicklung im Verlaufe des Schuljahres und der Schwerpunkte der Leistungsfeststellung zu einer Note zusammengefasst.“ (Nr. 8.1 RdErl. Leistungsbewertung) „In der Einführungsphase werden ein Halbjahreszeugnis und ein Jahreszeugnis erstellt.“ (§ 7 Abs. 1 OberStV) Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; den Anteil der Klassenarbeiten (25 bis 40 %, Nr. 4.1.10) beschließt die Fachkonferenz.".to_string(),
            )
        } else if land == "ST" {
            // Sachsen-Anhalt: Jahresnoten auf der Grundlage der Leistungen und der
            // Leistungsentwicklung während des gesamten Schuljahres (§ 2 Abs. 2 VersetzVO)
            (
                "Sachsen-Anhalt · § 2 Abs. 2 VersetzVO, Nr. 8.1 RdErl. Leistungsbewertung".to_string(),
                "„Grundlage für eine Versetzungsentscheidung sind die erteilten Jahresnoten auf der Grundlage der Leistungen und Leistungsentwicklung der Schülerin oder des Schülers während des gesamten Schuljahres in den versetzungsrelevanten Fächern und Lernbereichen.“ (§ 2 Abs. 2 VersetzVO) Zur Bildung der Zeugnisnoten werden alle Noten eines Faches „unter Berücksichtigung der jeweiligen Notentendenz sowie der Leistungsentwicklung im Verlaufe des Schuljahres“ zusammengefasst (Nr. 8.1 RdErl. Leistungsbewertung). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres.".to_string(),
            )
        } else if land == "HB" {
            // Bremen: Zeugnis am Ende des Schuljahres über das abgelaufene Schuljahr (§ 8 Abs. 1
            // Zeugnisverordnung); Versetzung aufgrund der im gesamten Schuljahr erbrachten
            // Leistungen (§ 10 Abs. 1 GymVO). Die Einführungsphase hat halbjährliche Zeugnisse
            // mit Punkten (§ 21 Abs. 1) und erscheint hier nicht.
            (
                "Bremen · § 8 Abs. 1, § 3 Abs. 3 Zeugnisverordnung".to_string(),
                "„Zum Ende eines jeden Schuljahres erhalten die Schülerinnen und Schüler und deren Erziehungsberechtigte ein Zeugnis … über den Leistungsstand und die Lernentwicklung im abgelaufenen Schuljahr“ (§ 8 Abs. 1 Zeugnisverordnung). Die Leistungsbeurteilung „bezieht sich auf die gesamte Lernentwicklung“ (§ 3 Abs. 3). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; ein festes Verhältnis gibt es nicht, die Grundsätze legt das Gesamtkonzept der Schule fest (§ 4 Abs. 1 GymVO).".to_string(),
            )
        } else if hh_whole {
            (
                "Hamburg · § 10 Abs. 1 APO-GrundStGy".to_string(),
                "In den Jahrgangsstufen 9 und 10 ist „Beurteilungsgrundlage für das Zeugnis am Ende des zweiten Halbjahres … das gesamte Schuljahr“ (§ 10 Abs. 1 Satz 3 APO-GrundStGy); ebenso am Ende der Jahrgangsstufe 6 (§ 9 Abs. 1 Satz 5). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres.".to_string(),
            )
        } else if land == "HH" {
            (
                "Hamburg · § 9 Abs. 1 und 2 APO-GrundStGy".to_string(),
                "In den Jahrgangsstufen 5, 7 und 8 ist „Beurteilungsgrundlage … das jeweils vorangegangene Schulhalbjahr“ (§ 9 Abs. 1 Satz 4 APO-GrundStGy): Das Zeugnis am Schuljahresende ist die Note des 2. Halbjahres, eine Jahresnote gibt es nicht. Hat die Lehrerkonferenz auf das Zeugnis zum ersten Halbjahr verzichtet, ist das gesamte Schuljahr Grundlage (§ 9 Abs. 2 Satz 2); dann setzt du die Note aus beiden Halbjahren selbst fest.".to_string(),
            )
        } else if land == "BE" && ef {
            // Berlin, Einführungsphase am Gymnasium (Jg. 10): Jahrgangsnote (§ 15 Abs. 4 Satz 3
            // VO-GO), gleichlautend mit § 20 Abs. 5 Sek I-VO
            (
                "Berlin · § 15 Abs. 4 VO-GO".to_string(),
                "„Am Ende der Einführungsphase werden der Zeugnisnote die Leistungen des gesamten Schuljahres unter besonderer Berücksichtigung der Lern-, Leistungs- und Kompetenzentwicklung zugrunde gelegt (Jahrgangsnote)“ (§ 15 Abs. 4 Satz 3 VO-GO). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; die Entwicklung berücksichtigst du beim Festsetzen der Note.".to_string(),
            )
        } else if land == "BE" {
            // Berlin: Jahrgangsnote aus den Leistungen des gesamten Schuljahres (§ 20 Abs. 5
            // Sek I-VO)
            (
                "Berlin · § 20 Abs. 5 Sek I-VO".to_string(),
                "„Im zweiten Schulhalbjahr werden der Zeugnisnote die Leistungen des gesamten Schuljahres unter besonderer Berücksichtigung der Lern-, Leistungs- und Kompetenzentwicklung zugrunde gelegt (Jahrgangsnote).“ (§ 20 Abs. 5 Satz 2 Sek I-VO) Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; die Entwicklung berücksichtigst du beim Festsetzen der Note.".to_string(),
            )
        } else if land == "BB" {
            // Brandenburg: Jahresnote aus den Leistungen des gesamten Schuljahres, das zweite
            // Halbjahr besonders berücksichtigt (§ 13 Abs. 6 Sek I-V); Jg. 10 ist Sek I
            (
                "Brandenburg · § 13 Abs. 6 Sek I-V".to_string(),
                "„Am Ende des Schuljahres erfolgt die abschließende Leistungsbewertung in einem Fach oder Lernbereich, indem die Leistungen des gesamten Schuljahres zugrunde gelegt werden (Jahresnote). Dabei sind die Leistungen und Leistungsentwicklung der Schülerin oder des Schülers im Verlauf des zweiten Schulhalbjahres besonders zu berücksichtigen.“ (§ 13 Abs. 6 Sek I-V) Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; die besondere Berücksichtigung des zweiten Halbjahres ist deine pädagogische Entscheidung beim Festsetzen der Note.".to_string(),
            )
        } else if land == "TH" {
            // Thüringen: Bewertung der „gesamten während eines Schuljahres“ erbrachten Leistungen
            // (§ 48 Abs. 2 ThürSchulG, § 59 Abs. 1 ThürSchulO); gilt auch in der
            // Einführungsphase (Klasse 10), Punkte erst in der Qualifikationsphase (§ 74 Abs. 1)
            (
                "Thüringen · § 48 Abs. 2 ThürSchulG, § 60 Abs. 3 ThürSchulO".to_string(),
                "Bewertet werden „die gesamten während eines Schuljahres … erbrachten Leistungen“, und „Zwischennoten werden nicht erteilt.“ (§ 48 Abs. 2 ThürSchulG) Die Zeugnisnoten werden „aufgrund der Einzelnoten für schriftliche, mündliche und praktische Leistungsnachweise in pädagogischer Verantwortung festgesetzt“ (§ 60 Abs. 3 ThürSchulO). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; Art, Zahl und Gewichtung der Leistungsnachweise legt die Fachkonferenz fest (§ 58 Abs. 1 ThürSchulO).".to_string(),
            )
        } else if land == "SH" && ef {
            // Schleswig-Holstein, Einführungsphase: Ganzjahresnote (§ 11 Abs. 1 OAPVO)
            (
                "Schleswig-Holstein · § 11 Abs. 1 und 3 OAPVO".to_string(),
                "„Am Ende der Einführungsphase wird eine Ganzjahresnote erteilt.“ (§ 11 Abs. 1 OAPVO) Grundlage sind die Unterrichtsbeiträge, die Klassenarbeiten und die gleichwertigen Leistungen, „wobei die Unterrichtsbeiträge den Ausschlag geben“ (§ 11 Abs. 3 OAPVO). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; die Note mit Tendenz entspricht dem Punktwert (§ 11 Abs. 2 OAPVO).".to_string(),
            )
        } else if land == "SH" {
            // Schleswig-Holstein: Zeugnis am Ende des Schuljahres über die Leistungen des
            // gesamten Schuljahres (§ 1 Abs. 2 ZVO); Zwischennoten sind unzulässig (§ 4 Abs. 2).
            (
                "Schleswig-Holstein · § 1 Abs. 2, § 4 Abs. 2 ZVO".to_string(),
                "„Das Zeugnis am Ende des Schuljahres wird unter Berücksichtigung der Leistungen des gesamten Schuljahres erteilt, soweit nicht in den Schulart- oder Prüfungsverordnungen hierzu abweichende Regelungen getroffen werden.“ (§ 1 Abs. 2 ZVO) Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres. „Zwischennoten sind nicht zulässig.“ (§ 4 Abs. 2 ZVO) Ins Zeugnis gehört eine ganze Note.".to_string(),
            )
        } else if land == "SN" {
            // Sachsen: Note über „die gesamten während eines Schuljahres“ erbrachten Leistungen (§ 25 Abs. 1);
            // in Kl. 5–9 ist die Halbjahresinformation nur eine Mitteilung an die Eltern.
            (
                "Sachsen · § 25 Abs. 1, § 32 Abs. 4 SOGYA".to_string(),
                "„Die einzelnen schriftlichen, mündlichen und praktischen Leistungsnachweise sowie die gesamten während eines Schuljahres in den einzelnen Fächern erbrachten Leistungen werden in den Klassenstufen 5 bis 10 mit folgenden Noten bewertet: …“ (§ 25 Abs. 1 SOGYA) Jahreszeugnisse dokumentieren den „erreichten Entwicklungs- und Leistungsstand am Ende eines Schuljahres“ (§ 32 Abs. 4 SOGYA). Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; die Gewichtung hat die Fachkonferenz beschlossen und du hast sie zu Beginn bekanntgegeben (§ 24 Abs. 6 SOGYA).".to_string(),
            )
        } else if land == "BW" {
            // Baden-Württemberg: Jahreszeugnis über die Leistungen „während des ganzen
            // Schuljahres“; die Halbjahresinformation ist kein Zeugnis.
            (
                "Baden-Württemberg · § 3 Abs. 1, § 7 Abs. 2 NVO".to_string(),
                "„Für jedes Schuljahr erhalten die Schülerinnen und Schüler, soweit nichts Abweichendes bestimmt ist, ein Zeugnis über ihre Leistungen in den einzelnen Unterrichtsfächern während des ganzen Schuljahres (Jahreszeugnis).“ (§ 3 Abs. 1 NVO) „Die Bildung der Note in einem Unterrichtsfach ist eine pädagogisch-fachliche Gesamtwertung der von der Schülerin oder dem Schüler im Beurteilungszeitraum erbrachten Leistungen.“ (§ 7 Abs. 2 NVO) Gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres; die Gewichtung hast du zu Beginn bekanntgegeben (§ 7 Abs. 1 NVO).".to_string(),
            )
        } else if by {
            // Bayern: Jahresfortgangsnote aus allen Leistungsnachweisen des Schuljahres, kein
            // Halbjahresanteil. Gerechnet wird im Notenbaum des 2. Halbjahres.
            (
                "Bayern · § 28 Abs. 1 GSO, Art. 52 Abs. 3 BayEUG".to_string(),
                "„In Fächern mit Schulaufgaben wird die Jahresfortgangsnote aus einer Gesamtnote für die großen Leistungsnachweise und aus einer Gesamtnote für die kleinen Leistungsnachweise gebildet. … In Fächern mit zwei Schulaufgaben stehen die Gesamtnoten grundsätzlich im Verhältnis 1:1. In Fächern mit mehr als zwei Schulaufgaben stehen die Gesamtnoten grundsätzlich im Verhältnis 2:1.“ Die Jahresnote entsteht aus allen Leistungsnachweisen des Schuljahres; gerechnet wird über beide Halbjahre im Notenbaum des 2. Halbjahres. Die Gesamtleistung bewertet die Lehrkraft „in pädagogischer Verantwortung“ (Art. 52 Abs. 3 BayEUG).".to_string(),
            )
        } else if land == "HE" {
            // Hessen: ganzes Schuljahr, Schwerpunkt auf dem Leistungsstand am Ende – also ein
            // Anteil des 2. Halbjahres über 1/2 (Regler wie in NRW).
            (
                "Hessen · § 19 Abs. 1 VOGSV, § 74 Abs. 2 HSchG".to_string(),
                "„Fachnoten, die zum Ende eines Schuljahres erteilt werden, sind die Leistungen der Schülerin oder des Schülers des gesamten Schuljahres unter Berücksichtigung der individuellen Lernentwicklung zugrunde zu legen, wobei der erreichte Leistungsstand am Ende des Schuljahres den Schwerpunkt bildet (§ 74 Abs. 2 Hessisches Schulgesetz).“ (§ 19 Abs. 1 VOGSV) Ein Anteil des 2. Halbjahres über 1/2 entspricht dem Schwerpunkt am Ende.".to_string(),
            )
        } else if land == "RP" {
            // Rheinland-Pfalz: ganzes Schuljahr, stärkere Berücksichtigung des 2. Halbjahres –
            // also ein Anteil über 1/2 (Regler wie in NRW).
            (
                "Rheinland-Pfalz · § 61 Abs. 6 ÜSchO".to_string(),
                "„Die Zeugnisnoten des Jahreszeugnisses werden aufgrund der Leistungen im gesamten Schuljahr unter stärkerer Berücksichtigung der Leistungen im zweiten Schulhalbjahr festgelegt.“ Ein Anteil des 2. Halbjahres über 1/2 entspricht dem Wortlaut.".to_string(),
            )
        } else if land == "SL" {
            // Saarland: ganzes Schuljahr, die zweite Hälfte „besonders zu berücksichtigen“ –
            // also ein Anteil über 1/2 (Regler wie in NRW).
            (
                "Saarland · § 6 Abs. 3 GymZeugnO".to_string(),
                "„Die Noten des Jahreszeugnisses werden aufgrund der Entwicklung der Leistungen während des Schuljahres ermittelt. Wird ein Fach in beiden Halbjahren des Schuljahres unterrichtet, sind zur Ermittlung der Note des Jahreszeugnisses die Leistungen während der zweiten Hälfte des Schuljahres besonders zu berücksichtigen.“ Ein Anteil des 2. Halbjahres über 1/2 entspricht dem Wortlaut.".to_string(),
            )
        } else if land == "NI" {
            // Niedersachsen: Berichtszeitraum ist das ganze Schuljahr, nicht vorrangig das
            // 2. Halbjahr; ein Anteil von 1/2 entspricht dem Wortlaut am ehesten.
            (
                "Niedersachsen · AbSZRdErl Nr. 3.1, § 4 Abs. 1 WeSchVO".to_string(),
                "„Berichtszeitraum der am Ende eines Schuljahres angegebenen Zeugnisnoten ist das gesamte Schuljahr; … Einzelne Lernkontrollen dürfen kein unangemessenes Gewicht bei der Erteilung der Zeugnisnoten erhalten; … Bei positiver Entwicklung der Leistungen ist im Zweifelsfall die für die Schülerin oder den Schüler bessere Note zu erteilen.“ Ein Anteil des 2. Halbjahres von 1/2 entspricht dem Wortlaut am ehesten.".to_string(),
            )
        } else if ef {
            (
                "NRW · § 9 Abs. 2 und 3 APO-GOSt".to_string(),
                "„Die Gesamtentwicklung der Schülerin oder des Schülers während des ganzen Schuljahres und die Zeugnisnote im ersten Schulhalbjahr sind zu berücksichtigen.“ Grundlage sind die Leistungen „im zweiten Halbjahr der Einführungsphase seit der letzten Zeugniserteilung“.".to_string(),
            )
        } else {
            (
                "NRW · § 22 Abs. 2 APO-S I".to_string(),
                "„Die Entscheidung der Versetzungskonferenz beruht auf den Leistungen … im zweiten Schulhalbjahr. Die Gesamtentwicklung während des ganzen Schuljahres und die Zeugnisnote im ersten Schulhalbjahr sind zu berücksichtigen.“".to_string(),
            )
        };
        let b2 = self.gradebook_peek(course, 2, 0, today)?;
        let applicable = matches!(
            b2.template,
            Template::DeutschSek1 | Template::GeschichteSek1
        ) && (land != "HH" || hh_whole);
        let b1 = self.gradebook(course, 1, 0, today)?;
        let share: Option<(f64, Date)> = self
            .conn()
            .query_row(
                "SELECT share, set_on FROM year_share WHERE course = ?1",
                [course.to_string()],
                |r| Ok((r.get::<_, f64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(s, on)| pd(&on).map(|d| (s, d)))
            .transpose()?
            // ein früher festgelegter Anteil unter dem Mindestwert des Landes zählt mit diesem
            .map(|(s, d)| (s.max(min_share(&land)), d));
        let mut year: std::collections::HashMap<Uuid, String> = std::collections::HashMap::new();
        {
            let mut st = self
                .conn()
                .prepare("SELECT person, value FROM year_grade WHERE course = ?1")?;
            let rows = st.query_map([course.to_string()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (p, v) = row?;
                year.insert(pu(&p)?, v);
            }
        }
        let key = self.grading_key(course)?;
        let (mut whole, unmapped) = if whole_year && applicable {
            let (evs, unmapped) = self.year_evaluations(course, today)?;
            (
                evs.into_iter().collect::<std::collections::HashMap<_, _>>(),
                unmapped,
            )
        } else {
            (std::collections::HashMap::new(), 0)
        };
        let mut rows = Vec::new();
        for r in &b2.rows {
            let here1 = b1.rows.iter().find(|x| x.person_id == r.person_id);
            // Erst im 2. Halbjahr gekommen (Wechsel zum Halbjahr): Halbjahresnote der alten Gruppe
            let elsewhere = if here1.is_none() {
                self.half1_elsewhere(course, r.person_id, today)?
            } else {
                None
            };
            let half1 = here1
                .and_then(|x| x.set_grade.clone())
                .or_else(|| elsewhere.as_ref().map(|(_, g, _)| g.clone()));
            let h2_set = r
                .set_grade
                .as_deref()
                .and_then(|g| grades::score_value(g, b2.scale, &key));
            let h2 = h2_set.or(r.evaluation.value);
            let h1 = half1.as_deref().and_then(grades::parse_tendency);
            let mut explanation = Vec::new();
            if let Some((label, g, _)) = &elsewhere {
                explanation.push(format!(
                    "Halbjahreszeugnis {g} aus {label} (Wechsel zum Halbjahr)"
                ));
            }
            let proposal = if whole_year {
                match whole
                    .remove(&r.person_id)
                    .and_then(|ev| ev.value.map(|v| (v, ev.explanation)))
                {
                    Some((v, lines)) => {
                        explanation.push(format!(
                            "Alle Leistungsnachweise des Schuljahres (beide Halbjahre): {}",
                            fmt2(v)
                        ));
                        explanation.extend(lines);
                        if unmapped > 0 {
                            explanation.push(format!(
                                "{unmapped} Leistung(en) des 1. Halbjahres ohne gleichnamigen Bereich im 2. Halbjahr – nicht eingerechnet"
                            ));
                        }
                        Some(grades::propose_tendency(v))
                    }
                    None => {
                        explanation.push("Noch keine Leistungsnachweise im Schuljahr".into());
                        None
                    }
                }
            } else {
                match (share, h1, h2) {
                    (Some((s, on)), Some(a), Some(b)) => {
                        let v = s * b + (1.0 - s) * a;
                        explanation.push(format!(
                            "2. Halbjahr {} ({}) × {} + Halbjahreszeugnis {} × {} = {}",
                            fmt2(b),
                            if h2_set.is_some() {
                                "gesetzt"
                            } else {
                                "Vorschlag"
                            },
                            pct(s),
                            fmt2(a),
                            pct(1.0 - s),
                            fmt2(v)
                        ));
                        explanation.push(format!(
                            "Anteil von dir festgelegt am {}.{}.{}",
                            on.day(),
                            on.month() as u8,
                            on.year()
                        ));
                        Some(grades::propose_tendency(v))
                    }
                    (None, _, _) => {
                        explanation.push("Anteil des 2. Halbjahres noch nicht festgelegt".into());
                        None
                    }
                    (_, None, _) => {
                        explanation.push("Halbjahresnote (1. Halbjahr) nicht gesetzt".into());
                        None
                    }
                    (_, _, None) => {
                        explanation.push("2. Halbjahr noch ohne Wert".into());
                        None
                    }
                }
            };
            rows.push(YearRow {
                person: r.person_id,
                last_name: r.last_name.clone(),
                first_name: r.first_name.clone(),
                half1,
                half2: h2.map(|v| {
                    r.set_grade
                        .clone()
                        .unwrap_or_else(|| grades::tendency_label(v))
                }),
                half2_is_set: h2_set.is_some(),
                proposal,
                year_grade: year.remove(&r.person_id),
                explanation,
            });
        }
        Ok(YearOverview {
            applicable,
            uses_share: !whole_year,
            min_share: min_share(&land),
            share,
            norm_title,
            norm_text,
            rows,
        })
    }

    // ------------------------------------------------------------ Quartalsrückmeldung

    /// Vermerkt, dass die Quartalsrückmeldung gegeben wurde (§ 13 Abs. 3 APO-GOSt); `None` nimmt zurück.
    pub fn set_feedback_given(
        &mut self,
        course: Uuid,
        half: u8,
        person: Uuid,
        on: Option<Date>,
    ) -> Result<(), CoreError> {
        let key = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("{course}{half}{person}fb").as_bytes(),
        );
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        match on {
            None => {
                tx.execute(
                    "DELETE FROM feedback_given WHERE course = ?1 AND half = ?2 AND person = ?3",
                    params![course.to_string(), half, person.to_string()],
                )?;
                record::<()>(&tx, &device, "feedback_given", &key, None)?;
            }
            Some(day) => {
                tx.execute(
                    "INSERT INTO feedback_given(course, half, person, given_on) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(course, half, person) DO UPDATE SET given_on = excluded.given_on",
                    params![course.to_string(), half, person.to_string(), d(&day)],
                )?;
                record(&tx, &device, "feedback_given", &key, Some(&d(&day)))?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Person → Datum der Quartalsrückmeldung im Halbjahr.
    pub fn feedback_given(
        &self,
        course: Uuid,
        half: u8,
    ) -> Result<std::collections::HashMap<Uuid, Date>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT person, given_on FROM feedback_given WHERE course = ?1 AND half = ?2",
        )?;
        let rows = st.query_map(params![course.to_string(), half], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (p, on) = row?;
            out.insert(pu(&p)?, pd(&on)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grades::{NodeKind, Scale, ScoreStatus};
    use crate::setup::ImportPerson;
    use time::macros::date;

    #[test]
    fn niedersachsen_ganzes_schuljahr() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[4; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NI",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        let e = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        let today = date!(2027 - 06 - 20);
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable);
        assert!(o.norm_title.contains("AbSZRdErl Nr. 3.1"));
        // Einführungsphase in Punkten: Halbjahresprinzip wie in der Oberstufe
        assert!(!s.year_overview(e.id, today).unwrap().applicable);
    }

    #[test]
    fn bayern_jahresfortgangsnote_aus_beiden_halbjahren() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[6; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BY",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 15)).unwrap();
        let c = s.create_course(y.id, "7a Deutsch", "", "", "").unwrap();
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
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 06 - 20);
        let node = |s: &mut Store, half: u8| {
            s.gradebook(c.id, half, 0, today)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let n1 = node(&mut s, 1);
        let n2 = node(&mut s, 2);
        let sa1 = s
            .add_assessment(n1, "SA 1", date!(2026 - 11 - 10), Scale::GradesTendency)
            .unwrap();
        let sa2 = s
            .add_assessment(n2, "SA 2", date!(2027 - 05 - 10), Scale::GradesTendency)
            .unwrap();
        s.set_score(sa1, anna, "2", ScoreStatus::Value).unwrap();
        s.set_score(sa2, anna, "4", ScoreStatus::Value).unwrap();

        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 28 Abs. 1 GSO"));
        let r = &o.rows[0];
        // beide Schulaufgaben zählen gleich: (2 + 4) / 2 = 3,0
        assert_eq!(r.proposal.as_ref().unwrap().label, "3");
        assert!(r.explanation[0].contains("beide Halbjahre"));
        // ohne gesetzte Halbjahresnote und ohne Regler trotzdem ein Vorschlag
        assert!(r.half1.is_none() && o.share.is_none());

        // Oberstufe 12/13: Halbjahresleistungen, keine Jahresnote
        let q = s.create_course(y.id, "Q12 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn baden_wuerttemberg_jahreszeugnis_ueber_das_ganze_schuljahr() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[7; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "8b Deutsch", "", "", "").unwrap();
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
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 06 - 20);
        let node = |s: &mut Store, half: u8| {
            s.gradebook(c.id, half, 0, today)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let n1 = node(&mut s, 1);
        let n2 = node(&mut s, 2);
        let k1 = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 10), Scale::GradesTendency)
            .unwrap();
        let k2 = s
            .add_assessment(n2, "KA 2", date!(2027 - 05 - 10), Scale::GradesTendency)
            .unwrap();
        s.set_score(k1, anna, "1", ScoreStatus::Value).unwrap();
        s.set_score(k2, anna, "3", ScoreStatus::Value).unwrap();

        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 3 Abs. 1, § 7 Abs. 2 NVO"));
        assert_eq!(o.rows[0].proposal.as_ref().unwrap().label, "2");

        // Jahrgangsstufe J1: Punkte, keine Jahresnote
        let q = s.create_course(y.id, "J1 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn sachsen_jahresnote_ueber_das_ganze_schuljahr() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[8; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "SN",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 08)).unwrap();
        let c = s.create_course(y.id, "7a Deutsch", "", "", "").unwrap();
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
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 06 - 20);
        let node = |s: &mut Store, half: u8| {
            s.gradebook(c.id, half, 0, today)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let n1 = node(&mut s, 1);
        let n2 = node(&mut s, 2);
        let k1 = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 10), Scale::GradesTendency)
            .unwrap();
        let k2 = s
            .add_assessment(n2, "KA 2", date!(2027 - 05 - 10), Scale::GradesTendency)
            .unwrap();
        s.set_score(k1, anna, "1", ScoreStatus::Value).unwrap();
        s.set_score(k2, anna, "3", ScoreStatus::Value).unwrap();

        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 25 Abs. 1, § 32 Abs. 4 SOGYA"));
        assert_eq!(o.rows[0].proposal.as_ref().unwrap().label, "2");

        // Jahrgangsstufe 11: Qualifikationsphase mit Punkten, keine Jahresnote
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn schleswig_holstein_jahresnote_und_ganzjahresnote_der_einfuehrungsphase() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[9; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "SH",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        for (label, title) in [
            ("7a Deutsch", "§ 1 Abs. 2, § 4 Abs. 2 ZVO"),
            ("11 Deutsch", "§ 11 Abs. 1 und 3 OAPVO"),
        ] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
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
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let node = |s: &mut Store, half: u8| {
                s.gradebook(c.id, half, 0, today)
                    .unwrap()
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Assessments)
                    .unwrap()
                    .id
            };
            let n1 = node(&mut s, 1);
            let n2 = node(&mut s, 2);
            let k1 = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 10), Scale::GradesTendency)
                .unwrap();
            let k2 = s
                .add_assessment(n2, "KA 2", date!(2027 - 05 - 10), Scale::GradesTendency)
                .unwrap();
            s.set_score(k1, anna, "1", ScoreStatus::Value).unwrap();
            s.set_score(k2, anna, "3", ScoreStatus::Value).unwrap();
            let o = s.year_overview(c.id, today).unwrap();
            assert!(o.applicable && !o.uses_share, "{label}");
            assert!(o.norm_title.contains(title), "{label}");
            assert_eq!(o.rows[0].proposal.as_ref().unwrap().label, "2");
        }
        // Qualifikationsphase: keine Jahresnote
        let q = s.create_course(y.id, "12 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn thueringen_jahresnote_ueber_das_ganze_schuljahr() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[12; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "TH",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        // 10 ist Einführungsphase mit Noten (§ 74 Abs. 1 ThürSchulO: Punkte erst ab 11)
        for label in ["7a Deutsch", "10 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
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
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let node = |s: &mut Store, half: u8| {
                s.gradebook(c.id, half, 0, today)
                    .unwrap()
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Assessments)
                    .unwrap()
                    .id
            };
            let n1 = node(&mut s, 1);
            let n2 = node(&mut s, 2);
            let k1 = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 10), Scale::GradesTendency)
                .unwrap();
            let k2 = s
                .add_assessment(n2, "KA 2", date!(2027 - 05 - 10), Scale::GradesTendency)
                .unwrap();
            s.set_score(k1, anna, "1", ScoreStatus::Value).unwrap();
            s.set_score(k2, anna, "3", ScoreStatus::Value).unwrap();
            let o = s.year_overview(c.id, today).unwrap();
            assert!(o.applicable && !o.uses_share, "{label}");
            assert!(o.norm_title.contains("§ 60 Abs. 3 ThürSchulO"), "{label}");
            assert_eq!(o.rows[0].proposal.as_ref().unwrap().label, "2");
        }
        // Qualifikationsphase: Kurshalbjahre, keine Jahresnote
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn brandenburg_jahresnote_ueber_das_ganze_schuljahr() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("b.db"), &[13; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BB",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        let c = s.create_course(y.id, "10 Deutsch", "", "", "").unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 13 Abs. 6 Sek I-V"));
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn berlin_jahrgangsnote_sek_i_und_einfuehrungsphase() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("be.db"), &[14; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BE",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        let c = s.create_course(y.id, "8b Deutsch", "", "", "").unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 20 Abs. 5 Sek I-VO"));
        let e = s.create_course(y.id, "10 Deutsch", "", "", "").unwrap();
        let oe = s.year_overview(e.id, today).unwrap();
        assert!(oe.applicable && oe.norm_title.contains("§ 15 Abs. 4 VO-GO"));
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn hamburg_ganzes_jahr_nur_in_6_9_und_10() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("hh.db"), &[15; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "HH",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        for label in ["9b Deutsch", "10 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            let o = s.year_overview(c.id, today).unwrap();
            assert!(o.applicable && !o.uses_share, "{label}");
            assert!(o.norm_title.contains("§ 10 Abs. 1 APO-GrundStGy"));
        }
        let c = s.create_course(y.id, "8a Deutsch", "", "", "").unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(!o.applicable && o.norm_title.contains("§ 9 Abs. 1 und 2"));
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn bremen_ganzes_schuljahr_in_der_sek_i() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("hb.db"), &[16; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "HB",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        let c = s.create_course(y.id, "7a Deutsch", "", "", "").unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 8 Abs. 1"));
        // Einführungsphase (Jg. 10) mit Punkten, Qualifikationsphase: keine Jahresnote
        for label in ["10 Deutsch", "11 Deutsch"] {
            let e = s.create_course(y.id, label, "", "", "").unwrap();
            assert!(!s.year_overview(e.id, today).unwrap().applicable, "{label}");
        }
    }

    #[test]
    fn mecklenburg_vorpommern_ganzes_schuljahr_bis_zur_einfuehrungsphase() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("mv.db"), &[17; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "MV",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        let c = s.create_course(y.id, "8b Deutsch", "", "", "").unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 14 Abs. 1 und 11 LeistBewVO M-V"));
        // Einführungsphase mit Noten: Klausuranteil nach Zahl im Schuljahr (§ 21 Abs. 4 APVO M-V)
        let e = s.create_course(y.id, "10 Deutsch", "", "", "").unwrap();
        let o = s.year_overview(e.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 21 Abs. 4 APVO M-V"));
        // Qualifikationsphase mit Punkten: keine Jahresnote
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn sachsen_anhalt_ganzes_schuljahr_bis_zur_einfuehrungsphase() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("st.db"), &[23; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "ST",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let today = date!(2027 - 06 - 20);
        let c = s.create_course(y.id, "7b Deutsch", "", "", "").unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 2 Abs. 2 VersetzVO"));
        let e = s.create_course(y.id, "10 Deutsch", "", "", "").unwrap();
        let o = s.year_overview(e.id, today).unwrap();
        assert!(o.applicable && !o.uses_share);
        assert!(o.norm_title.contains("§ 7 Abs. 1 OberStV"));
        let q = s.create_course(y.id, "11 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);
    }

    #[test]
    fn hessen_schwerpunkt_am_ende_mit_regler() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[11; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "HE",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "8b Deutsch", "", "", "").unwrap();
        let today = date!(2027 - 06 - 20);
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && o.uses_share);
        assert!(o.norm_title.contains("§ 19 Abs. 1 VOGSV"));
        // Schwerpunkt am Ende: Regler ab 55 % (Nutzerentscheidung 09.12.2026)
        assert_eq!(o.min_share, 0.55);
        assert!(s.set_year_share(c.id, 0.5, today).is_err());
        s.set_year_share(c.id, 0.55, today).unwrap();
        // ein alter Anteil von 50 % zählt mit 55 %
        s.conn()
            .execute("UPDATE year_share SET share = 0.5", [])
            .unwrap();
        assert_eq!(s.year_overview(c.id, today).unwrap().share.unwrap().0, 0.55);
        // Einführungsphase mit Punkten: keine Jahresnote
        let e = s.create_course(y.id, "E1 Deutsch", "", "", "").unwrap();
        assert!(!s.year_overview(e.id, today).unwrap().applicable);
        // Rheinland-Pfalz: stärkere Berücksichtigung des 2. Halbjahres (§ 61 Abs. 6 ÜSchO)
        s.conn()
            .execute("UPDATE school_year SET land = 'RP'", [])
            .unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && o.uses_share);
        assert!(o.norm_title.contains("§ 61 Abs. 6 ÜSchO"));
        assert_eq!(o.min_share, 0.55);
        // Saarland: zweite Hälfte besonders zu berücksichtigen (§ 6 Abs. 3 GymZeugnO)
        s.conn()
            .execute("UPDATE school_year SET land = 'SL'", [])
            .unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && o.uses_share);
        assert!(o.norm_title.contains("§ 6 Abs. 3 GymZeugnO"));
        assert_eq!(o.min_share, 0.5);
    }

    #[test]
    fn jahresnote_mit_regler() {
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
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let today = date!(2027 - 06 - 20);

        // Ohne Anteil, ohne Halbjahresnote: kein Vorschlag, aber Hinweis
        let o = s.year_overview(c.id, today).unwrap();
        assert!(o.applicable && o.share.is_none());
        assert!(o.rows[0].proposal.is_none());
        assert!(o.norm_title.contains("§ 22 Abs. 2 APO-S I"));

        s.set_grade(c.id, 1, anna, Some("3")).unwrap(); // Halbjahreszeugnis 3
        let b2 = s.gradebook(c.id, 2, 0, today).unwrap();
        let node = b2
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(node, "KA 3", date!(2027 - 05 - 01), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "2", ScoreStatus::Value).unwrap(); // 2. Hj. 2,0 (Vorschlag)

        assert!(s.set_year_share(c.id, 0.4, today).is_err());
        assert!(s.set_year_share(c.id, 0.7, today).is_err());
        s.set_year_share(c.id, 0.6, today).unwrap();
        let o = s.year_overview(c.id, today).unwrap();
        let r = &o.rows[0];
        // 0,6 × 2,0 + 0,4 × 3,0 = 2,4 → 2−
        assert_eq!(r.proposal.as_ref().unwrap().label, "2\u{2212}");
        assert!(r.explanation[0].contains("× 60 %"));
        assert!(!r.half2_is_set);

        assert!(s.set_year_grade(c.id, anna, Some("x")).is_err());
        s.set_year_grade(c.id, anna, Some("2-")).unwrap();
        assert_eq!(
            s.year_overview(c.id, today).unwrap().rows[0]
                .year_grade
                .as_deref(),
            Some("2-")
        );

        // Q-Phase: nicht anwendbar
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        assert!(!s.year_overview(q.id, today).unwrap().applicable);

        // Quartalsrückmeldung
        s.set_feedback_given(q.id, 1, anna, Some(date!(2026 - 11 - 20)))
            .unwrap();
        assert_eq!(
            s.feedback_given(q.id, 1).unwrap()[&anna],
            date!(2026 - 11 - 20)
        );
        s.set_feedback_given(q.id, 1, anna, None).unwrap();
        assert!(s.feedback_given(q.id, 1).unwrap().is_empty());
    }
}
