//! WLAN-Abgleich am PC: wartet im Hintergrund auf das iPad und ist per Bonjour
//! (`_nokus._tcp`) im Netz sichtbar. Im TXT-Eintrag steht nur die zufällige Gerätekennung.

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceInfo};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::App;

pub struct Server {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    mdns: Option<(ServiceDaemon, String)>,
    pub port: u16,
}

#[derive(Clone, Serialize)]
pub struct Synced {
    pub ok: bool,
    pub message: String,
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
        let flag = stop.clone();
        let handle = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(nokus_core::wlan::TIMEOUT));
                        let _ = stream.set_write_timeout(Some(nokus_core::wlan::TIMEOUT));
                        let result = {
                            let state = app.state::<App>();
                            let snapshot = state.paths.snapshot();
                            let ffi = match state.session.lock() {
                                Ok(g) => g.as_ref().map(|s| s.ffi.clone()),
                                Err(_) => continue,
                            };
                            match ffi {
                                Some(f) => f
                                    .with_core(|st| st.serve_stream(&mut stream, Some(&snapshot)))
                                    .map_err(|e| e.to_string())
                                    .and_then(|r| r.map_err(|e| e.to_string())),
                                None => Err("Datenbank nicht geöffnet.".into()),
                            }
                        };
                        let payload = match result {
                            Ok(r) => Synced {
                                ok: true,
                                message: crate::describe_apply(&r.received, r.paired.is_some()),
                            },
                            Err(e) => Synced {
                                ok: false,
                                message: e,
                            },
                        };
                        let _ = app.emit("nokus-synced", payload);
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
            mdns,
            port,
        })
    }

    pub fn visible(&self) -> bool {
        self.mdns.is_some()
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        if let Some((daemon, name)) = self.mdns.take() {
            let _ = daemon.unregister(&name);
            let _ = daemon.shutdown();
        }
    }
}
