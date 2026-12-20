//! Datenschlüssel des PCs: 32 Zufallsbyte, geschützt mit Windows DPAPI (an die
//! Windows-Anmeldung gebunden). Liegt unter `%LOCALAPPDATA%\NoKuS-Daten\` – nicht in OneDrive.

use std::path::{Path, PathBuf};

#[cfg(windows)]
use zeroize::Zeroize;
use zeroize::Zeroizing;

/// Ordner der Daten unter `%LOCALAPPDATA%`. Bewusst nicht `NoKuS`: Dorthin installiert
/// der Windows-Installer das Programm, und Programm und Daten sollen sich keinen Ordner
/// teilen (Update und Deinstallation dürfen die Daten nie berühren).
pub const DATA_DIR: &str = "NoKuS-Daten";
/// Ablageort bis 07.12.2026; vorhandene Daten werden beim Start einmal verschoben.
const OLD_DIR: &str = "NoKuS";
/// Alles, was NoKuS im Datenordner ablegt.
const DATA_FILES: [&str; 6] = [
    "nokus.db",
    "nokus.db-wal",
    "nokus.db-shm",
    "schluessel.dpapi",
    "vor-abgleich.db",
    "einstellungen.json",
];

/// Ablageorte unter `%LOCALAPPDATA%\NoKuS-Daten\`.
pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    pub fn new() -> Result<Self, String> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or("LOCALAPPDATA ist nicht gesetzt.")?;
        let dir = base.join(DATA_DIR);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if !move_old_data(&base.join(OLD_DIR), &dir) {
            // Verschieben gescheitert: lieber am alten Ort weiterarbeiten als ohne Daten.
            return Ok(Self {
                dir: base.join(OLD_DIR),
            });
        }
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
    /// App-Sperre (Leerlaufzeit), nur dieser PC
    pub fn lock(&self) -> PathBuf {
        self.dir.join("sperre.json")
    }
}

/// Verschiebt Daten vom alten Ablageort, solange am neuen noch keine Datenbank liegt.
/// Gibt `false` zurück, wenn das scheitert; dann ist alles wieder am alten Ort.
fn move_old_data(old: &Path, new: &Path) -> bool {
    if new.join("nokus.db").exists() || !old.join("nokus.db").exists() {
        return true;
    }
    let mut moved: Vec<&str> = Vec::new();
    for name in DATA_FILES {
        let from = old.join(name);
        if !from.exists() {
            continue;
        }
        if std::fs::rename(&from, new.join(name)).is_err() {
            for back in moved {
                let _ = std::fs::rename(new.join(back), old.join(back));
            }
            return false;
        }
        moved.push(name);
    }
    true
}

/// Startfehler, „Neu beginnen“: Datenbank und – wenn er nicht lesbar ist – den Schlüssel nicht
/// löschen, sondern mit Zeitstempel daneben legen (`nokus-zurückgelegt-<Zeit>.db`). Danach legt
/// NoKuS beim nächsten Öffnen eine leere Datenbank an.
pub fn set_aside(paths: &Paths, with_key: bool) -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut moves: Vec<(PathBuf, PathBuf)> = ["", "-wal", "-shm"]
        .iter()
        .map(|s| {
            (
                paths.dir.join(format!("nokus.db{s}")),
                paths.dir.join(format!("nokus-zurückgelegt-{stamp}.db{s}")),
            )
        })
        .collect();
    if with_key {
        moves.push((
            paths.key(),
            paths
                .dir
                .join(format!("schluessel-zurückgelegt-{stamp}.dpapi")),
        ));
    }
    for (from, to) in moves {
        if from.exists() {
            std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Wie lange zur Seite gelegte Datenbanken (und Schlüssel) aufbewahrt werden, in Tagen. Danach
/// fallen sie beim Start weg: Sie enthalten Personendaten, die sonst keine Löschfrist erreicht.
pub const SET_ASIDE_DAYS: u64 = 30;

/// Zur Seite gelegte Datenbanken und Schlüssel älter als `max_days` löschen (0 = alle).
/// Rückgabe: Zahl der gelöschten Dateien.
pub fn purge_set_aside(paths: &Paths, max_days: u64) -> usize {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let Ok(entries) = std::fs::read_dir(&paths.dir) else {
        return 0;
    };
    let mut n = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(rest) = name
            .strip_prefix("nokus-zurückgelegt-")
            .or_else(|| name.strip_prefix("schluessel-zurückgelegt-"))
        else {
            continue;
        };
        let stamp: u64 = rest
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        if now.saturating_sub(stamp) >= max_days * 86_400 && std::fs::remove_file(e.path()).is_ok()
        {
            n += 1;
        }
    }
    n
}

/// Liest den Datenschlüssel oder legt ihn beim ersten Start an. Der Schlüssel wird beim
/// Freigeben überschrieben (Prüfung zeroize 19.12.2026, ZA-0007).
pub fn data_key(path: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    if path.exists() {
        let sealed = std::fs::read(path).map_err(|e| e.to_string())?;
        let key = unprotect(&sealed)?;
        if key.len() != 32 {
            return Err("Der gespeicherte Schlüssel ist beschädigt.".into());
        }
        return Ok(key);
    }
    // Kapazität vorab fest: Beim Wachsen bliebe eine ungelöschte Teilkopie zurück.
    let mut key = Zeroizing::new(Vec::with_capacity(32));
    key.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    key.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    std::fs::write(path, protect(&key)?).map_err(|e| e.to_string())?;
    Ok(key)
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi(data, true).map(|sealed| sealed.to_vec())
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    dpapi(data, false)
}

#[cfg(windows)]
fn dpapi(data: &[u8], seal: bool) -> Result<Zeroizing<Vec<u8>>, String> {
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
    // SAFETY: DPAPI hat `cbData` Byte unter `pbData` angelegt; der Puffer gehört uns bis LocalFree.
    let buf = unsafe { std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
    let out = Zeroizing::new(buf.to_vec());
    // Beim Entschlüsseln steht hier der Datenschlüssel im Klartext: vor dem Freigeben
    // überschreiben, wie Microsoft es für CryptUnprotectData empfiehlt (ZA-0007)
    buf.zeroize();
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
fn unprotect(_: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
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

    #[test]
    fn alte_daten_ziehen_um_und_programm_bleibt() {
        let base = tempfile_dir();
        let (old, new) = (base.join("alt"), base.join("neu"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("nokus.db"), b"db").unwrap();
        std::fs::write(old.join("schluessel.dpapi"), b"k").unwrap();
        std::fs::write(old.join("nokus-desktop.exe"), b"exe").unwrap();
        assert!(move_old_data(&old, &new));
        assert_eq!(std::fs::read(new.join("nokus.db")).unwrap(), b"db");
        assert_eq!(std::fs::read(new.join("schluessel.dpapi")).unwrap(), b"k");
        assert!(!old.join("nokus.db").exists());
        assert!(old.join("nokus-desktop.exe").exists());
        assert!(!new.join("nokus-desktop.exe").exists());

        // Liegt am neuen Ort schon eine Datenbank, bleibt alles, wie es ist.
        std::fs::write(old.join("nokus.db"), b"alt").unwrap();
        assert!(move_old_data(&old, &new));
        assert_eq!(std::fs::read(new.join("nokus.db")).unwrap(), b"db");
        assert_eq!(std::fs::read(old.join("nokus.db")).unwrap(), b"alt");
        let _ = std::fs::remove_dir_all(base);
    }

    fn tempfile_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("nokus-key-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
