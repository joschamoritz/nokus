//! Abgleichpakete strukturiert verändert: Ausgangspunkt ist ein echtes Paket aus der Vorlage,
//! darauf wirken erzeugte Änderungen an Tabellen, Spalten, Werten, Versionen, Schlüsseln,
//! Löschmarken und Paketfeldern. Erreicht tiefere Wege in `apply_changes` als reine JSON-Bytes.
#![no_main]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use nokus_core::replica::{Package, RowChange, Tombstone};
use nokus_fuzz::{apply_and_use, package_template, PackageTemplate};
use serde_json::{Map, Value};

const NAME: &str = "paket_struktur";

struct Ctx {
    t: PackageTemplate,
    seeds: Vec<Package>,
    tables: Vec<String>,
    /// Spalten je Tabelle, wie sie in den Paketen vorkommen
    cols: BTreeMap<String, Vec<String>>,
    /// Werte aus den Paketen (Kennungen, Texte, Versionen)
    pool: Vec<Value>,
    hlcs: Vec<String>,
}

fn ctx() -> &'static Ctx {
    static C: OnceLock<Ctx> = OnceLock::new();
    C.get_or_init(|| {
        let t = package_template(NAME);
        let seeds: Vec<Package> = t
            .seeds
            .iter()
            .map(|s| Package::from_json(s).unwrap())
            .collect();
        let mut tables: Vec<String> = nokus_core::syncmeta::SYNC_TABLES
            .iter()
            .map(|(n, _)| n.to_string())
            .collect();
        // keine abgeglichenen Tabellen: müssen abgelehnt werden
        for extra in [
            "meta",
            "tombstone",
            "sync_pairing",
            "sync_peer",
            "ops",
            "sqlite_master",
            "",
        ] {
            tables.push(extra.to_string());
        }
        let mut cols: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut pool = Vec::new();
        let mut hlcs = Vec::new();
        for p in &seeds {
            for r in &p.rows {
                let e = cols.entry(r.table.clone()).or_default();
                for (k, v) in &r.data {
                    if !e.contains(k) {
                        e.push(k.clone());
                    }
                    if pool.len() < 4000 && !pool.contains(v) {
                        pool.push(v.clone());
                    }
                }
                hlcs.push(r.hlc.clone());
            }
            for tb in &p.tombstones {
                hlcs.push(tb.hlc.clone());
            }
        }
        Ctx {
            t,
            seeds,
            tables,
            cols,
            pool,
            hlcs,
        }
    })
}

#[derive(Debug, Arbitrary)]
enum Val {
    Null,
    Bool(bool),
    Int(i64),
    Small(i8),
    Real(f64),
    Text(String),
    Pool(u16),
    Long(u16),
    Arr(Vec<u8>),
    Obj(String, i32),
    Zeit(nokus_fuzz::TimeLike),
}

impl Val {
    fn get(&self, c: &Ctx) -> Value {
        match self {
            Val::Null => Value::Null,
            Val::Bool(b) => Value::Bool(*b),
            Val::Int(i) => Value::from(*i),
            Val::Small(i) => Value::from(*i),
            Val::Real(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
            Val::Text(s) => Value::String(s.clone()),
            Val::Pool(i) => pick(&c.pool, *i).cloned().unwrap_or(Value::Null),
            Val::Long(n) => Value::String("x".repeat(*n as usize * 16)),
            Val::Arr(v) => Value::Array(v.iter().map(|b| Value::from(*b)).collect()),
            Val::Obj(k, v) => {
                let mut m = Map::new();
                m.insert(k.clone(), Value::from(*v));
                Value::Object(m)
            }
            Val::Zeit(z) => Value::String(z.text()),
        }
    }
}

#[derive(Debug, Arbitrary)]
enum HlcGen {
    Pool(u16),
    /// eigene Uhrzeit ± Abstand in Sekunden
    Now {
        secs: i32,
        counter: u16,
        origin: u8,
    },
    Raw(String),
    FarFuture,
    Empty,
}

impl HlcGen {
    fn get(&self, c: &Ctx) -> String {
        match self {
            HlcGen::Pool(i) => pick(&c.hlcs, *i).cloned().unwrap_or_default(),
            HlcGen::Now {
                secs,
                counter,
                origin,
            } => {
                let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
                let ms = (now + *secs as i64 * 1000).max(0);
                let dev = match origin % 3 {
                    0 => c.t.sender_id.as_str(),
                    1 => c.t.receiver_id.as_str(),
                    _ => "fremd",
                };
                format!("{ms:013}-{:04}-{dev}", counter % 10000)
            }
            HlcGen::Raw(s) => s.clone(),
            HlcGen::FarFuture => format!("9999999999999-9999-{}", c.t.sender_id),
            HlcGen::Empty => String::new(),
        }
    }
}

#[derive(Debug, Arbitrary)]
enum PkGen {
    FromRow(u16),
    Raw(String),
    Arr(Vec<Val>),
}

#[derive(Debug, Arbitrary)]
enum Op {
    RowTable {
        row: u16,
        table: u16,
    },
    RowHlc {
        row: u16,
        h: HlcGen,
    },
    RowOrigin {
        row: u16,
        h: HlcGen,
    },
    RowSeq {
        row: u16,
        seq: i64,
    },
    RowSet {
        row: u16,
        col: u16,
        v: Val,
    },
    RowSetRaw {
        row: u16,
        col: String,
        v: Val,
    },
    RowRemove {
        row: u16,
        col: u16,
    },
    /// Zeitpunkt-Spalte (wie `timestamp::SYNCED_COLUMNS`) gezielt setzen
    RowZeit {
        row: u16,
        z: nokus_fuzz::TimeLike,
    },
    RowDisputed {
        row: u16,
        h: Option<HlcGen>,
    },
    RowDup {
        row: u16,
    },
    RowDrop {
        row: u16,
    },
    RowSwap {
        a: u16,
        b: u16,
    },
    /// Spalte aus einer anderen Zeile derselben Tabelle übernehmen (Schlüssel verbiegen)
    RowCopyCol {
        from: u16,
        to: u16,
        col: u16,
    },
    TombNew {
        table: u16,
        pk: PkGen,
        h: HlcGen,
    },
    TombPk {
        idx: u16,
        pk: PkGen,
    },
    TombHlc {
        idx: u16,
        h: HlcGen,
    },
    TombTable {
        idx: u16,
        table: u16,
    },
    Schema(i8),
    SchemaRaw(u32),
    Compat(u32),
    Format(u32),
    Upto(HlcGen),
    UptoSeq(i64),
    AckSeq(i64),
    BaseSeq(i64),
    OldHlc(HlcGen),
    Issued(HlcGen),
}

#[derive(Debug, Arbitrary)]
struct Input {
    seed: u8,
    /// Zeilen auf diese Anzahl kürzen (schneller, kleinere Funde)
    keep_rows: Option<u16>,
    ops: Vec<Op>,
}

fn pick<T>(v: &[T], i: u16) -> Option<&T> {
    if v.is_empty() {
        None
    } else {
        v.get(i as usize % v.len())
    }
}

fn idx(len: usize, i: u16) -> Option<usize> {
    (len > 0).then(|| i as usize % len)
}

fn col_of<'a>(c: &'a Ctx, r: &RowChange, i: u16) -> Option<&'a String> {
    pick(c.cols.get(&r.table)?, i)
}

fn pk_of(c: &Ctx, p: &Package, g: &PkGen) -> String {
    match g {
        PkGen::FromRow(i) => {
            let Some(r) = pick(&p.rows, *i) else {
                return "[]".into();
            };
            let keys = nokus_core::syncmeta::SYNC_TABLES
                .iter()
                .find(|(t, _)| *t == r.table)
                .map(|(_, k)| *k)
                .unwrap_or(&["id"]);
            let vals: Vec<Value> = keys
                .iter()
                .map(|k| r.data.get(*k).cloned().unwrap_or(Value::Null))
                .collect();
            Value::Array(vals).to_string()
        }
        PkGen::Raw(s) => s.clone(),
        PkGen::Arr(v) => Value::Array(v.iter().map(|x| x.get(c)).collect()).to_string(),
    }
}

fuzz_target!(
    init: {
        ctx();
    },
    |input: Input| {
        let c = ctx();
        let mut p = c.seeds[input.seed as usize % c.seeds.len()].clone();
        if let Some(n) = input.keep_rows {
            p.rows.truncate(n as usize);
            p.tombstones.truncate(n as usize);
        }
        for op in input.ops.iter().take(64) {
            let nrows = p.rows.len();
            match op {
                Op::RowTable { row, table } => {
                    if let (Some(i), Some(t)) = (idx(nrows, *row), pick(&c.tables, *table)) {
                        p.rows[i].table = t.clone();
                    }
                }
                Op::RowHlc { row, h } => {
                    if let Some(i) = idx(nrows, *row) {
                        p.rows[i].hlc = h.get(c);
                    }
                }
                Op::RowOrigin { row, h } => {
                    if let Some(i) = idx(nrows, *row) {
                        let s = h.get(c);
                        p.rows[i].origin = s.splitn(3, '-').nth(2).unwrap_or(&s).to_string();
                    }
                }
                Op::RowSeq { row, seq } => {
                    if let Some(i) = idx(nrows, *row) {
                        p.rows[i].seq = *seq;
                    }
                }
                Op::RowSet { row, col, v } => {
                    if let Some(i) = idx(nrows, *row) {
                        if let Some(k) = col_of(c, &p.rows[i], *col).cloned() {
                            p.rows[i].data.insert(k, v.get(c));
                        }
                    }
                }
                Op::RowSetRaw { row, col, v } => {
                    if let Some(i) = idx(nrows, *row) {
                        p.rows[i].data.insert(col.clone(), v.get(c));
                    }
                }
                Op::RowRemove { row, col } => {
                    if let Some(i) = idx(nrows, *row) {
                        if let Some(k) = col_of(c, &p.rows[i], *col).cloned() {
                            p.rows[i].data.remove(&k);
                        }
                    }
                }
                Op::RowZeit { row, z } => {
                    if let Some(i) = idx(nrows, *row) {
                        let col = match p.rows[i].table.as_str() {
                            "person" => Some("created_at"),
                            "timetable_version" => Some("imported_at"),
                            "impression" | "set_grade" | "set_part_grade" | "year_grade" => Some("set_at"),
                            "sync_dismissed" => Some("dismissed_at"),
                            "closing_mark" => Some("value"),
                            _ => None,
                        };
                        if let Some(col) = col {
                            p.rows[i].data.insert(col.into(), Value::String(z.text()));
                        }
                    }
                }
                Op::RowDisputed { row, h } => {
                    if let Some(i) = idx(nrows, *row) {
                        p.rows[i].disputed = h.as_ref().map(|h| h.get(c));
                    }
                }
                Op::RowDup { row } => {
                    if let Some(i) = idx(nrows, *row) {
                        let r = p.rows[i].clone();
                        p.rows.push(r);
                    }
                }
                Op::RowDrop { row } => {
                    if let Some(i) = idx(nrows, *row) {
                        p.rows.remove(i);
                    }
                }
                Op::RowSwap { a, b } => {
                    if let (Some(a), Some(b)) = (idx(nrows, *a), idx(nrows, *b)) {
                        p.rows.swap(a, b);
                    }
                }
                Op::RowCopyCol { from, to, col } => {
                    if let (Some(f), Some(t)) = (idx(nrows, *from), idx(nrows, *to)) {
                        if let Some(k) = col_of(c, &p.rows[f], *col).cloned() {
                            if let Some(v) = p.rows[f].data.get(&k).cloned() {
                                p.rows[t].data.insert(k, v);
                            }
                        }
                    }
                }
                Op::TombNew { table, pk, h } => {
                    let pk = pk_of(c, &p, pk);
                    let table = pick(&c.tables, *table).cloned().unwrap_or_default();
                    let hlc = h.get(c);
                    let origin = hlc.splitn(3, '-').nth(2).unwrap_or("").to_string();
                    p.tombstones.push(Tombstone {
                        table,
                        pk,
                        hlc,
                        origin,
                    });
                }
                Op::TombPk { idx: i, pk } => {
                    let pk = pk_of(c, &p, pk);
                    if let Some(i) = idx(p.tombstones.len(), *i) {
                        p.tombstones[i].pk = pk;
                    }
                }
                Op::TombHlc { idx: i, h } => {
                    if let Some(i) = idx(p.tombstones.len(), *i) {
                        p.tombstones[i].hlc = h.get(c);
                    }
                }
                Op::TombTable { idx: i, table } => {
                    if let (Some(i), Some(t)) = (idx(p.tombstones.len(), *i), pick(&c.tables, *table)) {
                        p.tombstones[i].table = t.clone();
                    }
                }
                Op::Schema(d) => p.schema = p.schema.saturating_add_signed(*d as i32),
                Op::SchemaRaw(s) => p.schema = *s,
                Op::Compat(v) => p.compat = *v,
                Op::Format(v) => p.format = *v,
                Op::Upto(h) => p.upto = h.get(c),
                Op::UptoSeq(v) => p.upto_seq = *v,
                Op::AckSeq(v) => p.ack_seq = *v,
                Op::BaseSeq(v) => p.base_seq = *v,
                Op::OldHlc(h) => p.old_hlc = h.get(c),
                Op::Issued(h) => p.issued = h.get(c),
            }
        }
        p.from = c.t.sender_id.clone();
        p.to = c.t.receiver_id.clone();
        // über die Bytes, wie beim Transport
        let Ok(p) = Package::from_json(&p.to_json().unwrap()) else {
            return;
        };
        apply_and_use(&c.t, &p);
    }
);
