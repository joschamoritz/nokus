//! Papierkorb: gelöschte Leistungen (mit ihren Werten) und Gesprächsnotizen bleiben 30 Tage
//! wiederherstellbar. Nur auf diesem Gerät – die Löschung selbst wird ganz normal abgeglichen,
//! eine Wiederherstellung legt die Zeilen neu an und gleicht sich dann ebenfalls ab.
//!
//! Der Papierkorb ist eine zweite Kopie personenbezogener Daten. Deshalb verschwinden Einträge
//! nach 30 Tagen von selbst und mit der Löschfrist der Personen bzw. der Lerngruppe
//! (`retention.rs`).

use rusqlite::{params, types::Value, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use time::Date;
use uuid::Uuid;

use crate::error::CoreError;
use crate::setup::{d, pd, pu, record};
use crate::store::Store;

/// So lange bleibt ein Eintrag im Papierkorb.
pub const TRASH_DAYS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashEntry {
    pub id: Uuid,
    /// `assessment` oder `person_note`
    pub kind: String,
    pub label: String,
    pub deleted_on: Date,
    pub days_left: u32,
}

#[derive(Serialize, Deserialize)]
struct Part {
    table: String,
    rows: Vec<serde_json::Map<String, serde_json::Value>>,
}

/// Spalten nur für den Abgleich: werden beim Wiederherstellen neu gesetzt.
const SYNC_COLS: &[&str] = &["hlc", "origin", "lseq"];

fn to_json(v: Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Integer(i) => i.into(),
        Value::Real(f) => serde_json::Number::from_f64(f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Value::Text(s) => s.into(),
        Value::Blob(b) => b
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect::<String>()
            .into(),
    }
}

fn from_json(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Integer(*b as i64),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map(Value::Integer)
            .unwrap_or_else(|| Value::Real(n.as_f64().unwrap_or(0.0))),
        serde_json::Value::String(s) => Value::Text(s.clone()),
        other => Value::Text(other.to_string()),
    }
}

/// Liest Zeilen einer Tabelle (`filter` ist eine Spalte, `key` ihr Wert) als JSON-Objekte.
fn snapshot(tx: &Transaction<'_>, table: &str, filter: &str, key: &str) -> Result<Part, CoreError> {
    let cols: Vec<String> = {
        let mut st = tx.prepare(&format!("PRAGMA table_info({table})"))?;
        let names = st.query_map([], |r| r.get::<_, String>(1))?;
        names
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|c| !SYNC_COLS.contains(&c.as_str()))
            .collect()
    };
    let sql = format!(
        "SELECT {} FROM {table} WHERE {filter} = ?1",
        cols.join(", ")
    );
    let mut st = tx.prepare(&sql)?;
    let mut q = st.query([key])?;
    let mut rows = Vec::new();
    while let Some(r) = q.next()? {
        let mut obj = serde_json::Map::new();
        for (i, c) in cols.iter().enumerate() {
            obj.insert(c.clone(), to_json(r.get::<_, Value>(i)?));
        }
        rows.push(obj);
    }
    Ok(Part {
        table: table.into(),
        rows,
    })
}

/// Tabellen, die ein Eintrag der Art `kind` beim Wiederherstellen beschreiben darf (genau die,
/// die `keep_assessment` bzw. `keep_person_note` sichern).
fn allowed_tables(kind: &str) -> Result<&'static [&'static str], CoreError> {
    match kind {
        "assessment" => Ok(&["assessment", "score"]),
        "person_note" => Ok(&["person_note"]),
        _ => Err(unreadable()),
    }
}

/// Spaltennamen der Tabelle laut Datenbank (nur für Tabellen aus `allowed_tables`).
fn table_columns(
    tx: &Transaction<'_>,
    table: &str,
) -> Result<std::collections::HashSet<String>, CoreError> {
    let mut st = tx.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
    let names = st.query_map([], |r| r.get::<_, String>(1))?;
    Ok(names.collect::<Result<_, _>>()?)
}

fn unreadable() -> CoreError {
    CoreError::Data(
        "Dieser Eintrag im Papierkorb ist beschädigt und lässt sich nicht wiederherstellen.".into(),
    )
}

fn today() -> Date {
    crate::ical::today_berlin()
}

fn put(
    tx: &Transaction<'_>,
    kind: &str,
    label: &str,
    course: &str,
    parts: &[Part],
) -> Result<(), CoreError> {
    let payload = serde_json::to_string(parts).map_err(|e| CoreError::Data(e.to_string()))?;
    tx.execute(
        "INSERT INTO trash(id, kind, label, course, deleted_on, payload) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![Uuid::now_v7().to_string(), kind, label, course, d(&today()), payload],
    )?;
    Ok(())
}

/// Legt eine Leistung samt Werten in den Papierkorb (vor dem Löschen aufrufen).
pub(crate) fn keep_assessment(tx: &Transaction<'_>, id: &Uuid) -> Result<(), CoreError> {
    let head: Option<(String, String, String)> = tx
        .query_row(
            "SELECT a.label, a.date, coalesce(c.label, '') || char(31) || coalesce(c.id, '')
               FROM assessment a
               LEFT JOIN grade_node g ON g.id = a.node
               LEFT JOIN course c ON c.id = g.course
              WHERE a.id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((label, date, course)) = head else {
        return Ok(());
    };
    let (course_label, course_id) = course.split_once('\u{1f}').unwrap_or(("", ""));
    let date = pd(&date)
        .map(|x| format!("{:02}.{:02}.{}", x.day(), x.month() as u8, x.year()))
        .unwrap_or(date);
    let shown = if course_label.is_empty() {
        format!("Leistung „{label}“ vom {date}")
    } else {
        format!("Leistung „{label}“ ({course_label}, {date})")
    };
    let parts = [
        snapshot(tx, "assessment", "id", &id.to_string())?,
        snapshot(tx, "score", "assessment", &id.to_string())?,
    ];
    put(tx, "assessment", &shown, course_id, &parts)
}

/// Legt eine Gesprächsnotiz in den Papierkorb (vor dem Löschen aufrufen).
pub(crate) fn keep_person_note(tx: &Transaction<'_>, id: &Uuid) -> Result<(), CoreError> {
    let head: Option<(String, String, String, String)> = tx
        .query_row(
            "SELECT n.course, n.date, coalesce(p.first_name || ' ' || p.last_name, ''), coalesce(c.label, '')
               FROM person_note n
               LEFT JOIN person p ON p.id = n.person
               LEFT JOIN course c ON c.id = n.course
              WHERE n.id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((course, date, person, course_label)) = head else {
        return Ok(());
    };
    let date = pd(&date)
        .map(|x| format!("{:02}.{:02}.{}", x.day(), x.month() as u8, x.year()))
        .unwrap_or(date);
    let shown = format!("Notiz zu {person} ({course_label}, {date})");
    let parts = [snapshot(tx, "person_note", "id", &id.to_string())?];
    put(tx, "person_note", &shown, &course, &parts)
}

impl Store {
    /// Entfernt Einträge, die länger als 30 Tage im Papierkorb liegen (läuft bei jedem Öffnen).
    pub fn purge_trash(&self) -> Result<(), CoreError> {
        let cutoff = today() - time::Duration::days(TRASH_DAYS);
        self.conn()
            .execute("DELETE FROM trash WHERE deleted_on <= ?1", [d(&cutoff)])?;
        Ok(())
    }

    /// Inhalt des Papierkorbs, neueste zuerst. Entfernt dabei Einträge, die älter als 30 Tage sind.
    pub fn trash_list(&self) -> Result<Vec<TrashEntry>, CoreError> {
        self.purge_trash()?;
        let mut st = self.conn().prepare(
            "SELECT id, kind, label, deleted_on FROM trash ORDER BY deleted_on DESC, id DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (id, kind, label, on) = row?;
            let deleted_on = pd(&on)?;
            let gone = (today() - deleted_on).whole_days();
            Ok(TrashEntry {
                id: pu(&id)?,
                kind,
                label,
                deleted_on,
                days_left: (TRASH_DAYS - gone).max(0) as u32,
            })
        })
        .collect()
    }

    /// Stellt einen Eintrag wieder her und nimmt ihn aus dem Papierkorb.
    pub fn restore_trash(&mut self, id: Uuid) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let found: Option<(String, String)> = tx
            .query_row(
                "SELECT kind, payload FROM trash WHERE id = ?1",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (kind, payload) =
            found.ok_or_else(|| CoreError::Data("Eintrag nicht mehr im Papierkorb.".into()))?;
        let parts: Vec<Part> =
            serde_json::from_str(&payload).map_err(|e| CoreError::Data(e.to_string()))?;
        // Der Eintrag kann aus einer Sicherung stammen und ist dann nicht von NoKuS geschrieben:
        // Tabellen nur aus der festen Liste der Art, Spalten nur die echten der Tabelle.
        let allowed = allowed_tables(&kind)?;
        for part in &parts {
            if !allowed.contains(&part.table.as_str()) {
                return Err(unreadable());
            }
            let known = table_columns(&tx, &part.table)?;
            for row in &part.rows {
                let cols: Vec<&String> = row.keys().collect();
                if cols.is_empty()
                    || cols
                        .iter()
                        .any(|c| !known.contains(*c) || SYNC_COLS.contains(&c.as_str()))
                {
                    return Err(unreadable());
                }
                let marks: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
                let sql = format!(
                    "INSERT INTO \"{}\"({}) VALUES ({})",
                    part.table,
                    cols.iter()
                        .map(|c| format!("\"{c}\""))
                        .collect::<Vec<_>>()
                        .join(", "),
                    marks.join(", ")
                );
                let values: Vec<Value> = row.values().map(from_json).collect();
                tx.execute(&sql, rusqlite::params_from_iter(values))
                    .map_err(|e| match e {
                        rusqlite::Error::SqliteFailure(f, _)
                            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                        {
                            CoreError::Data(
                                "Lässt sich nicht wiederherstellen: Die Lerngruppe oder Person gibt es nicht mehr, oder der Eintrag ist schon wieder da."
                                    .into(),
                            )
                        }
                        other => other.into(),
                    })?;
            }
        }
        if kind == "assessment" {
            if let Some(first) = parts.first().and_then(|p| p.rows.first()) {
                if let Some(aid) = first.get("id").and_then(|v| v.as_str()) {
                    record(
                        &tx,
                        &device,
                        "assessment",
                        &pu(aid)?,
                        Some(&"wiederhergestellt"),
                    )?;
                }
            }
        }
        tx.execute("DELETE FROM trash WHERE id = ?1", [id.to_string()])?;
        tx.commit()?;
        Ok(())
    }

    /// Entfernt einen Eintrag endgültig aus dem Papierkorb.
    pub fn delete_trash(&mut self, id: Uuid) -> Result<(), CoreError> {
        self.conn()
            .execute("DELETE FROM trash WHERE id = ?1", [id.to_string()])?;
        Ok(())
    }

    /// Leert den Papierkorb.
    pub fn empty_trash(&mut self) -> Result<(), CoreError> {
        self.conn().execute("DELETE FROM trash", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::grades::{NodeKind, Scale, ScoreStatus};
    use crate::setup::ImportPerson;
    use crate::store::Store;
    use time::macros::date;

    #[test]
    fn leistung_und_notiz_zurueckholen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[7; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        s.add_people(
            c.id,
            &[ImportPerson {
                first_name: "Erika".into(),
                last_name: "Muster".into(),
                gender: String::new(),
                source_ref: String::new(),
            }],
            date!(2026 - 08 - 10),
        )
        .unwrap();
        let p = s.members(c.id, date!(2026 - 09 - 01)).unwrap()[0].person_id;
        let book = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        let node = book
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let a = s
            .add_assessment(node, "KA 2", date!(2026 - 12 - 01), Scale::GradesTendency)
            .unwrap();
        s.set_score(a, p, "2", ScoreStatus::Value).unwrap();

        s.delete_assessment(a).unwrap();
        let list = s.trash_list().unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].label.contains("KA 2") && list[0].label.contains("9b Deutsch"));
        assert_eq!(list[0].days_left, 30);

        s.restore_trash(list[0].id).unwrap();
        assert!(s.trash_list().unwrap().is_empty());
        let book = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        assert!(book.assessments.iter().any(|(x, _)| x.id == a));
        let raw: String = s
            .conn()
            .query_row(
                "SELECT raw FROM score WHERE assessment = ?1",
                [a.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(raw, "2");

        let n = s
            .save_person_note(None, c.id, p, date!(2026 - 12 - 02), "Gespräch")
            .unwrap()
            .unwrap();
        s.delete_person_note(n).unwrap();
        let list = s.trash_list().unwrap();
        assert!(list[0].label.starts_with("Notiz zu Erika Muster"));
        s.restore_trash(list[0].id).unwrap();
        assert_eq!(s.person_notes(c.id, p).unwrap().len(), 1);

        // Alte Einträge verschwinden von selbst
        s.delete_person_note(n).unwrap();
        s.conn()
            .execute("UPDATE trash SET deleted_on = '2020-01-01'", [])
            .unwrap();
        assert!(s.trash_list().unwrap().is_empty());
    }

    /// Ein Eintrag (etwa aus einer fremden Sicherung), der in andere Tabellen oder Spalten
    /// schreiben will, wird abgelehnt und schreibt nichts.
    #[test]
    fn fremde_tabellen_und_spalten_werden_abgelehnt() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[7; 32]).unwrap();
        let payloads = [
            (
                "assessment",
                r#"[{"table":"sync_pairing","rows":[{"peer":"x","label":"PC","key":"00","created":""}]}]"#,
            ),
            (
                "person_note",
                r#"[{"table":"sync_pairing","rows":[{"peer":"x","label":"PC","key":"00","created":""}]}]"#,
            ),
            (
                "assessment",
                r#"[{"table":"sync_pairing(peer,label,key,created) VALUES ('x','PC',x'00','')--","rows":[{}]}]"#,
            ),
            (
                "assessment",
                r#"[{"table":"person_note","rows":[{"id":"n1"}]}]"#,
            ),
            (
                "assessment",
                r#"[{"table":"score","rows":[{"assessment":"a","person) VALUES ('a','b');--":"p"}]}]"#,
            ),
            (
                "assessment",
                r#"[{"table":"score","rows":[{"assessment":"a","person":"p","raw":"1","status":"value","lseq":5}]}]"#,
            ),
            (
                "sync_pairing",
                r#"[{"table":"sync_pairing","rows":[{"peer":"x","label":"PC","key":"00","created":""}]}]"#,
            ),
        ];
        for (i, (kind, payload)) in payloads.iter().enumerate() {
            let id = uuid::Uuid::now_v7();
            s.conn()
                .execute(
                    "INSERT INTO trash(id, kind, label, course, deleted_on, payload)
                     VALUES (?1, ?2, 'Leistung', '', '2099-01-01', ?3)",
                    rusqlite::params![id.to_string(), kind, payload],
                )
                .unwrap();
            assert!(s.restore_trash(id).is_err(), "Eintrag {i} nicht abgelehnt");
            let n: i64 = s
                .conn()
                .query_row(
                    "SELECT (SELECT count(*) FROM sync_pairing) + (SELECT count(*) FROM score)
                          + (SELECT count(*) FROM person_note)",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0, "Eintrag {i} hat geschrieben");
        }
        // Die Einträge bleiben im Papierkorb (zum Löschen durch die Lehrkraft)
        assert_eq!(
            s.conn()
                .query_row("SELECT count(*) FROM trash", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            payloads.len() as i64
        );
    }
}
