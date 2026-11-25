//! UniFFI-Schicht. Grob statt fein: Die App ruft Anwendungsfälle auf, keine Tabellen.
//! Hier steht keine Fachlogik – nur Übersetzung zwischen nokus-core und Swift.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

uniffi::setup_scaffolding!();

/// Fehler, wie Swift sie sieht.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum NokusError {
    #[error("{message}")]
    InvalidKey { message: String },
    #[error("{message}")]
    WrongKeyOrCorrupt { message: String },
    #[error("{message}")]
    SchemaTooNew { message: String },
    #[error("{message}")]
    Storage { message: String },
}

impl From<nokus_core::CoreError> for NokusError {
    fn from(e: nokus_core::CoreError) -> Self {
        use nokus_core::CoreError as C;
        let message = e.to_string();
        match e {
            C::InvalidKeyLength { .. } => NokusError::InvalidKey { message },
            C::WrongKeyOrCorrupt => NokusError::WrongKeyOrCorrupt { message },
            C::SchemaTooNew { .. } => NokusError::SchemaTooNew { message },
            C::Sqlite(_) => NokusError::Storage { message },
        }
    }
}

/// Zustand des Speichers (ohne Personendaten).
#[derive(Debug, Clone, uniffi::Record)]
pub struct StoreStatus {
    pub schema_version: u32,
    pub cipher_version: String,
    pub op_count: u64,
}

/// Version des Kerns.
#[uniffi::export]
pub fn core_version() -> String {
    nokus_core::version().to_string()
}

/// Länge des Datenschlüssels in Byte.
#[uniffi::export]
pub fn key_length() -> u32 {
    nokus_core::KEY_LEN as u32
}

#[derive(uniffi::Object)]
pub struct NokusStore {
    inner: Mutex<nokus_core::Store>,
}

#[uniffi::export]
impl NokusStore {
    /// Öffnet die verschlüsselte Datenbank unter `path` mit dem Datenschlüssel `key` (32 Byte).
    #[uniffi::constructor]
    pub fn open(path: String, key: Vec<u8>) -> Result<Arc<Self>, NokusError> {
        let store = nokus_core::Store::open(&PathBuf::from(path), &key)?;
        Ok(Arc::new(Self {
            inner: Mutex::new(store),
        }))
    }

    pub fn status(&self) -> Result<StoreStatus, NokusError> {
        let guard = self.inner.lock().map_err(|_| NokusError::Storage {
            message: "Interner Sperrfehler".into(),
        })?;
        let s = guard.status()?;
        Ok(StoreStatus {
            schema_version: s.schema_version,
            cipher_version: s.cipher_version,
            op_count: s.op_count,
        })
    }
}
