//! Ordner-Weg (Sync.md, Weg B): Abgleich über einen Ordner, den beide Geräte sehen
//! (iCloud Drive, OneDrive, Nextcloud …). Im Ordner liegen nur verschlüsselte Dateien.
//!
//! - **Eine Datei je Richtung:** `<Absender>__<Empfänger>.nokus-sync`. Da jedes Paket alles
//!   Unbestätigte enthält, ersetzt die neue Datei die alte; jede Datei schreibt nur ihr Absender
//!   (keine Konfliktkopien durch gleichzeitiges Schreiben).
//! - **Hallo-Nachricht** der Kopplung: `<Absender>__<Empfänger>.nokus-hello`.
//! - Dateinamen enthalten nur die zufälligen Gerätekennungen, keine Namen.
//! - Schreiben erst in eine `.tmp`-Datei, dann umbenennen (keine halben Dateien im Ordner).
//! - Vor dem Zusammenführen kann eine **Sicherung** des eigenen Stands angelegt werden
//!   (`snapshot`), verschlüsselt mit dem Geräteschlüssel; ein Schritt zurück.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use crate::backup::{path_str, remove_db_files, replace_db, set_aside_before};
use crate::pairing::PairingInfo;
use crate::replica::ApplyReport;
use crate::store::{to_hex, Store};
use crate::CoreError;

pub const EXT_PACKAGE: &str = "nokus-sync";
pub const EXT_HELLO: &str = "nokus-hello";
/// Löschmarken bleiben mindestens so lange; danach entfernt, sobald jeder Partner sie bestätigt
/// hat (ohne Partner sofort).
pub const TOMBSTONE_KEEP_DAYS: i64 = 90;

/// Ergebnis eines Abgleichs über den Ordner.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct FolderReport {
    /// Kopplung, die durch eine Hallo-Nachricht im Ordner abgeschlossen wurde
    pub paired: Option<PairingInfo>,
    /// übernommene Pakete: (Name des Partners, Ergebnis)
    pub received: Vec<(String, ApplyReport)>,
    /// geschriebene Pakete
    pub written: u32,
    /// aufgeräumte Dateien
    pub removed: u32,
    /// Sicherung vor dem Zusammenführen angelegt
    pub snapshot: bool,
    /// Dateien, die der Cloud-Dienst noch nicht heruntergeladen hat (iCloud-Platzhalter)
    pub pending_downloads: Vec<PathBuf>,
    /// Fehler je Partner (der Abgleich mit anderen läuft trotzdem)
    pub errors: Vec<String>,
    /// Ein Partner hat ein eigenes Schuljahr für denselben Zeitraum: getrennt eingerichtet
    pub separate_setup: bool,
}

fn io(e: std::io::Error) -> CoreError {
    CoreError::Data(format!("Abgleichordner: {e}"))
}

/// Höchstgröße eines Pakets im Ordner (wie ein Paket über WLAN). Größere Dateien werden nicht
/// gelesen: Sonst brächte eine riesige Datei im Ordner die App bei jedem Abgleich zum Absturz
/// (Sicherheitsprüfung 14.12.2026, F-5acf8c12b1).
pub const MAX_PACKAGE_FILE: u64 = crate::wlan::MAX_FRAME as u64;
/// Höchstgröße einer Hallo-Nachricht (Kennung, Schlüssel, Gerätename).
pub const MAX_HELLO_FILE: u64 = 64 * 1024;

/// Dateiname für ein Gerätepaar. Nur gültige Gerätekennungen, damit kein Name aus dem Ordner
/// hinausführt (Sicherheitsprüfung 14.12.2026, F-498058ca45).
fn file_name(from: &str, to: &str, ext: &str) -> Result<String, CoreError> {
    if !crate::pairing::is_device_id(from) || !crate::pairing::is_device_id(to) {
        return Err(CoreError::Data(
            "Abgleichordner: ungültige Gerätekennung.".into(),
        ));
    }
    Ok(format!("{from}__{to}.{ext}"))
}

/// Datei aus dem Abgleichordner lesen, höchstens `max` Bytes. Nur gewöhnliche Dateien, keine
/// Verknüpfungen. Die Größe wird an der geöffneten Datei geprüft und beim Lesen begrenzt, damit
/// sie sich zwischen Prüfen und Lesen nicht ändern kann.
fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, CoreError> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path).map_err(io)?;
    if !meta.file_type().is_file() {
        return Err(CoreError::Data(format!(
            "Abgleichordner: „{}“ ist keine gewöhnliche Datei.",
            path.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
    let too_big = || {
        CoreError::Data(format!(
            "Abgleichordner: „{}“ ist zu groß und wird nicht gelesen.",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))
    };
    let file = std::fs::File::open(path).map_err(io)?;
    if file.metadata().map_err(io)?.len() > max {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() as u64 > max {
        return Err(too_big());
    }
    Ok(bytes)
}

/// Zerlegt einen Dateinamen: (Absender, Empfänger, Endung, Konfliktkopie?)
fn parse_name(name: &str) -> Option<(String, String, String, bool)> {
    let (stem, ext) = name.rsplit_once('.')?;
    let (from, to) = stem.split_once("__")?;
    let copy = to.contains(' ') || from.contains(' ');
    let to = to.split(' ').next().unwrap_or(to);
    Some((from.to_string(), to.to_string(), ext.to_string(), copy))
}

pub(crate) fn sha_hex(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

/// Atomar schreiben: erst `.tmp`, dann umbenennen. Eine vorhandene `.tmp` (Rest oder von
/// anderer Hand angelegte Verknüpfung) wird zuerst entfernt – `remove_file` entfernt bei einer
/// Verknüpfung nur sie selbst, nicht ihr Ziel – und die neue nur neu angelegt (`create_new`),
/// nie durch eine Verknüpfung hindurch geschrieben (Sicherheitsprüfung 14.12.2026,
/// X-96e5c19236).
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    match std::fs::symlink_metadata(&tmp) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {
            return Err(CoreError::Data(format!(
                "Abgleichordner: „{}“ ist ein Ordner.",
                tmp.display()
            )));
        }
        Ok(m) => {
            let removed = if m.file_type().is_symlink() {
                // Verzeichnis-Verknüpfungen (Windows) entfernt remove_dir, Datei-Links remove_file
                std::fs::remove_file(&tmp).or_else(|_| std::fs::remove_dir(&tmp))
            } else {
                std::fs::remove_file(&tmp)
            };
            removed.map_err(io)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(io)?;
    f.write_all(bytes).map_err(io)?;
    f.sync_all().map_err(io)?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(io)?;
    Ok(())
}

/// Hallo-Nachricht der Kopplung in den Ordner legen.
pub fn write_hello(dir: &Path, hello: &[u8]) -> Result<PathBuf, CoreError> {
    let (from, to) = Store::sealed_sender(hello)?;
    let path = dir.join(file_name(&from, &to, EXT_HELLO)?);
    write_atomic(&path, hello)?;
    Ok(path)
}

/// Stand vor dem letzten Abgleich zurückholen: ersetzt die Datenbank `db` durch die Sicherung.
/// Vorher müssen alle Verbindungen zu `db` geschlossen sein. Danach den Abgleich anhalten,
/// sonst kommen dieselben Änderungen beim nächsten Mal wieder.
///
/// Kopplungen kommen **nicht** aus der Sicherung, sondern bleiben, wie sie jetzt sind: Eine
/// inzwischen aufgehobene Kopplung (z. B. verlorenes Gerät) lebte sonst wieder auf
/// (Sicherheitsprüfung 14.12.2026, X-794ef8fee2). Ebenso bleiben Zähler und Paketstempel auf dem
/// jetzigen Stand, damit nichts doppelt vergeben wird. Lässt sich die jetzige Datenbank nicht
/// lesen, bricht das Zurückholen ab: Sonst gingen Kopplungen, Zähler und Paketstempel still
/// verloren, und eigene Änderungen gälten danach als schon bestätigt (Gegenprüfung 14.12.2026,
/// F5). Gibt es gar keine jetzige Datenbank, enthält der zurückgeholte Stand keine Kopplung.
pub fn restore_snapshot(db: &Path, snapshot: &Path, key: &[u8]) -> Result<(), CoreError> {
    drop(Store::open_with(snapshot, key, false)?);
    let live = current_sync_state(db, key)?;
    // Erst daneben kopieren, dann in einem Schritt ersetzen
    let tmp = PathBuf::from(format!("{}.restore", db.display()));
    remove_db_files(&tmp)?;
    std::fs::copy(snapshot, &tmp).map_err(io)?;
    {
        // Erst Zähler und Stempel übernehmen, dann neu stempeln: Neu gestempelte Einträge
        // bekommen so Nummern über allem, was Partner schon bestätigt haben
        let mut restored = Store::open_with(&tmp, key, false)?;
        let tx = restored.conn_mut().transaction()?;
        tx.execute_batch("DELETE FROM sync_pairing; DELETE FROM sync_pairing_pending;")?;
        if let Some(live) = &live {
            for (peer, label, k, created, confirmed) in &live.pairings {
                tx.execute(
                    "INSERT INTO sync_pairing(peer, label, key, created, confirmed)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![peer, label, k, created, confirmed],
                )?;
            }
            if let Some((secret, pair_secret, label, created)) = &live.pending {
                tx.execute(
                    "INSERT INTO sync_pairing_pending(id, secret, pair_secret, label, created)
                     VALUES (1, ?1, ?2, ?3, ?4)",
                    params![secret, pair_secret, label, created],
                )?;
            }
            tx.execute("UPDATE sync_counter SET n = max(n, ?1)", [live.counter])?;
            if let Some(issued) = &live.issued {
                tx.execute(
                    "INSERT INTO meta(key, value) VALUES ('last_issued', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = max(value, excluded.value)",
                    [issued],
                )?;
            }
        }
        tx.commit()?;
        if let Some(issued) = live.as_ref().and_then(|l| l.issued.as_deref()) {
            restored.observe_hlc(issued);
        }
        // Unplausible Versionen neu stempeln (F1)
        restored.restamp_implausible()?;
        // Alles in die Hauptdatei, bevor sie umbenannt wird
        restored
            .conn()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    // Auch das Zurückholen lässt sich so wieder rückgängig machen (Datenbankprüfung 19.12.2026, K1)
    if let Err(e) = set_aside_before(db, "zurückholen") {
        let _ = remove_db_files(&tmp);
        return Err(e);
    }
    replace_db(&tmp, db)
}

/// Was beim Zurückholen vom jetzigen Stand bleibt.
struct LiveSyncState {
    /// (Gerät, Name, Schlüssel, angelegt, bestätigt)
    pairings: Vec<(String, String, Vec<u8>, String, bool)>,
    pending: Option<(Vec<u8>, Vec<u8>, String, String)>,
    counter: i64,
    issued: Option<String>,
}

/// Abgleichstand der jetzigen Datenbank; `None`, wenn es keine gibt. Lässt sie sich nicht lesen,
/// ein Fehler (F5).
fn current_sync_state(db: &Path, key: &[u8]) -> Result<Option<LiveSyncState>, CoreError> {
    if !db.exists() {
        return Ok(None);
    }
    read_sync_state(db, key).map(Some).map_err(|e| {
        CoreError::Data(format!(
            "Der Stand vor dem Abgleich wurde nicht zurückgeholt: Die jetzige Datenbank lässt sich nicht lesen, und ihre Kopplungen gingen sonst verloren ({e})."
        ))
    })
}

fn read_sync_state(db: &Path, key: &[u8]) -> Result<LiveSyncState, CoreError> {
    let s = Store::open_with(db, key, false)?;
    let c = s.conn();
    let pairings = c
        .prepare("SELECT peer, label, key, created, confirmed FROM sync_pairing")?
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let pending = c
        .query_row(
            "SELECT secret, pair_secret, label, created FROM sync_pairing_pending WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let counter = crate::syncmeta::current_seq(c)?;
    let issued = c
        .query_row(
            "SELECT value FROM meta WHERE key = 'last_issued'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(LiveSyncState {
        pairings,
        pending,
        counter,
        issued,
    })
}

impl Store {
    /// Verschlüsselte Kopie des eigenen Stands (gleicher Schlüssel wie die Datenbank).
    pub fn snapshot_to(&self, path: &Path) -> Result<(), CoreError> {
        // Erst daneben schreiben, dann umbenennen: Ein Absturz mittendrin lässt den bisherigen
        // Stand vor dem Abgleich stehen statt einer halben Datei (L5).
        let tmp = PathBuf::from(format!("{}.neu", path.display()));
        remove_db_files(&tmp)?;
        if let Err(e) = self.conn().execute("VACUUM INTO ?1", [path_str(&tmp)?]) {
            let _ = remove_db_files(&tmp);
            return Err(e.into());
        }
        replace_db(&tmp, path)
    }

    /// Abgleich über den Ordner `dir`: Hallo-Nachrichten, eingehende Pakete übernehmen,
    /// eigene Pakete schreiben, aufräumen. `snapshot`: wohin die Sicherung vor dem
    /// Zusammenführen geht (nur wenn ein neues Paket ansteht).
    pub fn sync_folder(
        &mut self,
        dir: &Path,
        snapshot: Option<&Path>,
    ) -> Result<FolderReport, CoreError> {
        self.sync_folder_only(dir, snapshot, None)
    }

    /// Wie [`Store::sync_folder`], aber Pakete nur mit den Geräten in `only` (Kennungen).
    /// So kann ein Gerät mit einem Teil der Partner über einen anderen Weg abgleichen (z. B.
    /// iPad und iPhone über CloudKit, der PC über den Cloud-Ordner). Jedes Gerätepaar darf nur
    /// über einen Ordner laufen. Hallo-Nachrichten werden immer gelesen.
    pub fn sync_folder_only(
        &mut self,
        dir: &Path,
        snapshot: Option<&Path>,
        only: Option<&[String]>,
    ) -> Result<FolderReport, CoreError> {
        self.refuse_in_demo("der Abgleich")?;
        if !dir.is_dir() {
            return Err(CoreError::Data(
                "Der Abgleichordner ist nicht erreichbar.".into(),
            ));
        }
        let me = self.device_id()?;
        let mut rep = FolderReport::default();
        let names = list(dir)?;

        // 1. Hallo-Nachrichten an dieses Gerät (nur während einer angefangenen Kopplung)
        let pending: bool =
            self.conn()
                .query_row("SELECT count(*) FROM sync_pairing_pending", [], |r| {
                    r.get::<_, i64>(0)
                })?
                > 0;
        if pending {
            for name in &names {
                let Some((_, to, ext, false)) = parse_name(name) else {
                    continue;
                };
                if to != me || ext != EXT_HELLO {
                    continue;
                }
                let path = dir.join(name);
                match read_capped(&path, MAX_HELLO_FILE)
                    .and_then(|bytes| self.complete_pairing(&bytes))
                {
                    Ok(info) => rep.paired = Some(info),
                    Err(e) => rep.errors.push(e.to_string()),
                }
                std::fs::remove_file(&path).map_err(io)?;
                rep.removed += 1;
                if rep.paired.is_some() {
                    break;
                }
            }
        }

        let all_pairings = self.pairings()?;
        // Unbestätigte Kopplungen (Prüfcode noch nicht verglichen): weder lesen noch schreiben
        let pairings: Vec<PairingInfo> = all_pairings
            .iter()
            .filter(|p| p.confirmed && only.is_none_or(|o| o.contains(&p.peer)))
            .cloned()
            .collect();

        // 2. Eingehende Pakete
        for p in &pairings {
            let name = match file_name(&p.peer, &me, EXT_PACKAGE) {
                Ok(n) => n,
                Err(e) => {
                    rep.errors.push(format!("{}: {e}", p.label));
                    continue;
                }
            };
            let path = dir.join(&name);
            if std::fs::symlink_metadata(&path).is_err() {
                if dir.join(format!(".{name}.icloud")).exists() {
                    rep.pending_downloads.push(path);
                }
                continue;
            }
            let bytes = match read_capped(&path, MAX_PACKAGE_FILE) {
                Ok(b) => b,
                Err(e) => {
                    rep.errors.push(format!("{}: {e}", p.label));
                    continue;
                }
            };
            let hash = sha_hex(&bytes);
            let last: Option<String> = self
                .conn()
                .query_row(
                    "SELECT last_read FROM sync_peer WHERE device = ?1",
                    [&p.peer],
                    |r| r.get(0),
                )
                .optional()?;
            if last.as_deref() == Some(hash.as_str()) {
                continue;
            }
            // Dieselbe Datei wurde schon abgelehnt: Meldung wiederholen, nichts erneut prüfen
            if let Some((h, code, msg)) = self.rejected.get(&p.peer) {
                if *h == hash && *code == p.check_code {
                    rep.errors.push(format!("{}: {msg}", p.label));
                    continue;
                }
            }
            // Öffnen und prüfen, bevor die Sicherung „vor dem Abgleich“ überschrieben wird
            // (Gegenprüfung 14.12.2026, F2)
            let checked = self.open_sealed(&bytes).and_then(|pkg| {
                self.check_package(&pkg)?;
                Ok(pkg)
            });
            let pkg = match checked {
                Ok(pkg) => pkg,
                Err(CoreError::StalePackage) => {
                    // Nicht neuer als das zuletzt übernommene (aufbewahrte alte Datei): still
                    // übergehen und als gelesen merken, kein Fehler (F4)
                    self.conn().execute(
                        "INSERT INTO sync_peer(device, last_read) VALUES (?1, ?2)
                         ON CONFLICT(device) DO UPDATE SET last_read = excluded.last_read",
                        params![p.peer, hash],
                    )?;
                    continue;
                }
                Err(e) => {
                    if matches!(e, CoreError::SeparateSetup { .. }) {
                        // hängt vom eigenen Stand ab: beim nächsten Mal wieder prüfen
                        rep.separate_setup = true;
                    } else {
                        self.rejected.insert(
                            p.peer.clone(),
                            (hash.clone(), p.check_code.clone(), e.to_string()),
                        );
                    }
                    rep.errors.push(format!("{}: {e}", p.label));
                    continue;
                }
            };
            if let (Some(snap), false) = (snapshot, rep.snapshot) {
                self.snapshot_to(snap)?;
                rep.snapshot = true;
            }
            match self.apply_changes(&pkg) {
                Ok(r) => {
                    crate::replica::drop_snapshot_after_deletions(snapshot, &r, &mut rep.snapshot)?;
                    self.conn().execute(
                        "UPDATE sync_peer SET last_read = ?2 WHERE device = ?1",
                        params![p.peer, hash],
                    )?;
                    rep.received.push((p.label.clone(), r));
                }
                Err(e) => {
                    if matches!(e, CoreError::SeparateSetup { .. }) {
                        rep.separate_setup = true;
                    }
                    rep.errors.push(format!("{}: {e}", p.label))
                }
            }
        }

        // 3. Eigene Pakete (nur wenn sich etwas geändert hat oder die Datei fehlt)
        for p in &pairings {
            let pkg = self.export_changes(&p.peer)?;
            let (sent, last): (i64, String) = self
                .conn()
                .query_row(
                    "SELECT sent_seq, last_written FROM sync_peer WHERE device = ?1",
                    [&p.peer],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .unwrap_or_default();
            let sig = format!("{}|{}|{}", pkg.upto_seq, pkg.ack_seq, sent);
            let path = match file_name(&me, &p.peer, EXT_PACKAGE) {
                Ok(n) => dir.join(n),
                Err(e) => {
                    rep.errors.push(format!("{}: {e}", p.label));
                    continue;
                }
            };
            if sig == last && path.exists() {
                continue;
            }
            write_atomic(&path, &self.seal_package(&pkg)?)?;
            self.conn().execute(
                "INSERT INTO sync_peer(device, last_written) VALUES (?1, ?2)
                 ON CONFLICT(device) DO UPDATE SET last_written = excluded.last_written",
                params![p.peer, sig],
            )?;
            rep.written += 1;
        }

        // 4. Aufräumen
        // Pakete an Partner, die über einen anderen Weg laufen, bleiben hier liegen, bis die
        // Kopplung aufgehoben wird: aufgeräumt wird gegen alle Kopplungen.
        rep.removed += self.clean_folder(dir, &me, &all_pairings)?;
        self.purge_tombstones()?;
        Ok(rep)
    }

    /// Entfernt Dateien dieses Geräts, die niemand mehr braucht: an oder von Geräten ohne
    /// Kopplung, eigene Konfliktkopien und Reste, eigene Hallo-Nachrichten nach dem ersten
    /// Paket des Partners. Dateien anderer Gerätepaare bleiben unberührt.
    fn clean_folder(
        &self,
        dir: &Path,
        me: &str,
        pairings: &[PairingInfo],
    ) -> Result<u32, CoreError> {
        let peers: HashSet<&str> = pairings.iter().map(|p| p.peer.as_str()).collect();
        let pending: bool =
            self.conn()
                .query_row("SELECT count(*) FROM sync_pairing_pending", [], |r| {
                    r.get::<_, i64>(0)
                })?
                > 0;
        let mut removed = 0;
        for name in list(dir)? {
            let Some((from, to, ext, copy)) = parse_name(&name) else {
                continue;
            };
            if from != me && to != me {
                continue;
            }
            let other = if from == me { &to } else { &from };
            let remove = if ext == "tmp" || copy {
                from == me
            } else if ext == EXT_HELLO {
                if to == me {
                    !pending
                } else {
                    // eigene Hallo-Nachricht: weg, sobald der Partner geantwortet hat
                    let heard: Option<String> = self
                        .conn()
                        .query_row(
                            "SELECT last_read FROM sync_peer WHERE device = ?1",
                            [other],
                            |r| r.get(0),
                        )
                        .optional()?;
                    !peers.contains(other.as_str()) || heard.is_some_and(|h| !h.is_empty())
                }
            } else if ext == EXT_PACKAGE {
                !peers.contains(other.as_str())
            } else {
                false
            };
            if remove {
                std::fs::remove_file(dir.join(&name)).map_err(io)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Löschmarken entfernen, die älter als `TOMBSTONE_KEEP_DAYS` Tage sind und die jeder
    /// Partner bestätigt hat; ohne Partner allein nach dem Alter. Läuft bei jedem Öffnen und nach
    /// dem Abgleich über den Ordner, also auch bei Abgleich über WLAN, iCloud oder ganz ohne.
    ///
    /// Die Löschmarke trägt nur die Kennung der Zeile (bei Personen die UUID, keinen Namen).
    /// Ohne Bereinigung blieben nach jeder Löschfrist Tausende davon über Jahre stehen und gingen
    /// an jeden Partner (Datenbankprüfung 19.12.2026, M8).
    ///
    /// Warum zusätzlich die Frist bei bestätigten Marken: Holt ein Partner einen älteren Stand
    /// zurück (Stand vor dem Abgleich), schickt dieses Gerät ab seiner alten Bestätigung neu. Wäre
    /// die Löschmarke dann schon weg, behielte er die gelöschte Zeile und schickte sie zurück.
    /// Ein Partner, der nie wieder abgleicht, hält die Marken, bis die Kopplung aufgehoben wird.
    pub fn purge_tombstones(&self) -> Result<u32, CoreError> {
        self.purge_tombstones_at(OffsetDateTime::now_utc().unix_timestamp())
    }

    pub(crate) fn purge_tombstones_at(&self, now_unix: i64) -> Result<u32, CoreError> {
        let cutoff_ms = (now_unix - TOMBSTONE_KEEP_DAYS * 86_400) * 1000;
        let cutoff = format!("{cutoff_ms:013}");
        let peers: i64 = self
            .conn()
            .query_row("SELECT count(*) FROM sync_pairing", [], |r| r.get(0))?;
        let n = if peers > 0 {
            // Ein Partner ohne Abgleich zählt als 0: dann bleibt jede Löschmarke stehen.
            let min: i64 = self.conn().query_row(
                "SELECT min(coalesce(p.sent_seq, 0)) FROM sync_pairing k
                 LEFT JOIN sync_peer p ON p.device = k.peer",
                [],
                |r| r.get(0),
            )?;
            self.conn().execute(
                "DELETE FROM tombstone WHERE lseq <= ?1 AND hlc < ?2",
                params![min, cutoff],
            )?
        } else {
            self.conn()
                .execute("DELETE FROM tombstone WHERE hlc < ?1", [cutoff])?
        };
        Ok(n as u32)
    }
}

/// Stand für den Abgleich-Takt: lokale Änderungsnummer und Fingerabdruck der Dateien im Ordner,
/// die an dieses Gerät gehen. Billig abzufragen (kein Entschlüsseln); ändert sich einer der
/// beiden Werte, lohnt ein Abgleich.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStamp {
    pub local: i64,
    /// leer, wenn kein Ordner angegeben oder nicht erreichbar
    pub folder: String,
}

/// Name ohne iCloud-Platzhalter-Hülle: `.a__b.nokus-sync.icloud` → `a__b.nokus-sync`
fn unwrap_placeholder(name: &str) -> &str {
    match name.strip_suffix(".icloud") {
        Some(inner) => inner.strip_prefix('.').unwrap_or(inner),
        None => name,
    }
}

/// Fingerabdruck über Name, Größe und Änderungszeit aller Pakete und Hallo-Nachrichten an `me`
/// (auch iCloud-Platzhalter, damit schon das Eintreffen auffällt). Eigene Dateien zählen nicht.
pub fn folder_stamp(dir: &Path, me: &str) -> String {
    let Ok(names) = list(dir) else {
        return String::new();
    };
    let mut h = Sha256::new();
    for n in names {
        let Some((_, to, ext, _)) = parse_name(unwrap_placeholder(&n)) else {
            continue;
        };
        if to != me || (ext != EXT_PACKAGE && ext != EXT_HELLO) {
            continue;
        }
        let meta = std::fs::metadata(dir.join(&n)).ok();
        let len = meta.as_ref().map_or(0, |m| m.len());
        let modified = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        h.update(format!("{n}\0{len}\0{modified}\n").as_bytes());
    }
    to_hex(&h.finalize())
}

impl Store {
    /// Siehe [`SyncStamp`]. `dir`: Abgleichordner, falls der Ordner-Weg eingestellt ist.
    pub fn sync_stamp(&self, dir: Option<&Path>) -> Result<SyncStamp, CoreError> {
        let local = crate::syncmeta::current_seq(self.conn())?;
        let folder = match dir {
            Some(d) => folder_stamp(d, &self.device_id()?),
            None => String::new(),
        };
        Ok(SyncStamp { local, folder })
    }
}

fn list(dir: &Path) -> Result<Vec<String>, CoreError> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(io)? {
        let e = e.map_err(io)?;
        if let Some(n) = e.file_name().to_str() {
            out.push(n.to_string());
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    struct Setup {
        tmp: tempfile::TempDir,
        pc: Store,
        ipad: Store,
    }

    impl Setup {
        fn cloud(&self) -> PathBuf {
            self.tmp.path().join("cloud")
        }
        fn snap(&self, who: &str) -> PathBuf {
            self.tmp.path().join(format!("{who}-vor-abgleich.db"))
        }
    }

    fn setup() -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("cloud")).unwrap();
        let pc = Store::open(&tmp.path().join("pc.db"), &[7u8; 32]).unwrap();
        let ipad = Store::open(&tmp.path().join("ipad.db"), &[8u8; 32]).unwrap();
        Setup { tmp, pc, ipad }
    }

    /// Kopplung komplett über den Ordner: PC zeigt QR, iPad scannt und legt Hallo ab.
    fn paired() -> Setup {
        let mut s = setup();
        let qr = s.pc.start_pairing("iPad").unwrap();
        let (_, hello) = s.ipad.accept_pairing(&qr, "PC").unwrap();
        write_hello(&s.cloud(), &hello).unwrap();
        let rep = s.pc.sync_folder(&s.cloud(), None).unwrap();
        let on_pc = rep.paired.unwrap();
        assert_eq!(on_pc.label, "iPad");
        // vor der Bestätigung schreibt der PC nichts für das iPad
        assert_eq!(rep.written, 0);
        confirm(&mut s.pc, &mut s.ipad);
        s.pc.sync_folder(&s.cloud(), None).unwrap();
        s
    }

    /// Prüfcode auf beiden Geräten bestätigen.
    fn confirm(a: &mut Store, b: &mut Store) {
        let (ida, idb) = (a.device_id().unwrap(), b.device_id().unwrap());
        a.confirm_shown(&idb).unwrap();
        b.confirm_shown(&ida).unwrap();
    }

    #[test]
    fn zurueckholen_bringt_aufgehobene_kopplung_nicht_zurueck() {
        // Sicherheitsprüfung 14.12.2026 (X-794ef8fee2)
        let mut s = paired();
        let cloud = s.cloud();
        let ipad_id = s.ipad.device_id().unwrap();
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        s.ipad.sync_folder(&cloud, None).unwrap();
        let snap = s.snap("pc");
        s.pc.sync_folder(&cloud, Some(&snap)).unwrap();
        // iPad verloren: Kopplung aufheben, später ein neues Gerät koppeln
        s.pc.unpair(&ipad_id).unwrap();
        let mut phone = Store::open(&s.tmp.path().join("iphone.db"), &[9u8; 32]).unwrap();
        let qr = s.pc.start_pairing("iPhone").unwrap();
        let (_, hello) = phone.accept_pairing(&qr, "PC").unwrap();
        write_hello(&cloud, &hello).unwrap();
        s.pc.sync_folder(&cloud, None).unwrap();
        confirm(&mut s.pc, &mut phone);
        let counter = crate::syncmeta::current_seq(s.pc.conn()).unwrap();
        let db = s.tmp.path().join("pc.db");
        let Setup { tmp, pc, ipad } = s;
        drop(pc);
        restore_snapshot(&db, &snap, &[7u8; 32]).unwrap();
        let pc = Store::open(&db, &[7u8; 32]).unwrap();
        assert!(pc.school_years().unwrap().is_empty());
        let now: Vec<String> = pc.pairings().unwrap().into_iter().map(|p| p.peer).collect();
        assert_eq!(now, vec![phone.device_id().unwrap()]);
        assert!(pc.pairings().unwrap()[0].confirmed);
        // Zähler läuft nicht zurück
        assert!(crate::syncmeta::current_seq(pc.conn()).unwrap() >= counter);
        // Pakete des alten iPads werden nicht mehr angenommen
        drop(ipad);
        let ipad = Store::open(&tmp.path().join("ipad.db"), &[8u8; 32]).unwrap();
        assert!(ipad
            .export_sealed(&pc.device_id().unwrap())
            .and_then(|b| {
                let mut pc = pc;
                pc.apply_sealed(&b)
            })
            .is_err());
        drop(tmp);
    }

    #[test]
    fn altes_paket_wieder_eingespielt_aendert_nichts() {
        // Sicherheitsprüfung 14.12.2026 (X-82902f9ed1): Wer im Ordner eine alte Datei aufhebt
        // und später zurücklegt, bringt Gelöschtes nicht zurück.
        let mut s = paired();
        let cloud = s.cloud();
        let pc_id = s.pc.device_id().unwrap();
        let ipad_id = s.ipad.device_id().unwrap();
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        let file = cloud.join(format!("{ipad_id}__{pc_id}.nokus-sync"));
        s.ipad.sync_folder(&cloud, None).unwrap();
        let old = std::fs::read(&file).unwrap();
        for _ in 0..2 {
            s.pc.sync_folder(&cloud, None).unwrap();
            s.ipad.sync_folder(&cloud, None).unwrap();
        }
        // iPad löscht einen Wert, der PC übernimmt das
        let count = |st: &Store| -> i64 {
            st.conn()
                .query_row("SELECT count(*) FROM score", [], |r| r.get(0))
                .unwrap()
        };
        let before = count(&s.pc);
        assert!(before > 0);
        s.ipad
            .conn()
            .execute(
                "DELETE FROM score WHERE rowid = (SELECT min(rowid) FROM score)",
                [],
            )
            .unwrap();
        for _ in 0..2 {
            s.ipad.sync_folder(&cloud, None).unwrap();
            s.pc.sync_folder(&cloud, None).unwrap();
        }
        assert_eq!(count(&s.pc), before - 1);
        // alte Datei zurücklegen: still übergangen, ohne Fehler und ohne die Sicherung „vor dem
        // Abgleich“ anzufassen (Gegenprüfung 14.12.2026, F2/F4)
        std::fs::write(&file, &old).unwrap();
        let snap = s.snap("pc");
        std::fs::write(&snap, b"alte Sicherung").unwrap();
        let r = s.pc.sync_folder(&cloud, Some(&snap)).unwrap();
        assert!(r.received.is_empty());
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(!r.snapshot);
        assert_eq!(std::fs::read(&snap).unwrap(), b"alte Sicherung");
        assert_eq!(count(&s.pc), before - 1);
        // als gelesen gemerkt: beim nächsten Mal nicht einmal mehr geöffnet
        let hash = sha_hex(&old);
        let last: String =
            s.pc.conn()
                .query_row(
                    "SELECT last_read FROM sync_peer WHERE device = ?1",
                    [&ipad_id],
                    |r| r.get(0),
                )
                .unwrap();
        assert_eq!(last, hash);
    }

    #[test]
    fn abgelehntes_paket_ueberschreibt_die_sicherung_nicht() {
        // Gegenprüfung 14.12.2026 (F2): Ein Paket, das die Prüfung nicht besteht (hier: Uhr des
        // Absenders weit voraus), legt keine Sicherung an; dieselbe Datei wird nicht erneut
        // geprüft, die Meldung bleibt.
        let mut s = paired();
        let cloud = s.cloud();
        let pc_id = s.pc.device_id().unwrap();
        let ipad_id = s.ipad.device_id().unwrap();
        let mut pkg = s.ipad.export_changes(&pc_id).unwrap();
        pkg.issued = format!("9999999999999-0000-{ipad_id}");
        let file = cloud.join(format!("{ipad_id}__{pc_id}.nokus-sync"));
        std::fs::write(&file, s.ipad.seal_package(&pkg).unwrap()).unwrap();
        let snap = s.snap("pc");
        std::fs::write(&snap, b"alte Sicherung").unwrap();
        for _ in 0..2 {
            let r = s.pc.sync_folder(&cloud, Some(&snap)).unwrap();
            assert!(!r.snapshot);
            assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
            assert!(r.errors[0].contains("Uhr"), "{:?}", r.errors);
            assert_eq!(std::fs::read(&snap).unwrap(), b"alte Sicherung");
        }
        assert_eq!(s.pc.rejected.len(), 1);
        // neue, gültige Datei geht durch
        s.ipad.sync_folder(&cloud, None).unwrap();
        let r = s.pc.sync_folder(&cloud, Some(&snap)).unwrap();
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.received.len(), 1);
    }

    #[test]
    fn zurueckholen_bricht_ab_wenn_die_jetzige_datenbank_unlesbar_ist() {
        // Gegenprüfung 14.12.2026 (F5): sonst gingen Kopplungen und Zähler still verloren
        let mut s = paired();
        let cloud = s.cloud();
        let snap = s.snap("pc");
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        s.ipad.sync_folder(&cloud, None).unwrap();
        s.pc.sync_folder(&cloud, Some(&snap)).unwrap();
        let db = s.tmp.path().join("pc.db");
        let Setup {
            tmp,
            pc,
            ipad: _ipad,
        } = s;
        drop(pc);
        // falscher Schlüssel = jetzige Datenbank nicht lesbar
        let before = std::fs::read(&db).unwrap();
        let err = restore_snapshot(&db, &snap, &[1u8; 32]);
        assert!(err.is_err());
        // mit dem richtigen Schlüssel ist die Sicherung lesbar, nur die jetzige Datenbank nicht
        std::fs::write(&db, b"kaputt").unwrap();
        let err = restore_snapshot(&db, &snap, &[7u8; 32])
            .unwrap_err()
            .to_string();
        assert!(err.contains("nicht zurückgeholt"), "{err}");
        assert_eq!(std::fs::read(&db).unwrap(), b"kaputt");
        std::fs::write(&db, &before).unwrap();
        let pc = Store::open(&db, &[7u8; 32]).unwrap();
        assert_eq!(pc.pairings().unwrap().len(), 1);
        drop(tmp);
    }

    fn files(dir: &Path) -> Vec<String> {
        list(dir).unwrap()
    }

    #[test]
    fn kopplung_und_abgleich_ueber_den_ordner() {
        let mut s = paired();
        let cloud = s.cloud();
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();

        // iPad: schreibt sein Paket (das Hallo hat der PC beim Koppeln schon entfernt)
        let r = s.ipad.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.written, 1);
        assert_eq!(files(&cloud).len(), 2);
        assert!(files(&cloud).iter().all(|f| !f.contains("Q2")));

        // PC: übernimmt, schreibt Antwort mit Bestätigung, legt Sicherung an
        let snap = s.snap("pc");
        let r = s.pc.sync_folder(&cloud, Some(&snap)).unwrap();
        assert!(r.snapshot);
        assert_eq!(r.received.len(), 1);
        assert!(r.received[0].1.rows > 1000);
        assert_eq!(r.written, 1);
        assert!(r.errors.is_empty());
        // die Sicherung ist der leere Stand vor dem Zusammenführen und verschlüsselt
        assert!(!std::fs::read(&snap)
            .unwrap()
            .starts_with(b"SQLite format 3"));
        let old = Store::open(&snap, &[7u8; 32]).unwrap();
        assert_eq!(old.school_years().unwrap().len(), 0);

        // iPad: liest die Antwort
        let r = s.ipad.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.received.len(), 1);
        assert_eq!(files(&cloud).len(), 2, "{:?}", files(&cloud));

        // Nichts Neues: niemand schreibt oder liest erneut
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        let r2 = s.ipad.sync_folder(&cloud, None).unwrap();
        let r3 = s.pc.sync_folder(&cloud, None).unwrap();
        assert_eq!(
            r3.written + r3.received.len() as u32,
            0,
            "{r:?} {r2:?} {r3:?}"
        );
        assert_eq!(
            s.pc.school_years().unwrap().len(),
            s.ipad.school_years().unwrap().len()
        );
    }

    #[test]
    fn getrennt_eingerichtet_wird_gemeldet() {
        let mut s = paired();
        let cloud = s.cloud();
        let (start, end) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        s.pc.create_school_year("2026/27", start, end, "NW")
            .unwrap();
        s.ipad
            .create_school_year("Schuljahr 26/27", start, end, "NW")
            .unwrap();
        s.ipad.sync_folder(&cloud, None).unwrap();
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert!(r.separate_setup, "{r:?}");
        assert!(r.received.is_empty());
        assert_eq!(s.pc.school_years().unwrap().len(), 1);
    }

    #[test]
    fn aenderungen_wandern_hin_und_her() {
        let mut s = paired();
        let cloud = s.cloud();
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        for _ in 0..2 {
            s.ipad.sync_folder(&cloud, None).unwrap();
            s.pc.sync_folder(&cloud, None).unwrap();
        }
        s.pc.conn()
            .execute(
                "UPDATE lesson SET topic = 'vom PC' WHERE rowid = (SELECT min(rowid) FROM lesson)",
                [],
            )
            .unwrap();
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.written, 1);
        let r = s.ipad.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.received[0].1.rows, 1);
        let n: i64 = s
            .ipad
            .conn()
            .query_row(
                "SELECT count(*) FROM lesson WHERE topic = 'vom PC'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn loeschmarken_werden_nach_bestaetigung_entfernt() {
        let mut s = paired();
        let cloud = s.cloud();
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        s.ipad
            .conn()
            .execute(
                "DELETE FROM score WHERE rowid = (SELECT min(rowid) FROM score)",
                [],
            )
            .unwrap();
        let tomb = |st: &Store| -> i64 {
            st.conn()
                .query_row("SELECT count(*) FROM tombstone", [], |r| r.get(0))
                .unwrap()
        };
        // demo::build löscht beim Aufbau selbst schon einiges; mindestens die eine Marke
        assert!(tomb(&s.ipad) >= 1);
        for _ in 0..3 {
            s.ipad.sync_folder(&cloud, None).unwrap();
            s.pc.sync_folder(&cloud, None).unwrap();
        }
        // Bestätigt, aber noch jung: bleiben bis zur Mindestfrist (M8)
        assert!(tomb(&s.ipad) >= 1);
        let later = OffsetDateTime::now_utc().unix_timestamp() + (TOMBSTONE_KEEP_DAYS + 1) * 86_400;
        s.ipad.purge_tombstones_at(later).unwrap();
        s.pc.purge_tombstones_at(later).unwrap();
        assert_eq!(tomb(&s.ipad), 0);
        assert_eq!(tomb(&s.pc), 0);
    }

    #[test]
    fn aufraeumen_und_fremde_dateien() {
        let mut s = paired();
        let cloud = s.cloud();
        let pc_id = s.pc.device_id().unwrap();
        let ipad_id = s.ipad.device_id().unwrap();
        s.ipad.sync_folder(&cloud, None).unwrap();
        s.pc.sync_folder(&cloud, None).unwrap();
        // Dateien anderer Gerätepaare, eigene Konfliktkopie, verwaistes Paket an altes Gerät
        let other = cloud.join("aaaa__bbbb.nokus-sync");
        std::fs::write(&other, b"x").unwrap();
        let copy = cloud.join(format!("{pc_id}__{ipad_id} 2.nokus-sync"));
        std::fs::write(&copy, b"x").unwrap();
        let stale = cloud.join(format!("{pc_id}__altes-geraet.nokus-sync"));
        std::fs::write(&stale, b"x").unwrap();
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.removed, 2);
        assert!(other.exists());
        assert!(!copy.exists() && !stale.exists());

        // Kopplung aufheben: eigene Dateien für dieses Gerät verschwinden
        s.pc.unpair(&ipad_id).unwrap();
        s.pc.sync_folder(&cloud, None).unwrap();
        assert!(!cloud
            .join(format!("{pc_id}__{ipad_id}.nokus-sync"))
            .exists());
        assert!(!cloud
            .join(format!("{ipad_id}__{pc_id}.nokus-sync"))
            .exists());
    }

    #[test]
    fn zu_grosse_dateien_werden_nicht_gelesen() {
        // Sicherheitsprüfung 14.12.2026 (F-5acf8c12b1)
        let mut s = paired();
        let cloud = s.cloud();
        let pc_id = s.pc.device_id().unwrap();
        let ipad_id = s.ipad.device_id().unwrap();
        // dünn belegte Datei: groß laut Verzeichnis, ohne den Platz zu belegen
        let big =
            std::fs::File::create(cloud.join(format!("{ipad_id}__{pc_id}.nokus-sync"))).unwrap();
        big.set_len(MAX_PACKAGE_FILE + 1).unwrap();
        drop(big);
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert!(r.errors[0].contains("zu groß"), "{:?}", r.errors);
        // eigenes Paket wird trotzdem geschrieben
        assert!(cloud
            .join(format!("{pc_id}__{ipad_id}.nokus-sync"))
            .exists());
        // Hallo-Nachricht während einer Kopplung: ebenso begrenzt
        s.pc.start_pairing("Neu").unwrap();
        let other = uuid::Uuid::now_v7().to_string();
        let hello =
            std::fs::File::create(cloud.join(format!("{other}__{pc_id}.nokus-hello"))).unwrap();
        hello.set_len(MAX_HELLO_FILE + 1).unwrap();
        drop(hello);
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert!(r.paired.is_none());
        assert!(
            r.errors.iter().any(|e| e.contains("zu groß")),
            "{:?}",
            r.errors
        );
    }

    #[test]
    fn ungueltige_geraetekennungen_fuehren_nicht_aus_dem_ordner() {
        // Sicherheitsprüfung 14.12.2026 (F-498058ca45)
        let mut s = paired();
        let cloud = s.cloud();
        let outside = s.tmp.path().join("draussen");
        std::fs::create_dir(&outside).unwrap();
        let bad_peer = format!("../draussen/{}", uuid::Uuid::now_v7());
        s.pc.conn()
            .execute(
                "INSERT INTO sync_pairing(peer, label, key, created, confirmed)
                 VALUES (?1, 'Fremd', ?2, '', 1)",
                params![bad_peer, vec![1u8; 32]],
            )
            .unwrap();
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert!(
            r.errors
                .iter()
                .any(|e| e.contains("ungültige Gerätekennung")),
            "{:?}",
            r.errors
        );
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        // Beim Koppeln wird eine solche Kennung gar nicht erst angenommen
        let qr = s.pc.start_pairing("iPad").unwrap();
        let parts: Vec<&str> = qr.split(':').collect();
        let mut forged = parts.clone();
        forged[2] = "..\\..\\x";
        let mut fresh = Store::open(&s.tmp.path().join("neu.db"), &[3u8; 32]).unwrap();
        assert!(fresh.accept_pairing(&forged.join(":"), "PC").is_err());
        assert!(crate::pairing::is_device_id(&s.pc.device_id().unwrap()));
        assert!(!crate::pairing::is_device_id("../x"));
        assert!(!crate::pairing::is_device_id(
            "0193D2A0-0000-7000-8000-000000000000"
        ));
    }

    #[test]
    fn tmp_wird_nicht_durch_eine_verknuepfung_geschrieben() {
        // Sicherheitsprüfung 14.12.2026 (X-96e5c19236)
        let mut s = paired();
        let cloud = s.cloud();
        let pc_id = s.pc.device_id().unwrap();
        let ipad_id = s.ipad.device_id().unwrap();
        let target = s.tmp.path().join("fremde-datei.txt");
        std::fs::write(&target, b"bleibt").unwrap();
        let tmp = cloud.join(format!("{pc_id}__{ipad_id}.tmp"));
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&target, &tmp).is_ok();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&target, &tmp).is_ok();
        #[cfg(not(any(windows, unix)))]
        let linked = false;
        // Ohne Rechte für Verknüpfungen (Windows ohne Entwicklermodus): Rest-Datei prüfen
        if !linked {
            std::fs::write(&tmp, b"rest").unwrap();
        }
        // etwas Neues für das iPad, damit ein Paket geschrieben wird
        s.pc.set_setting("probe", Some("1")).unwrap();
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.written, 1);
        assert_eq!(std::fs::read(&target).unwrap(), b"bleibt");
        assert!(!tmp.exists() && std::fs::symlink_metadata(&tmp).is_err());
        // das Paket ist echt und kommt an
        let r = s.ipad.sync_folder(&cloud, None).unwrap();
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.received.len(), 1);
    }

    #[test]
    fn fehler_bei_einem_paket_bricht_nicht_ab() {
        let mut s = paired();
        let cloud = s.cloud();
        let pc_id = s.pc.device_id().unwrap();
        let ipad_id = s.ipad.device_id().unwrap();
        std::fs::write(
            cloud.join(format!("{ipad_id}__{pc_id}.nokus-sync")),
            b"kaputt",
        )
        .unwrap();
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].starts_with("iPad:"));
        // das eigene Paket liegt trotzdem im Ordner
        assert!(cloud
            .join(format!("{pc_id}__{ipad_id}.nokus-sync"))
            .exists());
        // iCloud-Platzhalter: noch nicht geladen
        std::fs::remove_file(cloud.join(format!("{ipad_id}__{pc_id}.nokus-sync"))).unwrap();
        std::fs::write(
            cloud.join(format!(".{ipad_id}__{pc_id}.nokus-sync.icloud")),
            b"",
        )
        .unwrap();
        let r = s.pc.sync_folder(&cloud, None).unwrap();
        assert_eq!(r.pending_downloads.len(), 1);
        // Ordner weg
        assert!(s.pc.sync_folder(&s.tmp.path().join("fehlt"), None).is_err());
    }

    #[test]
    fn sicherung_zurueckholen() {
        let mut s = paired();
        let cloud = s.cloud();
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        s.ipad.sync_folder(&cloud, None).unwrap();
        let snap = s.snap("pc");
        s.pc.sync_folder(&cloud, Some(&snap)).unwrap();
        assert!(!s.pc.school_years().unwrap().is_empty());
        let db = s.tmp.path().join("pc.db");
        let Setup { tmp, pc, ipad } = s;
        drop(pc);
        restore_snapshot(&db, &snap, &[7u8; 32]).unwrap();
        let pc = Store::open(&db, &[7u8; 32]).unwrap();
        assert!(pc.school_years().unwrap().is_empty());
        assert_eq!(pc.pairings().unwrap().len(), 1);
        drop((tmp, ipad));
    }

    #[test]
    fn stempel_zeigt_nur_fremde_aenderungen() {
        let mut s = paired();
        let cloud = s.cloud();
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        for _ in 0..2 {
            s.ipad.sync_folder(&cloud, None).unwrap();
            s.pc.sync_folder(&cloud, None).unwrap();
        }
        let start = s.ipad.sync_stamp(Some(&cloud)).unwrap();
        assert!(!start.folder.is_empty());
        assert_eq!(s.ipad.sync_stamp(Some(&cloud)).unwrap(), start);
        // Eigener Abgleich ohne Neues ändert den Ordnerstempel nicht
        s.ipad.sync_folder(&cloud, None).unwrap();
        assert_eq!(
            s.ipad.sync_stamp(Some(&cloud)).unwrap().folder,
            start.folder
        );
        // Eigene Änderung: lokale Nummer steigt
        let set = "UPDATE lesson SET topic = 'neu' WHERE id = (SELECT min(id) FROM lesson)";
        s.ipad.conn().execute(set, []).unwrap();
        let after = s.ipad.sync_stamp(Some(&cloud)).unwrap();
        assert!(after.local > start.local);
        assert_eq!(after.folder, start.folder);
        // Der PC schreibt ein neues Paket: Ordnerstempel am iPad ändert sich
        s.pc.conn()
            .execute(
                "UPDATE lesson SET topic = 'vom PC' WHERE id = (SELECT max(id) FROM lesson)",
                [],
            )
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.pc.sync_folder(&cloud, None).unwrap();
        assert_ne!(
            s.ipad.sync_stamp(Some(&cloud)).unwrap().folder,
            start.folder
        );
        // ohne Ordner nur die lokale Nummer
        assert_eq!(s.ipad.sync_stamp(None).unwrap().folder, "");
        assert_eq!(
            unwrap_placeholder(".a__b.nokus-sync.icloud"),
            "a__b.nokus-sync"
        );
    }

    #[test]
    fn zwei_wege_nebeneinander() {
        // PC ↔ iPad über den Cloud-Ordner, iPad ↔ iPhone über einen zweiten Ordner (CloudKit-Spiegel)
        let mut s = paired();
        let cloud = s.cloud();
        let mirror = s.tmp.path().join("spiegel");
        std::fs::create_dir_all(&mirror).unwrap();
        let mut phone = Store::open(&s.tmp.path().join("iphone.db"), &[9u8; 32]).unwrap();
        let qr = s.ipad.start_pairing("iPhone").unwrap();
        let (_, hello) = phone.accept_pairing(&qr, "iPad").unwrap();
        write_hello(&mirror, &hello).unwrap();
        let pc_id = s.pc.device_id().unwrap();
        let phone_id = phone.device_id().unwrap();
        let ipad_id = s.ipad.device_id().unwrap();
        let only_pc = [pc_id.clone()];
        let only_phone = [phone_id.clone()];
        let r = s
            .ipad
            .sync_folder_only(&mirror, None, Some(&only_phone))
            .unwrap();
        assert!(r.paired.is_some());
        confirm(&mut s.ipad, &mut phone);
        crate::demo::build_unmarked(&mut s.pc, date!(2026 - 11 - 30)).unwrap();
        for _ in 0..3 {
            s.pc.sync_folder(&cloud, None).unwrap();
            s.ipad
                .sync_folder_only(&cloud, None, Some(&only_pc))
                .unwrap();
            s.ipad
                .sync_folder_only(&mirror, None, Some(&only_phone))
                .unwrap();
            phone.sync_folder(&mirror, None).unwrap();
        }
        let n = "SELECT count(*) FROM lesson";
        let count = |st: &Store| -> i64 { st.conn().query_row(n, [], |r| r.get(0)).unwrap() };
        assert!(count(&s.pc) > 0);
        assert_eq!(count(&phone), count(&s.pc));
        // Jeder Weg trägt nur sein Gerätepaar
        let names = files(&cloud).join(" ") + " | " + &files(&mirror).join(" ");
        assert!(
            !files(&cloud).iter().any(|f| f.contains(&phone_id)),
            "{names}"
        );
        assert!(
            !files(&mirror).iter().any(|f| f.contains(&pc_id)),
            "{names}"
        );
        assert!(
            files(&mirror).iter().any(|f| f.starts_with(&ipad_id)),
            "{names}"
        );
        // Rückweg iPhone → iPad → PC
        let set = "UPDATE lesson SET topic = 'vom iPhone' WHERE id = (SELECT min(id) FROM lesson)";
        phone.conn().execute(set, []).unwrap();
        phone.sync_folder(&mirror, None).unwrap();
        s.ipad
            .sync_folder_only(&mirror, None, Some(&only_phone))
            .unwrap();
        s.ipad
            .sync_folder_only(&cloud, None, Some(&only_pc))
            .unwrap();
        s.pc.sync_folder(&cloud, None).unwrap();
        let t: String =
            s.pc.conn()
                .query_row("SELECT topic FROM lesson ORDER BY id LIMIT 1", [], |r| {
                    r.get(0)
                })
                .unwrap();
        assert_eq!(t, "vom iPhone");
    }

    #[test]
    fn drei_geraete_ueber_den_ordner() {
        // PC zeigt QR für iPad und iPhone; iPad zeigt QR für das iPhone (ohne PC erreichbar)
        let mut s = paired();
        let cloud = s.cloud();
        let mut phone = Store::open(&s.tmp.path().join("iphone.db"), &[9u8; 32]).unwrap();
        for (shower, name) in [(&mut s.pc, "PC"), (&mut s.ipad, "iPad")] {
            shower.set_device_name(name).unwrap();
            let qr = shower.start_pairing("Gerät").unwrap();
            phone.set_device_name("iPhone").unwrap();
            let (info, hello) = phone.accept_pairing(&qr, "Gerät").unwrap();
            assert_eq!(info.label, name);
            write_hello(&cloud, &hello).unwrap();
            let rep = shower.sync_folder(&cloud, None).unwrap();
            assert_eq!(rep.paired.unwrap().label, "iPhone");
            confirm(shower, &mut phone);
        }
        assert_eq!(phone.pairings().unwrap().len(), 2);
        crate::demo::build_unmarked(&mut s.ipad, date!(2026 - 11 - 30)).unwrap();
        let topic = "SELECT coalesce(topic, '') FROM lesson ORDER BY id LIMIT 1";
        let set = "UPDATE lesson SET topic = 'vom iPhone' WHERE id = (SELECT min(id) FROM lesson)";
        // Schule: PC aus, nur iPad und iPhone gleichen ab
        for _ in 0..2 {
            s.ipad.sync_folder(&cloud, None).unwrap();
            phone.sync_folder(&cloud, None).unwrap();
        }
        phone.conn().execute(set, []).unwrap();
        phone.sync_folder(&cloud, None).unwrap();
        s.ipad.sync_folder(&cloud, None).unwrap();
        let t: String = s.ipad.conn().query_row(topic, [], |r| r.get(0)).unwrap();
        assert_eq!(t, "vom iPhone");
        // Abends: PC holt alles (direkt von beiden)
        for _ in 0..2 {
            for st in [&mut s.pc, &mut s.ipad, &mut phone] {
                let r = st.sync_folder(&cloud, None).unwrap();
                assert!(r.errors.is_empty(), "{:?}", r.errors);
            }
        }
        let t: String = s.pc.conn().query_row(topic, [], |r| r.get(0)).unwrap();
        assert_eq!(t, "vom iPhone");
        // je Richtung und Gerätepaar eine Datei: 3 Paare × 2
        assert_eq!(
            files(&cloud)
                .iter()
                .filter(|f| f.ends_with(EXT_PACKAGE))
                .count(),
            6,
            "{:?}",
            files(&cloud)
        );
    }
}
