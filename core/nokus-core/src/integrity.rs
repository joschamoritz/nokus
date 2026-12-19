//! Beschädigte Datenbank erkennen und retten (Datenbankprüfung 19.12.2026, H3).
//!
//! - **Prüfung:** einmal am Tag beim ersten Öffnen `PRAGMA quick_check`. Findet sie etwas, gibt
//!   es [`CoreError::Damaged`]; die Apps arbeiten dann nicht auf der Datei weiter, sondern zeigen
//!   den Startbildschirm mit Rettungswegen.
//! - **Wochenkopie:** nach einer bestandenen Prüfung, wenn die jüngste Kopie eine Woche alt ist,
//!   eine Kopie mit demselben Geräteschlüssel neben die Datenbank
//!   (`<name>-zurückgelegt-<Unixzeit>-wochenkopie.db`). Die letzten drei bleiben liegen. Der
//!   Name folgt den anderen zur Seite gelegten Ständen: iPad und PC löschen sie nach 30 Tagen
//!   und bei „Alles löschen“ mit. Gelöschte Daten stehen so höchstens drei Wochen in Kopien.
//! - **Rettung:** [`restore_latest_copy`] übernimmt die jüngste lesbare Kopie. Der bisherige
//!   Stand wird zur Seite gelegt, nicht gelöscht. Danach ist das Gerät neu wie nach einer
//!   Sicherung: Kopplungen müssen neu eingerichtet werden, der Partner liefert dabei alles
//!   nach, was nach der Kopie entstanden ist.

use std::path::{Path, PathBuf};

use rusqlite::params;

use crate::backup::{as_new_device, path_str, remove_db_files, replace_db, set_aside_before};
use crate::error::CoreError;
use crate::store::Store;

/// Kennung der automatischen Kopien im Dateinamen.
const COPY_TAG: &str = "wochenkopie";
/// So viele Wochenkopien bleiben liegen.
pub const COPIES_KEPT: usize = 3;
/// Abstand zwischen zwei Kopien in Sekunden.
const COPY_INTERVAL: u64 = 7 * 86_400;

/// Ergebnis der täglichen Pflege.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DailyCheck {
    /// Heute wurde geprüft (beim zweiten Öffnen am selben Tag nicht mehr).
    pub checked: bool,
    /// Eine neue Wochenkopie wurde angelegt.
    pub copied: bool,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Prüft die geöffnete Datenbank vollständig auf beschädigte Seiten. Leere Liste: in Ordnung.
/// Meldungen von SQLite nennen nur Seiten und Indizes, keine Inhalte.
fn quick_check(conn: &rusqlite::Connection) -> Result<Vec<String>, CoreError> {
    let res = (|| {
        let mut st = conn.prepare("PRAGMA quick_check")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()
    })();
    match res {
        Ok(lines) => Ok(lines.into_iter().filter(|l| l != "ok").collect()),
        // Kein Befund über die Datei, später noch einmal prüfen: belegt (zweimal geöffnet), oder
        // die Datei ist gerade nicht lesbar (iPad gesperrt, Dateischutz; Speicher voll; kein
        // Zugriff). Sonst hielte ein gesperrtes Gerät die Datei für beschädigt und böte an, eine
        // ältere Kopie zu übernehmen (Datenbankprüfung 19.12.2026, M9).
        Err(rusqlite::Error::SqliteFailure(f, msg)) if not_a_finding(f.code) => {
            Err(rusqlite::Error::SqliteFailure(f, msg).into())
        }
        // Bricht die Prüfung selbst ab, ist die Datei beschädigt: nicht nur bei „malformed“,
        // auch mit „SQL logic error“, wenn eine Seite des Schemas betroffen ist (im Test gefunden)
        Err(rusqlite::Error::SqliteFailure(f, msg)) => {
            Ok(vec![msg.unwrap_or_else(|| {
                format!("Prüfung abgebrochen, Code {}", f.extended_code)
            })])
        }
        Err(e) => Err(e.into()),
    }
}

/// Fehler, die nichts über den Zustand der Datei sagen.
fn not_a_finding(code: rusqlite::ErrorCode) -> bool {
    use rusqlite::ErrorCode as C;
    matches!(
        code,
        C::DatabaseBusy
            | C::DatabaseLocked
            | C::SystemIoFailure
            | C::CannotOpen
            | C::PermissionDenied
            | C::DiskFull
            | C::OutOfMemory
            | C::OperationInterrupted
    )
}

fn damaged(problems: &[String]) -> CoreError {
    let mut detail: Vec<&str> = problems.iter().take(3).map(String::as_str).collect();
    if problems.len() > 3 {
        detail.push("…");
    }
    CoreError::Damaged {
        detail: detail.join("; "),
    }
}

/// Wochenkopien neben `db`, die jüngste zuerst: (Unixzeit, Pfad).
pub fn auto_copies(db: &Path) -> Vec<(u64, PathBuf)> {
    let dir = db.parent().unwrap_or_else(|| Path::new("."));
    let stem = db.file_stem().and_then(|s| s.to_str()).unwrap_or("nokus");
    let prefix = format!("{stem}-zurückgelegt-");
    let suffix = format!("-{COPY_TAG}.db");
    let mut found: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let stamp = name.strip_prefix(&prefix)?.strip_suffix(&suffix)?;
            Some((stamp.parse().ok()?, e.path()))
        })
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse(c.0));
    found
}

/// Zeitpunkt (Unixzeit) der jüngsten Wochenkopie neben `db`, falls es eine gibt.
pub fn latest_copy(db: &Path) -> Option<u64> {
    auto_copies(db).first().map(|c| c.0)
}

impl Store {
    /// Tägliche Pflege beim Öffnen: prüfen und, wenn fällig, eine Wochenkopie anlegen. Im
    /// Beispiel und ohne Datei (im Speicher) geschieht nichts.
    pub fn daily_check(&self) -> Result<DailyCheck, CoreError> {
        self.daily_check_at(now_secs())
    }

    pub(crate) fn daily_check_at(&self, now: u64) -> Result<DailyCheck, CoreError> {
        let mut rep = DailyCheck::default();
        if self.is_demo()? {
            return Ok(rep);
        }
        let Some(db) = self
            .conn()
            .path()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
        else {
            return Ok(rep);
        };
        let day = (now / 86_400).to_string();
        let last: Option<String> = self
            .conn()
            .query_row("SELECT value FROM meta WHERE key = 'last_check'", [], |r| {
                r.get(0)
            })
            .ok();
        if last.as_deref() == Some(day.as_str()) {
            return Ok(rep);
        }
        let problems = quick_check(self.conn())?;
        if !problems.is_empty() {
            return Err(damaged(&problems));
        }
        rep.checked = true;
        self.conn().execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('last_check', ?1)",
            params![day],
        )?;
        // Nur von einer geprüften Datei kopieren
        let due = latest_copy(&db).is_none_or(|t| now.saturating_sub(t) >= COPY_INTERVAL);
        if due {
            self.write_copy(&db, now)?;
            rep.copied = true;
            for (_, old) in auto_copies(&db).into_iter().skip(COPIES_KEPT) {
                remove_db_files(&old)?;
            }
        }
        Ok(rep)
    }

    /// Schreibt die Wochenkopie: erst daneben, dann umbenannt. `ATTACH` ohne `KEY` übernimmt
    /// bei SQLCipher den Schlüssel der geöffneten Datenbank, die Kopie ist also genauso
    /// verschlüsselt.
    fn write_copy(&self, db: &Path, now: u64) -> Result<(), CoreError> {
        let dir = db.parent().unwrap_or_else(|| Path::new("."));
        let stem = db.file_stem().and_then(|s| s.to_str()).unwrap_or("nokus");
        let target = dir.join(format!("{stem}-zurückgelegt-{now}-{COPY_TAG}.db"));
        let tmp = PathBuf::from(format!("{}.tmp", target.display()));
        remove_db_files(&tmp)?;
        let conn = self.conn();
        conn.execute("ATTACH DATABASE ?1 AS autocopy", params![path_str(&tmp)?])?;
        let result = conn
            .query_row("SELECT sqlcipher_export('autocopy')", [], |_| Ok(()))
            .map_err(CoreError::from);
        conn.execute_batch("DETACH DATABASE autocopy;")?;
        if let Err(e) = result {
            let _ = remove_db_files(&tmp);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = remove_db_files(&tmp);
            return Err(CoreError::Data(format!(
                "Die Wochenkopie konnte nicht abgelegt werden ({e})."
            )));
        }
        Ok(())
    }
}

/// Übernimmt die jüngste lesbare Wochenkopie als Datenbank `db` (die App hat sie vorher
/// geschlossen). Eine Kopie gilt als lesbar, wenn sie sich mit `key` öffnen lässt und die
/// Prüfung besteht; sonst kommt die nächstältere dran. Der bisherige Stand wird zur Seite
/// gelegt. Rückgabe: Zeitpunkt (Unixzeit) der übernommenen Kopie.
pub fn restore_latest_copy(db: &Path, key: &[u8]) -> Result<u64, CoreError> {
    let copies = auto_copies(db);
    if copies.is_empty() {
        return Err(CoreError::Data(
            "Auf diesem Gerät liegt keine automatische Kopie.".into(),
        ));
    }
    for (stamp, copy) in copies {
        // An einer Arbeitskopie arbeiten: Die Wochenkopie selbst bleibt, wie sie ist
        let tmp = PathBuf::from(format!("{}.rettung.tmp", db.display()));
        remove_db_files(&tmp)?;
        if std::fs::copy(&copy, &tmp).is_err() {
            continue;
        }
        let readable = (|| -> Result<bool, CoreError> {
            let s = Store::open_with(&tmp, key, false)?;
            Ok(quick_check(s.conn())?.is_empty())
        })()
        .unwrap_or(false);
        if !readable {
            let _ = remove_db_files(&tmp);
            continue;
        }
        if let Err(e) = as_new_device(&tmp, key) {
            let _ = remove_db_files(&tmp);
            return Err(e);
        }
        if let Err(e) = set_aside_before(db, "rettung") {
            let _ = remove_db_files(&tmp);
            return Err(e);
        }
        replace_db(&tmp, db)?;
        return Ok(stamp);
    }
    Err(CoreError::Data(
        "Keine der automatischen Kopien ist lesbar. Übernimm eine Sicherung oder die Daten des gekoppelten Geräts.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    const KEY: [u8; 32] = [5; 32];
    const DAY: u64 = 86_400;
    const T0: u64 = 1_800_000_000;

    /// M9: Gesperrtes iPad (Dateischutz) liefert Ein-/Ausgabefehler; das ist kein Befund.
    /// Beschädigt bleibt, was die Datei selbst betrifft.
    #[test]
    fn lesefehler_sind_kein_befund() {
        use rusqlite::ErrorCode as C;
        for c in [
            C::SystemIoFailure,
            C::CannotOpen,
            C::DatabaseBusy,
            C::PermissionDenied,
        ] {
            assert!(not_a_finding(c), "{c:?}");
        }
        for c in [C::DatabaseCorrupt, C::NotADatabase, C::Unknown] {
            assert!(!not_a_finding(c), "{c:?}");
        }
    }

    fn year(s: &mut Store, label: &str) {
        s.create_school_year(label, date!(2026 - 08 - 01), date!(2027 - 07 - 31), "NRW")
            .unwrap();
    }

    #[test]
    fn prueft_einmal_am_tag_und_kopiert_woechentlich() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("nokus.db");
        let mut s = Store::open(&db, &KEY).unwrap();
        year(&mut s, "2026/27");

        let r = s.daily_check_at(T0).unwrap();
        assert_eq!(
            r,
            DailyCheck {
                checked: true,
                copied: true
            }
        );
        // Zweites Öffnen am selben Tag: nichts
        assert_eq!(s.daily_check_at(T0 + 60).unwrap(), DailyCheck::default());
        // Nächster Tag: prüfen, aber noch keine neue Kopie
        assert_eq!(
            s.daily_check_at(T0 + DAY).unwrap(),
            DailyCheck {
                checked: true,
                copied: false
            }
        );
        assert_eq!(auto_copies(&db).len(), 1);

        // Über fünf Wochen: immer nur die letzten drei
        for w in 1..=5 {
            s.daily_check_at(T0 + w * 7 * DAY).unwrap();
        }
        let copies = auto_copies(&db);
        assert_eq!(copies.len(), COPIES_KEPT);
        assert_eq!(copies[0].0, T0 + 5 * 7 * DAY);

        // Die Kopie ist mit dem Geräteschlüssel verschlüsselt, nicht im Klartext
        let head = std::fs::read(&copies[0].1).unwrap();
        assert!(!head.starts_with(b"SQLite format 3"));
        let c = Store::open(&copies[0].1, &KEY).unwrap();
        assert_eq!(c.school_years().unwrap().len(), 1);
        drop(c);
        assert!(Store::open(&copies[0].1, &[6; 32]).is_err());
    }

    #[test]
    fn beispiel_wird_nicht_kopiert() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("beispiel.db");
        let mut s = Store::open(&db, &KEY).unwrap();
        crate::demo::build(&mut s, date!(2026 - 12 - 19)).unwrap();
        assert_eq!(s.daily_check_at(T0).unwrap(), DailyCheck::default());
        assert!(auto_copies(&db).is_empty());
    }

    /// Beschädigt eine Seite so, dass sich die Datei noch öffnen lässt, die Prüfung aber anschlägt:
    /// genau der Fall, den es vor H3 nicht gab. Welche Seite beim Öffnen nicht gelesen wird, hängt
    /// vom Aufbau der Datei ab, deshalb wird von hinten gesucht. Rückgabe: der Fehler der Prüfung.
    fn corrupt_unnoticed(db: &Path) -> CoreError {
        let original = std::fs::read(db).unwrap();
        let page = 4096;
        let pages = original.len() / page;
        assert!(pages > 4, "Datei zu klein für den Test ({pages} Seiten)");
        for p in (1..pages).rev() {
            let mut bytes = original.clone();
            for b in &mut bytes[p * page + 100..p * page + 300] {
                *b ^= 0xA5;
            }
            std::fs::write(db, &bytes).unwrap();
            if let Ok(s) = Store::open(db, &KEY) {
                if let Err(e) = s.daily_check_at(T0 + DAY) {
                    return e;
                }
            }
            // Nächster Versuch wieder mit der unveränderten Datei
            for suffix in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
            }
        }
        panic!("keine Seite gefunden, deren Beschädigung erst die Prüfung bemerkt");
    }

    #[test]
    fn beschaedigte_datei_wird_erkannt_und_aus_der_kopie_gerettet() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("nokus.db");
        {
            let mut s = Store::open(&db, &KEY).unwrap();
            for i in 0..40 {
                year(
                    &mut s,
                    &format!("Jahr {i:02} mit etwas längerem Namen, damit Seiten entstehen"),
                );
            }
            s.daily_check_at(T0).unwrap();
            // Nach der Kopie entstanden: geht bei der Rettung verloren
            year(&mut s, "nach der Kopie");
        }
        let e = corrupt_unnoticed(&db);
        assert!(matches!(e, CoreError::Damaged { .. }), "{e}");
        assert!(!e.to_string().contains("aktualisieren"));

        let stamp = restore_latest_copy(&db, &KEY).unwrap();
        assert_eq!(stamp, T0);
        let s = Store::open(&db, &KEY).unwrap();
        assert_eq!(s.school_years().unwrap().len(), 40);
        // Neues Gerät wie nach einer Sicherung: keine Kopplungen, Stand gilt als alt
        let restored: Option<String> = s
            .conn()
            .query_row(
                "SELECT value FROM meta WHERE key = 'restored_seq'",
                [],
                |r| r.get(0),
            )
            .ok();
        assert!(restored.is_some());
        assert!(s.daily_check_at(T0 + 2 * DAY).unwrap().checked);
        drop(s);

        // Der beschädigte Stand liegt daneben, die Wochenkopie ist unverändert noch da
        let aside = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with("-vor-rettung.db"))
            .count();
        assert_eq!(aside, 1);
        assert!(auto_copies(&db).iter().any(|c| c.0 == T0));
    }

    #[test]
    fn unlesbare_kopie_wird_uebersprungen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("nokus.db");
        {
            let mut s = Store::open(&db, &KEY).unwrap();
            year(&mut s, "alt");
            s.daily_check_at(T0).unwrap();
            year(&mut s, "neuer");
            s.daily_check_at(T0 + 7 * DAY).unwrap();
        }
        // Die jüngste Kopie ist kaputt
        let newest = auto_copies(&db)[0].1.clone();
        std::fs::write(&newest, b"kaputt").unwrap();

        assert_eq!(restore_latest_copy(&db, &KEY).unwrap(), T0);
        let s = Store::open(&db, &KEY).unwrap();
        assert_eq!(s.school_years().unwrap().len(), 1);
    }

    #[test]
    fn ohne_kopie_gibt_es_eine_verstaendliche_meldung() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("nokus.db");
        let e = restore_latest_copy(&db, &KEY).unwrap_err();
        assert!(e.to_string().contains("keine automatische Kopie"));
        assert_eq!(latest_copy(&db), None);
    }
}
