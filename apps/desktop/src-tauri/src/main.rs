//! NoKuS Desktop (Windows). Eigene, dauerhaft verschlüsselte Datenbank unter
//! `%LOCALAPPDATA%\NoKuS\` (Schlüssel mit Windows DPAPI geschützt), Abgleich mit dem iPad
//! über Cloud-Ordner oder WLAN (Sync.md, S6) und Bearbeiten am Schreibtisch.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod keystore;
mod wlan_server;

use std::path::PathBuf;
use std::sync::Mutex;

use nokus_core::grades::{Scale, ScoreStatus};
use nokus_core::{backup, Store};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};
use time::OffsetDateTime;
use uuid::Uuid;

use keystore::Paths;
use wlan_server::Server;

struct Session {
    store: Store,
    school_year: Option<Uuid>,
}

struct App {
    session: Mutex<Option<Session>>,
    server: Mutex<Option<Server>>,
    paths: Paths,
}

fn err(e: impl ToString) -> String {
    e.to_string()
}

fn today() -> time::Date {
    OffsetDateTime::now_utc().date()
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
}

/// Abgleich-Einstellungen des PCs (Datei neben der Datenbank).
#[derive(Serialize, Deserialize, Default, Clone)]
struct SyncSettings {
    /// "off" | "folder" | "wlan"
    mode: String,
    folder: Option<String>,
    cloud_accepted: bool,
}

#[derive(Serialize)]
struct Overview {
    school_year: Option<String>,
    courses: Vec<CourseRow>,
    pairings: Vec<PairOut>,
    settings: SyncSettings,
    conflicts: usize,
    wlan_port: Option<u16>,
    wlan_visible: bool,
}

fn open_session(paths: &Paths) -> Result<Session, String> {
    let key = keystore::data_key(&paths.key())?;
    let store = Store::open(&paths.db(), &key).map_err(err)?;
    let school_year = store.school_years().map_err(err)?.pop().map(|y| y.id);
    Ok(Session { store, school_year })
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

fn with<T>(
    app: &State<App>,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = app.session.lock().map_err(err)?;
    if guard.is_none() {
        *guard = Some(open_session(&app.paths)?);
    }
    f(guard.as_mut().expect("eben geöffnet"))
}

fn overview(app: &State<App>) -> Result<Overview, String> {
    let (wlan_port, wlan_visible) = match app.server.lock().map_err(err)?.as_ref() {
        Some(s) => (Some(s.port), s.visible()),
        None => (None, false),
    };
    let settings = load_settings(&app.paths);
    with(app, |s| {
        s.school_year = s.store.school_years().map_err(err)?.pop().map(|y| y.id);
        let year = s.store.school_years().map_err(err)?.pop();
        let mut courses: Vec<CourseRow> = match &year {
            Some(y) => s
                .store
                .courses(y.id)
                .map_err(err)?
                .into_iter()
                .map(|c| CourseRow {
                    id: c.id.to_string(),
                    members: s.store.members(c.id, today()).map(|m| m.len()).unwrap_or(0),
                    label: c.label,
                })
                .collect(),
            None => vec![],
        };
        courses.sort_by_key(|c| sort_key(&c.label));
        Ok(Overview {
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
                })
                .collect(),
            settings,
            conflicts: s.store.sync_conflicts().map_err(err)?.len(),
            wlan_port,
            wlan_visible,
        })
    })
}

/// Start: Datenbank öffnen (beim ersten Mal anlegen) und Überblick liefern.
#[tauri::command]
fn init(app: State<App>) -> Result<Overview, String> {
    overview(&app)
}

/// Sicherung vom iPad übernehmen: ersetzt den Stand auf diesem PC.
#[tauri::command]
fn import_backup(app: State<App>, path: String, password: String) -> Result<Overview, String> {
    {
        let mut guard = app.session.lock().map_err(err)?;
        guard.take(); // Datenbank schließen
        let key = keystore::data_key(&app.paths.key())?;
        let res = backup::restore_backup(&PathBuf::from(&path), &password, &app.paths.db(), &key)
            .map_err(err);
        *guard = Some(open_session(&app.paths)?);
        res?;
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
        parts.push("iPad gekoppelt".to_string());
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
    let code = with(&app, |s| s.store.start_pairing("iPad").map_err(err))?;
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

#[tauri::command]
fn unpair(app: State<App>, peer: String) -> Result<Overview, String> {
    with(&app, |s| s.store.unpair(&peer).map_err(err))?;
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
        Ok(s.store
            .members(c, today().clamp(start, end))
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
    with(&app, |s| {
        let y = s.school_year.ok_or("Noch kein Schuljahr.")?;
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

/// Text (CSV) an einen vom Nutzer gewählten Ort schreiben.
#[tauri::command]
fn write_text(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, format!("\u{FEFF}{content}")).map_err(err)
}

fn main() {
    let paths = Paths::new().expect("Ablageort für NoKuS nicht verfügbar");
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App {
            session: Mutex::new(None),
            server: Mutex::new(None),
            paths,
        })
        .invoke_handler(tauri::generate_handler![
            init,
            import_backup,
            start_pairing,
            cancel_pairing,
            unpair,
            set_sync_settings,
            sync_folder,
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
