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

/// Alle Rechtsgrundlagen.
pub fn legal_basis() -> LegalBasis {
    serde_json::from_str(DATA).expect("legal_nrw.json ist gültig (Test)")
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
}
