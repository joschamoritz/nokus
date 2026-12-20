//! Abgleich zwischen Geräten (Sync.md, Abschnitte 4 und 5), paarweise je Kopplung.
//!
//! Ablauf je Richtung: `export_changes(partner)` erzeugt ein Paket mit allen Zeilen und
//! Löschmarken, die der Partner noch nicht bestätigt hat; der Partner übernimmt es mit
//! `apply_changes`. Transport und Verschlüsselung kommen in S3–S5 dazu.
//!
//! - **Bestätigung:** Jedes Paket nennt, bis zu welcher Änderungsnummer (`lseq`, je Gerät
//!   fortlaufend) der Absender die Änderungen des Empfängers schon übernommen hat (`ack_seq`).
//!   Erst dann gilt eine Änderung als angekommen; bis dahin wird sie in jedem Paket erneut
//!   mitgeschickt (wichtig für den Ordner-Weg). Weil auch übernommene Änderungen eine neue
//!   Nummer bekommen, reicht jedes Gerät Änderungen dritter Geräte weiter.
//! - **Zusammenführen:** je Zeile gewinnt die neuere HLC. Ausnahme Noten (`GRADE_TABLES`): Haben
//!   beide Geräte seit dem letzten Abgleich verschieden gesetzt, bleibt der eigene Wert stehen und
//!   beide Werte kommen in die Liste „Bitte entscheiden“.
//! - **Gelöscht gegen geändert:** Die Änderung gewinnt, die Löschung wird als Hinweis gezeigt.
//! - **Mehrere Geräte** (iPad, iPhone, PC): Jedes Gerät gleicht mit jedem gekoppelten Gerät
//!   ab, auch in einer Kette (iPhone ↔ iPad ↔ PC). Zeilen, die vom Empfänger selbst stammen,
//!   werden nicht zurückgeschickt.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, ErrorCode, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::store::{Store, SCHEMA_VERSION};
use crate::syncmeta::{self, SYNC_TABLES};
use crate::CoreError;

/// Version des Paketformats.
pub const PACKAGE_FORMAT: u32 = 2;

/// Abgleich-Verträglichkeit (Entscheidung 19.12.2026, Datenbankprüfung H1). Geräte gleichen ab,
/// solange diese Nummer gleich ist, auch wenn ihre Schemafassung verschieden ist: Ein älteres
/// Gerät übernimmt, was es kennt, stellt unbekannte Tabellen und Spalten zurück und bestätigt das
/// Paket dann nicht, damit es nach dem Update alles noch einmal bekommt. Ein neueres Gerät
/// übernimmt Pakete eines älteren ohne Weiteres (neue Spalten haben einen Standardwert).
///
/// **Nur erhöhen bei einem echten Bruch**, also wenn ein älteres Gerät Pakete falsch verstehen
/// würde (Bedeutung einer Spalte geändert, neue Pflichtbeziehung, anderes Paketformat). Neue
/// Tabellen, neue Spalten mit Standardwert und neue Kürzelwerte in neuen Spalten sind kein Bruch.
/// **Ein neuer Kürzelwert in einer bestehenden Spalte ist ein Bruch:** Ältere Fassungen lesen
/// unbekannte Werte still als Standard (Anwesenheit → anwesend, Skala → Noten mit Tendenz,
/// Entschuldigung → offen) und rechneten oder exportierten dann falsch. Neue Werte deshalb in
/// eine neue Spalte legen oder diese Nummer erhöhen.
pub const SYNC_COMPAT: u32 = 1;

/// Hinweis nach einem Abgleich mit einem Gerät neuerer Fassung (`ApplyReport::newer_peer`).
pub const NEWER_PEER_HINT: &str = "Das andere Gerät hat eine neuere Fassung von NoKuS. Bitte NoKuS hier aktualisieren; Einträge aus neuen Funktionen kommen danach an.";

/// Pakete aus Fassungen vor dem 19.12.2026 tragen keine Verträglichkeit; sie entsprechen 1.
fn compat_v1() -> u32 {
    1
}

/// So weit darf eine Bestätigung über dem eigenen Zähler liegen (zurückgeholter Stand ohne
/// übernommenen Zähler). Ein Schuljahr hat einige tausend Änderungen.
const MAX_ACK_AHEAD: i64 = 1_000_000;

/// Zeilen, die nur für dieses Gerät gelten und nie abgeglichen werden: die Kennzeichnung des
/// Beispiels (`app_setting` `beispiel`). Käme sie von einem Partner, sperrte sie die echte
/// Datenbank wie ein Beispiel, und kein späterer Abgleich könnte sie wieder entfernen
/// (Sicherheitsprüfung 14.12.2026, X-6e93bafb9a).
fn local_only(table: &str, data: &Map<String, Value>) -> bool {
    table == "app_setting"
        && data.get("key").and_then(Value::as_str) == Some(crate::demo::DEMO_MARKER)
}

/// Tabellen, in denen gleichzeitige Änderungen vorgelegt statt überschrieben werden.
pub const GRADE_TABLES: &[&str] = &["score", "set_grade", "set_part_grade", "year_grade"];

/// Tabellen, bei denen gleichzeitige Änderungen auf zwei Geräten nicht still je Zeile
/// überschrieben werden, sondern wie Noten unter „Bitte entscheiden“ landen (B18, zweite Runde):
/// Ohne gemeinsamen Ausgangsstand lässt sich nicht je Feld zusammenführen, und hier ginge sonst
/// z. B. eine Entschuldigung oder ein Austritt verloren.
pub const DECIDE_TABLES: &[&str] = &[
    "score",
    "set_grade",
    "set_part_grade",
    "year_grade",
    "membership",
    "attendance",
];

/// Ein Paket von einem Gerät an ein anderes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Package {
    pub format: u32,
    pub schema: u32,
    /// Abgleich-Verträglichkeit des Absenders (`SYNC_COMPAT`)
    #[serde(default = "compat_v1")]
    pub compat: u32,
    pub from: String,
    pub to: String,
    /// Höchste HLC des Absenders beim Erstellen (damit die Uhr des Empfängers nachzieht).
    pub upto: String,
    /// Höchste Änderungsnummer des Absenders; der Empfänger bestätigt sie im nächsten Paket.
    pub upto_seq: i64,
    /// Bis zu dieser Änderungsnummer des Empfängers hat der Absender alles übernommen.
    pub ack_seq: i64,
    /// Das Paket enthält die Änderungen des Absenders ab dieser Nummer (was er als bestätigt
    /// ansieht). Liegt sie über dem, was der Empfänger schon hat (z. B. nach dem Zurückholen
    /// eines älteren Stands), fehlt dazwischen etwas: Der Empfänger bestätigt dann nicht weiter.
    #[serde(default)]
    pub base_seq: i64,
    /// Der Absender wurde aus einer Sicherung wiederhergestellt: Zeilen bis zu dieser HLC sind
    /// Stand der Sicherung, keine neuen Änderungen (leer = nicht wiederhergestellt).
    #[serde(default)]
    pub old_hlc: String,
    /// Stempel beim Erstellen (HLC des Absenders, steigt mit jedem Paket). Der Empfänger
    /// übernimmt nur Pakete, die neuer sind als das zuletzt übernommene dieses Absenders: Ein
    /// aufbewahrtes altes Paket brächte sonst Gelöschtes zurück und löschte Neues.
    #[serde(default)]
    pub issued: String,
    pub rows: Vec<RowChange>,
    pub tombstones: Vec<Tombstone>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RowChange {
    pub table: String,
    pub hlc: String,
    pub origin: String,
    /// Änderungsnummer der Zeile beim Absender
    pub seq: i64,
    pub data: Map<String, Value>,
    /// Nur bei Noten: Der Absender hat diese Zeile gegen einen Wert des Empfängers (mit dieser
    /// HLC) in „Bitte entscheiden“ stehen. Sie überschreibt dann nichts, sondern legt beim
    /// Empfänger denselben Konflikt an.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disputed: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tombstone {
    pub table: String,
    /// Schlüssel als JSON-Array, z. B. `["<id>"]` oder `["<lesson>","<person>"]`.
    pub pk: String,
    pub hlc: String,
    pub origin: String,
}

impl Package {
    pub fn to_json(&self) -> Result<Vec<u8>, CoreError> {
        serde_json::to_vec(self).map_err(|e| CoreError::Data(e.to_string()))
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, CoreError> {
        serde_json::from_slice(bytes)
            .map_err(|_| CoreError::Data("Das Abgleichpaket ist unlesbar.".into()))
    }

    /// Enthält das Paket Änderungen?
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.tombstones.is_empty()
    }
}

/// Ergebnis eines Zusammenführens.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    /// übernommene Zeilen (neu oder geändert)
    pub rows: u32,
    /// übernommene Löschungen
    pub deletes: u32,
    /// Zeilen, die hier schon neuer waren
    pub older: u32,
    /// neue Einträge „Bitte entscheiden“ (Noten)
    pub conflicts: u32,
    /// neue Hinweise (gelöscht gegen geändert, Dubletten, Stundenplan)
    pub notices: u32,
    /// davon gelöschte Personen (z. B. Löschfrist auf dem anderen Gerät): Die Sicherung „vor dem
    /// Abgleich“ enthielte sie noch und wird deshalb verworfen
    pub persons_deleted: u32,
    /// Zeilen und Löschmarken mit unplausibler Zeitangabe (unlesbar oder mehr als einen Tag in
    /// der Zukunft): nicht übernommen und nicht bestätigt. Der Absender stempelt sie beim
    /// nächsten Öffnen neu und schickt sie dann erneut.
    pub held_back: u32,
    /// Der Absender hat eine neuere Fassung von NoKuS (H1): Hinweis „Bitte hier aktualisieren“.
    pub newer_peer: bool,
    /// Zeilen und Löschmarken mit Tabellen oder Spalten, die diese Fassung nicht kennt: Bekanntes
    /// ist übernommen, der Rest kommt nach dem Update (Paket nicht bestätigt).
    pub newer_skipped: u32,
}

/// Nach einem Abgleich, der Personen gelöscht hat, die Sicherung „vor dem Abgleich“ verwerfen:
/// Sie enthielte die gelöschten Personen weiter, und „zurückholen“ brächte sie wieder.
pub(crate) fn drop_snapshot_after_deletions(
    snap: Option<&std::path::Path>,
    r: &ApplyReport,
    taken: &mut bool,
) -> Result<(), CoreError> {
    if let (Some(p), true) = (snap, r.persons_deleted > 0) {
        crate::backup::remove_db_files(p)?;
        *taken = false;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ConflictKind {
    /// Note auf beiden Geräten verschieden gesetzt – bitte entscheiden
    Grade,
    /// hier geändert, dort gelöscht – die Änderung bleibt
    ChangedHereDeletedThere,
    /// hier gelöscht, dort geändert – die Änderung kommt zurück
    DeletedHereChangedThere,
    /// übergeordneter Eintrag auf dem anderen Gerät gelöscht – dieser Eintrag entfällt
    Orphan,
    /// Eintrag kollidiert mit einem gleichen Eintrag anderer Kennung – nicht übernommen
    Duplicate,
    /// Stundenplan ab demselben Datum auf beiden Geräten verschieden eingelesen
    Timetable,
}

impl ConflictKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Grade => "grade",
            Self::ChangedHereDeletedThere => "changed_here_deleted_there",
            Self::DeletedHereChangedThere => "deleted_here_changed_there",
            Self::Orphan => "orphan",
            Self::Duplicate => "duplicate",
            Self::Timetable => "timetable",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [
            Self::Grade,
            Self::ChangedHereDeletedThere,
            Self::DeletedHereChangedThere,
            Self::Orphan,
            Self::Duplicate,
            Self::Timetable,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// Eintrag der Liste „Bitte entscheiden“ bzw. Hinweis nach dem Abgleich.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncConflict {
    pub id: i64,
    pub kind: ConflictKind,
    pub table: String,
    pub pk: String,
    /// eigene Zeile als JSON (falls vorhanden)
    pub local: Option<String>,
    /// Zeile des anderen Geräts als JSON (falls vorhanden)
    pub remote: Option<String>,
    pub local_hlc: Option<String>,
    pub remote_hlc: Option<String>,
    pub remote_origin: Option<String>,
    pub created: String,
}

// ---------------------------------------------------------------- Hilfsfunktionen

fn invalid(msg: &str) -> CoreError {
    CoreError::Data(msg.to_string())
}

fn key_cols(table: &str) -> Result<&'static [&'static str], CoreError> {
    SYNC_TABLES
        .iter()
        .find(|(t, _)| *t == table)
        .map(|(_, c)| *c)
        .ok_or_else(|| CoreError::Data(format!("Unbekannte Tabelle „{table}“ im Abgleichpaket.")))
}

/// Datenspalten einer Tabelle (ohne `hlc`/`origin`/`lseq`).
fn columns(conn: &Connection, table: &str) -> Result<Vec<String>, CoreError> {
    let mut st = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = st
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cols
        .into_iter()
        .filter(|c| c != "hlc" && c != "origin" && c != "lseq")
        .collect())
}

fn to_json(v: SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => i.into(),
        SqlValue::Real(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        SqlValue::Text(s) => Value::String(s),
        SqlValue::Blob(b) => Value::Array(b.into_iter().map(Value::from).collect()),
    }
}

fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(*b as i64),
        Value::Number(n) => match n.as_i64() {
            Some(i) => SqlValue::Integer(i),
            None => SqlValue::Real(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => SqlValue::Text(s.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn where_keys(keys: &[&str], first: usize) -> String {
    keys.iter()
        .enumerate()
        .map(|(i, k)| format!("{k} = ?{}", first + i))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn pk_of(keys: &[&str], data: &Map<String, Value>) -> Result<(String, Vec<Value>), CoreError> {
    let vals = keys
        .iter()
        .map(|k| {
            data.get(*k)
                .cloned()
                .ok_or_else(|| CoreError::Data(format!("Schlüssel „{k}“ fehlt im Abgleichpaket.")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let json = serde_json::to_string(&vals).map_err(|e| CoreError::Data(e.to_string()))?;
    Ok((json, vals))
}

/// Lokale Zeile: Daten, HLC und Änderungsnummer.
type LocalRow = (Map<String, Value>, String, i64);

fn read_row(
    conn: &Connection,
    table: &str,
    cols: &[String],
    keys: &[&str],
    pk: &[Value],
) -> Result<Option<LocalRow>, CoreError> {
    let sql = format!(
        "SELECT {}, hlc, lseq FROM {table} WHERE {}",
        cols.join(", "),
        where_keys(keys, 1)
    );
    Ok(conn
        .query_row(&sql, params_from_iter(pk.iter().map(to_sql)), |r| {
            let mut m = Map::new();
            for (i, c) in cols.iter().enumerate() {
                m.insert(c.clone(), to_json(r.get::<_, SqlValue>(i)?));
            }
            Ok((
                m,
                r.get::<_, String>(cols.len())?,
                r.get::<_, i64>(cols.len() + 1)?,
            ))
        })
        .optional()?)
}

fn json_text(m: &Map<String, Value>) -> String {
    Value::Object(m.clone()).to_string()
}

fn now() -> String {
    crate::timestamp::now()
}

#[allow(clippy::too_many_arguments)]
fn note(
    conn: &Connection,
    kind: ConflictKind,
    table: &str,
    pk: &str,
    local: Option<String>,
    remote: Option<String>,
    local_hlc: Option<&str>,
    remote_hlc: Option<&str>,
    remote_origin: Option<&str>,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO sync_conflict(kind, tbl, pk, local, remote, local_hlc, remote_hlc, remote_origin, created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(kind, tbl, pk) DO UPDATE SET local = excluded.local, remote = excluded.remote,
            local_hlc = excluded.local_hlc, remote_hlc = excluded.remote_hlc,
            remote_origin = excluded.remote_origin, created = excluded.created, dismissed = 0",
        params![
            kind.as_str(),
            table,
            pk,
            local,
            remote,
            local_hlc,
            remote_hlc,
            remote_origin,
            now()
        ],
    )?;
    Ok(())
}

fn insert_row(conn: &Connection, rc: &RowChange) -> rusqlite::Result<usize> {
    let cols: Vec<&String> = rc.data.keys().collect();
    let names: Vec<String> = cols.iter().map(|c| c.to_string()).collect();
    let marks: Vec<String> = (1..=cols.len() + 2).map(|i| format!("?{i}")).collect();
    let sql = format!(
        "INSERT INTO {}({}, hlc, origin) VALUES ({})",
        rc.table,
        names.join(", "),
        marks.join(", ")
    );
    let mut vals: Vec<SqlValue> = cols.iter().map(|c| to_sql(&rc.data[*c])).collect();
    vals.push(SqlValue::Text(rc.hlc.clone()));
    vals.push(SqlValue::Text(rc.origin.clone()));
    conn.execute(&sql, params_from_iter(vals))
}

fn update_row(
    conn: &Connection,
    table: &str,
    keys: &[&str],
    pk: &[Value],
    data: &Map<String, Value>,
    hlc: &str,
    origin: &str,
) -> rusqlite::Result<usize> {
    let cols: Vec<&String> = data
        .keys()
        .filter(|c| !keys.contains(&c.as_str()))
        .collect();
    let mut sets: Vec<String> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", i + 1))
        .collect();
    sets.push(format!("hlc = ?{}", cols.len() + 1));
    sets.push(format!("origin = ?{}", cols.len() + 2));
    let sql = format!(
        "UPDATE {table} SET {} WHERE {}",
        sets.join(", "),
        where_keys(keys, cols.len() + 3)
    );
    let mut vals: Vec<SqlValue> = cols.iter().map(|c| to_sql(&data[*c])).collect();
    vals.push(SqlValue::Text(hlc.into()));
    vals.push(SqlValue::Text(origin.into()));
    vals.extend(pk.iter().map(to_sql));
    conn.execute(&sql, params_from_iter(vals))
}

/// Ergänzt in einer vorhandenen Zeile die Werte aus `data`, die von `local` abweichen, ohne ihre
/// Version (`hlc`, `origin`) zu ändern (H1: dieselbe Änderung, früher ohne damals unbekannte
/// Spalten übernommen). Die Zeile bekommt eine neue Änderungsnummer, damit auch weitere Partner
/// die ergänzten Werte erhalten; weil sich `lseq` ändert und `hlc` nicht, stempelt kein Trigger
/// sie als eigene Änderung.
fn fill_row(
    conn: &Connection,
    table: &str,
    keys: &[&str],
    pk: &[Value],
    data: &Map<String, Value>,
    local: &Map<String, Value>,
) -> Result<(), CoreError> {
    let cols: Vec<&String> = data
        .iter()
        .filter(|(c, v)| !keys.contains(&c.as_str()) && local.get(*c) != Some(*v))
        .map(|(c, _)| c)
        .collect();
    if cols.is_empty() {
        return Ok(());
    }
    conn.execute("UPDATE sync_counter SET n = n + 1", [])?;
    let mut sets: Vec<String> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", i + 1))
        .collect();
    sets.push("lseq = (SELECT n FROM sync_counter)".into());
    let sql = format!(
        "UPDATE {table} SET {} WHERE {}",
        sets.join(", "),
        where_keys(keys, cols.len() + 1)
    );
    let mut vals: Vec<SqlValue> = cols.iter().map(|c| to_sql(&data[*c])).collect();
    vals.extend(pk.iter().map(to_sql));
    conn.execute(&sql, params_from_iter(vals))?;
    Ok(())
}

fn is_constraint(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == ErrorCode::ConstraintViolation)
}

/// Gleich eingelesene Stundenpläne (gleiches Datum, gleiche Zeiten) zusammenlegen; verschiedene
/// als Hinweis melden. Auf beiden Geräten bleibt dieselbe Fassung (kleinste Kennung) stehen.
fn merge_timetables(conn: &Connection, rep: &mut ApplyReport) -> Result<(), CoreError> {
    let groups: Vec<String> = {
        let mut st = conn.prepare(
            // Als JSON-Liste statt mit Komma getrennt: Kennungen kommen auch von gekoppelten Geräten
            // und dürfen Kommas enthalten (Fuzzing 20.12.2026).
            "SELECT json_group_array(id) FROM (SELECT id, school_year, valid_from FROM timetable_version ORDER BY id)
             GROUP BY school_year, valid_from HAVING count(*) > 1",
        )?;
        let rows = st
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let signature = |id: &str| -> Result<(String, String), CoreError> {
        let origin: String = conn.query_row(
            "SELECT origin FROM timetable_version WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        let mut st = conn.prepare(
            "SELECT course || '|' || weekday || '|' || start || '|' || end || '|' || periods || '|' ||
                    pattern || '|' || room
             FROM timetable_slot WHERE version = ?1 ORDER BY 1",
        )?;
        let parts = st
            .query_map([id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((parts.join("\n"), origin))
    };
    for g in groups {
        let mut ids: Vec<String> = serde_json::from_str(&g)
            .map_err(|e| CoreError::Data(format!("Stundenplan-Kennungen unlesbar ({e}).")))?;
        ids.sort();
        let Some(first) = ids.first().cloned() else {
            continue;
        };
        let (keep_sig, keep_origin) = signature(&first)?;
        for other in &ids[1..] {
            let (sig, origin) = signature(other)?;
            if sig == keep_sig {
                conn.execute("DELETE FROM timetable_slot WHERE version = ?1", [other])?;
                conn.execute("DELETE FROM timetable_version WHERE id = ?1", [other])?;
                rep.deletes += 1;
            } else if origin != keep_origin {
                let pk =
                    serde_json::to_string(&[first.as_str(), other.as_str()]).unwrap_or_default();
                let added = conn.execute(
                    "INSERT OR IGNORE INTO sync_conflict(kind, tbl, pk, created)
                     VALUES ('timetable', 'timetable_version', ?1, ?2)",
                    params![pk, now()],
                )?;
                rep.notices += added as u32;
            }
        }
    }
    Ok(())
}

/// Gibt es zu dieser Stunde Einträge (Anwesenheit, Eindrücke, Markierungen, Merker, Thema)?
fn lesson_in_use(conn: &Connection, id: &str) -> Result<bool, CoreError> {
    let n: i64 = conn.query_row(
        "SELECT (SELECT count(*) FROM attendance WHERE lesson = ?1)
              + (SELECT count(*) FROM impression WHERE lesson = ?1)
              + (SELECT count(*) FROM quick_mark WHERE lesson = ?1)
              + (SELECT count(*) FROM lesson_mark WHERE lesson = ?1)
              + (SELECT count(*) FROM lesson WHERE id = ?1 AND topic <> '')",
        [id],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// Einträge, deren übergeordneter Eintrag fehlt, entfernen (z. B. Stunde einer Lerngruppe, die
/// auf dem anderen Gerät gelöscht wurde). Jede Entfernung wird als Hinweis vermerkt.
fn remove_orphans(conn: &Connection, rep: &mut ApplyReport) -> Result<(), CoreError> {
    for _ in 0..20 {
        let bad: Vec<(String, Option<i64>)> = {
            let mut st = conn.prepare("PRAGMA foreign_key_check")?;
            let rows = st
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        if bad.is_empty() {
            return Ok(());
        }
        for (table, rowid) in bad {
            let (Ok(_), Some(rowid)) = (key_cols(&table), rowid) else {
                return Err(CoreError::Data(format!(
                    "Verweisfehler in „{table}“ nach dem Abgleich."
                )));
            };
            drop_orphan(conn, &table, rowid, rep)?;
        }
    }
    Err(invalid(
        "Verweisfehler nach dem Abgleich ließen sich nicht auflösen.",
    ))
}

/// Tabellen ohne Fremdschlüssel (Bedingung für „übergeordneter Eintrag fehlt“). Ohne diese Prüfung
/// blieben z. B. Gesprächsnotizen zu einer Person, die das andere Gerät nach Löschfrist entfernt
/// hat, für immer liegen.
const SOFT_ORPHANS: &[(&str, &str)] = &[
    (
        "person_note",
        "person NOT IN (SELECT id FROM person) OR course NOT IN (SELECT id FROM course)",
    ),
    (
        "grade_flag",
        "person NOT IN (SELECT id FROM person) OR course NOT IN (SELECT id FROM course)",
    ),
    ("retention_hold", "person NOT IN (SELECT id FROM person)"),
    (
        "membership_pause",
        "person NOT IN (SELECT id FROM person) OR course NOT IN (SELECT id FROM course)",
    ),
    ("checklist", "course NOT IN (SELECT id FROM course)"),
    (
        "check_mark",
        "person NOT IN (SELECT id FROM person) OR checklist NOT IN (SELECT id FROM checklist)",
    ),
    ("lesson_mark", "lesson NOT IN (SELECT id FROM lesson)"),
    ("member_gap", "course NOT IN (SELECT id FROM course)"),
];

/// Übergeordnete Einträge einer Zeile: Fremdschlüssel und die Verweise der Tabellen ohne
/// Fremdschlüssel (`SOFT_ORPHANS`). Ergebnis: (Tabelle, Schlüssel wie in `tombstone.pk`, rowid).
fn parents(
    conn: &Connection,
    table: &str,
    rowid: i64,
) -> Result<Vec<(String, String, i64)>, CoreError> {
    let mut links: Vec<(String, String, String)> = {
        let mut st = conn.prepare(&format!("PRAGMA foreign_key_list({table})"))?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?
                        .unwrap_or_else(|| "id".into()),
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    if SOFT_ORPHANS.iter().any(|(t, _)| *t == table) {
        for c in ["person", "course", "checklist", "lesson"] {
            if columns(conn, table)?.iter().any(|x| x == c) {
                links.push((c.into(), c.into(), "id".into()));
            }
        }
    }
    let mut out = Vec::new();
    for (parent, from, to) in links {
        let found: Option<(String, i64)> = conn
            .query_row(
                &format!(
                    "SELECT json_array(p.{to}), p.rowid FROM {table} c JOIN {parent} p ON p.{to} = c.{from}
                     WHERE c.rowid = ?1"
                ),
                [rowid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((pk, prow)) = found {
            out.push((parent, pk, prow));
        }
    }
    Ok(out)
}

/// Löschungen des anderen Geräts, die hier nicht gelten dürfen, weil darunter seit dem letzten
/// Abgleich etwas eingetragen wurde (z. B. Lerngruppe am PC gelöscht, am iPad offline noch Noten
/// eingetragen). Geschützt sind die übergeordneten Einträge dieser Änderungen und, wenn darunter
/// eine Lerngruppe oder Person ist, alles im Paket Gelöschte, das an ihr hängt. Ohne diesen Schutz
/// entfernte `remove_orphans` die neuen Einträge als verwaist.
///
/// Die auslösenden eigenen Änderungen werden neu versioniert: Das andere Gerät hat sie vielleicht
/// schon bekommen und als verwaist verworfen, dann bekommt es sie so mit dem Bestand erneut.
/// `sent` ist der Stand vor der Bestätigung in diesem Paket (die Löschung kann vor dem Empfang
/// der Änderung entstanden sein).
fn protected_by_local_changes(
    conn: &Connection,
    pkg: &Package,
    sent: i64,
) -> Result<HashSet<(String, String)>, CoreError> {
    let doomed: HashSet<(String, String)> = pkg
        .tombstones
        .iter()
        .map(|t| (t.table.clone(), t.pk.clone()))
        .collect();
    let mut out = HashSet::new();
    if !doomed
        .iter()
        .any(|(t, _)| matches!(t.as_str(), "course" | "person"))
    {
        // Nur Lerngruppen und Personen ziehen ganze Bestände mit; Stunden schützt `lesson_in_use`
        return Ok(out);
    }
    // Alle Vorfahren einer Zeile (rowid) einsammeln
    let walk =
        |table: &str, rowid: i64, acc: &mut Vec<(String, String)>| -> Result<(), CoreError> {
            let mut stack = vec![(table.to_string(), rowid)];
            let mut seen = HashSet::new();
            while let Some((t, r)) = stack.pop() {
                for (pt, pk, prow) in parents(conn, &t, r)? {
                    if seen.insert((pt.clone(), pk.clone())) {
                        acc.push((pt.clone(), pk));
                        stack.push((pt, prow));
                    }
                }
            }
            Ok(())
        };
    let mut retouch: Vec<(&str, i64)> = Vec::new();
    for (table, _) in SYNC_TABLES {
        let rowids: Vec<i64> = {
            let mut st = conn.prepare(&format!(
                "SELECT rowid FROM {table} WHERE lseq > ?1 AND origin <> ?2"
            ))?;
            let rows = st
                .query_map(params![sent, pkg.from], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for rowid in rowids {
            let mut acc = Vec::new();
            walk(table, rowid, &mut acc)?;
            let mut hit = false;
            for a in acc {
                if doomed.contains(&a) {
                    out.insert(a);
                    hit = true;
                }
            }
            if hit {
                retouch.push((table, rowid));
            }
        }
    }
    for (table, rowid) in retouch {
        conn.execute(
            &format!("UPDATE {table} SET hlc = hlc WHERE rowid = ?1"),
            [rowid],
        )?;
    }
    let roots: HashSet<(String, String)> = out
        .iter()
        .filter(|(t, _)| matches!(t.as_str(), "course" | "person"))
        .cloned()
        .collect();
    if roots.is_empty() {
        return Ok(out);
    }
    // Im Paket Gelöschtes, das an einer geschützten Lerngruppe oder Person hängt
    for t in &pkg.tombstones {
        let Ok(keys) = key_cols(&t.table) else {
            continue;
        };
        let Ok(pkv) = serde_json::from_str::<Vec<Value>>(&t.pk) else {
            continue;
        };
        if pkv.len() != keys.len() {
            continue;
        }
        let rowid: Option<i64> = conn
            .query_row(
                &format!(
                    "SELECT rowid FROM {} WHERE {}",
                    t.table,
                    where_keys(keys, 1)
                ),
                params_from_iter(pkv.iter().map(to_sql)),
                |r| r.get(0),
            )
            .optional()?;
        let Some(rowid) = rowid else { continue };
        let mut acc = Vec::new();
        walk(&t.table, rowid, &mut acc)?;
        if acc.iter().any(|a| roots.contains(a)) {
            out.insert((t.table.clone(), t.pk.clone()));
            for a in acc {
                if doomed.contains(&a) {
                    out.insert(a);
                }
            }
        }
    }
    Ok(out)
}

fn remove_soft_orphans(conn: &Connection, rep: &mut ApplyReport) -> Result<(), CoreError> {
    for (table, cond) in SOFT_ORPHANS {
        let rowids: Vec<i64> = {
            let mut st = conn.prepare(&format!("SELECT rowid FROM {table} WHERE {cond}"))?;
            let rows = st
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for rowid in rowids {
            drop_orphan(conn, table, rowid, rep)?;
        }
    }
    Ok(())
}

/// Eine verwaiste Zeile entfernen, ohne Löschmarke weiterzugeben, und als Hinweis vermerken.
fn drop_orphan(
    conn: &Connection,
    table: &str,
    rowid: i64,
    rep: &mut ApplyReport,
) -> Result<(), CoreError> {
    let keys = key_cols(table)?;
    {
        {
            let pk: Option<String> = conn
                .query_row(
                    &format!("SELECT {} FROM {table} WHERE rowid = ?1", syncmeta_pk(keys)),
                    [rowid],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(pk) = pk else { return Ok(()) };
            let had_tomb: bool = conn
                .query_row(
                    "SELECT 1 FROM tombstone WHERE tbl = ?1 AND pk = ?2",
                    params![table, pk],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            conn.execute(&format!("DELETE FROM {table} WHERE rowid = ?1"), [rowid])?;
            // Nur hier aufräumen, keine Löschmarke weitergeben: Jedes Gerät räumt selbst auf,
            // sobald die übergeordnete Löschung bei ihm ankommt. Sonst löschte die Marke den
            // Eintrag auch dort, wo die übergeordnete Stunde erhalten bleibt.
            if !had_tomb {
                conn.execute(
                    "DELETE FROM tombstone WHERE tbl = ?1 AND pk = ?2",
                    params![table, pk],
                )?;
            }
            note(
                conn,
                ConflictKind::Orphan,
                table,
                &pk,
                None,
                None,
                None,
                None,
                None,
            )?;
            rep.notices += 1;
        }
    }
    Ok(())
}

/// Kennung einer gelöschten Person als JSON-Wert (`"<uuid>"`), nur wenn sie eine UUID in der
/// üblichen Schreibweise ist (so legt NoKuS Personen an).
fn person_token(id: &str) -> Option<String> {
    let parsed = uuid::Uuid::parse_str(id).ok()?;
    (parsed.hyphenated().to_string() == id).then(|| format!("\"{id}\""))
}

fn syncmeta_pk(keys: &[&str]) -> String {
    format!("json_array({})", keys.join(", "))
}

/// Stand der eingespielten Sicherung (Änderungsnummer, HLC); (0, "") ohne Wiederherstellung.
fn restore_marks(conn: &Connection) -> Result<(i64, String), CoreError> {
    let get = |k: &str| -> Result<Option<String>, CoreError> {
        Ok(conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [k], |r| r.get(0))
            .optional()?)
    };
    Ok((
        get("restored_seq")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        get("restored_hlc")?.unwrap_or_default(),
    ))
}

/// (bestätigte eigene Nummer, übernommene Nummer des Partners)
fn peer_marks(conn: &Connection, peer: &str) -> Result<(i64, i64), CoreError> {
    Ok(conn
        .query_row(
            "SELECT sent_seq, recv_seq FROM sync_peer WHERE device = ?1",
            [peer],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or_default())
}

// ---------------------------------------------------------------- Abgleich

impl Store {
    /// Paket mit allem, was `peer` noch nicht bestätigt hat.
    pub fn export_changes(&self, peer: &str) -> Result<Package, CoreError> {
        let conn = self.conn();
        let me = self.device_id()?;
        if peer == me {
            return Err(invalid("Ein Gerät kann sich nicht selbst abgleichen."));
        }
        let (sent, received) = peer_marks(conn, peer)?;
        let upto = syncmeta::max_hlc(conn)?.unwrap_or_default();
        let upto_seq = syncmeta::current_seq(conn)?;
        let disputes: HashMap<(String, String), String> = {
            let mut st = conn.prepare(
                "SELECT tbl, pk, remote_hlc FROM sync_conflict
                 WHERE kind = 'grade' AND dismissed = 0 AND remote_hlc IS NOT NULL",
            )?;
            let rows = st
                .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
                .collect::<Result<HashMap<_, _>, _>>()?;
            rows
        };
        let mut rows = Vec::new();
        for (table, _) in SYNC_TABLES {
            let cols = columns(conn, table)?;
            let sql = format!(
                "SELECT {}, hlc, origin, lseq FROM {table}
                 WHERE lseq > ?1 AND lseq <= ?2 AND origin <> ?3 ORDER BY lseq",
                cols.join(", ")
            );
            let mut st = conn.prepare(&sql)?;
            let found = st.query_map(params![sent, upto_seq, peer], |r| {
                let mut data = Map::new();
                for (i, c) in cols.iter().enumerate() {
                    data.insert(c.clone(), to_json(r.get::<_, SqlValue>(i)?));
                }
                Ok(RowChange {
                    table: (*table).to_string(),
                    hlc: r.get(cols.len())?,
                    origin: r.get(cols.len() + 1)?,
                    seq: r.get(cols.len() + 2)?,
                    data,
                    disputed: None,
                })
            })?;
            let keys = key_cols(table)?;
            for row in found {
                let mut row = row?;
                if local_only(table, &row.data) {
                    continue;
                }
                if !disputes.is_empty() && DECIDE_TABLES.contains(table) {
                    let (pk, _) = pk_of(keys, &row.data)?;
                    row.disputed = disputes.get(&((*table).to_string(), pk)).cloned();
                }
                rows.push(row);
            }
        }
        let mut st = conn.prepare(
            "SELECT tbl, pk, hlc, origin FROM tombstone
             WHERE lseq > ?1 AND lseq <= ?2 AND origin <> ?3 ORDER BY lseq",
        )?;
        let tombstones = st
            .query_map(params![sent, upto_seq, peer], |r| {
                Ok(Tombstone {
                    table: r.get(0)?,
                    pk: r.get(1)?,
                    hlc: r.get(2)?,
                    origin: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Package {
            format: PACKAGE_FORMAT,
            schema: SCHEMA_VERSION,
            compat: SYNC_COMPAT,
            from: me,
            to: peer.to_string(),
            upto,
            upto_seq,
            ack_seq: received,
            base_seq: sent,
            old_hlc: restore_marks(conn)?.1,
            issued: self.issue_stamp()?,
            rows,
            tombstones,
        })
    }

    /// Getrennt eingerichtet? Schuljahre und Lerngruppen mit derselben Bezeichnung bekommen
    /// überall dieselbe Kennung und fließen zusammen. Kommt aber ein Schuljahr an, das hier
    /// unbekannt ist und sich mit einem eigenen überschneidet, gäbe es zwei. Ein späteres
    /// Schuljahr (z. B. 2027/28 auf dem anderen Gerät angelegt) überschneidet sich nicht und kommt durch.
    fn refuse_separate_setup(&self, pkg: &Package) -> Result<(), CoreError> {
        let text = |r: &RowChange, k: &str| {
            r.data
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        for r in pkg.rows.iter().filter(|r| r.table == "school_year") {
            let id = text(r, "id");
            let (start, end) = (text(r, "start"), text(r, "end"));
            if id.is_empty() || start.is_empty() || end.is_empty() {
                continue;
            }
            // Im selben Paket gelöscht: kein Hindernis
            let pk = serde_json::to_string(&[&id]).unwrap_or_default();
            if pkg
                .tombstones
                .iter()
                .any(|t| t.table == "school_year" && t.pk == pk)
            {
                continue;
            }
            let mine: Option<String> = self
                .conn()
                .query_row(
                    "SELECT label FROM school_year
                     WHERE id <> ?1 AND start <= ?3 AND end >= ?2
                       AND NOT EXISTS (SELECT 1 FROM school_year WHERE id = ?1)
                     ORDER BY start LIMIT 1",
                    params![id, start, end],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(mine) = mine {
                let theirs = text(r, "label");
                // Gleicher Name, aber andere Kennung: Ein Schuljahr wurde umbenannt (die Kennung
                // folgt dem Namen beim Anlegen, nicht beim Umbenennen). Das sonst rätselhafte
                // „„2026/27“ und „2026/27““ erklären.
                let detail = if mine.trim() == theirs.trim() {
                    format!(
                        "zwei Schuljahre „{mine}“ für denselben Zeitraum, getrennt angelegt; mindestens eins wurde später umbenannt"
                    )
                } else {
                    format!("zwei Schuljahre für denselben Zeitraum: „{mine}“ und „{theirs}“")
                };
                return Err(CoreError::SeparateSetup { detail });
            }
        }
        // Personen haben nur mit Kennung aus einer Liste eine feste ID. Von Hand angelegte
        // Namen auf beiden Geräten würden doppelt. Nur beim ersten Paket des Partners prüfen:
        // Später kann derselbe Name bewusst ein zweites Mal vorkommen.
        let (_, received) = peer_marks(self.conn(), &pkg.from)?;
        if received == 0 {
            let mut st = self.conn().prepare(
                "SELECT count(*) FROM person
                 WHERE id <> ?1 AND lower(trim(last_name)) = lower(trim(?2))
                   AND lower(trim(first_name)) = lower(trim(?3))
                   AND NOT EXISTS (SELECT 1 FROM person WHERE id = ?1)",
            )?;
            let mut twins = 0;
            for r in pkg.rows.iter().filter(|r| r.table == "person") {
                let n: i64 = st.query_row(
                    params![text(r, "id"), text(r, "last_name"), text(r, "first_name")],
                    |row| row.get(0),
                )?;
                if n > 0 {
                    twins += 1;
                }
            }
            if twins > 0 {
                return Err(CoreError::SeparateSetup {
                    detail: if twins == 1 {
                        "eine Person ist auf beiden Geräten eigens angelegt".into()
                    } else {
                        format!("{twins} Personen sind auf beiden Geräten eigens angelegt")
                    },
                });
            }
        }
        Ok(())
    }

    /// Paket prüfen, ohne etwas zu ändern: Fassung und Datenstand, Empfänger und Absender,
    /// Paketstempel (plausibel und neuer als das zuletzt übernommene Paket), Bestätigung und
    /// getrennte Einrichtung. Die Abgleichwege rufen das nach dem Öffnen und **vor** der Sicherung
    /// „vor dem Abgleich“ auf: Ein Paket, das ohnehin abgelehnt wird, überschreibt sie so nicht
    /// (Gegenprüfung 14.12.2026, M2/F2). `apply_changes` prüft dasselbe noch einmal.
    ///
    /// Ein Paket, das nicht neuer ist als das zuletzt übernommene, ergibt
    /// `CoreError::StalePackage`; der Ordner-Weg überspringt es dann still.
    pub fn check_package(&self, pkg: &Package) -> Result<(), CoreError> {
        let me = self.device_id()?;
        if pkg.format != PACKAGE_FORMAT {
            return Err(invalid(
                "Das Abgleichpaket stammt aus einer anderen NoKuS-Version. Bitte beide Geräte aktualisieren.",
            ));
        }
        // Verschiedene Schemafassungen gleichen ab, solange die Verträglichkeit gleich ist (H1)
        if pkg.compat != SYNC_COMPAT {
            // Klar sagen, welches Gerät die ältere Fassung hat; bis dahin bleibt alles erhalten
            let which = if pkg.compat > SYNC_COMPAT {
                "Dieses Gerät hat eine ältere Fassung von NoKuS als das andere. Bitte NoKuS hier aktualisieren"
            } else {
                "Das andere Gerät hat eine ältere Fassung von NoKuS. Bitte NoKuS dort aktualisieren"
            };
            return Err(CoreError::Data(format!(
                "Abgleich angehalten: {which} (Datenstand dort {}, hier {}). Bis dahin bleiben alle Einträge auf beiden Geräten erhalten und werden danach abgeglichen.",
                pkg.schema, SCHEMA_VERSION
            )));
        }
        if pkg.to != me {
            return Err(invalid(
                "Das Abgleichpaket ist für ein anderes Gerät bestimmt.",
            ));
        }
        if pkg.from == me {
            return Err(invalid("Das Abgleichpaket stammt von diesem Gerät."));
        }
        // Paketstempel: lesbar und höchstens einen Tag vor der eigenen Uhr. Er kommt von der Uhr
        // des Absenders (die unplausible Versionen nie übernimmt); liegt er weiter voraus, geht
        // dessen Uhr falsch. Übernommen würde er als „zuletzt übernommen“ und sperrte jedes
        // spätere Paket. Zeilen, Löschmarken und `upto` prüft `apply_changes` einzeln (F1).
        if !syncmeta::plausible_hlc(&pkg.issued) {
            return Err(CoreError::Data(
                "Abgleich angehalten: Die Uhr des anderen Geräts geht mehr als einen Tag vor (oder das Paket ist beschädigt). Bitte Datum und Uhrzeit auf beiden Geräten prüfen.".into(),
            ));
        }
        // Wieder eingespieltes altes Paket (z. B. eine aufbewahrte Datei im Ordner): nicht
        // übernehmen (Sicherheitsprüfung 14.12.2026, X-82902f9ed1). Dasselbe Paket ein zweites
        // Mal bringt nichts Neues.
        let last_issued: String = self
            .conn()
            .query_row(
                "SELECT recv_issued FROM sync_peer WHERE device = ?1",
                [&pkg.from],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        if pkg.issued <= last_issued {
            return Err(CoreError::StalePackage);
        }
        let own_seq = syncmeta::current_seq(self.conn())?;
        if pkg.ack_seq < 0 || pkg.ack_seq > own_seq.saturating_add(MAX_ACK_AHEAD) {
            return Err(invalid(
                "Das Abgleichpaket bestätigt Änderungen, die es auf diesem Gerät nie gab.",
            ));
        }
        // Nur bekannte Tabellen (auch bei Zeilen, die wegen ihrer Version zurückgestellt würden).
        // Ein Gerät mit neuerer Fassung darf Tabellen schicken, die es hier noch nicht gibt; sie
        // werden zurückgestellt (`apply_changes`).
        if pkg.schema <= SCHEMA_VERSION {
            for t in pkg
                .rows
                .iter()
                .map(|r| r.table.as_str())
                .chain(pkg.tombstones.iter().map(|t| t.table.as_str()))
            {
                key_cols(t)?;
            }
        }
        // Getrennt eingerichtet? Dann nichts übernehmen, sonst gäbe es alles doppelt.
        self.refuse_separate_setup(pkg)
    }

    /// Paket eines anderen Geräts übernehmen.
    ///
    /// Zeilen und Löschmarken mit unplausibler Zeitangabe (unlesbar oder mehr als einen Tag vor
    /// der eigenen Uhr) werden einzeln zurückgestellt, nicht das ganze Paket abgelehnt
    /// (Gegenprüfung 14.12.2026, F1): Sie würden sonst gegen jede spätere Änderung gewinnen.
    /// Zurückgestellt heißt: nicht übernommen und das Paket nicht bestätigt, wie bei einer Lücke.
    /// Der Absender schickt dann alles noch einmal; was schon übernommen ist, bleibt gleich (gleiche
    /// Version wird übersprungen). Sobald er die Einträge neu gestempelt hat (beim nächsten
    /// Öffnen), kommen sie mit gültiger Version an. Ein unplausibles `upto` wird nur nicht in die
    /// Uhr übernommen.
    pub fn apply_changes(&mut self, pkg: &Package) -> Result<ApplyReport, CoreError> {
        self.check_package(pkg)?;
        let mut rep = ApplyReport::default();
        let rows: Vec<&RowChange> = pkg
            .rows
            .iter()
            .filter(|r| syncmeta::plausible_hlc(&r.hlc))
            .collect();
        let tombstones: Vec<&Tombstone> = pkg
            .tombstones
            .iter()
            .filter(|t| syncmeta::plausible_hlc(&t.hlc))
            .collect();
        rep.held_back =
            (pkg.rows.len() - rows.len() + pkg.tombstones.len() - tombstones.len()) as u32;
        // Uhr nachziehen, damit spätere eigene Änderungen neuer sind als alles Empfangene
        // (`observe` übergeht ohnehin, was nicht plausibel ist)
        let newest = rows
            .iter()
            .map(|r| r.hlc.as_str())
            .chain(tombstones.iter().map(|t| t.hlc.as_str()))
            .chain(std::iter::once(pkg.upto.as_str()).filter(|u| syncmeta::plausible_hlc(u)))
            .max()
            .unwrap_or("")
            .to_string();
        self.observe_hlc(&newest);
        let me = self.device_id()?;

        // Absender mit neuerer Fassung (H1, Entscheidung 19.12.2026): Was dieses Gerät kennt, wird
        // übernommen; unbekannte Tabellen und Spalten werden zurückgestellt und das Paket dann
        // nicht bestätigt. Nach dem Update hier schickt der Absender alles noch einmal, und
        // Zeilen, die schon mit gleicher Version da sind, bekommen die fehlenden Werte ergänzt.
        let newer = pkg.schema > SCHEMA_VERSION;
        rep.newer_peer = newer;
        let mut known: HashMap<String, Vec<String>> = HashMap::new();
        let mut prepared: Vec<Cow<RowChange>> = Vec::with_capacity(rows.len());
        for rc in rows {
            if key_cols(&rc.table).is_err() {
                // `check_package` lässt unbekannte Tabellen nur von einer neueren Fassung zu
                rep.newer_skipped += 1;
                continue;
            }
            if !known.contains_key(&rc.table) {
                known.insert(rc.table.clone(), columns(self.conn(), &rc.table)?);
            }
            let cols = &known[&rc.table];
            let mut r: Cow<RowChange> = Cow::Borrowed(rc);
            if newer && rc.data.keys().any(|k| !cols.contains(k)) {
                r.to_mut().data.retain(|k, _| cols.contains(k));
                rep.newer_skipped += 1;
            }
            // Zeitpunkte von einem Gerät mit Fassung 27 oder älter ins Standardformat (M6), sonst
            // gälte die Zeile als geändert und stünde hier im alten Format
            if crate::timestamp::has_timestamps(&rc.table) {
                let mut data = r.data.clone();
                if crate::timestamp::normalize_row(&rc.table, &mut data) {
                    r.to_mut().data = data;
                }
            }
            prepared.push(r);
        }
        let tombstones: Vec<&Tombstone> = tombstones
            .into_iter()
            .filter(|t| {
                let ok = key_cols(&t.table).is_ok();
                if !ok {
                    rep.newer_skipped += 1;
                }
                ok
            })
            .collect();

        let tx = self.conn_mut().transaction()?;
        tx.execute_batch("PRAGMA defer_foreign_keys = ON;")?;
        tx.execute(
            "INSERT OR IGNORE INTO sync_peer(device) VALUES (?1)",
            [&pkg.from],
        )?;
        let (sent_raw_before, _) = peer_marks(&tx, &pkg.from)?;
        // Aus einer Sicherung wiederhergestellt: Was aus der Sicherung stammt, ist kein Stand,
        // den dieses Gerät gerade geändert hat. Sonst würde es Löschungen des Partners abweisen
        // und Noten als Konflikte melden.
        let (base_seq, _) = restore_marks(&tx)?;
        let sent_before = sent_raw_before.max(base_seq);
        // Bestätigt werden kann nur, was dieses Gerät vergeben hat. Etwas darüber liegt die
        // Bestätigung nur nach einem zurückgeholten älteren Stand, dessen Zähler nicht übernommen
        // werden konnte (`folder::restore_snapshot` übernimmt ihn sonst); dann den Zähler
        // nachziehen, sonst gälten neue Änderungen als bestätigt. Weit darüber hinaus nie: Das
        // zöge den Zähler bis zum Überlauf und hielte den Abgleich an (Sicherheitsprüfung
        // 14.12.2026, F-1765fa7c3c).
        // (geprüft oben, vor jeder Änderung)
        let ack_seq = pkg.ack_seq;
        tx.execute("UPDATE sync_counter SET n = max(n, ?1)", [ack_seq])?;
        // Bestätigung zuerst: Was der Absender schon von hier hat, ist kein Konflikt.
        tx.execute(
            "UPDATE sync_peer SET sent_seq = max(sent_seq, ?2) WHERE device = ?1",
            params![pkg.from, ack_seq],
        )?;
        let (sent, received) = peer_marks(&tx, &pkg.from)?;
        let sent = sent.max(base_seq);
        let mut cache: HashMap<String, Vec<String>> = HashMap::new();

        for rc in prepared.iter().map(|c| c.as_ref()) {
            if local_only(&rc.table, &rc.data) {
                continue;
            }
            // Alte Kopie aus einer beim Absender eingespielten Sicherung (keine neue Änderung)
            let stale = !pkg.old_hlc.is_empty() && rc.hlc <= pkg.old_hlc;
            let keys = key_cols(&rc.table)?;
            if !cache.contains_key(&rc.table) {
                cache.insert(rc.table.clone(), columns(&tx, &rc.table)?);
            }
            let cols = &cache[&rc.table];
            if rc.data.keys().any(|k| !cols.contains(k)) {
                return Err(CoreError::Data(format!(
                    "Unbekannte Spalte in „{}“ im Abgleichpaket.",
                    rc.table
                )));
            }
            let (pk, pkv) = pk_of(keys, &rc.data)?;
            match read_row(&tx, &rc.table, cols, keys, &pkv)? {
                None if rc.disputed.is_some() => rep.older += 1,
                None => {
                    let tomb: Option<(String, i64)> = tx
                        .query_row(
                            "SELECT hlc, lseq FROM tombstone WHERE tbl = ?1 AND pk = ?2",
                            params![rc.table, pk],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    // Hier gelöscht, dort nur noch der Stand der Sicherung: Die Löschung gilt
                    if stale && tomb.is_some() {
                        rep.older += 1;
                        continue;
                    }
                    // Löschung hier ist neuer als der ankommende Stand: Ein älterer Stand, z. B. über
                    // ein drittes Gerät weitergereicht, holt sie nicht zurück (Abgleich-Simulation
                    // 14.12.2026). Eine gleichzeitige eigene Änderung beim Absender geht trotzdem
                    // nicht verloren: Er stempelt sie beim Empfang der Löschung neu, sie kommt dann
                    // mit neuerem Zeitstempel und gewinnt.
                    if let Some((th, _)) = &tomb {
                        if rc.hlc <= *th {
                            rep.older += 1;
                            continue;
                        }
                    }
                    match insert_row(&tx, rc) {
                        Ok(_) => {
                            rep.rows += 1;
                            if let Some((th, _)) = tomb.filter(|(_, ts)| *ts > sent_before) {
                                note(
                                    &tx,
                                    ConflictKind::DeletedHereChangedThere,
                                    &rc.table,
                                    &pk,
                                    None,
                                    Some(json_text(&rc.data)),
                                    Some(&th),
                                    Some(&rc.hlc),
                                    Some(&rc.origin),
                                )?;
                                rep.notices += 1;
                            }
                        }
                        Err(e) if is_constraint(&e) => {
                            note(
                                &tx,
                                ConflictKind::Duplicate,
                                &rc.table,
                                &pk,
                                None,
                                Some(json_text(&rc.data)),
                                None,
                                Some(&rc.hlc),
                                Some(&rc.origin),
                            )?;
                            rep.notices += 1;
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                Some((local, lhlc, lseq)) => {
                    let same = rc.data.iter().all(|(k, v)| local.get(k) == Some(v));
                    if let Some(h) = &rc.disputed {
                        // Gegenstück eines Konflikts beim Absender: nie übernehmen. Steht hier noch
                        // derselbe Wert wie dort im Konflikt, denselben Konflikt anlegen.
                        if !same && *h == lhlc {
                            note(
                                &tx,
                                ConflictKind::Grade,
                                &rc.table,
                                &pk,
                                Some(json_text(&local)),
                                Some(json_text(&rc.data)),
                                Some(&lhlc),
                                Some(&rc.hlc),
                                Some(&rc.origin),
                            )?;
                            rep.conflicts += 1;
                        } else {
                            rep.older += 1;
                        }
                        continue;
                    }
                    // Gleiche Version, andere Werte: Dieses Gerät hat die Zeile mit einer älteren
                    // Fassung übernommen und dabei unbekannte Spalten zurückgestellt (H1). Die
                    // fehlenden Werte ergänzen, ohne die Version zu ändern. Vor der Prüfung auf
                    // Gleichzeitigkeit: Es ist dieselbe Änderung, kein Konflikt.
                    if rc.hlc == lhlc && !same {
                        fill_row(&tx, &rc.table, keys, &pkv, &rc.data, &local)?;
                        rep.rows += 1;
                        continue;
                    }
                    // gleichzeitig: hier geändert, ohne dass der Partner es bestätigt hat, und dort
                    // geändert, ohne dass es hier schon angekommen war – unabhängig davon, wer zuerst war
                    let concurrent = lseq > sent && rc.seq > received && !stale;
                    if !same && concurrent && DECIDE_TABLES.contains(&rc.table.as_str()) {
                        note(
                            &tx,
                            ConflictKind::Grade,
                            &rc.table,
                            &pk,
                            Some(json_text(&local)),
                            Some(json_text(&rc.data)),
                            Some(&lhlc),
                            Some(&rc.hlc),
                            Some(&rc.origin),
                        )?;
                        rep.conflicts += 1;
                        continue;
                    }
                    if rc.hlc <= lhlc {
                        rep.older += 1;
                        continue;
                    }
                    match update_row(&tx, &rc.table, keys, &pkv, &rc.data, &rc.hlc, &rc.origin) {
                        Ok(_) => {
                            if !same {
                                rep.rows += 1;
                            }
                        }
                        Err(e) if is_constraint(&e) => {
                            note(
                                &tx,
                                ConflictKind::Duplicate,
                                &rc.table,
                                &pk,
                                Some(json_text(&local)),
                                Some(json_text(&rc.data)),
                                Some(&lhlc),
                                Some(&rc.hlc),
                                Some(&rc.origin),
                            )?;
                            rep.notices += 1;
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    }
                    // Ein offener Notenkonflikt ist damit erledigt (anderes Gerät hat entschieden).
                    tx.execute(
                        "DELETE FROM sync_conflict WHERE kind = 'grade' AND tbl = ?1 AND pk = ?2",
                        params![rc.table, pk],
                    )?;
                }
            }
        }

        let mut deleted_persons: Vec<String> = Vec::new();
        let protected = protected_by_local_changes(&tx, pkg, sent_before)?;
        for &tb in &tombstones {
            let keys = key_cols(&tb.table)?;
            let pkv: Vec<Value> = serde_json::from_str(&tb.pk)
                .map_err(|_| invalid("Löschmarke im Abgleichpaket ist unlesbar."))?;
            if pkv.len() != keys.len() {
                return Err(invalid(
                    "Löschmarke im Abgleichpaket passt nicht zur Tabelle.",
                ));
            }
            if !cache.contains_key(&tb.table) {
                cache.insert(tb.table.clone(), columns(&tx, &tb.table)?);
            }
            let cols = &cache[&tb.table];
            match read_row(&tx, &tb.table, cols, keys, &pkv)? {
                Some((local, lhlc, lseq)) => {
                    // Eine Stunde, zu der es hier Einträge gibt (Fehlen, Eindrücke, Thema …), nie
                    // löschen: Das andere Gerät kannte sie nicht (z. B. offline erfasst, dort ein
                    // freier Tag eingetragen). Die Stunde bekommt eine neue Version und geht so
                    // mit dem nächsten Abgleich samt Einträgen zurück.
                    let lesson_id = (tb.table == "lesson")
                        .then(|| pkv.first().and_then(|v| v.as_str()).map(str::to_string))
                        .flatten();
                    let in_use = match &lesson_id {
                        Some(id) => lesson_in_use(&tx, id)?,
                        None => false,
                    };
                    if let (true, Some(id)) = (in_use, &lesson_id) {
                        // Stunde und Einträge neu versionieren: Sie gehen dann vollständig zurück,
                        // auch Einträge, die das andere Gerät schon als verwaist entfernt hat
                        tx.execute("UPDATE lesson SET hlc = hlc WHERE id = ?1", [id])?;
                        for t in ["attendance", "impression", "quick_mark", "lesson_mark"] {
                            tx.execute(
                                &format!("UPDATE {t} SET hlc = hlc WHERE lesson = ?1"),
                                [id],
                            )?;
                        }
                    }
                    let guarded = protected.contains(&(tb.table.clone(), tb.pk.clone()));
                    if guarded {
                        // Neu versionieren: Die Zeile geht samt Bestand zum anderen Gerät zurück
                        tx.execute(
                            &format!(
                                "UPDATE {} SET hlc = hlc WHERE {}",
                                tb.table,
                                where_keys(keys, 1)
                            ),
                            params_from_iter(pkv.iter().map(to_sql)),
                        )?;
                    }
                    // Eigene, vom Absender noch nicht bestätigte Änderung. Nur weitergereichte
                    // Stände (Ursprung ein drittes Gerät) zählen nicht: Sonst verteidigte jedes
                    // Gerät, das einen Eintrag gerade erst bekommen hat, ihn gegen die Löschung,
                    // und die Geräte liefen auseinander (Abgleich-Simulation 14.12.2026).
                    let own = lseq > sent && {
                        let origin: String = tx.query_row(
                            &format!(
                                "SELECT origin FROM {} WHERE {}",
                                tb.table,
                                where_keys(keys, 1)
                            ),
                            params_from_iter(pkv.iter().map(to_sql)),
                            |r| r.get(0),
                        )?;
                        origin == me
                    };
                    if own && !in_use && !guarded {
                        // Neu stempeln: Die Änderung ist danach überall neuer als die Löschung,
                        // jedes Gerät entscheidet gleich
                        tx.execute(
                            &format!(
                                "UPDATE {} SET hlc = hlc WHERE {}",
                                tb.table,
                                where_keys(keys, 1)
                            ),
                            params_from_iter(pkv.iter().map(to_sql)),
                        )?;
                    }
                    if own || in_use || guarded {
                        // Hier seit dem letzten Abgleich geändert: Die Änderung gewinnt.
                        note(
                            &tx,
                            ConflictKind::ChangedHereDeletedThere,
                            &tb.table,
                            &tb.pk,
                            Some(json_text(&local)),
                            None,
                            Some(&lhlc),
                            Some(&tb.hlc),
                            Some(&tb.origin),
                        )?;
                        rep.notices += 1;
                        continue;
                    }
                    // Eintrag hier neuer als die Löschung (nach ihr geändert, z. B. auf einem
                    // dritten Gerät): Eine ältere Löschung, die jetzt erst ankommt, nimmt ihn nicht
                    // mehr weg (Abgleich-Simulation 14.12.2026).
                    if tb.hlc <= lhlc {
                        rep.older += 1;
                        continue;
                    }
                    tx.execute(
                        &format!("DELETE FROM {} WHERE {}", tb.table, where_keys(keys, 1)),
                        params_from_iter(pkv.iter().map(to_sql)),
                    )?;
                    if tb.table == "person" {
                        if let Some(id) = pkv.first().and_then(|v| v.as_str()) {
                            deleted_persons.push(id.to_string());
                        }
                    }
                    tx.execute(
                        "UPDATE tombstone SET hlc = ?3, origin = ?4 WHERE tbl = ?1 AND pk = ?2",
                        params![tb.table, tb.pk, tb.hlc, tb.origin],
                    )?;
                    rep.deletes += 1;
                }
                None => {
                    tx.execute(
                        "INSERT INTO tombstone(tbl, pk, hlc, origin) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(tbl, pk) DO UPDATE SET hlc = excluded.hlc, origin = excluded.origin
                         WHERE excluded.hlc > tombstone.hlc",
                        params![tb.table, tb.pk, tb.hlc, tb.origin],
                    )?;
                }
            }
        }

        remove_orphans(&tx, &mut rep)?;
        remove_soft_orphans(&tx, &mut rep)?;
        // Gelöschte Personen: auch hier nichts von ihnen zurücklassen (Papierkorb, Konflikte mit
        // Notiztext). Verwaisungs-Hinweise mit ihrer Kennung sind keine Personendaten.
        // Nur echte Kennungen und nur als ganzer JSON-Wert ("<id>"): Eine leere oder kurze
        // Kennung vom anderen Gerät träfe sonst als Teilzeichenkette fremde Einträge
        // (Sicherheitsprüfung 14.12.2026, F-c6336808c4).
        for id in &deleted_persons {
            let Some(token) = person_token(id) else {
                continue;
            };
            tx.execute("DELETE FROM trash WHERE instr(payload, ?1) > 0", [&token])?;
            tx.execute(
                "DELETE FROM sync_conflict WHERE kind <> 'orphan'
                   AND instr(pk || coalesce(local, '') || coalesce(remote, ''), ?1) > 0",
                [&token],
            )?;
        }
        rep.persons_deleted = deleted_persons.len() as u32;
        merge_timetables(&tx, &mut rep)?;
        // Lücke (Paket beginnt nach dem, was hier angekommen ist): nicht weiter bestätigen, dann
        // schickt der Absender ab der alten Bestätigung nach. Ebenso bei zurückgestellten
        // Einträgen (F1): Er schickt sie dann erneut, neu gestempelt.
        // Ebenso, wenn Einträge einer neueren Fassung zurückgestellt wurden (H1).
        let upto = if pkg.base_seq > received || rep.held_back > 0 || rep.newer_skipped > 0 {
            received
        } else {
            pkg.upto_seq
        };
        tx.execute(
            "UPDATE sync_peer SET recv_seq = max(recv_seq, ?2), last_sync = ?3 WHERE device = ?1",
            params![pkg.from, upto, now()],
        )?;
        // Bestätigung ging zurück: Der Partner hat einen älteren Stand zurückgeholt (Stand vor dem
        // Abgleich, Sicherung). Ab seiner Bestätigung neu schicken, sonst fehlte ihm dauerhaft,
        // was er verworfen hat. Doppelt Geschicktes schadet nicht (gleiche HLC wird übersprungen).
        if ack_seq < sent_raw_before {
            tx.execute(
                "UPDATE sync_peer SET sent_seq = ?2 WHERE device = ?1",
                params![pkg.from, ack_seq],
            )?;
        }
        tx.execute(
            "UPDATE sync_peer SET recv_issued = ?2 WHERE device = ?1",
            params![pkg.from, pkg.issued],
        )?;
        tx.commit()?;
        Ok(rep)
    }

    /// Offene Einträge „Bitte entscheiden“ und Hinweise, älteste zuerst.
    pub fn sync_conflicts(&self) -> Result<Vec<SyncConflict>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT id, kind, tbl, pk, local, remote, local_hlc, remote_hlc, remote_origin, created
             FROM sync_conflict WHERE dismissed = 0 ORDER BY id",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                SyncConflict {
                    id: r.get(0)?,
                    kind: ConflictKind::Grade,
                    table: r.get(2)?,
                    pk: r.get(3)?,
                    local: r.get(4)?,
                    remote: r.get(5)?,
                    local_hlc: r.get(6)?,
                    remote_hlc: r.get(7)?,
                    remote_origin: r.get(8)?,
                    created: r.get(9)?,
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (_, kind, mut c) = row?;
            c.kind = ConflictKind::parse(&kind)
                .ok_or_else(|| CoreError::Data(format!("Unbekannte Konfliktart „{kind}“")))?;
            out.push(c);
        }
        Ok(out)
    }

    /// Notenkonflikt entscheiden: eigenen Wert behalten oder den des anderen Geräts übernehmen.
    /// Die Entscheidung wird als neue Änderung beim nächsten Abgleich weitergegeben.
    pub fn resolve_conflict(&mut self, id: i64, keep_local: bool) -> Result<(), CoreError> {
        let c = self
            .sync_conflicts()?
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| invalid("Diesen Eintrag gibt es nicht mehr."))?;
        if c.kind != ConflictKind::Grade {
            return self.dismiss_conflict(id);
        }
        let keys = key_cols(&c.table)?;
        let pkv: Vec<Value> =
            serde_json::from_str(&c.pk).map_err(|_| invalid("Schlüssel unlesbar."))?;
        let tx = self.conn_mut().transaction()?;
        if keep_local {
            tx.execute(
                &format!(
                    "UPDATE {} SET hlc = nokus_hlc(), origin = nokus_origin() WHERE {}",
                    c.table,
                    where_keys(keys, 1)
                ),
                params_from_iter(pkv.iter().map(to_sql)),
            )?;
        } else {
            let remote: Map<String, Value> = c
                .remote
                .as_deref()
                .and_then(|r| serde_json::from_str(r).ok())
                .ok_or_else(|| invalid("Wert des anderen Geräts unlesbar."))?;
            let hlc: String = tx.query_row("SELECT nokus_hlc()", [], |r| r.get(0))?;
            let origin: String = tx.query_row("SELECT nokus_origin()", [], |r| r.get(0))?;
            let changed = update_row(&tx, &c.table, keys, &pkv, &remote, &hlc, &origin)?;
            if changed == 0 {
                insert_row(
                    &tx,
                    &RowChange {
                        table: c.table.clone(),
                        hlc,
                        origin,
                        seq: 0,
                        data: remote,
                        disputed: None,
                    },
                )?;
            }
        }
        tx.execute("DELETE FROM sync_conflict WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Hinweis ausblenden (kommt für denselben Fall nicht wieder).
    pub fn dismiss_conflict(&mut self, id: i64) -> Result<(), CoreError> {
        self.conn()
            .execute("UPDATE sync_conflict SET dismissed = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Lesbare Beschreibung eines Eintrags für die Oberfläche.
    pub fn describe_conflict(&self, c: &SyncConflict) -> ConflictText {
        let parse = |s: &Option<String>| -> Map<String, Value> {
            s.as_deref()
                .and_then(|t| serde_json::from_str(t).ok())
                .unwrap_or_default()
        };
        let (local, remote) = (parse(&c.local), parse(&c.remote));
        let pkv: Vec<Value> = serde_json::from_str(&c.pk).unwrap_or_default();
        let get = |m: &Map<String, Value>, k: &str| -> String {
            match m.get(k) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Null) | None => String::new(),
                Some(v) => v.to_string(),
            }
        };
        let lookup = |sql: &str, id: &str| -> String {
            self.conn()
                .query_row(sql, [id], |r| r.get::<_, String>(0))
                .unwrap_or_default()
        };
        let person = |id: &str| {
            lookup(
                "SELECT first_name || ' ' || last_name FROM person WHERE id = ?1",
                id,
            )
        };
        let course = |id: &str| lookup("SELECT label FROM course WHERE id = ?1", id);
        let key = |i: usize| -> String {
            match pkv.get(i) {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => String::new(),
            }
        };
        let (subject, field) = match c.table.as_str() {
            "score" => (
                format!(
                    "{} · {}",
                    person(&key(1)),
                    lookup("SELECT label FROM assessment WHERE id = ?1", &key(0))
                ),
                "raw",
            ),
            "set_grade" => (
                format!(
                    "{} · {}, {}. Halbjahr",
                    person(&key(2)),
                    course(&key(0)),
                    key(1)
                ),
                "value",
            ),
            "set_part_grade" => (
                format!(
                    "{} · {}, {}. Halbjahr, {}",
                    person(&key(3)),
                    course(&key(0)),
                    key(1),
                    key(2)
                ),
                "value",
            ),
            "year_grade" => (
                format!("{} · {}, Jahresnote", person(&key(1)), course(&key(0))),
                "value",
            ),
            "membership" => (
                format!(
                    "{} · {}, Mitgliedschaft",
                    person(&get(&local, "person")),
                    course(&get(&local, "course"))
                ),
                "*membership",
            ),
            "attendance" => (
                format!(
                    "{} · Stunde am {}",
                    person(&key(1)),
                    lookup("SELECT date FROM lesson WHERE id = ?1", &key(0))
                ),
                "*attendance",
            ),
            "timetable_version" => ("Stundenplan".to_string(), ""),
            t => (table_label(t).to_string(), ""),
        };
        let value = |m: &Map<String, Value>| match field {
            "" => String::new(),
            "*membership" => {
                let to = get(m, "valid_to");
                let code = get(m, "permanent_code");
                format!(
                    "ab {}{}{}",
                    get(m, "valid_from"),
                    if to.is_empty() {
                        String::new()
                    } else {
                        format!(" bis {to}")
                    },
                    if code.is_empty() {
                        String::new()
                    } else {
                        format!(", {code}")
                    }
                )
            }
            "*attendance" => {
                let state = match get(m, "state").as_str() {
                    "absent" => "fehlt",
                    "late" => "verspätet",
                    "present" => "da",
                    s => s,
                }
                .to_string();
                let exc = match get(m, "excused").as_str() {
                    "yes" | "excused" => ", entschuldigt",
                    "no" | "unexcused" => ", unentschuldigt",
                    _ => "",
                };
                let late = get(m, "late_minutes");
                let missed = get(m, "periods_missed");
                format!(
                    "{state}{exc}{}{}",
                    if late.is_empty() || late == "0" {
                        String::new()
                    } else {
                        format!(", {late} Min.")
                    },
                    if missed.is_empty() || missed == "[]" {
                        String::new()
                    } else {
                        format!(", Stunden {missed}")
                    }
                )
            }
            f => get(m, f),
        };
        let text = match c.kind {
            ConflictKind::Grade => "Auf beiden Geräten verschieden eingetragen – bitte entscheiden.",
            ConflictKind::ChangedHereDeletedThere => {
                "Auf dem anderen Gerät gelöscht, hier geändert – die Änderung bleibt."
            }
            ConflictKind::DeletedHereChangedThere => {
                "Hier gelöscht, auf dem anderen Gerät geändert – der Eintrag ist wieder da."
            }
            ConflictKind::Orphan => {
                "Gehörte zu etwas, das auf dem anderen Gerät gelöscht wurde – entfällt."
            }
            ConflictKind::Duplicate => {
                "Gibt es hier schon mit anderer Kennung – nicht übernommen."
            }
            ConflictKind::Timetable => {
                "Ab demselben Datum auf beiden Geräten verschieden eingelesen – bitte auf einem Gerät neu einlesen."
            }
        };
        ConflictText {
            subject: if subject.trim().is_empty() || subject.starts_with(" ·") {
                table_label(&c.table).to_string()
            } else {
                subject
            },
            text: text.to_string(),
            local_value: value(&local),
            remote_value: value(&remote),
        }
    }
}

/// Lesbare Fassung eines Eintrags aus „Bitte entscheiden“.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictText {
    /// worum es geht, z. B. „Mia Beispiel · Klausur 1“
    pub subject: String,
    /// was passiert ist
    pub text: String,
    /// eigener Wert (bei Noten)
    pub local_value: String,
    /// Wert des anderen Geräts (bei Noten)
    pub remote_value: String,
}

fn table_label(t: &str) -> &'static str {
    match t {
        "school_year" => "Schuljahr",
        "period" => "Zeitraum",
        "calendar_exception" => "Kalendereintrag",
        "course" => "Lerngruppe",
        "person" => "Person",
        "membership" => "Mitgliedschaft",
        "membership_pause" => "Pause in der Lerngruppe",
        "timetable_version" | "timetable_slot" => "Stundenplan",
        "lesson" => "Stunde",
        "attendance" => "Anwesenheit",
        "impression" => "Eindruck",
        "quick_mark" => "Schnellmarkierung",
        "seat" | "seat_layout" => "Sitzplan",
        "grade_book" | "grade_node" => "Notenbuch",
        "assessment" => "Leistung",
        "score" => "Leistungswert",
        "set_grade" => "Note",
        "set_part_grade" => "Quartalsnote",
        "warning" => "Mahnung/Vermerk",
        "year_share" | "year_grade" => "Jahresnote",
        "feedback_given" => "Rückmeldung",
        "person_note" => "Gesprächsnotiz",
        "checklist" => "Häkchen-Liste",
        "check_mark" => "Häkchen",
        "grade_flag" => "Notenvermerk",
        "retention_hold" => "Löschung zurückgestellt",
        _ => "Eintrag",
    }
}

#[cfg(test)]
mod simulation;

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    struct Pair {
        _dir: tempfile::TempDir,
        a: Store,
        b: Store,
        ida: String,
        idb: String,
    }

    fn pair() -> Pair {
        let dir = tempfile::tempdir().unwrap();
        let a = Store::open(&dir.path().join("ipad.db"), &[1u8; 32]).unwrap();
        let b = Store::open(&dir.path().join("pc.db"), &[2u8; 32]).unwrap();
        let (ida, idb) = (a.device_id().unwrap(), b.device_id().unwrap());
        Pair {
            _dir: dir,
            a,
            b,
            ida,
            idb,
        }
    }

    fn send(from: &Store, to: &mut Store, to_id: &str) -> ApplyReport {
        let pkg = from.export_changes(to_id).unwrap();
        // immer über die Bytes, wie später beim Transport
        let pkg = Package::from_json(&pkg.to_json().unwrap()).unwrap();
        to.apply_changes(&pkg).unwrap()
    }

    /// Hin und zurück, zweimal (damit auch die Bestätigungen ankommen).
    fn sync(p: &mut Pair) {
        for _ in 0..2 {
            send(&p.a, &mut p.b, &p.idb);
            send(&p.b, &mut p.a, &p.ida);
        }
    }

    fn snapshot(s: &Store) -> Vec<String> {
        let mut out = Vec::new();
        for (t, keys) in SYNC_TABLES {
            let cols = columns(s.conn(), t).unwrap();
            let sql = format!(
                "SELECT {}, hlc FROM {t} ORDER BY {}",
                cols.join(", "),
                keys.join(", ")
            );
            let mut st = s.conn().prepare(&sql).unwrap();
            let rows = st
                .query_map([], |r| {
                    let mut line = format!("{t}:");
                    for i in 0..=cols.len() {
                        line.push_str(&format!("{:?}|", r.get::<_, SqlValue>(i)?));
                    }
                    Ok(line)
                })
                .unwrap();
            for r in rows {
                out.push(r.unwrap());
            }
        }
        out
    }

    fn one(s: &Store, sql: &str) -> String {
        s.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn count(s: &Store, sql: &str) -> i64 {
        s.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn with_demo() -> Pair {
        let mut p = pair();
        crate::demo::build_unmarked(&mut p.a, date!(2026 - 11 - 30)).unwrap();
        sync(&mut p);
        p
    }

    fn kinds(s: &Store) -> Vec<ConflictKind> {
        s.sync_conflicts().unwrap().iter().map(|c| c.kind).collect()
    }

    /// iPad erfasst offline Fehlen, der PC löscht dieselbe Stunde (z. B. freier Tag eingetragen):
    /// Die Stunde bleibt mit den Einträgen auf beiden Geräten erhalten.
    #[test]
    fn geloeschte_stunde_mit_eintraegen_dort_bleibt() {
        let mut p = with_demo();
        let l = one(
            &p.a,
            "SELECT id FROM lesson WHERE date > '2026-12-01' AND id NOT IN
               (SELECT lesson FROM attendance UNION SELECT lesson FROM impression)
             ORDER BY date LIMIT 1",
        );
        let lid = uuid::Uuid::parse_str(&l).unwrap();
        let person = p.a.roster(lid).unwrap().entries[0].person_id;
        p.a.cycle_attendance(lid, person, 0).unwrap();
        p.b.conn()
            .execute("DELETE FROM lesson WHERE id = ?1", [&l])
            .unwrap();
        sync(&mut p);
        for s in [&p.a, &p.b] {
            assert_eq!(
                count(s, &format!("SELECT count(*) FROM lesson WHERE id = '{l}'")),
                1
            );
            assert_eq!(
                count(
                    s,
                    &format!("SELECT count(*) FROM attendance WHERE lesson = '{l}'")
                ),
                1
            );
        }
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
    }

    #[test]
    fn zeitpunkt_ausserhalb_des_wertebereichs_im_paket() {
        // Fuzzing 20.12.2026: Ein Zeitpunkt, der in UTC über das Jahr 9999 fiele, brachte das
        // Übernehmen zum Absturz (`timestamp::format`). Er bleibt jetzt unverändert stehen.
        let mut p = with_demo();
        let id = one(&p.a, "SELECT id FROM person ORDER BY id LIMIT 1");
        let odd = "9999-12-31 23:00:00.0 -05:00:00";
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        let mut row =
            p.a.export_changes("00000000-0000-7000-8000-000000000000")
                .unwrap()
                .rows
                .into_iter()
                .find(|r| r.table == "person" && r.data["id"] == id.as_str())
                .unwrap();
        row.data.insert("created_at".into(), odd.into());
        let ms = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
        row.hlc = format!("{ms:013}-0000-{}", p.ida);
        pkg.rows = vec![row];
        p.b.apply_changes(&pkg).unwrap();
        assert_eq!(
            one(
                &p.b,
                &format!("SELECT created_at FROM person WHERE id = '{id}'")
            ),
            odd
        );
    }

    #[test]
    fn leeres_geraet_bekommt_alles() {
        let mut p = pair();
        crate::demo::build_unmarked(&mut p.a, date!(2026 - 11 - 30)).unwrap();
        let rep = send(&p.a, &mut p.b, &p.idb);
        assert!(rep.rows > 1000, "nur {} Zeilen", rep.rows);
        assert_eq!((rep.conflicts, rep.notices), (0, 0));
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        // Zurück kommt nichts: alles stammt vom iPad
        assert!(p.b.export_changes(&p.ida).unwrap().is_empty());
    }

    #[test]
    fn getrennt_eingerichtet_wird_abgelehnt() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        p.b.create_school_year(
            "Schuljahr 26/27",
            date!(2026 - 09 - 02),
            date!(2027 - 07 - 16),
            "NW",
        )
        .unwrap();
        let before = snapshot(&p.b);
        let pkg = p.a.export_changes(&p.idb).unwrap();
        let err = p.b.apply_changes(&pkg).unwrap_err();
        assert!(
            matches!(&err, CoreError::SeparateSetup { detail }
                if detail.contains("„Schuljahr 26/27“ und „2026/27“")),
            "{err}"
        );
        // Nichts übernommen, auch keine Kopplungsmarken
        assert_eq!(before, snapshot(&p.b));
        // Andersherum ebenso
        let pkg = p.b.export_changes(&p.ida).unwrap();
        assert!(matches!(
            p.a.apply_changes(&pkg),
            Err(CoreError::SeparateSetup { .. })
        ));
    }

    /// Gleicher Name nach Umbenennen: andere Kennung, also getrennt – mit verständlicher Meldung.
    #[test]
    fn gleicher_name_nach_umbenennen_wird_erklaert() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        let y =
            p.b.create_school_year(
                "Schuljahr 26/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NW",
            )
            .unwrap();
        p.b.update_school_year(
            y.id,
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            None,
        )
        .unwrap();
        let pkg = p.a.export_changes(&p.idb).unwrap();
        let err = p.b.apply_changes(&pkg).unwrap_err();
        assert!(
            matches!(&err, CoreError::SeparateSetup { detail }
                if detail.contains("umbenannt") && !detail.contains("und „2026/27“")),
            "{err}"
        );
    }

    /// Gleiche Bezeichnungen fließen zusammen; nur von Hand angelegte Namen wären doppelt.
    #[test]
    fn gleiche_bezeichnungen_fliessen_zusammen_namen_nicht() {
        use crate::setup::ImportPerson;
        let mut p = pair();
        let (start, end) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        let person = |l: &str, f: &str| ImportPerson {
            last_name: l.into(),
            first_name: f.into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        for s in [&mut p.a, &mut p.b] {
            let y = s.create_school_year("2026/27", start, end, "NW").unwrap();
            let c = s.create_course(y.id, "10c Deutsch", "", "", "").unwrap();
            s.add_people(c.id, &[person("Muster", "Anna")], start)
                .unwrap();
        }
        let before = snapshot(&p.b);
        let pkg = p.a.export_changes(&p.idb).unwrap();
        let err = p.b.apply_changes(&pkg).unwrap_err();
        assert!(
            matches!(&err, CoreError::SeparateSetup { detail } if detail.contains("eine Person")),
            "{err}"
        );
        assert!(
            !err.to_string().contains("Muster"),
            "keine Namen in der Meldung"
        );
        assert_eq!(before, snapshot(&p.b));
    }

    #[test]
    fn spaeteres_schuljahr_vom_anderen_geraet_kommt_durch() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        sync(&mut p);
        // Das nächste Schuljahr auf dem PC: überschneidet sich nicht
        p.b.create_school_year(
            "2027/28",
            date!(2027 - 08 - 01),
            date!(2028 - 07 - 31),
            "NW",
        )
        .unwrap();
        sync(&mut p);
        assert_eq!(count(&p.a, "SELECT count(*) FROM school_year"), 2);
    }

    #[test]
    fn alte_sicherung_einspielen_und_neu_koppeln() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        let y = p.a.school_years().unwrap().remove(0);
        let c =
            p.a.create_course(y.id, "9b Deutsch", "D", "9", "")
                .unwrap()
                .id;
        p.a.create_course(y.id, "8a Geschichte", "GE", "8", "")
            .unwrap();
        sync(&mut p);
        // Sicherung am PC, danach löscht das iPad eine Lerngruppe
        let bak = p._dir.path().join("sicherung.nokus");
        p.b.export_backup(&bak, "geheim-123-Probe").unwrap();
        p.a.delete_course(c).unwrap();
        sync(&mut p);
        // PC wird aus der alten Sicherung wiederhergestellt: neues Gerät, neu gekoppelt
        let db = p._dir.path().join("pc.db");
        let b = std::mem::replace(
            &mut p.b,
            Store::open(&p._dir.path().join("leer.db"), &[3u8; 32]).unwrap(),
        );
        drop(b);
        crate::backup::restore_backup(&bak, "geheim-123-Probe", &db, &[2u8; 32]).unwrap();
        p.b = Store::open(&db, &[2u8; 32]).unwrap();
        p.idb = p.b.device_id().unwrap();
        assert_eq!(count(&p.b, "SELECT count(*) FROM course"), 2);
        sync(&mut p);
        // Die Löschung gilt auf beiden Geräten, niemand muss etwas entscheiden
        assert_eq!(count(&p.a, "SELECT count(*) FROM course"), 1);
        assert_eq!(count(&p.b, "SELECT count(*) FROM course"), 1);
        assert_eq!(count(&p.a, "SELECT count(*) FROM sync_conflict"), 0);
        assert_eq!(count(&p.b, "SELECT count(*) FROM sync_conflict"), 0);
        // Danach geht es normal weiter: neue Lerngruppe am PC kommt am iPad an
        p.b.create_course(y.id, "Q1 Deutsch", "D", "Q1", "")
            .unwrap();
        sync(&mut p);
        assert_eq!(count(&p.a, "SELECT count(*) FROM course"), 2);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
    }

    #[test]
    fn nach_dem_zurueckholen_kommt_alles_wieder() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        sync(&mut p);
        // PC sichert seinen Stand, übernimmt dann eine Änderung des iPads und bestätigt sie
        let snap = p._dir.path().join("vor-abgleich.db");
        p.b.snapshot_to(&snap).unwrap();
        let y = p.a.school_years().unwrap().remove(0);
        p.a.create_course(y.id, "9b Deutsch", "D", "9", "").unwrap();
        sync(&mut p);
        assert_eq!(count(&p.b, "SELECT count(*) FROM course"), 1);
        // Zurückholen: Die Lerngruppe ist am PC wieder weg
        let db = p._dir.path().join("pc.db");
        let b = std::mem::replace(
            &mut p.b,
            Store::open(&p._dir.path().join("leer.db"), &[3u8; 32]).unwrap(),
        );
        drop(b);
        crate::folder::restore_snapshot(&db, &snap, &[2u8; 32]).unwrap();
        p.b = Store::open(&db, &[2u8; 32]).unwrap();
        assert_eq!(count(&p.b, "SELECT count(*) FROM course"), 0);
        // Abgleich wieder an: Das iPad schickt nach, was der PC verworfen hat
        sync(&mut p);
        assert_eq!(count(&p.b, "SELECT count(*) FROM course"), 1);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
    }

    #[test]
    fn bestaetigtes_wird_nicht_erneut_geschickt() {
        let mut p = with_demo();
        assert!(p.a.export_changes(&p.idb).unwrap().is_empty());
        assert!(p.b.export_changes(&p.ida).unwrap().is_empty());
        // erneutes Einspielen alter Änderungen ändert nichts
        let snap = snapshot(&p.b);
        p.a.conn()
            .execute("UPDATE sync_peer SET sent_seq = 0", [])
            .unwrap();
        let rep = send(&p.a, &mut p.b, &p.idb);
        assert_eq!(rep.rows, 0);
        assert_eq!(snap, snapshot(&p.b));
    }

    #[test]
    fn aenderungen_in_beide_richtungen() {
        let mut p = with_demo();
        p.b.conn()
            .execute(
                "UPDATE course SET obsidian_name = 'PC' WHERE label LIKE 'Q2%'",
                [],
            )
            .unwrap();
        p.a.conn()
            .execute(
                "UPDATE lesson SET topic = 'iPad' WHERE rowid = (SELECT min(rowid) FROM lesson)",
                [],
            )
            .unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert_eq!(
            one(
                &p.a,
                "SELECT obsidian_name FROM course WHERE label LIKE 'Q2%' LIMIT 1"
            ),
            "PC"
        );
        assert_eq!(
            count(&p.b, "SELECT count(*) FROM lesson WHERE topic = 'iPad'"),
            1
        );
    }

    #[test]
    fn neuere_aenderung_gewinnt_ausser_bei_noten() {
        let mut p = with_demo();
        let set = "UPDATE course SET obsidian_name = ?1 WHERE label LIKE 'Q2%'";
        p.a.conn().execute(set, ["zuerst"]).unwrap();
        p.b.conn().execute(set, ["danach"]).unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert_eq!(
            one(
                &p.a,
                "SELECT obsidian_name FROM course WHERE label LIKE 'Q2%' LIMIT 1"
            ),
            "danach"
        );
        assert!(p.a.sync_conflicts().unwrap().is_empty());
    }

    #[test]
    fn notenkonflikt_wird_vorgelegt_und_entschieden() {
        let mut p = with_demo();
        let key = one(
            &p.a,
            "SELECT assessment || '|' || person FROM score ORDER BY assessment, person LIMIT 1",
        );
        let (asm, person) = key.split_once('|').unwrap();
        let set = "UPDATE score SET raw = ?1 WHERE assessment = ?2 AND person = ?3";
        p.a.conn().execute(set, ["11", asm, person]).unwrap();
        p.b.conn().execute(set, ["7", asm, person]).unwrap();
        let rep = send(&p.a, &mut p.b, &p.idb);
        assert_eq!(rep.conflicts, 1);
        send(&p.b, &mut p.a, &p.ida);
        let raw = "SELECT raw FROM score ORDER BY assessment, person LIMIT 1";
        // beide behalten ihren Wert, beide legen vor
        assert_eq!(one(&p.a, raw), "11");
        assert_eq!(one(&p.b, raw), "7");
        let ca = p.a.sync_conflicts().unwrap();
        assert_eq!(ca.len(), 1);
        assert_eq!(ca[0].kind, ConflictKind::Grade);
        let d = p.a.describe_conflict(&ca[0]);
        assert_eq!(
            (d.local_value.as_str(), d.remote_value.as_str()),
            ("11", "7")
        );
        assert!(
            d.subject.contains(" · ") && !d.subject.starts_with(" ·"),
            "{}",
            d.subject
        );
        assert!(ca[0].remote.as_deref().unwrap().contains("\"7\""));
        assert_eq!(kinds(&p.b), vec![ConflictKind::Grade]);

        // Am PC entschieden: Wert vom iPad übernehmen
        let id = p.b.sync_conflicts().unwrap()[0].id;
        p.b.resolve_conflict(id, false).unwrap();
        assert_eq!(one(&p.b, raw), "11");
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert!(p.a.sync_conflicts().unwrap().is_empty());
        assert!(p.b.sync_conflicts().unwrap().is_empty());
    }

    #[test]
    fn eigenen_wert_behalten_setzt_sich_durch() {
        let mut p = with_demo();
        let key = one(
            &p.a,
            "SELECT assessment || '|' || person FROM score ORDER BY assessment, person LIMIT 1",
        );
        let (asm, person) = key.split_once('|').unwrap();
        let set = "UPDATE score SET raw = ?1 WHERE assessment = ?2 AND person = ?3";
        p.a.conn().execute(set, ["2", asm, person]).unwrap();
        p.b.conn().execute(set, ["4", asm, person]).unwrap();
        sync(&mut p);
        let id = p.a.sync_conflicts().unwrap()[0].id;
        p.a.resolve_conflict(id, true).unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        let raw = "SELECT raw FROM score ORDER BY assessment, person LIMIT 1";
        assert_eq!(one(&p.b, raw), "2");
        assert!(p.b.sync_conflicts().unwrap().is_empty());
        assert!(p.a.sync_conflicts().unwrap().is_empty());
    }

    #[test]
    fn notenkonflikt_unabhaengig_von_reihenfolge_und_richtung() {
        let mut p = with_demo();
        let set = "UPDATE score SET raw = ?1 WHERE rowid = (SELECT min(rowid) FROM score)";
        let raw = "SELECT raw FROM score WHERE rowid = (SELECT min(rowid) FROM score)";
        // PC zuerst, dann iPad; zuerst geht das Paket vom PC zum iPad
        p.b.conn().execute(set, ["3"]).unwrap();
        p.a.conn().execute(set, ["5"]).unwrap();
        send(&p.b, &mut p.a, &p.ida);
        send(&p.a, &mut p.b, &p.idb);
        send(&p.b, &mut p.a, &p.ida);
        assert_eq!((one(&p.a, raw), one(&p.b, raw)), ("5".into(), "3".into()));
        assert_eq!(kinds(&p.a), vec![ConflictKind::Grade]);
        assert_eq!(kinds(&p.b), vec![ConflictKind::Grade]);
        // iPad entscheidet, während vom PC noch ein altes Paket unterwegs ist
        let old_from_pc = p.b.export_changes(&p.ida).unwrap();
        let id = p.a.sync_conflicts().unwrap()[0].id;
        p.a.resolve_conflict(id, false).unwrap();
        p.a.apply_changes(&old_from_pc).unwrap();
        assert!(p.a.sync_conflicts().unwrap().is_empty());
        sync(&mut p);
        assert_eq!((one(&p.a, raw), one(&p.b, raw)), ("3".into(), "3".into()));
        assert!(p.b.sync_conflicts().unwrap().is_empty());
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
    }

    #[test]
    fn nacheinander_gesetzte_noten_sind_kein_konflikt() {
        let mut p = with_demo();
        let set = "UPDATE score SET raw = ?1 WHERE rowid = (SELECT min(rowid) FROM score)";
        p.a.conn().execute(set, ["9"]).unwrap();
        sync(&mut p);
        p.b.conn().execute(set, ["10"]).unwrap();
        sync(&mut p);
        assert!(p.a.sync_conflicts().unwrap().is_empty());
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
    }

    #[test]
    fn loeschung_wird_uebernommen() {
        let mut p = with_demo();
        let before = count(&p.b, "SELECT count(*) FROM score");
        p.a.conn()
            .execute(
                "DELETE FROM score WHERE rowid = (SELECT min(rowid) FROM score)",
                [],
            )
            .unwrap();
        sync(&mut p);
        assert_eq!(count(&p.b, "SELECT count(*) FROM score"), before - 1);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert!(p.b.sync_conflicts().unwrap().is_empty());
    }

    #[test]
    fn aenderung_gewinnt_gegen_loeschung() {
        let mut p = with_demo();
        let id = one(&p.a, "SELECT id FROM calendar_exception LIMIT 1");
        p.a.conn()
            .execute("DELETE FROM calendar_exception WHERE id = ?1", [&id])
            .unwrap();
        p.b.conn()
            .execute(
                "UPDATE calendar_exception SET label = 'geändert' WHERE id = ?1",
                [&id],
            )
            .unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert_eq!(
            count(
                &p.a,
                "SELECT count(*) FROM calendar_exception WHERE label = 'geändert'"
            ),
            1
        );
        assert_eq!(kinds(&p.a), vec![ConflictKind::DeletedHereChangedThere]);
        assert_eq!(kinds(&p.b), vec![ConflictKind::ChangedHereDeletedThere]);
        // Ausblenden
        let cid = p.a.sync_conflicts().unwrap()[0].id;
        p.a.dismiss_conflict(cid).unwrap();
        assert!(p.a.sync_conflicts().unwrap().is_empty());
    }

    /// Leere Lerngruppe mit zwei Personen auf beiden Geräten.
    fn with_course(p: &mut Pair) -> (uuid::Uuid, Vec<uuid::Uuid>) {
        let y =
            p.a.create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let c = p.a.create_course(y.id, "7c Deutsch", "", "", "").unwrap();
        let mk = |l: &str| crate::setup::ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        p.a.add_people(c.id, &[mk("Anna"), mk("Ben")], date!(2026 - 09 - 01))
            .unwrap();
        let ids =
            p.a.members(c.id, date!(2026 - 09 - 01))
                .unwrap()
                .iter()
                .map(|m| m.person_id)
                .collect();
        sync(p);
        (c.id, ids)
    }

    #[test]
    fn geloeschte_lerngruppe_mit_eintraegen_dort_bleibt() {
        let mut p = pair();
        let (c, ids) = with_course(&mut p);
        // PC löscht die (dort leere) Lerngruppe, iPad trägt offline eine Notiz ein
        p.b.delete_course(c).unwrap();
        p.a.save_person_note(None, c, ids[0], date!(2026 - 10 - 01), "Gespräch")
            .unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        for s in [&p.a, &p.b] {
            assert_eq!(
                count(s, "SELECT count(*) FROM course WHERE label = '7c Deutsch'"),
                1
            );
            assert_eq!(count(s, "SELECT count(*) FROM person_note"), 1);
            // Mitgliedschaften kommen mit zurück, sonst wäre die Notiz unsichtbar
            assert_eq!(count(s, "SELECT count(*) FROM membership"), 2);
        }
        assert!(kinds(&p.b).contains(&ConflictKind::DeletedHereChangedThere));
        assert!(kinds(&p.a).contains(&ConflictKind::ChangedHereDeletedThere));
    }

    #[test]
    fn ohne_eintraege_wird_die_loeschung_uebernommen() {
        let mut p = pair();
        let (c, _) = with_course(&mut p);
        p.b.delete_course(c).unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert_eq!(count(&p.a, "SELECT count(*) FROM course"), 0);
        assert_eq!(count(&p.a, "SELECT count(*) FROM person"), 0);
    }

    #[test]
    fn neu_koppeln_holt_geloeschtes_nicht_zurueck() {
        let mut p = pair();
        let (c, ids) = with_course(&mut p);
        // Kopplung aufheben, auf dem iPad eine Person löschen (Löschmarke später verworfen)
        p.a.unpair(&p.idb).unwrap();
        p.b.unpair(&p.ida).unwrap();
        p.a.conn()
            .execute(
                "DELETE FROM membership WHERE person = ?1",
                [ids[1].to_string()],
            )
            .unwrap();
        p.a.conn()
            .execute("DELETE FROM person WHERE id = ?1", [ids[1].to_string()])
            .unwrap();
        p.a.conn().execute("DELETE FROM tombstone", []).unwrap();
        // Neu gekoppelt: Der Stand geht weiter, nichts kommt doppelt oder als Konflikt
        let rep = send(&p.b, &mut p.a, &p.ida);
        assert_eq!(rep.rows, 0, "{rep:?}");
        assert_eq!(count(&p.a, "SELECT count(*) FROM person"), 1);
        assert!(p.a.sync_conflicts().unwrap().is_empty());
        let _ = c;
    }

    #[test]
    fn nach_personenloeschung_bleibt_drueben_nichts_liegen() {
        let mut p = pair();
        let (c, ids) = with_course(&mut p);
        let ben = ids[1].to_string();
        // Auf dem PC liegen ein Konflikt und ein Papierkorb-Eintrag mit Bens Kennung
        p.b.conn().execute(
            "INSERT INTO sync_conflict(kind, tbl, pk, local, remote, created) VALUES ('grade', 'person_note', '[\"n1\"]', ?1, NULL, '2026-10-01')",
            [format!("{{\"person\":\"{ben}\",\"text\":\"vertraulich\"}}")],
        ).unwrap();
        // iPad: Notiz offline zu Ben, die der PC nicht kennt, und Ben löschen
        p.b.save_person_note(None, c, ids[1], date!(2026 - 10 - 01), "PC-Notiz")
            .unwrap();
        let tx_persons = [&ben];
        for sql in [
            "DELETE FROM membership WHERE person = ?1",
            "DELETE FROM person WHERE id = ?1",
        ] {
            p.a.conn().execute(sql, tx_persons).unwrap();
        }
        let r = send(&p.a, &mut p.b, &p.idb);
        assert_eq!(r.persons_deleted, 0, "Notiz hier neu: Person bleibt");
        // Ohne neue Einträge wird gelöscht, samt Konflikt und Notiz
        let mut q = pair();
        let (_, ids2) = with_course(&mut q);
        let ben2 = ids2[1].to_string();
        q.b.conn().execute(
            "INSERT INTO sync_conflict(kind, tbl, pk, local, remote, created) VALUES ('grade', 'person_note', '[\"n1\"]', ?1, NULL, '2026-10-01')",
            [format!("{{\"person\":\"{ben2}\"}}")],
        ).unwrap();
        q.b.conn()
            .execute(
                "UPDATE sync_peer SET sent_seq = (SELECT n FROM sync_counter)",
                [],
            )
            .unwrap();
        for sql in [
            "DELETE FROM membership WHERE person = ?1",
            "DELETE FROM person WHERE id = ?1",
        ] {
            q.a.conn().execute(sql, [&ben2]).unwrap();
        }
        let r = send(&q.a, &mut q.b, &q.idb);
        assert_eq!(r.persons_deleted, 1);
        assert_eq!(
            count(
                &q.b,
                "SELECT count(*) FROM sync_conflict WHERE kind <> 'orphan'"
            ),
            0
        );
        assert_eq!(count(&q.b, "SELECT count(*) FROM person"), 1);
    }

    #[test]
    fn notiz_zu_geloeschter_person_verwaist() {
        let mut p = pair();
        let (c, ids) = with_course(&mut p);
        let ben = ids[1].to_string();
        // iPad löscht Ben (bestätigt), PC hatte die Löschung schon, bekommt dann eine alte Notiz
        for sql in [
            "DELETE FROM membership WHERE person = ?1",
            "DELETE FROM person WHERE id = ?1",
        ] {
            p.a.conn().execute(sql, [&ben]).unwrap();
        }
        sync(&mut p);
        p.a.conn().execute(
            "INSERT INTO person_note(id, course, person, date, text) VALUES ('n9', ?1, ?2, '2026-10-01', 'alt')",
            [c.to_string(), ben.clone()],
        ).unwrap();
        sync(&mut p);
        for s in [&p.a, &p.b] {
            assert_eq!(count(s, "SELECT count(*) FROM person_note"), 0);
        }
    }

    #[test]
    fn verwaiste_eintraege_entfallen_mit_hinweis() {
        let mut p = with_demo();
        // iPad löscht eine Leistung samt Werten, PC ändert gleichzeitig einen Wert
        let key = one(
            &p.a,
            "SELECT assessment || '|' || person FROM score LIMIT 1",
        );
        let (asm, person) = key.split_once('|').unwrap();
        p.a.conn()
            .execute("DELETE FROM score WHERE assessment = ?1", [asm])
            .unwrap();
        p.a.conn()
            .execute("DELETE FROM assessment WHERE id = ?1", [asm])
            .unwrap();
        p.b.conn()
            .execute(
                "UPDATE score SET raw = 'X13' WHERE assessment = ?1 AND person = ?2",
                [asm, person],
            )
            .unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert_eq!(
            count(&p.a, "SELECT count(*) FROM score WHERE raw = 'X13'"),
            0
        );
        let mut all = kinds(&p.a);
        all.extend(kinds(&p.b));
        assert!(all.contains(&ConflictKind::Orphan), "{all:?}");
    }

    #[test]
    fn gleicher_stundenplan_auf_beiden_geraeten_bleibt_einmal() {
        let mut p = with_demo();
        let year = p.a.school_years().unwrap()[0].id;
        let tv = p.a.timetable_versions(year).unwrap();
        let slots = tv.last().unwrap().slots.clone();
        let fresh = |v: &[crate::schedule::Slot]| -> Vec<crate::schedule::Slot> {
            v.iter()
                .cloned()
                .map(|mut s| {
                    s.id = uuid::Uuid::now_v7();
                    s
                })
                .collect()
        };
        let from = date!(2027 - 02 - 01);
        p.a.save_timetable(year, from, &fresh(&slots), "test")
            .unwrap();
        p.b.save_timetable(year, from, &fresh(&slots), "test")
            .unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert_eq!(
            count(
                &p.a,
                "SELECT count(*) FROM timetable_version WHERE valid_from = '2027-02-01'"
            ),
            1
        );
        assert!(p.a.sync_conflicts().unwrap().is_empty());

        // verschiedene Stundenpläne ab demselben Datum: Hinweis
        let from = date!(2027 - 03 - 01);
        p.a.save_timetable(year, from, &fresh(&slots), "test")
            .unwrap();
        p.b.save_timetable(year, from, &fresh(&slots[1..]), "test")
            .unwrap();
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert_eq!(kinds(&p.a), vec![ConflictKind::Timetable]);
    }

    #[test]
    fn stundenplan_kennung_mit_komma_haelt_den_abgleich_nicht_auf() {
        // Fuzzing 20.12.2026: Die Kennungen wurden an Kommas getrennt; eine Kennung mit Komma
        // aus einem Paket ließ das Übernehmen scheitern, der Abgleich blieb hängen.
        let mut p = with_demo();
        let year = p.a.school_years().unwrap()[0].id;
        let slots =
            p.a.timetable_versions(year)
                .unwrap()
                .last()
                .unwrap()
                .slots
                .clone();
        let fresh = |v: &[crate::schedule::Slot]| -> Vec<crate::schedule::Slot> {
            v.iter()
                .cloned()
                .map(|mut s| {
                    s.id = uuid::Uuid::now_v7();
                    s
                })
                .collect()
        };
        let from = date!(2027 - 02 - 01);
        p.a.save_timetable(year, from, &fresh(&slots), "test")
            .unwrap();
        p.b.save_timetable(year, from, &fresh(&slots), "test")
            .unwrap();
        let old = one(
            &p.a,
            "SELECT id FROM timetable_version WHERE valid_from = '2027-02-01'",
        );
        let odd = "zz,komma";
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        let mut renamed = 0;
        for row in &mut pkg.rows {
            for col in ["id", "version"] {
                let hit = (row.table == "timetable_version" && col == "id")
                    || (row.table == "timetable_slot" && col == "version");
                if hit && row.data.get(col).and_then(|v| v.as_str()) == Some(old.as_str()) {
                    row.data.insert(col.into(), odd.into());
                    renamed += 1;
                }
            }
        }
        assert!(renamed > 1, "Stundenplan nicht im Paket");
        p.b.apply_changes(&pkg).unwrap();
        assert_eq!(
            count(
                &p.b,
                "SELECT count(*) FROM timetable_version WHERE valid_from = '2027-02-01'"
            ),
            1
        );
    }

    #[test]
    fn falsche_pakete_werden_abgelehnt() {
        let mut p = pair();
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.to = "jemand".into();
        assert!(p.b.apply_changes(&pkg).is_err());
        // Andere Abgleich-Verträglichkeit hält an, in beide Richtungen (H1)
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.compat += 1;
        let err = p.b.apply_changes(&pkg).unwrap_err().to_string();
        assert!(err.contains("Bitte NoKuS hier aktualisieren"), "{err}");
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.compat = 0;
        let err = p.b.apply_changes(&pkg).unwrap_err().to_string();
        assert!(err.contains("Bitte NoKuS dort aktualisieren"), "{err}");
        // Gleiche oder ältere Fassung: unbekannte Tabelle bleibt ein Fehler
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.rows.push(RowChange {
            table: "ops".into(),
            hlc: "1".into(),
            origin: "x".into(),
            seq: 1,
            data: Map::new(),
            disputed: None,
        });
        assert!(p.b.apply_changes(&pkg).is_err());
        assert!(p.a.export_changes(&p.ida).is_err());
        assert!(Package::from_json(b"kein json").is_err());
    }

    #[test]
    fn schluessel_wie_in_der_loeschmarke() {
        // Schlüssel aus dem Paket muss genau so aussehen wie json_array() in den Triggern
        let p = pair();
        let sql: String =
            p.a.conn()
                .query_row("SELECT json_array('ä/\"x', 2)", [], |r| r.get(0))
                .unwrap();
        let mut m = Map::new();
        m.insert("a".into(), Value::String("ä/\"x".into()));
        m.insert("b".into(), Value::from(2));
        assert_eq!(pk_of(&["a", "b"], &m).unwrap().0, sql);
    }

    // ------------------------------------------------------------ drei Geräte

    /// iPad (a), PC (b), iPhone (c); Demo auf dem iPad, dann einmal jeder mit jedem.
    struct Three {
        _dir: tempfile::TempDir,
        s: [Store; 3],
        ids: [String; 3],
    }

    fn three() -> Three {
        let dir = tempfile::tempdir().unwrap();
        let mut s = [
            Store::open(&dir.path().join("ipad.db"), &[1u8; 32]).unwrap(),
            Store::open(&dir.path().join("pc.db"), &[2u8; 32]).unwrap(),
            Store::open(&dir.path().join("iphone.db"), &[3u8; 32]).unwrap(),
        ];
        crate::demo::build_unmarked(&mut s[0], date!(2026 - 11 - 30)).unwrap();
        let ids = [0, 1, 2].map(|i| s[i].device_id().unwrap());
        // Kopplungen eintragen (Schlüssel spielen hier keine Rolle; nötig für das Aufräumen
        // der Löschmarken, das sich nach den gekoppelten Geräten richtet)
        for (i, st) in s.iter().enumerate() {
            for (j, peer) in ids.iter().enumerate() {
                if i != j {
                    st.conn()
                        .execute(
                            "INSERT INTO sync_pairing(peer, label, key, created) VALUES (?1, 'Gerät', x'00', '')",
                            [peer],
                        )
                        .unwrap();
                }
            }
        }
        let mut t = Three { _dir: dir, s, ids };
        for (x, y) in [(0, 1), (0, 2), (1, 2)] {
            sync3(&mut t, x, y);
        }
        t
    }

    /// Abgleich zwischen zwei der drei Geräte, hin und zurück, zweimal.
    fn sync3(t: &mut Three, x: usize, y: usize) -> u32 {
        let mut conflicts = 0;
        for _ in 0..2 {
            for (from, to) in [(x, y), (y, x)] {
                let pkg = t.s[from].export_changes(&t.ids[to]).unwrap();
                let pkg = Package::from_json(&pkg.to_json().unwrap()).unwrap();
                conflicts += t.s[to].apply_changes(&pkg).unwrap().conflicts;
            }
        }
        conflicts
    }

    fn all_equal(t: &Three) {
        let a = snapshot(&t.s[0]);
        assert_eq!(a, snapshot(&t.s[1]), "iPad und PC verschieden");
        assert_eq!(a, snapshot(&t.s[2]), "iPad und iPhone verschieden");
    }

    const TOPIC: &str = "SELECT coalesce(topic, '') FROM lesson ORDER BY id LIMIT 1";
    const SET_TOPIC: &str = "UPDATE lesson SET topic = ?1 WHERE id = (SELECT min(id) FROM lesson)";

    #[test]
    fn drei_geraete_bekommen_alles() {
        let t = three();
        all_equal(&t);
        for i in 0..3 {
            for j in 0..3 {
                if i != j {
                    assert!(t.s[i].export_changes(&t.ids[j]).unwrap().is_empty());
                }
            }
        }
    }

    #[test]
    fn kette_reicht_aenderungen_weiter() {
        // iPhone ↔ iPad ↔ PC, iPhone und PC gleichen nie direkt ab
        let mut t = three();
        t.s[2].conn().execute(SET_TOPIC, ["vom iPhone"]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        // Das iPad ändert danach selbst und gleicht zuerst mit dem PC ab: Dessen Bestätigung
        // liegt dann über der Version der iPhone-Änderung (früher ging sie dadurch verloren).
        t.s[0]
            .conn()
            .execute(
                "UPDATE course SET obsidian_name = 'iPad' WHERE rowid = (SELECT min(rowid) FROM course)",
                [],
            )
            .unwrap();
        sync3(&mut t, 0, 1);
        sync3(&mut t, 0, 2);
        sync3(&mut t, 0, 1);
        assert_eq!(one(&t.s[1], TOPIC), "vom iPhone");
        sync3(&mut t, 0, 2);
        all_equal(&t);
    }

    #[test]
    fn kette_in_beide_richtungen_und_loeschung() {
        let mut t = three();
        t.s[1].conn().execute(SET_TOPIC, ["vom PC"]).unwrap();
        t.s[2]
            .conn()
            .execute("DELETE FROM person_note", [])
            .unwrap();
        t.s[2]
            .conn()
            .execute(
                "DELETE FROM attendance WHERE rowid = (SELECT min(rowid) FROM attendance)",
                [],
            )
            .unwrap();
        for _ in 0..2 {
            sync3(&mut t, 1, 0);
            sync3(&mut t, 2, 0);
        }
        all_equal(&t);
        assert_eq!(one(&t.s[2], TOPIC), "vom PC");
        // Löschmarken verschwinden erst, wenn jeder Partner sie bestätigt hat: Der PC hat noch
        // nicht mit dem iPhone abgeglichen und behält sie.
        let tomb = "SELECT count(*) FROM tombstone";
        t.s[1].purge_tombstones().unwrap();
        assert!(count(&t.s[1], tomb) > 0);
        sync3(&mut t, 1, 2);
        // Bestätigt, aber jünger als die Mindestfrist: bleiben (M8, älterer Stand beim Partner)
        for (i, s) in t.s.iter().enumerate() {
            s.purge_tombstones().unwrap();
            assert!(count(s, tomb) > 0, "Gerät {i}: zu früh entfernt");
        }
        let later = time::OffsetDateTime::now_utc().unix_timestamp()
            + (crate::folder::TOMBSTONE_KEEP_DAYS + 1) * 86_400;
        for (i, s) in t.s.iter().enumerate() {
            s.purge_tombstones_at(later).unwrap();
            assert_eq!(count(s, tomb), 0, "Gerät {i}");
        }
        all_equal(&t);
    }

    #[test]
    fn nichts_wandert_im_kreis() {
        let mut t = three();
        t.s[0].conn().execute(SET_TOPIC, ["einmal"]).unwrap();
        for _ in 0..3 {
            sync3(&mut t, 0, 1);
            sync3(&mut t, 1, 2);
            sync3(&mut t, 2, 0);
        }
        all_equal(&t);
        for i in 0..3 {
            for j in 0..3 {
                if i != j {
                    assert!(
                        t.s[i].export_changes(&t.ids[j]).unwrap().is_empty(),
                        "{i} schickt {j} noch etwas"
                    );
                }
            }
        }
    }

    #[test]
    fn notenkonflikt_ueber_drei_geraete() {
        let mut t = three();
        let key = one(
            &t.s[0],
            "SELECT assessment || '|' || person FROM score ORDER BY assessment, person LIMIT 1",
        );
        let (asm, person) = key.split_once('|').unwrap();
        let set = "UPDATE score SET raw = ?1 WHERE assessment = ?2 AND person = ?3";
        let raw = "SELECT raw FROM score ORDER BY assessment, person LIMIT 1";
        // iPhone und PC setzen gleichzeitig verschieden, das iPad bekommt beides
        t.s[2].conn().execute(set, ["11", asm, person]).unwrap();
        t.s[1].conn().execute(set, ["7", asm, person]).unwrap();
        sync3(&mut t, 2, 0);
        sync3(&mut t, 1, 0);
        sync3(&mut t, 2, 0);
        // Keine Note wird still überschrieben: iPhone und PC behalten ihren Wert. Vorgelegt wird
        // dort, wo beide Werte aufeinandertreffen (iPad und PC).
        assert_eq!(one(&t.s[2], raw), "11");
        assert_eq!(one(&t.s[1], raw), "7");
        assert_eq!(kinds(&t.s[1]), vec![ConflictKind::Grade]);
        assert_eq!(kinds(&t.s[0]), vec![ConflictKind::Grade]);
        // Am PC entschieden (iPhone-Wert übernehmen): kommt überall an, Konflikte verschwinden
        let id = t.s[1].sync_conflicts().unwrap()[0].id;
        t.s[1].resolve_conflict(id, false).unwrap();
        for _ in 0..2 {
            sync3(&mut t, 1, 0);
            sync3(&mut t, 2, 0);
        }
        for (i, s) in t.s.iter().enumerate() {
            assert_eq!(one(s, raw), "11", "Gerät {i}");
            assert!(
                s.sync_conflicts()
                    .unwrap()
                    .iter()
                    .all(|c| c.kind != ConflictKind::Grade),
                "Gerät {i} hat noch einen Notenkonflikt"
            );
        }
        all_equal(&t);
    }

    #[test]
    fn zurueckgeholter_stand_verliert_keine_neuen_aenderungen() {
        let mut t = three();
        // Zähler des PCs zurücksetzen, als wäre ein älterer Stand zurückgeholt worden
        t.s[1]
            .conn()
            .execute("UPDATE sync_counter SET n = 1", [])
            .unwrap();
        sync3(&mut t, 1, 0);
        t.s[1]
            .conn()
            .execute(SET_TOPIC, ["nach dem Zurückholen"])
            .unwrap();
        sync3(&mut t, 1, 0);
        assert_eq!(one(&t.s[0], TOPIC), "nach dem Zurückholen");
    }

    fn hlc_now(dev: &str) -> String {
        let ms = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
        format!("{ms:013}-0000-{dev}")
    }

    #[test]
    fn wieder_eingespieltes_paket_wird_abgelehnt() {
        // Sicherheitsprüfung 14.12.2026 (X-82902f9ed1)
        let mut p = pair();
        p.a.conn()
            .execute(
                "INSERT INTO app_setting(key, value) VALUES ('probe', '1')",
                [],
            )
            .unwrap();
        let old = p.a.export_changes(&p.idb).unwrap();
        assert!(!old.issued.is_empty());
        p.b.apply_changes(&old).unwrap();
        // dasselbe Paket noch einmal: abgelehnt
        assert!(p.b.apply_changes(&old).is_err());
        sync(&mut p);
        // am iPad gelöscht, am PC übernommen
        p.a.conn()
            .execute("DELETE FROM app_setting WHERE key = 'probe'", [])
            .unwrap();
        sync(&mut p);
        let probe = "SELECT count(*) FROM app_setting WHERE key = 'probe'";
        assert_eq!(count(&p.b, probe), 0);
        // das alte Paket bringt die Zeile nicht zurück
        let err = p.b.apply_changes(&old).unwrap_err().to_string();
        assert!(err.contains("nicht neuer"), "{err}");
        assert_eq!(count(&p.b, probe), 0);
        // ohne Stempel (ältere Fassung oder verändert): abgelehnt
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.issued.clear();
        assert!(p.b.apply_changes(&pkg).is_err());
        // Neue Pakete gehen weiter durch
        sync(&mut p);
    }

    #[test]
    fn zeitangaben_weit_in_der_zukunft_werden_zurueckgestellt() {
        // Sicherheitsprüfung 14.12.2026 (F-06c53df3f9); Gegenprüfung F1: einzelne Zeilen und
        // Löschmarken werden zurückgestellt, nicht das ganze Paket abgelehnt
        let mut p = pair();
        p.a.conn()
            .execute(
                "INSERT INTO app_setting(key, value) VALUES ('probe', '1'), ('zweite', '2')",
                [],
            )
            .unwrap();
        let far = format!("9999999999999-9999-{}", p.ida);
        let fresh = |p: &Pair| p.a.export_changes(&p.idb).unwrap();
        let recv = |p: &Pair| -> i64 {
            p.b.conn()
                .query_row(
                    "SELECT recv_seq FROM sync_peer WHERE device = ?1",
                    [&p.ida],
                    |r| r.get(0),
                )
                .optional()
                .unwrap()
                .unwrap_or(0)
        };
        // eine Zeile unplausibel: die andere kommt an, das Paket wird nicht bestätigt
        let mut bad = fresh(&p);
        let i = bad
            .rows
            .iter()
            .position(|r| r.data.get("key") == Some(&Value::from("probe")))
            .unwrap();
        bad.rows[i].hlc = far.clone();
        let r = p.b.apply_changes(&bad).unwrap();
        assert_eq!(r.held_back, 1);
        let probe = "SELECT count(*) FROM app_setting WHERE key = 'probe'";
        let zweite = "SELECT count(*) FROM app_setting WHERE key = 'zweite'";
        assert_eq!(count(&p.b, probe), 0);
        assert_eq!(count(&p.b, zweite), 1);
        assert_eq!(recv(&p), 0);
        // unplausible Löschmarke und leere Version ebenso
        let mut bad = fresh(&p);
        bad.tombstones.push(Tombstone {
            table: "app_setting".into(),
            pk: "[\"zweite\"]".into(),
            hlc: far.clone(),
            origin: p.ida.clone(),
        });
        bad.rows[0].hlc = String::new();
        let r = p.b.apply_changes(&bad).unwrap();
        assert_eq!(r.held_back, 2);
        assert_eq!(count(&p.b, zweite), 1);
        assert_eq!(recv(&p), 0);
        // unplausibles `upto` allein hält nichts an
        let mut bad = fresh(&p);
        bad.upto = far.clone();
        let r = p.b.apply_changes(&bad).unwrap();
        assert_eq!(r.held_back, 0);
        assert_eq!(count(&p.b, probe), 1);
        assert!(recv(&p) > 0);
        // unplausibler Paketstempel: Uhr des Absenders falsch, ganzes Paket abgelehnt
        let mut bad = fresh(&p);
        bad.issued = far.clone();
        let err = p.b.apply_changes(&bad).unwrap_err().to_string();
        assert!(err.contains("Uhr des anderen Geräts"), "{err}");
        // Die Uhr des PCs ist unberührt: eigene Änderungen bleiben dreizehnstellig und aktuell
        p.b.conn()
            .execute("INSERT INTO app_setting(key, value) VALUES ('pc', '1')", [])
            .unwrap();
        let h = one(&p.b, "SELECT hlc FROM app_setting WHERE key = 'pc'");
        assert!(h < far && h.split('-').next().unwrap().len() == 13, "{h}");
        // ein Gerät mit leicht vorgehender Uhr (eine Stunde) gleicht weiter ab
        p.a.conn()
            .execute(
                "UPDATE app_setting SET value = '3' WHERE key = 'zweite'",
                [],
            )
            .unwrap();
        let mut ahead = fresh(&p);
        let ms = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000 + 3_600_000;
        for r in &mut ahead.rows {
            r.hlc = format!("{ms:013}-0000-{}", p.ida);
        }
        let r = p.b.apply_changes(&ahead).unwrap();
        assert_eq!(r.held_back, 0);
        assert_eq!(
            one(&p.b, "SELECT value FROM app_setting WHERE key = 'zweite'"),
            "3"
        );
    }

    #[test]
    fn unplausible_version_beim_absender_haelt_den_abgleich_nicht_an() {
        // Gegenprüfung 14.12.2026 (F1): Uhr war über einen Tag vorgestellt und ist wieder richtig.
        // Beim nächsten Öffnen bekommt die Zeile eine frische Version und geht durch.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ipad.db");
        let a = Store::open(&path, &[1u8; 32]).unwrap();
        let mut b = Store::open(&dir.path().join("pc.db"), &[2u8; 32]).unwrap();
        let (ida, idb) = (a.device_id().unwrap(), b.device_id().unwrap());
        a.conn()
            .execute(
                "INSERT INTO app_setting(key, value) VALUES ('probe', '1')",
                [],
            )
            .unwrap();
        let far = format!("9999999999999-0000-{ida}");
        a.conn()
            .execute(
                "UPDATE app_setting SET hlc = ?1, lseq = lseq WHERE key = 'probe'",
                [&far],
            )
            .unwrap();
        // ohne neues Öffnen: Zeile zurückgestellt, `upto` stört nicht
        let pkg = a.export_changes(&idb).unwrap();
        assert!(pkg.upto.is_empty() || syncmeta::plausible_hlc(&pkg.upto));
        assert_eq!(b.apply_changes(&pkg).unwrap().held_back, 1);
        drop(a);
        let a = Store::open(&path, &[1u8; 32]).unwrap();
        let h = one(&a, "SELECT hlc FROM app_setting WHERE key = 'probe'");
        assert!(syncmeta::plausible_hlc(&h), "{h}");
        let r = send(&a, &mut b, &idb);
        assert_eq!(r.held_back, 0);
        assert_eq!(
            count(&b, "SELECT count(*) FROM app_setting WHERE key = 'probe'"),
            1
        );
    }

    #[test]
    fn bestaetigung_ueber_dem_zaehler_wird_abgelehnt() {
        // Sicherheitsprüfung 14.12.2026 (F-1765fa7c3c)
        let mut p = pair();
        p.b.conn()
            .execute("INSERT INTO app_setting(key, value) VALUES ('pc', '1')", [])
            .unwrap();
        let before = syncmeta::current_seq(p.b.conn()).unwrap();
        for ack in [i64::MAX, before + MAX_ACK_AHEAD + 1, -1] {
            let mut pkg = p.a.export_changes(&p.idb).unwrap();
            pkg.ack_seq = ack;
            assert!(p.b.apply_changes(&pkg).is_err(), "{ack}");
        }
        assert_eq!(syncmeta::current_seq(p.b.conn()).unwrap(), before);
        // Abgleich läuft weiter, die Zeile des PCs kommt an
        sync(&mut p);
        assert_eq!(
            count(&p.a, "SELECT count(*) FROM app_setting WHERE key = 'pc'"),
            1
        );
    }

    #[test]
    fn beispiel_kennzeichen_wird_nie_abgeglichen() {
        // Sicherheitsprüfung 14.12.2026 (X-6e93bafb9a)
        let mut p = pair();
        p.a.conn()
            .execute(
                "INSERT INTO app_setting(key, value) VALUES ('probe', '1')",
                [],
            )
            .unwrap();
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        let mut marker = pkg
            .rows
            .iter()
            .find(|r| r.table == "app_setting")
            .unwrap()
            .clone();
        marker
            .data
            .insert("key".into(), Value::String(crate::demo::DEMO_MARKER.into()));
        pkg.rows.push(marker);
        p.b.apply_changes(&pkg).unwrap();
        assert!(!p.b.is_demo().unwrap());
        assert_eq!(
            count(&p.b, "SELECT count(*) FROM app_setting WHERE key = 'probe'"),
            1
        );
        // Auch ausgehend nie: eine (fremd gesetzte) Kennzeichnung bleibt auf dem Gerät
        p.a.conn()
            .execute(
                "INSERT INTO app_setting(key, value) VALUES ('beispiel', '1')",
                [],
            )
            .unwrap();
        let out = p.a.export_changes(&p.idb).unwrap();
        assert!(out
            .rows
            .iter()
            .all(|r| r.data.get("key").and_then(Value::as_str) != Some("beispiel")));
        p.a.conn()
            .execute("DELETE FROM app_setting WHERE key = 'beispiel'", [])
            .unwrap();
        // Abgleich mit dem echten PC läuft weiter
        sync(&mut p);
        assert!(!p.b.is_demo().unwrap());
    }

    #[test]
    fn personenloeschung_raeumt_nur_genau_diese_person_auf() {
        // Sicherheitsprüfung 14.12.2026 (F-c6336808c4): leere oder kurze Kennungen vom anderen
        // Gerät treffen keine fremden Einträge in Papierkorb und „Bitte entscheiden“.
        let mut p = pair();
        sync(&mut p);
        let ben = uuid::Uuid::now_v7().to_string();
        for id in ["", "e", ben.as_str()] {
            p.b.conn()
                .execute(
                    "INSERT INTO person(id, last_name, first_name, created_at)
                     VALUES (?1, 'Muster', 'Erika', '2026-12-01')",
                    [id],
                )
                .unwrap();
        }
        let other = uuid::Uuid::now_v7().to_string();
        p.b.conn()
            .execute(
                "INSERT INTO trash(id, kind, label, course, deleted_on, payload)
                 VALUES ('t1', 'person_note', 'x', '', '2026-12-01', ?1),
                        ('t2', 'person_note', 'y', '', '2026-12-01', ?2)",
                [
                    format!("[{{\"table\":\"person_note\",\"rows\":[{{\"person\":\"{other}\",\"text\":\"e\"}}]}}]"),
                    format!("[{{\"table\":\"person_note\",\"rows\":[{{\"person\":\"{ben}\"}}]}}]"),
                ],
            )
            .unwrap();
        p.b.conn()
            .execute(
                "INSERT INTO sync_conflict(kind, tbl, pk, local, remote, created)
                 VALUES ('grade', 'score', '[\"a\",\"e\"]', '{\"value\":\"e\"}', NULL, '2026-12-01')",
                [],
            )
            .unwrap();
        // alle drei gelten hier als bestätigt, damit die Löschung greift
        p.b.conn()
            .execute(
                "UPDATE sync_peer SET sent_seq = (SELECT n FROM sync_counter)",
                [],
            )
            .unwrap();
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        for id in ["", "e", ben.as_str()] {
            pkg.tombstones.push(Tombstone {
                table: "person".into(),
                pk: serde_json::to_string(&[id]).unwrap(),
                hlc: hlc_now(&p.ida),
                origin: p.ida.clone(),
            });
        }
        let r = p.b.apply_changes(&pkg).unwrap();
        assert_eq!(r.persons_deleted, 3);
        // nur Bens eigener Papierkorb-Eintrag ist weg; der fremde und der Konflikt bleiben
        assert_eq!(one(&p.b, "SELECT group_concat(id) FROM trash"), "t1");
        assert_eq!(
            count(
                &p.b,
                "SELECT count(*) FROM sync_conflict WHERE kind = 'grade'"
            ),
            1
        );
        assert_eq!(person_token("e"), None);
        assert_eq!(person_token(""), None);
        assert_eq!(person_token(&ben.to_uppercase()), None);
        assert_eq!(person_token(&ben), Some(format!("\"{ben}\"")));
    }

    /// H1 (Entscheidung 19.12.2026): Gerät B hat die ältere Fassung, Gerät A eine neuere mit
    /// einer zusätzlichen Spalte und einer zusätzlichen Tabelle. B übernimmt, was es kennt, und
    /// bestätigt nicht; nach seinem Update kommen die fehlenden Werte nach, ohne Konflikt und ohne
    /// neue Version.
    #[test]
    fn neuere_fassung_wird_teilweise_uebernommen_und_spaeter_ergaenzt() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        sync(&mut p);
        let sy: String =
            p.a.conn()
                .query_row("SELECT id FROM school_year", [], |r| r.get(0))
                .unwrap();
        let hlc_of = |s: &Store| -> String {
            s.conn()
                .query_row("SELECT hlc FROM school_year", [], |r| r.get(0))
                .unwrap()
        };

        // A bekommt „Fassung 28“: neue Spalte, mit Wert gefüllt (neue Version)
        p.a.conn()
            .execute_batch(
                "ALTER TABLE school_year ADD COLUMN neu TEXT NOT NULL DEFAULT '';
                 UPDATE school_year SET neu = 'wert', label = '2026/2027';",
            )
            .unwrap();
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.schema = SCHEMA_VERSION + 1;
        let mut data = Map::new();
        data.insert("id".into(), Value::String("z1".into()));
        pkg.rows.push(RowChange {
            table: "zukunft".into(),
            hlc: pkg.rows[0].hlc.clone(),
            origin: pkg.rows[0].origin.clone(),
            seq: 1,
            data,
            disputed: None,
        });
        pkg.tombstones.push(Tombstone {
            table: "zukunft".into(),
            pk: "[\"z0\"]".into(),
            hlc: pkg.rows[0].hlc.clone(),
            origin: pkg.rows[0].origin.clone(),
        });
        let pkg = Package::from_json(&pkg.to_json().unwrap()).unwrap();
        let r = p.b.apply_changes(&pkg).unwrap();
        assert!(r.newer_peer);
        assert_eq!(
            r.newer_skipped, 3,
            "Zeile mit neuer Spalte, neue Tabelle, Löschmarke"
        );
        // Bekanntes ist übernommen, mit der Version von A
        let label: String =
            p.b.conn()
                .query_row("SELECT label FROM school_year", [], |r| r.get(0))
                .unwrap();
        assert_eq!(label, "2026/2027");
        assert_eq!(hlc_of(&p.b), hlc_of(&p.a));

        // B bestätigt nicht: A schickt die Zeile weiter mit
        send(&p.b, &mut p.a, &p.ida);
        let again = p.a.export_changes(&p.idb).unwrap();
        assert!(again
            .rows
            .iter()
            .any(|r| r.table == "school_year"
                && r.data.get("id") == Some(&Value::String(sy.clone()))));

        // B wird aktualisiert (gleiche Fassung wie A): Der fehlende Wert kommt nach
        p.b.conn()
            .execute_batch("ALTER TABLE school_year ADD COLUMN neu TEXT NOT NULL DEFAULT '';")
            .unwrap();
        let before = hlc_of(&p.b);
        let r = send(&p.a, &mut p.b, &p.idb);
        assert!(!r.newer_peer);
        assert_eq!(r.newer_skipped, 0);
        assert_eq!(r.conflicts, 0);
        let neu: String =
            p.b.conn()
                .query_row("SELECT neu FROM school_year", [], |r| r.get(0))
                .unwrap();
        assert_eq!(neu, "wert");
        assert_eq!(hlc_of(&p.b), before, "Ergänzen ändert die Version nicht");
        sync(&mut p);
        assert_eq!(snapshot(&p.a), snapshot(&p.b));
        assert!(p.a.sync_conflicts().unwrap().is_empty());
        assert!(p.b.sync_conflicts().unwrap().is_empty());
    }

    /// H1: Ein Paket einer älteren Fassung (ohne die neue Spalte) übernimmt ein neueres Gerät
    /// normal; die neue Spalte behält ihren Wert.
    #[test]
    fn aeltere_fassung_wird_uebernommen() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        sync(&mut p);
        p.b.conn()
            .execute_batch(
                "ALTER TABLE school_year ADD COLUMN neu TEXT NOT NULL DEFAULT '';
                 UPDATE school_year SET neu = 'wert';",
            )
            .unwrap();
        p.a.conn()
            .execute("UPDATE school_year SET label = '2026/2027'", [])
            .unwrap();
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.schema = SCHEMA_VERSION - 1;
        let r = p.b.apply_changes(&pkg).unwrap();
        assert!(!r.newer_peer);
        assert_eq!(r.rows, 1);
        let (label, neu): (String, String) =
            p.b.conn()
                .query_row("SELECT label, neu FROM school_year", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
        assert_eq!((label.as_str(), neu.as_str()), ("2026/2027", "wert"));
    }

    /// M6: Ein Gerät mit Fassung 27 schickt Zeitpunkte noch im alten Format. Sie kommen im
    /// Standardformat an, nicht gemischt.
    #[test]
    fn zeitpunkte_aelterer_fassung_werden_angeglichen() {
        let mut p = pair();
        crate::demo::build_unmarked(&mut p.a, date!(2026 - 12 - 19)).unwrap();
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.schema = 27;
        let mut changed = 0;
        for rc in &mut pkg.rows {
            for col in ["set_at", "created_at"] {
                if let Some(Value::String(s)) = rc.data.get_mut(col) {
                    *s = "2026-12-14 8:24:31.1 +00:00:00".into();
                    changed += 1;
                }
            }
        }
        assert!(changed > 50, "zu wenige Zeitpunkte im Beispiel ({changed})");
        p.b.apply_changes(&pkg).unwrap();
        for (t, col) in [
            ("person", "created_at"),
            ("impression", "set_at"),
            ("set_grade", "set_at"),
        ] {
            let (old, new): (i64, i64) =
                p.b.conn()
                    .query_row(
                        &format!(
                            "SELECT sum({col} LIKE '% +00:00:00'),
                                sum({col} = '2026-12-14T08:24:31.100Z') FROM {t}"
                        ),
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap();
            assert_eq!(old, 0, "{t}: altes Format übernommen");
            assert!(new > 0, "{t}: nichts angekommen");
        }
    }

    /// Pakete aus Fassungen vor dem 19.12.2026 haben kein Feld `compat`: Sie gelten als 1.
    #[test]
    fn paket_ohne_vertraeglichkeit_gilt_als_1() {
        let mut p = pair();
        let pkg = p.a.export_changes(&p.idb).unwrap();
        let mut v: Value = serde_json::from_slice(&pkg.to_json().unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("compat");
        let old = Package::from_json(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert_eq!(old.compat, 1);
        p.b.apply_changes(&old).unwrap();
    }

    /// Gleiche Fassung: Eine unbekannte Spalte bleibt ein Fehler (kein stilles Weglassen).
    #[test]
    fn unbekannte_spalte_bei_gleicher_fassung_wird_abgelehnt() {
        let mut p = pair();
        p.a.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        let mut pkg = p.a.export_changes(&p.idb).unwrap();
        pkg.rows[0]
            .data
            .insert("gibt_es_nicht".into(), Value::String("x".into()));
        assert!(p.b.apply_changes(&pkg).is_err());
    }

    /// L4 (Datenbankprüfung 19.12.2026): Kosten beim Öffnen und beim Abgleich mit einem großen
    /// erfundenen Bestand, drei Schuljahre mit je fünf Lerngruppen. Nur Messung, kein Grenzwert:
    /// `cargo test -p nokus-core --release --lib -- --ignored --nocapture messung_grosser_bestand`
    #[test]
    #[ignore]
    fn messung_grosser_bestand() {
        use std::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let (pa, pb) = (dir.path().join("a.db"), dir.path().join("b.db"));
        {
            let mut a = Store::open(&pa, &[1u8; 32]).unwrap();
            for d in [
                date!(2025 - 07 - 10),
                date!(2026 - 07 - 10),
                date!(2026 - 12 - 19),
            ] {
                crate::demo::build_unmarked(&mut a, d).unwrap();
            }
            let rows: i64 = SYNC_TABLES
                .iter()
                .map(|(t, _)| {
                    a.conn()
                        .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| {
                            r.get::<_, i64>(0)
                        })
                        .unwrap()
                })
                .sum();
            let size = std::fs::metadata(&pa).map(|m| m.len()).unwrap_or(0);
            println!(
                "Bestand: {rows} Zeilen, Datei {} KB (ohne WAL)",
                size / 1024
            );
        }
        let t = Instant::now();
        let mut a = Store::open(&pa, &[1u8; 32]).unwrap();
        println!("Öffnen: {:?}", t.elapsed());
        let t = Instant::now();
        a.daily_check().unwrap();
        println!("Tägliche Prüfung samt Wochenkopie: {:?}", t.elapsed());
        let mut b = Store::open(&pb, &[2u8; 32]).unwrap();
        let idb = b.device_id().unwrap();
        let t = Instant::now();
        let pkg = a.export_changes(&idb).unwrap();
        let json = pkg.to_json().unwrap();
        println!(
            "Erstes Paket bauen: {:?}, {} KB JSON",
            t.elapsed(),
            json.len() / 1024
        );
        let t = Instant::now();
        b.apply_changes(&Package::from_json(&json).unwrap())
            .unwrap();
        println!("Erstes Paket übernehmen: {:?}", t.elapsed());
        let ida = a.device_id().unwrap();
        let back = b.export_changes(&ida).unwrap();
        a.apply_changes(&back).unwrap();
        a.conn()
            .execute(
                "UPDATE impression SET comment = 'geändert' WHERE rowid = (SELECT min(rowid) FROM impression)",
                [],
            )
            .unwrap();
        let t = Instant::now();
        let pkg = a.export_changes(&idb).unwrap();
        println!(
            "Kleines Paket bauen: {:?}, {} Zeilen",
            t.elapsed(),
            pkg.rows.len()
        );
        let t = Instant::now();
        b.apply_changes(&pkg).unwrap();
        println!("Kleines Paket übernehmen: {:?}", t.elapsed());
    }
}
