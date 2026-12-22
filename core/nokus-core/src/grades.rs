//! Notenberechnung (Notenbuch.md): Skalen, Kennlinie der Eindrücke, Notenbaum mit
//! Gewichtsumverteilung, Vorschlag mit Grenzfall und Rechenweg in Klartext.
//!
//! Intern wird alles als **Notenwert** gerechnet (1,0 = sehr gut … 6,0 = ungenügend;
//! 2− = 2,33, 3+ = 2,67; Punkte: (17 − P) / 3). Die Note setzt immer die Lehrkraft,
//! hier entsteht nur der Vorschlag.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ---------------------------------------------------------------- Skalen

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scale {
    /// Noten mit Tendenz: „2−“, „3+“, „4“
    GradesTendency,
    /// Ganze Noten ohne Tendenz: „1“ bis „6“ (z. B. Bayern, Sachsen-Anhalt Nr. 6.1)
    Grades,
    /// Oberstufe: 0–15 Punkte
    Points,
    /// Prozent, über den Notenschlüssel in eine Note
    Percent,
}

impl Scale {
    pub fn as_str(self) -> &'static str {
        match self {
            Scale::GradesTendency => "grades_tendency",
            Scale::Grades => "grades",
            Scale::Points => "points",
            Scale::Percent => "percent",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "grades_tendency" => Some(Scale::GradesTendency),
            "grades" => Some(Scale::Grades),
            "points" => Some(Scale::Points),
            "percent" => Some(Scale::Percent),
            _ => None,
        }
    }
}

/// Notenschlüssel: (ab Prozent, Notenwert), absteigend sortiert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradingKey {
    pub label: String,
    pub thresholds: Vec<(f64, f64)>,
}

impl GradingKey {
    /// Schlüssel der Fachkonferenz Deutsch Sek I (Stand 2025, Bestehensgrenze 45 %).
    pub fn deutsch_sek1() -> Self {
        let t = [
            (97.0, "1+"),
            (92.0, "1"),
            (87.0, "1-"),
            (82.0, "2+"),
            (77.0, "2"),
            (73.0, "2-"),
            (68.0, "3+"),
            (63.0, "3"),
            (59.0, "3-"),
            (54.0, "4+"),
            (49.0, "4"),
            (45.0, "4-"),
            (36.0, "5+"),
            (27.0, "5"),
            (18.0, "5-"),
            (0.0, "6"),
        ];
        GradingKey {
            label: "Deutsch Sek I (FK 2025)".into(),
            thresholds: t
                .iter()
                .map(|(p, g)| (*p, parse_tendency(g).expect("gültig")))
                .collect(),
        }
    }

    /// Sachsen-Anhalt, Schuljahrgänge 5 bis 10 und Einführungsphase: „Die Bewertung der
    /// Klassenarbeiten soll nach folgendem Bewertungsschlüssel erfolgen, wobei die Lehrkraft bei
    /// erhöhten oder geringeren Anforderungen davon abweichen kann“ – ab 93/75/60/40/20 v. H.
    /// die Noten 1 bis 5, darunter 6 (Nr. 6.3 RdErl. Leistungsbewertung); ganze Noten (Nr. 6.1).
    pub fn sachsen_anhalt_sek1() -> Self {
        GradingKey {
            label: "Sachsen-Anhalt Nr. 6.3".into(),
            thresholds: vec![
                (93.0, 1.0),
                (75.0, 2.0),
                (60.0, 3.0),
                (40.0, 4.0),
                (20.0, 5.0),
                (0.0, 6.0),
            ],
        }
    }

    /// Mecklenburg-Vorpommern, Sek I (am Gymnasium bis Jahrgangsstufe 9, § 1 Abs. 1 Satz 2
    /// LeistBewVO M-V): „Die Bewertung von Leistungsnachweisen erfolgt auf folgender Grundlage“ –
    /// ab 96/80/60/40/20 % die Noten 1 bis 5, darunter 6 (§ 4 Abs. 3). Verbindlich, ohne
    /// Abweichung durch die Fachkonferenz; „Maßgeblich … sind ganze Prozentwerte. Eine Rundung
    /// findet nicht statt“ – `grade_for` vergleicht ohnehin ungerundet (79,9 % bleibt unter 80).
    /// Fachspezifische Schlüssel (Anlage 2, z. B. Latein) sind nicht abgebildet. Prüfung 11.12.2026.
    pub fn mv_sek1() -> Self {
        GradingKey {
            label: "Mecklenburg-Vorpommern § 4 Abs. 3 LeistBewVO".into(),
            thresholds: vec![
                (96.0, 1.0),
                (80.0, 2.0),
                (60.0, 3.0),
                (40.0, 4.0),
                (20.0, 5.0),
                (0.0, 6.0),
            ],
        }
    }

    /// Sachsen-Anhalt, Qualifikationsphase: Klausurschlüssel nach Nr. 6.5 RdErl.
    /// Leistungsbewertung (15 Punkte ab 95 v. H. … 01 ab 20 v. H.), als Notenwert (17 − P) / 3.
    pub fn sachsen_anhalt_q() -> Self {
        let t: [(f64, u8); 16] = [
            (95.0, 15),
            (90.0, 14),
            (85.0, 13),
            (80.0, 12),
            (75.0, 11),
            (70.0, 10),
            (65.0, 9),
            (60.0, 8),
            (55.0, 7),
            (50.0, 6),
            (45.0, 5),
            (40.0, 4),
            (33.0, 3),
            (27.0, 2),
            (20.0, 1),
            (0.0, 0),
        ];
        GradingKey {
            label: "Sachsen-Anhalt Nr. 6.5".into(),
            thresholds: t
                .iter()
                .map(|(p, pts)| (*p, (17.0 - *pts as f64) / 3.0))
                .collect(),
        }
    }

    /// Abiturschlüssel (Zuordnung im Zentralabitur NRW, Abiturverfügung Anlage 4 „Schema und
    /// Beispiele zur Notenbildung“, MSW/QUA-LiS 15.05.2015): 15 Punkte ab 95 %, je 5 % eine Stufe
    /// bis 05 ab 45 %, dann 04 ab 40 %, 03 ab 33 %, 02 ab 27 %, 01 ab 20 %, darunter 00. Bis
    /// 11.12.2026 stand 04 fälschlich bei 39 %.
    /// Als Notenwert (17 − P) / 3, damit er auch für Lerngruppen mit Noten (EF) rechnet.
    pub fn abitur() -> Self {
        let t: [(f64, u8); 16] = [
            (95.0, 15),
            (90.0, 14),
            (85.0, 13),
            (80.0, 12),
            (75.0, 11),
            (70.0, 10),
            (65.0, 9),
            (60.0, 8),
            (55.0, 7),
            (50.0, 6),
            (45.0, 5),
            (40.0, 4),
            (33.0, 3),
            (27.0, 2),
            (20.0, 1),
            (0.0, 0),
        ];
        GradingKey {
            label: "Abiturschlüssel (Oberstufe)".into(),
            thresholds: t
                .iter()
                .map(|(p, pts)| (*p, (17.0 - *pts as f64) / 3.0))
                .collect(),
        }
    }

    /// Schlüssel für Prozentwerte nach Land und Lerngruppe. Sachsen-Anhalt gibt seine Schlüssel
    /// vor (Nr. 6.3/6.5). Sonst rechnen Oberstufenkurse (Einführungs- und Qualifikationsphase)
    /// mit dem Abiturschlüssel (Entscheidung 10.12.2026), Sek I mit dem der Fachkonferenz.
    pub fn for_land(land: &str, course_label: &str) -> Self {
        use crate::laender::Stage;
        let stage = crate::laender::stage(land, course_label);
        if crate::laender::code(land) == "ST" {
            if stage == Stage::Qualifikation {
                return Self::sachsen_anhalt_q();
            }
            return Self::sachsen_anhalt_sek1();
        }
        if stage != Stage::SekI {
            return Self::abitur();
        }
        if crate::laender::code(land) == "MV" {
            return Self::mv_sek1();
        }
        Self::deutsch_sek1()
    }

    /// Eigener Schlüssel aus Text: je Zeile „ab Prozent“ und Note, z. B. „92 1“ oder „45 % 4−“.
    /// Die Prozente müssen absteigen, die letzte Zeile beginnt bei 0.
    /// Eine Zeile des Schlüsseltexts: `Ok(None)` für Leerzeilen, sonst (ab Prozent, Notenwert).
    fn parse_line(line: &str, nr: usize) -> Result<Option<(f64, f64)>, String> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(None);
        }
        let cleaned = line.replace('%', " ").replace(['\t', ':', ';'], " ");
        let mut parts = cleaned.split_whitespace();
        let (Some(p), Some(g)) = (parts.next(), parts.next()) else {
            return Err(format!(
                "Zeile {nr}: „Prozent Note“ erwartet, z. B. „45 4−“."
            ));
        };
        let p: f64 = p
            .replace(',', ".")
            .parse()
            .map_err(|_| format!("Zeile {nr}: „{p}“ ist keine Prozentzahl."))?;
        let rest: String = std::iter::once(g).chain(parts).collect();
        let g = parse_tendency(&rest)
            .ok_or_else(|| format!("Zeile {nr}: „{rest}“ ist keine Note (1+ bis 6)."))?;
        if !(0.0..=100.0).contains(&p) {
            return Err(format!("Zeile {nr}: Prozente liegen zwischen 0 und 100."));
        }
        Ok(Some((p, g)))
    }

    /// Nachsichtig für die Vorschau beim Tippen: überspringt ungültige Zeilen und solche, die
    /// die Reihenfolge brechen (Prozente fallend, Noten nicht besser). Ohne gültige Zeile leer.
    pub fn parse_lenient(text: &str) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let Ok(Some((p, g))) = Self::parse_line(line, i + 1) else {
                continue;
            };
            if let Some((prev_p, prev_g)) = out.last() {
                if p >= *prev_p || g < *prev_g {
                    continue;
                }
            }
            out.push((p, g));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut thresholds: Vec<(f64, f64)> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let Some((p, g)) = Self::parse_line(line, i + 1)? else {
                continue;
            };
            if let Some((prev_p, prev_g)) = thresholds.last() {
                if p >= *prev_p || g < *prev_g {
                    return Err(format!(
                        "Zeile {}: Prozente müssen von oben nach unten kleiner, Noten schlechter werden.",
                        i + 1
                    ));
                }
            }
            thresholds.push((p, g));
        }
        match thresholds.last() {
            None => Err("Der Schlüssel ist leer.".into()),
            Some((p, _)) if *p != 0.0 => Err("Die letzte Zeile muss bei 0 % beginnen.".into()),
            _ => Ok(GradingKey {
                label: "Eigener Schlüssel".into(),
                thresholds,
            }),
        }
    }

    /// Schlüssel als Text, eine Zeile je Stufe („97 1+“), wie [`GradingKey::parse`] ihn liest.
    pub fn to_text(&self) -> String {
        self.thresholds
            .iter()
            .map(|(p, g)| {
                let p = if p.fract() == 0.0 {
                    format!("{p:.0}")
                } else {
                    format!("{p}").replace('.', ",")
                };
                format!("{p} {}", tendency_label(*g))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn grade_for(&self, percent: f64) -> f64 {
        self.thresholds
            .iter()
            .find(|(min, _)| percent + 1e-9 >= *min)
            .map(|(_, g)| *g)
            .unwrap_or(6.0)
    }
}

const THIRD: f64 = 1.0 / 3.0;

/// „2−“ → 2,33 · „3+“ → 2,67 · „4“ → 4,0 · auch „2-“ und „2 -“. 1+ ist 0,67, 6 ohne Tendenz.
pub fn parse_tendency(raw: &str) -> Option<f64> {
    let s: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let s = s.replace('\u{2212}', "-").replace(',', ".");
    let (num, tend) = match s.chars().last()? {
        '+' => (&s[..s.len() - 1], -THIRD),
        '-' => (&s[..s.len() - 1], THIRD),
        _ => (s.as_str(), 0.0),
    };
    let n: u8 = num.parse().ok()?;
    if !(1..=6).contains(&n) || (n == 6 && tend != 0.0) {
        return None;
    }
    Some(n as f64 + tend)
}

/// Ganze Note „1“ bis „6“ → Notenwert; Tendenzen gelten hier nicht („2−“ → `None`).
pub fn parse_whole(raw: &str) -> Option<f64> {
    let n: u8 = raw.trim().parse().ok()?;
    (1..=6).contains(&n).then_some(n as f64)
}

/// Rohwert einer Leistung → Notenwert. `None` = leer/ungültig.
pub fn score_value(raw: &str, scale: Scale, key: &GradingKey) -> Option<f64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    match scale {
        Scale::GradesTendency => parse_tendency(raw),
        Scale::Grades => parse_whole(raw),
        Scale::Points => {
            let p: u8 = raw.parse().ok()?;
            (p <= 15).then(|| (17.0 - p as f64) / 3.0)
        }
        Scale::Percent => {
            let p: f64 = raw
                .trim_end_matches('%')
                .trim()
                .replace(',', ".")
                .parse()
                .ok()?;
            (0.0..=100.0).contains(&p).then(|| key.grade_for(p))
        }
    }
}

/// Notenwert → Anzeige mit Tendenz („2−“), auf die nächste Drittelstufe. Eine „6+“ gibt es
/// nicht: Werte zwischen 5− und 6 gehen zur näheren der beiden (Mitte 5,67 → 6).
pub fn tendency_label(v: f64) -> String {
    let mut steps = (v * 3.0).round() as i64; // Drittel
    if steps == 17 {
        steps = if v < 17.0 / 3.0 - 1e-9 { 16 } else { 18 };
    }
    let base = (steps + 1).div_euclid(3); // 2− (7/3) → 2, 3+ (8/3) → 3
    match steps - base * 3 {
        -1 => format!("{base}+"),
        1 => format!("{base}\u{2212}"),
        _ => format!("{base}"),
    }
}

// ---------------------------------------------------------------- Eindrücke

/// Kennlinie: Notenwert je Zeichen `++ + o - --`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub values: [f64; 5],
    /// Ausreißer abfedern: ab 8 Eindrücken zählen bester und schlechtester nicht
    pub dampen_outliers: bool,
    /// Entwicklung berücksichtigen: spätere Eindrücke zählen linear steigend stärker
    pub develop: bool,
    /// Unter dieser Zahl ist das Ergebnis „unsicher“
    pub min_count: u32,
}

impl Curve {
    pub fn linear() -> Self {
        Curve {
            values: [1.0, 2.0, 3.0, 4.0, 5.0],
            dampen_outliers: true,
            develop: false,
            min_count: 4,
        }
    }
    /// Wie TeacherTool: ++ = 1+, + = 2, o = 3, − = 4−, −− = 6 (asymmetrisch)
    pub fn teachertool() -> Self {
        Curve {
            values: [2.0 / 3.0, 2.0, 3.0, 13.0 / 3.0, 6.0],
            dampen_outliers: false,
            ..Curve::linear()
        }
    }
    fn value(&self, symbol: &str) -> Option<f64> {
        let i = match symbol {
            "++" => 0,
            "+" => 1,
            "o" => 2,
            "-" => 3,
            "--" => 4,
            _ => return None,
        };
        Some(self.values[i])
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImpressionResult {
    pub value: f64,
    pub count: usize,
    /// Positionen (in der chronologischen Liste der Eindrücke), die nicht zählen
    pub dropped: Vec<usize>,
    pub below_threshold: bool,
    pub explanation: Vec<String>,
}

/// Eindrücke (chronologisch) → Notenwert nach Kennlinie.
pub fn evaluate_impressions(symbols: &[&str], curve: &Curve) -> Option<ImpressionResult> {
    let vals: Vec<(usize, f64)> = symbols
        .iter()
        .filter_map(|s| curve.value(s))
        .enumerate()
        .collect();
    if vals.is_empty() {
        return None;
    }
    let n = vals.len();
    let mut dropped = Vec::new();
    let mut explanation = vec![format!("{n} Eindrücke")];
    if curve.dampen_outliers && n >= 8 {
        let best = vals
            .iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|v| v.0)
            .unwrap();
        let worst = vals
            .iter()
            .filter(|v| v.0 != best)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|v| v.0)
            .unwrap();
        dropped = vec![best, worst];
        dropped.sort();
        explanation
            .push("Ausreißer abgefedert: bester und schlechtester Eindruck zählen nicht".into());
    }
    let used: Vec<&(usize, f64)> = vals.iter().filter(|v| !dropped.contains(&v.0)).collect();
    let (sum, wsum) = used.iter().enumerate().fold((0.0, 0.0), |(s, w), (k, v)| {
        let weight = if curve.develop { (k + 1) as f64 } else { 1.0 };
        (s + v.1 * weight, w + weight)
    });
    if curve.develop {
        explanation.push("Entwicklung berücksichtigt: spätere Eindrücke zählen stärker".into());
    }
    let value = sum / wsum;
    let below = (n as u32) < curve.min_count;
    if below {
        explanation.push(format!(
            "Weniger als {} Eindrücke – Ergebnis unsicher",
            curve.min_count
        ));
    }
    explanation.push(format!("Ø {}", fmt2(value)));
    Some(ImpressionResult {
        value,
        count: n,
        dropped,
        below_threshold: below,
        explanation,
    })
}

// ---------------------------------------------------------------- Notenbaum

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    /// Gewichteter Mittelwert
    Mean,
    /// Mittelwert, schlechteste Leistung zählt nicht (ab zwei Werten)
    MeanDropWorst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    Group,
    Impressions,
    Assessments,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: Uuid,
    pub parent: Option<Uuid>,
    pub label: String,
    /// Gewicht in Prozent auf seiner Ebene
    pub weight: f64,
    pub method: Method,
    pub kind: NodeKind,
    /// Gewicht durch eine Vorschrift festgelegt (Q-Phase 50 : 50, § 13 Abs. 1 APO-GOSt)
    pub locked: bool,
    pub position: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    pub id: Uuid,
    pub node: Uuid,
    pub label: String,
    pub scale: Scale,
    pub counts: bool,
    pub position: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScoreStatus {
    Value,
    /// „nachschr.“ – zählt wie leer
    MakeupPending,
    /// befreit – zählt wie leer
    Exempt,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NodeResult {
    pub node: Uuid,
    pub value: Option<f64>,
    pub uncertain: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evaluation {
    pub value: Option<f64>,
    pub nodes: Vec<NodeResult>,
    pub uncertain: bool,
    /// „So wurde gerechnet“, Zeile für Zeile (Bericht, Export, Jahresnote)
    pub explanation: Vec<String>,
    /// „So wurde gerechnet“ als Aufstellung für die Ansicht (Entscheidung 13.12.2026):
    /// Bereiche in Baumreihenfolge, jeder mit Gewicht, tatsächlichem Anteil und Wert
    pub breakdown: Vec<BreakdownRow>,
    /// Hinweise in ganzen Sätzen (Umverteilung, Gewicht 0, mündlich)
    pub notes: Vec<String>,
}

/// Ein Bereich des Notenbaums im Rechenweg.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BreakdownRow {
    pub node: Uuid,
    pub label: String,
    /// 0 = oberste Ebene
    pub depth: u32,
    /// Bereich mit Unterbereichen
    pub group: bool,
    /// eingestelltes Gewicht in Prozent auf seiner Ebene
    pub weight: f64,
    /// tatsächlicher Anteil auf seiner Ebene in Prozent; `None`: zählt (noch) nicht
    pub share: Option<f64>,
    /// Anteil an der Gesamtnote in Prozent; `None`: zählt (noch) nicht
    pub total_share: Option<f64>,
    pub value: Option<f64>,
    /// gesetzte Teilnote oder beide Quartalsnoten (Rohwert), Herkunft in `detail`
    pub fixed: Option<String>,
    /// kurze Angabe unter dem Namen, z. B. „8 Eindrücke, ohne besten und schlechtesten“
    pub detail: Option<String>,
    /// Einzelleistungen (nur Leistungsbereiche)
    pub items: Vec<BreakdownItem>,
}

/// Eine Leistung im Rechenweg.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BreakdownItem {
    pub label: String,
    pub value: Option<f64>,
    /// zählt in den Mittelwert
    pub counts: bool,
    /// z. B. „noch offen“, „nachschreiben“, „schlechteste, zählt nicht“
    pub note: Option<String>,
}

fn fmt2(v: f64) -> String {
    format!("{v:.2}").replace('.', ",")
}

fn fmt_weight(w: f64) -> String {
    if (w - w.round()).abs() < 0.05 {
        format!("{:.0} %", w)
    } else {
        format!("{w:.1} %").replace('.', ",")
    }
}

/// Rechnet den Baum einer Person aus.
/// `score(assessment)` liefert Rohwert und Status, `impressions` das Ergebnis der Eindrücke.
pub fn evaluate(
    nodes: &[Node],
    assessments: &[Assessment],
    score: &dyn Fn(Uuid) -> Option<(String, ScoreStatus)>,
    impressions: Option<&ImpressionResult>,
    key: &GradingKey,
) -> Evaluation {
    evaluate_fixed(nodes, assessments, score, impressions, key, &HashMap::new())
}

/// Vorgegebener Wert eines Bereichs: gesetzte Teilnote oder Mittel der Quartalsnoten.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedPart {
    /// Herkunft, z. B. „von Hand gesetzt“
    pub detail: &'static str,
    /// Rohwert für die Anzeige, z. B. „12“ oder „12 und 9“
    pub raw: String,
    pub value: f64,
}

/// Wie [`evaluate`], aber Bereiche mit einer von Hand gesetzten Teilnote (`fixed`) rechnen mit dieser Note statt mit ihren Einzelwerten
/// (Entscheidung 10.12.2026: die gesetzte Teilnote zählt im Vorschlag).
pub fn evaluate_fixed(
    nodes: &[Node],
    assessments: &[Assessment],
    score: &dyn Fn(Uuid) -> Option<(String, ScoreStatus)>,
    impressions: Option<&ImpressionResult>,
    key: &GradingKey,
    fixed: &HashMap<Uuid, FixedPart>,
) -> Evaluation {
    let mut results = Vec::new();
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let mut notes = Vec::new();
    let (value, uncertain) = eval_level(
        nodes,
        None,
        assessments,
        score,
        impressions,
        key,
        fixed,
        0,
        &mut results,
        &mut lines,
        &mut rows,
        &mut notes,
    );
    // Anteil an der Gesamtnote: Anteil auf der Ebene × Anteil des übergeordneten Bereichs
    let mut parents: Vec<Option<f64>> = Vec::new();
    for r in rows.iter_mut() {
        parents.truncate(r.depth as usize);
        let above = if r.depth == 0 {
            Some(100.0)
        } else {
            parents.last().copied().flatten()
        };
        r.total_share = match (r.share, above) {
            (Some(s), Some(a)) => Some(s * a / 100.0),
            _ => None,
        };
        parents.push(r.total_share);
    }
    Evaluation {
        value,
        nodes: results,
        uncertain,
        explanation: lines,
        breakdown: rows,
        notes,
    }
}

/// „A“, „A und B“, „A, B und C“
fn and_list(labels: &[&str]) -> String {
    match labels {
        [] => String::new(),
        [a] => a.to_string(),
        [rest @ .., last] => format!("{} und {last}", rest.join(", ")),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_level(
    nodes: &[Node],
    parent: Option<Uuid>,
    assessments: &[Assessment],
    score: &dyn Fn(Uuid) -> Option<(String, ScoreStatus)>,
    impressions: Option<&ImpressionResult>,
    key: &GradingKey,
    fixed: &HashMap<Uuid, FixedPart>,
    depth: usize,
    results: &mut Vec<NodeResult>,
    lines: &mut Vec<String>,
    rows: &mut Vec<BreakdownRow>,
    notes: &mut Vec<String>,
) -> (Option<f64>, bool) {
    let indent = "  ".repeat(depth);
    let mut children: Vec<&Node> = nodes.iter().filter(|n| n.parent == parent).collect();
    children.sort_by_key(|n| n.position);
    let mut parts: Vec<(&Node, f64)> = Vec::new();
    let mut uncertain = false;
    let mut no_impressions = false;
    // Zeile je Kind in `rows`, Anteil und Wert werden unten nachgetragen
    let mut row_of: Vec<(Uuid, usize)> = Vec::new();

    for n in &children {
        row_of.push((n.id, rows.len()));
        rows.push(BreakdownRow {
            node: n.id,
            label: n.label.clone(),
            depth: depth as u32,
            group: n.kind == NodeKind::Group && !fixed.contains_key(&n.id),
            weight: n.weight,
            share: None,
            total_share: None,
            value: None,
            fixed: None,
            detail: None,
            items: Vec::new(),
        });
        let me = rows.len() - 1;
        if let Some(FixedPart {
            detail,
            raw,
            value: v,
        }) = fixed.get(&n.id)
        {
            rows[me].fixed = Some(raw.clone());
            rows[me].detail = Some((*detail).into());
            lines.push(format!(
                "{indent}{} ({}): {detail} {raw} → {}",
                n.label,
                fmt_weight(n.weight),
                fmt2(*v)
            ));
            rows[me].value = Some(*v);
            results.push(NodeResult {
                node: n.id,
                value: Some(*v),
                uncertain: false,
            });
            parts.push((n, *v));
            continue;
        }
        let (v, unc) = match n.kind {
            NodeKind::Group => {
                lines.push(format!("{indent}{} ({})", n.label, fmt_weight(n.weight)));
                eval_level(
                    nodes,
                    Some(n.id),
                    assessments,
                    score,
                    impressions,
                    key,
                    fixed,
                    depth + 1,
                    results,
                    lines,
                    rows,
                    notes,
                )
            }
            NodeKind::Impressions => match impressions {
                Some(r) => {
                    lines.push(format!(
                        "{indent}{} ({}): {}",
                        n.label,
                        fmt_weight(n.weight),
                        r.explanation.join(" · ")
                    ));
                    let mut d = vec![format!("{} Eindrücke", r.count)];
                    if !r.dropped.is_empty() {
                        d.push("ohne besten und schlechtesten".into());
                    }
                    if r.explanation.iter().any(|l| l.starts_with("Entwicklung")) {
                        d.push("spätere zählen stärker".into());
                    }
                    if r.below_threshold {
                        d.push("zu wenige, unsicher".into());
                    }
                    rows[me].detail = Some(d.join(", "));
                    (Some(r.value), r.below_threshold)
                }
                None => {
                    rows[me].detail = Some("keine Eindrücke".into());
                    lines.push(format!(
                        "{indent}{} ({}): keine Eindrücke – Gewicht anteilig umverteilt",
                        n.label,
                        fmt_weight(n.weight)
                    ));
                    // Ohne einen einzigen Eindruck stützt sich der Vorschlag nur auf den Rest:
                    // als unsicher kennzeichnen, damit es vor dem Setzen auffällt
                    no_impressions |= n.weight > 0.0;
                    (None, false)
                }
            },
            NodeKind::Assessments => {
                let mut own: Vec<&Assessment> =
                    assessments.iter().filter(|a| a.node == n.id).collect();
                own.sort_by_key(|a| a.position);
                let mut vals: Vec<(&Assessment, f64)> = Vec::new();
                let mut notes = Vec::new();
                let item =
                    |a: &Assessment, value: Option<f64>, counts: bool, note: Option<&str>| {
                        BreakdownItem {
                            label: a.label.clone(),
                            value,
                            counts,
                            note: note.map(str::to_string),
                        }
                    };
                for a in own {
                    if !a.counts {
                        notes.push(format!("{} zählt nicht", a.label));
                        rows[me]
                            .items
                            .push(item(a, None, false, Some("zählt nicht")));
                        continue;
                    }
                    match score(a.id) {
                        Some((raw, ScoreStatus::Value)) => match score_value(&raw, a.scale, key) {
                            Some(v) => {
                                vals.push((a, v));
                                rows[me].items.push(item(a, Some(v), true, None));
                            }
                            None => {
                                notes.push(format!("{}: „{raw}“ unlesbar", a.label));
                                rows[me].items.push(item(a, None, false, Some("unlesbar")));
                            }
                        },
                        Some((_, ScoreStatus::MakeupPending)) => {
                            notes.push(format!("{}: nachschreiben, zählt noch nicht", a.label));
                            rows[me]
                                .items
                                .push(item(a, None, false, Some("nachschreiben")));
                        }
                        Some((_, ScoreStatus::Exempt)) => {
                            notes.push(format!("{}: befreit", a.label));
                            rows[me].items.push(item(a, None, false, Some("befreit")));
                        }
                        None => {
                            notes.push(format!("{}: noch offen", a.label));
                            rows[me]
                                .items
                                .push(item(a, None, false, Some("noch offen")));
                        }
                    }
                }
                let mut dropped = None;
                if n.method == Method::MeanDropWorst && vals.len() >= 2 {
                    let worst = vals
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1 .1.total_cmp(&b.1 .1))
                        .map(|(i, _)| i)
                        .unwrap();
                    let (a, _) = vals[worst];
                    let pos = vals[..worst]
                        .iter()
                        .filter(|(x, _)| x.label == a.label)
                        .count();
                    if let Some(it) = rows[me]
                        .items
                        .iter_mut()
                        .filter(|it| it.counts && it.label == a.label)
                        .nth(pos)
                    {
                        it.counts = false;
                        it.note = Some("schlechteste, zählt nicht".into());
                    }
                    dropped = Some(vals.remove(worst));
                }
                let v = (!vals.is_empty())
                    .then(|| vals.iter().map(|x| x.1).sum::<f64>() / vals.len() as f64);
                let mut desc: Vec<String> = vals
                    .iter()
                    .map(|(a, v)| format!("{} {}", a.label, fmt2(*v)))
                    .collect();
                if let Some((a, w)) = dropped {
                    desc.push(format!(
                        "{} {} (schlechteste, zählt nicht)",
                        a.label,
                        fmt2(w)
                    ));
                }
                desc.extend(notes);
                let tail = match v {
                    Some(v) => format!(" → Ø {}", fmt2(v)),
                    None => " → noch kein Wert".into(),
                };
                lines.push(format!(
                    "{indent}{} ({}): {}{tail}",
                    n.label,
                    fmt_weight(n.weight),
                    if desc.is_empty() {
                        "keine Leistungen".to_string()
                    } else {
                        desc.join(" · ")
                    }
                ));
                if rows[me].items.is_empty() {
                    rows[me].detail = Some("keine Leistungen".into());
                }
                (v, false)
            }
        };
        rows[me].value = v;
        results.push(NodeResult {
            node: n.id,
            value: v,
            uncertain: unc,
        });
        if let Some(v) = v {
            parts.push((n, v));
            uncertain |= unc;
        }
    }

    uncertain |= no_impressions;
    // Gewicht 0 zählt nicht, solange ein anderer Bereich Gewicht hat (C-Punkt, zweite Runde:
    // sonst zählte ein Bereich mit 0 % 100 %, wenn er als einziger schon einen Wert hat)
    if children.iter().any(|c| c.weight > 0.0) {
        let zero: Vec<&str> = parts
            .iter()
            .filter(|(n, _)| n.weight <= 0.0)
            .map(|(n, _)| n.label.as_str())
            .collect();
        if !zero.is_empty() {
            lines.push(format!(
                "{indent}Gewicht 0, zählt nicht: {}",
                zero.join(", ")
            ));
            notes.push(format!(
                "{} {} Gewicht 0 und {} nicht.",
                and_list(&zero),
                if zero.len() == 1 { "hat" } else { "haben" },
                if zero.len() == 1 { "zählt" } else { "zählen" }
            ));
            parts.retain(|(n, _)| n.weight > 0.0);
            // Nur Bereiche mit Gewicht 0 hatten einen Wert: Sagen, worauf der Vorschlag wartet
            // (Property-Test 19.12.2026: sonst verschwand er ohne Begründung)
            if parts.is_empty() {
                let waiting: Vec<&str> = children
                    .iter()
                    .filter(|c| c.weight > 0.0)
                    .map(|c| c.label.as_str())
                    .collect();
                notes.push(format!(
                    "{} {} noch keinen Wert. Bis dahin gibt es hier keinen Vorschlag, weil Bereiche mit Gewicht 0 nicht zählen.",
                    and_list(&waiting),
                    if waiting.len() == 1 { "hat" } else { "haben" },
                ));
            }
        }
    }
    if parts.is_empty() {
        return (None, false);
    }
    let total: f64 = parts.iter().map(|(n, _)| n.weight).sum();
    let missing: Vec<&str> = children
        .iter()
        .filter(|c| !parts.iter().any(|(n, _)| n.id == c.id))
        .map(|c| c.label.as_str())
        .collect();
    if !missing.is_empty() && total > 0.0 {
        lines.push(format!(
            "{indent}Noch ohne Wert: {} – Gewicht anteilig umverteilt",
            missing.join(", ")
        ));
    }
    // Tatsächliche Anteile für die Aufstellung
    for (id, i) in &row_of {
        rows[*i].share = parts.iter().find(|(n, _)| n.id == *id).map(|(n, _)| {
            if total > 0.0 {
                n.weight * 100.0 / total
            } else {
                100.0 / parts.len() as f64
            }
        });
    }
    let unvalued: Vec<&str> = children
        .iter()
        .filter(|c| c.weight > 0.0 && !parts.iter().any(|(n, _)| n.id == c.id))
        .map(|c| c.label.as_str())
        .collect();
    if !unvalued.is_empty() && total > 0.0 {
        let takers: Vec<&str> = parts.iter().map(|(n, _)| n.label.as_str()).collect();
        notes.push(format!(
            "{} {} noch keinen Wert. Das Gewicht geht anteilig an {}.",
            and_list(&unvalued),
            if unvalued.len() == 1 { "hat" } else { "haben" },
            and_list(&takers)
        ));
    }
    let value = if total > 0.0 {
        parts.iter().map(|(n, v)| v * n.weight).sum::<f64>() / total
    } else {
        parts.iter().map(|(_, v)| v).sum::<f64>() / parts.len() as f64
    };
    if parts.len() > 1 {
        let terms: Vec<String> = parts
            .iter()
            .map(|(n, v)| {
                // alle Gewichte 0: gleiche Anteile (statt „NaN %“)
                let share = if total > 0.0 {
                    n.weight * 100.0 / total
                } else {
                    100.0 / parts.len() as f64
                };
                format!("{} × {}", fmt2(*v), fmt_weight(share))
            })
            .collect();
        lines.push(format!("{indent}= {} = {}", terms.join(" + "), fmt2(value)));
    }
    (Some(value), uncertain)
}

// ---------------------------------------------------------------- Vorschlag

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Proposal {
    /// z. B. „2−“ oder „11“
    pub label: String,
    /// Grenzfall: die andere Stufe („3+“), die Lehrkraft entscheidet
    pub alternative: Option<String>,
}

/// Sek I/EF: nächste Drittelstufe; Grenzfall, wenn der Wert höchstens 0,05 neben der Mitte liegt.
pub fn propose_tendency(v: f64) -> Proposal {
    let v = v.clamp(2.0 / 3.0, 6.0);
    let mut lower = (v * 3.0).floor() / 3.0;
    let mut upper = lower + THIRD;
    // Nach 5− folgt die 6 (keine „6+“): eine Stufe von 5,33 bis 6, Mitte 5,67
    if v > 16.0 / 3.0 + 1e-9 {
        lower = 16.0 / 3.0;
        upper = 6.0;
    }
    let mid = (lower + upper) / 2.0;
    let nearest = if v < mid { lower } else { upper };
    let alternative = ((v - mid).abs() <= 0.05 && upper <= 6.0)
        .then(|| tendency_label(if nearest == lower { upper } else { lower }));
    Proposal {
        label: tendency_label(nearest),
        alternative,
    }
}

/// Ganze Noten: nächste ganze Note; Grenzfall, wenn der Wert höchstens 0,05 neben der Mitte
/// zwischen zwei Noten liegt (2,45 bis 2,55 → „2“ oder „3“). Genau auf der Mitte steht wie bei den
/// Tendenzen die schlechtere Note vorn, die andere als Alternative: Die Lehrkraft entscheidet.
pub fn propose_whole(v: f64) -> Proposal {
    let v = v.clamp(1.0, 6.0);
    let lower = v.floor().min(5.0);
    let upper = lower + 1.0;
    let mid = lower + 0.5;
    let nearest = if v < mid { lower } else { upper };
    let alternative = ((v - mid).abs() <= 0.05)
        .then(|| format!("{}", if nearest == lower { upper } else { lower } as i64));
    Proposal {
        label: format!("{}", nearest as i64),
        alternative,
    }
}

/// Oberstufe: Punkte = 17 − 3 × Notenwert, kaufmännisch gerundet; Grenzfall ± 0,05 Notenwert.
pub fn propose_points(v: f64) -> Proposal {
    let p = (17.0 - 3.0 * v).clamp(0.0, 15.0);
    let rounded = (p + 1e-9).round();
    let frac = p - p.floor();
    let alternative = ((frac - 0.5).abs() <= 0.15 && p < 15.0).then(|| {
        let other = if rounded > p { p.floor() } else { p.ceil() };
        format!("{}", other as i64)
    });
    Proposal {
        label: format!("{}", rounded as i64),
        alternative,
    }
}

/// Bayern, Jahrgangsstufen 12/13: „Das Ergebnis wird gerundet; eine Aufrundung zur Endpunktzahl 1
/// ist nicht zulässig“ (§ 29 Abs. 2 Satz 5 GSO). Unter 1 Punkt bleibt es bei 0 Punkten.
pub fn propose_points_by(v: f64) -> Proposal {
    let p = (17.0 - 3.0 * v).clamp(0.0, 15.0);
    if p < 1.0 - 1e-9 {
        return Proposal {
            label: "0".into(),
            alternative: None,
        };
    }
    propose_points(v)
}

// ---------------------------------------------------------------- Notenspiegel

/// Ganze Notenstufe 1–6 zu einem Notenwert (1+ / 1 / 1− → 1). Punkte: 15–13 → 1, 12–10 → 2,
/// 9–7 → 3, 6–4 → 4, 3–1 → 5, 0 → 6 (§ 16 APO-GOSt) – über den Notenwert (17 − P) / 3 gleichwertig.
pub fn whole_grade(v: f64) -> u8 {
    // Drittelstufen: 2+ = 1,67 und 2− = 2,33 gehören zur 2
    ((v + 1.0 / 3.0 + 1e-9).floor() as i64).clamp(1, 6) as u8
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Distribution {
    /// Anzahl je Notenstufe 1–6 (Index 0 = Note 1)
    pub counts: [u32; 6],
    pub n: u32,
    /// Durchschnitt als Notenwert
    pub mean: Option<f64>,
}

pub fn distribution(values: &[f64]) -> Distribution {
    let mut counts = [0u32; 6];
    for v in values {
        counts[whole_grade(*v) as usize - 1] += 1;
    }
    Distribution {
        counts,
        n: values.len() as u32,
        mean: (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64),
    }
}

// ---------------------------------------------------------------- Vorlagen

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Template {
    DeutschSek1,
    GeschichteSek1,
    OberstufeSchriftlich,
    OberstufeMuendlich,
}

impl Template {
    pub fn as_str(self) -> &'static str {
        match self {
            Template::DeutschSek1 => "deutsch_sek1",
            Template::GeschichteSek1 => "geschichte_sek1",
            Template::OberstufeSchriftlich => "oberstufe_schriftlich",
            Template::OberstufeMuendlich => "oberstufe_muendlich",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "deutsch_sek1" => Some(Template::DeutschSek1),
            "geschichte_sek1" => Some(Template::GeschichteSek1),
            "oberstufe_schriftlich" => Some(Template::OberstufeSchriftlich),
            "oberstufe_muendlich" => Some(Template::OberstufeMuendlich),
            _ => None,
        }
    }

    /// Vorschlag aus dem Namen der Lerngruppe: Q1/Q2 Zusatzkurs → mündlich, Q1/Q2 → schriftlich,
    /// sonst Deutsch oder Geschichte (Sek I und EF).
    pub fn suggest(label: &str) -> Self {
        Self::suggest_for(label, "NW")
    }

    /// Vorschlag je Land und Halbjahr. Bayern: Im Wissenschaftspropädeutischen Seminar (12/1,
    /// 12/2) und in Fächern auf grundlegendem Anforderungsniveau im Ausbildungsabschnitt 13/2 ergibt
    /// sich die Halbjahresleistung nur aus den kleinen Leistungsnachweisen (§ 29 Abs. 2 Satz 3 und 4
    /// GSO) – Vorlage ohne Schulaufgabe. Erkannt am Namen: „W-Seminar“/„Seminar“ bzw. „gA“.
    pub fn suggest_for_half(label: &str, land: &str, half: u8) -> Self {
        let t = Self::suggest_for(label, land);
        if t != Template::OberstufeSchriftlich || crate::laender::code(land) != "BY" {
            return t;
        }
        let up = label.to_uppercase();
        let words: Vec<&str> = up.split_whitespace().collect();
        let seminar = up.contains("SEMINAR") || words.contains(&"W-SEM");
        let thirteen = words
            .first()
            .is_some_and(|w| w.trim_start_matches('Q').starts_with("13"));
        let ga = words.contains(&"GA");
        if seminar || (thirteen && half == 2 && ga) {
            Template::OberstufeMuendlich
        } else {
            t
        }
    }

    /// Vorschlag je Land: In Niedersachsen wird die ganze Oberstufe, also schon die
    /// Einführungsphase (Jg. 11), mit Punkten bewertet (§ 7 Abs. 2 VO-GO); in Hessen ebenso
    /// (§ 9 Abs. 1 OAVO: Punktsystem „in der gymnasialen Oberstufe“) und in Rheinland-Pfalz
    /// (§ 53 Abs. 3 ÜSchO: Noten der gymnasialen Oberstufe „werden in Punkte umgerechnet“).
    /// Bremen: In der Sekundarstufe II gibt es halbjährlich Zeugnisse mit Punkten (§ 21 Abs. 1
    /// Zeugnisverordnung), also schon in der Einführungsphase (Jg. 10 am Gymnasium).
    /// Schleswig-Holstein gibt in der Einführungsphase Noten und Punkte zugleich an, die Tendenz
    /// bestimmt den Punktwert (§ 11 Abs. 2 OAPVO): Noten mit Tendenz wie in der Sek I genügen.
    pub fn suggest_for(label: &str, land: &str) -> Self {
        use crate::laender::{stage, Stage};
        let l = label.to_uppercase();
        let q = match stage(land, label) {
            Stage::Qualifikation => true,
            Stage::Einfuehrung => {
                matches!(
                    crate::laender::code(land).as_str(),
                    "NI" | "HE" | "RP" | "HB"
                )
            }
            Stage::SekI => false,
        };
        if q && (l.contains(" Z") || l.contains("ZK")) {
            Template::OberstufeMuendlich
        } else if q {
            Template::OberstufeSchriftlich
        } else if l.contains("GESCHICHTE") || l.contains(" GE") {
            Template::GeschichteSek1
        } else {
            Template::DeutschSek1
        }
    }

    /// Baum der Vorlage (Gewichte sind Vorschläge; Q-Phase 50 : 50 gesperrt).
    /// `seed` macht die Kennungen fest (z. B. „<Lerngruppe>|<Halbjahr>“), damit derselbe Baum
    /// auf jedem Gerät dieselben IDs hat.
    pub fn nodes(self, seed: &str) -> Vec<Node> {
        self.nodes_for(seed, "NW")
    }

    /// Baum der Vorlage je Land und Lerngruppe. Nur Mecklenburg-Vorpommern unterscheidet nach der
    /// Stufe: In der Einführungsphase (Jg. 10, Noten) hängt der Anteil der Klausuren an ihrer
    /// Zahl im Schuljahr: drei oder mehr 50 %, zwei 40 %, eine ein Drittel (§ 21 Abs. 4 APVO M-V).
    /// Deutsch schreibt zwei Klausuren (Lehrkräftekonferenz: drei), die übrigen Fächer eine oder
    /// zwei (§ 21 Abs. 1). Weil die Zahl die Schule festlegt, ist der Vorschlag nicht gesperrt.
    ///
    /// Schleswig-Holstein: In der Oberstufe, also schon in der Einführungsphase (Jg. 11), „geben
    /// die Unterrichtsbeiträge den Ausschlag“ (§ 11 Abs. 3 OAPVO); Vorschlag deshalb
    /// Leistungsnachweise 40, Unterrichtsbeiträge 60, nicht gesperrt.
    pub fn nodes_for_label(self, seed: &str, land: &str, label: &str) -> Vec<Node> {
        use crate::laender::{stage, Stage};
        let code = crate::laender::code(land);
        let sh_ef = code == "SH" && self == Template::DeutschSek1;
        let bb_ge = code == "BB" && self == Template::GeschichteSek1;
        // Mecklenburg-Vorpommern, Jg. 5/6 (schulartunabhängige Orientierungsstufe): „in den
        // Fächern Deutsch, Mathematik und der Fremdsprache des Pflichtunterrichts die
        // Klassenarbeiten im Umfang von 30 Prozent“ (§ 14 Abs. 4 LeistBewVO M-V): fest, also
        // gesperrt. Für Geschichte nennt Abs. 4 keinen Anteil; dort bleibt die freie Vorlage.
        let grade: String = label
            .trim()
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect();
        let nl =
            |parent: Option<Uuid>, label: &str, weight: f64, kind: NodeKind, locked, pos| Node {
                id: crate::syncmeta::stable_id(&format!("node|{seed}|{label}")),
                parent,
                label: label.into(),
                weight,
                method: Method::Mean,
                kind,
                locked,
                position: pos,
            };
        // Saarland, Geschichte Kl. 8–10 (nicht schriftliches Fach): je Halbjahr ein großer
        // Leistungsnachweis (Erlass Leistungsbewertung 2024, Nr. 3.3.4), „die Note aus dem großen
        // Leistungsnachweis und die lernprozessbezogene Gesamtnote jeweils etwa gleichgewichtet“
        // (Nr. 3.4.5); nicht gesperrt („etwa“). Kl. 5–7: nur Sonstige Leistungen (Standard).
        if code == "SL"
            && self == Template::GeschichteSek1
            && matches!(grade.as_str(), "8" | "9" | "10")
        {
            use NodeKind::*;
            let g = nl(
                None,
                "Großer Leistungsnachweis",
                50.0,
                Assessments,
                false,
                0,
            );
            let m = nl(None, "Sonstige Leistungen", 50.0, Group, false, 1);
            let mid = Some(m.id);
            return vec![
                g,
                nl(mid, "Eindrücke", 60.0, Impressions, false, 0),
                nl(mid, "Mappe", 20.0, Assessments, false, 1),
                nl(mid, "Überprüfung", 20.0, Assessments, false, 2),
                m,
            ];
        }
        if code == "MV" && self == Template::DeutschSek1 && matches!(grade.as_str(), "5" | "6") {
            let n = nl;
            use NodeKind::*;
            let s = n(None, "Klassenarbeiten", 30.0, Assessments, true, 0);
            let m = n(None, "Sonstige Leistungen", 70.0, Group, true, 1);
            let mid = Some(m.id);
            return vec![
                s,
                n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                n(mid, "Weitere", 15.0, Assessments, false, 2),
                m,
            ];
        }
        if !(code == "MV" || sh_ef || bb_ge) || stage(land, label) != Stage::Einfuehrung {
            return self.nodes_for(seed, land);
        }
        let n = |parent: Option<Uuid>, label: &str, weight: f64, kind: NodeKind, pos: u32| Node {
            id: crate::syncmeta::stable_id(&format!("node|{seed}|{label}")),
            parent,
            label: label.into(),
            weight,
            method: Method::Mean,
            kind,
            locked: false,
            position: pos,
        };
        use NodeKind::*;
        if bb_ge {
            // Brandenburg, Jahrgangsstufe 10 am Gymnasium: schriftliche Arbeiten „in den
            // sonstigen Fächern“ mit 25 Prozent (VV-Leistungsbewertung Nr. 5 Abs. 6 Satz 2):
            // fest, also gesperrt. In Jg. 7–9 schreibt Geschichte keine Arbeiten.
            let s = Node {
                locked: true,
                ..n(None, "Schriftlich", 25.0, Assessments, 0)
            };
            let m = Node {
                locked: true,
                ..n(None, "Sonstige Leistungen", 75.0, Group, 1)
            };
            let mid = Some(m.id);
            return vec![
                s,
                n(mid, "Eindrücke", 75.0, Impressions, 0),
                n(mid, "Mappe", 25.0, Assessments, 1),
                m,
            ];
        }
        if sh_ef {
            let k = n(None, "Leistungsnachweise", 40.0, Assessments, 0);
            let m = n(None, "Unterrichtsbeiträge", 60.0, Group, 1);
            let mid = Some(m.id);
            return vec![
                k,
                n(mid, "Eindrücke", 60.0, Impressions, 0),
                n(mid, "Abgaben/SÜ", 25.0, Assessments, 1),
                n(mid, "Weitere", 15.0, Assessments, 2),
                m,
            ];
        }
        match self {
            Template::DeutschSek1 => {
                let k = n(None, "Klausuren", 40.0, Assessments, 0);
                let m = n(None, "Sonstige Leistungen", 60.0, Group, 1);
                let mid = Some(m.id);
                vec![
                    k,
                    n(mid, "Eindrücke", 60.0, Impressions, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, 1),
                    n(mid, "Weitere", 15.0, Assessments, 2),
                    m,
                ]
            }
            Template::GeschichteSek1 => {
                let k = n(None, "Klausuren", 100.0 / 3.0, Assessments, 0);
                let m = n(None, "Sonstige Leistungen", 200.0 / 3.0, Group, 1);
                let mid = Some(m.id);
                vec![
                    k,
                    n(mid, "Eindrücke", 75.0, Impressions, 0),
                    n(mid, "Mappe", 25.0, Assessments, 1),
                    m,
                ]
            }
            _ => self.nodes_for(seed, land),
        }
    }

    /// Baum der Vorlage für ein Notenbuch (Lerngruppe und Halbjahr). Berlin: Die Teilnote der
    /// Klausuren zählt „in der Regel bei einer Klausur je Halbjahr zu einem Drittel und bei zwei
    /// Klausuren je Halbjahr zur Hälfte“ (§ 15 Abs. 4 Satz 6 VO-GO); Leistungskurse schreiben
    /// im 1. bis 3. Kurshalbjahr zwei (§ 14 Abs. 3), die Klausur des 4. Kurshalbjahres zählt „stets
    /// zu einem Drittel“ (Satz 7). Vorschlag deshalb im LK ½, sonst ⅓; nicht gesperrt, weil eine
    /// Projektarbeit eine LK-Klausur ersetzen kann (Entscheidung 11.12.2026).
    pub fn nodes_for_book(
        self,
        seed: &str,
        land: &str,
        label: &str,
        course_type: &str,
        half: u8,
    ) -> Vec<Node> {
        let mut nodes = self.nodes_for_label(seed, land, label);
        if berlin_lk_two_exams(self, land, label, course_type, half) {
            for n in nodes.iter_mut().filter(|n| n.parent.is_none()) {
                n.weight = 50.0;
            }
        }
        nodes
    }
}

/// Leistungskurs, erkannt an der Kursart der Lerngruppe oder am Namen („Deutsch LK“, „eA“).
pub fn is_leistungskurs(label: &str, course_type: &str) -> bool {
    let lk = |w: &str| {
        let w = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_uppercase();
        matches!(w.as_str(), "LK" | "EA" | "LEISTUNGSKURS")
    };
    lk(course_type) || label.split_whitespace().any(lk)
}

/// Berliner Leistungskurs im 1. bis 3. Kurshalbjahr (zwei Klausuren je Halbjahr).
fn berlin_lk_two_exams(
    template: Template,
    land: &str,
    label: &str,
    course_type: &str,
    half: u8,
) -> bool {
    use crate::laender::{stage, Stage};
    template == Template::OberstufeSchriftlich
        && crate::laender::code(land) == "BE"
        && stage(land, label) == Stage::Qualifikation
        && is_leistungskurs(label, course_type)
        && !berlin_fourth_half(land, label, half)
}

/// 4. Kurshalbjahr in Berlin: 2. Halbjahr der Jahrgangsstufe 12 (bzw. „Q2“).
pub(crate) fn berlin_fourth_half(land: &str, label: &str, half: u8) -> bool {
    let q2 = label
        .split_whitespace()
        .next()
        .is_some_and(|w| w.to_uppercase().starts_with("Q2"));
    half == 2 && (q2 || crate::continuation::is_final_year(label, land))
}

/// Hinweis zu den Gewichten im Dialog „Gewichte, Eindrücke und Vorlage“, wo der Regelwert an
/// der Zahl der Klausuren hängt (Berlin, Qualifikationsphase).
pub fn weights_hint(land: &str, label: &str, half: u8) -> Option<String> {
    use crate::laender::{stage, Stage};
    if crate::laender::code(land) != "BE" || stage(land, label) != Stage::Qualifikation {
        return None;
    }
    if berlin_fourth_half(land, label, half) {
        return Some(
            "Berlin: Die Klausur des 4. Kurshalbjahres zählt stets ein Drittel; ohne Klausur zählt \
             nur der allgemeine Teil (§ 15 Abs. 4 VO-GO)."
                .into(),
        );
    }
    Some(
        "Berlin: Die Klausuren zählen in der Regel bei einer Klausur je Halbjahr ein Drittel, bei \
         zwei die Hälfte (§ 15 Abs. 4 VO-GO). Wird eine Klausur durch eine Projektarbeit ersetzt, \
         zählt die verbleibende in der Regel ein Drittel."
            .into(),
    )
}

impl Template {
    /// Baum der Vorlage je Land: Das Verhältnis Klausuren : Sonstige Mitarbeit 50 : 50 ist nur in
    /// NRW vorgeschrieben (§ 13 Abs. 1 APO-GOSt) und nur dort gesperrt. Niedersachsen fasst die
    /// Leistungen ohne festes Verhältnis zusammen (§ 7 Abs. 3 VO-GO). In Bayern ist die
    /// Endpunktzahl der Durchschnitt aus Schulaufgabe und kleinen Leistungsnachweisen
    /// (§ 29 Abs. 2 Satz 2 GSO), also ebenfalls fest 1 : 1. In Sachsen beschließt die
    /// Fachkonferenz die Gewichtung der beiden Teilbewertungen (§ 24 Abs. 6 SOGYA): nicht gesperrt.
    /// In Thüringen zählt die Klausur fest zu einem Drittel (§ 74 Abs. 11 ThürSchulO): gesperrt.
    /// Mecklenburg-Vorpommern: Qualifikationsphase „in der Regel“ 50 % (§ 22 Abs. 1 APVO M-V),
    /// also nicht gesperrt. Sachsen-Anhalt: Klassenarbeiten in Jg. 5–10 und der Einführungsphase
    /// 25 bis 40 %, Beschluss der Fachkonferenz (RdErl. Leistungsbewertung Nr. 4.1.10): nicht
    /// gesperrt; Qualifikationsphase je Klausur 40 % (Nr. 4.1.11), eine Klausur je Kurshalbjahr
    /// (Nr. 4.1.6): gesperrt.
    pub fn nodes_for(self, seed: &str, land: &str) -> Vec<Node> {
        let fixed = matches!(crate::laender::code(land).as_str(), "NW" | "BY");
        let n = |parent: Option<Uuid>,
                 label: &str,
                 weight: f64,
                 kind: NodeKind,
                 locked: bool,
                 pos: u32|
         -> Node {
            Node {
                id: crate::syncmeta::stable_id(&format!("node|{seed}|{label}")),
                parent,
                label: label.into(),
                weight,
                method: Method::Mean,
                kind,
                locked,
                position: pos,
            }
        };
        use NodeKind::*;
        match self {
            Template::DeutschSek1 if crate::laender::code(land) == "SL" => {
                // Saarland: je Halbjahr eine schriftliche Arbeit, ein weiterer großer
                // Leistungsnachweis und die lernprozessbezogene Gesamtnote der sonstigen
                // Leistungen, „jeweils etwa gleichgewichtet“ (Erlass Leistungsbewertung 2024,
                // 3.3.3 und 3.4.5); nicht gesperrt („kann nicht schematisch errechnet werden“,
                // § 6 Abs. 2 GymZeugnO)
                let s = n(None, "Schriftlich", 33.0, Assessments, false, 0);
                let g = n(
                    None,
                    "Großer Leistungsnachweis",
                    33.0,
                    Assessments,
                    false,
                    1,
                );
                let m = n(None, "Sonstige Leistungen", 33.0, Group, false, 2);
                let mid = Some(m.id);
                vec![
                    s,
                    g,
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                    n(mid, "Weitere", 15.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::DeutschSek1 if crate::laender::code(land) == "BB" => {
                // Brandenburg: schriftliche Arbeiten gehen in der Sek I mit 25 Prozent in die
                // abschließende Leistungsbewertung ein (VV-Leistungsbewertung Nr. 5 Abs. 6 Satz 1),
                // fest, also gesperrt. Deutsch hat laut Anlage auch in Jg. 10 zwei Klassenarbeiten;
                // Satz 2 erweitert die Regel nur auf die „sonstigen Fächer“ in Jg. 10.
                let s = n(None, "Schriftlich", 25.0, Assessments, true, 0);
                let m = n(None, "Sonstige Leistungen", 75.0, Group, true, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                    n(mid, "Weitere", 15.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::DeutschSek1 if crate::laender::code(land) == "HE" => {
                // Hessen: In Fächern mit Klassenarbeiten „machen die schriftlichen Arbeiten die
                // Hälfte der Grundlagen der Leistungsbeurteilung aus“ (§ 32 Abs. 3 Satz 1 VOGSV),
                // ohne „etwa“: fest, also gesperrt (Nutzerentscheidung 09.12.2026).
                let s = n(None, "Schriftlich", 50.0, Assessments, true, 0);
                let m = n(None, "Sonstige Mitarbeit", 50.0, Group, true, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                    n(mid, "Weitere", 15.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::DeutschSek1 if crate::laender::code(land) == "MV" => {
                // Mecklenburg-Vorpommern: In den Jahrgangsstufen 7 bis 9 des Gymnasiums gehen in
                // Deutsch die Klassenarbeiten „mit einem Anteil von 50 Prozent in die
                // Gesamtbewertung ein“ (§ 14 Abs. 5 Satz 1 LeistBewVO M-V): fest, also gesperrt.
                // Die Einführungsphase (Jg. 10) regelt `nodes_for_label`.
                let s = n(None, "Klassenarbeiten", 50.0, Assessments, true, 0);
                let m = n(None, "Sonstige Leistungen", 50.0, Group, true, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                    n(mid, "Weitere", 15.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::DeutschSek1 if crate::laender::code(land) == "ST" => {
                // Sachsen-Anhalt: Klassenarbeiten gehen in Jg. 5–10 und in der Einführungsphase
                // „mit einer besonderen Gesamtgewichtung, die einem Anteil von mindestens 25 v. H.
                // und höchstens 40 v. H. entspricht“, ein; die Fachkonferenz beschließt
                // (RdErl. Leistungsbewertung Nr. 4.1.10). Vorschlag 40 %, nicht gesperrt.
                let s = n(None, "Klassenarbeiten", 40.0, Assessments, false, 0);
                let m = n(None, "Sonstige Leistungen", 60.0, Group, false, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                    n(mid, "Weitere", 15.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::DeutschSek1 if crate::laender::code(land) == "SH" => {
                // Schleswig-Holstein: zwei Bereiche, Leistungsnachweise und Unterrichtsbeiträge
                // (Erlass Leistungsnachweise Nr. 2). „Bei der Bildung der Zeugnisnote hat der
                // Bereich der Unterrichtsbeiträge ein stärkeres Gewicht als der Bereich der
                // Leistungsnachweise“ (Fachanforderungen Allgemeiner Teil 2024, Abschnitt 6):
                // Vorschlag 40 : 60, nicht gesperrt. Kurze Tests zählen zu den Unterrichtsbeiträgen.
                let s = n(None, "Leistungsnachweise", 40.0, Assessments, false, 0);
                let m = n(None, "Unterrichtsbeiträge", 60.0, Group, false, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                    n(mid, "Weitere", 15.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::DeutschSek1 => {
                let s = n(None, "Schriftlich", 50.0, Assessments, false, 0);
                let m = n(None, "Sonstige Mitarbeit", 50.0, Group, false, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Abgaben/SÜ", 25.0, Assessments, false, 1),
                    n(mid, "Weitere", 15.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::GeschichteSek1 if crate::laender::code(land) == "ST" => {
                // Sachsen-Anhalt: in den „sonstigen versetzungsrelevanten Fächern“, also auch
                // Geschichte, mindestens eine Klassenarbeit im Schuljahr (RdErl. Leistungsbewertung
                // Nr. 4.1.3), Anteil 25 bis 40 % nach Beschluss der Fachkonferenz (Nr. 4.1.10).
                // Vorschlag 25 %, nicht gesperrt.
                let s = n(None, "Klassenarbeiten", 25.0, Assessments, false, 0);
                let m = n(None, "Sonstige Leistungen", 75.0, Group, false, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 75.0, Impressions, false, 0),
                    n(mid, "Mappe", 25.0, Assessments, false, 1),
                    m,
                ]
            }
            Template::GeschichteSek1 if crate::laender::code(land) == "HE" => {
                // Hessen: in Fächern ohne Klassenarbeiten machen die schriftlichen Arbeiten
                // (Lernkontrollen) „etwa ein Drittel“ der Grundlagen aus (§ 32 Abs. 3 VOGSV)
                let s = n(None, "Schriftlich", 33.0, Assessments, false, 0);
                let m = n(None, "Sonstige Mitarbeit", 67.0, Group, false, 1);
                let mid = Some(m.id);
                vec![
                    s,
                    n(mid, "Eindrücke", 75.0, Impressions, false, 0),
                    n(mid, "Mappe", 25.0, Assessments, false, 1),
                    m,
                ]
            }
            Template::GeschichteSek1 => {
                let m = n(None, "Sonstige Mitarbeit", 100.0, Group, false, 0);
                let mid = Some(m.id);
                vec![
                    n(mid, "Eindrücke", 60.0, Impressions, false, 0),
                    n(mid, "Mappe", 20.0, Assessments, false, 1),
                    n(mid, "Überprüfung", 20.0, Assessments, false, 2),
                    m,
                ]
            }
            Template::OberstufeSchriftlich
                if matches!(crate::laender::code(land).as_str(), "TH" | "BB") =>
            {
                // Thüringen: „Das Ergebnis der Klausur geht zu einem Drittel in die
                // Kurshalbjahresnote ein“, zwei Drittel aus sonstigen Leistungen (§ 74 Abs. 11
                // ThürSchulO): fest, also gesperrt. Brandenburg: Klausuren gehen „zu einem
                // Drittel in die Kursabschlussnote ein“ (§ 11 Abs. 1 GOSTV); ein Anderer
                // Leistungsnachweis zählt ebenfalls ein Drittel und gehört zu „Weitere“.
                let k = n(None, "Klausuren", 100.0 / 3.0, Assessments, true, 0);
                let m = n(None, "Sonstige Leistungen", 200.0 / 3.0, Group, true, 1);
                let mid = Some(m.id);
                vec![
                    k,
                    n(mid, "Eindrücke", 70.0, Impressions, false, 0),
                    n(mid, "Weitere", 30.0, Assessments, false, 1),
                    m,
                ]
            }
            Template::OberstufeSchriftlich if crate::laender::code(land) == "ST" => {
                // Sachsen-Anhalt: je Kurshalbjahr eine Klausur (RdErl. Leistungsbewertung
                // Nr. 4.1.6); „jede Klausurbewertung“ geht „mit einer Gewichtung von 40 v. H.“ in
                // die Kurshalbjahresbewertung ein (Nr. 4.1.11): fest, also gesperrt.
                let k = n(None, "Klausuren", 40.0, Assessments, true, 0);
                let m = n(None, "Sonstige Leistungen", 60.0, Group, true, 1);
                let mid = Some(m.id);
                vec![
                    k,
                    n(mid, "Eindrücke", 70.0, Impressions, false, 0),
                    n(mid, "Weitere", 30.0, Assessments, false, 1),
                    m,
                ]
            }
            Template::OberstufeSchriftlich if crate::laender::code(land) == "BE" => {
                // Berlin: Teilnote Klausuren „in der Regel bei einer Klausur je Halbjahr zu einem
                // Drittel und bei zwei Klausuren je Halbjahr zur Hälfte“ (§ 15 Abs. 4 Satz 6
                // VO-GO); Grundkurse schreiben eine, Leistungskurse zwei (§ 14 Abs. 3). „In der
                // Regel“: nicht gesperrt. Der Rest heißt dort „allgemeiner Teil“ (§ 14 Abs. 8).
                let k = n(None, "Klausuren", 100.0 / 3.0, Assessments, false, 0);
                let m = n(None, "Allgemeiner Teil", 200.0 / 3.0, Group, false, 1);
                let mid = Some(m.id);
                vec![
                    k,
                    n(mid, "Eindrücke", 70.0, Impressions, false, 0),
                    n(mid, "Weitere", 30.0, Assessments, false, 1),
                    m,
                ]
            }
            Template::OberstufeSchriftlich if crate::laender::code(land) == "SH" => {
                // Schleswig-Holstein: „die Unterrichtsbeiträge geben den Ausschlag“
                // (§ 11 Abs. 3 OAPVO); Vorschlag 40 : 60, nicht gesperrt.
                let k = n(None, "Klausuren", 40.0, Assessments, false, 0);
                let m = n(None, "Unterrichtsbeiträge", 60.0, Group, false, 1);
                let mid = Some(m.id);
                vec![
                    k,
                    n(mid, "Eindrücke", 70.0, Impressions, false, 0),
                    n(mid, "Weitere", 30.0, Assessments, false, 1),
                    m,
                ]
            }
            Template::OberstufeSchriftlich => {
                let k = n(None, "Klausuren", 50.0, Assessments, fixed, 0);
                let m = n(None, "Sonstige Mitarbeit", 50.0, Group, fixed, 1);
                let mid = Some(m.id);
                vec![
                    k,
                    n(mid, "Eindrücke", 70.0, Impressions, false, 0),
                    n(mid, "Weitere", 30.0, Assessments, false, 1),
                    m,
                ]
            }
            Template::OberstufeMuendlich => {
                let m = n(None, "Sonstige Mitarbeit", 100.0, Group, false, 0);
                let mid = Some(m.id);
                vec![
                    n(mid, "Eindrücke", 70.0, Impressions, false, 0),
                    n(mid, "Weitere", 30.0, Assessments, false, 1),
                    m,
                ]
            }
        }
    }

    pub fn scale(self) -> Scale {
        match self {
            Template::OberstufeSchriftlich | Template::OberstufeMuendlich => Scale::Points,
            _ => Scale::GradesTendency,
        }
    }
}

// ---------------------------------------------------------------- Tests (Testreihe, v0.1 Umfang Abschnitt 4)

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 0.005, "{a} ≠ {b}");
    }

    #[test]
    fn eigener_schluessel_aus_text() {
        let k = GradingKey::parse("87,5 % 1\n75: 2\n\n60 3\n45 4-\n20 5\n0 6").unwrap();
        approx(k.grade_for(88.0), 1.0);
        approx(k.grade_for(87.4), 2.0);
        approx(k.grade_for(45.0), 4.0 + THIRD);
        approx(k.grade_for(3.0), 6.0);
        // Hin und zurück ändert nichts
        assert_eq!(GradingKey::parse(&k.to_text()).unwrap(), k);
        let fk = GradingKey::deutsch_sek1();
        assert_eq!(
            GradingKey::parse(&fk.to_text()).unwrap().thresholds,
            fk.thresholds
        );
        // Fehler mit Zeilenangabe
        assert!(GradingKey::parse("").is_err());
        assert!(GradingKey::parse("50 4\n20 5").unwrap_err().contains("0 %"));
        assert!(GradingKey::parse("50 4\n60 5\n0 6")
            .unwrap_err()
            .contains("Zeile 2"));
        assert!(GradingKey::parse("50 7\n0 6")
            .unwrap_err()
            .contains("Zeile 1"));
        assert!(GradingKey::parse("50 4\n0 3").is_err());
        // Vorschau beim Tippen: ungültige und unpassende Zeilen fallen weg
        let l = GradingKey::parse_lenient("92 1\nxx 2\n75 2\n80 3\n50 7\n45 4-\n");
        assert_eq!(l.len(), 3);
        approx(l[2].0, 45.0);
        approx(l[2].1, 4.0 + THIRD);
        assert!(GradingKey::parse_lenient("abc\n\n").is_empty());
    }

    #[test]
    fn sachsen_anhalt_bewertungsschluessel_6_3_und_6_5() {
        // Nr. 6.3: ab 93/75/60/40/20 v. H. die Noten 1–5, darunter 6; ganze Noten
        // MV Sek I: fest 96/80/60/40/20, ohne Rundung (A14, zweite Runde)
        let mv = GradingKey::for_land("MV", "8a Deutsch");
        assert_eq!(mv, GradingKey::mv_sek1());
        assert_eq!(mv.grade_for(96.0), 1.0);
        assert_eq!(mv.grade_for(95.9), 2.0);
        assert_eq!(mv.grade_for(79.99), 3.0);
        assert_eq!(mv.grade_for(19.0), 6.0);
        let k = GradingKey::for_land("ST", "8a Deutsch");
        for (p, g) in [
            (93.0, 1.0),
            (92.9, 2.0),
            (75.0, 2.0),
            (60.0, 3.0),
            (40.0, 4.0),
            (39.9, 5.0),
            (20.0, 5.0),
            (19.9, 6.0),
        ] {
            approx(k.grade_for(p), g);
        }
        // Einführungsphase (Jg. 10) ebenso
        assert_eq!(GradingKey::for_land("ST", "10a Deutsch"), k);
        // Nr. 6.5, Qualifikationsphase: Punkte, als Notenwert (17 − P)/3
        let q = GradingKey::for_land("ST", "11 Deutsch");
        let points = |p: f64| (17.0 - 3.0 * q.grade_for(p)).round() as i64;
        for (p, pts) in [
            (95.0, 15),
            (94.9, 14),
            (45.0, 5),
            (40.0, 4),
            (33.0, 3),
            (27.0, 2),
            (20.0, 1),
            (19.9, 0),
        ] {
            assert_eq!(points(p), pts, "{p} %");
        }
        // andere Länder: Sek I mit dem Schlüssel der Fachkonferenz, Oberstufe mit dem Abiturschlüssel
        assert_eq!(
            GradingKey::for_land("NW", "8a Deutsch"),
            GradingKey::deutsch_sek1()
        );
        assert_eq!(
            GradingKey::for_land("MV", "11 Deutsch"),
            GradingKey::abitur()
        );
    }

    #[test]
    fn oberstufe_rechnet_mit_dem_abiturschluessel() {
        for label in ["Q1 Deutsch", "Q2 GE-ZK", "EF Deutsch"] {
            let k = GradingKey::for_land("NW", label);
            let points = |p: f64| (17.0 - 3.0 * k.grade_for(p)).round() as i64;
            for (p, pts) in [
                (95.0, 15),
                (94.9, 14),
                (46.0, 5),
                (45.0, 5),
                (44.9, 4),
                (40.0, 4),
                (39.9, 3),
                (33.0, 3),
                (32.9, 2),
                (20.0, 1),
                (19.9, 0),
            ] {
                assert_eq!(points(p), pts, "{label} {p} %");
            }
        }
        // Niedersachsen: 12 ist Qualifikationsphase
        assert_eq!(
            GradingKey::for_land("NI", "12 Deutsch"),
            GradingKey::abitur()
        );
        assert_eq!(
            GradingKey::for_land("NW", "9b Deutsch"),
            GradingKey::deutsch_sek1()
        );
    }

    #[test]
    fn ganze_noten_lesen_und_vorschlagen() {
        let key = GradingKey::deutsch_sek1();
        assert_eq!(Scale::parse("grades"), Some(Scale::Grades));
        assert_eq!(Scale::Grades.as_str(), "grades");
        for n in 1..=6u8 {
            assert_eq!(
                score_value(&n.to_string(), Scale::Grades, &key),
                Some(n as f64)
            );
        }
        // Tendenzen, 0, 7 und Unsinn sind in ganzen Noten keine Note
        for bad in ["2-", "3+", "2 -", "0", "7", "2,5", "x", "1+"] {
            assert_eq!(score_value(bad, Scale::Grades, &key), None, "{bad}");
        }
        assert_eq!(score_value(" 4 ", Scale::Grades, &key), Some(4.0));
        assert_eq!(score_value("", Scale::Grades, &key), None);

        let p = |v: f64| propose_whole(v);
        assert_eq!(
            p(2.0),
            Proposal {
                label: "2".into(),
                alternative: None
            }
        );
        assert_eq!(p(2.44).label, "2");
        assert_eq!(p(2.44).alternative, None);
        // Grenzfall 2,45–2,55: die andere Note als Alternative
        assert_eq!(
            p(2.45),
            Proposal {
                label: "2".into(),
                alternative: Some("3".into())
            }
        );
        assert_eq!(
            p(2.5),
            Proposal {
                label: "3".into(),
                alternative: Some("2".into())
            }
        );
        assert_eq!(
            p(2.55),
            Proposal {
                label: "3".into(),
                alternative: Some("2".into())
            }
        );
        assert_eq!(p(2.56).alternative, None);
        assert_eq!(p(2.56).label, "3");
        // Ränder: 1+ (0,67) bleibt 1, 6 bleibt 6, 5,5 ist Grenzfall 5/6
        assert_eq!(p(2.0 / 3.0).label, "1");
        assert_eq!(
            p(6.0),
            Proposal {
                label: "6".into(),
                alternative: None
            }
        );
        assert_eq!(
            p(5.5),
            Proposal {
                label: "6".into(),
                alternative: Some("5".into())
            }
        );
        assert_eq!(
            p(1.0),
            Proposal {
                label: "1".into(),
                alternative: None
            }
        );
    }

    #[test]
    fn tendenzen_lesen_und_anzeigen() {
        approx(parse_tendency("2-").unwrap(), 2.333);
        approx(parse_tendency("3+").unwrap(), 2.667);
        approx(parse_tendency("1+").unwrap(), 0.667);
        approx(parse_tendency("4 −").unwrap(), 4.333);
        assert_eq!(parse_tendency("6+"), None);
        assert_eq!(parse_tendency("7"), None);
        assert_eq!(tendency_label(7.0 / 3.0), "2\u{2212}");
        assert_eq!(tendency_label(8.0 / 3.0), "3+");
        assert_eq!(tendency_label(4.0), "4");
        assert_eq!(tendency_label(2.0 / 3.0), "1+");
        // keine „6+“
        assert_eq!(tendency_label(17.0 / 3.0), "6");
        assert_eq!(tendency_label(5.6), "5−");
        assert_eq!(propose_tendency(5.5).label, "5−");
        assert_eq!(propose_tendency(5.7).label, "6");
        assert_eq!(propose_tendency(5.66).alternative.as_deref(), Some("6"));
        assert_eq!(propose_tendency(5.83).label, "6");
        assert!(parse_tendency(&propose_tendency(5.67).label).is_some());
    }

    #[test]
    fn punkte_und_prozent() {
        let k = GradingKey::deutsch_sek1();
        approx(score_value("11", Scale::Points, &k).unwrap(), 2.0);
        approx(score_value("15", Scale::Points, &k).unwrap(), 2.0 / 3.0);
        assert_eq!(score_value("16", Scale::Points, &k), None);
        // Bestehensgrenze 45 %: 45 % = 4−, 44 % = 5+
        approx(score_value("45 %", Scale::Percent, &k).unwrap(), 4.333);
        approx(score_value("44,9", Scale::Percent, &k).unwrap(), 4.667);
        approx(score_value("92", Scale::Percent, &k).unwrap(), 1.0);
    }

    /// Beispiele aus Notenbuch.md, Abschnitt 2 (Vergleich der Kennlinien).
    #[test]
    fn kennlinien_wie_im_konzept() {
        let a = ["+", "+", "+", "o", "+", "--", "+", "+"];
        let b = ["++", "++", "+", "++", "+", "++", "o", "++"];
        let c = ["-", "o", "-", "--", "o", "-", "-", "o"];
        let mut lin = Curve::linear();
        lin.dampen_outliers = false;
        approx(evaluate_impressions(&a, &lin).unwrap().value, 2.5);
        approx(evaluate_impressions(&b, &lin).unwrap().value, 1.5);
        approx(evaluate_impressions(&c, &lin).unwrap().value, 3.75);
        let tt = Curve::teachertool();
        approx(evaluate_impressions(&a, &tt).unwrap().value, 2.625);
        approx(evaluate_impressions(&b, &tt).unwrap().value, 1.292);
        approx(evaluate_impressions(&c, &tt).unwrap().value, 4.042);
        let damp = Curve::linear();
        approx(evaluate_impressions(&a, &damp).unwrap().value, 2.167);
        approx(evaluate_impressions(&b, &damp).unwrap().value, 1.333);
        approx(evaluate_impressions(&c, &damp).unwrap().value, 3.667);
        // unter 8 Eindrücken wird nicht abgefedert, unter 4 ist es unsicher
        let r = evaluate_impressions(&["+", "--", "+"], &damp).unwrap();
        approx(r.value, 3.0);
        assert!(r.dropped.is_empty() && r.below_threshold);
    }

    /// „Entwicklung berücksichtigen“: Der k-te gezählte Eindruck (in zeitlicher Reihenfolge) hat
    /// das Gewicht k. Bisher von keinem Test erfasst; die Mutationstests vom 19.12.2026 konnten
    /// die Gewichte verfälschen, ohne dass etwas fehlschlug.
    /// Vorlagenwahl nach dem Namen und feste Gewichte der Länder-Vorlagen, die sonst nur über
    /// den Klausuranteil geprüft wären.
    #[test]
    fn vorlagenwahl_und_restgewichte() {
        assert_eq!(
            Template::suggest_for("8b Geschichte", "NW"),
            Template::GeschichteSek1
        );
        assert_eq!(
            Template::suggest_for("8b GE", "NW"),
            Template::GeschichteSek1
        );
        assert_eq!(
            Template::suggest_for("8b Deutsch", "NW"),
            Template::DeutschSek1
        );
        let ge = Template::GeschichteSek1.nodes_for("x", "NW");
        let top = |nodes: &[Node], label: &str| {
            nodes
                .iter()
                .find(|n| n.parent.is_none() && n.label == label)
                .unwrap()
                .weight
        };
        // NRW Geschichte Sek I: keine Klassenarbeiten, nur Sonstige Mitarbeit
        assert_eq!(top(&ge, "Sonstige Mitarbeit"), 100.0);
        assert!(ge.iter().all(|n| n.label != "Klausuren"));
        // Mecklenburg-Vorpommern, Einführungsphase Geschichte: 1/3 : 2/3, darin 75 : 25
        let mvg = Template::GeschichteSek1.nodes_for_label("x", "MV", "10a Geschichte");
        assert!((top(&mvg, "Sonstige Leistungen") - 200.0 / 3.0).abs() < 1e-9);
        let inner: Vec<f64> = mvg
            .iter()
            .filter(|n| n.parent.is_some())
            .map(|n| n.weight)
            .collect();
        assert_eq!(inner, vec![75.0, 25.0]);
        // Berlin, Oberstufe: Klausuren 1/3, „Allgemeiner Teil“ 2/3, darin 70 : 30
        let be = Template::OberstufeSchriftlich.nodes_for("x", "BE");
        assert!((top(&be, "Allgemeiner Teil") - 200.0 / 3.0).abs() < 1e-9);
        let inner: Vec<f64> = be
            .iter()
            .filter(|n| n.parent.is_some())
            .map(|n| n.weight)
            .collect();
        assert_eq!(inner, vec![70.0, 30.0]);
    }

    /// Bayern: genau 1,0 Punkte bleiben 1 Punkt, nur darunter wird nicht aufgerundet.
    #[test]
    fn bayern_grenze_ein_punkt() {
        let v = |p: f64| (17.0 - p) / 3.0;
        assert_eq!(propose_points_by(v(1.0)).label, "1");
        assert_eq!(propose_points_by(v(0.99)).label, "0");
        assert_eq!(propose_points_by(v(0.0)).label, "0");
        assert_eq!(propose_points_by(v(15.0)).label, "15");
    }

    #[test]
    fn entwicklung_beruecksichtigen() {
        let mut dev = Curve::linear();
        dev.dampen_outliers = false;
        dev.develop = true;
        // Werte 5, 3, 2, 1 mit Gewichten 1–4: (5 + 6 + 6 + 4) / 10
        let besser = ["--", "o", "+", "++"];
        let r = evaluate_impressions(&besser, &dev).unwrap();
        approx(r.value, 2.1);
        assert!(r
            .explanation
            .iter()
            .any(|e| e.contains("Entwicklung berücksichtigt")));
        // Dieselben Eindrücke umgekehrt: (1 + 4 + 9 + 20) / 10. Die Reihenfolge zählt.
        let schlechter = ["++", "+", "o", "--"];
        approx(evaluate_impressions(&schlechter, &dev).unwrap().value, 3.4);
        // Ohne Entwicklung beide gleich: 11 / 4
        let mut flat = dev.clone();
        flat.develop = false;
        approx(evaluate_impressions(&besser, &flat).unwrap().value, 2.75);
        approx(
            evaluate_impressions(&schlechter, &flat).unwrap().value,
            2.75,
        );
        assert!(!evaluate_impressions(&besser, &flat)
            .unwrap()
            .explanation
            .iter()
            .any(|e| e.contains("Entwicklung")));
        // Ein einziger Eindruck: Gewicht spielt keine Rolle
        approx(evaluate_impressions(&["o"], &dev).unwrap().value, 3.0);
        // Gleiche Eindrücke bleiben gleich, egal wie gewichtet
        approx(
            evaluate_impressions(&["+", "+", "+"], &dev).unwrap().value,
            2.0,
        );

        // Mit Abfedern: erst fallen bester (der erste) und schlechtester heraus, dann zählen die
        // übrigen sechs mit Gewichten 1–6: Werte 4, 4, 3, 4, 4, 3 → 75 / 21
        let mut both = Curve::linear();
        both.develop = true;
        let c = ["-", "o", "-", "--", "o", "-", "-", "o"];
        let r = evaluate_impressions(&c, &both).unwrap();
        assert_eq!(r.dropped, vec![1, 3]);
        approx(r.value, 75.0 / 21.0);
        // Anzahl und „unsicher“ hängen nicht von der Gewichtung ab
        assert_eq!(r.count, 8);
        assert!(!r.below_threshold);
        assert!(
            evaluate_impressions(&["+", "-"], &dev)
                .unwrap()
                .below_threshold
        );
    }

    #[test]
    fn vorschlag_mit_grenzfall() {
        assert_eq!(propose_tendency(2.41).label, "2\u{2212}");
        assert_eq!(propose_tendency(2.41).alternative, None);
        assert_eq!(propose_tendency(2.55).label, "3+");
        // genau zwischen 2− (2,33) und 3+ (2,67)
        let g = propose_tendency(2.5);
        assert_eq!(
            (g.label.as_str(), g.alternative.as_deref()),
            ("3+", Some("2\u{2212}"))
        );
        assert_eq!(propose_points(2.0).label, "11");
        let p = propose_points(2.5); // 9,5 Punkte
        assert_eq!(
            (p.label.as_str(), p.alternative.as_deref()),
            ("10", Some("9"))
        );
        assert_eq!(propose_points(0.5).label, "15");
    }

    struct Book {
        nodes: Vec<Node>,
        assessments: Vec<Assessment>,
        scores: HashMap<Uuid, (String, ScoreStatus)>,
    }

    impl Book {
        fn new(t: Template) -> Self {
            Book {
                nodes: t.nodes("test"),
                assessments: vec![],
                scores: HashMap::new(),
            }
        }
        fn node(&self, label: &str) -> Uuid {
            self.nodes.iter().find(|n| n.label == label).unwrap().id
        }
        fn add(&mut self, node: &str, label: &str, scale: Scale, raw: Option<&str>) -> Uuid {
            let a = Assessment {
                id: Uuid::now_v7(),
                node: self.node(node),
                label: label.into(),
                scale,
                counts: true,
                position: self.assessments.len() as u32,
            };
            if let Some(r) = raw {
                self.scores.insert(a.id, (r.into(), ScoreStatus::Value));
            }
            let id = a.id;
            self.assessments.push(a);
            id
        }
        fn eval(&self, imp: Option<&ImpressionResult>) -> Evaluation {
            let scores = &self.scores;
            evaluate(
                &self.nodes,
                &self.assessments,
                &|id| scores.get(&id).cloned(),
                imp,
                &GradingKey::deutsch_sek1(),
            )
        }
    }

    /// Testreihe 1: Deutsch Sek I – 2 KA, SoMi mit Eindrücken und Abgaben, ein Nachschreiber.
    #[test]
    fn deutsch_sek1_mit_nachschreiber() {
        let mut b = Book::new(Template::DeutschSek1);
        b.add("Schriftlich", "KA 1", Scale::GradesTendency, Some("2-"));
        let ka2 = b.add("Schriftlich", "KA 2", Scale::GradesTendency, None);
        b.add("Abgaben/SÜ", "SÜ 1", Scale::GradesTendency, Some("2"));
        let imp = evaluate_impressions(&["+", "+", "o", "+", "++"], &Curve::linear()).unwrap();
        approx(imp.value, 2.0);
        // KA 2 offen: Schriftlich = 2,33; SoMi = (2,0·60 + 2·25)/85 (Weitere leer, umverteilt)
        let e = b.eval(Some(&imp));
        let somi = (imp.value * 60.0 + 2.0 * 25.0) / 85.0;
        approx(e.value.unwrap(), (7.0 / 3.0 + somi) / 2.0);
        assert!(e.explanation.iter().any(|l| l.contains("KA 2: noch offen")));
        assert!(e.explanation.iter().any(|l| l.contains("umverteilt")));

        // Nachschreiben zählt wie leer
        b.scores
            .insert(ka2, (String::new(), ScoreStatus::MakeupPending));
        let e2 = b.eval(Some(&imp));
        approx(e2.value.unwrap(), e.value.unwrap());
        assert!(e2.explanation.iter().any(|l| l.contains("nachschreiben")));

        // nachgeschrieben: 3+
        b.scores.insert(ka2, ("3+".into(), ScoreStatus::Value));
        let e3 = b.eval(Some(&imp));
        approx(e3.value.unwrap(), (2.5 + somi) / 2.0);
    }

    /// Rechenweg als Aufstellung (13.12.2026): Anteile auf der Ebene und an der Gesamtnote,
    /// Einzelleistungen mit Status, Umverteilung als ganzer Satz.
    #[test]
    fn rechenweg_als_aufstellung() {
        let mut b = Book::new(Template::DeutschSek1);
        b.add("Schriftlich", "KA 1", Scale::GradesTendency, Some("2-"));
        b.add("Schriftlich", "KA 2", Scale::GradesTendency, None);
        b.add("Abgaben/SÜ", "SÜ 1", Scale::GradesTendency, Some("2"));
        let imp = evaluate_impressions(&["+", "+", "o", "+", "++"], &Curve::linear()).unwrap();
        let e = b.eval(Some(&imp));
        let row = |l: &str| e.breakdown.iter().find(|r| r.label == l).unwrap();

        let schr = row("Schriftlich");
        assert_eq!(schr.depth, 0);
        approx(schr.share.unwrap(), 50.0);
        approx(schr.total_share.unwrap(), 50.0);
        assert_eq!(schr.items.len(), 2);
        assert!(schr.items[0].counts);
        assert_eq!(schr.items[1].note.as_deref(), Some("noch offen"));

        let somi = row("Sonstige Mitarbeit");
        assert!(somi.group);
        let eindr = row("Eindrücke");
        assert_eq!(eindr.depth, 1);
        approx(eindr.share.unwrap(), 60.0 * 100.0 / 85.0);
        approx(eindr.total_share.unwrap(), 60.0 * 50.0 / 85.0);
        assert_eq!(eindr.detail.as_deref(), Some("5 Eindrücke"));
        let weitere = row("Weitere");
        assert!(weitere.share.is_none() && weitere.total_share.is_none());
        assert_eq!(weitere.detail.as_deref(), Some("keine Leistungen"));
        assert!(e
            .notes
            .iter()
            .any(|n| n == "Weitere hat noch keinen Wert. Das Gewicht geht anteilig an Eindrücke und Abgaben/SÜ."));

        // Anteile an der Gesamtnote ergeben zusammen 100 %
        let leaves: f64 = e
            .breakdown
            .iter()
            .filter(|r| !r.group)
            .filter_map(|r| r.total_share)
            .sum();
        approx(leaves, 100.0);
    }

    /// Testreihe 2: Geschichte Sek I – nur SoMi mit Mappe.
    #[test]
    fn geschichte_nur_somi() {
        let mut b = Book::new(Template::GeschichteSek1);
        b.add("Mappe", "Mappe", Scale::GradesTendency, Some("2+"));
        let imp = evaluate_impressions(&["o", "+", "o", "o", "+"], &Curve::linear()).unwrap();
        let e = b.eval(Some(&imp));
        // Überprüfung leer → Eindrücke 60, Mappe 20 → 75 : 25
        approx(e.value.unwrap(), (2.6 * 60.0 + (5.0 / 3.0) * 20.0) / 80.0);
        assert_eq!(propose_tendency(e.value.unwrap()).label, "2\u{2212}");
    }

    /// C-Punkt (zweite Runde): Gewicht 0 zählt nicht; alle 0 ergibt gleiche Anteile statt NaN.
    #[test]
    fn gewicht_null() {
        let mut b = Book::new(Template::GeschichteSek1);
        let mappe = b.node("Mappe");
        b.nodes.iter_mut().find(|n| n.id == mappe).unwrap().weight = 0.0;
        b.add("Mappe", "Mappe", Scale::GradesTendency, Some("1"));
        let e = b.eval(None);
        assert!(e.value.is_none(), "{:?}", e.explanation);
        assert!(e
            .explanation
            .iter()
            .any(|l| l.contains("Gewicht 0, zählt nicht: Mappe")));
        // Property-Test 19.12.2026: Der Hinweis sagt, worauf der Vorschlag wartet
        assert!(
            e.notes
                .iter()
                .any(|n| n.contains("noch keinen Wert. Bis dahin gibt es hier keinen Vorschlag")),
            "{:?}",
            e.notes
        );
        // Mit Eindrücken zählen nur sie
        let imp = evaluate_impressions(&["o", "o", "o", "o", "o"], &Curve::linear()).unwrap();
        approx(b.eval(Some(&imp)).value.unwrap(), 3.0);
        // Alle Gewichte 0: gleiche Anteile, kein „NaN“
        for n in &mut b.nodes {
            n.weight = 0.0;
        }
        let e = b.eval(Some(&imp));
        approx(e.value.unwrap(), 2.0);
        assert!(
            !e.explanation.iter().any(|l| l.contains("NaN")),
            "{:?}",
            e.explanation
        );
    }

    /// Testreihe 3: Q1 Deutsch GK – Klausuren + SoMi 50 : 50, Punkte.
    #[test]
    fn oberstufe_klausuren_und_somi() {
        let mut b = Book::new(Template::OberstufeSchriftlich);
        assert!(b
            .nodes
            .iter()
            .filter(|n| n.parent.is_none())
            .all(|n| n.locked));
        b.add("Klausuren", "K1", Scale::Points, Some("11"));
        b.add("Klausuren", "K2", Scale::Points, Some("8"));
        b.add("Weitere", "Referat", Scale::Points, Some("13"));
        let imp = evaluate_impressions(&["+", "+", "o", "+", "+", "o"], &Curve::linear()).unwrap();
        let e = b.eval(Some(&imp));
        let klaus = (2.0 + 3.0) / 2.0; // 11 P = 2,0; 8 P = 3,0
        let somi = (imp.value * 70.0 + (4.0 / 3.0) * 30.0) / 100.0;
        approx(e.value.unwrap(), (klaus + somi) / 2.0);
        let p = propose_points(e.value.unwrap());
        assert!(!p.label.is_empty());
    }

    /// Testreihe 4: Q2 Zusatzkurs – nur SoMi; „zählt nicht“ und „schlechteste streicht“.
    #[test]
    fn zusatzkurs_zaehlt_nicht_und_streichen() {
        let mut b = Book::new(Template::OberstufeMuendlich);
        let weitere = b.node("Weitere");
        b.nodes.iter_mut().find(|n| n.id == weitere).unwrap().method = Method::MeanDropWorst;
        b.add("Weitere", "Test 1", Scale::Points, Some("12"));
        b.add("Weitere", "Test 2", Scale::Points, Some("3"));
        b.add("Weitere", "Test 3", Scale::Points, Some("9"));
        let probe = b.add("Weitere", "Probetest", Scale::Points, Some("0"));
        b.assessments
            .iter_mut()
            .find(|a| a.id == probe)
            .unwrap()
            .counts = false;
        let e = b.eval(None);
        // ohne Eindrücke: nur Weitere; 3 P (4,67) gestrichen; Ø aus 12 P (1,67) und 9 P (2,67)
        approx(e.value.unwrap(), (5.0 / 3.0 + 8.0 / 3.0) / 2.0);
        assert!(e
            .explanation
            .iter()
            .any(|l| l.contains("Probetest zählt nicht")));
        assert!(e.explanation.iter().any(|l| l.contains("schlechteste")));
    }

    #[test]
    fn notenspiegel_stufen() {
        let k = GradingKey::deutsch_sek1();
        let tend = |s: &str| parse_tendency(s).unwrap();
        assert_eq!(whole_grade(tend("1+")), 1);
        assert_eq!(whole_grade(tend("1-")), 1);
        assert_eq!(whole_grade(tend("2+")), 2);
        assert_eq!(whole_grade(tend("4-")), 4);
        assert_eq!(whole_grade(6.0), 6);
        let p = |x: &str| score_value(x, Scale::Points, &k).unwrap();
        assert_eq!(
            ["15", "13", "12", "10", "7", "4", "3", "1", "0"].map(|x| whole_grade(p(x))),
            [1, 1, 2, 2, 3, 4, 5, 5, 6]
        );
        let d = distribution(&[tend("2-"), tend("2"), tend("3+"), tend("5")]);
        assert_eq!(d.counts, [0, 2, 1, 0, 1, 0]);
        assert_eq!(d.n, 4);
        assert!((d.mean.unwrap() - (7.0 / 3.0 + 2.0 + 8.0 / 3.0 + 5.0) / 4.0).abs() < 1e-9);
    }

    #[test]
    fn vorlage_aus_dem_namen() {
        assert_eq!(Template::suggest("9b Deutsch"), Template::DeutschSek1);
        assert_eq!(Template::suggest("8a Geschichte"), Template::GeschichteSek1);
        assert_eq!(
            Template::suggest("Q1 Deutsch G3"),
            Template::OberstufeSchriftlich
        );
        assert_eq!(
            Template::suggest("Q2 Geschichte Z2"),
            Template::OberstufeMuendlich
        );
        assert_eq!(Template::suggest("EF Deutsch G1"), Template::DeutschSek1);
        // Niedersachsen: Punkte ab Jg. 11 (§ 7 Abs. 2 VO-GO)
        assert_eq!(
            Template::suggest_for("11b Deutsch", "NI"),
            Template::OberstufeSchriftlich
        );
        assert_eq!(
            Template::suggest_for("12 Deutsch eA", "NI"),
            Template::OberstufeSchriftlich
        );
        assert_eq!(
            Template::suggest_for("11b Deutsch", "NW"),
            Template::DeutschSek1
        );
    }

    #[test]
    fn oberstufe_gesperrt_nur_in_nrw() {
        let nw = Template::OberstufeSchriftlich.nodes_for("x", "NRW");
        assert!(nw.iter().filter(|n| n.parent.is_none()).all(|n| n.locked));
        let ni = Template::OberstufeSchriftlich.nodes_for("x", "NI");
        assert!(ni.iter().all(|n| !n.locked));
        assert_eq!(nw.len(), ni.len());
        // Baden-Württemberg: Gewichtung gibt die Lehrkraft bekannt (§ 7 Abs. 1 NVO), frei
        let bw = Template::OberstufeSchriftlich.nodes_for("x", "BW");
        assert!(bw.iter().all(|n| !n.locked));
        assert_eq!(
            Template::suggest_for("J1 Deutsch", "BW"),
            Template::OberstufeSchriftlich
        );
        // Bayern: W-Seminar und 13/2 auf grundlegendem Niveau nur kleine Leistungsnachweise
        assert_eq!(
            Template::suggest_for_half("Q12 W-Seminar Kleist", "BY", 1),
            Template::OberstufeMuendlich
        );
        assert_eq!(
            Template::suggest_for_half("13 Geschichte gA", "BY", 2),
            Template::OberstufeMuendlich
        );
        assert_eq!(
            Template::suggest_for_half("13 Geschichte gA", "BY", 1),
            Template::OberstufeSchriftlich
        );
        assert_eq!(
            Template::suggest_for_half("13 Deutsch", "BY", 2),
            Template::OberstufeSchriftlich
        );
        assert_eq!(
            Template::suggest_for_half("Q12 W-Seminar", "NW", 1),
            Template::suggest_for("Q12 W-Seminar", "NW")
        );
        // keine Aufrundung zur Endpunktzahl 1 (§ 29 Abs. 2 Satz 5 GSO)
        let v = |p: f64| (17.0 - p) / 3.0;
        assert_eq!(propose_points_by(v(0.6)).label, "0");
        assert_eq!(propose_points(v(0.6)).label, "1");
        assert_eq!(propose_points_by(v(1.4)).label, "1");
        assert_eq!(
            propose_points_by(v(7.5)).label,
            propose_points(v(7.5)).label
        );
        // Einführungsphase (G9: Klasse 11) mit Noten nach den allgemeinen Regeln
        assert_eq!(
            Template::suggest_for("11a Deutsch", "BW"),
            Template::DeutschSek1
        );
        // Hessen: Punkte schon in der Einführungsphase (§ 9 Abs. 1 OAVO), Gewichte frei
        // (§ 9 Abs. 2 OAVO: Unterrichtsleistungen „mindestens so bedeutsam“)
        assert_eq!(
            Template::suggest_for("E1 Deutsch", "HE"),
            Template::OberstufeSchriftlich
        );
        assert_eq!(
            Template::suggest_for("10a Deutsch", "HE"),
            Template::DeutschSek1
        );
        let he = Template::OberstufeSchriftlich.nodes_for("x", "HE");
        assert!(he.iter().all(|n| !n.locked));
        // Geschichte in Hessen: Lernkontrollen etwa ein Drittel (§ 32 Abs. 3 VOGSV)
        let ge = Template::GeschichteSek1.nodes_for("x", "HE");
        assert!(ge
            .iter()
            .any(|n| n.parent.is_none() && n.label == "Schriftlich" && n.weight == 33.0));
        let ge_nw = Template::GeschichteSek1.nodes_for("x", "NW");
        assert!(!ge_nw.iter().any(|n| n.label == "Schriftlich"));
        // Deutsch in Hessen: schriftliche Arbeiten „die Hälfte“ (§ 32 Abs. 3 VOGSV), gesperrt
        let de = Template::DeutschSek1.nodes_for("x", "HE");
        let top: Vec<_> = de.iter().filter(|n| n.parent.is_none()).collect();
        assert!(top.iter().all(|n| n.locked && n.weight == 50.0));
        // Rheinland-Pfalz: Punkte ab Jahrgangsstufe 11 (§ 53 Abs. 3, § 80 Abs. 4 ÜSchO)
        assert_eq!(
            Template::suggest_for("11 Deutsch GK", "RP"),
            Template::OberstufeSchriftlich
        );
        assert!(Template::DeutschSek1
            .nodes_for("x", "RP")
            .iter()
            .any(|n| n.label == "Schriftlich" && n.weight == 50.0 && !n.locked));
        // Saarland: Einführungsphase nach der Zeugnisordnung 5–10 (Noten, § 26 Abs. 1 GOS-VO),
        // Hauptphase mit Punkten; Deutsch Sek I drei etwa gleiche Teile (Erlass 2024, 3.4.5)
        assert_eq!(
            Template::suggest_for("11 Deutsch", "SL"),
            Template::DeutschSek1
        );
        assert_eq!(
            Template::suggest_for("12 Deutsch LK", "SL"),
            Template::OberstufeSchriftlich
        );
        let sl = Template::DeutschSek1.nodes_for("x", "SL");
        let top: Vec<_> = sl.iter().filter(|n| n.parent.is_none()).collect();
        assert_eq!(top.len(), 3);
        assert!(top.iter().all(|n| n.weight == 33.0 && !n.locked));
        assert!(top.iter().any(|n| n.label == "Schriftlich"));
        // Geschichte: Kl. 5–7 nur Sonstige Leistungen, Kl. 8–10 großer Leistungsnachweis etwa
        // gleich gewichtet (Erlass 2024, 3.3.4 und 3.4.5), nicht gesperrt
        assert!(Template::GeschichteSek1
            .nodes_for_label("x", "SL", "7a Geschichte")
            .iter()
            .all(|n| n.label != "Großer Leistungsnachweis"));
        for l in ["8a Geschichte", "10b Geschichte"] {
            let g = Template::GeschichteSek1.nodes_for_label("x", "SL", l);
            let top: Vec<_> = g.iter().filter(|n| n.parent.is_none()).collect();
            assert_eq!(top.len(), 2);
            assert!(top.iter().all(|n| n.weight == 50.0 && !n.locked));
            assert!(top.iter().any(|n| n.label == "Großer Leistungsnachweis"));
        }
        assert!(Template::OberstufeSchriftlich
            .nodes_for("x", "SL")
            .iter()
            .all(|n| !n.locked));
        // Sachsen (G8): 11/12 mit Punkten (§ 25 Abs. 2 SOGYA); Gewichtung der beiden
        // Teilbewertungen beschließt die Fachkonferenz (§ 24 Abs. 6 SOGYA), also nicht gesperrt
        assert_eq!(
            Template::suggest_for("10b Deutsch", "SN"),
            Template::DeutschSek1
        );
        assert_eq!(
            Template::suggest_for("11 Deutsch GK", "SN"),
            Template::OberstufeSchriftlich
        );
        assert!(Template::DeutschSek1
            .nodes_for("x", "SN")
            .iter()
            .any(|n| n.label == "Schriftlich" && n.weight == 50.0 && !n.locked));
        assert!(Template::OberstufeSchriftlich
            .nodes_for("x", "SN")
            .iter()
            .all(|n| !n.locked));
        // Schleswig-Holstein (G9): Einführungsphase mit Noten und Tendenz, die den Punkten
        // entsprechen (§ 11 Abs. 2 OAPVO), Qualifikationsphase mit Punkten; nichts gesperrt
        assert_eq!(
            Template::suggest_for("11 Deutsch", "SH"),
            Template::DeutschSek1
        );
        assert_eq!(
            Template::suggest_for("12 Deutsch eA", "SH"),
            Template::OberstufeSchriftlich
        );
        assert!(Template::DeutschSek1
            .nodes_for("x", "SH")
            .iter()
            .all(|n| !n.locked));
        // Sek I: Leistungsnachweise und Unterrichtsbeiträge (Erlass Nr. 2), die Unterrichtsbeiträge
        // mit stärkerem Gewicht (Fachanforderungen Allgemeiner Teil 2024): 40 : 60; in der
        // Oberstufe geben die Unterrichtsbeiträge den Ausschlag (§ 11 Abs. 3 OAPVO): 40 : 60
        let top = |v: Vec<Node>| -> Vec<(String, f64)> {
            v.into_iter()
                .filter(|n| n.parent.is_none())
                .map(|n| (n.label, n.weight))
                .collect()
        };
        assert_eq!(
            top(Template::DeutschSek1.nodes_for_label("x", "SH", "8a Deutsch")),
            vec![
                ("Leistungsnachweise".to_string(), 40.0),
                ("Unterrichtsbeiträge".to_string(), 60.0)
            ]
        );
        assert_eq!(
            top(Template::DeutschSek1.nodes_for_label("x", "SH", "11 Deutsch")),
            vec![
                ("Leistungsnachweise".to_string(), 40.0),
                ("Unterrichtsbeiträge".to_string(), 60.0)
            ]
        );
        let q = Template::OberstufeSchriftlich.nodes_for_label("x", "SH", "12 Deutsch eA");
        assert!(q.iter().all(|n| !n.locked));
        assert_eq!(
            top(q),
            vec![
                ("Klausuren".to_string(), 40.0),
                ("Unterrichtsbeiträge".to_string(), 60.0)
            ]
        );
        // Thüringen (G8): Einführungsphase (10) mit Noten (Punkte erst in der
        // Qualifikationsphase, § 74 Abs. 1 ThürSchulO); Klausur 1/3, Sonstiges 2/3, gesperrt
        // (§ 74 Abs. 11)
        assert_eq!(
            Template::suggest_for("10b Deutsch", "TH"),
            Template::DeutschSek1
        );
        assert_eq!(
            Template::suggest_for("11 Deutsch eA", "TH"),
            Template::OberstufeSchriftlich
        );
        let th = Template::OberstufeSchriftlich.nodes_for("x", "TH");
        let top: Vec<_> = th.iter().filter(|n| n.parent.is_none()).collect();
        assert_eq!(top.len(), 2);
        assert!(top.iter().all(|n| n.locked));
        let k = top.iter().find(|n| n.label == "Klausuren").unwrap();
        let total: f64 = top.iter().map(|n| n.weight).sum();
        assert!((k.weight / total - 1.0 / 3.0).abs() < 1e-9);
        assert!(Template::DeutschSek1
            .nodes_for("x", "TH")
            .iter()
            .all(|n| !n.locked));
        // Brandenburg: Sek I schriftliche Arbeiten 25 % (VV-Leistungsbewertung Nr. 5 Abs. 6),
        // Jg. 10 mit Noten, Q-Phase Klausuren 1/3 gesperrt (§ 11 Abs. 1 GOSTV)
        assert_eq!(
            Template::suggest_for("10a Deutsch", "BB"),
            Template::DeutschSek1
        );
        let bb = Template::DeutschSek1.nodes_for("x", "BB");
        let s = bb.iter().find(|n| n.label == "Schriftlich").unwrap();
        assert_eq!(s.weight, 25.0);
        assert!(bb.iter().filter(|n| n.parent.is_none()).all(|n| n.locked));
        let bbq = Template::OberstufeSchriftlich.nodes_for("x", "BB");
        let k = bbq.iter().find(|n| n.label == "Klausuren").unwrap();
        assert!(k.locked && (k.weight - 100.0 / 3.0).abs() < 1e-9);
        // Berlin: Sek I schriftlich „etwa zur Hälfte“ (§ 20 Abs. 4 Sek I-VO), nicht gesperrt;
        // Q-Phase Klausuren in der Regel 1/3 (§ 15 Abs. 4 VO-GO), nicht gesperrt
        assert_eq!(
            Template::suggest_for("10a Deutsch", "BE"),
            Template::DeutschSek1
        );
        let be = Template::DeutschSek1.nodes_for("x", "BE");
        let s = be.iter().find(|n| n.label == "Schriftlich").unwrap();
        assert_eq!(s.weight, 50.0);
        assert!(be.iter().all(|n| !n.locked));
        assert_eq!(
            Template::suggest_for("11 Deutsch LK", "BE"),
            Template::OberstufeSchriftlich
        );
        let beq = Template::OberstufeSchriftlich.nodes_for("x", "BE");
        let k = beq.iter().find(|n| n.label == "Klausuren").unwrap();
        assert!(!k.locked && (k.weight - 100.0 / 3.0).abs() < 1e-9);
        assert!(beq.iter().any(|n| n.label == "Allgemeiner Teil"));
        // Hamburg: kein festes Verhältnis, weder in der Sek I (§ 2 Abs. 1 APO-GrundStGy) noch
        // in der Studienstufe (§ 10 Abs. 1 APO-AH); Jg. 10 mit Noten
        assert_eq!(
            Template::suggest_for("10a Deutsch", "HH"),
            Template::DeutschSek1
        );
        assert!(Template::DeutschSek1
            .nodes_for("x", "HH")
            .iter()
            .all(|n| !n.locked));
        assert!(Template::OberstufeSchriftlich
            .nodes_for("x", "HH")
            .iter()
            .all(|n| !n.locked));
        // Bremen: Einführungsphase mit Punkten (§ 21 Zeugnisverordnung), kein festes Verhältnis
        // (§ 3 Abs. 3 Zeugnisverordnung, § 12 Abs. 1 GyO-VO)
        assert_eq!(
            Template::suggest_for("10a Deutsch", "HB"),
            Template::OberstufeSchriftlich
        );
        assert_eq!(
            Template::suggest_for("9a Deutsch", "HB"),
            Template::DeutschSek1
        );
        assert!(Template::DeutschSek1
            .nodes_for("x", "HB")
            .iter()
            .all(|n| !n.locked));
        assert!(Template::OberstufeSchriftlich
            .nodes_for("x", "HB")
            .iter()
            .all(|n| !n.locked));
        // Mecklenburg-Vorpommern: Jg. 7–9 Deutsch Klassenarbeiten 50 % fest (§ 14 Abs. 5
        // LeistBewVO M-V); Einführungsphase mit Noten, Klausuren je nach Zahl 40 % bzw. 1/3,
        // nicht gesperrt (§ 21 Abs. 4 APVO M-V); Q-Phase „in der Regel“ 50 % (§ 22 Abs. 1)
        assert_eq!(
            Template::suggest_for("10a Deutsch", "MV"),
            Template::DeutschSek1
        );
        let mv = Template::DeutschSek1.nodes_for_label("x", "MV", "8b Deutsch");
        let top: Vec<_> = mv.iter().filter(|n| n.parent.is_none()).collect();
        assert!(top.iter().all(|n| n.locked && n.weight == 50.0));
        assert!(top.iter().any(|n| n.label == "Klassenarbeiten"));
        // Orientierungsstufe Jg. 5/6: Deutsch 30 % fest (§ 14 Abs. 4), Geschichte frei
        for l in ["5a Deutsch", "6b Deutsch"] {
            let os = Template::DeutschSek1.nodes_for_label("x", "MV", l);
            let k = os.iter().find(|n| n.label == "Klassenarbeiten").unwrap();
            assert!(k.locked && k.weight == 30.0);
        }
        assert!(Template::GeschichteSek1
            .nodes_for_label("x", "MV", "5a Geschichte")
            .iter()
            .all(|n| !n.locked));
        let mve = Template::DeutschSek1.nodes_for_label("x", "MV", "10a Deutsch");
        let k = mve.iter().find(|n| n.label == "Klausuren").unwrap();
        assert!(!k.locked && k.weight == 40.0);
        let mvg = Template::GeschichteSek1.nodes_for_label("x", "MV", "10a Geschichte");
        let k = mvg.iter().find(|n| n.label == "Klausuren").unwrap();
        assert!(!k.locked && (k.weight - 100.0 / 3.0).abs() < 1e-9);
        // Geschichte Jg. 7–9: Klassenarbeit nur nach Beschluss (§ 5 Abs. 5 Satz 3), Vorlage wie NRW
        assert!(Template::GeschichteSek1
            .nodes_for_label("x", "MV", "8b Geschichte")
            .iter()
            .all(|n| n.kind != NodeKind::Assessments || n.label != "Klausuren"));
        assert!(Template::OberstufeSchriftlich
            .nodes_for_label("x", "MV", "11 Deutsch LK")
            .iter()
            .all(|n| !n.locked));
        // Sachsen-Anhalt: Klassenarbeiten 25–40 % nach Fachkonferenz (Nr. 4.1.10), auch in
        // Geschichte und in der Einführungsphase mit Noten; Q-Phase je Klausur 40 % fest (4.1.11)
        assert_eq!(
            Template::suggest_for("10a Deutsch", "ST"),
            Template::DeutschSek1
        );
        assert_eq!(
            Template::suggest_for("11 Deutsch eA", "ST"),
            Template::OberstufeSchriftlich
        );
        let st = Template::DeutschSek1.nodes_for_label("x", "ST", "10a Deutsch");
        let k = st.iter().find(|n| n.label == "Klassenarbeiten").unwrap();
        assert!(!k.locked && k.weight == 40.0);
        let stg = Template::GeschichteSek1.nodes_for("x", "ST");
        let k = stg.iter().find(|n| n.label == "Klassenarbeiten").unwrap();
        assert!(!k.locked && k.weight == 25.0);
        let stq = Template::OberstufeSchriftlich.nodes_for("x", "ST");
        let top: Vec<_> = stq.iter().filter(|n| n.parent.is_none()).collect();
        assert!(top.iter().all(|n| n.locked));
        assert!(top
            .iter()
            .any(|n| n.label == "Klausuren" && n.weight == 40.0));
        // Brandenburg Geschichte: Jg. 10 schriftlich 25 % gesperrt (VV-LB Nr. 5 Abs. 6 Satz 2),
        // Jg. 7–9 ohne schriftlichen Anteil
        let g10 = Template::GeschichteSek1.nodes_for_label("x", "BB", "10b Geschichte");
        let s = g10.iter().find(|n| n.label == "Schriftlich").unwrap();
        assert!(s.locked && s.weight == 25.0);
        // beide Seiten gesperrt, sonst ließe sich der Anteil über die andere Seite verschieben
        let m = g10
            .iter()
            .find(|n| n.label == "Sonstige Leistungen")
            .unwrap();
        assert!(m.locked && m.weight == 75.0);
        let g8 = Template::GeschichteSek1.nodes_for_label("x", "BB", "8b Geschichte");
        assert!(!g8.iter().any(|n| n.label == "Schriftlich"));
        // andere Länder: nodes_for_label = nodes_for
        assert_eq!(
            Template::DeutschSek1.nodes_for_label("x", "BB", "10a Deutsch"),
            Template::DeutschSek1.nodes_for("x", "BB")
        );
        // Die SH-Sonderregel der Einführungsphase betrifft nur die Deutsch-Vorlage: Geschichte
        // in Jg. 11 behält ihren eigenen Baum
        assert_eq!(
            Template::GeschichteSek1.nodes_for_label("x", "SH", "11 Geschichte"),
            Template::GeschichteSek1.nodes_for("x", "SH")
        );
    }

    /// Ohne einen einzigen Eindruck stützt sich der Vorschlag nur auf den Rest: „unsicher“.
    /// Hat der Bereich Eindrücke das Gewicht 0, fehlt nichts, dann nicht (Mutationstest
    /// 20.12.2026: das Kennzeichen ließ sich abschalten, ohne dass ein Test fehlschlug).
    #[test]
    fn ohne_eindruecke_unsicher() {
        let mut b = Book::new(Template::DeutschSek1);
        b.add("Schriftlich", "KA 1", Scale::GradesTendency, Some("2"));
        b.add("Abgaben/SÜ", "SÜ 1", Scale::GradesTendency, Some("3"));
        let e = b.eval(None);
        assert!(e.value.is_some());
        assert!(e.uncertain);
        // genug Eindrücke: sicher
        let imp = evaluate_impressions(&["+"; 4], &Curve::linear()).unwrap();
        assert!(!b.eval(Some(&imp)).uncertain);
        // Eindrücke mit Gewicht 0: ihr Fehlen macht nichts unsicher
        let i = b.nodes.iter().position(|n| n.label == "Eindrücke").unwrap();
        b.nodes[i].weight = 0.0;
        let e = b.eval(None);
        assert!(e.value.is_some() && !e.uncertain);
    }

    /// „Schlechteste zählt nicht“ markiert in der Aufstellung genau die gestrichene Leistung,
    /// auch wenn zwei Leistungen gleich heißen.
    #[test]
    fn streichung_trifft_die_richtige_bei_gleichen_namen() {
        let mut b = Book::new(Template::DeutschSek1);
        let i = b
            .nodes
            .iter()
            .position(|n| n.label == "Schriftlich")
            .unwrap();
        b.nodes[i].method = Method::MeanDropWorst;
        b.add("Schriftlich", "Test", Scale::GradesTendency, Some("2"));
        b.add("Schriftlich", "Test", Scale::GradesTendency, Some("5"));
        b.add("Schriftlich", "Test", Scale::GradesTendency, Some("3"));
        let e = b.eval(None);
        let row = e
            .breakdown
            .iter()
            .find(|r| r.label == "Schriftlich")
            .unwrap();
        approx(row.value.unwrap(), 2.5);
        let counts: Vec<bool> = row.items.iter().map(|it| it.counts).collect();
        assert_eq!(counts, vec![true, false, true]);
        assert_eq!(
            row.items[1].note.as_deref(),
            Some("schlechteste, zählt nicht")
        );
        // Eine andere Leistung davor wird nicht gestrichen
        let mut b = Book::new(Template::DeutschSek1);
        let i = b
            .nodes
            .iter()
            .position(|n| n.label == "Schriftlich")
            .unwrap();
        b.nodes[i].method = Method::MeanDropWorst;
        b.add("Schriftlich", "KA", Scale::GradesTendency, Some("2"));
        b.add("Schriftlich", "Test", Scale::GradesTendency, Some("5"));
        b.add("Schriftlich", "Test", Scale::GradesTendency, Some("3"));
        let e = b.eval(None);
        let row = e
            .breakdown
            .iter()
            .find(|r| r.label == "Schriftlich")
            .unwrap();
        let counts: Vec<bool> = row.items.iter().map(|it| it.counts).collect();
        assert_eq!(counts, vec![true, false, true]);
    }
}
