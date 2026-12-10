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

use crate::backup::{path_str, remove_db_files, replace_db};
use crate::pairing::PairingInfo;
use crate::replica::ApplyReport;
use crate::store::{to_hex, Store};
use crate::CoreError;

pub const EXT_PACKAGE: &str = "nokus-sync";
pub const EXT_HELLO: &str = "nokus-hello";
/// Löschmarken ohne Partner werden nach dieser Zeit entfernt.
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

fn file_name(from: &str, to: &str, ext: &str) -> String {
    format!("{from}__{to}.{ext}")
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

/// Atomar schreiben: erst `.tmp`, dann umbenennen.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(io)?;
    Ok(())
}

/// Hallo-Nachricht der Kopplung in den Ordner legen.
pub fn write_hello(dir: &Path, hello: &[u8]) -> Result<PathBuf, CoreError> {
    let (from, to) = Store::sealed_sender(hello)?;
    let path = dir.join(file_name(&from, &to, EXT_HELLO));
    write_atomic(&path, hello)?;
    Ok(path)
}

/// Stand vor dem letzten Abgleich zurückholen: ersetzt die Datenbank `db` durch die Sicherung.
/// Vorher müssen alle Verbindungen zu `db` geschlossen sein. Danach den Abgleich anhalten,
/// sonst kommen dieselben Änderungen beim nächsten Mal wieder.
pub fn restore_snapshot(db: &Path, snapshot: &Path, key: &[u8]) -> Result<(), CoreError> {
    drop(Store::open(snapshot, key)?);
    // Erst daneben kopieren, dann in einem Schritt ersetzen
    let tmp = PathBuf::from(format!("{}.restore", db.display()));
    remove_db_files(&tmp)?;
    std::fs::copy(snapshot, &tmp).map_err(io)?;
    replace_db(&tmp, db)
}

impl Store {
    /// Verschlüsselte Kopie des eigenen Stands (gleicher Schlüssel wie die Datenbank).
    pub fn snapshot_to(&self, path: &Path) -> Result<(), CoreError> {
        remove_db_files(path)?;
        self.conn().execute("VACUUM INTO ?1", [path_str(path)?])?;
        Ok(())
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
                let bytes = std::fs::read(&path).map_err(io)?;
                match self.complete_pairing(&bytes) {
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
        let pairings: Vec<PairingInfo> = all_pairings
            .iter()
            .filter(|p| only.is_none_or(|o| o.contains(&p.peer)))
            .cloned()
            .collect();

        // 2. Eingehende Pakete
        for p in &pairings {
            let name = file_name(&p.peer, &me, EXT_PACKAGE);
            let path = dir.join(&name);
            if !path.exists() {
                if dir.join(format!(".{name}.icloud")).exists() {
                    rep.pending_downloads.push(path);
                }
                continue;
            }
            let bytes = std::fs::read(&path).map_err(io)?;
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
            if let (Some(snap), false) = (snapshot, rep.snapshot) {
                self.snapshot_to(snap)?;
                rep.snapshot = true;
            }
            match self.apply_sealed(&bytes) {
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
            let path = dir.join(file_name(&me, &p.peer, EXT_PACKAGE));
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

    /// Löschmarken entfernen, die jeder Partner bestätigt hat; ohne Partner nach
    /// `TOMBSTONE_KEEP_DAYS` Tagen.
    pub fn purge_tombstones(&self) -> Result<u32, CoreError> {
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
            self.conn()
                .execute("DELETE FROM tombstone WHERE lseq <= ?1", [min])?
        } else {
            let cutoff_ms =
                (OffsetDateTime::now_utc().unix_timestamp() - TOMBSTONE_KEEP_DAYS * 86_400) * 1000;
            self.conn().execute(
                "DELETE FROM tombstone WHERE hlc < ?1",
                [format!("{cutoff_ms:013}")],
            )?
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
        assert_eq!(rep.paired.as_ref().unwrap().label, "iPad");
        s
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
