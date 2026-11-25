//! NoKuS – Kern.
//!
//! Alles, was auf iPad und Desktop gleich sein muss, liegt hier:
//! Datenmodell, Speicher, Stundengenerator, Notenberechnung, Importe.
//! M0 enthält nur den verschlüsselten Speicher und das Änderungsprotokoll.

pub mod error;
pub mod store;

pub use error::CoreError;
pub use store::{Store, StoreStatus, KEY_LEN};

/// Version des Kerns (aus Cargo.toml).
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
