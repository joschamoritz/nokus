//! NoKuS Desktop (Windows). Eigene, dauerhaft verschlüsselte Datenbank unter
//! `%LOCALAPPDATA%\NoKuS-Daten\` (Schlüssel mit Windows DPAPI geschützt), Abgleich mit dem iPad
//! über Cloud-Ordner oder WLAN (Sync.md, S6) und Bearbeiten am Schreibtisch.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod feedback;
mod keystore;
mod wlan_server;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use nokus_core::grades::{Scale, ScoreStatus};
use nokus_core::{backup, Store};
use nokus_ffi::NokusStore;
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};
use time::OffsetDateTime;
use uuid::Uuid;

use keystore::Paths;

mod lock;
mod ocr;
use wlan_server::Server;

/// Geöffnete Datenbank. Über `NokusStore` nutzt der PC dieselben Anwendungsfälle wie das iPad.
struct Session {
    ffi: Arc<NokusStore>,
    /// Gesetzt, wenn das Beispiel offen ist: sein Ordner (wird beim Beenden gelöscht).
    demo: Option<PathBuf>,
}

/// Ordner des Beispiels: im Temp-Ordner, getrennt von den echten Daten.
fn demo_dir() -> PathBuf {
    std::env::temp_dir().join("NoKuS-Beispiel")
}

/// Ist gerade das Beispiel offen?
fn in_demo(app: &State<App>) -> Result<bool, String> {
    Ok(app
        .session
        .lock()
        .map_err(err)?
        .as_ref()
        .is_some_and(|s| s.demo.is_some()))
}

/// Fehler, wenn das Beispiel offen ist (alles, was die echte Datenbank ersetzen würde).
fn refuse_in_demo(app: &State<App>, what: &str) -> Result<(), String> {
    if in_demo(app)? {
        return Err(format!(
            "Im Beispiel ist {what} gesperrt. Beende zuerst das Beispiel."
        ));
    }
    Ok(())
}

/// Zugriff auf den Kern-Speicher innerhalb eines Befehls.
struct Ctx<'a> {
    store: &'a mut Store,
}

struct App {
    session: Mutex<Option<Session>>,
    server: Mutex<Option<Server>>,
    paths: Paths,
    /// App-Sperre mit Windows Hello (S5): solange `true`, kein Zugriff auf die Datenbank
    locked: Mutex<bool>,
}

fn err(e: impl ToString) -> String {
    e.to_string()
}

/// Heute in Deutschland (nicht UTC – sonst ist es zwischen 0 und 2 Uhr noch gestern).
fn today() -> time::Date {
    nokus_core::ical::today_berlin()
}

fn id(s: &str) -> Result<Uuid, String> {
    Uuid::parse_str(s).map_err(|_| "Ungültige ID.".to_string())
}

fn date(s: &str) -> Result<time::Date, String> {
    time::Date::parse(s, time::macros::format_description!("[year]-[month]-[day]"))
        .map_err(|_| format!("Datum „{s}“ unlesbar."))
}

#[derive(Serialize)]
struct CourseRow {
    id: String,
    label: String,
    members: usize,
}

#[derive(Serialize)]
struct PairOut {
    peer: String,
    label: String,
    check_code: String,
    /// Letzter Abgleich mit diesem Gerät (UTC), falls schon einer war
    last_sync: Option<String>,
    /// Prüfcode hier bestätigt; vorher gehen keine Daten hin und her
    confirmed: bool,
}

/// Abgleich-Einstellungen des PCs (Datei neben der Datenbank).
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct SyncSettings {
    /// "off" | "folder" | "wlan"
    mode: String,
    folder: Option<String>,
    cloud_accepted: bool,
    /// Ordner mit Stundenentwürfen (Thema aus Notizen); nur gelesen
    notes_folder: Option<String>,
    /// Gewähltes Schuljahr dieses PCs; leer = immer das laufende
    school_year: Option<String>,
}

#[derive(Serialize)]
struct YearRow {
    id: String,
    label: String,
    start: String,
    end: String,
    land: String,
}

#[derive(Serialize)]
struct Overview {
    school_year: Option<String>,
    school_year_id: Option<String>,
    /// Alle Schuljahre (nach Beginn) und das laufende
    school_years: Vec<YearRow>,
    running_year_id: Option<String>,
    courses: Vec<CourseRow>,
    pairings: Vec<PairOut>,
    settings: SyncSettings,
    conflicts: usize,
    wlan_port: Option<u16>,
    wlan_visible: bool,
    /// Fächerfarben: (Fach, Index in der Palette) – abgeglichen mit dem iPad
    colors: Vec<(String, i64)>,
    /// WebUntis-Link eingetragen?
    webuntis: bool,
    /// Personen, deren Löschfrist erreicht ist (§ 9 Abs. 2 VO-DV I)
    retention_due: u32,
    /// Das erfundene Beispiel ist offen
    demo: bool,
}

/// Das geöffnete Schuljahr: die Wahl dieses PCs, sonst das laufende.
fn chosen_year(
    store: &nokus_core::Store,
    settings: &SyncSettings,
) -> Result<Option<nokus_core::setup::SchoolYear>, String> {
    let pref = settings
        .school_year
        .as_deref()
        .and_then(|p| uuid::Uuid::parse_str(p).ok());
    store.current_school_year(today(), pref).map_err(err)
}

fn open_session(paths: &Paths) -> Result<Session, String> {
    let key = keystore::data_key(&paths.key())?;
    let store = Store::open(&paths.db(), &key).map_err(err)?;
    // Einmal am Tag prüfen, wöchentlich eine Kopie (H3). Beschädigt: nicht weiterarbeiten, der
    // Startbildschirm bietet die Rettung an
    store.daily_check().map_err(err)?;
    Ok(Session {
        ffi: NokusStore::from_core(store),
        demo: None,
    })
}

fn load_settings(paths: &Paths) -> SyncSettings {
    std::fs::read(paths.settings())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(SyncSettings {
            mode: "off".into(),
            ..Default::default()
        })
}

fn with<T>(app: &State<App>, f: impl FnOnce(&mut Ctx) -> Result<T, String>) -> Result<T, String> {
    let ffi = session(app)?;
    ffi.with_core(|store| f(&mut Ctx { store })).map_err(err)?
}

/// Geöffnete Datenbank (beim ersten Zugriff öffnen).
fn session(app: &State<App>) -> Result<Arc<NokusStore>, String> {
    if *app.locked.lock().map_err(err)? {
        return Err(LOCKED.into());
    }
    let mut guard = app.session.lock().map_err(err)?;
    if guard.is_none() {
        *guard = Some(open_session(&app.paths)?);
    }
    Ok(guard.as_ref().expect("eben geöffnet").ffi.clone())
}

fn overview(app: &State<App>) -> Result<Overview, String> {
    let (wlan_port, wlan_visible) = match app.server.lock().map_err(err)?.as_ref() {
        Some(s) => (Some(s.port), s.visible()),
        None => (None, false),
    };
    let settings = load_settings(&app.paths);
    let demo = in_demo(app)?;
    with(app, |s| {
        let years = s.store.school_years().map_err(err)?;
        let running = nokus_core::setup::running_year(&years, today()).map(|y| y.id.to_string());
        let year = chosen_year(s.store, &settings)?;
        // Mitglieder zu einem Tag im geöffneten Jahr (fortgeführte Gruppen beginnen erst mit ihm)
        let day = year
            .as_ref()
            .map(|y| today().clamp(y.start, y.end))
            .unwrap_or_else(today);
        let mut courses: Vec<CourseRow> = match &year {
            Some(y) => s
                .store
                .courses(y.id)
                .map_err(err)?
                .into_iter()
                .map(|c| CourseRow {
                    id: c.id.to_string(),
                    members: s.store.members(c.id, day).map(|m| m.len()).unwrap_or(0),
                    label: c.label,
                })
                .collect(),
            None => vec![],
        };
        courses.sort_by_key(|c| sort_key(&c.label));
        Ok(Overview {
            school_years: years
                .into_iter()
                .map(|y| YearRow {
                    id: y.id.to_string(),
                    label: y.label,
                    start: y.start.to_string(),
                    end: y.end.to_string(),
                    land: y.land,
                })
                .collect(),
            running_year_id: running,
            school_year_id: year.as_ref().map(|y| y.id.to_string()),
            school_year: year.map(|y| y.label),
            courses,
            pairings: s
                .store
                .pairings()
                .map_err(err)?
                .into_iter()
                .map(|p| PairOut {
                    peer: p.peer,
                    label: p.label,
                    check_code: p.check_code,
                    last_sync: p.last_sync,
                    confirmed: p.confirmed,
                })
                .collect(),
            settings,
            conflicts: s.store.sync_conflicts().map_err(err)?.len(),
            wlan_port,
            wlan_visible,
            colors: s.store.subject_colors().map_err(err)?,
            webuntis: s
                .store
                .setting(nokus_core::settings::WEBUNTIS_LINK)
                .map_err(err)?
                .is_some(),
            retention_due: s
                .store
                .retention_overview(today())
                .map_err(err)?
                .iter()
                .filter(|g| g.due)
                .map(|g| g.persons)
                .sum(),
            demo,
        })
    })
}

/// „Beispiel ansehen“: das erfundene Schuljahr frisch zum heutigen Datum in einer eigenen
/// Datenbank (Temp-Ordner, Schlüssel nur im Speicher). Die echte Datenbank bleibt unberührt.
#[tauri::command]
fn start_demo(app: State<App>) -> Result<Overview, String> {
    if let Some(s) = app.server.lock().map_err(err)?.take() {
        s.stop();
    }
    {
        let mut guard = app.session.lock().map_err(err)?;
        guard.take(); // echte Datenbank schließen
        let dir = demo_dir();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(err)?;
        let mut key = Vec::with_capacity(32);
        key.extend_from_slice(Uuid::new_v4().as_bytes());
        key.extend_from_slice(Uuid::new_v4().as_bytes());
        let mut store = Store::open(&dir.join("beispiel.db"), &key).map_err(err)?;
        nokus_core::demo::build(&mut store, today()).map_err(err)?;
        *guard = Some(Session {
            ffi: NokusStore::from_core(store),
            demo: Some(dir),
        });
    }
    overview(&app)
}

/// „Beispiel beenden“: Beispiel wegwerfen; beim nächsten Zugriff öffnen sich die echten Daten.
#[tauri::command]
fn end_demo(app: State<App>) -> Result<Overview, String> {
    {
        let mut guard = app.session.lock().map_err(err)?;
        if let Some(Session {
            demo: Some(dir), ..
        }) = guard.take()
        {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    overview(&app)
}

/// Start: Datenbank öffnen (beim ersten Mal anlegen) und Überblick liefern.
#[tauri::command]
fn init(app: State<App>) -> Result<Overview, String> {
    overview(&app)
}

const LOCKED: &str = "NoKuS ist gesperrt. Entsperre mit Windows Hello.";

/// Stand der App-Sperre für die Oberfläche.
#[derive(Serialize)]
struct LockInfo {
    /// Windows Hello ist eingerichtet
    available: bool,
    /// Leerlaufzeit in Minuten, 0 = aus
    minutes: u32,
    locked: bool,
}

#[tauri::command]
fn lock_state(app: State<App>) -> Result<LockInfo, String> {
    Ok(LockInfo {
        available: lock::available(),
        minutes: lock::load(&app.paths.lock()).minutes,
        locked: *app.locked.lock().map_err(err)?,
    })
}

/// Sperren (Leerlauf erreicht). Ohne Windows Hello oder bei „aus“ bleibt es offen.
#[tauri::command]
fn lock_now(app: State<App>) -> Result<bool, String> {
    let on = lock::load(&app.paths.lock()).minutes > 0 && lock::available();
    if on {
        *app.locked.lock().map_err(err)? = true;
    }
    Ok(on)
}

/// Mit Windows Hello entsperren. Läuft nicht im Hauptthread (async), weil die Abfrage blockiert.
#[tauri::command]
async fn unlock(app: State<'_, App>, window: tauri::WebviewWindow) -> Result<bool, String> {
    if !*app.locked.lock().map_err(err)? {
        return Ok(true);
    }
    let hwnd = window.hwnd().map_err(err)?.0 as isize;
    let ok = tauri::async_runtime::spawn_blocking(move || lock::verify(hwnd, "NoKuS entsperren"))
        .await
        .map_err(err)??;
    if ok {
        *app.locked.lock().map_err(err)? = false;
    }
    Ok(ok)
}

/// Leerlaufzeit setzen (0 = aus). Gilt nur für diesen PC.
#[tauri::command]
fn set_lock_minutes(app: State<App>, minutes: u32) -> Result<(), String> {
    session(&app)?; // nur entsperrt änderbar
    lock::save(&app.paths.lock(), lock::LockPrefs { minutes })
}

/// Sicherung vom iPad übernehmen: ersetzt den Stand auf diesem PC.
#[tauri::command]
fn import_backup(
    app: State<App>,
    handle: tauri::AppHandle,
    path: String,
    password: String,
) -> Result<Overview, String> {
    refuse_in_demo(&app, "das Übernehmen einer Sicherung")?;
    // WLAN-Abgleich anhalten, solange die Datenbank ersetzt wird (L4); danach mit der neuen
    // Gerätekennung wieder starten
    let was_running = stop_wlan(&app)?;
    let res = import_backup_inner(&app, &path, &password);
    restart_wlan(&app, handle, was_running);
    res?;
    overview(&app)
}

/// WLAN-Abgleich beenden (vor dem Ersetzen der Datenbank). Ergebnis: lief er?
fn stop_wlan(app: &State<App>) -> Result<bool, String> {
    Ok(match app.server.lock().map_err(err)?.take() {
        Some(s) => {
            s.stop();
            true
        }
        None => false,
    })
}

/// WLAN-Abgleich wieder starten, wenn er vorher lief und weiter eingestellt ist.
fn restart_wlan(app: &State<App>, handle: tauri::AppHandle, was_running: bool) {
    if !was_running || load_settings(&app.paths).mode != "wlan" {
        return;
    }
    let device = match with(app, |s| s.store.device_id().map_err(err)) {
        Ok(d) => d,
        Err(_) => return,
    };
    if let Ok(mut server) = app.server.lock() {
        if server.is_none() {
            *server = Server::start(handle, device).ok();
        }
    }
}

fn import_backup_inner(app: &App, path: &str, password: &str) -> Result<(), String> {
    {
        let mut guard = app.session.lock().map_err(err)?;
        guard.take(); // Datenbank schließen
                      // Schlüssel nicht lesbar (Windows-Passwort zurückgesetzt, Profil umgezogen): Die alte
                      // Datenbank ist dann ohnehin unlesbar – zur Seite legen, die Sicherung bekommt einen
                      // neuen Schlüssel
        let key = match keystore::data_key(&app.paths.key()) {
            Ok(k) => k,
            Err(_) => {
                keystore::set_aside(&app.paths, true)?;
                keystore::data_key(&app.paths.key())?
            }
        };
        let res = backup::restore_backup(
            PathBuf::from(path).as_path(),
            password,
            &app.paths.db(),
            &key,
        )
        .map_err(err);
        match open_session(&app.paths) {
            Ok(s) => *guard = Some(s),
            Err(e) => {
                res?;
                return Err(e);
            }
        }
        res
    }
}

/// Startfehler: Datenbank (und einen unlesbaren Schlüssel) zur Seite legen und leer beginnen.
/// Gelöscht wird nichts.
#[tauri::command]
fn start_fresh(app: State<App>, handle: tauri::AppHandle) -> Result<Overview, String> {
    refuse_in_demo(&app, "das Neubeginnen")?;
    // WLAN-Abgleich anhalten, solange die Datenbank wechselt (L4)
    let was_running = stop_wlan(&app)?;
    let res = (|| -> Result<(), String> {
        let mut guard = app.session.lock().map_err(err)?;
        guard.take();
        let key_broken = keystore::data_key(&app.paths.key()).is_err();
        keystore::set_aside(&app.paths, key_broken)?;
        *guard = Some(open_session(&app.paths)?);
        Ok(())
    })();
    restart_wlan(&app, handle, was_running);
    res?;
    overview(&app)
}

/// Zeitpunkt (Unixzeit) der jüngsten automatischen Wochenkopie, für den Startbildschirm.
#[tauri::command]
fn auto_copy_info(app: State<App>) -> Option<u64> {
    nokus_core::integrity::latest_copy(&app.paths.db())
}

/// Startfehler: die jüngste lesbare Wochenkopie übernehmen (H3). Der bisherige Stand wird zur
/// Seite gelegt; danach neu koppeln wie nach einer Sicherung.
#[tauri::command]
fn restore_auto_copy(app: State<App>, handle: tauri::AppHandle) -> Result<Overview, String> {
    refuse_in_demo(&app, "das Zurückholen")?;
    let was_running = stop_wlan(&app)?;
    let res = (|| -> Result<(), String> {
        let mut guard = app.session.lock().map_err(err)?;
        guard.take(); // Datenbank schließen
        let key = keystore::data_key(&app.paths.key())?;
        nokus_core::integrity::restore_latest_copy(&app.paths.db(), &key).map_err(err)?;
        *guard = Some(open_session(&app.paths)?);
        Ok(())
    })();
    restart_wlan(&app, handle, was_running);
    res?;
    overview(&app)
}

/// „Alles löschen“ wie am iPad (B29, zweite Runde): Datenbank, Schlüssel, Stand vor dem
/// Abgleich, Einstellungen und zur Seite gelegte Datenbanken entfernen, danach leer neu
/// beginnen. Auch der Weg zu „Daten vom anderen Gerät übernehmen“: danach neu koppeln.
/// Bestätigung mit dem Wort „LÖSCHEN“.
#[tauri::command]
fn reset_all(app: State<App>, word: String) -> Result<Overview, String> {
    refuse_in_demo(&app, "das Löschen")?;
    if word.trim().to_uppercase() != "LÖSCHEN" {
        return Err("Zur Bestätigung LÖSCHEN eintippen.".into());
    }
    if let Some(s) = app.server.lock().map_err(err)?.take() {
        s.stop();
    }
    {
        let mut guard = app.session.lock().map_err(err)?;
        guard.take(); // Datenbank schließen
        let p = &app.paths;
        let files = [
            p.db(),
            p.dir.join("nokus.db-wal"),
            p.dir.join("nokus.db-shm"),
            p.key(),
            p.snapshot(),
            p.settings(),
        ];
        for f in files {
            if f.exists() {
                std::fs::remove_file(&f).map_err(|e| format!("Löschen fehlgeschlagen: {e}"))?;
            }
        }
        keystore::purge_set_aside(p, 0);
        *guard = Some(open_session(p)?);
    }
    overview(&app)
}

/// Natürliche Reihenfolge wie am iPad: 5 … 10, EF, Q1, Q2.
fn sort_key(label: &str) -> (u8, u32, String) {
    let first = label.split_whitespace().next().unwrap_or("").to_uppercase();
    match first.as_str() {
        "EF" => (1, 0, label.into()),
        "Q1" => (2, 0, label.into()),
        "Q2" => (3, 0, label.into()),
        _ => {
            let digits: String = first.chars().take_while(|c| c.is_ascii_digit()).collect();
            match digits.parse() {
                Ok(n) => (0, n, label.into()),
                Err(_) => (4, 0, label.into()),
            }
        }
    }
}

// ------------------------------------------------------------ Abgleich

pub(crate) fn describe_apply(r: &nokus_core::replica::ApplyReport, paired: bool) -> String {
    let mut parts = Vec::new();
    if paired {
        parts.push("Gerät gekoppelt – Prüfcode vergleichen und bestätigen".to_string());
    }
    let n = r.rows + r.deletes;
    parts.push(if n == 0 {
        "nichts Neues vom iPad".into()
    } else {
        format!("{n} Änderungen vom iPad übernommen")
    });
    if r.conflicts > 0 {
        parts.push(format!("{} bitte entscheiden", r.conflicts));
    }
    if r.notices > 0 {
        parts.push(format!("{} Hinweise", r.notices));
    }
    if r.newer_peer {
        parts.push(nokus_core::replica::NEWER_PEER_HINT.to_string());
    }
    parts.join(" · ")
}

#[derive(Serialize)]
struct PairingStart {
    code: String,
    svg: String,
}

/// Kopplung beginnen: QR-Code (SVG) und Code als Text.
#[tauri::command]
fn start_pairing(app: State<App>) -> Result<PairingStart, String> {
    // Der PC nennt sich im QR-Code „PC“; iPad und iPhone schicken ihren Namen mit dem Hallo.
    let code = with(&app, |s| {
        s.store.set_device_name("PC").map_err(err)?;
        s.store.start_pairing("iPad/iPhone").map_err(err)
    })?;
    let svg = qrcode::QrCode::new(code.as_bytes())
        .map_err(err)?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(260, 260)
        .quiet_zone(true)
        .build();
    Ok(PairingStart { code, svg })
}

#[tauri::command]
fn cancel_pairing(app: State<App>) -> Result<(), String> {
    with(&app, |s| s.store.cancel_pairing().map_err(err))
}

/// Prüfcode stimmt auf beiden Geräten: Kopplung hier bestätigen (erst dann wird abgeglichen).
#[tauri::command]
fn confirm_pairing(app: State<App>, peer: String, check_code: String) -> Result<Overview, String> {
    with(&app, |s| {
        s.store
            .confirm_pairing(&peer, &check_code)
            .map(|_| ())
            .map_err(err)
    })?;
    overview(&app)
}

#[tauri::command]
fn unpair(app: State<App>, peer: String) -> Result<Overview, String> {
    with(&app, |s| s.store.unpair(&peer).map_err(err))?;
    overview(&app)
}

/// Schuljahr auf diesem PC öffnen; `None` (oder das laufende) = immer das laufende.
#[tauri::command]
fn select_school_year(app: State<App>, id: Option<String>) -> Result<Overview, String> {
    let running = with(&app, |s| {
        let years = s.store.school_years().map_err(err)?;
        Ok(nokus_core::setup::running_year(&years, today()).map(|y| y.id.to_string()))
    })?;
    let mut settings = load_settings(&app.paths);
    settings.school_year = id.filter(|i| Some(i) != running.as_ref());
    let bytes = serde_json::to_vec_pretty(&settings).map_err(err)?;
    std::fs::write(app.paths.settings(), bytes).map_err(err)?;
    overview(&app)
}

#[tauri::command]
fn set_sync_settings(app: State<App>, settings: SyncSettings) -> Result<Overview, String> {
    let bytes = serde_json::to_vec_pretty(&settings).map_err(err)?;
    std::fs::write(app.paths.settings(), bytes).map_err(err)?;
    if settings.mode != "wlan" {
        if let Some(s) = app.server.lock().map_err(err)?.take() {
            s.stop();
        }
    }
    overview(&app)
}

/// Billiger Stand für den Abgleich-Takt der Oberfläche: lokale Änderungsnummer und
/// Fingerabdruck der Dateien an diesen PC im Ordner. Nur wenn sich einer ändert, wird abgeglichen.
#[tauri::command]
fn sync_stamp(app: State<App>) -> Result<serde_json::Value, String> {
    let settings = load_settings(&app.paths);
    let dir = settings.folder.map(PathBuf::from);
    let st = with(&app, |s| s.store.sync_stamp(dir.as_deref()).map_err(err))?;
    Ok(serde_json::json!({ "local": st.local, "folder": st.folder }))
}

/// Abgleich über den eingestellten Ordner (auch für die Hallo-Nachricht beim Koppeln).
#[tauri::command]
fn sync_folder(app: State<App>) -> Result<String, String> {
    let settings = load_settings(&app.paths);
    let dir = settings
        .folder
        .ok_or("Bitte zuerst den Abgleichordner wählen.")?;
    let snapshot = app.paths.snapshot();
    let rep = with(&app, |s| {
        s.store
            .sync_folder(&PathBuf::from(&dir), Some(&snapshot))
            .map_err(err)
    })?;
    let mut total = nokus_core::replica::ApplyReport::default();
    for (_, r) in &rep.received {
        total.rows += r.rows;
        total.deletes += r.deletes;
        total.conflicts += r.conflicts;
        total.notices += r.notices;
        total.newer_peer |= r.newer_peer;
    }
    let mut msg = describe_apply(&total, rep.paired.is_some());
    for e in rep.errors {
        msg.push_str(" · ");
        msg.push_str(&e);
    }
    if !rep.pending_downloads.is_empty() {
        msg.push_str(" · Cloud-Dienst lädt noch");
    }
    Ok(msg)
}

/// WLAN-Abgleich ein-/ausschalten (PC wartet im Hintergrund auf das iPad).
#[tauri::command]
fn wlan(app: State<App>, handle: tauri::AppHandle, on: bool) -> Result<Overview, String> {
    {
        let mut server = app.server.lock().map_err(err)?;
        if let Some(s) = server.take() {
            s.stop();
        }
        if on {
            refuse_in_demo(&app, "der Abgleich")?;
            let device = with(&app, |s| s.store.device_id().map_err(err))?;
            *server = Some(Server::start(handle, device)?);
        }
    }
    overview(&app)
}

#[derive(Serialize)]
struct ConflictOut {
    id: i64,
    needs_decision: bool,
    subject: String,
    text: String,
    local_value: String,
    remote_value: String,
}

#[tauri::command]
fn conflicts(app: State<App>) -> Result<Vec<ConflictOut>, String> {
    with(&app, |s| {
        Ok(s.store
            .sync_conflicts()
            .map_err(err)?
            .into_iter()
            .map(|c| {
                let d = s.store.describe_conflict(&c);
                ConflictOut {
                    id: c.id,
                    needs_decision: c.kind == nokus_core::replica::ConflictKind::Grade,
                    subject: d.subject,
                    text: d.text,
                    local_value: d.local_value,
                    remote_value: d.remote_value,
                }
            })
            .collect())
    })
}

#[tauri::command]
fn resolve_conflict(app: State<App>, id: i64, keep_local: bool) -> Result<(), String> {
    with(&app, |s| {
        s.store.resolve_conflict(id, keep_local).map_err(err)
    })
}

#[tauri::command]
fn dismiss_conflict(app: State<App>, id: i64) -> Result<(), String> {
    with(&app, |s| s.store.dismiss_conflict(id).map_err(err))
}

/// Stand vor dem letzten Abgleich zurückholen; schaltet den Abgleich aus.
#[tauri::command]
fn restore_snapshot(app: State<App>) -> Result<Overview, String> {
    refuse_in_demo(&app, "das Zurückholen")?;
    let snap = app.paths.snapshot();
    if !snap.exists() {
        return Err("Es gibt noch keinen Stand vor einem Abgleich.".into());
    }
    if let Some(s) = app.server.lock().map_err(err)?.take() {
        s.stop();
    }
    {
        let mut guard = app.session.lock().map_err(err)?;
        guard.take();
        let key = keystore::data_key(&app.paths.key())?;
        let res = nokus_core::folder::restore_snapshot(&app.paths.db(), &snap, &key).map_err(err);
        *guard = Some(open_session(&app.paths)?);
        res?;
    }
    let mut settings = load_settings(&app.paths);
    settings.mode = "off".into();
    std::fs::write(
        app.paths.settings(),
        serde_json::to_vec_pretty(&settings).map_err(err)?,
    )
    .map_err(err)?;
    overview(&app)
}

// ------------------------------------------------------------ Bearbeiten (Notenbuch, Jahresnote)

fn scale_of(s: &str) -> Result<Scale, String> {
    match s {
        "GradesTendency" => Ok(Scale::GradesTendency),
        "Grades" => Ok(Scale::Grades),
        "Points" => Ok(Scale::Points),
        "Percent" => Ok(Scale::Percent),
        _ => Err("Unbekannte Skala.".into()),
    }
}

#[tauri::command]
fn set_score(
    app: State<App>,
    assessment: String,
    person: String,
    raw: String,
    status: ScoreStatus,
) -> Result<(), String> {
    with(&app, |s| {
        s.store
            .set_score(id(&assessment)?, id(&person)?, raw.trim(), status)
            .map_err(err)
    })
}

#[tauri::command]
fn set_grade(
    app: State<App>,
    course: String,
    half: u8,
    person: String,
    value: Option<String>,
) -> Result<(), String> {
    with(&app, |s| {
        s.store
            .set_grade(
                id(&course)?,
                half,
                id(&person)?,
                value.as_deref().map(str::trim).filter(|v| !v.is_empty()),
            )
            .map_err(err)
    })
}

#[tauri::command]
fn set_part_grade(
    app: State<App>,
    course: String,
    half: u8,
    part: String,
    person: String,
    value: Option<String>,
) -> Result<(), String> {
    with(&app, |s| {
        s.store
            .set_part_grade(
                id(&course)?,
                half,
                &part,
                id(&person)?,
                value.as_deref().map(str::trim).filter(|v| !v.is_empty()),
            )
            .map_err(err)
    })
}

#[tauri::command]
fn set_year_grade(
    app: State<App>,
    course: String,
    person: String,
    value: Option<String>,
) -> Result<(), String> {
    with(&app, |s| {
        s.store
            .set_year_grade(
                id(&course)?,
                id(&person)?,
                value.as_deref().map(str::trim).filter(|v| !v.is_empty()),
            )
            .map_err(err)
    })
}

#[tauri::command]
fn add_assessment(
    app: State<App>,
    node: String,
    label: String,
    on: String,
    scale: String,
) -> Result<String, String> {
    with(&app, |s| {
        Ok(s.store
            .add_assessment(id(&node)?, label.trim(), date(&on)?, scale_of(&scale)?)
            .map_err(err)?
            .to_string())
    })
}

#[tauri::command]
fn update_assessment(
    app: State<App>,
    assessment: String,
    label: String,
    on: String,
    counts: bool,
) -> Result<(), String> {
    with(&app, |s| {
        s.store
            .update_assessment(id(&assessment)?, label.trim(), date(&on)?, counts)
            .map_err(err)
    })
}

#[tauri::command]
fn delete_assessment(app: State<App>, assessment: String) -> Result<(), String> {
    with(&app, |s| {
        s.store.delete_assessment(id(&assessment)?).map_err(err)
    })
}

// ------------------------------------------------------------ Anwendungsfälle wie am iPad

/// Ruft einen Anwendungsfall von `NokusStore` mit benannten Argumenten auf (Name wie in Rust,
/// Argumente als JSON-Objekt mit denselben Feldnamen). So nutzt der PC genau die Logik der
/// iPad-App, ohne sie zu doppeln.
macro_rules! dispatch {
    ($store:expr, $name:expr, $args:expr; $( $m:ident ( $( $a:ident : $t:ty ),* ) ),* $(,)?) => {
        match $name {
            $( stringify!($m) => {
                #[derive(serde::Deserialize)]
                struct A { $( $a: $t ),* }
                let A { $( $a ),* } = serde_json::from_value::<A>($args)
                    .map_err(|e| format!("Aufruf {}: {e}", stringify!($m)))?;
                let r = $store.$m($( $a ),*).map_err(err)?;
                serde_json::to_value(r).map_err(err)
            } )*
            other => Err(format!("Unbekannter Aufruf „{other}“")),
        }
    };
}

#[tauri::command]
fn call(
    app: State<App>,
    name: String,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let store = session(&app)?;
    call_on(&store, &name, args)
}

fn call_on(
    store: &NokusStore,
    name: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    use nokus_ffi::{NameProposal, SeatLayoutInfo, SlotAssignment};
    match name {
        "preview_timetable" => {
            #[derive(Deserialize)]
            struct A {
                ics_text: String,
                valid_from: String,
                year_start: String,
                #[serde(default)]
                weeks: Vec<String>,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            let bell = store.bell_schedule().map_err(err)?;
            return serde_json::to_value(
                nokus_ffi::preview_timetable(a.ics_text, a.valid_from, a.year_start, a.weeks, bell)
                    .map_err(err)?,
            )
            .map_err(err);
        }
        "timetable_weeks" => {
            #[derive(Deserialize)]
            struct A {
                ics_text: String,
                valid_from: String,
                year_start: String,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            return serde_json::to_value(
                nokus_ffi::timetable_weeks(a.ics_text, a.valid_from, a.year_start).map_err(err)?,
            )
            .map_err(err);
        }
        "preview_timetable_screenshot" => {
            #[derive(Deserialize)]
            struct A {
                boxes: Vec<nokus_ffi::TextBoxInput>,
                known_labels: Vec<String>,
                valid_from: String,
                fill_down: bool,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            let bell = store.bell_schedule().map_err(err)?;
            return serde_json::to_value(
                nokus_ffi::preview_timetable_screenshot(
                    a.boxes,
                    a.known_labels,
                    a.valid_from,
                    a.fill_down,
                    bell,
                )
                .map_err(err)?,
            )
            .map_err(err);
        }
        "bell_periods" => {
            #[derive(Deserialize)]
            struct A {
                start: String,
                end: String,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            let bell = store.bell_schedule().map_err(err)?;
            return serde_json::to_value(
                nokus_ffi::bell_periods(bell, a.start, a.end).map_err(err)?,
            )
            .map_err(err);
        }
        "free_cells" => {
            #[derive(Deserialize)]
            struct A {
                double: bool,
                taken: Vec<SlotAssignment>,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            let bell = store.bell_schedule().map_err(err)?;
            return serde_json::to_value(
                nokus_ffi::free_cells(bell, a.double, a.taken).map_err(err)?,
            )
            .map_err(err);
        }
        "preview_noten42" => {
            #[derive(Deserialize)]
            struct A {
                data: Vec<u8>,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            return serde_json::to_value(nokus_ffi::preview_noten42(a.data).map_err(err)?)
                .map_err(err);
        }
        "legal_basis" => {
            // Optional `land` (Kürzel des Schuljahres); ohne Angabe NRW wie bisher
            #[derive(Deserialize)]
            struct A {
                land: Option<String>,
            }
            let a: A = serde_json::from_value(args).unwrap_or(A { land: None });
            return match a.land {
                Some(l) => serde_json::to_value(nokus_ffi::legal_basis_for(l)).map_err(err),
                None => serde_json::to_value(nokus_ffi::legal_basis()).map_err(err),
            };
        }
        "retention_rule" => {
            #[derive(Deserialize)]
            struct A {
                land: Option<String>,
            }
            let a: A = serde_json::from_value(args).unwrap_or(A { land: None });
            return serde_json::to_value(nokus_ffi::retention_rule(
                a.land.unwrap_or_else(|| "NRW".into()),
            ))
            .map_err(err);
        }
        "preview_names" => {
            #[derive(Deserialize)]
            struct A {
                text: String,
                last_name_first: bool,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            return serde_json::to_value(nokus_ffi::preview_names(a.text, a.last_name_first))
                .map_err(err);
        }
        "curve_values" => {
            #[derive(Deserialize)]
            struct A {
                kind: String,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            return serde_json::to_value(nokus_ffi::curve_values(a.kind)).map_err(err);
        }
        "grading_key_steps" => {
            #[derive(Deserialize)]
            struct A {
                text: String,
            }
            let a: A = serde_json::from_value(args).map_err(err)?;
            return serde_json::to_value(nokus_ffi::grading_key_steps(a.text)).map_err(err);
        }
        _ => {}
    }
    dispatch!(store, name, args;
        school_years(),
        next_school_year_suggestion(school_year_id: String),
        first_school_year_suggestion(land: String, today: String),
        school_year_options(land: String, today: String),
        start_membership(course_id: String, person_id: String, first_day: String),
        rename_course(course_id: String, label: String),
        rename_effects(course_id: String, label: String),
        period_hints(school_year_id: String),
        land_change_effects(school_year_id: String, land: String),
        course_entry_count(course_id: String),
        delete_course(course_id: String),
        add_lesson(course_id: String, day: String, start: String, end: String, periods: Vec<u32>, room: String, note: Option<String>),
        move_lesson(lesson_id: String, day: String, start: String, end: String),
        delete_lesson(lesson_id: String),
        last_backup(),
        set_grade_flag(course_id: String, half: u8, person_id: String, kind: String, on: bool),
        klausur_slots(course_id: String, half: u8),
        set_assessment_n42(assessment_id: String, slot: u8),
        set_retention_hold(person_id: String, until: Option<String>, reason: String, today: String),
        retention_holds(today: String),
        create_school_year(label: String, start: String, end: String, second_half_start: String, land: String),
        update_school_year(school_year_id: String, label: String, start: String, end: String, second_half_start: String),
        second_half_start(school_year_id: String),
        load_official_calendar(school_year_id: String),
        import_holidays(school_year_id: String, ics_text: String),
        movable_day_suggestions(school_year_id: String),
        calendar_entries(school_year_id: String),
        remove_calendar_entry(school_year_id: String, entry_id: String),
        add_free_day(school_year_id: String, day: String, label: String, pedagogical: bool),
        add_holiday_range(school_year_id: String, start: String, end: String, label: String, public_holiday: bool),
        timetables(school_year_id: String),
        bell_schedule(),
        set_bell_schedule(periods: Vec<nokus_ffi::BellPeriodInfo>),
        apply_timetable(school_year_id: String, valid_from: String, assignments: Vec<SlotAssignment>),
        courses(school_year_id: String),
        members(course_id: String, on: String),
        add_members(course_id: String, names: Vec<NameProposal>, valid_from: String),
        memberships(course_id: String),
        add_person(course_id: String, last_name: String, first_name: String, valid_from: String),
        end_membership(course_id: String, person_id: String, last_day: Option<String>),
        rejoin_membership(course_id: String, person_id: String, first_day: String),
        transfer_members(from_course_id: String, to_course_id: String, person_ids: Vec<String>, first_day: String),
        delete_pause(course_id: String, person_id: String, start: String),
        person_entry_count(course_id: String, person_id: String),
        delete_person(course_id: String, person_id: String),
        rename_person(person_id: String, last_name: String, first_name: String),
        lessons_on(day: String),
        roster(lesson_id: String),
        absent_earlier_today(lesson_id: String),
        cycle_attendance(lesson_id: String, person_id: String, late_minutes: u32),
        set_late_minutes(lesson_id: String, person_id: String, minutes: u32),
        set_impression(lesson_id: String, person_id: String, value: Option<String>, comment: Option<String>),
        toggle_mark(lesson_id: String, person_id: String, kind: String),
        undo(token: String),
        set_lesson_status(lesson_id: String, status: String, note: Option<String>),
        seat_layout(course_id: String),
        set_seat_layout(course_id: String, layout: SeatLayoutInfo),
        move_seat(course_id: String, person_id: String, col: u32, row: u32, on: String),
        absence_entries(course_id: String, person_id: String, start: String, end: String),
        set_excused(lesson_id: String, person_id: String, excused: String),
        deadlines(school_year_id: String, today: String),
        record_warning(course_id: String, person_id: String, half: u8, kind: String, done_on: String),
        remove_warning(course_id: String, person_id: String, half: u8, kind: String),
        periods(course_id: String),
        school_periods(school_year_id: String),
        set_periods(school_year_id: String, course_id: Option<String>, half1_start: String, half1_end: String,
                    half2_start: String, half2_end: String, q1_end: Option<String>, q3_end: Option<String>),
        clear_course_periods(course_id: String),
        add_course_event(school_year_id: String, course_ids: Vec<String>, start: String, end: String, label: String),
        gradebook(course_id: String, half: u8, part: u8, today: String),
        set_node_weight(node_id: String, weight: f64),
        set_node_method(node_id: String, method: String),
        set_curve(course_id: String, half: u8, kind: String, dampen_outliers: bool, develop: bool, min_count: u32),
        weights_hint(course_id: String, half: u8),
        apply_template(course_id: String, half: u8, template: String),
        set_whole_grades(course_id: String, half: u8, whole: bool),
        set_year_share(course_id: String, share: f64, today: String),
        course_lessons(course_id: String, start: String, end: String),
        course_seats(course_id: String, on: String),
        subject_colors(),
        set_subject_color(subject: String, palette: Option<i64>),
        setting(key: String),
        set_setting(key: String, value: Option<String>),
        grading_key(land: String),
        course_grading_key(course_id: String),
        set_grading_key(text: Option<String>),
        retention_months(),
        set_retention_months(months: Option<u32>),
        dismiss_deviation(key: String),
        self_documentation(device: String, sync_mode: String, cloud_service: String, cloud_kit: Option<bool>, lock_minutes: Option<u32>, hello_minutes: Option<u32>, today: String),
        assessment_stats(assessment_id: String),
        retention_overview(today: String),
        deletion_log(),
        set_lesson_room(lesson_id: String, room: String),
        import_noten42(course_id: String, data: Vec<u8>, take_gender: bool, valid_from: String),
        noten42_export(course_id: String, half: u8, data: Vec<u8>, file_course: String),
        apply_plan_topics(school_year_id: String, notes: Vec<nokus_ffi::PlanNoteInput>),
        set_obsidian_name(course_id: String, name: String),
        obsidian_name(course_id: String),
        closing_overview(school_year_id: String, today: String),
        closing_check(course_id: String, half: u8, today: String),
        closing_for(school_year_id: String, half: u8, part: u8, today: String),
        set_closing_seen(course_id: String, half: u8, person_id: String, kind: String, seen: bool, today: String),
        grade_close_entry(school_year_id: String, course_id: Option<String>, half: u8),
        set_grade_close(school_year_id: String, course_id: Option<String>, half: u8, date_value: Option<String>),
        mark_noten42_filled(course_id: String, half: u8),
        open_overview(school_year_id: String, today: String),
        set_nothing_to_record(lesson_id: String, on: bool, today: String),
        set_no_topic(lesson_id: String, on: bool, today: String),
        set_topic(lesson_id: String, topic: String),
        course_book_on(),
        set_course_book_on(on: bool),
        person_profile(course_id: String, person_id: String, half: u8, today: String),
        save_person_note(note_id: Option<String>, course_id: String, person_id: String, day: String, text: String),
        delete_person_note(note_id: String),
        laender(),
        set_school_year_land(school_year_id: String, land: String),
        pseudonyms_on(),
        set_pseudonyms_on(on: bool),
        course_codes(course_id: String, today: String),
        assign_codes(course_id: String, today: String),
        set_code_prefix(course_id: String, prefix: String),
        preview_code_import(course_id: String, text: String, today: String),
        apply_code_import(course_id: String, text: String, today: String),
        continuation_candidates(school_year_id: String),
        continue_course(course_id: String, school_year_id: String, label: String, valid_from: String),
        set_note_follow_up(note_id: String, day: Option<String>),
        trash_list(),
        restore_trash(trash_id: String),
        delete_trash(trash_id: String),
        empty_trash(),
        snippets(),
        set_snippets(list: Vec<String>, reset: bool),
        check_board(course_id: String, today: String),
        add_checklist(course_id: String, label: String, due: Option<String>),
        update_checklist(checklist_id: String, label: String, due: Option<String>),
        delete_checklist(checklist_id: String),
        set_check(checklist_id: String, person_id: String, on: bool, today: String),
        check_all(checklist_id: String, today: String),
        set_assessment_color(assessment_id: String, color: Option<i64>),
        set_node_color(node_id: String, color: Option<i64>),
    )
}

// ------------------------------------------------------------ Lesen

#[tauri::command]
fn gradebook(
    app: State<App>,
    course: String,
    half: u8,
    part: u8,
) -> Result<nokus_core::gradebook::GradeBook, String> {
    with(&app, |s| {
        s.store
            .gradebook(id(&course)?, half, part, today())
            .map_err(err)
    })
}

#[derive(Serialize)]
struct MatrixOut {
    start: time::Date,
    end: time::Date,
    matrix: nokus_core::classroom::LessonMatrix,
}

#[tauri::command]
fn lesson_matrix(app: State<App>, course: String, half: u8) -> Result<MatrixOut, String> {
    with(&app, |s| {
        let c = id(&course)?;
        let (start, end) = s
            .store
            .periods_for(c)
            .map_err(err)?
            .range(half, 0)
            .ok_or("Halbjahr unbekannt.")?;
        Ok(MatrixOut {
            start,
            end,
            matrix: s.store.lesson_matrix(c, start, end).map_err(err)?,
        })
    })
}

#[derive(Serialize)]
struct AbsenceRow {
    person: String,
    last_name: String,
    first_name: String,
    totals: nokus_core::absences::AbsenceTotals,
}

#[tauri::command]
fn absences(app: State<App>, course: String, half: u8) -> Result<Vec<AbsenceRow>, String> {
    with(&app, |s| {
        let c = id(&course)?;
        let (start, end) = s
            .store
            .periods_for(c)
            .map_err(err)?
            .range(half, 0)
            .ok_or("Halbjahr unbekannt.")?;
        let mut totals = s.store.absence_totals(c, start, end).map_err(err)?;
        // Alle, die im Halbjahr Mitglied waren (Abgänger brauchen ihre Fehlstunden fürs Zeugnis)
        Ok(s.store
            .members_between(c, start, end)
            .map_err(err)?
            .into_iter()
            .map(|m| AbsenceRow {
                person: m.person_id.to_string(),
                last_name: m.last_name,
                first_name: m.first_name,
                totals: totals.remove(&m.person_id).unwrap_or_default(),
            })
            .collect())
    })
}

#[tauri::command]
fn deadlines(app: State<App>) -> Result<Vec<nokus_core::deadlines::DeadlineItem>, String> {
    let settings = load_settings(&app.paths);
    with(&app, |s| {
        let y = chosen_year(s.store, &settings)?
            .ok_or("Noch kein Schuljahr.")?
            .id;
        s.store.deadlines(y, today()).map_err(err)
    })
}

#[tauri::command]
fn year_overview(
    app: State<App>,
    course: String,
) -> Result<nokus_core::yearly::YearOverview, String> {
    with(&app, |s| {
        s.store.year_overview(id(&course)?, today()).map_err(err)
    })
}

#[tauri::command]
fn person_report(
    app: State<App>,
    course: String,
    person: String,
) -> Result<nokus_core::report::PersonReport, String> {
    with(&app, |s| {
        s.store
            .person_report(id(&course)?, id(&person)?)
            .map_err(err)
    })
}

/// Gesetzte Teilnoten (SoMi je Quartal/Halbjahr) eines Halbjahres: (Person, Teil, Wert).
#[tauri::command]
fn part_grades(
    app: State<App>,
    course: String,
    half: u8,
) -> Result<Vec<(String, String, String)>, String> {
    with(&app, |s| {
        Ok(s.store
            .part_grades(id(&course)?, half)
            .map_err(err)?
            .into_iter()
            .map(|((p, part), v)| (p.to_string(), part, v))
            .collect())
    })
}

#[derive(Serialize)]
struct WebUntisOut {
    deviations: Vec<nokus_ffi::DeviationInfo>,
    fetched_at: String,
}

/// Fehlertext ohne Adresse: Der WebUntis-Link enthält den persönlichen Zugangsschlüssel, und
/// ureq nennt in seiner Meldung die ganze Adresse (Sicherheitsprüfung 14.12.2026). Nur
/// Statuscode bzw. Fehlerart.
fn webuntis_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => {
            format!("WebUntis nicht erreichbar: Der Server antwortet mit Status {code}.")
        }
        ureq::Error::Transport(t) => format!("WebUntis nicht erreichbar: {}.", t.kind()),
    }
}

/// WebUntis-Kalender abrufen (Link aus den abgeglichenen Einstellungen) und mit den
/// gespeicherten Stunden vergleichen – wie am iPad. Nichts wird ohne Bestätigung geändert.
#[tauri::command]
async fn fetch_webuntis(app: State<'_, App>) -> Result<WebUntisOut, String> {
    let store = session(&app)?;
    let link = store
        .with_core(|s| s.setting(nokus_core::settings::WEBUNTIS_LINK))
        .map_err(err)?
        .map_err(err)?
        .ok_or("Kein WebUntis-Link eingetragen (Einstellungen → WebUntis).")?;
    let text = load_calendar(link).await?;
    let today = today();
    let deviations = store
        .check_webuntis(
            text,
            format!(
                "{:04}-{:02}-{:02}",
                today.year(),
                u8::from(today.month()),
                today.day()
            ),
        )
        .map_err(err)?;
    let now = OffsetDateTime::now_utc()
        .to_offset(time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC));
    Ok(WebUntisOut {
        deviations,
        fetched_at: format!("{:02}:{:02}", now.hour(), now.minute()),
    })
}

/// Kalender zum Einlesen des Stundenplans laden (Link, den die Lehrkraft eingibt). Gespeichert
/// wird der Link erst von der Oberfläche, wenn das Laden geklappt hat.
#[tauri::command]
async fn fetch_calendar(app: State<'_, App>, link: String) -> Result<String, String> {
    session(&app)?;
    load_calendar(link).await
}

/// Text aus einem PDF oder Bild des Stundenplans, vollständig auf diesem PC.
#[tauri::command]
async fn read_timetable_file(
    app: State<'_, App>,
    path: String,
) -> Result<Vec<nokus_ffi::TextBoxInput>, String> {
    session(&app)?;
    tauri::async_runtime::spawn_blocking(move || ocr::boxes_from_file(std::path::Path::new(&path)))
        .await
        .map_err(err)?
}

async fn load_calendar(link: String) -> Result<String, String> {
    let mut url = link.trim().to_string();
    if url.to_lowercase().starts_with("webcal://") {
        url = format!("https://{}", &url["webcal://".len()..]);
    }
    if !url.starts_with("https://") {
        return Err("Der WebUntis-Link muss mit https:// oder webcal:// beginnen.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        // Nur https, auch nach Weiterleitungen: ureq 2 folgt sonst einer Weiterleitung auf
        // http und holte den Kalender unverschlüsselt (Sicherheitsprüfung 14.12.2026, O-001)
        ureq::AgentBuilder::new()
            .https_only(true)
            .redirects(5)
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .get(&url)
            .call()
            .map_err(webuntis_error)?
            .into_string()
            .map_err(err)
    })
    .await
    .map_err(err)?
}

/// Fällige Daten löschen (§ 9 Abs. 2 VO-DV I); die Kopie „Stand vor dem letzten Abgleich“
/// wird mit entfernt, weil sie die gelöschten Daten noch enthielte.
#[tauri::command]
fn delete_due(app: State<App>) -> Result<nokus_core::retention::DeletionReport, String> {
    let r = with(&app, |s| s.store.delete_due_data(today()).map_err(err))?;
    // Lässt sich die Kopie nicht entfernen, nicht „gelöscht“ melden: Sie enthielte die
    // gelöschten Daten weiter (Sicherheitsprüfung 14.12.2026, X-104efdee0f). Ein erneuter
    // Versuch löscht nichts doppelt und entfernt die Kopie dann.
    let snap = app.paths.snapshot();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let f = format!("{}{suffix}", snap.display());
        match std::fs::remove_file(&f) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "Die fälligen Daten sind gelöscht, aber die Kopie „Stand vor dem letzten Abgleich“ ließ sich nicht entfernen ({e}). Sie enthält die gelöschten Daten noch. Bitte NoKuS beenden und die Datei „{f}“ von Hand löschen."
                ));
            }
        }
    }
    Ok(r)
}

/// Sicherung mit Passwort verschlüsselt an den gewählten Ort schreiben (wie am iPad).
#[tauri::command]
fn export_backup(app: State<App>, path: String, password: String) -> Result<(), String> {
    with(&app, |s| {
        s.store
            .export_backup(&PathBuf::from(&path), &password)
            .map_err(err)?;
        s.store.set_last_backup(today()).map_err(err)
    })
}

/// Alle Daten als Dateien (ZIP mit AES-256, CSV und Markdown) an den gewählten Ort schreiben.
/// Rückgabe: Anzahl der Lerngruppen.
#[tauri::command]
fn export_archive(app: State<App>, path: String, password: String) -> Result<u32, String> {
    refuse_in_demo(&app, "das Exportieren")?;
    with(&app, |s| {
        s.store
            .export_archive(&PathBuf::from(&path), &password, today())
            .map(|sum| sum.courses)
            .map_err(err)
    })
}

/// Binärdatei lesen (Noten42-Datei), die der Nutzer im Dialog gewählt hat.
#[tauri::command]
fn read_bytes(path: String) -> Result<Vec<u8>, String> {
    std::fs::read(&path).map_err(err)
}

/// Binärdatei schreiben (gefüllte Noten42-Kopie) an den gewählten Ort.
#[tauri::command]
fn write_bytes(path: String, data: Vec<u8>) -> Result<(), String> {
    std::fs::write(&path, data).map_err(err)
}

/// Kopf (Frontmatter) aller Markdown-Notizen unter `dir` – wie am iPad: die ersten 32 KB je
/// Datei, YAML zwischen `---` oder Logseq-Eigenschaften `schlüssel:: wert`. Bei Stundenentwürfen
/// geht der gelesene Anfang mit, damit der Kern das Thema findet. NoKuS schreibt nie in den Ordner.
fn note_heads(dir: &std::path::Path) -> Vec<nokus_ffi::PlanNoteInput> {
    use std::io::Read;
    fn walk(root: &std::path::Path, d: &std::path::Path, out: &mut Vec<nokus_ffi::PlanNoteInput>) {
        let Ok(entries) = std::fs::read_dir(d) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
                continue;
            }
            if !name.to_lowercase().ends_with(".md") {
                continue;
            }
            // 32 KB: reicht für Frontmatter und den Abschnitt „Thema der Stunde“
            let mut buf = Vec::new();
            let _ =
                std::fs::File::open(&path).and_then(|f| f.take(32 * 1024).read_to_end(&mut buf));
            let text = String::from_utf8_lossy(&buf).to_string();
            let all: Vec<&str> = text.split('\n').collect();
            let mut lines: Vec<&str> = Vec::new();
            if text.starts_with("---") {
                for (i, l) in all.iter().enumerate() {
                    lines.push(l);
                    if i > 0 && l.trim() == "---" {
                        break;
                    }
                }
            } else if all.first().is_some_and(|l| l.contains("::")) {
                for l in &all {
                    if !l.contains("::") {
                        break;
                    }
                    lines.push(l);
                }
            } else {
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let head = lines.join("\n");
            // Stundenentwürfe mit Text (für das Thema), alle anderen nur mit dem Kopf
            let frontmatter = if head.contains("Stundenentwurf") {
                text
            } else {
                head
            };
            out.push(nokus_ffi::PlanNoteInput {
                path: rel,
                frontmatter,
            });
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

/// Themen aus den Stundenentwürfen im eingestellten Notizordner übernehmen.
#[tauri::command]
fn sync_notes(app: State<App>) -> Result<serde_json::Value, String> {
    // Im Beispiel keine echten Stundenthemen einlesen
    refuse_in_demo(&app, "das Einlesen der Notizen")?;
    let settings = load_settings(&app.paths);
    let store = session(&app)?;
    let year = store
        .with_core(|s| chosen_year(s, &settings))
        .map_err(err)??
        .ok_or("Noch kein Schuljahr.")?;
    let dir = settings.notes_folder.ok_or("Kein Notizordner gewählt.")?;
    let notes = note_heads(&PathBuf::from(&dir));
    serde_json::to_value(
        store
            .apply_plan_topics(year.id.to_string(), notes)
            .map_err(err)?,
    )
    .map_err(err)
}

/// Textdatei lesen, die der Nutzer im Dialog gewählt hat (Stundenplan als .ics).
#[tauri::command]
fn read_text(path: String) -> Result<String, String> {
    // UTF-8 oder Windows-1252, Byte-Order-Mark weg (C-Punkt, zweite Runde)
    let bytes = std::fs::read(&path).map_err(err)?;
    Ok(nokus_core::names::decode_text(&bytes))
}

/// Text (CSV) an einen vom Nutzer gewählten Ort schreiben.
#[tauri::command]
fn write_text(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, format!("\u{FEFF}{content}")).map_err(err)
}

/// Sicherung, mit der NoKuS per Doppelklick gestartet wurde (Dateizuordnung .nokus-backup).
/// Windows übergibt den Pfad als Argument; die Oberfläche fragt danach das Passwort ab.
#[tauri::command]
fn opened_file() -> Option<String> {
    std::env::args()
        .skip(1)
        .find(|a| a.to_lowercase().ends_with(".nokus-backup") && std::path::Path::new(a).is_file())
}

fn main() {
    let paths = Paths::new().expect("Ablageort für NoKuS nicht verfügbar");
    // Zur Seite gelegte Datenbanken (Startfehler) nach der Frist löschen
    keystore::purge_set_aside(&paths, keystore::SET_ASIDE_DAYS);
    // Ein liegengebliebenes Beispiel (App im Beispiel beendet) wegräumen
    let _ = std::fs::remove_dir_all(demo_dir());
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App {
            session: Mutex::new(None),
            server: Mutex::new(None),
            // Beim Start gesperrt, wenn die Sperre an und Windows Hello eingerichtet ist
            locked: Mutex::new(lock::load(&paths.lock()).minutes > 0 && lock::available()),
            paths,
        })
        .invoke_handler(tauri::generate_handler![
            call,
            feedback::feedback_mail,
            lock_state,
            lock_now,
            unlock,
            set_lock_minutes,
            select_school_year,
            init,
            start_demo,
            end_demo,
            import_backup,
            opened_file,
            start_fresh,
            auto_copy_info,
            restore_auto_copy,
            reset_all,
            start_pairing,
            cancel_pairing,
            confirm_pairing,
            unpair,
            set_sync_settings,
            sync_folder,
            sync_stamp,
            wlan,
            conflicts,
            resolve_conflict,
            dismiss_conflict,
            restore_snapshot,
            set_score,
            set_grade,
            set_part_grade,
            set_year_grade,
            add_assessment,
            update_assessment,
            delete_assessment,
            gradebook,
            lesson_matrix,
            absences,
            deadlines,
            year_overview,
            person_report,
            part_grades,
            read_text,
            read_bytes,
            write_bytes,
            sync_notes,
            fetch_webuntis,
            fetch_calendar,
            read_timetable_file,
            delete_due,
            export_backup,
            export_archive,
            write_text
        ])
        .on_window_event(|window, event| {
            // Beim Schließen: WLAN-Abgleich beenden, Datenbank schließen
            if let tauri::WindowEvent::Destroyed = event {
                let state = window.state::<App>();
                let server = state.server.lock().ok().and_then(|mut g| g.take());
                if let Some(s) = server {
                    s.stop();
                }
                let session = state.session.lock().ok().and_then(|mut g| g.take());
                drop(session);
            }
        })
        .run(tauri::generate_context!())
        .expect("NoKuS konnte nicht starten");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Die Oberfläche ruft die Anwendungsfälle mit diesen Namen und Feldern auf.
    #[test]
    fn aufrufe_passen_zum_kern() {
        let dir = std::env::temp_dir().join(format!("nokus-call-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut core = Store::open(&dir.join("c.db"), &[5; 32]).unwrap();
        nokus_core::demo::build(&mut core, time::macros::date!(2026 - 11 - 30)).unwrap();
        let store = NokusStore::from_core(core);
        let years = call_on(&store, "school_years", json!({})).unwrap();
        let y = years[0]["id"].as_str().unwrap().to_string();
        let courses = call_on(&store, "courses", json!({ "school_year_id": y })).unwrap();
        let c = courses[0]["id"].as_str().unwrap().to_string();
        for (name, args) in [
            ("school_periods", json!({ "school_year_id": y })),
            ("periods", json!({ "course_id": c })),
            ("calendar_entries", json!({ "school_year_id": y })),
            ("movable_day_suggestions", json!({ "school_year_id": y })),
            ("timetables", json!({ "school_year_id": y })),
            ("memberships", json!({ "course_id": c })),
            (
                "course_lessons",
                json!({ "course_id": c, "start": "2026-08-01", "end": "2027-01-31" }),
            ),
            (
                "course_seats",
                json!({ "course_id": c, "on": "2026-11-30" }),
            ),
            ("seat_layout", json!({ "course_id": c })),
            (
                "set_subject_color",
                json!({ "subject": "Deutsch", "palette": 2 }),
            ),
            ("subject_colors", json!({})),
            (
                "set_setting",
                json!({ "key": "webuntis_link", "value": "https://beispiel.invalid/x" }),
            ),
            ("setting", json!({ "key": "webuntis_link" })),
            ("bell_schedule", json!({})),
            (
                "set_bell_schedule",
                json!({ "periods": [{ "number": 1, "start": "08:00", "end": "08:45" }] }),
            ),
            ("free_cells", json!({ "double": true, "taken": [] })),
            ("bell_periods", json!({ "start": "08:00", "end": "08:45" })),
            ("set_bell_schedule", json!({ "periods": [] })),
            (
                "self_documentation",
                json!({ "device": "PC (Windows)", "sync_mode": "wlan", "cloud_service": "", "lock_minutes": null, "today": "2026-11-30" }),
            ),
            (
                "deadlines",
                json!({ "school_year_id": y, "today": "2026-11-30" }),
            ),
            (
                "gradebook",
                json!({ "course_id": c, "half": 1, "part": 0, "today": "2026-11-30" }),
            ),
        ] {
            call_on(&store, name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        // Notenspiegel einer Leistung aus dem Beispiel
        let assessment = courses
            .as_array()
            .unwrap()
            .iter()
            .find_map(|c| {
                let id = c["id"].as_str()?;
                let b = call_on(
                    &store,
                    "gradebook",
                    json!({ "course_id": id, "half": 1, "part": 0, "today": "2026-11-30" }),
                )
                .ok()?;
                Some(b["assessments"].get(0)?["id"].as_str()?.to_string())
            })
            .expect("Beispiel ohne Leistung");
        let stats = call_on(
            &store,
            "assessment_stats",
            json!({ "assessment_id": assessment }),
        )
        .unwrap();
        assert_eq!(stats["counts"].as_array().unwrap().len(), 6);
        // Farben: Leistung färben, im Notenbuch angezeigt, wieder entfernen
        call_on(
            &store,
            "set_assessment_color",
            json!({ "assessment_id": assessment, "color": 3 }),
        )
        .unwrap();
        let with_color = courses
            .as_array()
            .unwrap()
            .iter()
            .find_map(|c| {
                let b = call_on(
                    &store,
                    "gradebook",
                    json!({ "course_id": c["id"], "half": 1, "part": 0, "today": "2026-11-30" }),
                )
                .ok()?;
                let a = b["assessments"]
                    .as_array()?
                    .iter()
                    .find(|a| a["id"] == json!(assessment))?
                    .clone();
                let node = a["node_id"].as_str()?.to_string();
                Some((a, node))
            })
            .unwrap();
        assert_eq!(with_color.0["color"], json!(3));
        assert_eq!(with_color.0["shown_color"], json!(3));
        call_on(
            &store,
            "set_node_color",
            json!({ "node_id": with_color.1, "color": null }),
        )
        .unwrap();
        call_on(
            &store,
            "set_assessment_color",
            json!({ "assessment_id": assessment, "color": null }),
        )
        .unwrap();
        // Stunde: Eindruck, Vermerk, Anwesenheit, entschuldigen
        let mut lesson = None;
        let mut lc = String::new();
        for d in 23..=30 {
            let l = call_on(
                &store,
                "lessons_on",
                json!({ "day": format!("2026-11-{d}") }),
            )
            .unwrap();
            if let Some(first) = l.as_array().and_then(|a| a.first()) {
                lesson = Some(first["id"].as_str().unwrap().to_string());
                lc = first["course_id"].as_str().unwrap().to_string();
                break;
            }
        }
        let lesson = lesson.expect("Testdaten haben Stunden");
        let roster = call_on(&store, "roster", json!({ "lesson_id": lesson })).unwrap();
        let p = roster["entries"][0]["person_id"]
            .as_str()
            .unwrap()
            .to_string();
        let p2 = roster["entries"][1]["person_id"]
            .as_str()
            .unwrap()
            .to_string();
        for (name, args) in [
            (
                "set_impression",
                json!({ "lesson_id": lesson, "person_id": p, "value": "+", "comment": null }),
            ),
            (
                "toggle_mark",
                json!({ "lesson_id": lesson, "person_id": p, "kind": "homework_missing" }),
            ),
            (
                "cycle_attendance",
                json!({ "lesson_id": lesson, "person_id": p2, "late_minutes": 5 }),
            ),
            (
                "absence_entries",
                json!({ "course_id": c, "person_id": p, "start": "2026-08-01", "end": "2027-01-31" }),
            ),
            // Abschluss-Prüfliste
            (
                "set_grade_close",
                json!({ "school_year_id": y, "course_id": null, "half": 1, "date_value": "2027-01-15" }),
            ),
            (
                "grade_close_entry",
                json!({ "school_year_id": y, "course_id": c, "half": 1 }),
            ),
            (
                "closing_check",
                json!({ "course_id": c, "half": 1, "today": "2026-11-30" }),
            ),
            (
                "closing_for",
                json!({ "school_year_id": y, "half": 1, "part": 1, "today": "2026-11-30" }),
            ),
            (
                "school_year_options",
                json!({ "land": "NW", "today": "2026-11-30" }),
            ),
            (
                "closing_overview",
                json!({ "school_year_id": y, "today": "2026-12-30" }),
            ),
            (
                "set_closing_seen",
                json!({ "course_id": c, "half": 1, "person_id": p, "kind": "few_impressions", "seen": true, "today": "2026-11-30" }),
            ),
            // Offen
            ("set_course_book_on", json!({ "on": true })),
            ("course_book_on", json!({})),
            (
                "set_topic",
                json!({ "lesson_id": lesson, "topic": "Gedichtanalyse" }),
            ),
            (
                "set_nothing_to_record",
                json!({ "lesson_id": lesson, "on": true, "today": "2026-11-30" }),
            ),
            (
                "set_no_topic",
                json!({ "lesson_id": lesson, "on": true, "today": "2026-11-30" }),
            ),
            (
                "open_overview",
                json!({ "school_year_id": y, "today": "2026-12-03" }),
            ),
            ("continuation_candidates", json!({ "school_year_id": y })),
            ("trash_list", json!({})),
            ("snippets", json!({})),
            (
                "set_snippets",
                json!({ "list": ["Hausaufgabe fehlt"], "reset": false }),
            ),
            ("set_snippets", json!({ "list": [], "reset": true })),
            // Dauerkürzel
            ("set_pseudonyms_on", json!({ "on": true })),
            ("pseudonyms_on", json!({})),
            (
                "assign_codes",
                json!({ "course_id": lc, "today": "2026-12-03" }),
            ),
            (
                "set_code_prefix",
                json!({ "course_id": lc, "prefix": "T1" }),
            ),
            (
                "preview_code_import",
                json!({ "course_id": lc, "text": "K99 Niemand Hier", "today": "2026-12-03" }),
            ),
            (
                "apply_code_import",
                json!({ "course_id": lc, "text": "", "today": "2026-12-03" }),
            ),
            // Personenprofil
            (
                "person_profile",
                json!({ "course_id": lc, "person_id": p, "half": 1, "today": "2026-12-03" }),
            ),
            // Bundesland: wechseln und zurück
            ("laender", json!({})),
            (
                "set_school_year_land",
                json!({ "school_year_id": y, "land": "BY" }),
            ),
            (
                "set_school_year_land",
                json!({ "school_year_id": y, "land": "NW" }),
            ),
            (
                "save_person_note",
                json!({ "note_id": null, "course_id": lc, "person_id": p, "day": "2026-11-20", "text": "Elternsprechtag" }),
            ),
        ] {
            call_on(&store, name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        // Häkchen-Listen: anlegen, abhaken, Tafel lesen
        let list = call_on(
            &store,
            "add_checklist",
            json!({ "course_id": lc, "label": "Einverständnis zurück", "due": "2026-12-10" }),
        )
        .unwrap();
        let list = list.as_str().unwrap().to_string();
        for (name, args) in [
            (
                "set_check",
                json!({ "checklist_id": list, "person_id": p, "on": true, "today": "2026-12-03" }),
            ),
            (
                "update_checklist",
                json!({ "checklist_id": list, "label": "Einverständnis", "due": null }),
            ),
            (
                "check_all",
                json!({ "checklist_id": list, "today": "2026-12-03" }),
            ),
        ] {
            call_on(&store, name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let board = call_on(
            &store,
            "check_board",
            json!({ "course_id": lc, "today": "2026-12-03" }),
        )
        .unwrap();
        assert_eq!(board["lists"][0]["label"], "Einverständnis");
        assert_eq!(board["rows"][0]["marks"][0], "2026-12-03");
        call_on(&store, "delete_checklist", json!({ "checklist_id": list })).unwrap();
        let codes = call_on(
            &store,
            "course_codes",
            json!({ "course_id": lc, "today": "2026-12-03" }),
        )
        .unwrap();
        assert!(codes["entries"][0]["long"]
            .as_str()
            .unwrap()
            .starts_with("T1_K"));
        let names = call_on(
            &store,
            "preview_names",
            json!({ "text": "Neu, Nina", "last_name_first": true }),
        )
        .unwrap();
        let n = call_on(
            &store,
            "add_members",
            json!({ "course_id": c, "names": names, "valid_from": "2026-11-30" }),
        )
        .unwrap();
        assert_eq!(n, 1);
        assert!(call_on(&store, "gibt_es_nicht", json!({})).is_err());
        assert!(call_on(&store, "courses", json!({ "falsch": 1 })).is_err());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn notizkoepfe_wie_am_ipad() {
        let dir = std::env::temp_dir().join(format!("nokus-notes-{}", Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("9b")).unwrap();
        std::fs::create_dir_all(dir.join(".obsidian")).unwrap();
        std::fs::write(
            dir.join("9b/DS1.md"),
            "---\ntyp: Stundenentwurf\nkurs: 9b Deutsch\ndatum: 2026-12-01\n---\nGeheimer Text",
        )
        .unwrap();
        std::fs::write(
            dir.join("logseq.md"),
            "kurs:: 8a Geschichte\ndatum:: 2026-12-02\n\nText",
        )
        .unwrap();
        std::fs::write(dir.join("ohne.md"), "Nur Text").unwrap();
        std::fs::write(dir.join(".obsidian/x.md"), "---\nkurs: x\n---").unwrap();
        let mut heads = note_heads(&dir);
        heads.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(heads.len(), 2);
        assert_eq!(heads[0].path, "9b/DS1.md");
        assert!(heads[0].frontmatter.contains("kurs: 9b Deutsch"));
        // Stundenentwurf: Text geht für das Thema mit; andere Notizen nur der Kopf
        assert!(heads[0].frontmatter.contains("Geheimer"));
        assert!(heads[1].frontmatter.contains("datum:: 2026-12-02"));
        assert!(!heads[1].frontmatter.contains("Text"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reihenfolge_der_kurse() {
        let mut v = vec![
            "Q1 Deutsch G3",
            "10c Deutsch",
            "EF Deutsch G1",
            "6e Geschichte",
            "8a Geschichte",
        ];
        v.sort_by_key(|l| sort_key(l));
        assert_eq!(
            v,
            [
                "6e Geschichte",
                "8a Geschichte",
                "10c Deutsch",
                "EF Deutsch G1",
                "Q1 Deutsch G3"
            ]
        );
    }
}

/// Erzeugt aus dem erfundenen Testdatensatz die Daten, die die Oberfläche bekommt (für einen
/// Oberflächentest im Browser): `NOKUS_UI_FIXTURE=pfad cargo test -- --ignored ui_daten`
#[cfg(test)]
mod fixture {
    use super::*;
    use time::macros::date;

    #[test]
    #[ignore]
    fn ui_daten() {
        let dir = std::env::temp_dir().join(format!("nokus-ui-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Store::open(&dir.join("d.db"), &[4; 32]).unwrap();
        nokus_core::demo::build(&mut s, date!(2026 - 12 - 01)).unwrap();
        let y = s.school_years().unwrap().pop().unwrap();
        let mut courses = Vec::new();
        let mut per_course = serde_json::Map::new();
        for c in s.courses(y.id).unwrap() {
            let today = date!(2026 - 12 - 01);
            let members = s.members(c.id, today).unwrap().len();
            courses.push(
                serde_json::json!({"id": c.id.to_string(), "label": c.label, "members": members}),
            );
            let book1 = s.gradebook(c.id, 1, 0, today).unwrap();
            let book1q1 = s.gradebook(c.id, 1, 1, today).unwrap();
            let (st, en) = s.periods_for(c.id).unwrap().range(1, 0).unwrap();
            let matrix = s.lesson_matrix(c.id, st, en).unwrap();
            let year = s.year_overview(c.id, today).unwrap();
            let first = book1.rows[0].person_id;
            let report = s.person_report(c.id, first).unwrap();
            let totals = s.absence_totals(c.id, st, en).unwrap();
            let absences: Vec<_> = s
                .members(c.id, today)
                .unwrap()
                .into_iter()
                .map(|m| serde_json::json!({
                    "person": m.person_id.to_string(), "last_name": m.last_name, "first_name": m.first_name,
                    "totals": totals.get(&m.person_id).cloned().unwrap_or_default()
                }))
                .collect();
            per_course.insert(
                c.id.to_string(),
                serde_json::json!({
                    "book": {"0": book1, "1": book1q1},
                    "matrix": {"start": st, "end": en, "matrix": matrix},
                    "year": year, "report": report, "absences": absences
                }),
            );
        }
        // Fristen am 01.12. (1. Halbjahr: Zeugnisvermerke)
        let deadlines = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        let out = serde_json::json!({
            "opened": {"file_name": "NoKuS-Testdaten (erfunden).nokus-backup", "school_year": y.label, "courses": courses},
            "courses": per_course, "deadlines": deadlines
        });
        let path = std::env::var("NOKUS_UI_FIXTURE").unwrap();
        std::fs::write(path, serde_json::to_string(&out).unwrap()).unwrap();
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }
}
