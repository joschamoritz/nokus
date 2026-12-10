//! WLAN-Weg (Sync.md, Weg A): direkter Abgleich im selben Netz, ohne Cloud.
//!
//! Der PC wartet auf eine Verbindung (`serve_once`), das iPad verbindet sich (`sync_wlan`).
//! Gefunden wird der PC über Bonjour (`_nokus._tcp`); das übernehmen die Oberflächen (S6/S7),
//! der Kern bekommt Adresse und Port.
//!
//! **Ablauf** (jede Nachricht: 4 Byte Länge + Inhalt; Inhalte sind die verschlüsselten Pakete
//! aus `pairing.rs`, nichts geht im Klartext über das Netz):
//! 1. iPad → PC: (Hallo-Nachricht, falls die Kopplung gerade erst entsteht) und sein Paket
//! 2. PC übernimmt es und antwortet mit seinem Paket (enthält die Bestätigung)
//! 3. iPad übernimmt es und schickt ein letztes Paket mit seiner Bestätigung
//!
//! Danach haben beide alles und wissen es voneinander. Bei Fehlern schickt der PC eine kurze
//! Fehlermeldung (`NKER…`), damit das iPad sie anzeigen kann.
//!
//! Wer sich ohne Kopplung verbindet, bekommt nichts: Der PC antwortet erst, wenn das erste
//! Paket mit dem Schlüssel eines gekoppelten Geräts entschlüsselt werden konnte, und auch die
//! Antwort kann nur dieses Gerät lesen.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use crate::pairing::PairingInfo;
use crate::replica::ApplyReport;
use crate::store::Store;
use crate::CoreError;

/// Bonjour-Diensttyp, unter dem der PC im Netz erscheint.
pub const SERVICE_TYPE: &str = "_nokus._tcp";
/// Längste erlaubte Nachricht.
pub const MAX_FRAME: usize = 64 * 1024 * 1024;
/// So lange wartet jede Seite höchstens auf die andere.
pub const TIMEOUT: Duration = Duration::from_secs(30);
const ERROR_MAGIC: &[u8; 4] = b"NKER";
/// Fehler „getrennt eingerichtet“; danach die Einzelheit (ohne Namen)
const DUPLICATE_MAGIC: &[u8; 4] = b"NKDY";

/// Ergebnis eines Abgleichs über das WLAN.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WlanReport {
    /// Kennung des anderen Geräts
    pub peer: String,
    /// Kopplung, die dabei abgeschlossen wurde (nur am PC)
    pub paired: Option<PairingInfo>,
    /// was hier übernommen wurde
    pub received: ApplyReport,
    /// Sicherung vor dem Zusammenführen angelegt
    pub snapshot: bool,
}

fn net(e: std::io::Error) -> CoreError {
    use std::io::ErrorKind::*;
    let msg = match e.kind() {
        TimedOut | WouldBlock => "Das andere Gerät antwortet nicht.".to_string(),
        ConnectionRefused => {
            "Der PC ist nicht erreichbar. Läuft dort „Mit iPad abgleichen“?".to_string()
        }
        UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe => {
            "Die Verbindung wurde unterbrochen.".to_string()
        }
        _ => format!("Netzwerkfehler: {e}"),
    };
    CoreError::Data(msg)
}

fn write_frame<S: Write>(s: &mut S, bytes: &[u8]) -> Result<(), CoreError> {
    if bytes.len() > MAX_FRAME {
        return Err(CoreError::Data("Das Abgleichpaket ist zu groß.".into()));
    }
    s.write_all(&(bytes.len() as u32).to_be_bytes())
        .map_err(net)?;
    s.write_all(bytes).map_err(net)?;
    s.flush().map_err(net)
}

fn read_frame<S: Read>(s: &mut S) -> Result<Vec<u8>, CoreError> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len).map_err(net)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(CoreError::Data("Das Abgleichpaket ist zu groß.".into()));
    }
    let mut buf = vec![0u8; len];
    s.read_exact(&mut buf).map_err(net)?;
    if let Some(msg) = buf.strip_prefix(DUPLICATE_MAGIC) {
        return Err(CoreError::SeparateSetup {
            detail: String::from_utf8_lossy(msg).to_string(),
        });
    }
    if let Some(msg) = buf.strip_prefix(ERROR_MAGIC) {
        return Err(CoreError::Data(format!(
            "Das andere Gerät meldet: {}",
            String::from_utf8_lossy(msg)
        )));
    }
    Ok(buf)
}

fn add(a: &mut ApplyReport, b: ApplyReport) {
    a.rows += b.rows;
    a.deletes += b.deletes;
    a.older += b.older;
    a.conflicts += b.conflicts;
    a.notices += b.notices;
}

fn prepare(stream: &TcpStream) -> Result<(), CoreError> {
    stream.set_read_timeout(Some(TIMEOUT)).map_err(net)?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(net)?;
    stream.set_nodelay(true).map_err(net)
}

impl Store {
    /// PC-Seite: eine Verbindung annehmen und abgleichen. `snapshot` wie bei `sync_folder`.
    pub fn serve_once(
        &mut self,
        listener: &TcpListener,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        let (mut stream, _) = listener.accept().map_err(net)?;
        prepare(&stream)?;
        self.serve_stream(&mut stream, snapshot)
    }

    /// PC-Seite auf einer beliebigen Verbindung.
    pub fn serve_stream<S: Read + Write>(
        &mut self,
        s: &mut S,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        self.refuse_in_demo("der Abgleich")?;
        match self.serve_inner(s, snapshot) {
            Ok(r) => Ok(r),
            Err(e) => {
                // Fehler melden, soweit die Verbindung noch steht
                let msg = match &e {
                    CoreError::SeparateSetup { detail } => {
                        let mut m = DUPLICATE_MAGIC.to_vec();
                        m.extend_from_slice(detail.as_bytes());
                        m
                    }
                    _ => {
                        let mut m = ERROR_MAGIC.to_vec();
                        m.extend_from_slice(e.to_string().as_bytes());
                        m
                    }
                };
                let _ = write_frame(s, &msg);
                Err(e)
            }
        }
    }

    fn serve_inner<S: Read + Write>(
        &mut self,
        s: &mut S,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        let me = self.device_id()?;
        let mut rep = WlanReport::default();
        let mut first = read_frame(s)?;
        if Store::is_hello(&first) {
            rep.paired = Some(self.complete_pairing(&first)?);
            first = read_frame(s)?;
        }
        let (from, to) = Store::sealed_sender(&first)?;
        if to != me {
            return Err(CoreError::Data(
                "Das Paket ist für ein anderes Gerät bestimmt.".into(),
            ));
        }
        if let Some(snap) = snapshot {
            self.snapshot_to(snap)?;
            rep.snapshot = true;
        }
        rep.peer = from.clone();
        rep.received = self.apply_sealed(&first)?;
        crate::replica::drop_snapshot_after_deletions(snapshot, &rep.received, &mut rep.snapshot)?;
        write_frame(s, &self.export_sealed(&from)?)?;
        let last = read_frame(s)?;
        if Store::sealed_sender(&last)?.0 != from {
            return Err(CoreError::Data(
                "Die Verbindung wechselte das Gerät.".into(),
            ));
        }
        let r = self.apply_sealed(&last)?;
        add(&mut rep.received, r);
        Ok(rep)
    }

    /// iPad-Seite: mit dem PC unter `addr` abgleichen. `hello`: Hallo-Nachricht aus
    /// `accept_pairing`, wenn die Kopplung gerade erst entsteht.
    pub fn sync_wlan(
        &mut self,
        addr: SocketAddr,
        peer: &str,
        hello: Option<&[u8]>,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        // ohne Kopplung wird gar nicht erst verbunden
        if !self.pairings()?.iter().any(|p| p.peer == peer) {
            return Err(CoreError::Data(
                "Mit diesem Gerät besteht keine Kopplung.".into(),
            ));
        }
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(net)?;
        prepare(&stream)?;
        self.sync_stream(&mut stream, peer, hello, snapshot)
    }

    /// iPad-Seite auf einer beliebigen Verbindung.
    pub fn sync_stream<S: Read + Write>(
        &mut self,
        s: &mut S,
        peer: &str,
        hello: Option<&[u8]>,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        // erst prüfen, dann senden: ohne Kopplung geht nichts hinaus
        let pkg = self.export_sealed(peer)?;
        if let Some(h) = hello {
            write_frame(s, h)?;
        }
        write_frame(s, &pkg)?;
        let answer = read_frame(s)?;
        if Store::sealed_sender(&answer)?.0 != peer {
            return Err(CoreError::Data(
                "Geantwortet hat ein anderes Gerät als das gekoppelte.".into(),
            ));
        }
        let mut rep = WlanReport {
            peer: peer.to_string(),
            ..Default::default()
        };
        if let Some(snap) = snapshot {
            self.snapshot_to(snap)?;
            rep.snapshot = true;
        }
        rep.received = self.apply_sealed(&answer)?;
        crate::replica::drop_snapshot_after_deletions(snapshot, &rep.received, &mut rep.snapshot)?;
        write_frame(s, &self.export_sealed(peer)?)?;
        Ok(rep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use time::macros::date;

    fn stores() -> (tempfile::TempDir, Store, Store) {
        let dir = tempfile::tempdir().unwrap();
        let pc = Store::open(&dir.path().join("pc.db"), &[9u8; 32]).unwrap();
        let ipad = Store::open(&dir.path().join("ipad.db"), &[10u8; 32]).unwrap();
        (dir, pc, ipad)
    }

    fn listener() -> (TcpListener, SocketAddr) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        (l, a)
    }

    /// PC in einem eigenen Thread: nimmt `n` Verbindungen an, gibt Ergebnisse und Store zurück.
    fn serve(
        mut pc: Store,
        l: TcpListener,
        n: usize,
    ) -> thread::JoinHandle<(Store, Vec<Result<WlanReport, String>>)> {
        thread::spawn(move || {
            let mut out = Vec::new();
            for _ in 0..n {
                out.push(pc.serve_once(&l, None).map_err(|e| e.to_string()));
            }
            (pc, out)
        })
    }

    #[test]
    fn kopplung_und_abgleich_im_wlan() {
        let (dir, mut pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        crate::demo::build_unmarked(&mut ipad, date!(2026 - 11 - 30)).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (_, hello) = ipad.accept_pairing(&qr, "PC").unwrap();

        let (l, addr) = listener();
        let server = serve(pc, l, 2);
        let snap = dir.path().join("ipad-vor-abgleich.db");
        let r = ipad
            .sync_wlan(addr, &pc_id, Some(&hello), Some(&snap))
            .unwrap();
        assert!(r.snapshot);
        // Zweiter Abgleich: nichts mehr zu tun
        let r2 = ipad.sync_wlan(addr, &pc_id, None, None).unwrap();
        assert_eq!(r2.received.rows, 0);
        let (pc, results) = server.join().unwrap();
        let first = results[0].as_ref().unwrap();
        assert_eq!(first.paired.as_ref().unwrap().label, "iPad");
        assert!(first.received.rows > 1000);
        assert_eq!(results[1].as_ref().unwrap().received.rows, 0);
        assert_eq!(r.received.rows, 0, "PC hatte nichts Eigenes");
        // beide wissen voneinander alles
        assert!(pc
            .export_changes(&ipad.device_id().unwrap())
            .unwrap()
            .is_empty());
        assert!(ipad.export_changes(&pc_id).unwrap().is_empty());
        assert_eq!(
            pc.school_years().unwrap().len(),
            ipad.school_years().unwrap().len()
        );
    }

    #[test]
    fn getrennt_eingerichtet_meldet_das_ipad_als_eigenen_fehler() {
        let (_dir, mut pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        let (start, end) = (date!(2026 - 08 - 01), date!(2027 - 07 - 31));
        pc.create_school_year("PC 26/27", start, end, "NW").unwrap();
        ipad.create_school_year("iPad 26/27", start, end, "NW")
            .unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (_, hello) = ipad.accept_pairing(&qr, "PC").unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        let err = ipad
            .sync_wlan(addr, &pc_id, Some(&hello), None)
            .unwrap_err();
        assert!(
            matches!(&err, CoreError::SeparateSetup { detail }
                if detail.contains("„PC 26/27“ und „iPad 26/27“")),
            "{err}"
        );
        let (pc, results) = server.join().unwrap();
        assert!(results[0].is_err());
        assert_eq!(pc.school_years().unwrap().len(), 1);
    }

    #[test]
    fn aenderungen_vom_pc_kommen_an() {
        let (_dir, mut pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        crate::demo::build_unmarked(&mut ipad, date!(2026 - 11 - 30)).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (_, hello) = ipad.accept_pairing(&qr, "PC").unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        ipad.sync_wlan(addr, &pc_id, Some(&hello), None).unwrap();
        let (pc, _) = server.join().unwrap();
        pc.conn()
            .execute(
                "UPDATE lesson SET topic = 'am PC geplant' WHERE rowid = (SELECT min(rowid) FROM lesson)",
                [],
            )
            .unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        let r = ipad.sync_wlan(addr, &pc_id, None, None).unwrap();
        assert_eq!(r.received.rows, 1);
        server.join().unwrap();
    }

    #[test]
    fn ohne_kopplung_gibt_es_nichts() {
        let (_dir, mut pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        // gekoppelt wird ein anderes iPad, nicht dieses
        let dir2 = tempfile::tempdir().unwrap();
        let mut other = Store::open(&dir2.path().join("o.db"), &[11u8; 32]).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (_, hello) = other.accept_pairing(&qr, "PC").unwrap();
        pc.complete_pairing(&hello).unwrap();

        // dieses iPad hat keine Kopplung: es schickt gar nichts los
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        assert!(ipad.sync_wlan(addr, &pc_id, None, None).is_err());
        // eine Verbindung mit Unsinn: PC lehnt ab, meldet den Fehler
        let mut s = TcpStream::connect(addr).unwrap();
        write_frame(&mut s, b"NKS1-unsinn").unwrap();
        let err = read_frame(&mut s).unwrap_err().to_string();
        assert!(err.contains("meldet"), "{err}");
        let (_pc, results) = server.join().unwrap();
        assert!(results[0].is_err());
    }

    #[test]
    fn geraet_aus_alter_kopplung_wird_abgelehnt() {
        let (_dir, mut pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (_, hello) = ipad.accept_pairing(&qr, "PC").unwrap();
        pc.complete_pairing(&hello).unwrap();
        pc.unpair(&ipad.device_id().unwrap()).unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        let err = ipad
            .sync_wlan(addr, &pc_id, None, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("keine Kopplung"), "{err}");
        server.join().unwrap();
    }

    #[test]
    fn pc_nicht_erreichbar() {
        let (_dir, _pc, mut ipad) = stores();
        let (l, addr) = listener();
        drop(l);
        let qr = {
            let dir = tempfile::tempdir().unwrap();
            let mut pc = Store::open(&dir.path().join("p.db"), &[12u8; 32]).unwrap();
            pc.start_pairing("iPad").unwrap()
        };
        ipad.accept_pairing(&qr, "PC").unwrap();
        let peer = ipad.pairings().unwrap()[0].peer.clone();
        let err = ipad
            .sync_wlan(addr, &peer, None, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("nicht erreichbar"), "{err}");
    }

    #[test]
    fn zu_grosse_nachricht() {
        let mut buf: Vec<u8> = ((MAX_FRAME + 1) as u32).to_be_bytes().to_vec();
        buf.extend_from_slice(b"x");
        assert!(read_frame(&mut buf.as_slice()).is_err());
    }
}
