//! NoKuS Desktop (Windows), Schritt 1: eine Sicherung vom iPad öffnen und **lesend** anzeigen.
//!
//! Die Sicherung wird mit dem Passwort entschlüsselt und in eine temporäre Datenbank mit einem
//! Zufallsschlüssel geschrieben, der nur im Arbeitsspeicher liegt. Beim Schließen (und beim
//! Beenden) wird die temporäre Datei gelöscht. Auf dem PC bleibt so nichts lesbar zurück.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Mutex;

use nokus_core::{backup, Store};
use serde::Serialize;
use tauri::{Manager, State};
use time::OffsetDateTime;
use uuid::Uuid;

struct Session {
    store: Store,
    path: PathBuf,
    school_year: Uuid,
    file_name: String,
}

#[derive(Default)]
struct App(Mutex<Option<Session>>);

fn err(e: impl ToString) -> String {
    e.to_string()
}

fn remove_db(p: &std::path::Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", p.display()));
    }
}

fn today() -> time::Date {
    OffsetDateTime::now_utc().date()
}

fn id(s: &str) -> Result<Uuid, String> {
    Uuid::parse_str(s).map_err(|_| "Ungültige ID.".to_string())
}

#[derive(Serialize)]
struct CourseRow {
    id: String,
    label: String,
    members: usize,
}

#[derive(Serialize)]
struct Opened {
    file_name: String,
    school_year: String,
    courses: Vec<CourseRow>,
}

/// Sicherung öffnen (ersetzt eine bereits geöffnete).
#[tauri::command]
fn open_backup(app: State<App>, path: String, password: String) -> Result<Opened, String> {
    let mut guard = app.0.lock().map_err(err)?;
    if let Some(old) = guard.take() {
        drop(old.store);
        remove_db(&old.path);
    }
    let tmp = std::env::temp_dir().join(format!("nokus-desktop-{}.db", Uuid::new_v4()));
    let mut key = Vec::with_capacity(32);
    key.extend_from_slice(Uuid::new_v4().as_bytes());
    key.extend_from_slice(Uuid::new_v4().as_bytes());
    backup::restore_backup(&PathBuf::from(&path), &password, &tmp, &key).map_err(err)?;
    let store = Store::open(&tmp, &key).map_err(err)?;
    let year = store
        .school_years()
        .map_err(err)?
        .pop()
        .ok_or("Die Sicherung enthält kein Schuljahr.")?;
    let mut courses: Vec<CourseRow> = store
        .courses(year.id)
        .map_err(err)?
        .into_iter()
        .map(|c| {
            let members = store.members(c.id, today()).map(|m| m.len()).unwrap_or(0);
            CourseRow {
                id: c.id.to_string(),
                label: c.label,
                members,
            }
        })
        .collect();
    courses.sort_by_key(|c| sort_key(&c.label));
    let file_name = PathBuf::from(&path)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let opened = Opened {
        file_name: file_name.clone(),
        school_year: year.label.clone(),
        courses,
    };
    *guard = Some(Session {
        store,
        path: tmp,
        school_year: year.id,
        file_name,
    });
    Ok(opened)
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

#[tauri::command]
fn close_backup(app: State<App>) -> Result<(), String> {
    let mut guard = app.0.lock().map_err(err)?;
    if let Some(s) = guard.take() {
        drop(s.store);
        remove_db(&s.path);
    }
    Ok(())
}

fn with<T>(
    app: &State<App>,
    f: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = app.0.lock().map_err(err)?;
    let s = guard.as_mut().ok_or("Keine Sicherung geöffnet.")?;
    f(s)
}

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
        let y = s.school_year;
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

#[tauri::command]
fn session_info(app: State<App>) -> Result<Option<String>, String> {
    let guard = app.0.lock().map_err(err)?;
    Ok(guard.as_ref().map(|s| s.file_name.clone()))
}

/// Text (CSV) an einen vom Nutzer gewählten Ort schreiben.
#[tauri::command]
fn write_text(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, format!("\u{FEFF}{content}")).map_err(err)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App::default())
        .invoke_handler(tauri::generate_handler![
            open_backup,
            close_backup,
            gradebook,
            lesson_matrix,
            absences,
            deadlines,
            year_overview,
            person_report,
            part_grades,
            session_info,
            write_text
        ])
        .on_window_event(|window, event| {
            // Beim Schließen die temporäre Datenbank löschen
            if let tauri::WindowEvent::Destroyed = event {
                let state = window.state::<App>();
                let taken = match state.0.lock() {
                    Ok(mut g) => g.take(),
                    Err(_) => None,
                };
                if let Some(s) = taken {
                    drop(s.store);
                    remove_db(&s.path);
                }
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
