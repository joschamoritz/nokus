//! WLAN-Weg (Sync.md, Weg A): direkter Abgleich im selben Netz, ohne Cloud.
//!
//! Der PC wartet auf Verbindungen (`serve_connection`), das iPad verbindet sich
//! (`sync_connection`). Gefunden wird der PC über Bonjour (`_nokus._tcp`); das übernehmen die
//! Oberflächen (S6/S7), der Kern bekommt Adresse und Port.
//!
//! **Ablauf** (jede Nachricht: 4 Byte Länge + Inhalt; seit 14.12.2026 Fassung 2, `NKW2`):
//! 1. PC → iPad: Herausforderung `NKW2` + 32 Zufallsbytes
//! 2. iPad → PC: Anmeldung, mit dem Schlüssel der Kopplung verschlüsselt: die Herausforderung
//!    und ein eigener Zufallswert. Der PC prüft sie, bevor er irgendetwas Großes liest.
//! 3. PC → iPad: Antwort, ebenfalls verschlüsselt, mit dem Zufallswert des iPads. Damit weiß
//!    das iPad, dass der echte PC antwortet und nicht ein Gerät, das sich per Bonjour als PC
//!    ausgibt.
//! 4. iPad → PC: sein Paket
//! 5. PC übernimmt es und antwortet mit seinem Paket (enthält die Bestätigung) oder mit einer
//!    verschlüsselten Meldung (getrennt eingerichtet, Fehler), die an diese Verbindung
//!    gebunden ist (Zufallswert des iPads)
//! 6. iPad übernimmt es und schickt ein letztes Paket mit seiner Bestätigung
//!
//! Entsteht die Kopplung gerade erst, schickt das iPad nach der Herausforderung nur die
//! Hallo-Nachricht, und der PC antwortet mit `NKPA`. Daten gehen erst in einer späteren
//! Verbindung, wenn der Prüfcode auf beiden Geräten bestätigt ist.
//!
//! **Vor der Anmeldung** ist jede Nachricht höchstens `MAX_AUTH_FRAME` groß, und die Anmeldung
//! muss am PC in `SERVE_AUTH_DEADLINE` (5 s) abgeschlossen sein. Lehnt der PC ab, schickt er nur `NKER` und einen
//! Grund als Zahl, keinen Text: Was unverschlüsselt kommt, könnte jeder im Netz geschickt
//! haben. Das iPad zeigt dafür feste Texte (je Grund einer, seit 14.12.2026 auch abgelaufener
//! QR-Code, keine laufende Kopplung, falscher Schlüssel, Beispiel) und fordert damit nie zum
//! Aufheben oder Löschen auf.
//!
//! **Sperre:** Die Datenbank ist nur für die einzelnen Schritte gesperrt (Anmeldung prüfen,
//! Paket übernehmen und Antwort bauen), nie während auf das Netz gewartet wird. Jede Nachricht
//! hat eine feste Frist (Grundzeit plus Mindestrate), nicht nur eine Wartezeit je Lesevorgang:
//! Wer Byte für Byte tröpfelt, wird nach der Frist getrennt (Sicherheitsprüfung 14.12.2026,
//! F-5c6a4ce48d, F-00fc561621, X-c22e5cb290).
//!
//! Ältere Fassungen (ohne `NKW2`) verstehen sich mit dieser nicht; seit Schema 27 müssen ohnehin
//! beide Geräte aktualisiert sein.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::pairing::{
    control_header, open_control, random32, seal_control, Control, PairingInfo, HELLO_MISMATCH,
    NOT_CONFIRMED, NO_PAIRING_RUNNING, QR_EXPIRED,
};
use crate::replica::ApplyReport;
use crate::store::Store;
use crate::CoreError;

/// Bonjour-Diensttyp, unter dem der PC im Netz erscheint.
pub const SERVICE_TYPE: &str = "_nokus._tcp";
/// Längste erlaubte Nachricht nach der Anmeldung.
pub const MAX_FRAME: usize = 64 * 1024 * 1024;
/// Längste Nachricht vor der Anmeldung (Herausforderung, Hallo, Anmeldung, Antwort).
pub const MAX_AUTH_FRAME: usize = 4 * 1024;
/// So lange wartet jede Seite höchstens auf einen einzelnen Lese- oder Schreibschritt.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// Bis dahin muss die Anmeldung abgeschlossen sein (ab Verbindungsaufbau), aus Sicht des iPads.
pub const AUTH_DEADLINE: Duration = Duration::from_secs(15);
/// Frist des PCs bis zur Anmeldung: kurz, damit stille Verbindungen die Plätze vor der Anmeldung
/// nicht lange belegen (Gegenprüfung 14.12.2026, WLAN M1). Im selben Netz dauert die Anmeldung
/// Bruchteile einer Sekunde.
pub const SERVE_AUTH_DEADLINE: Duration = Duration::from_secs(5);
/// Mindestrate nach der Anmeldung (Byte je Sekunde): Frist einer Nachricht = `TIMEOUT` +
/// Länge / Rate, bei 64 MB also gut 17 Minuten.
pub const MIN_RATE: usize = 64 * 1024;
/// Längste Dauer einer ganzen Verbindung.
const MAX_CONNECTION: Duration = Duration::from_secs(60 * 60);
/// Größe der Stücke beim Lesen und Schreiben; der Speicher wächst mit dem, was ankommt.
const CHUNK: usize = 64 * 1024;

/// Herausforderung des PCs (Fassung 2 des WLAN-Wegs) + 32 Zufallsbytes
const CHALLENGE_MAGIC: &[u8; 4] = b"NKW2";
/// Ablehnung vor der Anmeldung + 1 Byte Grund (`Refusal`), kein Text
const REFUSED_MAGIC: &[u8; 4] = b"NKER";
/// Antwort auf eine Hallo-Nachricht: Kopplung angelegt, Prüfcode jetzt vergleichen
const PAIRED_MAGIC: &[u8; 4] = b"NKPA";
/// Verschlüsselte Meldung: getrennt eingerichtet
const STATUS_SEPARATE: u8 = 1;
/// Verschlüsselte Meldung: sonstiger Fehler
const STATUS_ERROR: u8 = 2;

/// Fristen; in Tests kürzer.
#[derive(Debug, Clone, Copy)]
struct Limits {
    auth: Duration,
    step: Duration,
    min_rate: usize,
}

const LIMITS: Limits = Limits {
    auth: AUTH_DEADLINE,
    step: TIMEOUT,
    min_rate: MIN_RATE,
};

/// Fristen am PC: kürzere Frist bis zur Anmeldung.
const SERVE_LIMITS: Limits = Limits {
    auth: SERVE_AUTH_DEADLINE,
    ..LIMITS
};

/// Grund einer Ablehnung vor der Anmeldung. Das iPad zeigt dafür feste Texte; ein Gerät, das
/// sich als PC ausgibt, kann damit nichts anderes auslösen als eine dieser Meldungen. Deshalb
/// fordert keiner der Texte dazu auf, etwas aufzuheben oder zu löschen (Gegenprüfung 14.12.2026,
/// L1). Die Gründe sind fein genug, dass das iPad selbst sagen kann, was los ist; der PC zeigt
/// Fehler vor der Anmeldung nicht an (L2). Unbekannte Zahlen (neuere Fassung) gelten als
/// `Refused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    NotPaired = 1,
    NotConfirmed = 2,
    Refused = 3,
    /// Hallo: Der QR-Code am PC ist abgelaufen.
    QrExpired = 4,
    /// Hallo: Am PC läuft gerade keine Kopplung (kein QR-Code angezeigt).
    NoPairingRunning = 5,
    /// Hallo: passt nicht zum QR-Code, den der PC gerade zeigt.
    KeyMismatch = 6,
    /// Am PC ist das Beispiel geöffnet.
    Demo = 7,
}

impl Refusal {
    fn from_frame(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 5 || &bytes[..4] != REFUSED_MAGIC {
            return None;
        }
        Some(match bytes[4] {
            1 => Refusal::NotPaired,
            2 => Refusal::NotConfirmed,
            4 => Refusal::QrExpired,
            5 => Refusal::NoPairingRunning,
            6 => Refusal::KeyMismatch,
            7 => Refusal::Demo,
            _ => Refusal::Refused,
        })
    }

    /// Fester Text auf dem iPad.
    fn text(self) -> &'static str {
        match self {
            Refusal::NotPaired => "Der PC meldet, dass er dieses Gerät nicht kennt. Sieh am PC unter „Abgleich“ nach, ob dieses Gerät dort gekoppelt ist.",
            Refusal::NotConfirmed => "Die Kopplung ist am PC noch nicht bestätigt. Vergleiche dort den Prüfcode und bestätige ihn.",
            Refusal::Refused => "Der PC hat den Abgleich abgelehnt. Sind beide Geräte auf dem neuesten Stand von NoKuS?",
            Refusal::QrExpired => "Der QR-Code am PC ist abgelaufen. Zeige ihn dort neu an und scanne ihn erneut.",
            Refusal::NoPairingRunning => "Am PC läuft gerade keine Kopplung. Steht dort schon ein Prüfcode, vergleiche ihn und bestätige ihn hier; sonst zeige am PC den QR-Code neu an und scanne ihn.",
            Refusal::KeyMismatch => "Die Kopplung passt nicht zum QR-Code, den der PC gerade zeigt. Scanne den angezeigten QR-Code erneut.",
            Refusal::Demo => "Am PC ist gerade das Beispiel geöffnet. Beende es dort, dann gleiche erneut ab.",
        }
    }

    fn error(self) -> CoreError {
        CoreError::Data(self.text().into())
    }

    /// Grund für eine abgelehnte Hallo-Nachricht (`complete_pairing`).
    fn for_hello(e: &CoreError) -> Self {
        match e {
            CoreError::Data(m) if m == QR_EXPIRED => Refusal::QrExpired,
            CoreError::Data(m) if m == NO_PAIRING_RUNNING => Refusal::NoPairingRunning,
            CoreError::Data(m) if m == HELLO_MISMATCH => Refusal::KeyMismatch,
            _ => Refusal::Refused,
        }
    }
}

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

/// Verbindung, deren Wartezeit sich vor jedem Schritt setzen lässt.
pub trait Conn: Read + Write {
    /// Höchstens so lange auf den nächsten Lese- oder Schreibschritt warten.
    fn arm(&mut self, wait: Duration) -> std::io::Result<()>;
}

impl Conn for TcpStream {
    fn arm(&mut self, wait: Duration) -> std::io::Result<()> {
        // `Some(0)` ist unzulässig
        let wait = wait.max(Duration::from_millis(1));
        self.set_read_timeout(Some(wait))?;
        self.set_write_timeout(Some(wait))
    }
}

/// Zugriff auf die Datenbank für einzelne Schritte. Am PC und auf dem iPad hängt sie an einer
/// Sperre (`Mutex<Store>`), die nur für den Schritt gehalten wird.
pub trait StoreAccess {
    fn with_store<T>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, CoreError>,
    ) -> Result<T, CoreError>;
}

impl StoreAccess for Mutex<Store> {
    fn with_store<T>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut guard = self
            .lock()
            .map_err(|_| CoreError::Data("Interner Sperrfehler".into()))?;
        f(&mut guard)
    }
}

/// Eine Datenbank, die der Aufrufer ohnehin allein hat (`&mut Store`).
struct Exclusive<'a>(RefCell<&'a mut Store>);

impl StoreAccess for Exclusive<'_> {
    fn with_store<T>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut guard = self.0.borrow_mut();
        f(&mut guard)
    }
}

fn net(e: std::io::Error) -> CoreError {
    use std::io::ErrorKind::*;
    let msg = match e.kind() {
        TimedOut | WouldBlock => "Das andere Gerät antwortet nicht.".to_string(),
        ConnectionRefused => {
            "Der PC ist nicht erreichbar. Läuft dort „Mit iPad abgleichen“?".to_string()
        }
        UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe | WriteZero => {
            "Die Verbindung wurde unterbrochen.".to_string()
        }
        _ => format!("Netzwerkfehler: {e}"),
    };
    CoreError::Data(msg)
}

fn too_big() -> CoreError {
    CoreError::Data("Das Abgleichpaket ist zu groß.".into())
}

fn too_slow() -> CoreError {
    CoreError::Data("Das andere Gerät war zu langsam; die Verbindung wurde beendet.".into())
}

/// Restzeit bis `deadline`, höchstens ein Schritt.
fn wait_until(deadline: Instant, lim: &Limits) -> Result<Duration, CoreError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .map(|d| d.min(lim.step))
        .ok_or_else(too_slow)
}

/// Fehler eines Lese- oder Schreibschritts; lief dabei die feste Frist ab, sagt er das.
fn step_error(e: std::io::Error, deadline: Instant) -> CoreError {
    use std::io::ErrorKind::{TimedOut, WouldBlock};
    let expired = Instant::now() + Duration::from_millis(5) >= deadline;
    if matches!(e.kind(), TimedOut | WouldBlock) && expired {
        too_slow()
    } else {
        net(e)
    }
}

/// Frist für eine Nachricht von `len` Byte: Grundzeit plus Mindestrate, höchstens `cap`.
fn transfer_deadline(len: usize, cap: Instant, lim: &Limits) -> Instant {
    let ms = (len as u64).saturating_mul(1000) / lim.min_rate.max(1) as u64;
    cap.min(Instant::now() + lim.step + Duration::from_millis(ms))
}

fn read_some<S: Conn>(
    s: &mut S,
    buf: &mut [u8],
    deadline: Instant,
    lim: &Limits,
) -> Result<usize, CoreError> {
    loop {
        s.arm(wait_until(deadline, lim)?).map_err(net)?;
        match s.read(buf) {
            Ok(0) => return Err(net(std::io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(step_error(e, deadline)),
        }
    }
}

fn write_all_by<S: Conn>(
    s: &mut S,
    mut buf: &[u8],
    deadline: Instant,
    lim: &Limits,
) -> Result<(), CoreError> {
    while !buf.is_empty() {
        s.arm(wait_until(deadline, lim)?).map_err(net)?;
        match s.write(buf) {
            Ok(0) => return Err(net(std::io::ErrorKind::WriteZero.into())),
            Ok(n) => buf = &buf[n..],
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(step_error(e, deadline)),
        }
    }
    Ok(())
}

fn write_frame<S: Conn>(
    s: &mut S,
    bytes: &[u8],
    cap: Instant,
    lim: &Limits,
) -> Result<(), CoreError> {
    if bytes.len() > MAX_FRAME {
        return Err(too_big());
    }
    let deadline = transfer_deadline(bytes.len(), cap, lim);
    write_all_by(s, &(bytes.len() as u32).to_be_bytes(), deadline, lim)?;
    for part in bytes.chunks(CHUNK) {
        write_all_by(s, part, deadline, lim)?;
    }
    s.flush().map_err(net)
}

/// Eine Nachricht lesen, höchstens `max` Byte, spätestens bis `cap`. Was größer angekündigt
/// wird, wird abgelehnt, bevor etwas gelesen oder Speicher belegt wird; sonst wächst der
/// Speicher mit dem, was tatsächlich ankommt, nicht mit der angekündigten Länge.
fn read_frame<S: Conn>(
    s: &mut S,
    max: usize,
    cap: Instant,
    lim: &Limits,
) -> Result<Vec<u8>, CoreError> {
    let mut len = [0u8; 4];
    let head = cap.min(Instant::now() + lim.step);
    let mut done = 0;
    while done < len.len() {
        done += read_some(s, &mut len[done..], head, lim)?;
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err(too_big());
    }
    let deadline = transfer_deadline(len, cap, lim);
    let mut buf = Vec::with_capacity(len.min(CHUNK));
    let mut chunk = vec![0u8; len.clamp(1, CHUNK)];
    while buf.len() < len {
        let want = (len - buf.len()).min(chunk.len());
        let n = read_some(s, &mut chunk[..want], deadline, lim)?;
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(buf)
}

/// Ablehnung vor der Anmeldung schicken (nur der Grund als Zahl), dann den Fehler weitergeben.
fn refuse<S: Conn>(
    s: &mut S,
    why: Refusal,
    cap: Instant,
    lim: &Limits,
    err: CoreError,
) -> CoreError {
    let mut msg = REFUSED_MAGIC.to_vec();
    msg.push(why as u8);
    let _ = write_frame(s, &msg, cap, lim);
    err
}

/// Verschlüsselte Meldung des PCs, gebunden an den Zufallswert des iPads.
fn status_frame(
    key: &[u8; 32],
    me: &str,
    to: &str,
    nonce: &[u8; 32],
    e: &CoreError,
) -> Result<Vec<u8>, CoreError> {
    let (code, text) = match e {
        CoreError::SeparateSetup { detail } => (STATUS_SEPARATE, detail.clone()),
        _ => (STATUS_ERROR, e.to_string()),
    };
    let mut plain = nonce.to_vec();
    plain.push(code);
    plain.extend_from_slice(text.as_bytes());
    seal_control(key, Control::Status, me, to, &plain)
}

/// Meldung des PCs öffnen. Nur eine mit dem Schlüssel der Kopplung verschlüsselte, an diese
/// Verbindung gebundene Meldung wird als solche gezeigt; „getrennt eingerichtet“ (mit dem
/// Angebot, dieses Gerät zu leeren) kommt nur so zustande.
fn read_status(key: &[u8; 32], peer: &str, me: &str, nonce: &[u8; 32], bytes: &[u8]) -> CoreError {
    match open_control(key, Control::Status, bytes) {
        Ok((from, to, plain))
            if from == peer && to == me && plain.len() > 32 && plain[..32] == nonce[..] =>
        {
            let text = String::from_utf8_lossy(&plain[33..]).to_string();
            if plain[32] == STATUS_SEPARATE {
                CoreError::SeparateSetup { detail: text }
            } else {
                CoreError::Data(format!("Das andere Gerät meldet: {text}"))
            }
        }
        _ => CoreError::Data(
            "Die Antwort des PCs ließ sich nicht prüfen und wurde verworfen.".into(),
        ),
    }
}

/// Angemeldetes iPad: Absender, sein Zufallswert, Schlüssel der Kopplung (wird nach der
/// Verbindung überschrieben).
type Session = (String, [u8; 32], zeroize::Zeroizing<[u8; 32]>);

/// Anmeldung des iPads prüfen: Kopf, bestätigte Kopplung, Schlüssel, Herausforderung.
fn authenticate<A: StoreAccess>(
    store: &A,
    me: &str,
    frame: &[u8],
    challenge: &[u8; 32],
) -> Result<Session, (Refusal, CoreError)> {
    let bad = |m: &str| (Refusal::Refused, CoreError::Data(m.into()));
    let (from, to) = control_header(frame, Control::Auth).ok_or_else(|| {
        bad("Das Gerät hat sich nicht angemeldet. Ist NoKuS auf beiden Geräten auf dem neuesten Stand?")
    })?;
    if to != me {
        return Err(bad("Die Anmeldung ist für ein anderes Gerät bestimmt."));
    }
    let key = store
        .with_store(|st| {
            Ok(match st.pairings()?.into_iter().find(|p| p.peer == from) {
                None => Err(Refusal::NotPaired),
                Some(p) if !p.confirmed => Err(Refusal::NotConfirmed),
                Some(_) => Ok(st.confirmed_key(&from)?),
            })
        })
        .map_err(|e| (Refusal::Refused, e))?
        .map_err(|why| {
            let text = match why {
                Refusal::NotConfirmed => NOT_CONFIRMED,
                _ => "Mit diesem Gerät besteht keine Kopplung.",
            };
            (why, CoreError::Data(text.into()))
        })?;
    let (f, t, plain) =
        open_control(&key, Control::Auth, frame).map_err(|e| (Refusal::Refused, e))?;
    if f != from || t != me || plain.len() != 64 || plain[..32] != challenge[..] {
        return Err(bad("Die Anmeldung passt nicht zu dieser Verbindung."));
    }
    let mut nonce = [0u8; 32];
    nonce.copy_from_slice(&plain[32..]);
    Ok((from, nonce, key))
}

/// PC-Seite: eine angenommene Verbindung bedienen. `snapshot` wie bei `sync_folder`. Die
/// Datenbank ist nur für einzelne Schritte gesperrt, nie während auf das Netz gewartet wird.
pub fn serve_connection<A: StoreAccess, S: Conn>(
    store: &A,
    s: &mut S,
    snapshot: Option<&Path>,
) -> Result<WlanReport, CoreError> {
    serve_with(store, s, snapshot, &SERVE_LIMITS)
}

/// Fehler einer Verbindung am PC. `authenticated`: Das Gerät hatte sich vorher mit einer
/// bestätigten Kopplung angemeldet. Fehler davor stammen von fremden, alten oder kaputten
/// Verbindungen (auch einem fehlgeschlagenen Hallo); die Desktop-App protokolliert sie nur und
/// zeigt sie nicht an (Offene Punkte nach der Sicherheitsprüfung 14.12.2026, A6).
#[derive(Debug)]
pub struct ServeError {
    pub error: CoreError,
    pub authenticated: bool,
}

/// Wie `serve_connection`, sagt im Fehlerfall aber, ob die Anmeldung schon gelungen war.
pub fn serve_connection_checked<A: StoreAccess, S: Conn>(
    store: &A,
    s: &mut S,
    snapshot: Option<&Path>,
) -> Result<WlanReport, ServeError> {
    serve_connection_flagged(store, s, snapshot, &AtomicBool::new(false))
}

/// Wie `serve_connection_checked`; `authenticated` wird gesetzt, sobald sich das Gerät
/// angemeldet hat. Die Desktop-App zählt damit die Plätze vor und nach der Anmeldung getrennt
/// (Gegenprüfung 14.12.2026, WLAN M1).
pub fn serve_connection_flagged<A: StoreAccess, S: Conn>(
    store: &A,
    s: &mut S,
    snapshot: Option<&Path>,
    authenticated: &AtomicBool,
) -> Result<WlanReport, ServeError> {
    serve_traced(store, s, snapshot, &SERVE_LIMITS, authenticated).map_err(|error| ServeError {
        error,
        authenticated: authenticated.load(Ordering::SeqCst),
    })
}

fn serve_with<A: StoreAccess, S: Conn>(
    store: &A,
    s: &mut S,
    snapshot: Option<&Path>,
    lim: &Limits,
) -> Result<WlanReport, CoreError> {
    serve_traced(store, s, snapshot, lim, &AtomicBool::new(false))
}

/// `authenticated` wird gesetzt, sobald die Anmeldung geprüft ist.
fn serve_traced<A: StoreAccess, S: Conn>(
    store: &A,
    s: &mut S,
    snapshot: Option<&Path>,
    lim: &Limits,
    authenticated: &AtomicBool,
) -> Result<WlanReport, CoreError> {
    let start = Instant::now();
    let auth_by = start + lim.auth;
    let me = match store.with_store(|st| Ok((st.is_demo()?, st.device_id()?))) {
        Ok((false, me)) => me,
        Ok((true, _)) => {
            let e = CoreError::Data("Im Beispiel ist der Abgleich gesperrt.".into());
            return Err(refuse(s, Refusal::Demo, auth_by, lim, e));
        }
        Err(e) => return Err(refuse(s, Refusal::Refused, auth_by, lim, e)),
    };
    let challenge = random32();
    let mut msg = CHALLENGE_MAGIC.to_vec();
    msg.extend_from_slice(&challenge);
    write_frame(s, &msg, auth_by, lim)?;
    // Vor der Anmeldung: kleine Nachricht, feste Frist, keine Sperre beim Warten
    let first = read_frame(s, MAX_AUTH_FRAME, auth_by, lim)?;
    let mut rep = WlanReport::default();
    if Store::is_hello(&first) {
        // Nur die Kopplung anlegen; Daten erst, wenn der Prüfcode auf beiden Geräten
        // bestätigt ist (Sicherheitsprüfung 14.12.2026, F-5bac5b3e06)
        let info = match store.with_store(|st| st.complete_pairing(&first)) {
            Ok(info) => info,
            Err(e) => return Err(refuse(s, Refusal::for_hello(&e), auth_by, lim, e)),
        };
        rep.peer = info.peer.clone();
        rep.paired = Some(info);
        write_frame(s, PAIRED_MAGIC, auth_by, lim)?;
        return Ok(rep);
    }
    let (from, nonce, key) = match authenticate(store, &me, &first, &challenge) {
        Ok(x) => x,
        Err((why, e)) => return Err(refuse(s, why, auth_by, lim, e)),
    };
    authenticated.store(true, Ordering::SeqCst);
    rep.peer = from.clone();
    write_frame(
        s,
        &seal_control(&key, Control::Accept, &me, &from, &nonce)?,
        auth_by,
        lim,
    )?;

    // Angemeldet. Meldungen an das iPad gehen ab hier nur noch verschlüsselt.
    let cap = start + MAX_CONNECTION;
    let pkg = read_frame(s, MAX_FRAME, cap, lim)?;
    let step = store.with_store(|st| {
        // erst prüfen, dann sichern (F-b2602e584a)
        let pkg = st.open_sealed(&pkg)?;
        if pkg.from != from {
            return Err(CoreError::Data(
                "Die Verbindung wechselte das Gerät.".into(),
            ));
        }
        // Format, Stempel, Bestätigung, getrennte Einrichtung: vor der Sicherung (M2)
        st.check_package(&pkg)?;
        let mut taken = false;
        if let Some(snap) = snapshot {
            st.snapshot_to(snap)?;
            taken = true;
        }
        let received = st.apply_changes(&pkg)?;
        crate::replica::drop_snapshot_after_deletions(snapshot, &received, &mut taken)?;
        Ok((received, taken, st.export_sealed(&from)?))
    });
    let (received, taken, answer) = match step {
        Ok(x) => x,
        Err(e) => {
            if let Ok(f) = status_frame(&key, &me, &from, &nonce, &e) {
                let _ = write_frame(s, &f, cap, lim);
            }
            return Err(e);
        }
    };
    rep.received = received;
    rep.snapshot = taken;
    write_frame(s, &answer, cap, lim)?;
    let last = read_frame(s, MAX_FRAME, cap, lim)?;
    let r = store.with_store(|st| {
        let pkg = st.open_sealed(&last)?;
        if pkg.from != from {
            return Err(CoreError::Data(
                "Die Verbindung wechselte das Gerät.".into(),
            ));
        }
        st.apply_changes(&pkg)
    })?;
    add(&mut rep.received, r);
    Ok(rep)
}

/// iPad-Seite: mit dem PC unter `addr` abgleichen. `hello`: Hallo-Nachricht aus
/// `accept_pairing`, wenn die Kopplung gerade erst entsteht. Die Datenbank ist nur für einzelne
/// Schritte gesperrt, nie während auf das Netz gewartet wird.
pub fn sync_connection<A: StoreAccess>(
    store: &A,
    addr: SocketAddr,
    peer: &str,
    hello: Option<&[u8]>,
    snapshot: Option<&Path>,
) -> Result<WlanReport, CoreError> {
    // ohne Kopplung wird gar nicht erst verbunden
    store.with_store(|st| {
        if st.pairings()?.iter().any(|p| p.peer == peer) {
            Ok(())
        } else {
            Err(CoreError::Data(
                "Mit diesem Gerät besteht keine Kopplung.".into(),
            ))
        }
    })?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(net)?;
    stream.set_nodelay(true).map_err(net)?;
    sync_with(store, &mut stream, peer, hello, snapshot, &LIMITS)
}

fn sync_with<A: StoreAccess, S: Conn>(
    store: &A,
    s: &mut S,
    peer: &str,
    hello: Option<&[u8]>,
    snapshot: Option<&Path>,
    lim: &Limits,
) -> Result<WlanReport, CoreError> {
    let start = Instant::now();
    let auth_by = start + lim.auth;
    let first = read_frame(s, MAX_AUTH_FRAME, auth_by, lim).map_err(|_| {
        CoreError::Data(
            "Der PC hat sich nicht gemeldet. Läuft dort NoKuS in der neuesten Fassung mit eingeschaltetem WLAN-Abgleich?".into(),
        )
    })?;
    if let Some(why) = Refusal::from_frame(&first) {
        return Err(why.error());
    }
    if first.len() != 36 || &first[..4] != CHALLENGE_MAGIC {
        return Err(CoreError::Data(
            "Der PC antwortet nicht wie erwartet. Ist NoKuS auf beiden Geräten auf dem neuesten Stand?".into(),
        ));
    }
    let challenge = &first[4..];

    // Kopplung im Entstehen: nur die Hallo-Nachricht. Daten gehen erst, wenn der Prüfcode
    // auf beiden Geräten bestätigt ist.
    if let Some(h) = hello {
        write_frame(s, h, auth_by, lim)?;
        let answer = read_frame(s, MAX_AUTH_FRAME, auth_by, lim)?;
        if answer == PAIRED_MAGIC {
            return Ok(WlanReport {
                peer: peer.to_string(),
                ..Default::default()
            });
        }
        return Err(Refusal::from_frame(&answer).map_or_else(
            || CoreError::Data("Das andere Gerät hat die Kopplung nicht bestätigt.".into()),
            Refusal::error,
        ));
    }

    // Anmelden; ohne bestätigte Kopplung geht nichts hinaus
    let (me, key) = store.with_store(|st| Ok((st.device_id()?, st.confirmed_key(peer)?)))?;
    let nonce = random32();
    let mut plain = challenge.to_vec();
    plain.extend_from_slice(&nonce);
    write_frame(
        s,
        &seal_control(&key, Control::Auth, &me, peer, &plain)?,
        auth_by,
        lim,
    )?;
    let answer = read_frame(s, MAX_AUTH_FRAME, auth_by, lim)?;
    if let Some(why) = Refusal::from_frame(&answer) {
        return Err(why.error());
    }
    let genuine = open_control(&key, Control::Accept, &answer)
        .is_ok_and(|(f, t, p)| f == peer && t == me && p[..] == nonce[..]);
    if !genuine {
        return Err(CoreError::Data(
            "Geantwortet hat ein anderes Gerät als das gekoppelte.".into(),
        ));
    }

    // Der PC ist angemeldet: jetzt erst das Paket
    let cap = start + MAX_CONNECTION;
    let pkg = store.with_store(|st| st.export_sealed(peer))?;
    write_frame(s, &pkg, cap, lim)?;
    let answer = read_frame(s, MAX_FRAME, cap, lim)?;
    if control_header(&answer, Control::Status).is_some() {
        return Err(read_status(&key, peer, &me, &nonce, &answer));
    }
    let (received, taken, last) = store.with_store(|st| {
        // erst prüfen, dann sichern (X-d6bfd8232e)
        let pkg = st.open_sealed(&answer)?;
        if pkg.from != peer {
            return Err(CoreError::Data(
                "Geantwortet hat ein anderes Gerät als das gekoppelte.".into(),
            ));
        }
        // Format, Stempel, Bestätigung, getrennte Einrichtung: vor der Sicherung (M2)
        st.check_package(&pkg)?;
        let mut taken = false;
        if let Some(snap) = snapshot {
            st.snapshot_to(snap)?;
            taken = true;
        }
        let received = st.apply_changes(&pkg)?;
        crate::replica::drop_snapshot_after_deletions(snapshot, &received, &mut taken)?;
        Ok((received, taken, st.export_sealed(peer)?))
    })?;
    write_frame(s, &last, cap, lim)?;
    Ok(WlanReport {
        peer: peer.to_string(),
        paired: None,
        received,
        snapshot: taken,
    })
}

fn add(a: &mut ApplyReport, b: ApplyReport) {
    a.rows += b.rows;
    a.deletes += b.deletes;
    a.older += b.older;
    a.conflicts += b.conflicts;
    a.notices += b.notices;
    a.held_back += b.held_back;
}

impl Store {
    /// PC-Seite: eine Verbindung annehmen und abgleichen (Tests, Probe). Die Desktop-App nimmt
    /// `serve_connection` mit der gemeinsamen Sperre.
    pub fn serve_once(
        &mut self,
        listener: &TcpListener,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        let (mut stream, _) = listener.accept().map_err(net)?;
        stream.set_nodelay(true).map_err(net)?;
        self.serve_stream(&mut stream, snapshot)
    }

    /// PC-Seite auf einer beliebigen Verbindung.
    pub fn serve_stream<S: Conn>(
        &mut self,
        s: &mut S,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        serve_connection(&Exclusive(RefCell::new(self)), s, snapshot)
    }

    /// iPad-Seite (Tests, Probe); das iPad nimmt `sync_connection` mit der gemeinsamen Sperre.
    pub fn sync_wlan(
        &mut self,
        addr: SocketAddr,
        peer: &str,
        hello: Option<&[u8]>,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        sync_connection(&Exclusive(RefCell::new(self)), addr, peer, hello, snapshot)
    }

    /// iPad-Seite auf einer beliebigen Verbindung.
    pub fn sync_stream<S: Conn>(
        &mut self,
        s: &mut S,
        peer: &str,
        hello: Option<&[u8]>,
        snapshot: Option<&Path>,
    ) -> Result<WlanReport, CoreError> {
        sync_with(
            &Exclusive(RefCell::new(self)),
            s,
            peer,
            hello,
            snapshot,
            &LIMITS,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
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

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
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

    /// Koppeln über das WLAN (nur die Hallo-Nachricht), dann Prüfcode auf beiden bestätigen.
    fn pair_wlan(mut pc: Store, ipad: &mut Store) -> (Store, PairingInfo) {
        let pc_id = pc.device_id().unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (on_ipad, hello) = ipad.accept_pairing(&qr, "PC").unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        let r = ipad.sync_wlan(addr, &pc_id, Some(&hello), None).unwrap();
        assert_eq!(r.received, ApplyReport::default());
        let (mut pc, results) = server.join().unwrap();
        let on_pc = results[0].as_ref().unwrap().paired.clone().unwrap();
        assert!(!on_pc.confirmed);
        assert_eq!(on_pc.check_code, on_ipad.check_code);
        pc.confirm_shown(&on_pc.peer).unwrap();
        ipad.confirm_shown(&pc_id).unwrap();
        (pc, on_pc)
    }

    /// Verbinden und die Herausforderung des PCs lesen.
    fn connect(addr: SocketAddr) -> (TcpStream, Vec<u8>) {
        let mut s = TcpStream::connect(addr).unwrap();
        let ch = read_frame(&mut s, MAX_AUTH_FRAME, soon(), &LIMITS).unwrap();
        assert_eq!(&ch[..4], CHALLENGE_MAGIC);
        (s, ch[4..].to_vec())
    }

    #[test]
    fn ablehnungen_haben_feste_gruende() {
        // Gegenprüfung 14.12.2026 (L1, L2, L3): Das iPad sagt selbst, warum; kein Text fordert
        // zum Aufheben auf. Ein zweites Hallo (das iPad behält es bis zur Bestätigung) schadet nicht.
        let (_dir, mut pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (_, hello) = ipad.accept_pairing(&qr, "PC").unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 2);
        ipad.sync_wlan(addr, &pc_id, Some(&hello), None).unwrap();
        let err = ipad
            .sync_wlan(addr, &pc_id, Some(&hello), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("keine Kopplung"), "{err}");
        assert!(err.contains(Refusal::NoPairingRunning.text()), "{err}");
        let (pc, results) = server.join().unwrap();
        assert!(results[0].is_ok() && results[1].is_err());
        // die Kopplung am PC ist geblieben, unbestätigt
        assert_eq!(pc.pairings().unwrap().len(), 1);
        for r in [
            Refusal::NotPaired,
            Refusal::NotConfirmed,
            Refusal::Refused,
            Refusal::QrExpired,
            Refusal::NoPairingRunning,
            Refusal::KeyMismatch,
            Refusal::Demo,
        ] {
            let mut f = REFUSED_MAGIC.to_vec();
            f.push(r as u8);
            assert_eq!(Refusal::from_frame(&f), Some(r));
            assert!(!r.text().contains("aufheben"), "{}", r.text());
            assert!(!r.text().contains("Hebe"), "{}", r.text());
        }
        assert_eq!(
            Refusal::for_hello(&CoreError::Data(QR_EXPIRED.into())),
            Refusal::QrExpired
        );
        assert_eq!(
            Refusal::for_hello(&CoreError::Data(HELLO_MISMATCH.into())),
            Refusal::KeyMismatch
        );
        // Beispiel am PC
        let dir = tempfile::tempdir().unwrap();
        let mut demo = Store::open(&dir.path().join("demo.db"), &[4u8; 32]).unwrap();
        crate::demo::build(&mut demo, date!(2026 - 11 - 30)).unwrap();
        let (l, addr) = listener();
        let server = thread::spawn(move || demo.serve_once(&l, None).map_err(|e| e.to_string()));
        let mut s = TcpStream::connect(addr).unwrap();
        let f = read_frame(&mut s, MAX_AUTH_FRAME, soon(), &LIMITS).unwrap();
        assert_eq!(Refusal::from_frame(&f), Some(Refusal::Demo));
        assert!(server.join().unwrap().is_err());
    }

    #[test]
    fn hallo_im_wlan_bringt_keine_daten() {
        // Sicherheitsprüfung 14.12.2026 (F-5bac5b3e06): Wer den QR-Code abfotografiert und
        // zuerst antwortet, bekommt vor der Bestätigung des Prüfcodes nichts.
        let (_dir, mut pc, mut attacker) = stores();
        let pc_id = pc.device_id().unwrap();
        crate::demo::build_unmarked(&mut pc, date!(2026 - 11 - 30)).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        let (_, hello) = attacker.accept_pairing(&qr, "PC").unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 2);
        // Hallo und gleich danach ein Paket auf derselben Verbindung: nach dem Hallo ist Schluss
        let (mut s, _) = connect(addr);
        write_frame(&mut s, &hello, soon(), &LIMITS).unwrap();
        assert_eq!(
            read_frame(&mut s, MAX_AUTH_FRAME, soon(), &LIMITS).unwrap(),
            PAIRED_MAGIC.to_vec()
        );
        // Die eigene Seite bestätigt der Angreifer selbst; der PC hat nicht bestätigt
        attacker.confirm_shown(&pc_id).unwrap();
        let err = attacker
            .sync_wlan(addr, &pc_id, None, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("nicht bestätigt"), "{err}");
        let (pc, results) = server.join().unwrap();
        assert!(results[1].is_err());
        assert_eq!(attacker.school_years().unwrap().len(), 0);
        assert!(!pc.pairings().unwrap()[0].confirmed);
    }

    #[test]
    fn kopplung_und_abgleich_im_wlan() {
        let (dir, pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        crate::demo::build_unmarked(&mut ipad, date!(2026 - 11 - 30)).unwrap();
        let (pc, on_pc) = pair_wlan(pc, &mut ipad);
        assert_eq!(on_pc.label, "iPad");
        // vor der Bestätigung kam nichts an
        assert_eq!(pc.school_years().unwrap().len(), 0);

        let (l, addr) = listener();
        let server = serve(pc, l, 2);
        let snap = dir.path().join("ipad-vor-abgleich.db");
        let r = ipad.sync_wlan(addr, &pc_id, None, Some(&snap)).unwrap();
        assert!(r.snapshot);
        // Zweiter Abgleich: nichts mehr zu tun
        let r2 = ipad.sync_wlan(addr, &pc_id, None, None).unwrap();
        assert_eq!(r2.received.rows, 0);
        let (pc, results) = server.join().unwrap();
        let first = results[0].as_ref().unwrap();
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
        let (pc, _) = pair_wlan(pc, &mut ipad);
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        let err = ipad.sync_wlan(addr, &pc_id, None, None).unwrap_err();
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
        let (_dir, pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        crate::demo::build_unmarked(&mut ipad, date!(2026 - 11 - 30)).unwrap();
        let (pc, _) = pair_wlan(pc, &mut ipad);
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        ipad.sync_wlan(addr, &pc_id, None, None).unwrap();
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
        // eine Verbindung mit Unsinn: PC lehnt ab, nur mit einem Grund als Zahl
        let (mut s, _) = connect(addr);
        write_frame(&mut s, b"NKS1-unsinn", soon(), &LIMITS).unwrap();
        let answer = read_frame(&mut s, MAX_AUTH_FRAME, soon(), &LIMITS).unwrap();
        assert_eq!(Refusal::from_frame(&answer), Some(Refusal::Refused));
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
        ipad.confirm_shown(&pc_id).unwrap();
        pc.unpair(&ipad.device_id().unwrap()).unwrap();
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        let err = ipad
            .sync_wlan(addr, &pc_id, None, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("nicht kennt"), "{err}");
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

    /// Verbindung im Speicher für `read_frame`; merkt sich den größten Lesepuffer.
    struct Mem {
        data: std::io::Cursor<Vec<u8>>,
        largest_read: usize,
    }

    impl Read for Mem {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.largest_read = self.largest_read.max(buf.len());
            self.data.read(buf)
        }
    }

    impl Write for Mem {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Conn for Mem {
        fn arm(&mut self, _: Duration) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn mem(bytes: Vec<u8>) -> Mem {
        Mem {
            data: std::io::Cursor::new(bytes),
            largest_read: 0,
        }
    }

    #[test]
    fn zu_grosse_nachricht() {
        let mut buf: Vec<u8> = ((MAX_FRAME + 1) as u32).to_be_bytes().to_vec();
        buf.extend_from_slice(b"x");
        assert!(read_frame(&mut mem(buf), MAX_FRAME, soon(), &LIMITS).is_err());
        // vor der Anmeldung schon ab 4 KB
        let mut buf: Vec<u8> = ((MAX_AUTH_FRAME + 1) as u32).to_be_bytes().to_vec();
        buf.extend_from_slice(&[0u8; MAX_AUTH_FRAME + 1]);
        let mut m = mem(buf);
        let err = read_frame(&mut m, MAX_AUTH_FRAME, soon(), &LIMITS).unwrap_err();
        assert!(err.to_string().contains("zu groß"), "{err}");
        assert_eq!(m.largest_read, 4, "nur die Länge gelesen");
    }

    #[test]
    fn angekuendigte_laenge_belegt_keinen_speicher() {
        // Sicherheitsprüfung 14.12.2026 (F-00fc561621): 64 MB angekündigt, 10 Byte geschickt.
        // Gelesen wird in Stücken; der Speicher wächst mit dem, was ankommt.
        let mut buf: Vec<u8> = (MAX_FRAME as u32).to_be_bytes().to_vec();
        buf.extend_from_slice(&[1u8; 10]);
        let mut m = mem(buf);
        assert!(read_frame(&mut m, MAX_FRAME, soon(), &LIMITS).is_err());
        assert!(m.largest_read <= CHUNK, "{}", m.largest_read);
    }

    #[test]
    fn zu_grosse_nachricht_vor_der_anmeldung_wird_sofort_abgelehnt() {
        // Sicherheitsprüfung 14.12.2026 (F-00fc561621): Wer ohne Anmeldung 64 MB ankündigt,
        // wird sofort getrennt, ohne dass der PC darauf wartet.
        let (_dir, pc, _ipad) = stores();
        let (l, addr) = listener();
        let server = serve(pc, l, 1);
        let (mut s, _) = connect(addr);
        let t = Instant::now();
        s.write_all(&(MAX_FRAME as u32).to_be_bytes()).unwrap();
        let (_pc, results) = server.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        let err = results[0].as_ref().unwrap_err();
        assert!(err.contains("zu groß"), "{err}");
    }

    #[test]
    fn langsame_verbindung_sperrt_weder_datenbank_noch_andere() {
        // Sicherheitsprüfung 14.12.2026 (F-5c6a4ce48d, F-00fc561621): Eine Verbindung, die
        // Byte für Byte tröpfelt, hält die Datenbank nicht und wird nach der Frist getrennt;
        // das echte iPad gleicht währenddessen ab.
        let (_dir, pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        crate::demo::build_unmarked(&mut ipad, date!(2026 - 11 - 30)).unwrap();
        let (pc, _) = pair_wlan(pc, &mut ipad);
        let pc = Arc::new(Mutex::new(pc));
        let lim = Limits {
            auth: Duration::from_millis(1500),
            // Wartezeit je Schritt lang: Nur die feste Frist der Anmeldung trennt den Angreifer
            step: Duration::from_secs(10),
            min_rate: MIN_RATE,
        };
        let (l, addr) = listener();
        let server = {
            let pc = pc.clone();
            thread::spawn(move || {
                let mut handles = Vec::new();
                for _ in 0..2 {
                    let (mut s, _) = l.accept().unwrap();
                    let pc = pc.clone();
                    handles.push(thread::spawn(move || {
                        let t = Instant::now();
                        let r = serve_with(&*pc, &mut s, None, &lim);
                        (r.map_err(|e| e.to_string()), t.elapsed())
                    }));
                }
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap())
                    .collect::<Vec<_>>()
            })
        };
        // Angreifer: kündigt 4000 Byte an und schickt alle 100 ms eins
        let (mut slow, _) = connect(addr);
        slow.write_all(&4000u32.to_be_bytes()).unwrap();
        let dripper = thread::spawn(move || {
            for _ in 0..40 {
                if slow.write_all(b"x").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        });
        thread::sleep(Duration::from_millis(200));
        // Datenbank frei, obwohl die Verbindung offen ist
        let t = Instant::now();
        drop(pc.lock().unwrap());
        assert!(
            t.elapsed() < Duration::from_millis(200),
            "{:?}",
            t.elapsed()
        );
        // Das echte iPad gleicht ab, während der Angreifer noch tröpfelt
        let r = ipad.sync_wlan(addr, &pc_id, None, None).unwrap();
        assert_eq!(r.received.rows, 0);
        let results = server.join().unwrap();
        dripper.join().unwrap();
        let (slow_result, slow_time) = &results[0];
        let err = slow_result.as_ref().unwrap_err();
        assert!(err.contains("zu langsam"), "{err}");
        assert!(*slow_time < Duration::from_secs(3), "{slow_time:?}");
        assert!(results[1].0.as_ref().unwrap().received.rows > 1000);
        assert!(!pc.lock().unwrap().school_years().unwrap().is_empty());
    }

    /// Ein Gerät, das sich per Bonjour als PC ausgibt: schickt die Herausforderung, liest die
    /// Anmeldung und antwortet mit `reply` (`before_auth`: statt der Herausforderung).
    fn fake_pc(before_auth: bool, reply: Vec<u8>) -> (SocketAddr, thread::JoinHandle<()>) {
        let (l, addr) = listener();
        let h = thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            if before_auth {
                write_frame(&mut s, &reply, soon(), &LIMITS).unwrap();
                return;
            }
            let mut ch = CHALLENGE_MAGIC.to_vec();
            ch.extend_from_slice(&[7u8; 32]);
            write_frame(&mut s, &ch, soon(), &LIMITS).unwrap();
            let _ = read_frame(&mut s, MAX_AUTH_FRAME, soon(), &LIMITS);
            let _ = write_frame(&mut s, &reply, soon(), &LIMITS);
            let _ = read_frame(&mut s, MAX_FRAME, soon(), &LIMITS);
        });
        (addr, h)
    }

    #[test]
    fn ungepruefte_meldungen_des_pcs_werden_nicht_geglaubt() {
        // Sicherheitsprüfung 14.12.2026 (F-b6db5a54dd, F-6f879bc483, F-4dad71c538): Ein Gerät,
        // das sich als PC ausgibt, kann weder „getrennt eingerichtet“ (mit dem Angebot, das
        // iPad zu leeren) noch eigenen Text oder „Abgleich angehalten“ auslösen.
        let (_dir, pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        let (_pc, _) = pair_wlan(pc, &mut ipad);
        let text = |magic: &[u8], t: &str| {
            let mut v = magic.to_vec();
            v.extend_from_slice(t.as_bytes());
            v
        };
        let cases = [
            (true, text(b"NKDY", "Bitte alles löschen")),
            (false, text(b"NKDY", "Bitte alles löschen")),
            (
                true,
                text(b"NKER", "Abgleich angehalten: Bitte alles löschen"),
            ),
            (
                false,
                text(b"NKER", "Abgleich angehalten: Bitte alles löschen"),
            ),
            // Ablehnung mit angehängtem Text gilt nicht als Ablehnung
            (
                false,
                text(&[b'N', b'K', b'E', b'R', 3], "Bitte alles löschen"),
            ),
            // Meldung mit falschem Schlüssel
            (
                false,
                seal_control(
                    &[1u8; 32],
                    Control::Status,
                    &pc_id,
                    "x",
                    b"Bitte alles loeschen",
                )
                .unwrap(),
            ),
        ];
        for (before_auth, reply) in cases {
            let (addr, h) = fake_pc(before_auth, reply);
            let err = ipad.sync_wlan(addr, &pc_id, None, None).unwrap_err();
            assert!(!matches!(err, CoreError::SeparateSetup { .. }), "{err}");
            let msg = err.to_string();
            assert!(!msg.contains("löschen"), "{msg}");
            assert!(!msg.contains("angehalten"), "{msg}");
            h.join().unwrap();
        }
        // nichts übernommen, Kopplung unverändert
        assert_eq!(ipad.school_years().unwrap().len(), 0);
        assert!(ipad.pairings().unwrap()[0].confirmed);
    }

    #[test]
    fn meldung_aus_einer_anderen_verbindung_gilt_nicht() {
        // Eine echte, verschlüsselte Meldung des PCs gilt nur für die Verbindung, in der sie
        // kam (Zufallswert des iPads); mitgeschnitten und später eingespielt zählt sie nicht.
        let (_dir, pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        let (pc, _) = pair_wlan(pc, &mut ipad);
        let key = pc.confirmed_key(&ipad.device_id().unwrap()).unwrap();
        let me = ipad.device_id().unwrap();
        let old = status_frame(
            &key,
            &pc_id,
            &me,
            &[9u8; 32],
            &CoreError::SeparateSetup {
                detail: "alt".into(),
            },
        )
        .unwrap();
        let err = read_status(&key, &pc_id, &me, &[8u8; 32], &old);
        assert!(!matches!(err, CoreError::SeparateSetup { .. }), "{err}");
        let fresh = read_status(&key, &pc_id, &me, &[9u8; 32], &old);
        assert!(matches!(fresh, CoreError::SeparateSetup { .. }), "{fresh}");
    }

    #[test]
    fn sicherung_erst_nach_geprueftem_paket() {
        // Sicherheitsprüfung 14.12.2026 (F-b2602e584a): Ein Paket, das sich nicht öffnen lässt,
        // überschreibt die Sicherung vor dem letzten Abgleich nicht.
        let (dir, pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        let (mut pc, _) = pair_wlan(pc, &mut ipad);
        let snap = dir.path().join("pc-vor-abgleich.db");
        std::fs::write(&snap, b"alte Sicherung").unwrap();
        let (l, addr) = listener();
        let server = {
            let snap = snap.clone();
            thread::spawn(move || pc.serve_once(&l, Some(&snap)).map_err(|e| e.to_string()))
        };
        // echt angemeldet, dann ein kaputtes Paket
        let me = ipad.device_id().unwrap();
        let key = ipad.confirmed_key(&pc_id).unwrap();
        let (mut s, challenge) = connect(addr);
        let mut plain = challenge;
        plain.extend_from_slice(&[3u8; 32]);
        let auth = seal_control(&key, Control::Auth, &me, &pc_id, &plain).unwrap();
        write_frame(&mut s, &auth, soon(), &LIMITS).unwrap();
        let accept = read_frame(&mut s, MAX_AUTH_FRAME, soon(), &LIMITS).unwrap();
        assert!(open_control(&key, Control::Accept, &accept).is_ok());
        let mut pkg = ipad.export_sealed(&pc_id).unwrap();
        let last = pkg.len() - 1;
        pkg[last] ^= 1;
        write_frame(&mut s, &pkg, soon(), &LIMITS).unwrap();
        // Der PC meldet den Fehler verschlüsselt
        let status = read_frame(&mut s, MAX_FRAME, soon(), &LIMITS).unwrap();
        let err = read_status(&key, &pc_id, &me, &[3u8; 32], &status).to_string();
        assert!(err.contains("entschlüsseln"), "{err}");
        assert!(server.join().unwrap().is_err());
        assert_eq!(std::fs::read(&snap).unwrap(), b"alte Sicherung");
    }

    #[test]
    fn fehler_vor_der_anmeldung_sind_als_solche_erkennbar() {
        // Offene Punkte A6: Fremde Verbindungen sollen am PC keine Fehlermeldung auslösen, die
        // Desktop-App muss sie deshalb von Fehlern angemeldeter Geräte unterscheiden können.
        let (_dir, pc, mut ipad) = stores();
        let pc_id = pc.device_id().unwrap();
        let (mut pc, _) = pair_wlan(pc, &mut ipad);
        let (l, addr) = listener();
        let server = thread::spawn(move || {
            let mut out = Vec::new();
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let r = serve_connection_checked(&Exclusive(RefCell::new(&mut pc)), &mut s, None);
                out.push(r.map(|_| ()).map_err(|e| e.authenticated));
            }
            out
        });
        // 1. Fremde Verbindung: Unsinn statt Anmeldung
        let (mut s, _) = connect(addr);
        write_frame(&mut s, b"kein NoKuS", soon(), &LIMITS).unwrap();
        drop(s);
        // 2. Angemeldet, dann ein kaputtes Paket
        let me = ipad.device_id().unwrap();
        let key = ipad.confirmed_key(&pc_id).unwrap();
        let (mut s, challenge) = connect(addr);
        let mut plain = challenge;
        plain.extend_from_slice(&[4u8; 32]);
        let auth = seal_control(&key, Control::Auth, &me, &pc_id, &plain).unwrap();
        write_frame(&mut s, &auth, soon(), &LIMITS).unwrap();
        let accept = read_frame(&mut s, MAX_AUTH_FRAME, soon(), &LIMITS).unwrap();
        assert!(open_control(&key, Control::Accept, &accept).is_ok());
        write_frame(&mut s, b"kaputtes Paket", soon(), &LIMITS).unwrap();
        let _ = read_frame(&mut s, MAX_FRAME, soon(), &LIMITS);
        assert_eq!(server.join().unwrap(), [Err(false), Err(true)]);
    }
}
