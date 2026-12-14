//! Sicherung als eine Datei (v0.1 Umfang, „Sicherung“): eine Kopie der Datenbank, verschlüsselt
//! mit einem Passwort der Lehrkraft statt mit dem Geräteschlüssel. So lässt sie sich auf einem
//! anderen Gerät wiederherstellen; ohne das Passwort ist sie unlesbar (SQLCipher, PBKDF2).

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::store::{to_hex, Store, KEY_LEN, SCHEMA_VERSION};
use crate::CoreError;

/// Mindestlänge des Sicherungspassworts.
pub const MIN_PASSWORD_LEN: usize = 8;

pub(crate) fn check_password(password: &str) -> Result<(), CoreError> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(CoreError::Data(format!(
            "Das Passwort braucht mindestens {MIN_PASSWORD_LEN} Zeichen."
        )));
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
    let src = Connection::open(backup)?;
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
    src.execute(
        "ATTACH DATABASE ?1 AS target KEY ?2",
        params![path_str(&tmp)?, format!("x'{}'", to_hex(key))],
    )?;
    let exported = src
        .query_row("SELECT sqlcipher_export('target')", [], |_| Ok(()))
        .map_err(CoreError::from);
    src.execute_batch("DETACH DATABASE target;")?;
    drop(src);
    exported?;

    {
        // Prüfen, dass die Kopie mit dem Geräteschlüssel lesbar ist, und neue Gerätekennung
        let restored = Store::open(&tmp, key)?;
        restored
            .conn()
            .execute("DELETE FROM meta WHERE key = 'device_id'", [])?;
        // Neues Gerät: Kopplungen und Abgleichstand gehören zum alten und gelten nicht mehr
        restored.conn().execute_batch(
            "DELETE FROM sync_pairing; DELETE FROM sync_pairing_pending;
             DELETE FROM sync_peer; DELETE FROM sync_conflict;",
        )?;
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
    replace_db(&tmp, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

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
}
