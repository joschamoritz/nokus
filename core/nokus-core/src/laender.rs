//! Bundesländer (20 Konzept/Personenprofil, Startansicht, Bundesländer.md, entschieden 07.12.2026).
//!
//! - Das Bundesland gilt je Schuljahr (`school_year.land`). Ältere Daten tragen `NRW`; das ist
//!   gleichbedeutend mit `NW`.
//! - **Feiertage** für alle 16 Länder aus Regeln (Osterdatum + Feiertagsgesetze der Länder; nur
//!   landesweite Feiertage an Werktagen, keine örtlichen wie das Augsburger Friedensfest).
//! - **Ferien** je Land und Schuljahr als ics in `data/ferien/` (amtlich festgelegte Termine);
//!   NRW wie bisher aus `nrw.rs`.
//! - **Rechtsregeln** (Fristen, Rechtstexte, bewegliche Ferientage) nur für geprüfte Länder. Ein
//!   Land kommt mit dem Skill `bundesland-recherche` dazu (`.claude/skills/`).

use serde::Serialize;
use time::{Date, Duration, Month, Weekday};

use crate::calendar::{CalendarException, ExceptionKind};
use crate::nrw::easter;
use crate::{ical, import, nrw};

/// Kürzel und Name aller Länder (Reihenfolge wie in amtlichen Übersichten).
pub const LAENDER: [(&str, &str); 16] = [
    ("BW", "Baden-Württemberg"),
    ("BY", "Bayern"),
    ("BE", "Berlin"),
    ("BB", "Brandenburg"),
    ("HB", "Bremen"),
    ("HH", "Hamburg"),
    ("HE", "Hessen"),
    ("MV", "Mecklenburg-Vorpommern"),
    ("NI", "Niedersachsen"),
    ("NW", "Nordrhein-Westfalen"),
    ("RP", "Rheinland-Pfalz"),
    ("SL", "Saarland"),
    ("SN", "Sachsen"),
    ("ST", "Sachsen-Anhalt"),
    ("SH", "Schleswig-Holstein"),
    ("TH", "Thüringen"),
];

/// Länder, deren Rechtsregeln (Fristen, Rechtstexte) wörtlich geprüft in NoKuS stehen.
/// NoKuS ist auf das Gymnasium ausgerichtet; andere Schulformen sind in keinem Land geprüft.
/// NW: Gymnasium (APO-S I, APO-GOSt), geprüft am 24./25.11.2026 an BASS und recht.nrw.de.
/// NI: geprüft am 08.12.2026 an NI-VORIS (`10 Recherche/Rechtsregeln Niedersachsen.md`).
/// BY: geprüft am 08.12.2026 an BAYERN.RECHT, Gymnasium (`10 Recherche/Rechtsregeln Bayern.md`).
/// BW: geprüft am 08.12.2026 an landesrecht-bw.de, Gymnasium der Normalform
/// (`10 Recherche/Rechtsregeln Baden-Württemberg.md`).
/// HE: geprüft am 08.12.2026 an rv.hessenrecht.hessen.de, Gymnasium (G9)
/// (`10 Recherche/Rechtsregeln Hessen.md`).
/// RP: geprüft am 08.12.2026 an landesrecht.rlp.de, Gymnasium G9 (Übergreifende Schulordnung)
/// (`10 Recherche/Rechtsregeln Rheinland-Pfalz.md`).
/// SL: geprüft am 08.12.2026 an recht.saarland.de und saarland.de, Gymnasium G9
/// (GymZeugnO 2023, GOS-VO, Erlass Leistungsbewertung 2024, SchulwDSG/SchulwDSV)
/// (`10 Recherche/Rechtsregeln Saarland.md`).
/// SN: geprüft am 08.12.2026 an revosax.sachsen.de, Gymnasium G8 (SOGYA, VwV Schuldatenschutz,
/// VwV AusSchul, VwV Bedarf und Schuljahresablauf 2026/2027)
/// (`10 Recherche/Rechtsregeln Sachsen.md`).
/// SH: geprüft am 08.12.2026 an gesetze-rechtsprechung.sh.juris.de, Gymnasium G9 (ZVO, GymVO,
/// OAPVO, SchulDSVO) (`10 Recherche/Rechtsregeln Schleswig-Holstein.md`).
/// TH: geprüft am 09.12.2026 an landesrecht.thueringen.de, Gymnasium G8 (ThürSchulG,
/// ThürSchulO; Oberstufe 10–12, kein G9-Wechsel bekannt) (`10 Recherche/Rechtsregeln Thüringen.md`);
/// private Geräte zusätzlich VwV TMBJS vom 05.05.2000 (zitiert nach TLfDI, Wortlaut nicht öffentlich).
/// BB: geprüft am 09.12.2026 an bravors.brandenburg.de, Gymnasium Jg. 7–12 (BbgSchulG, Sek I-V
/// vom 06.08.2026, GOSTV, VV-Leistungsbewertung, VV-GOSTV, DSV)
/// (`10 Recherche/Rechtsregeln Brandenburg.md`).
/// BE: geprüft am 09.12.2026 an gesetze.berlin.de (Gesamtausgaben), Gymnasium Jg. 7–12 (SchulG,
/// Sek I-VO, VO-GO, SchuldatenV) (`10 Recherche/Rechtsregeln Berlin.md`).
/// HH: geprüft am 09.12.2026 an landesrecht-hamburg.de (Gesamtausgaben), Gymnasium Jg. 5–12
/// (HmbSG, APO-GrundStGy, VO-BF, APO-AH, Schul-Datenschutzverordnung, Richtlinie zu privaten
/// Datenverarbeitungsgeräten vom 01.07.1997) (`10 Recherche/Rechtsregeln Hamburg.md`).
/// HB: geprüft am 09.12.2026 an transparenz.bremen.de (Gesamtausgaben), Gymnasium Jg. 5–12
/// (BremSchulG, GymVO, GyO-VO, Zeugnisverordnung, BremSchulDSG) (`10 Recherche/Rechtsregeln
/// Bremen.md`).
/// MV: geprüft am 09.12.2026 an landesrecht-mv.de (Gesamtausgaben), Gymnasium Jg. 7–12
/// (SchulG M-V, VersVO und LeistBewVO vom Juni 2026, APVO M-V, SchulDSVO M-V)
/// (`10 Recherche/Rechtsregeln Mecklenburg-Vorpommern.md`).
/// ST: geprüft am 09.12.2026 an landesrecht.sachsen-anhalt.de (Gesamtausgaben), Gymnasium
/// Jg. 5–12 (SchulG LSA, VersetzVO, OberStV, RdErl. Leistungsbewertung, RdErl. Zeugnisse,
/// RdErl. Schülerstammblatt) (`10 Recherche/Rechtsregeln Sachsen-Anhalt.md`).
pub const LEGAL_CHECKED: [&str; 16] = [
    "NW", "NI", "BY", "BW", "HE", "RP", "SL", "SN", "SH", "TH", "BB", "BE", "HH", "HB", "MV", "ST",
];

/// Ferien-ics anderer Länder: (Land, Beginn-Jahr des Schuljahres, Datei). NRW steht in `nrw.rs`.
/// Quellen: `10 Recherche/Ferien der Länder.md` (abgerufen 07.12.2026, MV 2028–2030 08.12.2026).
const FERIEN: &[(&str, i32, &str)] = &[
    (
        "BB",
        2026,
        include_str!("../data/ferien/ferien_bb_2026-27.ics"),
    ),
    (
        "BB",
        2027,
        include_str!("../data/ferien/ferien_bb_2027-28.ics"),
    ),
    (
        "BB",
        2028,
        include_str!("../data/ferien/ferien_bb_2028-29.ics"),
    ),
    (
        "BB",
        2029,
        include_str!("../data/ferien/ferien_bb_2029-30.ics"),
    ),
    (
        "BE",
        2026,
        include_str!("../data/ferien/ferien_be_2026-27.ics"),
    ),
    (
        "BE",
        2027,
        include_str!("../data/ferien/ferien_be_2027-28.ics"),
    ),
    (
        "BE",
        2028,
        include_str!("../data/ferien/ferien_be_2028-29.ics"),
    ),
    (
        "BE",
        2029,
        include_str!("../data/ferien/ferien_be_2029-30.ics"),
    ),
    (
        "BW",
        2026,
        include_str!("../data/ferien/ferien_bw_2026-27.ics"),
    ),
    (
        "BW",
        2027,
        include_str!("../data/ferien/ferien_bw_2027-28.ics"),
    ),
    (
        "BW",
        2028,
        include_str!("../data/ferien/ferien_bw_2028-29.ics"),
    ),
    (
        "BW",
        2029,
        include_str!("../data/ferien/ferien_bw_2029-30.ics"),
    ),
    (
        "BY",
        2026,
        include_str!("../data/ferien/ferien_by_2026-27.ics"),
    ),
    (
        "BY",
        2027,
        include_str!("../data/ferien/ferien_by_2027-28.ics"),
    ),
    (
        "BY",
        2028,
        include_str!("../data/ferien/ferien_by_2028-29.ics"),
    ),
    (
        "BY",
        2029,
        include_str!("../data/ferien/ferien_by_2029-30.ics"),
    ),
    (
        "HB",
        2026,
        include_str!("../data/ferien/ferien_hb_2026-27.ics"),
    ),
    (
        "HB",
        2027,
        include_str!("../data/ferien/ferien_hb_2027-28.ics"),
    ),
    (
        "HB",
        2028,
        include_str!("../data/ferien/ferien_hb_2028-29.ics"),
    ),
    (
        "HB",
        2029,
        include_str!("../data/ferien/ferien_hb_2029-30.ics"),
    ),
    (
        "HE",
        2026,
        include_str!("../data/ferien/ferien_he_2026-27.ics"),
    ),
    (
        "HE",
        2027,
        include_str!("../data/ferien/ferien_he_2027-28.ics"),
    ),
    (
        "HE",
        2028,
        include_str!("../data/ferien/ferien_he_2028-29.ics"),
    ),
    (
        "HE",
        2029,
        include_str!("../data/ferien/ferien_he_2029-30.ics"),
    ),
    (
        "HH",
        2026,
        include_str!("../data/ferien/ferien_hh_2026-27.ics"),
    ),
    (
        "HH",
        2027,
        include_str!("../data/ferien/ferien_hh_2027-28.ics"),
    ),
    (
        "HH",
        2028,
        include_str!("../data/ferien/ferien_hh_2028-29.ics"),
    ),
    (
        "HH",
        2029,
        include_str!("../data/ferien/ferien_hh_2029-30.ics"),
    ),
    (
        "MV",
        2026,
        include_str!("../data/ferien/ferien_mv_2026-27.ics"),
    ),
    (
        "MV",
        2027,
        include_str!("../data/ferien/ferien_mv_2027-28.ics"),
    ),
    (
        "MV",
        2028,
        include_str!("../data/ferien/ferien_mv_2028-29.ics"),
    ),
    (
        "MV",
        2029,
        include_str!("../data/ferien/ferien_mv_2029-30.ics"),
    ),
    (
        "NI",
        2026,
        include_str!("../data/ferien/ferien_ni_2026-27.ics"),
    ),
    (
        "NI",
        2027,
        include_str!("../data/ferien/ferien_ni_2027-28.ics"),
    ),
    (
        "NI",
        2028,
        include_str!("../data/ferien/ferien_ni_2028-29.ics"),
    ),
    (
        "NI",
        2029,
        include_str!("../data/ferien/ferien_ni_2029-30.ics"),
    ),
    (
        "RP",
        2026,
        include_str!("../data/ferien/ferien_rp_2026-27.ics"),
    ),
    (
        "RP",
        2027,
        include_str!("../data/ferien/ferien_rp_2027-28.ics"),
    ),
    (
        "RP",
        2028,
        include_str!("../data/ferien/ferien_rp_2028-29.ics"),
    ),
    (
        "RP",
        2029,
        include_str!("../data/ferien/ferien_rp_2029-30.ics"),
    ),
    (
        "SH",
        2026,
        include_str!("../data/ferien/ferien_sh_2026-27.ics"),
    ),
    (
        "SH",
        2027,
        include_str!("../data/ferien/ferien_sh_2027-28.ics"),
    ),
    (
        "SH",
        2028,
        include_str!("../data/ferien/ferien_sh_2028-29.ics"),
    ),
    (
        "SH",
        2029,
        include_str!("../data/ferien/ferien_sh_2029-30.ics"),
    ),
    (
        "SL",
        2026,
        include_str!("../data/ferien/ferien_sl_2026-27.ics"),
    ),
    (
        "SL",
        2027,
        include_str!("../data/ferien/ferien_sl_2027-28.ics"),
    ),
    (
        "SL",
        2028,
        include_str!("../data/ferien/ferien_sl_2028-29.ics"),
    ),
    (
        "SL",
        2029,
        include_str!("../data/ferien/ferien_sl_2029-30.ics"),
    ),
    (
        "SN",
        2026,
        include_str!("../data/ferien/ferien_sn_2026-27.ics"),
    ),
    (
        "SN",
        2027,
        include_str!("../data/ferien/ferien_sn_2027-28.ics"),
    ),
    (
        "SN",
        2028,
        include_str!("../data/ferien/ferien_sn_2028-29.ics"),
    ),
    (
        "SN",
        2029,
        include_str!("../data/ferien/ferien_sn_2029-30.ics"),
    ),
    (
        "ST",
        2026,
        include_str!("../data/ferien/ferien_st_2026-27.ics"),
    ),
    (
        "ST",
        2027,
        include_str!("../data/ferien/ferien_st_2027-28.ics"),
    ),
    (
        "ST",
        2028,
        include_str!("../data/ferien/ferien_st_2028-29.ics"),
    ),
    (
        "ST",
        2029,
        include_str!("../data/ferien/ferien_st_2029-30.ics"),
    ),
    (
        "TH",
        2026,
        include_str!("../data/ferien/ferien_th_2026-27.ics"),
    ),
    (
        "TH",
        2027,
        include_str!("../data/ferien/ferien_th_2027-28.ics"),
    ),
    (
        "TH",
        2028,
        include_str!("../data/ferien/ferien_th_2028-29.ics"),
    ),
    (
        "TH",
        2029,
        include_str!("../data/ferien/ferien_th_2029-30.ics"),
    ),
];

/// Einheitliches Kürzel; `NRW` (ältere Daten) → `NW`. Unbekanntes bleibt, wie es ist.
pub fn code(land: &str) -> String {
    // „BW@2026“ (Land mit Startjahr des Schuljahres, siehe [`in_year`]) zählt als „BW“
    let l = land
        .split('@')
        .next()
        .unwrap_or_default()
        .trim()
        .to_uppercase();
    if l == "NRW" {
        "NW".into()
    } else {
        l
    }
}

/// Kürzel für „ohne Bundesland“: keine Ferien, keine Feiertage, keine Fristen und keine
/// Rechtstexte; Termine, Ferien und Gewichtungen trägt die Lehrkraft selbst ein
/// (Nutzerwunsch 09.12.2026). Die Gewichtungsvorlagen sind nicht gesperrt.
pub const OHNE_LAND: &str = "XX";
pub const OHNE_LAND_NAME: &str = "Ohne Bundesland (alles selbst eintragen)";

pub fn name(land: &str) -> &'static str {
    let c = code(land);
    if c == OHNE_LAND {
        return OHNE_LAND_NAME;
    }
    LAENDER
        .iter()
        .find(|(k, _)| *k == c)
        .map(|(_, n)| *n)
        .unwrap_or("unbekanntes Land")
}

pub fn is_known(land: &str) -> bool {
    let c = code(land);
    c == OHNE_LAND || LAENDER.iter().any(|(k, _)| *k == c)
}

pub fn legal_checked(land: &str) -> bool {
    LEGAL_CHECKED.contains(&code(land).as_str())
}

/// Stufe einer Lerngruppe, aus ihrem Namen gelesen (Sek I, Einführungs-, Qualifikationsphase).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    SekI,
    Einfuehrung,
    Qualifikation,
}

/// Land mit Startjahr des Schuljahres, nur für Stufe und Fortführung ([`stage`],
/// `continuation::is_final_year`, `continuation::next_label_for`): „BW@2026“. Nötig für die
/// G8-Restjahrgänge in Baden-Württemberg und im Saarland (B24, Entscheidung 11.12.2026). Alle
/// anderen Länder bleiben beim Kürzel. Nie speichern; [`code`] schneidet das Jahr wieder ab.
pub fn in_year(land: &str, school_year_start: time::Date) -> String {
    let c = code(land);
    if matches!(c.as_str(), "BW" | "SL") {
        format!("{c}@{}", school_year_start.year())
    } else {
        c
    }
}

/// Startjahr aus [`in_year`], sonst `None`.
pub fn year_of(land: &str) -> Option<i32> {
    land.split_once('@')
        .and_then(|(_, y)| y.trim().parse().ok())
}

/// G8-Restjahrgänge (B24): Stufe eines Jahrgangs, solange dort noch G8 läuft; sonst `None`.
/// Baden-Württemberg: G9 ist Regelform seit 2025/26, aufwachsend; 2026/27 sind die Klassen
/// 8–12 noch G8 (10 = Einführungsphase, 11/12 = J1/J2), letztes G8-Abitur 2031. Saarland: G9
/// ab den Klassen 5–7 des Schuljahres 2023/24; 2026/27 ist Klasse 10 schon G9 (Sek I), die
/// Klassen 11/12 sind noch G8-Hauptphase, letztes G8-Abitur 2028. **Nur durch Presse belegt**
/// (news4teachers 2023 und 29.09.2026, Schwäbische Zeitung), Stand 11.12.2026; gegen die
/// SL-Oberstufenverordnung (ab 01.08.2027) bzw. eine Seite des KM BW prüfen.
pub(crate) fn g8_stage(land: &str, grade: &str) -> Option<Stage> {
    let y = year_of(land)?;
    match (code(land).as_str(), grade) {
        ("BW", "10") if y <= 2028 => Some(Stage::Einfuehrung),
        ("BW", "11") if y <= 2029 => Some(Stage::Qualifikation),
        ("SL", "10") if y <= 2025 => Some(Stage::Einfuehrung),
        ("SL", "11") if y <= 2026 => Some(Stage::Qualifikation),
        _ => None,
    }
}

/// Letztes G8-Jahr (Klasse 12) in BW bis 2030/31, im Saarland bis 2027/28 (B24, siehe
/// [`g8_stage`]).
pub fn g8_final_twelve(land: &str) -> bool {
    match (code(land).as_str(), year_of(land)) {
        ("BW", Some(y)) => y <= 2030,
        ("SL", Some(y)) => y <= 2027,
        _ => false,
    }
}

/// Stufe aus dem Namen: NRW „EF“, „Q1“, „Q2“; Niedersachsen zusätzlich „11“ (Einführungsphase,
/// § 9 VO-GO) sowie „12“ und „13“ (Qualifikationsphase), auch mit Klassenbuchstaben („11b“).
/// Bayern (Gymnasium): „12“, „13“, „Q12“, „Q13“ sind Qualifikationsphase (§ 29 GSO); die
/// Jahrgangsstufe 11 wird wie die Sek I mit Noten bewertet (§§ 28, 39, 40 GSO).
/// Baden-Württemberg (Gymnasium, G9-Fassung von § 2 Abs. 1 AGVO, Regelform seit 2025/26
/// aufwachsend): „11“ ist Einführungsphase mit den allgemeinen Regeln (Noten), „J1“, „J2“ sowie
/// „12“, „13“ sind die Jahrgangsstufen der Qualifikationsphase. Auslaufende G8-Jahrgänge heißen
/// in der Kursstufe ohnehin „J1“/„J2“.
/// Hessen (Gymnasium G9, § 8 Abs. 1 OAVO): einjährige Einführungsphase („11“, „E“, „E1“, „E2“)
/// und zweijährige Qualifikationsphase („12“, „13“, Halbjahre „Q1“ bis „Q4“).
/// Rheinland-Pfalz (Gymnasium G9, § 80 Abs. 4 ÜSchO): Jahrgangsstufe 11 ist Einführungsphase
/// (11/2 zählt zugleich zur Qualifikationsphase), 12 und 13 sind Qualifikationsphase. Erkannt
/// werden auch „MSS 11“/„MSS11“ (Mainzer Studienstufe) und Halbjahre wie „11/1“, „12/2“.
/// Sachsen (Gymnasium G8, § 2 Abs. 2 SOGYA): keine Einführungsphase, „11“ und „12“ sind die
/// Qualifikationsphase; Klasse 10 gehört zur Sek I.
/// Schleswig-Holstein (Gymnasium G9, § 2 Abs. 1 GymVO, § 1 OAPVO): „11“ ist Einführungsphase,
/// „12“ und „13“ sind Qualifikationsphase.
pub fn stage(land: &str, label: &str) -> Stage {
    let up = label.trim().to_uppercase();
    let mut words = up.split_whitespace();
    let mut first = words.next().unwrap_or_default();
    // Rheinland-Pfalz: Mainzer Studienstufe, „MSS 11“ oder „MSS11“ (auch „MSS 12/1“)
    if code(land) == "RP" && first.starts_with("MSS") {
        first = match &first[3..] {
            "" => words.next().unwrap_or_default(),
            r => r.trim_start_matches(['-', '_']),
        };
    }
    if code(land) == "BW" && (first == "J1" || first == "J2") {
        return Stage::Qualifikation;
    }
    if code(land) == "HE" {
        if matches!(first, "E" | "E1" | "E2") {
            return Stage::Einfuehrung;
        }
        if matches!(first, "Q3" | "Q4") {
            return Stage::Qualifikation;
        }
    }
    if up.starts_with("EF") {
        return Stage::Einfuehrung;
    }
    if up.starts_with("Q1") || up.starts_with("Q2") {
        return Stage::Qualifikation;
    }
    let digits: String = first.chars().take_while(|c| c.is_ascii_digit()).collect();
    let rest = &first[digits.len()..];
    // Halbjahr hinter der Jahrgangsstufe, z. B. „11/1“, „12/2“
    let half = rest
        .strip_prefix('/')
        .is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_digit()));
    if half || rest.chars().all(|c| c.is_ascii_alphabetic()) {
        if let Some(s) = g8_stage(land, &digits) {
            return s;
        }
        match (code(land).as_str(), digits.as_str()) {
            ("NI" | "HE" | "RP" | "SL" | "SH", "11") => return Stage::Einfuehrung,
            ("NI" | "BY" | "HE" | "RP" | "SL" | "SH", "12" | "13") => return Stage::Qualifikation,
            ("BW", "11") => return Stage::Einfuehrung,
            ("BW", "12" | "13") => return Stage::Qualifikation,
            ("SN", "11" | "12") => return Stage::Qualifikation,
            // Thüringer Oberstufe: Klasse 10 Einführungsphase, 11 und 12 Qualifikationsphase
            // (§ 7 Abs. 4 ThürSchulG)
            ("TH", "10") => return Stage::Einfuehrung,
            ("TH", "11" | "12") => return Stage::Qualifikation,
            // Brandenburg (Gymnasium): Jahrgangsstufe 10 ist Abschluss der Sek I und zugleich
            // Einführungsphase, 11 und 12 sind Qualifikationsphase (§ 44 Abs. 1 Sek I-V,
            // § 1 Abs. 2 GOSTV)
            ("BB", "10") => return Stage::Einfuehrung,
            ("BB", "11" | "12") => return Stage::Qualifikation,
            // Berlin (allgemein bildendes Gymnasium): Jahrgangsstufe 10 ist Abschluss der Sek I
            // und zugleich Einführungsphase, 11 und 12 Qualifikationsphase (§ 28 Abs. 3 SchulG)
            ("BE", "10") => return Stage::Einfuehrung,
            ("BE", "11" | "12") => return Stage::Qualifikation,
            // Hamburg (Gymnasium): „Die Einführung in die Oberstufe beginnt in der
            // Jahrgangsstufe 10“, 11 und 12 sind die Studienstufe (§ 17 Abs. 1 HmbSG); aus der 10
            // wird in die Studienstufe versetzt (§ 32 APO-GrundStGy)
            ("HH", "10") => return Stage::Einfuehrung,
            ("HH", "11" | "12") => return Stage::Qualifikation,
            // Bremen (Gymnasium, achtjährig): Sek I sind die Jahrgangsstufen 5 bis 9 (§ 17 Abs. 2
            // BremSchulG); die Gymnasiale Oberstufe beginnt mit der einjährigen Einführungsphase,
            // ihr folgt die zweijährige Qualifikationsphase (§ 20 Abs. 4)
            ("HB", "10") => return Stage::Einfuehrung,
            ("HB", "11" | "12") => return Stage::Qualifikation,
            // Mecklenburg-Vorpommern (Gymnasium Jg. 7–12): Jahrgangsstufe 10 ist Einführungsphase
            // und letzter Jahrgang der Sek I zugleich, 11 und 12 Qualifikationsphase (§ 21 Abs. 1
            // SchulG M-V, § 2 Abs. 1 APVO M-V)
            ("MV", "10") => return Stage::Einfuehrung,
            ("MV", "11" | "12") => return Stage::Qualifikation,
            // Sachsen-Anhalt (Gymnasium Jg. 5–12): 11 und 12 bilden die Qualifikationsphase
            // (§ 6 Abs. 3 SchulG LSA); davor die einjährige Einführungsphase (§ 2 Abs. 2 OberStV)
            ("ST", "10") => return Stage::Einfuehrung,
            ("ST", "11" | "12") => return Stage::Qualifikation,
            _ => {}
        }
    }
    Stage::SekI
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LandInfo {
    pub code: String,
    pub name: String,
    pub legal_checked: bool,
    /// Schuljahre mit hinterlegten Ferien, z. B. „2026/27“
    pub holiday_years: Vec<String>,
}

pub fn laender() -> Vec<LandInfo> {
    LAENDER
        .iter()
        .map(|(c, n)| LandInfo {
            code: c.to_string(),
            name: n.to_string(),
            legal_checked: legal_checked(c),
            holiday_years: holiday_years(c)
                .into_iter()
                .map(|y| format!("{y}/{:02}", (y + 1) % 100))
                .collect(),
        })
        .chain(std::iter::once(LandInfo {
            code: OHNE_LAND.into(),
            name: OHNE_LAND_NAME.into(),
            legal_checked: false,
            holiday_years: Vec::new(),
        }))
        .collect()
}

fn holiday_years(land: &str) -> Vec<i32> {
    let c = code(land);
    if c == "NW" {
        return (2026..=2029)
            .filter(|y| nrw::holidays(start_of(*y), start_of(*y) + Duration::days(300)).is_some())
            .collect();
    }
    let mut v: Vec<i32> = FERIEN
        .iter()
        .filter(|(l, _, _)| *l == c)
        .map(|(_, y, _)| *y)
        .collect();
    v.sort();
    v.dedup();
    v
}

fn start_of(year: i32) -> Date {
    day(year, Month::August, 1)
}

/// Jahr, in dem das Schuljahr beginnt (Schuljahre beginnen im Sommer).
fn school_year_start(start: Date) -> i32 {
    if start.month() as u8 >= 7 {
        start.year()
    } else {
        start.year() - 1
    }
}

/// Erster und letzter Schultag des Schuljahres, das im Sommer `year` beginnt – aus den
/// hinterlegten Sommerferien des Landes (Tag nach den Ferien bzw. Tag davor, ohne Wochenende).
/// Jeweils `None`, wenn die Ferien dieses Sommers nicht hinterlegt sind.
pub fn school_days(land: &str, year: i32) -> (Option<Date>, Option<Date>) {
    // Sommerferien des Jahres `y`: die längsten Ferien, die zwischen Mai und September beginnen.
    // Sie stehen in der Datei des Schuljahres, das mit ihnen endet oder beginnt.
    let summer = |y: i32| -> Option<(Date, Date)> {
        let (from, to) = (day(y, Month::May, 1), day(y, Month::September, 30));
        let list = holidays(land, day(y, Month::July, 1), to)
            .or_else(|| holidays(land, day(y - 1, Month::August, 1), to))?;
        list.into_iter()
            .filter(|h| h.start >= from && h.start <= to)
            .max_by_key(|h| h.end - h.start)
            .filter(|h| (h.end - h.start).whole_days() >= 28)
            .map(|h| (h.start, h.end))
    };
    let weekday = |d: &Date| !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday);
    let first = summer(year).map(|(_, e)| {
        let mut d = e + Duration::days(1);
        while !weekday(&d) {
            d += Duration::days(1);
        }
        d
    });
    let last = summer(year + 1).map(|(s, _)| {
        let mut d = s - Duration::days(1);
        while !weekday(&d) {
            d -= Duration::days(1);
        }
        d
    });
    (first, last)
}

/// Ferien des Landes, die den Zeitraum berühren. `None`, wenn für dieses Schuljahr keine Termine
/// hinterlegt sind.
pub fn holidays(land: &str, start: Date, end: Date) -> Option<Vec<CalendarException>> {
    let c = code(land);
    if c == "NW" {
        return nrw::holidays(start, end);
    }
    // ohne Bundesland: keine vorgegebenen Ferien, die Lehrkraft trägt sie selbst ein
    if c == OHNE_LAND {
        return Some(Vec::new());
    }
    let year = school_year_start(start);
    FERIEN.iter().find(|(l, y, _)| *l == c && *y == year)?;
    let mut out = Vec::new();
    for (_, _, text) in FERIEN.iter().filter(|(l, _, _)| *l == c) {
        let events = ical::parse(text).ok()?;
        out.extend(
            import::holidays_from_ics(&events)
                .into_iter()
                .filter(|h| h.end >= start && h.start <= end)
                .map(|mut h| {
                    h.id = crate::syncmeta::stable_id(&format!("holiday|{}|{}", h.start, h.end));
                    h
                }),
        );
    }
    out.sort_by_key(|h| h.start);
    out.dedup_by_key(|h| (h.start, h.end));
    Some(out)
}

fn day(year: i32, month: Month, d: u8) -> Date {
    Date::from_calendar_date(year, month, d).expect("festes Datum")
}

/// Gesetzliche Feiertage des Landes im Zeitraum (nur landesweite, nur Werktage von Belang;
/// Oster- und Pfingstsonntag fehlen deshalb).
pub fn public_holidays(land: &str, start: Date, end: Date) -> Vec<CalendarException> {
    let c = code(land);
    let has = |list: &[&str]| list.contains(&c.as_str());
    let mut out = Vec::new();
    // ohne Bundesland: auch keine Feiertage, die Lehrkraft trägt sie selbst ein
    if c == OHNE_LAND {
        return out;
    }
    for year in start.year()..=end.year() {
        let e = easter(year);
        let mut days = vec![
            (day(year, Month::January, 1), "Neujahr"),
            (e - Duration::days(2), "Karfreitag"),
            (e + Duration::days(1), "Ostermontag"),
            (day(year, Month::May, 1), "Tag der Arbeit"),
            (e + Duration::days(39), "Christi Himmelfahrt"),
            (e + Duration::days(50), "Pfingstmontag"),
            (day(year, Month::October, 3), "Tag der Deutschen Einheit"),
            (day(year, Month::December, 25), "1. Weihnachtstag"),
            (day(year, Month::December, 26), "2. Weihnachtstag"),
        ];
        if has(&["BW", "BY", "ST"]) {
            days.push((day(year, Month::January, 6), "Heilige Drei Könige"));
        }
        if has(&["BE", "MV"]) {
            days.push((day(year, Month::March, 8), "Internationaler Frauentag"));
        }
        if has(&["BW", "BY", "HE", "NW", "RP", "SL"]) {
            days.push((e + Duration::days(60), "Fronleichnam"));
        }
        if has(&["SL"]) {
            days.push((day(year, Month::August, 15), "Mariä Himmelfahrt"));
        }
        if has(&["TH"]) {
            days.push((day(year, Month::September, 20), "Weltkindertag"));
        }
        if has(&["BB", "HB", "HH", "MV", "NI", "SN", "ST", "SH", "TH"]) {
            days.push((day(year, Month::October, 31), "Reformationstag"));
        }
        if has(&["BW", "BY", "NW", "RP", "SL"]) {
            days.push((day(year, Month::November, 1), "Allerheiligen"));
        }
        if has(&["SN"]) {
            // Mittwoch vor dem 23. November
            let mut d = day(year, Month::November, 22);
            while d.weekday() != Weekday::Wednesday {
                d -= Duration::days(1);
            }
            days.push((d, "Buß- und Bettag"));
        }
        out.extend(
            days.into_iter()
                .filter(|(d, _)| *d >= start && *d <= end)
                .map(|(d, label)| CalendarException {
                    id: crate::syncmeta::stable_id(&format!("public_holiday|{d}")),
                    kind: ExceptionKind::PublicHoliday,
                    start: d,
                    end: d,
                    label: label.to_string(),
                    course_ids: vec![],
                }),
        );
    }
    out.sort_by_key(|h| h.start);
    out
}

/// Vorschläge für bewegliche Ferientage – nur, wo die Regeln geprüft sind (NRW).
pub fn movable_day_suggestions(
    land: &str,
    start: Date,
    end: Date,
    existing: &[CalendarException],
) -> Vec<(Date, String)> {
    if code(land) == "NW" {
        nrw::movable_day_suggestions(start, end, existing)
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn nrw_ist_nw() {
        assert_eq!(code("NRW"), "NW");
        assert_eq!(code("nw"), "NW");
        assert_eq!(name("NRW"), "Nordrhein-Westfalen");
        assert!(legal_checked("NRW"));
        assert!(!legal_checked("XX"));
        // „XX“ ist „ohne Bundesland“, also bekannt; ein unbekanntes Kürzel bleibt abgelehnt
        assert!(is_known("TH") && is_known("XX") && !is_known("ZZ"));
    }

    #[test]
    fn stufen_aus_dem_namen() {
        assert_eq!(stage("NW", "EF Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("NRW", "Q2 Deutsch GK"), Stage::Qualifikation);
        assert_eq!(stage("NW", "11 Deutsch"), Stage::SekI);
        assert_eq!(stage("NI", "11b Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("NI", "12 Deutsch eA"), Stage::Qualifikation);
        assert_eq!(stage("NI", "13 Geschichte"), Stage::Qualifikation);
        assert_eq!(stage("NI", "10c Deutsch"), Stage::SekI);
        assert_eq!(stage("NI", "Q1 Deutsch"), Stage::Qualifikation);
        assert!(legal_checked("NI") && legal_checked("ST"));
        // Bayern: 11 mit Noten wie Sek I, Punkte ab 12 (§§ 28, 29 GSO)
        assert_eq!(stage("BY", "11a Deutsch"), Stage::SekI);
        assert_eq!(stage("BY", "12 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("BY", "Q13 Geschichte"), Stage::Qualifikation);
        assert!(legal_checked("BY"));
        // Baden-Württemberg (G9, Nutzerentscheidung e35a764): 10 Sek I, 11 Einführungsphase mit
        // Noten, J1/J2 bzw. 12/13 Qualifikationsphase mit Punkten
        assert_eq!(stage("BW", "10b Deutsch"), Stage::SekI);
        assert_eq!(stage("BW", "J1 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("BW", "j2 Geschichte"), Stage::Qualifikation);
        assert_eq!(stage("BW", "11b Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("BW", "12 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("NW", "J1 Deutsch"), Stage::SekI);
        assert!(legal_checked("BW"));
        // Hessen (G9): E-Phase in Jg. 11, Q-Phase in 12/13 mit Halbjahren Q1–Q4
        assert_eq!(stage("HE", "10a Deutsch"), Stage::SekI);
        assert_eq!(stage("HE", "11 Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("HE", "E1 Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("HE", "e2 Geschichte"), Stage::Einfuehrung);
        assert_eq!(stage("HE", "Q3 Deutsch LK"), Stage::Qualifikation);
        assert_eq!(stage("HE", "13 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("NW", "E1 Deutsch"), Stage::SekI);
        assert!(legal_checked("HE"));
        // Rheinland-Pfalz (G9): 11 Einführungsphase, 12/13 Qualifikationsphase
        assert_eq!(stage("RP", "10b Deutsch"), Stage::SekI);
        assert_eq!(stage("RP", "11 Deutsch GK"), Stage::Einfuehrung);
        assert_eq!(stage("RP", "13 Deutsch LK"), Stage::Qualifikation);
        // Mainzer Studienstufe und Halbjahre
        assert_eq!(stage("RP", "MSS 11 Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("RP", "mss12 Deutsch LK"), Stage::Qualifikation);
        assert_eq!(stage("RP", "MSS 13/2 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("RP", "11/1 Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("RP", "12/2 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("RP", "MSS Deutsch"), Stage::SekI);
        assert_eq!(stage("RP", "10/a Deutsch"), Stage::SekI);
        // MSS nur in Rheinland-Pfalz
        assert_eq!(stage("HE", "MSS 12 Deutsch"), Stage::SekI);
        assert!(legal_checked("RP"));
        // Saarland (G9): 11 Einführungsphase (§ 3 Abs. 4 GymZeugnO), 12/13 Hauptphase
        assert_eq!(stage("SL", "10a Deutsch"), Stage::SekI);
        assert_eq!(stage("SL", "11 Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("SL", "12 Deutsch LK"), Stage::Qualifikation);
        assert!(legal_checked("SL"));
        // Sachsen (G8): keine Einführungsphase, 11/12 Qualifikationsphase (§ 2 Abs. 2 SOGYA)
        assert_eq!(stage("SN", "10b Deutsch"), Stage::SekI);
        assert_eq!(stage("SN", "11 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("SN", "12 Deutsch LK"), Stage::Qualifikation);
        assert!(legal_checked("SN"));
        // Schleswig-Holstein (G9): 11 Einführungsphase, 12/13 Qualifikationsphase (§ 2 Abs. 1 GymVO)
        assert_eq!(stage("SH", "10b Deutsch"), Stage::SekI);
        assert_eq!(stage("SH", "11 Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("SH", "13 Deutsch eA"), Stage::Qualifikation);
        assert!(legal_checked("SH"));
        // Thüringen (G8): 10 Einführungsphase, 11/12 Qualifikationsphase (§ 7 Abs. 4 ThürSchulG)
        assert_eq!(stage("TH", "9b Deutsch"), Stage::SekI);
        assert_eq!(stage("TH", "10b Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("TH", "11 Deutsch eA"), Stage::Qualifikation);
        assert_eq!(stage("TH", "12 Geschichte"), Stage::Qualifikation);
        // Brandenburg: 10 Einführungsphase, 11/12 Qualifikationsphase (§ 44 Abs. 1 Sek I-V)
        assert_eq!(stage("BB", "9b Deutsch"), Stage::SekI);
        assert_eq!(stage("BB", "10a Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("BB", "12 Deutsch LK"), Stage::Qualifikation);
        assert!(legal_checked("BB"));
        assert!(legal_checked("TH"));
        // Berlin: 10 Einführungsphase, 11/12 Qualifikationsphase (§ 28 Abs. 3 SchulG)
        assert_eq!(stage("BE", "9b Deutsch"), Stage::SekI);
        assert_eq!(stage("BE", "10a Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("BE", "11 Deutsch LK"), Stage::Qualifikation);
        assert!(legal_checked("BE"));
        assert_eq!(stage("HH", "9b Deutsch"), Stage::SekI);
        assert_eq!(stage("HH", "10a Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("HH", "12 Deutsch"), Stage::Qualifikation);
        assert!(legal_checked("HH"));
        assert_eq!(stage("HB", "9a Deutsch"), Stage::SekI);
        assert_eq!(stage("HB", "10 Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("HB", "11 Deutsch LK"), Stage::Qualifikation);
        assert!(legal_checked("HB"));
        assert_eq!(stage("MV", "9a Deutsch"), Stage::SekI);
        assert_eq!(stage("MV", "10a Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("MV", "12 Deutsch LK"), Stage::Qualifikation);
        assert!(legal_checked("MV"));
        assert_eq!(stage("ST", "9a Deutsch"), Stage::SekI);
        assert_eq!(stage("ST", "10a Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("ST", "11 Deutsch eA"), Stage::Qualifikation);
        assert!(legal_checked("ST"));
    }

    #[test]
    fn feiertage_nrw_wie_bisher() {
        let (s, e) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        let alt: Vec<_> = nrw::public_holidays(s, e)
            .into_iter()
            .map(|h| (h.start, h.label))
            .collect();
        let neu: Vec<_> = public_holidays("NRW", s, e)
            .into_iter()
            .map(|h| (h.start, h.label))
            .collect();
        assert_eq!(alt, neu);
    }

    #[test]
    fn feiertage_je_land() {
        let (s, e) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        let labels = |l: &str| -> Vec<(Date, String)> {
            public_holidays(l, s, e)
                .into_iter()
                .map(|h| (h.start, h.label))
                .collect()
        };
        // Sachsen: Reformationstag und Buß- und Bettag (18.11.2026), kein Allerheiligen
        let sn = labels("SN");
        assert!(sn.contains(&(date!(2026 - 11 - 18), "Buß- und Bettag".into())));
        assert!(sn.contains(&(date!(2026 - 10 - 31), "Reformationstag".into())));
        assert!(!sn.iter().any(|(_, l)| l == "Allerheiligen"));
        // Bayern: Heilige Drei Könige, Fronleichnam, Allerheiligen
        let by = labels("BY");
        assert!(by.contains(&(date!(2027 - 01 - 06), "Heilige Drei Könige".into())));
        assert!(by.contains(&(date!(2027 - 05 - 27), "Fronleichnam".into())));
        // Berlin: Frauentag, kein Reformationstag
        let be = labels("BE");
        assert!(be.contains(&(date!(2027 - 03 - 08), "Internationaler Frauentag".into())));
        assert!(!be.iter().any(|(_, l)| l == "Reformationstag"));
        // Thüringen: Weltkindertag; Saarland: Mariä Himmelfahrt
        assert!(labels("TH").contains(&(date!(2026 - 09 - 20), "Weltkindertag".into())));
        assert!(labels("SL").contains(&(date!(2026 - 08 - 15), "Mariä Himmelfahrt".into())));
        // Neun bundesweite Tage überall
        for (c, _) in LAENDER {
            assert!(labels(c).len() >= 9, "{c}");
        }
    }

    #[test]
    fn buss_und_bettag() {
        // Mittwoch vor dem 23.11.: 2026 → 18.11., 2027 → 17.11., 2028 → 22.11.
        for (y, d) in [
            (2026, date!(2026 - 11 - 18)),
            (2027, date!(2027 - 11 - 17)),
            (2028, date!(2028 - 11 - 22)),
        ] {
            let h = public_holidays("SN", day(y, Month::January, 1), day(y, Month::December, 31));
            assert!(
                h.iter()
                    .any(|x| x.start == d && x.label == "Buß- und Bettag"),
                "{y}"
            );
        }
    }

    #[test]
    fn ferien_anderer_laender() {
        let (s, e) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        // Bayern: Sommer 2026 ragt hinein, Buß- und Bettag als unterrichtsfreier Tag
        let by = holidays("BY", s, e).unwrap();
        assert!(by.iter().any(|h| h.label == "Sommerferien"
            && h.start == date!(2026 - 08 - 03)
            && h.end == date!(2026 - 09 - 14)));
        assert!(by
            .iter()
            .any(|h| h.start == date!(2026 - 11 - 18) && h.end == date!(2026 - 11 - 18)));
        assert!(by
            .iter()
            .any(|h| h.label == "Weihnachtsferien" && h.end == date!(2027 - 01 - 08)));
        // Jedes Land hat 2026/27 Herbst-, Weihnachts- und Sommerferien
        for (c, _) in LAENDER {
            let h = holidays(c, s, e).unwrap_or_else(|| panic!("{c} ohne Ferien"));
            assert!(
                h.iter().any(|x| x.label.contains("Herbst")
                    || x.start.month() == Month::October
                    || x.start.month() == Month::November),
                "{c} Herbst"
            );
            assert!(
                h.iter().any(|x| x.start.month() == Month::December),
                "{c} Weihnachten"
            );
            // Sommer 2026 ragt ins Schuljahr (Sommer 2027 nur, wo er vor dem 01.08. beginnt)
            assert!(
                h.iter()
                    .any(|x| x.label.starts_with("Sommer") && x.start.year() == 2026),
                "{c} Sommer 2026"
            );
            // keine Überschneidungen
            for w in h.windows(2) {
                assert!(
                    w[0].end < w[1].start,
                    "{c}: {} / {}",
                    w[0].label,
                    w[1].label
                );
            }
        }
        // Alle hinterlegten Schuljahre: Weihnachtsferien vorhanden, keine Überschneidungen
        for y in 2026..=2029 {
            let (s, e) = (
                Date::from_calendar_date(y, Month::August, 1).unwrap(),
                Date::from_calendar_date(y + 1, Month::July, 31).unwrap(),
            );
            for (c, _) in LAENDER {
                let h = holidays(c, s, e).unwrap_or_else(|| panic!("{c} {y} ohne Ferien"));
                assert!(
                    h.iter()
                        .any(|x| x.start.month() == Month::December && x.start.year() == y),
                    "{c} {y} Weihnachten"
                );
                for w in h.windows(2) {
                    assert!(
                        w[0].end < w[1].start,
                        "{c} {y}: {} / {}",
                        w[0].label,
                        w[1].label
                    );
                }
            }
        }
        // TH 2029/30: Ministeriumsseite bildung.thueringen.de, abgerufen 09.12.2026
        let th29 = holidays("TH", date!(2029 - 08 - 01), date!(2030 - 07 - 31)).unwrap();
        assert!(th29.iter().any(|h| h.label == "Herbstferien"
            && h.start == date!(2029 - 10 - 22)
            && h.end == date!(2029 - 11 - 03)));
        assert!(th29.iter().any(|h| h.label == "Winterferien"
            && h.start == date!(2030 - 02 - 11)
            && h.end == date!(2030 - 02 - 16)));
    }

    #[test]
    fn ferien_mv_nach_afervo() {
        // AFerVO 2024/2030 M-V i. d. F. vom 06.08.2025, § 1 Nr. 1 e/f und § 3 Nr. 1 e/f
        let mv28 = holidays("MV", date!(2028 - 08 - 01), date!(2029 - 07 - 31)).unwrap();
        assert!(mv28.iter().any(|h| h.label == "Sommerferien"
            && h.start == date!(2029 - 06 - 18)
            && h.end == date!(2029 - 07 - 28)));
        assert!(mv28
            .iter()
            .any(|h| h.start == date!(2029 - 03 - 09) && h.end == date!(2029 - 03 - 09)));
        let mv29 = holidays("MV", date!(2029 - 08 - 01), date!(2030 - 07 - 31)).unwrap();
        assert!(mv29.iter().any(|h| h.label == "Herbstferien"
            && h.start == date!(2029 - 10 - 22)
            && h.end == date!(2029 - 10 - 27)));
        assert!(mv29.iter().any(|h| h.label == "Osterferien"
            && h.start == date!(2030 - 04 - 17)
            && h.end == date!(2030 - 04 - 26)));
        assert!(mv29
            .iter()
            .any(|h| h.start == date!(2030 - 05 - 31) && h.end == date!(2030 - 05 - 31)));
        assert!(mv29.iter().any(|h| h.label == "Sommerferien"
            && h.start == date!(2030 - 07 - 01)
            && h.end == date!(2030 - 08 - 10)));
        assert!(laender()
            .iter()
            .find(|l| l.code == "MV")
            .unwrap()
            .holiday_years
            .contains(&"2029/30".to_string()));
    }

    #[test]
    fn ohne_ferien_kein_ergebnis() {
        assert!(holidays("NRW", date!(2026 - 08 - 01), date!(2027 - 07 - 31)).is_some());
        let l = laender();
        // 16 Länder und „ohne Bundesland“ am Ende
        assert_eq!(l.len(), 17);
        let nw = l.iter().find(|x| x.code == "NW").unwrap();
        assert!(nw.legal_checked && nw.holiday_years.contains(&"2026/27".to_string()));
        assert!(
            movable_day_suggestions("BY", date!(2026 - 08 - 01), date!(2027 - 07 - 31), &[])
                .is_empty()
        );
    }

    #[test]
    fn ohne_bundesland_nichts_vorgegeben() {
        let xx = laender().into_iter().last().unwrap();
        assert_eq!(xx.code, OHNE_LAND);
        assert!(!xx.legal_checked && xx.holiday_years.is_empty());
        assert!(is_known("xx") && !legal_checked("XX"));
        assert_eq!(name("XX"), OHNE_LAND_NAME);
        let (s, e) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        assert_eq!(holidays("XX", s, e), Some(Vec::new()));
        assert!(public_holidays("XX", s, e).is_empty());
        assert!(movable_day_suggestions("XX", s, e, &[]).is_empty());
        // Stufen nur aus den allgemeinen Namen (EF, Q1, Q2)
        assert_eq!(stage("XX", "EF Deutsch"), Stage::Einfuehrung);
        assert_eq!(stage("XX", "Q2 Deutsch"), Stage::Qualifikation);
        assert_eq!(stage("XX", "11 Deutsch"), Stage::SekI);
    }
}
