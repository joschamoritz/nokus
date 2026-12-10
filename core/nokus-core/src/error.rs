use thiserror::Error;

/// Fehler des Kerns. Meldungen sind deutsch, weil sie bis in die Oberfläche durchgereicht werden können.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Der Schlüssel muss genau {expected} Byte lang sein (erhalten: {actual}).")]
    InvalidKeyLength { expected: usize, actual: usize },

    #[error("Die Datenbank lässt sich mit diesem Schlüssel nicht öffnen (falscher Schlüssel oder beschädigte Datei).")]
    WrongKeyOrCorrupt,

    #[error("Die Datenbank hat Schema-Version {found}, dieser Kern kennt höchstens {supported}. Bitte die App aktualisieren.")]
    SchemaTooNew { found: u32, supported: u32 },

    #[error("Datenfehler: {0}")]
    Data(String),

    #[error("Speicherfehler: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Beide Geräte wurden getrennt eingerichtet; zusammengeführt gäbe es Einträge doppelt.
    /// `detail` nennt keine Namen: Die Meldung geht im WLAN unverschlüsselt zurück.
    #[error("Beide Geräte wurden getrennt eingerichtet ({detail}). Zusammengeführt gäbe es Einträge doppelt, deshalb hat NoKuS nichts übernommen. Ein Gerät sollte die Daten des anderen übernehmen.")]
    SeparateSetup { detail: String },
}
