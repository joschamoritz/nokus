//! Sync-Grundlage (Sync.md, Abschnitt 4): Zeilenversion und Löschmarken.
//!
//! - Jede abzugleichende Tabelle hat die Spalten `hlc` (hybride logische Uhr der letzten Änderung)
//!   und `origin` (Gerät). **Trigger** setzen sie bei jedem INSERT und UPDATE automatisch – die
//!   bestehenden Schreibstellen müssen dafür nichts wissen.
//! - Gelöschte Zeilen hinterlassen eine **Löschmarke** in `tombstone` (Tabelle, Schlüssel, HLC);
//!   wird dieselbe Zeile wieder angelegt, verschwindet die Marke. Abfragen bleiben unverändert.
//! - Die Uhr läuft als SQL-Funktion `nokus_hlc()`, das Gerät als `nokus_origin()`.
//!
//! HLC-Format: `<Millisekunden, 13 Stellen>-<Zähler, 4 Stellen>-<Gerät>` – als Text sortierbar.

use std::sync::{Arc, Mutex};

use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;
use time::OffsetDateTime;

use crate::CoreError;

/// Abzugleichende Tabellen mit ihren Schlüsselspalten.
pub const SYNC_TABLES: &[(&str, &[&str])] = &[
    ("school_year", &["id"]),
    ("period", &["id"]),
    ("calendar_exception", &["id"]),
    ("course", &["id"]),
    ("person", &["id"]),
    ("membership", &["id"]),
    ("timetable_version", &["id"]),
    ("timetable_slot", &["id"]),
    ("lesson", &["id"]),
    ("attendance", &["lesson", "person"]),
    ("impression", &["lesson", "person"]),
    ("quick_mark", &["lesson", "person", "kind"]),
    ("seat", &["course", "person"]),
    ("sync_dismissed", &["key"]),
    ("grade_book", &["course", "half"]),
    ("grade_node", &["id"]),
    ("assessment", &["id"]),
    ("score", &["assessment", "person"]),
    ("set_grade", &["course", "half", "person"]),
    ("seat_layout", &["course"]),
    ("set_part_grade", &["course", "half", "part", "person"]),
    ("warning", &["id"]),
    ("year_share", &["course"]),
    ("year_grade", &["course", "person"]),
    ("feedback_given", &["course", "half", "person"]),
    // ab Migration 15
    ("subject_color", &["subject"]),
    ("app_setting", &["key"]),
    // ab Migration 17
    ("closing_mark", &["course", "half", "person", "kind"]),
    // ab Migration 18
    ("lesson_mark", &["lesson", "kind"]),
    // ab Migration 19
    ("person_note", &["id"]),
    // ab Migration 21
    ("checklist", &["id"]),
    ("check_mark", &["checklist", "person"]),
    // ab Migration 24
    ("member_gap", &["id"]),
    // ab Migration 25
    ("grade_flag", &["course", "half", "person", "kind"]),
    ("retention_hold", &["person"]),
    // ab Migration 26
    ("membership_pause", &["id"]),
];

/// So viele Tabellen gab es bei Migration 11; spätere bringen ihre Trigger selbst mit.
pub const V11_TABLES: usize = 25;
/// Tabellen aus Migration 15 (subject_color, app_setting).
const V15_TABLES: usize = V11_TABLES + 2;
/// Tabellen bis Migration 17 (closing_mark).
const V17_TABLES: usize = V15_TABLES + 1;
/// Tabellen bis Migration 18 (lesson_mark).
const V18_TABLES: usize = V17_TABLES + 1;
/// Tabellen bis Migration 19 (person_note).
const V19_TABLES: usize = V18_TABLES + 1;
/// Tabellen bis Migration 21 (checklist, check_mark); Migration 23 stellt genau diese um.
const V21_TABLES: usize = V19_TABLES + 2;
/// Tabellen bis Migration 24 (member_gap).
const V24_TABLES: usize = V21_TABLES + 1;
/// Tabellen bis Migration 25 (grade_flag, retention_hold).
const V25_TABLES: usize = V24_TABLES + 2;
/// Tabellen bis Migration 26 (membership_pause). Jede spätere Migration bekommt ihren eigenen,
/// begrenzten Ausschnitt; ein offener Ausschnitt `[..]` würde rückwirkend Trigger für Tabellen
/// anlegen, die es in dieser Fassung noch nicht gibt (Datenbankprüfung 19.12.2026, H2).
const V26_TABLES: usize = V25_TABLES + 1;

/// Hybride logische Uhr: physische Zeit in Millisekunden plus Zähler.
#[derive(Debug, Default)]
pub struct Hlc {
    last_ms: u64,
    counter: u32,
}

/// Höchster Zählerstand: Der Zähler bleibt vierstellig, sonst sortierte „…-10000-“ als Text vor
/// „…-9999-“. Läuft er über (z. B. viele Änderungen, während ein Gerät mit vorgestellter Uhr die
/// Zeit vorgibt), rückt stattdessen die Millisekunde weiter.
const MAX_COUNTER: u32 = 9999;

/// Größte Millisekunde, die noch dreizehnstellig ist (die Versionen sortieren als Text).
const MAX_MS: u64 = 9_999_999_999_999;

/// So weit darf eine fremde Version der eigenen Uhr vorausgehen (ein Tag). Weiter voraus
/// liegt sie nur bei falsch gestellter Uhr oder mit Absicht: Sonst verlöre jede spätere eigene
/// Änderung gegen diese Zeile, auch nach dem Aufheben der Kopplung.
pub const MAX_SKEW_MS: u64 = 24 * 60 * 60 * 1000;

fn now_ms() -> u64 {
    (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as u64
}

/// Zerlegt eine Version `<13 Ziffern ms>-<4 Ziffern Zähler>-<Gerät>`; `None` bei anderem Aufbau.
fn parse_hlc(hlc: &str) -> Option<(u64, u32)> {
    let mut parts = hlc.splitn(3, '-');
    let (ms, c, dev) = (parts.next()?, parts.next()?, parts.next()?);
    if ms.len() != 13
        || c.len() != 4
        || dev.is_empty()
        || !ms.bytes().all(|b| b.is_ascii_digit())
        || !c.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (ms, c) = (ms.parse::<u64>().ok()?, c.parse::<u32>().ok()?);
    Some((ms, c))
}

/// Ist `hlc` eine gültige Version, die höchstens `MAX_SKEW_MS` vor der eigenen Uhr liegt?
pub fn plausible_hlc(hlc: &str) -> bool {
    parse_hlc(hlc).is_some_and(|(ms, _)| ms <= now_ms().saturating_add(MAX_SKEW_MS))
}

impl Hlc {
    pub fn next(&mut self, device: &str) -> String {
        self.tick(now_ms());
        format!("{:013}-{:04}-{device}", self.last_ms, self.counter)
    }

    fn tick(&mut self, now: u64) {
        let now = now.min(MAX_MS);
        if now > self.last_ms {
            self.last_ms = now;
            self.counter = 0;
        } else if self.counter >= MAX_COUNTER && self.last_ms < MAX_MS {
            self.last_ms += 1;
            self.counter = 0;
        } else {
            // Am Ende des Wertebereichs bleibt der Zähler stehen statt überzulaufen
            self.counter = (self.counter + 1).min(MAX_COUNTER);
        }
    }

    /// Fremde oder gespeicherte Zeitstempel berücksichtigen, damit die Uhr nie zurückläuft.
    /// Unlesbare und solche, die mehr als `MAX_SKEW_MS` vor der eigenen Uhr liegen, bleiben
    /// unbeachtet: Eine einzige Zeile mit „9999999999999-…“ hielte die Uhr sonst für immer
    /// fest (Sicherheitsprüfung 14.12.2026, F-06c53df3f9).
    pub fn observe(&mut self, hlc: &str) {
        self.observe_at(hlc, now_ms());
    }

    fn observe_at(&mut self, hlc: &str, now: u64) {
        let Some((ms, c)) = parse_hlc(hlc) else {
            return;
        };
        if ms > now.saturating_add(MAX_SKEW_MS) {
            return;
        }
        let c = c.min(MAX_COUNTER);
        if ms > self.last_ms || (ms == self.last_ms && c > self.counter) {
            self.last_ms = ms;
            self.counter = c;
        }
    }
}

/// Registriert `nokus_hlc()` und `nokus_origin()` an einer Verbindung.
pub fn register(
    conn: &Connection,
    device: String,
    clock: Arc<Mutex<Hlc>>,
) -> Result<(), CoreError> {
    let dev = device.clone();
    conn.create_scalar_function("nokus_hlc", 0, FunctionFlags::SQLITE_UTF8, move |_| {
        let mut c = clock
            .lock()
            .map_err(|_| rusqlite::Error::UserFunctionError("Uhr gesperrt".into()))?;
        Ok(c.next(&dev))
    })?;
    conn.create_scalar_function(
        "nokus_origin",
        0,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        move |_| Ok(device.clone()),
    )?;
    Ok(())
}

fn pk_expr(prefix: &str, cols: &[&str]) -> String {
    let inner: Vec<String> = cols.iter().map(|c| format!("{prefix}.{c}")).collect();
    format!("json_array({})", inner.join(", "))
}

/// SQL der Migration: Spalten, Löschmarken-Tabelle, Trigger, Erstversion aller Zeilen.
pub fn migration_sql() -> String {
    migration_sql_for(&SYNC_TABLES[..V11_TABLES])
}

/// Trigger bis Migration 21 (ohne Änderungsnummer); Migration 23 ersetzt sie durch `triggers_sql`.
fn triggers_v11_sql(t: &str, cols: &[&str]) -> String {
    let new_pk = pk_expr("NEW", cols);
    let old_pk = pk_expr("OLD", cols);
    format!(
        "CREATE INDEX {t}_by_hlc ON {t}(hlc);
         CREATE TRIGGER sync_{t}_ins AFTER INSERT ON {t} FOR EACH ROW BEGIN
            DELETE FROM tombstone WHERE tbl = '{t}' AND pk = {new_pk};
            UPDATE {t} SET hlc = nokus_hlc(), origin = nokus_origin()
             WHERE rowid = NEW.rowid AND NEW.hlc = '';
         END;
         CREATE TRIGGER sync_{t}_upd AFTER UPDATE ON {t} FOR EACH ROW WHEN NEW.hlc IS OLD.hlc BEGIN
            UPDATE {t} SET hlc = nokus_hlc(), origin = nokus_origin() WHERE rowid = NEW.rowid;
         END;
         CREATE TRIGGER sync_{t}_del AFTER DELETE ON {t} FOR EACH ROW BEGIN
            INSERT INTO tombstone(tbl, pk, hlc, origin) VALUES ('{t}', {old_pk}, nokus_hlc(), nokus_origin())
            ON CONFLICT(tbl, pk) DO UPDATE SET hlc = excluded.hlc, origin = excluded.origin;
         END;\n"
    )
}

/// Migration 15: Fächerfarben und abgeglichene Einstellungen (z. B. WebUntis-Link).
pub fn migration_15_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE subject_color (
            subject TEXT PRIMARY KEY, palette INTEGER NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT ''
         );
         CREATE TABLE app_setting (
            key TEXT PRIMARY KEY, value TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT ''
         );\n",
    );
    for (t, cols) in &SYNC_TABLES[V11_TABLES..V15_TABLES] {
        sql.push_str(&triggers_v11_sql(t, cols));
    }
    sql
}

/// Migration 17: Abschluss-Prüfliste – „gesehen“-Haken je Person und letztes Füllen von Noten42
/// (Person leer = Lerngruppe).
pub fn migration_17_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE closing_mark (
            course TEXT NOT NULL REFERENCES course(id), half INTEGER NOT NULL,
            person TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL, value TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (course, half, person, kind)
         );\n",
    );
    for (t, cols) in &SYNC_TABLES[V15_TABLES..V17_TABLES] {
        sql.push_str(&triggers_v11_sql(t, cols));
    }
    sql
}

/// Migration 18: „Offen“ – Merker an einer Stunde, z. B. „nichts einzutragen“. Ohne Fremdschlüssel,
/// damit das Neuberechnen der Stunden nicht an einem Merker hängen bleibt.
pub fn migration_18_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE lesson_mark (
            lesson TEXT NOT NULL, kind TEXT NOT NULL, value TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (lesson, kind)
         );\n",
    );
    for (t, cols) in &SYNC_TABLES[V17_TABLES..V18_TABLES] {
        sql.push_str(&triggers_v11_sql(t, cols));
    }
    sql
}

/// Migration 19: Personenprofil – Gesprächsnotizen je Person und Lerngruppe (z. B.
/// Elternsprechtag). Personendaten: Löschfrist und Auskunft wie alles andere.
pub fn migration_19_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE person_note (
            id TEXT PRIMARY KEY, course TEXT NOT NULL, person TEXT NOT NULL,
            date TEXT NOT NULL, text TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT ''
         );
         CREATE INDEX person_note_person ON person_note(course, person);
",
    );
    for (t, cols) in &SYNC_TABLES[V18_TABLES..V19_TABLES] {
        sql.push_str(&triggers_v11_sql(t, cols));
    }
    sql
}

/// Migration 21: Häkchen-Listen je Lerngruppe (z. B. „Einverständnis zurück“) und die Häkchen je
/// Person. Keine Noten; Personendaten mit Löschfrist und Auskunft wie alles andere.
pub fn migration_21_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE checklist (
            id TEXT PRIMARY KEY, course TEXT NOT NULL, label TEXT NOT NULL,
            due TEXT NOT NULL DEFAULT '', position INTEGER NOT NULL DEFAULT 0,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT ''
         );
         CREATE INDEX checklist_course ON checklist(course);
         CREATE TABLE check_mark (
            checklist TEXT NOT NULL, person TEXT NOT NULL, done_on TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (checklist, person)
         );
",
    );
    for (t, cols) in &SYNC_TABLES[V19_TABLES..V21_TABLES] {
        sql.push_str(&triggers_v11_sql(t, cols));
    }
    sql
}

/// Trigger ab Migration 23: wie bisher Zeilenversion und Löschmarken, dazu die lokale
/// **Änderungsnummer** `lseq`. Sie steigt bei jeder Änderung einer Zeile auf diesem Gerät, auch
/// wenn die Änderung von einem anderen Gerät übernommen wurde. Partner bestätigen diese Nummer;
/// so reicht ein Gerät auch Änderungen dritter Geräte weiter (mehr als zwei Geräte).
///
/// - `_ins`: neue Zeile – eigene (hlc leer) bekommt Version und Gerät, jede eine Nummer
/// - `_upd`: eigene Änderung (hlc unverändert) – neue Version und Nummer
/// - `_got`: übernommene Änderung (hlc vom anderen Gerät gesetzt) – nur neue Nummer
///
/// Die Trigger ändern `lseq` selbst; die Bedingung `NEW.lseq IS OLD.lseq` verhindert, dass sie
/// sich gegenseitig erneut auslösen.
fn triggers_sql(t: &str, cols: &[&str]) -> String {
    let new_pk = pk_expr("NEW", cols);
    let old_pk = pk_expr("OLD", cols);
    format!(
        "CREATE INDEX {t}_by_lseq ON {t}(lseq);
         CREATE TRIGGER sync_{t}_ins AFTER INSERT ON {t} FOR EACH ROW BEGIN
            DELETE FROM tombstone WHERE tbl = '{t}' AND pk = {new_pk};
            UPDATE sync_counter SET n = n + 1;
            UPDATE {t} SET
                hlc = CASE WHEN NEW.hlc = '' THEN nokus_hlc() ELSE NEW.hlc END,
                origin = CASE WHEN NEW.hlc = '' THEN nokus_origin() ELSE NEW.origin END,
                lseq = (SELECT n FROM sync_counter)
             WHERE rowid = NEW.rowid;
         END;
         CREATE TRIGGER sync_{t}_upd AFTER UPDATE ON {t} FOR EACH ROW
          WHEN NEW.hlc IS OLD.hlc AND NEW.lseq IS OLD.lseq BEGIN
            UPDATE sync_counter SET n = n + 1;
            UPDATE {t} SET hlc = nokus_hlc(), origin = nokus_origin(),
                lseq = (SELECT n FROM sync_counter) WHERE rowid = NEW.rowid;
         END;
         CREATE TRIGGER sync_{t}_got AFTER UPDATE ON {t} FOR EACH ROW
          WHEN NEW.hlc IS NOT OLD.hlc AND NEW.lseq IS OLD.lseq BEGIN
            UPDATE sync_counter SET n = n + 1;
            UPDATE {t} SET lseq = (SELECT n FROM sync_counter) WHERE rowid = NEW.rowid;
         END;
         CREATE TRIGGER sync_{t}_del AFTER DELETE ON {t} FOR EACH ROW BEGIN
            INSERT INTO tombstone(tbl, pk, hlc, origin) VALUES ('{t}', {old_pk}, nokus_hlc(), nokus_origin())
            ON CONFLICT(tbl, pk) DO UPDATE SET hlc = excluded.hlc, origin = excluded.origin;
         END;\n"
    )
}

/// Migration 23: lokale Änderungsnummer (`lseq`) in allen abgeglichenen Tabellen und in den
/// Löschmarken, Zähler `sync_counter`, Bestätigung je Partner über die Nummer statt über die
/// Zeitstempel. Bestehende Zeilen bekommen Nummer 1, Partner stehen auf 0: Beim ersten Abgleich
/// nach dem Update geht alles einmal erneut hinüber (ändert nichts, was schon gleich ist).
///
/// Neue abgeglichene Tabellen späterer Migrationen brauchen die Spalten
/// `hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '', lseq INTEGER NOT NULL DEFAULT 0`
/// und `triggers_sql`.
pub fn migration_23_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE sync_counter (id INTEGER PRIMARY KEY CHECK (id = 1), n INTEGER NOT NULL);
         INSERT INTO sync_counter(id, n) VALUES (1, 1);
         ALTER TABLE sync_peer ADD COLUMN sent_seq INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE sync_peer ADD COLUMN recv_seq INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE tombstone ADD COLUMN lseq INTEGER NOT NULL DEFAULT 0;
         UPDATE tombstone SET lseq = 1;
         CREATE INDEX tombstone_by_lseq ON tombstone(lseq);
         CREATE TRIGGER sync_tombstone_ins AFTER INSERT ON tombstone FOR EACH ROW BEGIN
            UPDATE sync_counter SET n = n + 1;
            UPDATE tombstone SET lseq = (SELECT n FROM sync_counter) WHERE rowid = NEW.rowid;
         END;
         CREATE TRIGGER sync_tombstone_upd AFTER UPDATE ON tombstone FOR EACH ROW
          WHEN NEW.lseq IS OLD.lseq BEGIN
            UPDATE sync_counter SET n = n + 1;
            UPDATE tombstone SET lseq = (SELECT n FROM sync_counter) WHERE rowid = NEW.rowid;
         END;\n",
    );
    for (t, cols) in &SYNC_TABLES[..V21_TABLES] {
        // alte Trigger zuerst weg, sonst schreibt das Setzen der Nummer neue Versionen
        sql.push_str(&format!(
            "DROP TRIGGER sync_{t}_ins; DROP TRIGGER sync_{t}_upd; DROP TRIGGER sync_{t}_del;
             ALTER TABLE {t} ADD COLUMN lseq INTEGER NOT NULL DEFAULT 0;
             UPDATE {t} SET lseq = 1;\n"
        ));
        sql.push_str(&triggers_sql(t, cols));
    }
    sql
}

/// Migration 24: ausgegraute Zeilen in alten Listen. Nach dem Löschen einer Person bleibt an ihrer
/// Stelle in der Liste einer Lerngruppe eine leere Zeile – nur Lerngruppe und Stelle, nichts,
/// das auf die Person zurückführt. Kennung aus Lerngruppe und Stelle, damit zwei Geräte, die
/// beide löschen, dieselben Zeilen erzeugen.
pub fn migration_24_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE member_gap (
            id TEXT PRIMARY KEY, course TEXT NOT NULL, position INTEGER NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '',
            lseq INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX member_gap_course ON member_gap(course);\n",
    );
    for (t, cols) in &SYNC_TABLES[V21_TABLES..V24_TABLES] {
        sql.push_str(&triggers_sql(t, cols));
    }
    sql
}

/// Migration 25: Notenfragen vom 10.12.2026.
/// - `grade_flag`: je Lerngruppe, Halbjahr und Person `ungraded` („in diesem Halbjahr nicht
///   benotet“) oder `oral` („mündlich“: ohne Klausuren).
/// - `retention_hold`: Löschung einer Person zurückgestellt bis `until`, mit Grund.
/// - `assessment.n42`: Noten42-Spalte einer Klausur, 0 = nach Datum, 1 = K1, 2 = K2, 3 = keine.
pub fn migration_25_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE grade_flag (
            course TEXT NOT NULL, half INTEGER NOT NULL, person TEXT NOT NULL, kind TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '',
            lseq INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (course, half, person, kind)
         );
         CREATE TABLE retention_hold (
            person TEXT PRIMARY KEY, until TEXT NOT NULL, reason TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '',
            lseq INTEGER NOT NULL DEFAULT 0
         );
         ALTER TABLE assessment ADD COLUMN n42 INTEGER NOT NULL DEFAULT 0;
",
    );
    for (t, cols) in &SYNC_TABLES[V24_TABLES..V25_TABLES] {
        sql.push_str(&triggers_sql(t, cols));
    }
    sql
}

/// Migration 26: Gehen und Wiederkommen. Eine Mitgliedschaft bleibt eine Zeile je Person und
/// Lerngruppe; `membership_pause` hält Zeiträume dazwischen, in denen die Person nicht in der
/// Lerngruppe war (erster und letzter Tag der Pause). Kennung aus Lerngruppe, Person und Beginn.
pub fn migration_26_sql() -> String {
    let mut sql = String::from(
        "CREATE TABLE membership_pause (
            id TEXT PRIMARY KEY, course TEXT NOT NULL, person TEXT NOT NULL,
            start TEXT NOT NULL, end TEXT NOT NULL,
            hlc TEXT NOT NULL DEFAULT '', origin TEXT NOT NULL DEFAULT '',
            lseq INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX membership_pause_course ON membership_pause(course, person);\n",
    );
    for (t, cols) in &SYNC_TABLES[V25_TABLES..V26_TABLES] {
        sql.push_str(&triggers_sql(t, cols));
    }
    sql
}

/// Aktueller Stand des Zählers (höchste vergebene Änderungsnummer).
pub fn current_seq(conn: &Connection) -> Result<i64, CoreError> {
    Ok(conn.query_row("SELECT n FROM sync_counter", [], |r| r.get(0))?)
}

fn migration_sql_for(tables: &[(&str, &[&str])]) -> String {
    let mut sql = String::from(
        "CREATE TABLE tombstone (
            tbl TEXT NOT NULL, pk TEXT NOT NULL, hlc TEXT NOT NULL, origin TEXT NOT NULL,
            PRIMARY KEY (tbl, pk)
         );
         CREATE INDEX tombstone_by_hlc ON tombstone(hlc);\n",
    );
    for (t, cols) in tables {
        let new_pk = pk_expr("NEW", cols);
        let old_pk = pk_expr("OLD", cols);
        sql.push_str(&format!(
            "ALTER TABLE {t} ADD COLUMN hlc TEXT NOT NULL DEFAULT '';
             ALTER TABLE {t} ADD COLUMN origin TEXT NOT NULL DEFAULT '';
             UPDATE {t} SET hlc = nokus_hlc(), origin = nokus_origin();
             CREATE INDEX {t}_by_hlc ON {t}(hlc);
             CREATE TRIGGER sync_{t}_ins AFTER INSERT ON {t} FOR EACH ROW BEGIN
                DELETE FROM tombstone WHERE tbl = '{t}' AND pk = {new_pk};
                UPDATE {t} SET hlc = nokus_hlc(), origin = nokus_origin()
                 WHERE rowid = NEW.rowid AND NEW.hlc = '';
             END;
             CREATE TRIGGER sync_{t}_upd AFTER UPDATE ON {t} FOR EACH ROW WHEN NEW.hlc IS OLD.hlc BEGIN
                UPDATE {t} SET hlc = nokus_hlc(), origin = nokus_origin() WHERE rowid = NEW.rowid;
             END;
             CREATE TRIGGER sync_{t}_del AFTER DELETE ON {t} FOR EACH ROW BEGIN
                INSERT INTO tombstone(tbl, pk, hlc, origin) VALUES ('{t}', {old_pk}, nokus_hlc(), nokus_origin())
                ON CONFLICT(tbl, pk) DO UPDATE SET hlc = excluded.hlc, origin = excluded.origin;
             END;\n"
        ));
    }
    sql
}

/// SQL-Bedingung „`col` ist eine plausible Version“, wie `plausible_hlc`: Aufbau
/// `<13 Ziffern>-<4 Ziffern>-<Gerät>` und höchstens `MAX_SKEW_MS` vor der eigenen Uhr.
fn plausible_sql(col: &str) -> String {
    let bound = now_ms().saturating_add(MAX_SKEW_MS).min(MAX_MS);
    format!(
        "({col} GLOB '{}-{}-?*' AND substr({col}, 1, 13) <= '{bound:013}')",
        "[0-9]".repeat(13),
        "[0-9]".repeat(4)
    )
}

/// Versionen, die nicht plausibel sind (unlesbar, alter fünfstelliger Zähler oder mehr als
/// `MAX_SKEW_MS` in der Zukunft), neu stempeln: Die Zeile bzw. Löschmarke bekommt eine frische
/// Version dieses Geräts und eine neue Änderungsnummer und geht so beim nächsten Abgleich neu
/// hinaus. Sonst lehnte jeder Partner sie für immer ab, und die Uhr dieses Geräts liefe nie an ihr
/// vorbei (Gegenprüfung 14.12.2026, F1: z. B. Uhr war über einen Tag vorgestellt und wurde
/// zurückgestellt, oder eine Sicherung mit solchen Versionen).
///
/// Läuft beim Öffnen und nach dem Wiederherstellen (Sicherung, Stand vor dem Abgleich). Braucht
/// das Schema ab Migration 23 (Trigger mit Änderungsnummer). Ergebnis: Anzahl neu gestempelter
/// Einträge.
pub fn restamp_implausible(conn: &Connection) -> Result<usize, CoreError> {
    let ok = plausible_sql("hlc");
    let mut n = 0;
    for (t, _) in SYNC_TABLES {
        // `hlc = hlc` löst den Trigger `sync_{t}_upd` aus: neue Version, Gerät, Nummer
        n += conn.execute(&format!("UPDATE {t} SET hlc = hlc WHERE NOT {ok}"), [])?;
    }
    n += conn.execute(
        &format!("UPDATE tombstone SET hlc = nokus_hlc(), origin = nokus_origin() WHERE NOT {ok}"),
        [],
    )?;
    Ok(n)
}

/// Größte gespeicherte **plausible** HLC (um die Uhr nach dem Öffnen nicht zurücklaufen zu
/// lassen, und als `upto` eines Pakets). Unplausible zählen nicht: Die Uhr übernähme sie ohnehin
/// nicht, und ein Paket mit ihnen als `upto` lehnte der Partner früher ganz ab.
pub fn max_hlc(conn: &Connection) -> Result<Option<String>, CoreError> {
    let ok = plausible_sql("hlc");
    let mut parts: Vec<String> = SYNC_TABLES
        .iter()
        .map(|(t, _)| format!("SELECT max(hlc) AS h FROM {t} WHERE {ok}"))
        .collect();
    parts.push(format!("SELECT max(hlc) AS h FROM tombstone WHERE {ok}"));
    let sql = format!("SELECT max(h) FROM ({})", parts.join(" UNION ALL "));
    Ok(conn.query_row(&sql, [], |r| r.get::<_, Option<String>>(0))?)
}

/// Feste Kennung für Erzeugtes: auf jedem Gerät gleich, wenn dieselben Merkmale vorliegen
/// (z. B. Stunde = Lerngruppe + Datum + Beginn). Verhindert Dubletten nach dem Abgleich.
pub fn stable_id(parts: &str) -> uuid::Uuid {
    uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_OID,
        format!("nokus|{parts}").as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use time::macros::date;

    fn open(dir: &tempfile::TempDir, name: &str) -> Store {
        Store::open(&dir.path().join(name), &[3u8; 32]).unwrap()
    }

    fn row(store: &Store, id: &str) -> (String, String) {
        store
            .conn()
            .query_row(
                "SELECT hlc, origin FROM school_year WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    /// H2 (Datenbankprüfung 19.12.2026): Jede abgeglichene Tabelle bekommt ihre Trigger aus genau
    /// einer Migration mit begrenztem Ausschnitt. Eine neue Tabelle in `SYNC_TABLES` braucht eine
    /// neue Migration mit eigenem `V<NN>_TABLES`; dann diese Zeile auf die neue Grenze setzen.
    #[test]
    fn jede_abgeglichene_tabelle_hat_ihre_migration() {
        assert_eq!(
            V26_TABLES,
            SYNC_TABLES.len(),
            "Neue Tabelle in SYNC_TABLES: eigene Migration mit eigenem Ausschnitt anlegen"
        );
    }

    #[test]
    fn zaehler_bleibt_vierstellig_und_sortierbar() {
        let mut h = Hlc::default();
        // Uhr eines anderen Geräts weit voraus: alle folgenden Zeitmarken zählen hoch
        h.observe(&format!("{:013}-0000-x", 9_999_999_999_999u64 - 5));
        let mut prev = String::new();
        for _ in 0..25_000 {
            let s = h.next("dev");
            assert_eq!(s.len(), 13 + 1 + 4 + 1 + 3, "{s}");
            assert!(s > prev, "{s} nach {prev}");
            prev = s;
        }
        // Fremder Zähler mit fünf Stellen (alter Stand) bricht nichts
        let mut g = Hlc::default();
        g.observe("0000000000001-12345-y");
        assert!(g.next("d").starts_with(&format!("{:013}", g.last_ms)));
    }

    fn tombstones(store: &Store) -> i64 {
        store
            .conn()
            .query_row(
                "SELECT count(*) FROM tombstone WHERE tbl = 'school_year'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn uhr_laeuft_nie_zurueck() {
        let mut c = Hlc::default();
        let a = c.next("A");
        // anderes Gerät mit vorgehender Uhr (eine Stunde)
        let ahead = now_ms() + 3_600_000;
        c.observe(&format!("{ahead:013}-0005-B"));
        let b = c.next("A");
        assert!(b > a);
        assert!(b.starts_with(&format!("{ahead:013}-0006-")));
    }

    #[test]
    fn uhr_uebernimmt_keine_versionen_weit_in_der_zukunft() {
        // Sicherheitsprüfung 14.12.2026 (F-06c53df3f9)
        let mut c = Hlc::default();
        let a = c.next("A");
        c.observe("9999999999999-9999-B");
        c.observe(&format!("{:013}-0000-B", now_ms() + MAX_SKEW_MS + 60_000));
        // unlesbar oder nicht dreizehnstellig
        c.observe("99999999999999-0000-B");
        c.observe("1-1-B");
        c.observe("abc");
        let b = c.next("A");
        assert!(b > a);
        assert_eq!(b.len(), a.len());
        assert!(b[..13].parse::<u64>().unwrap() <= now_ms() + 1);
        assert!(!plausible_hlc("9999999999999-0000-B"));
        assert!(!plausible_hlc("1"));
        assert!(!plausible_hlc(""));
        assert!(plausible_hlc(&b));
        // Am Ende des Wertebereichs läuft nichts über: bleibt dreizehnstellig
        let mut c = Hlc {
            last_ms: MAX_MS,
            counter: MAX_COUNTER,
        };
        c.tick(MAX_MS + 5);
        assert_eq!((c.last_ms, c.counter), (MAX_MS, MAX_COUNTER));
    }

    #[test]
    fn trigger_setzen_version_und_loeschmarke() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = open(&dir, "a.db");
        let device = s.device_id().unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NW",
            )
            .unwrap();
        let id = y.id.to_string();
        let (h1, origin) = row(&s, &id);
        assert!(!h1.is_empty());
        assert_eq!(origin, device);

        s.conn()
            .execute("UPDATE school_year SET land = 'NRW' WHERE id = ?1", [&id])
            .unwrap();
        let (h2, _) = row(&s, &id);
        assert!(h2 > h1, "Änderung muss die Version erhöhen");

        s.conn()
            .execute("DELETE FROM school_year WHERE id = ?1", [&id])
            .unwrap();
        assert_eq!(tombstones(&s), 1);
        let pk: String = s
            .conn()
            .query_row("SELECT pk FROM tombstone", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pk, format!("[\"{id}\"]"));

        // Wieder angelegt: Löschmarke verschwindet, Version ist neuer als vorher
        s.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NW",
        )
        .unwrap();
        assert_eq!(tombstones(&s), 0);
        assert!(row(&s, &id).0 > h2);
    }

    #[test]
    fn uhr_setzt_nach_dem_oeffnen_fort() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = open(&dir, "a.db");
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NW",
            )
            .unwrap();
        let id = y.id.to_string();
        // Version in der Zukunft (z. B. von einem Gerät mit vorgehender Uhr, eine Stunde)
        let ahead = format!("{:013}-0000-X", now_ms() + 3_600_000);
        s.conn()
            .execute(
                "UPDATE school_year SET hlc = ?2 WHERE id = ?1",
                [&id, &ahead],
            )
            .unwrap();
        drop(s);
        let s = open(&dir, "a.db");
        s.conn()
            .execute("UPDATE school_year SET land = 'NRW' WHERE id = ?1", [&id])
            .unwrap();
        assert!(row(&s, &id).0 > ahead);
    }

    #[test]
    fn unplausible_versionen_werden_beim_oeffnen_neu_gestempelt() {
        // Gegenprüfung 14.12.2026 (F1)
        let dir = tempfile::tempdir().unwrap();
        let s = open(&dir, "a.db");
        let device = s.device_id().unwrap();
        let ahead = format!("{:013}-0000-X", now_ms() + 3_600_000);
        for (k, h) in [
            ("zukunft", "9999999999999-0000-X".to_string()),
            ("fuenfstellig", "0000000000001-12345-X".to_string()),
            ("kaputt", "abc".to_string()),
            ("ok", ahead.clone()),
        ] {
            s.conn()
                .execute(
                    "INSERT INTO app_setting(key, value, hlc, origin) VALUES (?1, '1', ?2, 'X')",
                    [k, &h],
                )
                .unwrap();
        }
        s.conn()
            .execute(
                "INSERT INTO tombstone(tbl, pk, hlc, origin)
                 VALUES ('app_setting', '[\"weg\"]', '9999999999999-0000-X', 'X')",
                [],
            )
            .unwrap();
        // Höchste Version zählt nur Plausibles
        assert_eq!(max_hlc(s.conn()).unwrap().as_deref(), Some(ahead.as_str()));
        let seq = current_seq(s.conn()).unwrap();
        drop(s);
        let s = open(&dir, "a.db");
        let get = |k: &str| -> (String, String, i64) {
            s.conn()
                .query_row(
                    "SELECT hlc, origin, lseq FROM app_setting WHERE key = ?1",
                    [k],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap()
        };
        for k in ["zukunft", "fuenfstellig", "kaputt"] {
            let (h, origin, lseq) = get(k);
            assert!(plausible_hlc(&h), "{k}: {h}");
            assert!(h > ahead, "{k}: neue Version nach allem Plausiblen");
            assert_eq!(origin, device);
            assert!(lseq > seq, "{k}: neue Änderungsnummer");
        }
        // Plausible bleibt unberührt
        assert_eq!(get("ok").0, ahead);
        let (th, tseq): (String, i64) = s
            .conn()
            .query_row("SELECT hlc, lseq FROM tombstone", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert!(plausible_hlc(&th), "{th}");
        assert!(tseq > seq);
        // Beim nächsten Öffnen ändert sich nichts mehr
        let before = current_seq(s.conn()).unwrap();
        drop(s);
        let s = open(&dir, "a.db");
        assert_eq!(current_seq(s.conn()).unwrap(), before);
    }

    fn ids(store: &Store, table: &str) -> Vec<String> {
        let mut st = store
            .conn()
            .prepare(&format!("SELECT id FROM {table} ORDER BY id"))
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn zwei_geraete_erzeugen_dieselben_kennungen() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = open(&dir, "a.db");
        let mut b = open(&dir, "b.db");
        assert_ne!(a.device_id().unwrap(), b.device_id().unwrap());
        let today = date!(2026 - 11 - 30);
        crate::demo::build(&mut a, today).unwrap();
        crate::demo::build(&mut b, today).unwrap();
        for t in [
            "school_year",
            "period",
            "calendar_exception",
            "course",
            "lesson",
            "grade_node",
        ] {
            let (ia, ib) = (ids(&a, t), ids(&b, t));
            assert!(!ia.is_empty(), "{t}: keine Daten");
            assert_eq!(ia, ib, "{t}: Kennungen unterscheiden sich");
        }
    }

    #[test]
    fn feste_kennung_ist_reproduzierbar() {
        assert_eq!(
            stable_id("course|x|Q1 D GK1"),
            stable_id("course|x|Q1 D GK1")
        );
        assert_ne!(
            stable_id("course|x|Q1 D GK1"),
            stable_id("course|x|Q1 D GK2")
        );
    }
}
