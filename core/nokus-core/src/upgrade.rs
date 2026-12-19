//! Updates dürfen keine Daten verlieren (Entscheidung 14.12.2026).
//!
//! Für jede ausgelieferte Schemafassung liegt in `testdata/schema/` eine Datenbank mit dem
//! erfundenen Beispiel-Datensatz. Der Test hebt jede auf den aktuellen Stand und prüft, dass in
//! keiner Tabelle Zeilen fehlen und vorher eine Kopie angelegt wurde.
//!
//! **Neue Migration?** Vor dem Anhängen an `MIGRATIONS` die Testdatenbank der bisherigen
//! Fassung schreiben (falls sie fehlt):
//! `cargo test -p nokus-core --lib -- --ignored testdatenbank_schreiben`
//! Danach meldet `aktuelle_fassung_hat_testdatenbank`, dass auch für die neue eine fehlt, und
//! `migrationen_bleiben_unveraendert` nennt die Prüfsumme, die in `MIGRATION_DIGESTS` gehört.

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

/// Tabellen, die sich beim Öffnen absichtlich ändern: `ops` wird geleert (M4), alte
/// Löschmarken entfernt (M8), `meta` trägt die neue Fassung.
const CHANGES_ON_OPEN: &[&str] = &["ops", "tombstone", "meta"];

/// Inhalt je Tabelle als Menge von Zeilen (mit Anzahl), ohne die Abgleich-Spalten. Zeitpunkte
/// in der Schreibweise seit Format 28, damit das Umschreiben (M6) nicht als Änderung gilt
/// (Datenbankprüfung 19.12.2026, L8: vorher wurden nur Zeilen gezählt).
fn contents(c: &Connection) -> BTreeMap<String, BTreeMap<String, usize>> {
    use rusqlite::types::Value;
    let mut out = BTreeMap::new();
    for t in counts(c).into_keys() {
        if CHANGES_ON_OPEN.contains(&t.as_str()) {
            continue;
        }
        let cols: Vec<String> = c
            .prepare(&format!("SELECT name FROM pragma_table_info('{t}')"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<String>, _>>()
            .unwrap()
            .into_iter()
            .filter(|n| !["hlc", "lseq", "origin"].contains(&n.as_str()))
            .collect();
        let list = cols
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let mut st = c.prepare(&format!("SELECT {list} FROM \"{t}\"")).unwrap();
        let mut rows: BTreeMap<String, usize> = BTreeMap::new();
        let mut q = st.query([]).unwrap();
        while let Some(r) = q.next().unwrap() {
            let line = (0..cols.len())
                .map(|i| match r.get::<_, Value>(i).unwrap() {
                    Value::Text(s) => format!("{}={:?}", cols[i], crate::timestamp::normalize(&s)),
                    v => format!("{}={v:?}", cols[i]),
                })
                .collect::<Vec<_>>()
                .join(" | ");
            *rows.entry(line).or_default() += 1;
        }
        out.insert(t, rows);
    }
    out
}

/// Wie `contents`, aber nur mit den Spalten, die die Tabelle in `old` hatte.
fn contents_with_columns_of(
    c: &Connection,
    tables: &BTreeMap<String, BTreeMap<String, usize>>,
    old: &Connection,
) -> BTreeMap<String, BTreeMap<String, usize>> {
    // Neue Spalten weglassen: im Abbild der alten Datei nur die alten Spalten anlegen
    let tmp = tempfile::tempdir().unwrap();
    let view = Connection::open(tmp.path().join("v.db")).unwrap();
    let mut out = BTreeMap::new();
    for t in tables.keys() {
        let old_cols: Vec<String> = old
            .prepare(&format!("SELECT name FROM pragma_table_info('{t}')"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let list = old_cols
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(", ");
        view.execute_batch(&format!(
            "DROP TABLE IF EXISTS \"{t}\"; CREATE TABLE \"{t}\" ({list});"
        ))
        .unwrap();
        let ph = vec!["?"; old_cols.len()].join(", ");
        let mut st = c.prepare(&format!("SELECT {list} FROM \"{t}\"")).unwrap();
        let mut ins = view
            .prepare(&format!("INSERT INTO \"{t}\" VALUES ({ph})"))
            .unwrap();
        let mut q = st.query([]).unwrap();
        while let Some(r) = q.next().unwrap() {
            let vals: Vec<rusqlite::types::Value> =
                (0..old_cols.len()).map(|i| r.get(i).unwrap()).collect();
            ins.execute(rusqlite::params_from_iter(vals)).unwrap();
        }
        drop(q);
        drop(ins);
        drop(st);
        let one = contents(&view);
        out.insert(t.clone(), one.get(t).cloned().unwrap_or_default());
    }
    out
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
        let (before, before_rows) = {
            let c = raw(&db);
            assert_eq!(version(&c), v, "{}", path.display());
            (counts(&c), contents(&c))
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
            if CHANGES_ON_OPEN.contains(&table.as_str()) {
                continue;
            }
            let m = after.get(table).copied().unwrap_or(0);
            assert!(
                m >= *n,
                "Fassung {v}: Tabelle {table} hatte {n} Zeilen, jetzt {m}"
            );
        }

        // L8: jede Zeile von vorher steht unverändert da (neue Spalten dürfen hinzukommen)
        let after_rows = contents_with_columns_of(&c, &before_rows, &raw(&path));
        for (table, rows) in &before_rows {
            let now = &after_rows[table];
            for (line, n) in rows {
                assert!(
                    now.get(line).copied().unwrap_or(0) >= *n,
                    "Fassung {v}: Zeile in {table} verändert oder verloren: {line}"
                );
            }
        }

        // L8: Das gehobene Schema gleicht genau einem neu angelegten
        assert_eq!(
            crate::store::schema_objects(&c, "main").unwrap(),
            crate::store::expected_schema(SCHEMA_VERSION).unwrap(),
            "Fassung {v}: Schema nach dem Heben weicht von einer neuen Datenbank ab"
        );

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

/// Migration 28 (M6): Zeitpunkte stehen danach im Standardformat, und der Abgleich merkt nichts
/// davon. Version (`hlc`), Änderungsnummer (`lseq`) und Zähler bleiben gleich, sonst ginge beim
/// nächsten Abgleich jede Zeile erneut an den Partner.
#[test]
fn zeitpunkte_werden_ohne_neue_versionen_umgeschrieben() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("nokus.db");
    std::fs::copy(file(27), &db).unwrap();

    const TABLES: &[(&str, &str)] = &[
        ("person", "created_at"),
        ("timetable_version", "imported_at"),
        ("impression", "set_at"),
        ("set_grade", "set_at"),
        ("set_part_grade", "set_at"),
        ("year_grade", "set_at"),
    ];
    let stamps = |c: &Connection| -> BTreeMap<String, Vec<(String, String, i64)>> {
        TABLES
            .iter()
            .map(|(t, col)| {
                let mut st = c
                    .prepare(&format!("SELECT {col}, hlc, lseq FROM {t} ORDER BY rowid"))
                    .unwrap();
                let rows = st
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                (t.to_string(), rows)
            })
            .collect()
    };
    let counter = |c: &Connection| -> i64 {
        c.query_row("SELECT n FROM sync_counter", [], |r| r.get(0))
            .unwrap()
    };

    let (before, n_before) = {
        let c = raw(&db);
        assert_eq!(version(&c), 27);
        (stamps(&c), counter(&c))
    };
    let old: usize = before
        .values()
        .flatten()
        .filter(|(ts, _, _)| ts.contains(" +00:00:00"))
        .count();
    assert!(
        old > 50,
        "Testdatenbank 27 hat zu wenige alte Zeitpunkte ({old})"
    );

    drop(Store::open(&db, &KEY).unwrap());
    let c = raw(&db);
    assert_eq!(version(&c), SCHEMA_VERSION);
    let after = stamps(&c);
    assert_eq!(counter(&c), n_before, "Zähler unverändert");
    for (t, rows) in &before {
        let new = &after[t];
        assert_eq!(rows.len(), new.len(), "{t}");
        for ((ts, hlc, lseq), (ts2, hlc2, lseq2)) in rows.iter().zip(new) {
            assert_eq!(
                (hlc, lseq),
                (hlc2, lseq2),
                "{t}: Version oder Nummer geändert"
            );
            assert_eq!(*ts2, crate::timestamp::normalize(ts), "{t}");
            assert_eq!(ts2.len(), 24, "{t}: {ts2}");
            assert!(ts2.ends_with('Z') && &ts2[10..11] == "T", "{t}: {ts2}");
        }
    }
}

/// Prüfsummen (SHA-256) des SQL, das jede Migration ausführt, in der Reihenfolge von
/// `MIGRATIONS`. Ausgelieferte Migrationen dürfen sich nie ändern, auch nicht über Code, der
/// ihr SQL erzeugt (Tabellenlisten, Trigger-Vorlagen): Ältere Datenbanken würden sonst anders
/// gehoben als neue angelegt, und echte Sicherungen gälten beim Wiederherstellen als fremd
/// (Datenbankprüfung 19.12.2026, H2).
///
/// **Neue Migration?** Ihre Prüfsumme hier anhängen; der Test nennt sie. Schlägt er für eine
/// bestehende Fassung fehl, die Änderung zurücknehmen und stattdessen eine neue Migration
/// schreiben.
const MIGRATION_DIGESTS: &[&str] = &[
    "e0130cf02fb6c93d00bc7c0fde2623b7e27ca798c3ed359513e00894360dc9e5",
    "da7bb28d14f330f7df69567c03640fb892ee966947088befe86773a9b94ce3d6",
    "c2d0f3ca5e4965ce7d1d61e79e039e2b4971d47f198025ef57801d747ef7dc9d",
    "b765214f97f52c33aac604fe2aa0294b635398d8d472258fcdf3c7f28a24a2f2",
    "398995f4a67f055be49c70fab09cb806987108c0cb685762942c2af329290c9b",
    "d4124a56cbb725a413e93122b7fe40be15f9dfd167fd8e4f9f10b380576bdb0c",
    "8c7034dc35818ccff4c1f8236ba273ff794fd4a5ec0b12a9743c93d0a37f21f0",
    "c4507bc33350e4f5c7fbfc65688076169c274ac31b5e4af608ca3c0ad6d4bece",
    "dcaa7e10c38c4d608838a9a1ad549aff21d5e9f734cc045a23700a656f1ae215",
    "392c1948859d3e534029f6dc63eabfb5a6655b26db78a1605042a82512dbc327",
    "5fadc68c39d708c5c4e00c4232bdfc817db1c2b3764fc8b5b34701e4350c62a6",
    "52d23b7f8bbaaf6f672c2ea6cfb086a5bd24a929c4c8c40309c73f9344e0df30",
    "8854c585d73058d0dd1681d91a230ff982e66f09a1397d77d86f4c58b18c2f63",
    "f3b9a877e30a61458fefa78164a5c9978663661225506045c745f9105e4a0526",
    "9ffaefdf62ef6c968cdbaf0d8a5305eda617d7c4a3a16f754fe2c41c32ee29b2",
    "8d78501116c073a8ccaa407e96c57d52732b43d60ef14008b039c409a62c43d9",
    "790caebec66694d3ee2cb266a0921ae7c15c4bfe45b0a03a452b6a7732bfdb64",
    "b0c6cc5b19d5fc2d8172eca62049b87747621d968f0d5fbb6f2035cadcb800f4",
    "4b25d3b66927a6beb038f1986e2f1b269f8d9a186135a1340ed77f86b6eee94e",
    "07f2a2934baf7f7e1b44bb84d69e716599897831f32b929936d96d5ee71956bc",
    "8a9a61c2395733fc4ed996c29edd043d09d3772540044ca3f4b48bf6f397d120",
    "0e0d7903c938c034748fa9b4ab9923b12159834c7ac7d658b0f37bc6a3cf4834",
    "3e7220e2f47f9682fee7021440083e4efa4e823c075e40fda539cd211bbd292e",
    "755f26b256cbf8e662d658132c755b2e0609aa6c37c0e34b859828170de6d4e0",
    "d9e09bd214dab97e9cb2a3365172201a0f5a85933c801be7eea6af428939e0a3",
    "7b61efab0e47444176b9d69a049ecef974da183d2b19fbf0e81f534f8228ec55",
    "f6fbf4b2259d5ca639bc23f8e495948e478542b8a0f98cf865a72c746ccd63a0",
    "86f7fc042d756caa488b1323b20dbe6383af1c4d972d6364984a33445f71a0a4",
];

fn migration_digests() -> Vec<String> {
    use sha2::{Digest, Sha256};
    crate::store::MIGRATIONS
        .iter()
        .map(|m| {
            let text = crate::store::migration_text(m).replace("\r\n", "\n");
            Sha256::digest(text.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        })
        .collect()
}

#[test]
fn migrationen_bleiben_unveraendert() {
    let now = migration_digests();
    for (i, (fixed, current)) in MIGRATION_DIGESTS.iter().zip(&now).enumerate() {
        assert_eq!(
            fixed,
            current,
            "Migration {} hat sich geändert. Ausgelieferte Migrationen nie ändern, \
             stattdessen eine neue anhängen.",
            i + 1
        );
    }
    assert_eq!(
        MIGRATION_DIGESTS.len(),
        now.len(),
        "Prüfsummen neuer Migrationen in MIGRATION_DIGESTS anhängen: {:?}",
        &now[MIGRATION_DIGESTS.len().min(now.len())..]
    );
}
