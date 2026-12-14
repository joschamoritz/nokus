//! WLAN-Abgleich am PC: wartet im Hintergrund auf das iPad und ist per Bonjour
//! (`_nokus._tcp`) im Netz sichtbar. Im TXT-Eintrag steht nur die zufällige Gerätekennung.
//!
//! Jede Verbindung läuft in einem eigenen Thread (höchstens `MAX_CONNECTIONS` zugleich, davon
//! höchstens `MAX_PREAUTH` vor der Anmeldung und `MAX_PREAUTH_PER_IP` je Adresse); die
//! Datenbank ist dabei nur für einzelne Schritte gesperrt (`NokusStore::serve_wlan`). Eine
//! langsame oder fremde Verbindung hält also weder die App noch das echte iPad auf.
//! `stop` trennt offene Verbindungen, bevor es auf die Threads wartet, und hängt deshalb nicht
//! (Sicherheitsprüfung 14.12.2026, F-5c6a4ce48d).

use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceInfo};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::App;

/// Höchstens so viele Verbindungen zugleich; weitere werden sofort geschlossen.
const MAX_CONNECTIONS: usize = 8;
/// Plätze vor der Anmeldung (insgesamt und je Absender-Adresse). Ist einer voll, schließt der
/// PC die älteste noch nicht angemeldete Verbindung statt die neue abzuweisen: Stille
/// Verbindungen können so das echte iPad nicht aussperren; jede lebt ohnehin höchstens
/// `SERVE_AUTH_DEADLINE` (5 s) bis zur Anmeldung (Gegenprüfung 14.12.2026, WLAN M1).
const MAX_PREAUTH: usize = 4;
const MAX_PREAUTH_PER_IP: usize = 2;

pub struct Server {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    conns: Arc<Mutex<Conns>>,
    mdns: Option<(ServiceDaemon, String)>,
    pub port: u16,
}

/// Offene Verbindungen (zum Trennen beim Beenden) und ihre Threads.
#[derive(Default)]
struct Conns {
    next: u64,
    open: Vec<Slot>,
    threads: Vec<JoinHandle<()>>,
}

/// Eine offene Verbindung: Kennung, Kopie zum Trennen, Absender, angemeldet?
struct Slot {
    id: u64,
    stream: TcpStream,
    ip: IpAddr,
    authenticated: Arc<AtomicBool>,
}

impl Conns {
    /// Älteste nicht angemeldete Verbindung (optional nur von `ip`) trennen und austragen.
    fn evict_oldest_preauth(&mut self, ip: Option<IpAddr>) {
        let pos = self.open.iter().position(|s| {
            !s.authenticated.load(Ordering::SeqCst) && ip.is_none_or(|ip| s.ip == ip)
        });
        if let Some(i) = pos {
            let slot = self.open.remove(i);
            let _ = slot.stream.shutdown(Shutdown::Both);
        }
    }

    fn preauth(&self, ip: Option<IpAddr>) -> usize {
        self.open
            .iter()
            .filter(|s| !s.authenticated.load(Ordering::SeqCst) && ip.is_none_or(|ip| s.ip == ip))
            .count()
    }
}

#[derive(Clone, Serialize)]
pub struct Synced {
    pub ok: bool,
    pub message: String,
}

/// Eine Verbindung bedienen und das Ergebnis an die Oberfläche melden.
///
/// Fehler von Verbindungen, die sich nie angemeldet haben (fremde Geräte, Portscanner, alte
/// Kopplungen, fehlgeschlagenes Hallo), gehen nur ins Protokoll (stderr), nicht in die
/// Oberfläche: Sonst könnte jedes Gerät im WLAN am PC Fehlermeldungen auslösen (Offene Punkte
/// nach der Sicherheitsprüfung 14.12.2026, A6). Fehler angemeldeter Geräte erscheinen weiter.
fn serve_one(app: &AppHandle, mut stream: TcpStream, authenticated: &AtomicBool) {
    let _ = stream.set_nodelay(true);
    let peer = stream
        .peer_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| "unbekannt".into());
    let result = {
        let state = app.state::<App>();
        let snapshot = state.paths.snapshot();
        // Sitzung nur kurz sperren, um die Datenbank zu holen
        let ffi = match state.session.lock() {
            Ok(g) => g.as_ref().map(|s| s.ffi.clone()),
            Err(_) => return,
        };
        match ffi {
            Some(f) => f
                .serve_wlan(&mut stream, Some(&snapshot), authenticated)
                .map_err(|e| (e.error.to_string(), e.authenticated)),
            None => Err(("Datenbank nicht geöffnet.".into(), false)),
        }
    };
    let payload = match result {
        Ok(r) => Synced {
            ok: true,
            message: crate::describe_apply(&r.received, r.paired.is_some()),
        },
        Err((e, true)) => Synced {
            ok: false,
            message: e,
        },
        Err((e, false)) => {
            eprintln!("WLAN-Abgleich: Verbindung von {peer} vor der Anmeldung beendet: {e}");
            return;
        }
    };
    let _ = app.emit("nokus-synced", payload);
}

impl Server {
    pub fn start(app: AppHandle, device: String) -> Result<Self, String> {
        let listener = TcpListener::bind(("0.0.0.0", 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;

        // Bonjour: ohne Rechnernamen, damit im Netz kein Name der Lehrkraft erscheint
        let mdns = (|| -> Result<(ServiceDaemon, String), String> {
            let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
            let short: String = device
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(8)
                .collect();
            let host = format!("nokus-{short}.local.");
            let props = [("id", device.as_str())];
            let info = ServiceInfo::new(
                &format!("{}.local.", nokus_core::wlan::SERVICE_TYPE),
                &format!("NoKuS-PC-{short}"),
                &host,
                "",
                port,
                &props[..],
            )
            .map_err(|e| e.to_string())?
            .enable_addr_auto();
            let name = info.get_fullname().to_string();
            daemon.register(info).map_err(|e| e.to_string())?;
            Ok((daemon, name))
        })()
        .ok();

        let stop = Arc::new(AtomicBool::new(false));
        let conns = Arc::new(Mutex::new(Conns::default()));
        let flag = stop.clone();
        let shared = conns.clone();
        // Der Annahme-Thread blockiert nie: Er nimmt nur an und übergibt
        let handle = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, addr)) => {
                        let Ok(mut c) = shared.lock() else { break };
                        c.threads.retain(|t| !t.is_finished());
                        let ip = addr.ip();
                        // Plätze vor der Anmeldung: bei Vollstand die älteste unangemeldete
                        // Verbindung schließen, nicht die neue (M1)
                        if c.preauth(Some(ip)) >= MAX_PREAUTH_PER_IP {
                            c.evict_oldest_preauth(Some(ip));
                        }
                        if c.preauth(None) >= MAX_PREAUTH {
                            c.evict_oldest_preauth(None);
                        }
                        if c.open.len() >= MAX_CONNECTIONS {
                            // zu viele angemeldete zugleich: diese gleich wieder schließen
                            continue;
                        }
                        if stream.set_nonblocking(false).is_err() {
                            continue;
                        }
                        let Ok(clone) = stream.try_clone() else {
                            continue;
                        };
                        let id = c.next;
                        c.next += 1;
                        let authenticated = Arc::new(AtomicBool::new(false));
                        c.open.push(Slot {
                            id,
                            stream: clone,
                            ip,
                            authenticated: authenticated.clone(),
                        });
                        let (app, done) = (app.clone(), shared.clone());
                        let t = std::thread::spawn(move || {
                            serve_one(&app, stream, &authenticated);
                            if let Ok(mut c) = done.lock() {
                                c.open.retain(|s| s.id != id);
                            }
                        });
                        c.threads.push(t);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(500)),
                }
            }
        });
        Ok(Self {
            stop,
            handle: Some(handle),
            conns,
            mdns,
            port,
        })
    }

    pub fn visible(&self) -> bool {
        self.mdns.is_some()
    }

    /// Beenden: keine neuen Verbindungen, offene trennen, dann auf die Threads warten. Ein
    /// getrennter Thread wartet höchstens noch auf einen laufenden Datenbankschritt.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let threads = match self.conns.lock() {
            Ok(mut c) => {
                for s in c.open.iter().map(|s| &s.stream) {
                    let _ = s.shutdown(Shutdown::Both);
                }
                std::mem::take(&mut c.threads)
            }
            Err(_) => Vec::new(),
        };
        for t in threads {
            let _ = t.join();
        }
        if let Some((daemon, name)) = self.mdns.take() {
            let _ = daemon.unregister(&name);
            let _ = daemon.shutdown();
        }
    }
}
