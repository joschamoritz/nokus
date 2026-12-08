//! Rechtsgrundlagen (NRW) mit Wortlaut: eine Quelle für iPad und PC.
//! Die Texte stehen in `data/legal_nrw.json` (wörtlich geprüft am 24./25.11.2026, siehe
//! `20 Konzept/Rechtsquellen in der App.md`); bei jedem Schuljahreswechsel gegenlesen.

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

/// Alle Rechtsgrundlagen (NRW).
pub fn legal_basis() -> LegalBasis {
    serde_json::from_str(DATA).expect("legal_nrw.json ist gültig (Test)")
}

/// Rechtsgrundlagen des Landes; `None` für Länder, deren Regeln noch nicht geprüft sind.
pub fn legal_basis_for(land: &str) -> Option<LegalBasis> {
    match crate::laender::code(land).as_str() {
        "NW" => Some(legal_basis()),
        "NI" => Some(serde_json::from_str(DATA_NI).expect("legal_ni.json ist gültig (Test)")),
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
    fn niedersachsen_und_ungepruefte_laender() {
        let b = legal_basis_for("NI").unwrap();
        assert!(b.note.contains("Niedersachsen"));
        let norms: Vec<&LegalNorm> = b.groups.iter().flat_map(|g| &g.norms).collect();
        for id in [
            "eb-weschvo-2-7",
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
        assert!(legal_basis_for("HB").is_none());
        // Jedes geprüfte Land hat seine Rechtsgrundlagen
        for l in crate::laender::LEGAL_CHECKED {
            assert!(legal_basis_for(l).is_some(), "{l}");
        }
    }
}
