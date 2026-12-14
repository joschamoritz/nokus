//! Updates dürfen keine Daten verlieren (Entscheidung 14.12.2026).
//!
//! Für jede ausgelieferte Schemafassung liegt in `testdata/schema/` eine Datenbank mit dem
//! erfundenen Beispiel-Datensatz. Der Test hebt jede auf den aktuellen Stand und prüft, dass in
//! keiner Tabelle Zeilen fehlen und vorher eine Kopie angelegt wurde.
//!
//! **Neue Migration?** Vor dem Anhängen an `MIGRATIONS` die Testdatenbank der bisherigen
//! Fassung schreiben (falls sie fehlt):
//! `cargo test -p nokus-core --lib -- --ignored testdatenbank_schreiben`
//! Danach meldet `aktuelle_fassung_hat_testdatenbank`, dass auch für die neue eine fehlt.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use time::macros::date;

use crate::store::{to_hex, Store, SCHEMA_VERSION};

/// Fester Schlüssel der Testdatenbanken (nur erfundene Daten).
const KEY: [u8; 32] = [7; 32];

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/schema")
}

fn file(version: u32) -> PathBuf {
    dir().join(format!("schema-{version:02} (erfunden).db"))
}

/// Alle Testdatenbanken mit ihrer Fassung.
fn fixtures() -> Vec<(u32, PathBuf)> {
    let mut out: Vec<(u32, PathBuf)> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let v: u32 = name.strip_prefix("schema-")?.get(..2)?.parse().ok()?;
            Some((v, e.path()))
        })
        .collect();
    out.sort();
    out
}

fn raw(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.execute_batch(&format!("PRAGMA key = \"x'{}'\";", to_hex(&KEY)))
        .unwrap();
    c
}

fn version(c: &Connection) -> u32 {
    c.query_row(
        "SELECT value FROM meta WHERE key = 'schema_version'",
        [],
        |r| r.get::<_, String>(0),
    )
    .unwrap()
    .parse()
    .unwrap()
}

/// Zeilen je Tabelle.
fn counts(c: &Connection) -> BTreeMap<String, i64> {
    let names: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|t| {
            let n: i64 = c
                .query_row(&format!("SELECT count(*) FROM \"{t}\""), [], |r| r.get(0))
                .unwrap();
            (t, n)
        })
        .collect()
}

/// Testdatenbank der aktuellen Fassung schreiben (Beispiel-Datensatz, festes Datum).
#[test]
#[ignore]
fn testdatenbank_schreiben() {
    std::fs::create_dir_all(dir()).unwrap();
    let target = file(SCHEMA_VERSION);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("t.db");
    {
        let mut s = Store::open(&db, &KEY).unwrap();
        crate::demo::build_unmarked(&mut s, date!(2026 - 12 - 01)).unwrap();
        s.conn()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE;")
            .unwrap();
    }
    std::fs::copy(&db, &target).unwrap();
    println!("geschrieben: {}", target.display());
}

#[test]
fn aktuelle_fassung_hat_testdatenbank() {
    assert!(
        file(SCHEMA_VERSION).exists(),
        "Für Schemafassung {SCHEMA_VERSION} fehlt die Testdatenbank. Schreiben mit \
         `cargo test -p nokus-core --lib -- --ignored testdatenbank_schreiben` (siehe upgrade.rs)."
    );
}

#[test]
fn jede_fassung_wird_ohne_verlust_gehoben() {
    let all = fixtures();
    assert!(
        !all.is_empty(),
        "keine Testdatenbanken in {}",
        dir().display()
    );
    for (v, path) in all {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("nokus.db");
        std::fs::copy(&path, &db).unwrap();
        let before = {
            let c = raw(&db);
            assert_eq!(version(&c), v, "{}", path.display());
            counts(&c)
        };
        assert!(
            before.values().sum::<i64>() > 100,
            "Fassung {v}: zu wenig Daten"
        );

        drop(Store::open(&db, &KEY).unwrap_or_else(|e| panic!("Fassung {v}: {e}")));

        let c = raw(&db);
        assert_eq!(version(&c), SCHEMA_VERSION);
        let after = counts(&c);
        for (table, n) in &before {
            let m = after.get(table).copied().unwrap_or(0);
            assert!(
                m >= *n,
                "Fassung {v}: Tabelle {table} hatte {n} Zeilen, jetzt {m}"
            );
        }

        // Ältere Fassung: Kopie von vorher liegt daneben, lesbar, unverändert
        let copies: Vec<PathBuf> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().contains("-vor-update-"))
            })
            .collect();
        if v < SCHEMA_VERSION {
            assert_eq!(copies.len(), 1, "Fassung {v}: keine Kopie vor dem Update");
            let c = raw(&copies[0]);
            assert_eq!(version(&c), v);
            assert_eq!(counts(&c), before);
            assert!(copies[0]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("nokus-zurückgelegt-"));
        } else {
            assert!(copies.is_empty(), "ohne Update keine Kopie");
        }
    }
}

/// Unabhängig von den Testdatenbanken: Eine ältere Fassung bekommt vor dem Heben eine Kopie,
/// die sich mit demselben Schlüssel öffnen lässt und noch die alte Fassung hat.
#[test]
fn kopie_vor_dem_update() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("nokus.db");
    {
        let mut c = raw(&db);
        c.execute_batch(crate::store::META_SQL).unwrap();
        crate::syncmeta::register(
            &c,
            "geraet".into(),
            std::sync::Arc::new(std::sync::Mutex::new(crate::syncmeta::Hlc::default())),
        )
        .unwrap();
        crate::store::run_migrations(&mut c, 0, SCHEMA_VERSION - 1).unwrap();
    }
    drop(Store::open(&db, &KEY).unwrap());
    let copy = std::fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().contains("-vor-update-"))
        .expect("Kopie angelegt");
    assert_eq!(version(&raw(&copy)), SCHEMA_VERSION - 1);
    assert_eq!(version(&raw(&db)), SCHEMA_VERSION);
    // Zweites Öffnen: nichts mehr zu heben, keine weitere Kopie
    drop(Store::open(&db, &KEY).unwrap());
    let n = std::fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("-vor-update-"))
        .count();
    assert_eq!(n, 1);
}
