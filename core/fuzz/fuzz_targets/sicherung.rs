//! Sicherungsdateien (`backup::restore_backup`): Öffnen, Prüfen und Wiederherstellen, danach
//! das erste Öffnen in der App (Migration, Neustempeln, Aufräumen).
//!
//! Rohe Bytes einer verschlüsselten Sicherung kämen nie an der Prüfsumme von SQLCipher vorbei.
//! Fremd ist hier deshalb der **Inhalt**: Wer Sicherung und Passwort weitergibt, bestimmt jede
//! Zeile. Ausgangspunkt sind echte Sicherungen mit erfundenen Daten (aktuelle Fassung über
//! `export_backup`, Fassung 27 aus `testdata/schema/`); darauf wirken erzeugte Änderungen an
//! Zellen, Zeilen und `meta`. Die Testsicherung ist mit einem Rohschlüssel als „Passwort“
//! verschlüsselt, damit ein Durchlauf ohne PBKDF2-Runde auskommt; `restore_backup` liest ihn
//! wie jedes andere Passwort.
#![no_main]

use std::path::PathBuf;
use std::sync::OnceLock;

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use nokus_core::backup::restore_backup;
use nokus_core::Store;
use nokus_fuzz::{
    columns, fresh_copy, fuzz_dir, raw_conn, raw_key, remove_db, scratch, store, template_dir,
    BACKUP_PASSWORD, BACKUP_RAW_PASSWORD, KEY_SENDER, KEY_TARGET,
};
use rusqlite::types::Value as Sql;

const NAME: &str = "sicherung";

struct Tpl {
    backups: Vec<PathBuf>,
    /// Tabellen mit Spalten (aus der Vorlage)
    tables: Vec<(String, Vec<String>)>,
    /// Texte aus der Vorlage (Kennungen, Zeitpunkte, Versionen)
    pool: Vec<String>,
}

/// Sicherung `src` (mit Passwort `pw`) als Testsicherung mit Rohschlüssel nach `dst`.
fn rekey(src: &std::path::Path, pw: &str, dst: &std::path::Path) {
    let c = raw_conn(src, pw);
    c.execute(
        "ATTACH DATABASE ?1 AS t KEY ?2",
        rusqlite::params![dst.to_str().unwrap(), BACKUP_RAW_PASSWORD],
    )
    .unwrap();
    c.query_row("SELECT sqlcipher_export('t')", [], |_| Ok(()))
        .unwrap();
    c.execute_batch("DETACH DATABASE t;").unwrap();
}

fn tpl() -> &'static Tpl {
    static T: OnceLock<Tpl> = OnceLock::new();
    T.get_or_init(|| {
        let (dir, _) = template_dir(NAME, |d| {
            let mut s = store(&d.join("geraet.db"), &KEY_SENDER);
            nokus_core::demo::build_unmarked(&mut s, time::macros::date!(2026 - 11 - 30))
                .unwrap();
            s.export_backup(&d.join("echt.nokus-backup"), BACKUP_PASSWORD)
                .unwrap();
            drop(s);
            remove_db(&d.join("geraet.db"));
            rekey(
                &d.join("echt.nokus-backup"),
                BACKUP_PASSWORD,
                &d.join("aktuell.db"),
            );
            std::fs::remove_file(d.join("echt.nokus-backup")).unwrap();
            // Fassung 27: erfundene Testdatenbank, Schlüssel wie in `upgrade.rs`
            let v27 = fuzz_dir().join("../../testdata/schema/schema-27 (erfunden).db");
            rekey(&v27, &raw_key(&[7; 32]), &d.join("fassung27.db"));
        });
        let backups = vec![dir.join("aktuell.db"), dir.join("fassung27.db")];
        let c = raw_conn(&backups[0], BACKUP_RAW_PASSWORD);
        let names: Vec<String> = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut pool = Vec::new();
        let mut tables = Vec::new();
        for t in names {
            let cols = columns(&c, &t);
            for col in &cols {
                let mut st = c
                    .prepare(&format!("SELECT DISTINCT CAST({col} AS TEXT) FROM {t} WHERE {col} IS NOT NULL LIMIT 6"))
                    .unwrap();
                for v in st.query_map([], |r| r.get::<_, String>(0)).unwrap().flatten() {
                    if pool.len() < 3000 && !pool.contains(&v) {
                        pool.push(v);
                    }
                }
            }
            tables.push((t, cols));
        }
        Tpl {
            backups,
            tables,
            pool,
        }
    })
}

#[derive(Debug, Arbitrary)]
enum Val {
    Null,
    Int(i64),
    Small(i8),
    Real(f64),
    Text(String),
    Pool(u16),
    /// Text aus der Vorlage mit verändertem Zeichen
    PoolEdit(u16, u16, char),
    Blob(Vec<u8>),
    Long(u16),
    Zeit(nokus_fuzz::TimeLike),
}

impl Val {
    fn get(&self, t: &Tpl) -> Sql {
        let pool = |i: &u16| t.pool.get(*i as usize % t.pool.len().max(1)).cloned();
        match self {
            Val::Null => Sql::Null,
            Val::Int(i) => Sql::Integer(*i),
            Val::Small(i) => Sql::Integer(*i as i64),
            Val::Real(f) => Sql::Real(*f),
            Val::Text(s) => Sql::Text(s.clone()),
            Val::Pool(i) => pool(i).map_or(Sql::Null, Sql::Text),
            Val::PoolEdit(i, at, ch) => {
                let mut chars: Vec<char> = pool(i).unwrap_or_default().chars().collect();
                if !chars.is_empty() {
                    let n = *at as usize % chars.len();
                    chars[n] = *ch;
                }
                Sql::Text(chars.into_iter().collect())
            }
            Val::Blob(b) => Sql::Blob(b.clone()),
            Val::Long(n) => Sql::Text("9".repeat(*n as usize)),
            Val::Zeit(z) => Sql::Text(z.text()),
        }
    }
}

#[derive(Debug, Arbitrary)]
enum Op {
    Set {
        table: u16,
        row: u16,
        col: u16,
        v: Val,
    },
    Delete {
        table: u16,
        row: u16,
    },
    /// Zeile verdoppeln mit geänderter Spalte (z. B. anderer Schlüssel)
    Copy {
        table: u16,
        row: u16,
        col: u16,
        v: Val,
    },
    Clear {
        table: u16,
    },
    Meta {
        key: u8,
        v: Val,
    },
    /// Zeitpunkt-Spalte, die Migration 28 umschreibt, gezielt setzen
    Zeit {
        col: u8,
        row: u16,
        z: nokus_fuzz::TimeLike,
    },
}

#[derive(Debug, Arbitrary)]
struct Input {
    base: bool,
    ops: Vec<Op>,
}

const META_KEYS: &[&str] = &[
    "schema_version",
    "device_id",
    "restored_seq",
    "restored_hlc",
    "last_issued",
    "demo",
    "last_quick_check",
    "last_weekly_copy",
];

fn apply(c: &rusqlite::Connection, t: &Tpl, op: &Op) {
    let tab = |i: &u16| &t.tables[*i as usize % t.tables.len()];
    // n-te Zeile (rowid) einer Tabelle
    let rowid = |name: &str, row: &u16| -> Option<i64> {
        let n: i64 = c
            .query_row(&format!("SELECT count(*) FROM \"{name}\""), [], |r| {
                r.get(0)
            })
            .ok()?;
        if n == 0 {
            return None;
        }
        c.query_row(
            &format!("SELECT rowid FROM \"{name}\" LIMIT 1 OFFSET ?1"),
            [*row as i64 % n],
            |r| r.get(0),
        )
        .ok()
    };
    match op {
        Op::Set { table, row, col, v } => {
            let (name, cols) = tab(table);
            if let Some(id) = rowid(name, row) {
                let col = &cols[*col as usize % cols.len()];
                let _ = c.execute(
                    &format!("UPDATE \"{name}\" SET \"{col}\" = ?1 WHERE rowid = ?2"),
                    rusqlite::params![v.get(t), id],
                );
            }
        }
        Op::Delete { table, row } => {
            let (name, _) = tab(table);
            if let Some(id) = rowid(name, row) {
                let _ = c.execute(&format!("DELETE FROM \"{name}\" WHERE rowid = ?1"), [id]);
            }
        }
        Op::Copy { table, row, col, v } => {
            let (name, cols) = tab(table);
            if let Some(id) = rowid(name, row) {
                let target = &cols[*col as usize % cols.len()];
                let list: Vec<String> = cols.iter().map(|c| format!("\"{c}\"")).collect();
                let sel: Vec<String> = cols
                    .iter()
                    .map(|c| {
                        if c == target {
                            "?1".to_string()
                        } else {
                            format!("\"{c}\"")
                        }
                    })
                    .collect();
                let _ = c.execute(
                    &format!(
                        "INSERT OR IGNORE INTO \"{name}\" ({}) SELECT {} FROM \"{name}\" WHERE rowid = ?2",
                        list.join(", "),
                        sel.join(", ")
                    ),
                    rusqlite::params![v.get(t), id],
                );
            }
        }
        Op::Clear { table } => {
            let (name, _) = tab(table);
            let _ = c.execute(&format!("DELETE FROM \"{name}\""), []);
        }
        Op::Zeit { col, row, z } => {
            const COLS: &[(&str, &str)] = &[
                ("person", "created_at"),
                ("timetable_version", "imported_at"),
                ("impression", "set_at"),
                ("sync_dismissed", "dismissed_at"),
                ("set_grade", "set_at"),
                ("set_part_grade", "set_at"),
                ("year_grade", "set_at"),
                ("closing_mark", "value"),
                ("sync_conflict", "created"),
                ("sync_pairing", "created"),
            ];
            let (name, column) = COLS[*col as usize % COLS.len()];
            if let Some(id) = rowid(name, row) {
                let _ = c.execute(
                    &format!("UPDATE \"{name}\" SET \"{column}\" = ?1 WHERE rowid = ?2"),
                    rusqlite::params![z.text(), id],
                );
            }
        }
        Op::Meta { key, v } => {
            let k = META_KEYS[*key as usize % META_KEYS.len()];
            let _ = c.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                rusqlite::params![k, v.get(t)],
            );
        }
    }
}

fuzz_target!(
    init: {
        tpl();
    },
    |input: Input| {
        let t = tpl();
        let base = &t.backups[input.base as usize];
        let backup = fresh_copy(base, "sicherung.db");
        {
            let c = raw_conn(&backup, BACKUP_RAW_PASSWORD);
            // Trigger der Sicherung brauchen die Funktionen; die Änderungen sollen aber genau
            // so in der Datei landen, wie sie hier stehen
            nokus_core::syncmeta::register(
                &c,
                "fuzz".into(),
                std::sync::Arc::new(std::sync::Mutex::new(nokus_core::syncmeta::Hlc::default())),
            )
            .unwrap();
            c.execute_batch("PRAGMA recursive_triggers = OFF;").unwrap();
            for op in input.ops.iter().take(48) {
                apply(&c, t, op);
            }
        }
        let target = scratch().join("ziel.db");
        remove_db(&target);
        remove_db(&scratch().join("ziel.db.restore"));
        if restore_backup(&backup, BACKUP_RAW_PASSWORD, &target, &KEY_TARGET).is_err() {
            return;
        }
        // Erstes Öffnen nach dem Wiederherstellen, wie die App es tut
        let st = match Store::open(&target, &KEY_TARGET) {
            Ok(st) => st,
            Err(e) => panic!("Wiederhergestellte Sicherung lässt sich nicht öffnen: {e}"),
        };
        let _ = st.sync_conflicts();
        let _ = st.pairings();
        let _ = st.purge_tombstones();
        let _ = st.last_backup();
    }
);
