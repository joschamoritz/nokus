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

    #[error("Speicherfehler: {}", sqlite_de(.0))]
    Sqlite(#[from] rusqlite::Error),

    /// Beide Geräte wurden getrennt eingerichtet; zusammengeführt gäbe es Einträge doppelt.
    /// `detail` nennt keine Namen: Die Meldung geht im WLAN unverschlüsselt zurück.
    #[error("Beide Geräte wurden getrennt eingerichtet ({detail}). Zusammengeführt gäbe es Einträge doppelt, deshalb hat NoKuS nichts übernommen. Ein Gerät sollte die Daten des anderen übernehmen.")]
    SeparateSetup { detail: String },

    /// Abgleichpaket ist nicht neuer als das zuletzt übernommene dieses Absenders (aufbewahrte
    /// alte Datei, wieder eingespieltes Paket). Der Ordner-Weg überspringt es still.
    #[error("Dieses Abgleichpaket ist nicht neuer als das zuletzt übernommene und wird nicht noch einmal eingespielt.")]
    StalePackage,

    /// Die tägliche Prüfung hat beschädigte Seiten gefunden (H3). `detail` nennt nur Seiten und
    /// Indizes. Die Meldung enthält bewusst nicht „aktualisieren“: Daran erkennen die Apps eine
    /// Datenbank aus einer neueren Fassung.
    #[error("Die Datenbank auf diesem Gerät ist beschädigt ({detail}). NoKuS arbeitet nicht auf ihr weiter, damit nichts verloren geht. Übernimm die letzte automatische Kopie, eine Sicherung oder die Daten des gekoppelten Geräts.")]
    Damaged { detail: String },
}

/// SQLite-Meldungen auf Deutsch (C-Punkt, zweite Runde: sie kamen englisch bis in die
/// Oberfläche). Unbekanntes bleibt technisch, mit Hinweis.
fn sqlite_de(e: &rusqlite::Error) -> String {
    use rusqlite::ErrorCode as E;
    if let rusqlite::Error::SqliteFailure(f, _) = e {
        let t = match f.code {
            E::DatabaseBusy | E::DatabaseLocked => {
                "Die Datenbank ist gerade belegt (ist NoKuS zweimal geöffnet?). Bitte gleich noch einmal versuchen."
            }
            E::ConstraintViolation => {
                "Der Eintrag passt nicht zu den vorhandenen Daten (doppelt oder auf etwas Gelöschtes bezogen)."
            }
            E::DiskFull => "Der Speicher ist voll.",
            E::ReadOnly => "Die Datenbank ist schreibgeschützt.",
            E::CannotOpen => "Die Datenbank lässt sich nicht öffnen.",
            E::NotADatabase | E::DatabaseCorrupt => {
                "Die Datenbank ist beschädigt oder der Schlüssel passt nicht."
            }
            E::SystemIoFailure => "Lesen oder Schreiben auf dem Datenträger ist fehlgeschlagen.",
            _ => "",
        };
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if matches!(e, rusqlite::Error::QueryReturnedNoRows) {
        return "Eintrag nicht gefunden (vielleicht inzwischen gelöscht, auch auf einem anderen Gerät).".into();
    }
    format!("{e} (technische Meldung)")
}

#[cfg(test)]
mod tests {
    #[test]
    fn sqlite_meldungen_deutsch() {
        let e = super::CoreError::from(rusqlite::Error::QueryReturnedNoRows);
        assert!(e
            .to_string()
            .starts_with("Speicherfehler: Eintrag nicht gefunden"));
        let busy = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        );
        assert!(super::CoreError::from(busy)
            .to_string()
            .contains("gerade belegt"));
    }
}
