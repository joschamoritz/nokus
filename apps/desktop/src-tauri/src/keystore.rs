//! Datenschlüssel des PCs: 32 Zufallsbyte, geschützt mit Windows DPAPI (an die
//! Windows-Anmeldung gebunden). Liegt unter `%LOCALAPPDATA%\NoKuS\` – nicht in OneDrive.

use std::path::{Path, PathBuf};

/// Ablageorte unter `%LOCALAPPDATA%\NoKuS\`.
pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    pub fn new() -> Result<Self, String> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or("LOCALAPPDATA ist nicht gesetzt.")?;
        let dir = base.join("NoKuS");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(Self { dir })
    }
    pub fn db(&self) -> PathBuf {
        self.dir.join("nokus.db")
    }
    pub fn key(&self) -> PathBuf {
        self.dir.join("schluessel.dpapi")
    }
    pub fn snapshot(&self) -> PathBuf {
        self.dir.join("vor-abgleich.db")
    }
    pub fn settings(&self) -> PathBuf {
        self.dir.join("einstellungen.json")
    }
}

/// Liest den Datenschlüssel oder legt ihn beim ersten Start an.
pub fn data_key(path: &Path) -> Result<Vec<u8>, String> {
    if path.exists() {
        let sealed = std::fs::read(path).map_err(|e| e.to_string())?;
        let key = unprotect(&sealed)?;
        if key.len() != 32 {
            return Err("Der gespeicherte Schlüssel ist beschädigt.".into());
        }
        return Ok(key);
    }
    let mut key = Vec::with_capacity(32);
    key.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    key.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    std::fs::write(path, protect(&key)?).map_err(|e| e.to_string())?;
    Ok(key)
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi(data, true)
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi(data, false)
}

#[cfg(windows)]
fn dpapi(data: &[u8], seal: bool) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: Ein- und Ausgabe sind gültige BLOBs; der Ausgabepuffer wird mit LocalFree freigegeben.
    let ok = unsafe {
        if seal {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 || output.pbData.is_null() {
        return Err(if seal {
            "Windows konnte den Schlüssel nicht schützen.".into()
        } else {
            "Der Schlüssel lässt sich mit dieser Windows-Anmeldung nicht öffnen.".into()
        });
    }
    // SAFETY: DPAPI hat `cbData` Byte unter `pbData` angelegt.
    let out = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as _);
    }
    Ok(out)
}

#[cfg(not(windows))]
fn protect(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("Die Desktop-App läuft nur unter Windows.".into())
}

#[cfg(not(windows))]
fn unprotect(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("Die Desktop-App läuft nur unter Windows.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn schluessel_bleibt_gleich_und_liegt_nicht_im_klartext() {
        let dir = tempfile_dir();
        let p = dir.join("k.dpapi");
        let a = data_key(&p).unwrap();
        let b = data_key(&p).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
        let raw = std::fs::read(&p).unwrap();
        assert!(!raw.windows(32).any(|w| w == a.as_slice()));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("nokus-key-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
