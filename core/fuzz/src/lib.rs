//! Gemeinsame Hilfen der Fuzz-Ziele: Vorlagen-Datenbanken mit **erfundenen** Daten
//! (`demo::build_unmarked`), Startkorpus, Arbeitskopien je Durchlauf.
//!
//! Die Vorlagen entstehen beim ersten Start eines Ziels in `vorlagen/<ziel>/` (nicht im Repo)
//! und werden danach wiederverwendet, damit Gerätekennungen und Paketstempel im Korpus zu ihnen
//! passen. Wird eine Vorlage neu erzeugt, leert das Ziel seinen Korpus und legt den Startkorpus
//! neu an.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use nokus_core::Store;
use rusqlite::Connection;

pub use nokus_core;

/// Feste Schlüssel (nur erfundene Daten).
pub const KEY_SENDER: [u8; 32] = [0x41; 32];
pub const KEY_RECEIVER: [u8; 32] = [0x42; 32];
pub const KEY_TARGET: [u8; 32] = [0x43; 32];
/// Rohschlüssel als „Passwort“ der Testsicherung: SQLCipher liest `x'…'` als Schlüssel ohne
/// Schlüsselableitung, so kostet ein Durchlauf Millisekunden statt einer PBKDF2-Runde.
pub const BACKUP_RAW_PASSWORD: &str =
    "x'4444444444444444444444444444444444444444444444444444444444444444'";
/// Passwort neu geschriebener Testsicherungen (CLAUDE.md)
pub const BACKUP_PASSWORD: &str = "NoKuS-Probe-Sicherung";

pub fn fuzz_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn hex(key: &[u8]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// Arbeitsordner dieses Prozesses (wird beim Beenden gelöscht).
pub fn scratch() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        tempfile::Builder::new()
            .prefix("nokus-fuzz")
            .tempdir()
            .unwrap()
    })
    .path()
}

/// Datenbankdatei samt `-wal`/`-shm` entfernen.
pub fn remove_db(p: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", p.display()));
    }
}

/// Frische Arbeitskopie einer Vorlage.
pub fn fresh_copy(template: &Path, name: &str) -> PathBuf {
    let dst = scratch().join(name);
    remove_db(&dst);
    std::fs::copy(template, &dst).unwrap();
    dst
}

/// Rohe SQLCipher-Verbindung mit Schlüssel (wie `Store::open`, Fassung 4).
pub fn raw_conn(path: &Path, key_or_password: &str) -> Connection {
    let c = Connection::open(path).unwrap();
    c.execute_batch("PRAGMA cipher_default_compatibility = 4;")
        .unwrap();
    c.pragma_update(None, "key", key_or_password).unwrap();
    c
}

pub fn raw_key(key: &[u8; 32]) -> String {
    format!("x'{}'", hex(key))
}

/// Rohe Verbindung, an der die Abgleich-Trigger laufen (für Änderungen am Startkorpus).
pub fn raw_conn_with_triggers(path: &Path, key: &[u8; 32], device: &str) -> Connection {
    let c = raw_conn(path, &raw_key(key));
    nokus_core::syncmeta::register(
        &c,
        device.to_string(),
        Arc::new(Mutex::new(nokus_core::syncmeta::Hlc::default())),
    )
    .unwrap();
    c
}

/// Ordner einer Vorlage; `build` legt sie an, wenn die Marke `fertig` fehlt. Liefert, ob neu
/// angelegt wurde (dann ist der Korpus zu erneuern).
pub fn template_dir(target: &str, build: impl FnOnce(&Path)) -> (PathBuf, bool) {
    let dir = fuzz_dir().join("vorlagen").join(target);
    if dir.join("fertig").exists() {
        return (dir, false);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    build(&dir);
    std::fs::write(dir.join("fertig"), b"").unwrap();
    // alter Korpus passt nicht mehr zu den neuen Kennungen
    let corpus = fuzz_dir().join("corpus").join(target);
    let _ = std::fs::remove_dir_all(&corpus);
    std::fs::create_dir_all(&corpus).unwrap();
    (dir, true)
}

/// Startkorpus-Datei schreiben (überschreibt nichts Vorhandenes).
pub fn seed(target: &str, name: &str, bytes: &[u8]) {
    let dir = fuzz_dir().join("corpus").join(target);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    if !p.exists() {
        std::fs::write(p, bytes).unwrap();
    }
}

pub fn store(path: &Path, key: &[u8; 32]) -> Store {
    Store::open(path, key).unwrap()
}

/// Spalten einer Tabelle.
pub fn columns(c: &Connection, table: &str) -> Vec<String> {
    let mut st = c
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
        .unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Jede abgeglichene Tabelle einmal „ändern“ (gleicher Wert, die Trigger vergeben eine neue
/// Version) und die letzte Zeile löschen (Löschmarke). So enthält das nächste Paket Änderungen
/// und Löschmarken aller Tabellen.
pub fn touch_all_tables(c: &Connection, delete_every: usize) {
    for (i, (t, keys)) in nokus_core::syncmeta::SYNC_TABLES.iter().enumerate() {
        let cols = columns(c, t);
        if let Some(col) = cols.iter().find(|col| {
            !keys.contains(&col.as_str()) && !["hlc", "origin", "lseq"].contains(&col.as_str())
        }) {
            let _ = c.execute(
                &format!("UPDATE {t} SET {col} = {col} WHERE rowid IN (SELECT rowid FROM {t} ORDER BY rowid LIMIT 3)"),
                [],
            );
        }
        if delete_every > 0 && i % delete_every == 0 {
            let _ = c.execute(
                &format!("DELETE FROM {t} WHERE rowid = (SELECT max(rowid) FROM {t})"),
                [],
            );
        }
    }
}

/// Verbindung, die nur aus vorgegebenen Bytes liest und alles Geschriebene verwirft.
pub struct FakeConn<'a> {
    pub input: &'a [u8],
    pub written: usize,
}

impl std::io::Read for FakeConn<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(self.input.len());
        buf[..n].copy_from_slice(&self.input[..n]);
        self.input = &self.input[n..];
        Ok(n)
    }
}

impl std::io::Write for FakeConn<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.written += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl nokus_core::wlan::Conn for FakeConn<'_> {
    fn arm(&mut self, _wait: std::time::Duration) -> std::io::Result<()> {
        Ok(())
    }
}

/// Ein WLAN-Rahmen (4 Byte Länge, Big Endian, + Inhalt).
pub fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

/// Vorlage für die Paket-Ziele: Sender A (Beispieldaten) und Empfänger C, einmal vollständig
/// abgeglichen. Danach hat C eigene unbestätigte Änderungen (für „Bitte entscheiden“), A
/// Änderungen und Löschungen in allen Tabellen.
pub struct PackageTemplate {
    pub receiver_db: PathBuf,
    pub sender_id: String,
    pub receiver_id: String,
    pub seeds: Vec<Vec<u8>>,
}

pub fn package_template(target: &str) -> PackageTemplate {
    let (dir, fresh) = template_dir(target, |d| {
        let today = time::macros::date!(2026 - 11 - 30);
        let (a_path, c_path) = (d.join("sender.db"), d.join("empfaenger.db"));
        let mut a = store(&a_path, &KEY_SENDER);
        nokus_core::demo::build_unmarked(&mut a, today).unwrap();
        let mut c = store(&c_path, &KEY_RECEIVER);
        let (aid, cid) = (a.device_id().unwrap(), c.device_id().unwrap());
        for _ in 0..2 {
            let p = a.export_changes(&cid).unwrap();
            c.apply_changes(&p).unwrap();
            let p = c.export_changes(&aid).unwrap();
            a.apply_changes(&p).unwrap();
        }
        drop(a);
        drop(c);
        touch_all_tables(&raw_conn_with_triggers(&c_path, &KEY_RECEIVER, &cid), 0);
        touch_all_tables(&raw_conn_with_triggers(&a_path, &KEY_SENDER, &aid), 3);
        std::fs::write(d.join("ids.txt"), format!("{aid}\n{cid}\n")).unwrap();
        // Startkorpus: Änderungen seit dem Abgleich und ein vollständiges Paket
        let a = store(&a_path, &KEY_SENDER);
        let changes = a.export_changes(&cid).unwrap().to_json().unwrap();
        let full = a
            .export_changes("00000000-0000-7000-8000-000000000000")
            .unwrap()
            .to_json()
            .unwrap();
        std::fs::write(d.join("seed-aenderungen.json"), changes).unwrap();
        std::fs::write(d.join("seed-vollstaendig.json"), full).unwrap();
    });
    let ids = std::fs::read_to_string(dir.join("ids.txt")).unwrap();
    let mut ids = ids.lines();
    let (sender_id, receiver_id) = (
        ids.next().unwrap().to_string(),
        ids.next().unwrap().to_string(),
    );
    let seeds: Vec<Vec<u8>> = ["seed-aenderungen.json", "seed-vollstaendig.json"]
        .iter()
        .map(|n| std::fs::read(dir.join(n)).unwrap())
        .collect();
    let _ = fresh;
    PackageTemplate {
        receiver_db: dir.join("empfaenger.db"),
        sender_id,
        receiver_id,
        seeds,
    }
}

/// Paket beim Empfänger übernehmen und das Ergebnis so benutzen, wie die App es tut:
/// Konflikte anzeigen und entscheiden, Antwortpaket erstellen, Löschmarken aufräumen.
pub fn apply_and_use(t: &PackageTemplate, pkg: &nokus_core::replica::Package) {
    let db = fresh_copy(&t.receiver_db, "empfaenger.db");
    let mut st = store(&db, &KEY_RECEIVER);
    let _ = st.check_package(pkg);
    let applied = st.apply_changes(pkg);
    if applied.is_ok() {
        // Dasselbe Paket ein zweites Mal: muss als alt abgelehnt werden, nicht abstürzen
        let _ = st.apply_changes(pkg);
    }
    if let Ok(conflicts) = st.sync_conflicts() {
        for (i, c) in conflicts.iter().enumerate() {
            let _ = st.describe_conflict(c);
            let _ = match i % 3 {
                0 => st.resolve_conflict(c.id, true),
                1 => st.resolve_conflict(c.id, false),
                _ => st.dismiss_conflict(c.id),
            };
        }
    }
    let _ = st.export_changes(&t.sender_id);
    let _ = st.purge_tombstones();
    drop(st);
    // Wieder öffnen: übernommene Werte dürfen das Öffnen (Neustempeln, Aufräumen) nicht stören
    let st = Store::open(&db, &KEY_RECEIVER);
    assert!(
        st.is_ok(),
        "Öffnen nach dem Übernehmen schlägt fehl: {:?}",
        st.err()
    );
}

/// Zeitpunkt im alten (`time`-Textform bis Fassung 27) oder neuen Format (RFC 3339) mit frei
/// gewählten Feldern, auch am Rand des Wertebereichs.
#[derive(Debug, arbitrary::Arbitrary)]
pub struct TimeLike {
    pub year: i16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub offset_hour: i8,
    pub offset_minute: u8,
    pub rfc3339: bool,
    pub edge_year: bool,
}

impl TimeLike {
    pub fn text(&self) -> String {
        let (mut h, mi, s) = (self.hour % 25, self.minute % 61, self.second % 61);
        let mut oh = self.offset_hour % 26;
        let om = self.offset_minute % 60;
        let mut rfc3339 = self.rfc3339;
        // Rand des Wertebereichs von `time`: spät am letzten Tag mit Versatz nach Westen bzw.
        // früh am ersten Tag mit Versatz nach Osten (in UTC dann außerhalb)
        let (year, mo, d) = if self.edge_year {
            let shift = 1 + (self.offset_hour.unsigned_abs() % 23) as i8;
            if self.year >= 0 {
                h = 20 + self.hour % 4;
                oh = -shift;
                (9999, 12, 31)
            } else {
                h = self.hour % 4;
                oh = shift;
                rfc3339 = false; // RFC 3339 kennt keine negativen Jahre
                (-9999, 1, 1)
            }
        } else {
            (self.year as i32, self.month % 13, self.day % 32)
        };
        if rfc3339 {
            format!(
                "{year:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.123{}{:02}:{om:02}",
                if oh < 0 { '-' } else { '+' },
                oh.unsigned_abs()
            )
        } else {
            format!(
                "{year}-{mo:02}-{d:02} {h}:{mi:02}:{s:02}.45 {}{:02}:{om:02}:00",
                if oh < 0 { '-' } else { '+' },
                oh.unsigned_abs()
            )
        }
    }
}
