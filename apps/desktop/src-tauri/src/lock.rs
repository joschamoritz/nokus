//! App-Sperre am PC mit Windows Hello (Datenschutzprüfung 20.12.2026, S5): Zugangsschutz nach
//! § 2 Abs. 2 Satz 2 VO-DV I unabhängig davon, wie Windows selbst eingestellt ist.
//!
//! - Gesperrt wird beim Start und nach einer Leerlaufzeit (Standard 5 Minuten, wie am iPad).
//! - Solange gesperrt ist, verweigert `session()` jeden Zugriff auf die Datenbank; die
//!   Oberfläche zeigt nur den Sperrbildschirm.
//! - Entsperrt wird mit Windows Hello (Gesicht, Fingerabdruck oder PIN). NoKuS erfährt nur
//!   „bestätigt“ oder nicht; biometrische Daten verarbeitet allein Windows.
//! - Ist Windows Hello nicht eingerichtet, sperrt NoKuS nicht (sonst käme niemand mehr an die
//!   Daten) und sagt das in den Einstellungen.
//!
//! Die Einstellung gilt nur für diesen PC (`sperre.json` im Datenordner, keine Schülerdaten).

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Leerlaufzeit bis zur Sperre; 0 = aus.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LockPrefs {
    pub minutes: u32,
}

impl Default for LockPrefs {
    fn default() -> Self {
        Self { minutes: 5 }
    }
}

pub fn load(path: &Path) -> LockPrefs {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, prefs: LockPrefs) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(&prefs).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("Einstellung nicht gespeichert: {e}"))
}

/// Ist Windows Hello für diese Anmeldung eingerichtet?
#[cfg(windows)]
pub fn available() -> bool {
    use windows::Security::Credentials::UI::{
        UserConsentVerifier, UserConsentVerifierAvailability,
    };
    UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|op| op.join())
        .is_ok_and(|a| a == UserConsentVerifierAvailability::Available)
}

#[cfg(not(windows))]
pub fn available() -> bool {
    false
}

/// Fragt Windows Hello über dem Fenster `hwnd`. `Ok(true)` nur bei erfolgreicher Bestätigung;
/// Abbrechen ist `Ok(false)`. Blockiert bis zur Antwort: nicht im Hauptthread aufrufen.
#[cfg(windows)]
pub fn verify(hwnd: isize, message: &str) -> Result<bool, String> {
    use windows::core::{factory, HSTRING};
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use windows_future::IAsyncOperation;

    let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
        .map_err(|e| format!("Windows Hello nicht erreichbar: {e}"))?;
    let op: IAsyncOperation<UserConsentVerificationResult> = unsafe {
        interop.RequestVerificationForWindowAsync(HWND(hwnd as *mut _), &HSTRING::from(message))
    }
    .map_err(|e| format!("Windows Hello nicht erreichbar: {e}"))?;
    let result = op.join().map_err(|e| format!("Windows Hello: {e}"))?;
    Ok(result == UserConsentVerificationResult::Verified)
}

#[cfg(not(windows))]
pub fn verify(_hwnd: isize, _message: &str) -> Result<bool, String> {
    Err("Windows Hello gibt es nur unter Windows.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_fuenf_minuten_und_speichern() {
        let dir = std::env::temp_dir().join(format!("nokus-sperre-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("sperre.json");
        assert_eq!(load(&f).minutes, 5, "ohne Datei: wie am iPad 5 Minuten");
        save(&f, LockPrefs { minutes: 0 }).unwrap();
        assert_eq!(load(&f).minutes, 0);
        std::fs::write(&f, b"kaputt").unwrap();
        assert_eq!(load(&f).minutes, 5, "unlesbar: lieber sperren");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    /// Fragt die echte Windows-Schnittstelle (ohne Dialog): Läuft der WinRT-Aufruf durch?
    /// `cargo test -- --ignored hello_verfuegbarkeit --nocapture`
    #[test]
    #[ignore]
    fn hello_verfuegbarkeit() {
        use windows::Security::Credentials::UI::UserConsentVerifier;
        let raw = UserConsentVerifier::CheckAvailabilityAsync().and_then(|op| op.join());
        println!(
            "Windows Hello: {raw:?} → eingerichtet: {}",
            super::available()
        );
    }
}
