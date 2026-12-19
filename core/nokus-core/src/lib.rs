//! NoKuS – Kern.
//!
//! Alles, was auf iPad und Desktop gleich sein muss, liegt hier:
//! Datenmodell, Speicher, Stundengenerator, Notenberechnung, Importe.
//! M0 enthält nur den verschlüsselten Speicher und das Änderungsprotokoll.

pub mod absences;
pub mod archive;
pub mod backup;
pub mod calendar;
pub mod checklists;
pub mod classroom;
pub mod closing;
pub mod codes;
pub mod colors;
pub mod continuation;
pub mod deadlines;
pub mod demo;
pub mod error;
pub mod flags;
pub mod folder;
pub mod gradebook;
pub mod grades;
pub mod ical;
pub mod import;
pub mod inbox;
pub mod integrity;
pub mod laender;
pub mod legal;
pub mod n42export;
pub mod names;
pub mod noten42;
pub mod nrw;
pub mod obsidian;
pub mod pairing;
pub mod periods;
pub mod profile;
#[cfg(test)]
mod props;
pub mod replica;
pub mod report;
pub mod retention;
pub mod schedule;
pub mod screenshot;
pub mod selfdoc;
pub mod settings;
pub mod setup;
pub mod store;
pub mod sync;
pub mod syncmeta;
pub mod teaching;
#[cfg(test)]
mod testreihe;
mod timestamp;
pub mod trash;
#[cfg(test)]
mod upgrade;
pub mod wlan;
pub mod yearly;

pub use error::CoreError;
pub use store::{Store, StoreStatus, KEY_LEN};

/// Version des Kerns (aus Cargo.toml).
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
