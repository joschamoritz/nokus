//! Sicherung als eine Datei (v0.1 Umfang, „Sicherung“): eine Kopie der Datenbank, verschlüsselt
//! mit einem Passwort der Lehrkraft statt mit dem Geräteschlüssel. So lässt sie sich auf einem
//! anderen Gerät wiederherstellen; ohne das Passwort ist sie unlesbar (SQLCipher, PBKDF2).

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::store::{key_literal, Store, KEY_LEN, SCHEMA_VERSION};
use crate::CoreError;

/// Mindestlänge des Sicherungspassworts. Seit 14.12.2026 wie beim Export (12 Zeichen, 6
/// verschiedene): Die Ableitung von SQLCipher ist teuer, aber „aaaaaaaa“ oder „12345678“ stehen
/// in jeder Rateliste weit vorn (Gerätetest 14.12.2026). Gilt nur beim Erstellen; ältere
/// Sicherungen mit kürzerem Passwort lassen sich weiter wiederherstellen.
pub const MIN_PASSWORD_LEN: usize = 12;
/// So viele verschiedene Zeichen braucht das Sicherungspasswort mindestens.
pub const MIN_PASSWORD_DISTINCT: usize = 6;

pub(crate) fn check_password(password: &str) -> Result<(), CoreError> {
    let chars: Vec<char> = password.chars().collect();
    let distinct: std::collections::HashSet<char> = chars.iter().copied().collect();
    if chars.len() < MIN_PASSWORD_LEN || distinct.len() < MIN_PASSWORD_DISTINCT {
        return Err(CoreError::Data(format!(
            "Das Passwort braucht mindestens {MIN_PASSWORD_LEN} Zeichen und darf sich nicht \
             nur wiederholen. Gut geht ein Satz aus vier, fünf Wörtern."
        )));
    }
    // SQLCipher liest `x'…'` als Rohschlüssel statt als Passwort (L7). Beim Erstellen ablehnen;
    // ältere Sicherungen mit so einem Passwort lassen sich weiter wiederherstellen.
    if password.len() >= 2 && password[..2].eq_ignore_ascii_case("x'") {
        return Err(CoreError::Data(
            "Das Passwort darf nicht mit x' beginnen. Bitte ein anderes wählen.".into(),
        ));
    }
    Ok(())
}

pub(crate) fn path_str(p: &Path) -> Result<String, CoreError> {
    p.to_str()
        .map(str::to_string)
        .ok_or_else(|| CoreError::Data("Ungültiger Dateipfad.".into()))
}

pub(crate) fn remove_db_files(p: &Path) -> Result<(), CoreError> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let f = PathBuf::from(format!("{}{suffix}", p.display()));
        if f.exists() {
            std::fs::remove_file(&f).map_err(|e| CoreError::Data(e.to_string()))?;
        }
    }
    Ok(())
}

/// Ersetzt die Datenbank `target` durch die fertige, geschlossene Datei `src` in einem Schritt
/// (Umbenennen ersetzt die Zieldatei atomar). Vorher fallen nur die Begleitdateien des Ziels
/// (-wal, -shm, -journal) weg, damit SQLite kein altes Protokoll auf die neue Datei anwendet. Ein
/// Absturz dazwischen lässt die alte oder die neue Datenbank zurück, nie eine leere oder halbe.
pub(crate) fn replace_db(src: &Path, target: &Path) -> Result<(), CoreError> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let f = PathBuf::from(format!("{}{suffix}", target.display()));
        if f.exists() {
            std::fs::remove_file(&f).map_err(|e| CoreError::Data(e.to_string()))?;
        }
    }
    std::fs::rename(src, target).map_err(|e| CoreError::Data(e.to_string()))?;
    remove_db_files(src)
}

/// Legt die Datenbank `db` samt Begleitdateien vor dem Ersetzen unter
/// `<name>-zurückgelegt-<Unixzeit>-vor-<grund>.db` daneben, statt sie zu überschreiben
/// (Datenbankprüfung 19.12.2026, K1: Wer versehentlich die falsche Sicherung wählt, käme sonst
/// nicht mehr an den bisherigen Stand). Der Name folgt den anderen zur Seite gelegten
/// Datenbanken; iPad und PC löschen sie nach 30 Tagen und bei „Alles löschen“ mit. Die Datei
/// wird nur umbenannt, nicht geöffnet: Das geht auch, wenn sie nicht lesbar ist. Gelingt ein
/// Schritt nicht, wird alles zurückbenannt und nichts ersetzt. Gibt es keine Datenbank, ist die
/// Rückgabe `None`.
pub(crate) fn set_aside_before(db: &Path, reason: &str) -> Result<Option<PathBuf>, CoreError> {
    if !db.exists() {
        return Ok(None);
    }
    let dir = db.parent().unwrap_or_else(|| Path::new("."));
    let stem = db.file_stem().and_then(|s| s.to_str()).unwrap_or("nokus");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Zwei Vorgänge in derselben Sekunde dürfen sich nicht überschreiben
    let mut aside = dir.join(format!("{stem}-zurückgelegt-{stamp}-vor-{reason}.db"));
    let mut n = 2;
    while aside.exists() {
        aside = dir.join(format!("{stem}-zurückgelegt-{stamp}-vor-{reason}-{n}.db"));
        n += 1;
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let from = PathBuf::from(format!("{}{suffix}", db.display()));
        if !from.exists() {
            continue;
        }
        let to = PathBuf::from(format!("{}{suffix}", aside.display()));
        if let Err(e) = std::fs::rename(&from, &to) {
            for (f, t) in moved.iter().rev() {
                let _ = std::fs::rename(t, f);
            }
            return Err(CoreError::Data(format!(
                "Der bisherige Stand konnte nicht zur Seite gelegt werden ({e}). NoKuS ersetzt deshalb nichts."
            )));
        }
        moved.push((from, to));
    }
    Ok(Some(aside))
}

/// Leert in der angehängten Sicherung `backup` alles, was nur zu diesem Gerät gehört.
const DROP_DEVICE_STATE: &str = "PRAGMA backup.secure_delete = ON;
     DELETE FROM backup.sync_pairing; DELETE FROM backup.sync_pairing_pending;
     DELETE FROM backup.sync_peer; DELETE FROM backup.sync_conflict;";

impl Store {
    /// Schreibt eine mit `password` verschlüsselte Kopie der Datenbank nach `path`.
    pub fn export_backup(&self, path: &Path, password: &str) -> Result<(), CoreError> {
        self.refuse_in_demo("das Sichern")?;
        check_password(password)?;
        // Erst vollständig daneben schreiben, dann umbenennen: Eine vorhandene Sicherung am
        // Zielort bleibt bis zuletzt erhalten (Absturz, Speicher voll)
        let tmp = PathBuf::from(format!("{}.tmp", path.display()));
        remove_db_files(&tmp)?;
        let conn = self.conn();
        conn.execute(
            "ATTACH DATABASE ?1 AS backup KEY ?2",
            params![path_str(&tmp)?, password],
        )?;
        let result = conn
            .query_row("SELECT sqlcipher_export('backup')", [], |_| Ok(()))
            .map_err(CoreError::from)
            .and_then(|()| {
                // Kopplungen und Abgleichstand gehören zu diesem Gerät (dieselben Tabellen, die
                // `restore_backup` leert). Wer Sicherung und Passwort hat, bekäme sonst die
                // Kopplungsschlüssel und könnte Abgleichpakete lesen und fälschen.
                // `secure_delete` überschreibt die freigewordenen Seiten, das Protokoll bleibt im
                // Speicher: Die Schlüssel stehen danach auch nicht mehr in Resten der Datei.
                conn.pragma_update_and_check(
                    Some(rusqlite::DatabaseName::Attached("backup")),
                    "journal_mode",
                    "MEMORY",
                    |r| r.get::<_, String>(0),
                )?;
                conn.execute_batch(DROP_DEVICE_STATE)
                    .map_err(CoreError::from)
            });
        conn.execute_batch("DETACH DATABASE backup;")?;
        if let Err(e) = result {
            let _ = remove_db_files(&tmp);
            return Err(e);
        }
        replace_db(&tmp, path)
    }

    /// Sicherung abgelegt (je Gerät, wird nicht abgeglichen): für „letzte Sicherung am …“.
    pub fn set_last_backup(&self, on: time::Date) -> Result<(), CoreError> {
        self.conn().execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('last_backup', ?1)",
            [on.to_string()],
        )?;
        Ok(())
    }

    /// Tag der letzten abgelegten Sicherung dieses Geräts.
    pub fn last_backup(&self) -> Result<Option<time::Date>, CoreError> {
        let v: Option<String> = self
            .conn()
            .query_row(
                "SELECT value FROM meta WHERE key = 'last_backup'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.and_then(|v| crate::setup::pd(&v).ok()))
    }
}

/// Stellt eine Sicherung wieder her: liest sie mit `password` und schreibt sie, mit dem
/// Geräteschlüssel `key` verschlüsselt, nach `target` (eine vorhandene Datenbank wird ersetzt).
/// Die Gerätekennung wird neu vergeben, damit zwei Geräte nie dieselbe haben.
pub fn restore_backup(
    backup: &Path,
    password: &str,
    target: &Path,
    key: &[u8],
) -> Result<(), CoreError> {
    if key.len() != KEY_LEN {
        return Err(CoreError::InvalidKeyLength {
            expected: KEY_LEN,
            actual: key.len(),
        });
    }
    // Erst die Sicherungsdatei allein in den Ordner der Datenbank kopieren und nur die Kopie
    // öffnen (Prüfung Abhängigkeiten 20.12.2026, M2): Am Ablageort (z. B. Downloads) könnte eine
    // fremde `-wal`-Datei neben der Sicherung liegen, die SQLite beim Öffnen mitliest
    // (CVE-2026-119375), und das Öffnen legte Begleitdateien neben die Sicherung der Lehrkraft.
    // Die Kopie bleibt mit dem Sicherungspasswort verschlüsselt und wird in jedem Fall entfernt.
    let copy = PathBuf::from(format!("{}.restore-src", target.display()));
    remove_db_files(&copy)?;
    if let Err(e) = std::fs::copy(backup, &copy) {
        let _ = remove_db_files(&copy);
        return Err(CoreError::Data(format!(
            "Die Sicherung konnte nicht gelesen werden ({e})."
        )));
    }
    let result = restore_from_copy(&copy, password, target, key);
    let _ = remove_db_files(&copy);
    result
}

/// Der eigentliche Ablauf von [`restore_backup`], auf der privaten Kopie `backup`.
fn restore_from_copy(
    backup: &Path,
    password: &str,
    target: &Path,
    key: &[u8],
) -> Result<(), CoreError> {
    let src = Connection::open(backup)?;
    crate::store::pin_cipher(&src)?;
    src.execute_batch(&format!("PRAGMA key = '{}';", password.replace('\'', "''")))?;
    // Die Trigger der Sicherung rufen nokus_hlc()/nokus_origin() auf; beim Export in die
    // Zieldatenbank müssen die Funktionen vorhanden sein (die Werte werden dabei übernommen).
    crate::syncmeta::register(
        &src,
        "wiederherstellung".into(),
        std::sync::Arc::new(std::sync::Mutex::new(crate::syncmeta::Hlc::default())),
    )?;
    let version: Option<String> = src
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| CoreError::Data("Falsches Passwort oder keine NoKuS-Sicherung.".into()))?;
    let version: u32 = version.and_then(|v| v.parse().ok()).unwrap_or(0);
    if version > SCHEMA_VERSION {
        return Err(CoreError::SchemaTooNew {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    // Nur das Schema übernehmen, das NoKuS für diese Version selbst anlegt. `sqlcipher_export`
    // kopiert alle Tabellen, Indizes, Trigger und Sichten; ein zusätzlicher Trigger aus einer
    // fremden Datei liefe sonst dauerhaft in der Datenbank der Lehrkraft mit (z. B. Noten
    // umschreiben). Verglichen wird vor dem Kopieren, also bevor irgendein Trigger laufen kann.
    if crate::store::schema_objects(&src, "main")? != crate::store::expected_schema(version)? {
        return Err(CoreError::Data(
            "Die Sicherung enthält Bestandteile, die NoKuS nicht angelegt hat, und wird nicht wiederhergestellt."
                .into(),
        ));
    }

    let tmp = PathBuf::from(format!("{}.restore", target.display()));
    remove_db_files(&tmp)?;
    let literal = key_literal(key);
    src.execute(
        "ATTACH DATABASE ?1 AS target KEY ?2",
        params![path_str(&tmp)?, literal.as_str()],
    )?;
    let exported = src
        .query_row("SELECT sqlcipher_export('target')", [], |_| Ok(()))
        .map_err(CoreError::from);
    src.execute_batch("DETACH DATABASE target;")?;
    drop(src);
    exported?;
    as_new_device(&tmp, key)?;
    if let Err(e) = set_aside_before(target, "wiederherstellung") {
        let _ = remove_db_files(&tmp);
        return Err(e);
    }
    replace_db(&tmp, target)
}

/// Macht die geschlossene Datenbank `db` zu einem neuen Gerät, wie nach dem Wiederherstellen
/// einer Sicherung: neue Gerätekennung, keine Kopplungen, Zähler neu, und der übernommene Stand
/// gilt beim nächsten Koppeln als alt. Auch für die Rettung aus einer automatischen Kopie (H3):
/// Deren Zähler liegen hinter dem, was Partner schon bestätigt haben; ohne neues Koppeln gingen
/// neue Änderungen sonst nicht hinüber.
pub(crate) fn as_new_device(db: &Path, key: &[u8]) -> Result<(), CoreError> {
    {
        // Prüfen, dass die Kopie mit dem Geräteschlüssel lesbar ist; Gerätestand zurücksetzen,
        // bevor irgendetwas neu gestempelt wird
        let mut restored = Store::open_with(db, key, false)?;
        reset_device_state(&mut restored)?;
    }
    {
        // Neu öffnen: neue Gerätekennung, unplausible Versionen bekommen eine frische dieses
        // Geräts (Gegenprüfung 14.12.2026, F1)
        let restored = Store::open(db, key)?;
        // Stand der Sicherung merken: Beim Koppeln gilt er als alt, nicht als hier geändert
        // (sonst wiese dieses Gerät die Löschungen des Partners ab, und der Partner bekäme
        // längst Gelöschtes zurück)
        let seq = crate::syncmeta::current_seq(restored.conn())?;
        let hlc = crate::syncmeta::max_hlc(restored.conn())?.unwrap_or_default();
        restored.conn().execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('restored_seq', ?1), ('restored_hlc', ?2)",
            params![seq.to_string(), hlc],
        )?;
    }
    Ok(())
}

/// Nach dem Wiederherstellen ist die Datenbank ein neues Gerät: Gerätekennung, Kopplungen,
/// Abgleichstand und Paketstempel gehören zum alten. Änderungsnummern und Zähler beginnen neu
/// bei 1 (wie Migration 23): Ohne Partner hängt nichts an ihnen, und eine präparierte Sicherung
/// mit einem Zähler nahe am Höchstwert legte sonst jede spätere Änderung lahm (Gegenprüfung
/// 14.12.2026, F6).
fn reset_device_state(store: &mut Store) -> Result<(), CoreError> {
    let tx = store.conn_mut().transaction()?;
    tx.execute_batch(
        "DELETE FROM meta WHERE key IN ('device_id', 'last_issued', 'restored_seq', 'restored_hlc');
         DELETE FROM sync_pairing; DELETE FROM sync_pairing_pending;
         DELETE FROM sync_peer; DELETE FROM sync_conflict;",
    )?;
    // `lseq` ändern löst keinen Trigger aus (sie greifen nur bei unveränderter Nummer); Zeilen,
    // die schon 1 haben, bleiben unberührt, sonst bekämen sie eine neue Version
    for (t, _) in crate::syncmeta::SYNC_TABLES {
        tx.execute(&format!("UPDATE {t} SET lseq = 1 WHERE lseq IS NOT 1"), [])?;
    }
    tx.execute_batch(
        "UPDATE tombstone SET lseq = 1 WHERE lseq IS NOT 1;
         DELETE FROM sync_counter; INSERT INTO sync_counter(id, n) VALUES (1, 1);",
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn fehlende_sicherung_wird_nicht_angelegt() {
        // Fuzzing 20.12.2026: Früher öffnete die Wiederherstellung die Sicherung direkt, und
        // SQLite legte für einen falschen Pfad eine leere Datei an. Jetzt: Fehler, nichts angelegt.
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gibt-es-nicht.nokus");
        let target = dir.path().join("ziel.db");
        assert!(restore_backup(&missing, "Ein langes Passwort", &target, &[2; 32]).is_err());
        assert!(!missing.exists());
        assert!(!target.exists());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn sichern_und_wiederherstellen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("a.db");
        let mut s = Store::open(&db, &[1; 32]).unwrap();
        s.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NRW",
        )
        .unwrap();
        let device = s.device_id().unwrap();

        let file = dir.path().join("sicherung.nokus-backup");
        assert!(s.export_backup(&file, "kurz").is_err());
        // Lang genug, aber nur Wiederholung oder Ziffernfolge (Gerätetest 14.12.2026)
        assert!(s.export_backup(&file, "aaaaaaaaaaaaaaaa").is_err());
        assert!(s.export_backup(&file, "12345678").is_err());
        // L7: würde als Rohschlüssel gelesen
        assert!(s.export_backup(&file, "x'Ab1Cd2Ef3Gh4'").is_err());
        assert!(s.export_backup(&file, "X'Ab1Cd2Ef3Gh4'").is_err());
        assert!(s.export_backup(&file, "Elf Zeichen").is_err());
        s.export_backup(&file, "Ein langes Passwort").unwrap();
        // Die Sicherung ist mit dem Geräteschlüssel nicht lesbar
        assert!(Store::open(&file, &[1; 32]).is_err());

        // Falsches Passwort
        let target = dir.path().join("b.db");
        assert!(restore_backup(&file, "falsches Passwort", &target, &[2; 32]).is_err());

        // Auf einem „anderen Gerät“ mit anderem Schlüssel wiederherstellen
        restore_backup(&file, "Ein langes Passwort", &target, &[2; 32]).unwrap();
        let r = Store::open(&target, &[2; 32]).unwrap();
        assert_eq!(r.school_years().unwrap().len(), 1);
        assert_ne!(r.device_id().unwrap(), device);
        assert!(Store::open(&target, &[1; 32]).is_err());

        // Vorhandene Datenbank wird ersetzt
        drop(r);
        restore_backup(&file, "Ein langes Passwort", &target, &[2; 32]).unwrap();
        assert_eq!(
            Store::open(&target, &[2; 32])
                .unwrap()
                .school_years()
                .unwrap()
                .len(),
            1
        );
    }

    /// M2 (Prüfung Abhängigkeiten 20.12.2026): Geöffnet wird nur eine private Kopie. Eine fremde
    /// `-wal`-Datei neben der Sicherung bleibt unberührt, am Ablageort entsteht nichts, und die
    /// Kopie ist danach weg, auch bei falschem Passwort.
    #[test]
    fn wiederherstellen_oeffnet_nur_eine_kopie() {
        let dir = tempfile::tempdir().unwrap();
        let ablage = dir.path().join("Downloads");
        let geraet = dir.path().join("App");
        std::fs::create_dir_all(&ablage).unwrap();
        std::fs::create_dir_all(&geraet).unwrap();
        let file = ablage.join("sicherung.nokus-backup");
        {
            let mut s = Store::open(&geraet.join("alt.db"), &[1; 32]).unwrap();
            s.create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
            s.export_backup(&file, "Ein langes Passwort").unwrap();
        }
        let fremd = b"kein echtes Protokoll, aber eine fremde Datei";
        let wal = ablage.join("sicherung.nokus-backup-wal");
        std::fs::write(&wal, fremd).unwrap();
        let vorher = std::fs::read(&file).unwrap();
        let target = geraet.join("nokus.db");

        assert!(restore_backup(&file, "falsches Passwort", &target, &[2; 32]).is_err());
        restore_backup(&file, "Ein langes Passwort", &target, &[2; 32]).unwrap();

        let mut namen: Vec<String> = std::fs::read_dir(&ablage)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        namen.sort();
        assert_eq!(
            namen,
            ["sicherung.nokus-backup", "sicherung.nokus-backup-wal"]
        );
        assert_eq!(std::fs::read(&wal).unwrap(), fremd);
        assert_eq!(std::fs::read(&file).unwrap(), vorher);
        assert!(!geraet.join("nokus.db.restore-src").exists());
        assert!(!geraet.join("nokus.db.restore-src-wal").exists());
        assert_eq!(
            Store::open(&target, &[2; 32])
                .unwrap()
                .school_years()
                .unwrap()
                .len(),
            1
        );
    }

    /// K1 (Datenbankprüfung 19.12.2026): Wiederherstellen ersetzt den bisherigen Stand nicht
    /// spurlos, er liegt lesbar daneben und wird vom 30-Tage-Aufräumen erfasst.
    #[test]
    fn wiederherstellen_legt_bisherigen_stand_zur_seite() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("nokus.db");
        let file = dir.path().join("sicherung.nokus-backup");
        {
            let mut s = Store::open(&db, &[3; 32]).unwrap();
            s.create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
            s.export_backup(&file, "Ein langes Passwort").unwrap();
            // Danach weitergearbeitet: Dieser Stand fehlt in der Sicherung
            s.create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "NRW",
            )
            .unwrap();
        }
        restore_backup(&file, "Ein langes Passwort", &db, &[3; 32]).unwrap();
        assert_eq!(
            Store::open(&db, &[3; 32])
                .unwrap()
                .school_years()
                .unwrap()
                .len(),
            1
        );
        let aside: Vec<PathBuf> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().unwrap().to_string_lossy().to_string();
                n.starts_with("nokus-zurückgelegt-") && n.ends_with("-vor-wiederherstellung.db")
            })
            .collect();
        assert_eq!(aside.len(), 1, "genau eine Kopie des bisherigen Stands");
        let old = Store::open(&aside[0], &[3; 32]).unwrap();
        assert_eq!(old.school_years().unwrap().len(), 2);
        drop(old);

        // Ein zweites Wiederherstellen in derselben Sekunde überschreibt die erste Kopie nicht
        restore_backup(&file, "Ein langes Passwort", &db, &[3; 32]).unwrap();
        let n = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("nokus-zurückgelegt-")
                    && n.contains("-vor-wiederherstellung")
                    && n.ends_with(".db")
            })
            .count();
        assert_eq!(n, 2);
    }

    #[test]
    fn ohne_datenbank_wird_nichts_zur_seite_gelegt() {
        let dir = tempfile::tempdir().unwrap();
        assert!(set_aside_before(&dir.path().join("fehlt.db"), "test")
            .unwrap()
            .is_none());
    }

    fn open_backup(file: &Path, password: &str) -> Connection {
        let c = Connection::open(file).unwrap();
        c.execute_batch(&format!("PRAGMA key = '{password}';"))
            .unwrap();
        c
    }

    fn store_with_year(path: &Path) -> Store {
        let mut s = Store::open(path, &[1; 32]).unwrap();
        s.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NRW",
        )
        .unwrap();
        s
    }

    /// Kopplungsschlüssel und Abgleichstand bleiben auf dem Gerät und stehen nicht in der Sicherung.
    #[test]
    fn sicherung_enthaelt_keine_kopplung() {
        let dir = tempfile::tempdir().unwrap();
        let s = store_with_year(&dir.path().join("a.db"));
        s.conn()
            .execute_batch(
                "INSERT INTO sync_pairing(peer, label, key, created)
                  VALUES ('p1', 'PC', x'0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20', '2026-12-01');
                 INSERT INTO sync_pairing_pending(id, secret, pair_secret, label, created)
                  VALUES (1, x'aa', x'bb', 'iPad', '2026-12-01');
                 INSERT INTO sync_peer(device) VALUES ('p1');
                 INSERT INTO sync_conflict(kind, tbl, pk, created) VALUES ('k', 'score', '[]', '2026-12-01');",
            )
            .unwrap();
        let file = dir.path().join("sicherung.nokus-backup");
        s.export_backup(&file, "Ein langes Passwort").unwrap();

        let b = open_backup(&file, "Ein langes Passwort");
        for t in [
            "sync_pairing",
            "sync_pairing_pending",
            "sync_peer",
            "sync_conflict",
        ] {
            let n: i64 = b
                .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{t} steht in der Sicherung");
        }
        let years: i64 = b
            .query_row("SELECT count(*) FROM school_year", [], |r| r.get(0))
            .unwrap();
        assert_eq!(years, 1);
        // Das Gerät selbst bleibt gekoppelt
        let n: i64 = s
            .conn()
            .query_row("SELECT count(*) FROM sync_pairing", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    /// Eine Sicherung mit zusätzlichem Trigger, zusätzlicher Sicht oder Tabelle wird abgelehnt,
    /// und die vorhandene Datenbank bleibt unverändert.
    #[test]
    fn fremdes_schema_wird_abgelehnt() {
        let dir = tempfile::tempdir().unwrap();
        let s = store_with_year(&dir.path().join("a.db"));
        let target = dir.path().join("b.db");
        drop(Store::open(&target, &[2; 32]).unwrap());
        let before = std::fs::read(&target).unwrap();

        for (i, extra) in [
            "CREATE TRIGGER evil AFTER INSERT ON score BEGIN DELETE FROM score; END;",
            "CREATE TRIGGER sync_meta_del AFTER DELETE ON meta BEGIN
                INSERT INTO meta(key, value) VALUES ('device_id', 'alt'); END;",
            "CREATE VIEW v AS SELECT * FROM person;",
            "CREATE TABLE extra (x TEXT);",
            "CREATE INDEX extra_idx ON person(last_name);",
        ]
        .iter()
        .enumerate()
        {
            let file = dir.path().join(format!("s{i}.nokus-backup"));
            s.export_backup(&file, "Ein langes Passwort").unwrap();
            open_backup(&file, "Ein langes Passwort")
                .execute_batch(extra)
                .unwrap();
            let r = restore_backup(&file, "Ein langes Passwort", &target, &[2; 32]);
            assert!(
                matches!(r, Err(CoreError::Data(_))),
                "nicht abgelehnt: {extra}"
            );
            assert_eq!(std::fs::read(&target).unwrap(), before);
        }

        // Unveränderte Sicherung geht weiter
        let file = dir.path().join("ok.nokus-backup");
        s.export_backup(&file, "Ein langes Passwort").unwrap();
        restore_backup(&file, "Ein langes Passwort", &target, &[2; 32]).unwrap();
    }

    fn one_i64(s: &Store, sql: &str) -> i64 {
        s.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// Gegenprüfung 14.12.2026 (F6, F1): Eine präparierte Sicherung mit Zähler am Höchstwert,
    /// riesigen Änderungsnummern, Paketstempel und unplausiblen Versionen legt das Gerät nach dem
    /// Wiederherstellen nicht lahm.
    #[test]
    fn praeparierte_sicherung_mit_zaehler_am_hoechstwert() {
        let dir = tempfile::tempdir().unwrap();
        let s = store_with_year(&dir.path().join("a.db"));
        let file = dir.path().join("s.nokus-backup");
        s.export_backup(&file, "Ein langes Passwort").unwrap();
        {
            let b = open_backup(&file, "Ein langes Passwort");
            crate::syncmeta::register(
                &b,
                "x".into(),
                std::sync::Arc::new(std::sync::Mutex::new(crate::syncmeta::Hlc::default())),
            )
            .unwrap();
            b.execute_batch(&format!(
                "UPDATE sync_counter SET n = {max};
                 UPDATE school_year SET lseq = {max}, hlc = '9999999999999-9999-x';
                 INSERT INTO meta(key, value) VALUES ('last_issued', '9999999999999-9999-x');
                 INSERT INTO meta(key, value) VALUES ('restored_seq', '{max}');",
                max = i64::MAX
            ))
            .unwrap();
        }
        let target = dir.path().join("b.db");
        restore_backup(&file, "Ein langes Passwort", &target, &[2; 32]).unwrap();
        let mut r = Store::open(&target, &[2; 32]).unwrap();
        let n = one_i64(&r, "SELECT n FROM sync_counter");
        assert!(n < 1000, "Zähler {n}");
        assert!(one_i64(&r, "SELECT max(lseq) FROM school_year") <= n);
        let h: String = r
            .conn()
            .query_row("SELECT hlc FROM school_year", [], |x| x.get(0))
            .unwrap();
        assert!(crate::syncmeta::plausible_hlc(&h), "{h}");
        let issued: Option<String> = r
            .conn()
            .query_row(
                "SELECT value FROM meta WHERE key = 'last_issued'",
                [],
                |x| x.get(0),
            )
            .optional()
            .unwrap();
        assert!(issued.is_none());
        let restored_seq: String = r
            .conn()
            .query_row(
                "SELECT value FROM meta WHERE key = 'restored_seq'",
                [],
                |x| x.get(0),
            )
            .unwrap();
        assert_eq!(restored_seq, n.to_string());
        // Weiterarbeiten geht
        r.create_school_year(
            "2027/28",
            date!(2027 - 08 - 01),
            date!(2028 - 07 - 31),
            "NRW",
        )
        .unwrap();
        assert!(one_i64(&r, "SELECT n FROM sync_counter") > n);
    }

    /// Schema-Lücke (Gegenprüfung 14.12.2026): echte Sicherung aus `testdata/` wiederherstellen.
    #[test]
    fn testdaten_sicherung_laesst_sich_wiederherstellen() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/NoKuS-Testdaten (erfunden).nokus-backup");
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("b.db");
        restore_backup(&file, "NoKuS-Probe", &target, &[2; 32]).unwrap();
        let r = Store::open(&target, &[2; 32]).unwrap();
        assert!(!r.school_years().unwrap().is_empty());
        assert!(one_i64(&r, "SELECT count(*) FROM person") > 0);
        assert!(one_i64(&r, "SELECT n FROM sync_counter") >= 1);
    }

    /// Sicherungen aus älteren Schema-Fassungen (hier mit denselben Migrationen bis dahin
    /// gebaut) lassen sich wiederherstellen und werden auf den jetzigen Stand gebracht.
    #[test]
    fn sicherung_aelterer_fassung_wird_hochgezogen() {
        for version in [16u32, 22, 26] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("alt.nokus-backup");
            {
                let mut c = open_backup(&file, "Ein langes Passwort");
                c.execute_batch(crate::store::META_SQL).unwrap();
                crate::syncmeta::register(
                    &c,
                    "alt".into(),
                    std::sync::Arc::new(std::sync::Mutex::new(crate::syncmeta::Hlc::default())),
                )
                .unwrap();
                crate::store::run_migrations(&mut c, 0, version).unwrap();
                c.execute_batch(
                    "INSERT INTO app_setting(key, value) VALUES ('probe', 'alt');
                     INSERT INTO meta(key, value) VALUES ('device_id', 'altes-geraet');",
                )
                .unwrap();
            }
            let target = dir.path().join("b.db");
            restore_backup(&file, "Ein langes Passwort", &target, &[2; 32])
                .unwrap_or_else(|e| panic!("Fassung {version}: {e}"));
            let r = Store::open(&target, &[2; 32]).unwrap();
            let v: String = r
                .conn()
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |x| x.get(0),
                )
                .unwrap();
            assert_eq!(v, SCHEMA_VERSION.to_string(), "Fassung {version}");
            let probe: String = r
                .conn()
                .query_row(
                    "SELECT value FROM app_setting WHERE key = 'probe'",
                    [],
                    |x| x.get(0),
                )
                .unwrap();
            assert_eq!(probe, "alt");
            assert_ne!(r.device_id().unwrap(), "altes-geraet");
        }
    }
}
