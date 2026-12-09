//! Rechtsgrundlagen je Land mit Wortlaut: eine Quelle für iPad und PC.
//! Die Texte stehen in `data/legal_<land>.json` (NRW wörtlich geprüft am 24./25.11.2026, siehe
//! `20 Konzept/Rechtsquellen in der App.md`; die übrigen Länder in `10 Recherche/Rechtsregeln …`);
//! bei jedem Schuljahreswechsel gegenlesen.

use serde::{Deserialize, Serialize};

const DATA: &str = include_str!("../data/legal_nrw.json");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegalNorm {
    pub id: String,
    pub title: String,
    pub source: String,
    pub text: String,
    /// Wie NoKuS die Norm umsetzt
    pub in_app: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegalGroup {
    pub title: String,
    pub norms: Vec<LegalNorm>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegalBasis {
    pub note: String,
    pub disclaimer: String,
    pub checked: String,
    pub sources: Vec<String>,
    pub groups: Vec<LegalGroup>,
}

/// Niedersachsen, wörtlich geprüft am 08.12.2026 (`10 Recherche/Rechtsregeln Niedersachsen.md`).
const DATA_NI: &str = include_str!("../data/legal_ni.json");

/// Bayern (Gymnasium: BayEUG, GSO, BaySchO, VollzBek DS – Schulen), wörtlich geprüft am
/// 08.12.2026 (`10 Recherche/Rechtsregeln Bayern.md`).
const DATA_BY: &str = include_str!("../data/legal_by.json");

/// Baden-Württemberg (Gymnasium der Normalform: NVO, AGVO, VwV Datenschutz), wörtlich geprüft am
/// 08.12.2026 (`10 Recherche/Rechtsregeln Baden-Württemberg.md`).
const DATA_BW: &str = include_str!("../data/legal_bw.json");

/// Hessen (Gymnasium: VOGSV, OAVO, SchDSV), wörtlich geprüft am 08.12.2026
/// (`10 Recherche/Rechtsregeln Hessen.md`).
const DATA_HE: &str = include_str!("../data/legal_he.json");
const DATA_RP: &str = include_str!("../data/legal_rp.json");

/// Saarland (Gymnasium G9: GymZeugnO, GOS-VO, Erlass Leistungsbewertung, SchulwDSG/SchulwDSV),
/// wörtlich geprüft am 08.12.2026 (`10 Recherche/Rechtsregeln Saarland.md`).
const DATA_SL: &str = include_str!("../data/legal_sl.json");

/// Sachsen (Gymnasium G8: SOGYA, VwV Schuldatenschutz, VwV AusSchul, VwV Schuljahresablauf),
/// wörtlich geprüft am 08.12.2026 (`10 Recherche/Rechtsregeln Sachsen.md`).
const DATA_SN: &str = include_str!("../data/legal_sn.json");

/// Schleswig-Holstein (Gymnasium G9: ZVO, GymVO, OAPVO, SchulDSVO), wörtlich geprüft am
/// 08.12.2026 (`10 Recherche/Rechtsregeln Schleswig-Holstein.md`).
const DATA_SH: &str = include_str!("../data/legal_sh.json");
const DATA_TH: &str = include_str!("../data/legal_th.json");
/// Brandenburg (Gymnasium: BbgSchulG, Sek I-V, GOSTV, VV-Leistungsbewertung, VV-GOSTV, DSV),
/// wörtlich geprüft am 09.12.2026 (`10 Recherche/Rechtsregeln Brandenburg.md`).
const DATA_BB: &str = include_str!("../data/legal_bb.json");
/// Berlin (Gymnasium: SchulG, Sek I-VO, VO-GO, SchuldatenV), wörtlich geprüft am 09.12.2026
/// (`10 Recherche/Rechtsregeln Berlin.md`).
const DATA_BE: &str = include_str!("../data/legal_be.json");
/// Hamburg (Gymnasium: HmbSG, APO-GrundStGy, VO-BF, APO-AH, Schul-Datenschutzverordnung),
/// wörtlich geprüft am 09.12.2026 (`10 Recherche/Rechtsregeln Hamburg.md`).
const DATA_HH: &str = include_str!("../data/legal_hh.json");
const DATA_HB: &str = include_str!("../data/legal_hb.json");
/// Mecklenburg-Vorpommern (Gymnasium: SchulG M-V, VersVO, LeistBewVO M-V, APVO M-V,
/// SchulDSVO M-V), wörtlich geprüft am 09.12.2026
/// (`10 Recherche/Rechtsregeln Mecklenburg-Vorpommern.md`).
const DATA_MV: &str = include_str!("../data/legal_mv.json");
/// Sachsen-Anhalt (Gymnasium: SchulG LSA, VersetzVO, OberStV, RdErl. Leistungsbewertung,
/// RdErl. Zeugnisse, RdErl. Schülerstammblatt), wörtlich geprüft am 09.12.2026
/// (`10 Recherche/Rechtsregeln Sachsen-Anhalt.md`).
const DATA_ST: &str = include_str!("../data/legal_st.json");

/// Alle Rechtsgrundlagen (NRW).
pub fn legal_basis() -> LegalBasis {
    serde_json::from_str(DATA).expect("legal_nrw.json ist gültig (Test)")
}

/// Rechtsgrundlagen des Landes; `None` für Länder, deren Regeln noch nicht geprüft sind.
pub fn legal_basis_for(land: &str) -> Option<LegalBasis> {
    match crate::laender::code(land).as_str() {
        "NW" => Some(legal_basis()),
        "NI" => Some(serde_json::from_str(DATA_NI).expect("legal_ni.json ist gültig (Test)")),
        "BY" => Some(serde_json::from_str(DATA_BY).expect("legal_by.json ist gültig (Test)")),
        "BW" => Some(serde_json::from_str(DATA_BW).expect("legal_bw.json ist gültig (Test)")),
        "HE" => Some(serde_json::from_str(DATA_HE).expect("legal_he.json ist gültig (Test)")),
        "RP" => Some(serde_json::from_str(DATA_RP).expect("legal_rp.json ist gültig (Test)")),
        "SL" => Some(serde_json::from_str(DATA_SL).expect("legal_sl.json ist gültig (Test)")),
        "SN" => Some(serde_json::from_str(DATA_SN).expect("legal_sn.json ist gültig (Test)")),
        "SH" => Some(serde_json::from_str(DATA_SH).expect("legal_sh.json ist gültig (Test)")),
        "TH" => Some(serde_json::from_str(DATA_TH).expect("legal_th.json ist gültig (Test)")),
        "BB" => Some(serde_json::from_str(DATA_BB).expect("legal_bb.json ist gültig (Test)")),
        "BE" => Some(serde_json::from_str(DATA_BE).expect("legal_be.json ist gültig (Test)")),
        "HH" => Some(serde_json::from_str(DATA_HH).expect("legal_hh.json ist gültig (Test)")),
        "HB" => Some(serde_json::from_str(DATA_HB).expect("legal_hb.json ist gültig (Test)")),
        "MV" => Some(serde_json::from_str(DATA_MV).expect("legal_mv.json ist gültig (Test)")),
        "ST" => Some(serde_json::from_str(DATA_ST).expect("legal_st.json ist gültig (Test)")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daten_sind_vollstaendig() {
        let b = legal_basis();
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        assert_eq!(norms.len(), 20);
        // Kennungen, auf die die Apps verweisen
        for id in [
            "schulg-50-4",
            "apos1-7-3",
            "gost-13-3",
            "vodv-9-2",
            "schulg-120-9",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty()));
        assert!(!norms.iter().any(|n| n.in_app.contains("Geplant")));
    }

    #[test]
    fn bayern_gymnasium() {
        let b = legal_basis_for("BY").unwrap();
        assert!(b.note.contains("Gymnasien in Bayern"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "gso-40-3",
            "bayeug-75-1",
            "gso-28-1",
            "gso-29-2",
            "bayeug-52-3",
            "bayscho-anl1-2-5",
            "vollzbek-3-2-4",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn baden_wuerttemberg_gymnasium() {
        let b = legal_basis_for("BW").unwrap();
        assert!(b.note.contains("Baden-Württemberg"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "nvo-4-2",
            "nvo-7-2",
            "nvo-3-1",
            "agvo-6-1",
            "vwv-ds-1-13-1",
            "vwv-ds-anl1-loeschung",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn hessen_gymnasium() {
        let b = legal_basis_for("HE").unwrap();
        assert!(b.note.contains("Gymnasien in Hessen"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "vogsv-23-2",
            "vogsv-19-1",
            "vogsv-32-3",
            "oavo-9-2",
            "schdsv-20-2",
            "schdsv-17-3",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn rheinland_pfalz_gymnasium() {
        let b = legal_basis_for("RP").unwrap();
        assert!(b.note.contains("Gymnasien in Rheinland-Pfalz"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "uescho-77-1",
            "uescho-77-3",
            "uescho-80-5",
            "uescho-61-2",
            "uescho-53-3",
            "uescho-89-4",
            "uescho-90-2",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn saarland_gymnasium() {
        let b = legal_basis_for("SL").unwrap();
        assert!(b.note.contains("Gymnasien im Saarland"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "gymzeugno-16-1",
            "gymzeugno-16-2",
            "gymzeugno-6-3",
            "erlass-3-4-5",
            "gosvo-25-2",
            "gosvo-26-1",
            "gosvo-26-2",
            "schulwdsg-5-1",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn sachsen_gymnasium() {
        let b = legal_basis_for("SN").unwrap();
        assert!(b.note.contains("Gymnasien in Sachsen"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "sogya-24-6",
            "sogya-25-3",
            "sogya-32-4",
            "sogya-25-2",
            "vwv-sds-5-4-b",
            "vwv-sds-5-5-a",
            "vwv-sds-3-3",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn schleswig_holstein_gymnasium() {
        let b = legal_basis_for("SH").unwrap();
        assert!(b.note.contains("Gymnasien in Schleswig-Holstein"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "zvo-7-1-3",
            "zvo-1-2",
            "zvo-2-1",
            "erlass-ln-2",
            "schulg-30-10",
            "oapvo-11-3",
            "schuldsvo-14-1",
            "schuldsvo-14-6",
            "schuldsvo-15",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn thueringen_gymnasium() {
        let b = legal_basis_for("TH").unwrap();
        assert!(b.note.contains("Gymnasien in Thüringen"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "schulo-60-5",
            "schulo-18-1",
            "schulo-58-1",
            "schulo-74-11",
            "schulo-136-6",
            "vwv-2000-private-geraete",
            "schulo-136-10",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn hamburg_gymnasium() {
        let b = legal_basis_for("HH").unwrap();
        assert!(b.note.contains("Gymnasien in Hamburg"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "vobf-4-6",
            "apo-2-1",
            "apoah-10-1",
            "hmbsg-98-5",
            "rl-privat-1",
            "rl-privat-2-3",
            "schuldsv-4-1",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn sachsen_anhalt_gymnasium() {
        let b = legal_basis_for("ST").unwrap();
        assert!(b.note.contains("Gymnasien in Sachsen-Anhalt"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "rderl-lb-4-1-10",
            "rderl-lb-8-1",
            "rderl-lb-2-3",
            "versetzvo-13",
            "versetzvo-2-2",
            "rderl-zeugnisse-4-1-2",
            "oberstv-7",
            "rderl-lb-4-1-11",
            "schulg-84a-5",
            "schulg-84a-6",
            "schulg-84e-2",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn mecklenburg_vorpommern_gymnasium() {
        let b = legal_basis_for("MV").unwrap();
        assert!(b.note.contains("Gymnasien in Mecklenburg-Vorpommern"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "leistbewvo-14-5",
            "leistbewvo-14-1",
            "versvo-3",
            "versvo-10-1",
            "apvo-15",
            "apvo-21-4",
            "apvo-22-1",
            "schuldsvo-7",
            "schuldsvo-anl2",
            "schuldsvo-6-6",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn bremen_gymnasium() {
        let b = legal_basis_for("HB").unwrap();
        assert!(b.note.contains("Gymnasien in Bremen"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "gymvo-11",
            "gyovo-17",
            "gyovo-12",
            "zeugnisvo-3-3",
            "zeugnisvo-8-1",
            "bremschuldsg-4-2",
            "bremschuldsg-4-3",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn berlin_gymnasium() {
        let b = legal_basis_for("BE").unwrap();
        assert!(b.note.contains("Gymnasien in Berlin"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "seki-3-8",
            "vogo-18-1",
            "seki-20-4",
            "vogo-15-4",
            "schulg-64-2",
            "schuldatenv-17",
            "schuldatenv-16-1",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn brandenburg_gymnasium() {
        let b = legal_basis_for("BB").unwrap();
        assert!(b.note.contains("Gymnasien in Brandenburg"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        // Kennungen, auf die die Apps verweisen
        for id in [
            "vv-lb-4-3",
            "vv-lb-5-6",
            "gostv-11-1",
            "dsv-5-1",
            "dsv-12-1",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
    }

    #[test]
    fn niedersachsen_und_ungepruefte_laender() {
        let b = legal_basis_for("NI").unwrap();
        assert!(b.note.contains("Niedersachsen"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        for id in [
            "eb-weschvo-2-7",
            "absz-3-4",
            "eb-weschvo-2-8",
            "vogo-7-3",
            "pdvlk-1-1",
            "pdvlk-4-3",
        ] {
            assert!(norms.iter().any(|n| n.id == id), "{id} fehlt");
        }
        assert!(norms
            .iter()
            .all(|n| !n.text.is_empty() && !n.source.is_empty() && !n.in_app.is_empty()));
        // Kennungen eindeutig
        let mut ids: Vec<&str> = norms.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), norms.len());
        assert_eq!(legal_basis_for("NRW"), Some(legal_basis()));
        assert!(legal_basis_for("XX").is_none());
        // Jedes geprüfte Land hat seine Rechtsgrundlagen
        for l in crate::laender::LEGAL_CHECKED {
            assert!(legal_basis_for(l).is_some(), "{l}");
        }
    }
}
