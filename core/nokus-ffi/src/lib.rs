//! UniFFI-Schicht. Grob statt fein: Die App ruft Anwendungsfälle auf, keine Tabellen.
//! Hier steht keine Fachlogik – nur Übersetzung zwischen nokus-core und Swift.
//!
//! Konventionen über die Grenze: Datum als Text `JJJJ-MM-TT`, Uhrzeit als `HH:MM`,
//! Wochentag als Zahl (0 = Montag), IDs als Text (UUID).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use nokus_core::calendar::{BellPeriod, BellSchedule, ExceptionKind, WeekPattern};
use nokus_core::import::{self, NameCandidate, NameOrder};
use nokus_core::schedule::{LessonStatus, Slot};
use nokus_core::sync::DeviationKind;
use nokus_core::{grades, ical, laender, setup, teaching};
use time::macros::format_description;
use time::{Date, Time, Weekday};
use uuid::Uuid;
use zeroize::Zeroizing;

uniffi::setup_scaffolding!();

// ---------------------------------------------------------------- Fehler

/// Fehler, wie Swift sie sieht.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum NokusError {
    #[error("{message}")]
    InvalidKey { message: String },
    #[error("{message}")]
    WrongKeyOrCorrupt { message: String },
    #[error("{message}")]
    SchemaTooNew { message: String },
    #[error("{message}")]
    InvalidInput { message: String },
    #[error("{message}")]
    Storage { message: String },
    /// Beim Abgleich: beide Geräte haben ein eigenes Schuljahr für denselben Zeitraum
    #[error("{message}")]
    SeparateSetup { message: String },
}

impl From<nokus_core::CoreError> for NokusError {
    fn from(e: nokus_core::CoreError) -> Self {
        use nokus_core::CoreError as C;
        let message = e.to_string();
        match e {
            C::InvalidKeyLength { .. } => NokusError::InvalidKey { message },
            // Beschädigt: wie eine unlesbare Datei, die Apps bieten dieselben Rettungswege an
            C::WrongKeyOrCorrupt | C::Damaged { .. } => NokusError::WrongKeyOrCorrupt { message },
            C::SchemaTooNew { .. } => NokusError::SchemaTooNew { message },
            C::Data(_) | C::StalePackage => NokusError::InvalidInput { message },
            C::Sqlite(_) => NokusError::Storage { message },
            C::SeparateSetup { .. } => NokusError::SeparateSetup { message },
        }
    }
}

impl From<ical::IcsError> for NokusError {
    fn from(e: ical::IcsError) -> Self {
        NokusError::InvalidInput {
            message: e.to_string(),
        }
    }
}

fn invalid(message: impl Into<String>) -> NokusError {
    NokusError::InvalidInput {
        message: message.into(),
    }
}

/// Zeiträume (erster, letzter Tag) für die Oberflächen.
fn ranges(v: Vec<(Date, Date)>) -> Vec<DateRangeInfo> {
    v.into_iter()
        .map(|(s, e)| DateRangeInfo {
            start: s.to_string(),
            end: e.to_string(),
        })
        .collect()
}

fn date(s: &str) -> Result<Date, NokusError> {
    Date::parse(s, format_description!("[year]-[month]-[day]"))
        .map_err(|_| invalid(format!("Datum „{s}“ unlesbar (erwartet JJJJ-MM-TT).")))
}

fn time_of(s: &str) -> Result<Time, NokusError> {
    Time::parse(s, format_description!("[hour]:[minute]"))
        .map_err(|_| invalid(format!("Uhrzeit „{s}“ unlesbar (erwartet HH:MM).")))
}

fn hm(t: &Time) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

fn find_year(store: &nokus_core::Store, y: Uuid) -> Result<setup::SchoolYear, NokusError> {
    store
        .school_years()?
        .into_iter()
        .find(|s| s.id == y)
        .ok_or_else(|| invalid("Schuljahr nicht gefunden."))
}

fn id(s: &str) -> Result<Uuid, NokusError> {
    Uuid::parse_str(s).map_err(|_| invalid("Ungültige ID."))
}

/// Farbe aus einer Liste (Id, Index) holen, -1 = keine.
fn color_of(list: &[(Uuid, i64)], key: Uuid) -> i64 {
    list.iter()
        .find(|(k, _)| *k == key)
        .map(|(_, c)| *c)
        .unwrap_or(-1)
}

fn weekday(n: u8) -> Result<Weekday, NokusError> {
    if n > 6 {
        return Err(invalid("Ungültiger Wochentag."));
    }
    let mut w = Weekday::Monday;
    for _ in 0..n {
        w = w.next();
    }
    Ok(w)
}

// ---------------------------------------------------------------- Datensätze für Swift

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct StoreStatus {
    pub schema_version: u32,
    pub cipher_version: String,
    pub op_count: u64,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SchoolYearInfo {
    pub id: String,
    pub label: String,
    pub start: String,
    pub end: String,
    pub land: String,
}

impl From<setup::SchoolYear> for SchoolYearInfo {
    fn from(y: setup::SchoolYear) -> Self {
        Self {
            id: y.id.to_string(),
            label: y.label,
            start: y.start.to_string(),
            end: y.end.to_string(),
            land: y.land,
        }
    }
}

/// Vorschlag für das nächste Schuljahr (alle Daten JJJJ-MM-TT, zum Prüfen vor dem Anlegen).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct NextSchoolYear {
    pub label: String,
    pub start: String,
    pub end: String,
    pub second_half_start: String,
    pub land: String,
}

/// Schuljahr zur Auswahl beim Einrichten (alle Daten JJJJ-MM-TT).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SchoolYearOption {
    pub label: String,
    pub start: String,
    pub end: String,
    pub second_half_start: String,
    /// Ferien dieses Schuljahres sind für das Land hinterlegt
    pub holidays_known: bool,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CourseInfo {
    pub id: String,
    pub label: String,
    pub code_prefix: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SlotProposal {
    /// Titel aus WebUntis, z. B. „D“ oder „GE Z2“
    pub summary: String,
    /// Klasse oder Stufe, z. B. „9b“, „Q1“; leer, wenn keine erkannt
    pub class_name: String,
    /// Fachkürzel, z. B. „D“
    pub subject: String,
    /// Vorschlag für die Lerngruppe, z. B. „9b Deutsch“
    pub course_label: String,
    /// Gesetzt: vermutlich kein eigener Unterricht (Aufsicht, Bereitschaft, Einzeltermin)
    pub skip_reason: Option<String>,
    pub room: String,
    /// 0 = Montag
    pub weekday: u8,
    pub start: String,
    pub end: String,
    pub periods: Vec<u32>,
    /// "all", "odd" (uW), "even" (gW)
    pub pattern: String,
    pub occurrences: u32,
    pub notes: Vec<String>,
}

/// Ein bestätigter Slot aus der Vorschau, einer Lerngruppe zugeordnet.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SlotAssignment {
    /// Name der Lerngruppe, z. B. „9b Deutsch“ – existiert sie nicht, wird sie angelegt
    pub course_label: String,
    pub weekday: u8,
    pub start: String,
    pub end: String,
    pub periods: Vec<u32>,
    pub pattern: String,
    pub room: String,
}

/// Ergebnis von `load_official_calendar`.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CalendarSummary {
    pub holidays: u32,
    pub public_holidays: u32,
    /// false: Für dieses Schuljahr ist keine Ferienordnung hinterlegt → ics-Datei wählen
    pub holidays_available: bool,
    /// Name des Bundeslandes, z. B. „Bayern“
    pub land_name: String,
}

/// Bundesland zur Auswahl je Schuljahr.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct LandInfo {
    /// Kürzel, z. B. „NW“, „BY“
    pub code: String,
    pub name: String,
    /// Fristen und Rechtsgrundlagen sind für dieses Land geprüft hinterlegt
    pub legal_checked: bool,
    /// Schuljahre mit hinterlegten Ferien, z. B. „2026/27“
    pub holiday_years: Vec<String>,
}

/// Vorschlag für einen beweglichen Ferientag.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct FreeDayProposal {
    pub day: String,
    pub label: String,
}

/// Ein Kalendereintrag. `kind`: "holiday", "public_holiday", "movable_day", "pedagogical_day", "event"
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CalendarEntryInfo {
    pub id: String,
    pub kind: String,
    pub start: String,
    pub end: String,
    pub label: String,
}

/// Ein gespeicherter Stundenplan.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct TimetableInfo {
    pub valid_from: String,
    pub slots: Vec<SlotAssignment>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ScheduleSummary {
    pub added: u32,
    pub kept: u32,
    pub removed: u32,
    pub to_review: u32,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct NameProposal {
    pub last_name: String,
    pub first_name: String,
    pub line: u32,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct MemberInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct LessonInfo {
    pub id: String,
    pub course_id: String,
    pub course_label: String,
    pub date: String,
    pub start: String,
    pub end: String,
    pub periods: Vec<u32>,
    pub room: String,
    /// "planned", "held", "cancelled", "moved", "special"
    pub status: String,
    pub status_note: Option<String>,
    pub topic: String,
    /// Erfasste Eindrücke (nur in lessons_on gefüllt)
    pub impressions: u32,
    /// Fehlende (nur in lessons_on gefüllt)
    pub absent: u32,
    /// Leistungen der Lerngruppe an diesem Tag, z. B. „KA 2“ (nur in lessons_on gefüllt)
    pub assessments: Vec<String>,
}

fn pattern_str(p: WeekPattern) -> String {
    match p {
        WeekPattern::All => "all",
        WeekPattern::Odd => "odd",
        WeekPattern::Even => "even",
    }
    .into()
}

fn pattern_from(s: &str) -> Result<WeekPattern, NokusError> {
    match s {
        "all" => Ok(WeekPattern::All),
        "odd" => Ok(WeekPattern::Odd),
        "even" => Ok(WeekPattern::Even),
        _ => Err(invalid(format!("Unbekanntes Wochenmuster „{s}“."))),
    }
}

fn status_str(s: LessonStatus) -> String {
    match s {
        LessonStatus::Planned => "planned",
        LessonStatus::Held => "held",
        LessonStatus::Cancelled => "cancelled",
        LessonStatus::Moved => "moved",
        LessonStatus::Special => "special",
    }
    .into()
}

// ---------------------------------------------------------------- Freie Funktionen

/// Version des Kerns.
#[uniffi::export]
pub fn core_version() -> String {
    nokus_core::version().to_string()
}

/// Länge des Datenschlüssels in Byte.
#[uniffi::export]
pub fn key_length() -> u32 {
    nokus_core::KEY_LEN as u32
}

/// Eine Stunde der Stundenzeiten (Zeitraster der Schule).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct BellPeriodInfo {
    pub number: u8,
    pub start: String,
    pub end: String,
}

/// Leere Liste = Vorlage.
fn bell_from(list: &[BellPeriodInfo]) -> Result<BellSchedule, NokusError> {
    if list.is_empty() {
        return Ok(BellSchedule::asgsg());
    }
    let periods = list
        .iter()
        .map(|p| {
            Ok(BellPeriod {
                number: p.number,
                start: time_of(&p.start)?,
                end: time_of(&p.end)?,
            })
        })
        .collect::<Result<Vec<_>, NokusError>>()?;
    let bell = BellSchedule { periods };
    bell.check().map_err(invalid)?;
    Ok(bell)
}

/// Eine Woche des WebUntis-Kalenders, aus der der Stundenplan gelesen werden kann.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CalendarWeekInfo {
    pub monday: String,
    pub friday: String,
    /// Kalenderwoche
    pub week: u8,
    /// ungerade Woche (uW)
    pub odd: bool,
    /// Unterrichtstermine und Tage mit Unterricht
    pub lessons: u32,
    pub days: u32,
    /// So voll wie die übrigen Wochen (keine Ferien, wenig Ausfall)
    pub full: bool,
    /// Wird ohne eigene Auswahl genommen
    pub automatic: bool,
}

/// Wochen des Kalenders zur Auswahl; `automatic` nennt die vollen Wochen, die NoKuS von selbst
/// nimmt (ab `valid_from`, sonst die letzten davor, nie vor dem Schuljahresbeginn `year_start`).
#[uniffi::export]
pub fn timetable_weeks(
    ics_text: String,
    valid_from: String,
    year_start: String,
) -> Result<Vec<CalendarWeekInfo>, NokusError> {
    let events = ical::parse(&ics_text)?;
    Ok(
        import::calendar_weeks(&events, date(&valid_from)?, date(&year_start)?)
            .into_iter()
            .map(|w| CalendarWeekInfo {
                monday: w.monday.to_string(),
                friday: (w.monday + time::Duration::days(4)).to_string(),
                week: w.monday.iso_week(),
                odd: w.week_type == nokus_core::calendar::WeekType::Odd,
                lessons: w.lessons as u32,
                days: w.days as u32,
                full: w.full,
                automatic: w.automatic,
            })
            .collect(),
    )
}

/// Freies Feld im Wochenraster zum Eintragen.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct FreeCellInfo {
    pub weekday: u8,
    pub periods: Vec<u32>,
    pub start: String,
    pub end: String,
    /// noch frei: "all", nur "odd" (uW) oder nur "even" (gW)
    pub pattern: String,
}

/// Freie Felder je Tag und Stunde (`double_lessons`: Doppelstunden) neben den schon belegten.
#[uniffi::export]
pub fn free_cells(
    bell: Vec<BellPeriodInfo>,
    double_lessons: bool,
    taken: Vec<SlotAssignment>,
) -> Result<Vec<FreeCellInfo>, NokusError> {
    let taken = taken
        .iter()
        .map(|t| {
            Ok((
                t.weekday,
                time_of(&t.start)?,
                time_of(&t.end)?,
                pattern_from(&t.pattern)?,
            ))
        })
        .collect::<Result<Vec<_>, NokusError>>()?;
    Ok(bell_from(&bell)?
        .free_cells(double_lessons, &taken)
        .into_iter()
        .map(|(weekday, b, p)| FreeCellInfo {
            weekday,
            periods: b.periods.into_iter().map(u32::from).collect(),
            start: hm(&b.start),
            end: hm(&b.end),
            pattern: pattern_str(p),
        })
        .collect())
}

/// Stundennummern zu einer Uhrzeit, z. B. 9:45–11:15 → 3, 4 (leer, wenn nichts passt).
#[uniffi::export]
pub fn bell_periods(
    bell: Vec<BellPeriodInfo>,
    start: String,
    end: String,
) -> Result<Vec<u32>, NokusError> {
    Ok(bell_from(&bell)?
        .periods_for(time_of(&start)?, time_of(&end)?)
        .into_iter()
        .map(u32::from)
        .collect())
}

/// Vorschau: erkennt Stundenplan-Slots aus einer WebUntis-ics. `weeks` (Montage) legt fest, aus
/// welchen Wochen gelesen wird; leer = die vollen Wochen (siehe `timetable_weeks`). `bell`: eigene
/// Stundenzeiten, leer = Vorlage.
#[uniffi::export]
pub fn preview_timetable(
    ics_text: String,
    valid_from: String,
    year_start: String,
    weeks: Vec<String>,
    bell: Vec<BellPeriodInfo>,
) -> Result<Vec<SlotProposal>, NokusError> {
    let events = ical::parse(&ics_text)?;
    let from = date(&valid_from)?;
    let mondays = if weeks.is_empty() {
        import::calendar_weeks(&events, from, date(&year_start)?)
            .into_iter()
            .filter(|w| w.automatic)
            .map(|w| w.monday)
            .collect()
    } else {
        weeks
            .iter()
            .map(|w| date(w))
            .collect::<Result<Vec<_>, _>>()?
    };
    let candidates = import::slots_from_weeks(&events, &bell_from(&bell)?, &mondays);
    if candidates.is_empty() {
        return Err(invalid(
            "Im Kalender stehen gerade keine Unterrichtstermine, zum Beispiel wegen der Ferien. Lies den Plan später noch einmal ein oder nimm ein PDF, ein Bild oder das Wochenraster.",
        ));
    }
    Ok(candidates.into_iter().map(slot_proposal).collect())
}

fn slot_proposal(c: import::SlotCandidate) -> SlotProposal {
    SlotProposal {
        summary: c.summary,
        class_name: c.class_name,
        subject: c.subject,
        course_label: c.course_label,
        skip_reason: c.skip_reason,
        room: c.location,
        weekday: c.weekday.number_days_from_monday(),
        start: hm(&c.start),
        end: hm(&c.end),
        periods: c.periods.into_iter().map(u32::from).collect(),
        pattern: pattern_str(c.pattern),
        occurrences: c.occurrences as u32,
        notes: c.notes,
    }
}

/// Erkanntes Textstück eines Screenshots; Lage relativ zum Bild (0…1, Ursprung oben links).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct TextBoxInput {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Vorschau: Stundenplan aus einem Screenshot der Wochenansicht (Texterkennung am Gerät).
/// `known_labels`: vorhandene Lerngruppen, deren Namen bei passender Klasse und Fach übernommen
/// werden. `fill_down`: Text steht nur in der ersten Stunde eines Blocks (Doppelstunden).
#[uniffi::export]
pub fn preview_timetable_screenshot(
    boxes: Vec<TextBoxInput>,
    known_labels: Vec<String>,
    valid_from: String,
    fill_down: bool,
    bell: Vec<BellPeriodInfo>,
) -> Result<Vec<SlotProposal>, NokusError> {
    let boxes: Vec<nokus_core::screenshot::TextBox> = boxes
        .into_iter()
        .map(|b| nokus_core::screenshot::TextBox {
            text: b.text,
            x: b.x,
            y: b.y,
            w: b.w,
            h: b.h,
        })
        .collect();
    let slots = nokus_core::screenshot::slots_from_screenshot(
        &boxes,
        &bell_from(&bell)?,
        &known_labels,
        date(&valid_from)?,
        fill_down,
    )
    .map_err(|e| invalid(&e))?;
    Ok(slots.into_iter().map(slot_proposal).collect())
}

/// Vorschau einer Noten42-Datei (ohne Geburtsdatum, E-Mails oder Noten).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct Noten42Preview {
    pub label: String,
    pub level: String,
    /// z. B. „2026/27, 1. Halbjahr“
    pub term: String,
    /// Kurs, den alle Personen gemeinsam haben (meist der eigene), z. B. „GE-ZK2“
    pub own_course: Option<String>,
    /// Kurse, die alle Personen der Datei haben (Auswahl für den Export)
    pub common_courses: Vec<String>,
    pub people: Vec<NameProposal>,
}

/// Vorschau: liest eine Noten42-Datei.
#[uniffi::export]
pub fn preview_noten42(data: Vec<u8>) -> Result<Noten42Preview, NokusError> {
    let f = nokus_core::noten42::parse(&data).map_err(|e| invalid(e.to_string()))?;
    let common_courses = f
        .courses
        .iter()
        .filter(|(_, n)| *n == f.students.len())
        .map(|(c, _)| c.clone())
        .collect();
    Ok(Noten42Preview {
        common_courses,
        term: f
            .term
            .map(|(y, h)| format!("{}/{:02}, {}. Halbjahr", y, (y + 1) % 100, h))
            .unwrap_or_default(),
        label: f.label,
        level: f.level,
        own_course: f.own_course,
        people: f
            .students
            .into_iter()
            .enumerate()
            .map(|(i, s)| NameProposal {
                last_name: s.last_name,
                first_name: s.first_name,
                line: i as u32 + 1,
                notes: vec![],
            })
            .collect(),
    })
}

/// Vorschau: liest eine eingefügte Namensliste.
#[uniffi::export]
pub fn preview_names(text: String, last_name_first: bool) -> Vec<NameProposal> {
    let order = if last_name_first {
        NameOrder::LastFirst
    } else {
        NameOrder::FirstLast
    };
    import::parse_name_list(&text, order)
        .into_iter()
        .map(|n| NameProposal {
            last_name: n.last_name,
            first_name: n.first_name,
            line: n.line as u32,
            notes: n.notes,
        })
        .collect()
}

// ---------------------------------------------------------------- Speicher

#[derive(uniffi::Object)]
pub struct NokusStore {
    inner: Mutex<nokus_core::Store>,
}

impl NokusStore {
    /// Für die Desktop-App (Rust): vorhandenen Kern-Speicher übernehmen.
    pub fn from_core(store: nokus_core::Store) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(store),
        })
    }

    /// Für die Desktop-App (Rust): direkt mit dem Kern-Speicher arbeiten.
    pub fn with_core<T>(
        &self,
        f: impl FnOnce(&mut nokus_core::Store) -> T,
    ) -> Result<T, NokusError> {
        let mut guard = self.lock()?;
        Ok(f(&mut guard))
    }

    /// Für die Desktop-App: eine angenommene WLAN-Verbindung bedienen. Die Datenbank ist dabei
    /// nur für einzelne Schritte gesperrt, nie während auf das Netz gewartet wird
    /// (Sicherheitsprüfung 14.12.2026, F-5c6a4ce48d). Der Fehler sagt, ob sich das Gerät schon
    /// angemeldet hatte; Fehler davor zeigt die Desktop-App nicht an. `authenticated` wird
    /// gesetzt, sobald die Anmeldung gelungen ist (Plätze vor/nach der Anmeldung getrennt zählen).
    pub fn serve_wlan(
        &self,
        stream: &mut std::net::TcpStream,
        snapshot: Option<&std::path::Path>,
        authenticated: &std::sync::atomic::AtomicBool,
    ) -> Result<nokus_core::wlan::WlanReport, nokus_core::wlan::ServeError> {
        nokus_core::wlan::serve_connection_flagged(&self.inner, stream, snapshot, authenticated)
    }

    fn lock(&self) -> Result<MutexGuard<'_, nokus_core::Store>, NokusError> {
        self.inner.lock().map_err(|_| NokusError::Storage {
            message: "Interner Sperrfehler".into(),
        })
    }
}

#[uniffi::export]
impl NokusStore {
    /// Öffnet die verschlüsselte Datenbank unter `path` mit dem Datenschlüssel `key` (32 Byte).
    #[uniffi::constructor]
    pub fn open(path: String, key: Vec<u8>) -> Result<Arc<Self>, NokusError> {
        // Schlüssel und Passwörter aus Swift nach Gebrauch überschreiben (Prüfung zeroize, ZA-0003)
        let key = Zeroizing::new(key);
        let store = nokus_core::Store::open(&PathBuf::from(path), &key)?;
        Ok(Arc::new(Self {
            inner: Mutex::new(store),
        }))
    }

    /// Tägliche Pflege beim Öffnen (H3): einmal am Tag prüfen, wöchentlich eine Kopie anlegen.
    /// Wirft bei einer beschädigten Datei `WrongKeyOrCorrupt`; dann nicht weiterarbeiten, sondern
    /// die Rettung anbieten (`latest_auto_copy`, `restore_auto_copy`). Rückgabe: ob kopiert wurde.
    pub fn daily_check(&self) -> Result<bool, NokusError> {
        Ok(self.lock()?.daily_check()?.copied)
    }

    pub fn status(&self) -> Result<StoreStatus, NokusError> {
        let s = self.lock()?.status()?;
        Ok(StoreStatus {
            schema_version: s.schema_version,
            cipher_version: s.cipher_version,
            op_count: s.op_count,
        })
    }

    pub fn school_years(&self) -> Result<Vec<SchoolYearInfo>, NokusError> {
        Ok(self
            .lock()?
            .school_years()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Das Schuljahr, das die Oberfläche zeigt: `preferred` (Wahl der Lehrkraft, falls es noch
    /// existiert), sonst das laufende zu `today`.
    pub fn current_school_year(
        &self,
        today: String,
        preferred: Option<String>,
    ) -> Result<Option<SchoolYearInfo>, NokusError> {
        let pref = preferred.and_then(|p| Uuid::parse_str(&p).ok());
        Ok(self
            .lock()?
            .current_school_year(date(&today)?, pref)?
            .map(Into::into))
    }

    /// Vorschlag für das erste Schuljahr bei der Einrichtung: das laufende (ab Juli das kommende),
    /// erster und letzter Schultag aus den hinterlegten Sommerferien des Landes.
    pub fn first_school_year_suggestion(
        &self,
        land: String,
        today: String,
    ) -> Result<NextSchoolYear, NokusError> {
        let t = date(&today)?;
        let y = if t.month() as u8 >= 7 {
            t.year()
        } else {
            t.year() - 1
        };
        let (first, last) = laender::school_days(&land, y);
        let day = |y: i32, m: time::Month, d: u8| {
            time::Date::from_calendar_date(y, m, d).expect("gültiges Datum")
        };
        let start = first.unwrap_or_else(|| day(y, time::Month::August, 1));
        let end = last.unwrap_or_else(|| day(y + 1, time::Month::July, 31));
        Ok(NextSchoolYear {
            label: format!("{y}/{:02}", (y + 1) % 100),
            start: start.to_string(),
            end: end.to_string(),
            second_half_start: day(y + 1, time::Month::February, 1).to_string(),
            land: laender::code(&land),
        })
    }

    /// Schuljahre zur Auswahl: beim ersten Einrichten ab dem laufenden, sonst ab dem Jahr nach
    /// dem letzten vorhandenen; Schultage aus den hinterlegten Ferien des Landes.
    pub fn school_year_options(
        &self,
        land: String,
        today: String,
    ) -> Result<Vec<SchoolYearOption>, NokusError> {
        let existing = self.lock()?.school_years()?;
        Ok(setup::year_options(&land, date(&today)?, &existing)
            .into_iter()
            .map(|o| SchoolYearOption {
                label: o.label,
                start: o.start.to_string(),
                end: o.end.to_string(),
                second_half_start: o.second_half_start.to_string(),
                holidays_known: o.holidays_known,
            })
            .collect())
    }

    /// Vorschlag für das Schuljahr nach `school_year_id` (Bezeichnung, Beginn, Ende, 2. Halbjahr).
    pub fn next_school_year_suggestion(
        &self,
        school_year_id: String,
    ) -> Result<NextSchoolYear, NokusError> {
        let y = find_year(&*self.lock()?, id(&school_year_id)?)?;
        let (label, start, end, second) = setup::next_school_year(&y);
        Ok(NextSchoolYear {
            label,
            start: start.to_string(),
            end: end.to_string(),
            second_half_start: second.to_string(),
            land: y.land,
        })
    }

    /// Legt ein Schuljahr samt Halbjahresgrenze an (jedes Jahr neu festzulegen).
    pub fn create_school_year(
        &self,
        label: String,
        start: String,
        end: String,
        second_half_start: String,
        land: String,
    ) -> Result<SchoolYearInfo, NokusError> {
        let (s, e, h) = (date(&start)?, date(&end)?, date(&second_half_start)?);
        if e <= s {
            return Err(invalid("Das Schuljahresende liegt vor dem Beginn."));
        }
        // vor dem Anlegen prüfen: sonst stünde das Jahr ohne Halbjahre da, und ein zweiter
        // Versuch scheiterte am schon vorhandenen Namen
        if h <= s || h > e {
            return Err(invalid("Das 2. Halbjahr muss im Schuljahr beginnen."));
        }
        let mut store = self.lock()?;
        let label = label.trim().to_string();
        if label.is_empty() {
            return Err(invalid("Bitte einen Namen für das Schuljahr angeben."));
        }
        if let Some(old) = store.school_years()?.into_iter().find(|y| y.label == label) {
            // Rest eines früher abgebrochenen Anlegens (Jahr ohne Halbjahre): zu Ende führen
            if store.second_half_start(old.id)?.is_none() {
                let y = store.update_school_year(old.id, &label, s, e, Some(h))?;
                return Ok(y.into());
            }
            return Err(invalid(format!("Ein Schuljahr „{label}“ gibt es schon.")));
        }
        let y = store.create_school_year(&label, s, e, &land)?;
        store.set_half_years(&y, h)?;
        Ok(y.into())
    }

    /// Beginn des 2. Halbjahres eines Schuljahres (zum Vorbelegen beim Korrigieren).
    pub fn second_half_start(&self, school_year_id: String) -> Result<Option<String>, NokusError> {
        Ok(self
            .lock()?
            .second_half_start(id(&school_year_id)?)?
            .map(|d| d.to_string()))
    }

    /// Schuljahr korrigieren: Name, erster und letzter Schultag, Beginn des 2. Halbjahres.
    /// Die Stunden werden danach abgeglichen; Ferien und Feiertage lädt man bei geändertem
    /// Zeitraum unter „Ferien und freie Tage“ neu.
    pub fn update_school_year(
        &self,
        school_year_id: String,
        label: String,
        start: String,
        end: String,
        second_half_start: String,
    ) -> Result<SchoolYearInfo, NokusError> {
        let (s, e, h) = (date(&start)?, date(&end)?, date(&second_half_start)?);
        let mut store = self.lock()?;
        let y = store.update_school_year(id(&school_year_id)?, &label, s, e, Some(h))?;
        store.apply_schedule(&y, y.start)?;
        Ok(y.into())
    }

    /// Importiert Ferien aus der ics-Datei des Ministeriums. Gibt die Anzahl der Ferienabschnitte zurück.
    pub fn import_holidays(
        &self,
        school_year_id: String,
        ics_text: String,
    ) -> Result<u32, NokusError> {
        let y = id(&school_year_id)?;
        // Datei lesen, bevor die Datenbank gesperrt wird: Ein Fehler beim Lesen soll die Sperre
        // nicht berühren (Sicherheitsprüfung 14.12.2026)
        let parsed = import::holidays_from_ics(&ical::parse(&ics_text)?);
        let mut store = self.lock()?;
        let year = find_year(&store, y)?;
        // Nur Ferien, die das Schuljahr berühren; ersetzt bisher gespeicherte Ferien
        let holidays: Vec<_> = parsed
            .into_iter()
            .filter(|h| h.end >= year.start && h.start <= year.end)
            .collect();
        if holidays.is_empty() {
            return Err(invalid(
                "In der Datei stehen keine Ferien für dieses Schuljahr.",
            ));
        }
        store.remove_exceptions(y, &[ExceptionKind::Holiday], &[])?;
        store.add_exceptions(y, &holidays, "ics")?;
        store.apply_schedule(&year, year.start)?;
        Ok(holidays.len() as u32)
    }

    /// Lädt Ferien (Ferienordnung NRW, in der App hinterlegt) und gesetzliche Feiertage
    /// für das Schuljahr. Ersetzt bisher gespeicherte Ferien und Feiertage, gleicht die Stunden ab.
    pub fn load_official_calendar(
        &self,
        school_year_id: String,
    ) -> Result<CalendarSummary, NokusError> {
        let y = id(&school_year_id)?;
        let mut store = self.lock()?;
        let year = find_year(&store, y)?;
        let land = laender::code(&year.land);
        // ohne Bundesland: nur die amtlich geladenen Termine entfernen, selbst eingetragene
        // Ferien und Feiertage bleiben
        if land == laender::OHNE_LAND {
            store.remove_official_exceptions(y)?;
            store.apply_schedule(&year, year.start)?;
            return Ok(CalendarSummary {
                holidays: 0,
                public_holidays: 0,
                holidays_available: false,
                land_name: laender::name(&land).to_string(),
            });
        }
        let holidays = laender::holidays(&land, year.start, year.end);
        let public = laender::public_holidays(&land, year.start, year.end);
        let (src_h, src_p) = if land == "NW" {
            ("nrw".to_string(), "ftg-nrw".to_string())
        } else {
            (
                format!("ferien-{}", land.to_lowercase()),
                format!("ftg-{}", land.to_lowercase()),
            )
        };
        let mut kinds = vec![ExceptionKind::PublicHoliday];
        if holidays.is_some() {
            kinds.push(ExceptionKind::Holiday);
        }
        store.remove_exceptions(y, &kinds, &[])?;
        if let Some(h) = &holidays {
            store.add_exceptions(y, h, &src_h)?;
        }
        store.add_exceptions(y, &public, &src_p)?;
        store.apply_schedule(&year, year.start)?;
        Ok(CalendarSummary {
            holidays: holidays.as_ref().map_or(0, |h| h.len() as u32),
            public_holidays: public.len() as u32,
            holidays_available: holidays.is_some(),
            land_name: laender::name(&land).to_string(),
        })
    }

    /// Alle Bundesländer mit Stand der hinterlegten Daten.
    pub fn laender(&self) -> Result<Vec<LandInfo>, NokusError> {
        Ok(laender::laender()
            .into_iter()
            .map(|l| LandInfo {
                code: l.code,
                name: l.name,
                legal_checked: l.legal_checked,
                holiday_years: l.holiday_years,
            })
            .collect())
    }

    /// Bundesland des Schuljahres setzen und Ferien und Feiertage dafür neu laden.
    pub fn set_school_year_land(
        &self,
        school_year_id: String,
        land: String,
    ) -> Result<CalendarSummary, NokusError> {
        self.lock()?
            .set_school_year_land(id(&school_year_id)?, &land)?;
        self.load_official_calendar(school_year_id)
    }

    /// Vorschläge für bewegliche Ferientage (Rosenmontag, Freitage nach Himmelfahrt und
    /// Fronleichnam), ohne Tage, die schon schulfrei oder eingetragen sind.
    pub fn movable_day_suggestions(
        &self,
        school_year_id: String,
    ) -> Result<Vec<FreeDayProposal>, NokusError> {
        let y = id(&school_year_id)?;
        let store = self.lock()?;
        let year = find_year(&store, y)?;
        let existing = store.exceptions(y)?;
        Ok(
            laender::movable_day_suggestions(&year.land, year.start, year.end, &existing)
                .into_iter()
                .map(|(d, label)| FreeDayProposal {
                    day: d.to_string(),
                    label,
                })
                .collect(),
        )
    }

    /// Alle Kalendereinträge des Schuljahres (Ferien, Feiertage, freie Tage, Ereignisse).
    pub fn calendar_entries(
        &self,
        school_year_id: String,
    ) -> Result<Vec<CalendarEntryInfo>, NokusError> {
        Ok(self
            .lock()?
            .exceptions(id(&school_year_id)?)?
            .into_iter()
            .map(|e| CalendarEntryInfo {
                id: e.id.to_string(),
                kind: match e.kind {
                    ExceptionKind::Holiday => "holiday",
                    ExceptionKind::PublicHoliday => "public_holiday",
                    ExceptionKind::MovableDay => "movable_day",
                    ExceptionKind::PedagogicalDay => "pedagogical_day",
                    ExceptionKind::Event => "event",
                }
                .to_string(),
                start: e.start.to_string(),
                end: e.end.to_string(),
                label: e.label,
            })
            .collect())
    }

    /// Entfernt einen Kalendereintrag und gleicht die Stunden ab.
    pub fn remove_calendar_entry(
        &self,
        school_year_id: String,
        entry_id: String,
    ) -> Result<(), NokusError> {
        let y = id(&school_year_id)?;
        let mut store = self.lock()?;
        let year = find_year(&store, y)?;
        store.remove_exceptions(y, &[], &[id(&entry_id)?])?;
        store.apply_schedule(&year, year.start)?;
        Ok(())
    }

    /// Gespeicherte Stundenpläne (jüngster zuletzt) mit Gültigkeitsbeginn und Slots.
    pub fn timetables(&self, school_year_id: String) -> Result<Vec<TimetableInfo>, NokusError> {
        let y = id(&school_year_id)?;
        let store = self.lock()?;
        let courses = store.courses(y)?;
        Ok(store
            .timetable_versions(y)?
            .into_iter()
            .map(|v| TimetableInfo {
                valid_from: v.valid_from.to_string(),
                slots: v
                    .slots
                    .into_iter()
                    .map(|s| SlotAssignment {
                        course_label: courses
                            .iter()
                            .find(|c| c.id == s.course_id)
                            .map(|c| c.label.clone())
                            .unwrap_or_default(),
                        weekday: s.weekday.number_days_from_monday(),
                        start: hm(&s.start),
                        end: hm(&s.end),
                        periods: s.periods.into_iter().map(u32::from).collect(),
                        pattern: pattern_str(s.pattern),
                        room: s.room,
                    })
                    .collect(),
            })
            .collect())
    }

    /// Trägt Ferien (Zeitraum) oder einen Feiertag von Hand ein, etwa ohne Bundesland oder wenn
    /// die Ferienordnung fehlt. Bleibt beim Neuladen der amtlichen Termine ohne Bundesland erhalten.
    pub fn add_holiday_range(
        &self,
        school_year_id: String,
        start: String,
        end: String,
        label: String,
        public_holiday: bool,
    ) -> Result<(), NokusError> {
        let (s, e) = (date(&start)?, date(&end)?);
        if e < s {
            return Err(invalid("Das Ende liegt vor dem Beginn."));
        }
        let y = id(&school_year_id)?;
        let mut store = self.lock()?;
        let year = find_year(&store, y)?;
        if e < year.start || s > year.end {
            return Err(invalid("Der Zeitraum liegt nicht im Schuljahr."));
        }
        let label = label.trim();
        let label = if label.is_empty() {
            if public_holiday { "Feiertag" } else { "Ferien" }.to_string()
        } else {
            label.to_string()
        };
        let kind = if public_holiday {
            ExceptionKind::PublicHoliday
        } else {
            ExceptionKind::Holiday
        };
        store.add_exceptions(
            y,
            &[nokus_core::calendar::CalendarException {
                id: nokus_core::syncmeta::stable_id(&format!("manual|{y}|{kind:?}|{s}|{e}")),
                kind,
                start: s,
                end: e,
                label,
                course_ids: vec![],
            }],
            "manual",
        )?;
        store.apply_schedule(&year, year.start)?;
        Ok(())
    }

    /// Ergänzt einen beweglichen Ferientag oder pädagogischen Tag.
    pub fn add_free_day(
        &self,
        school_year_id: String,
        day: String,
        label: String,
        pedagogical: bool,
    ) -> Result<(), NokusError> {
        let d = date(&day)?;
        let kind = if pedagogical {
            nokus_core::calendar::ExceptionKind::PedagogicalDay
        } else {
            nokus_core::calendar::ExceptionKind::MovableDay
        };
        let y = id(&school_year_id)?;
        let mut store = self.lock()?;
        let year = find_year(&store, y)?;
        if d < year.start || d > year.end {
            return Err(invalid("Der Tag liegt nicht im Schuljahr."));
        }
        store.add_exceptions(
            y,
            &[nokus_core::calendar::CalendarException {
                id: nokus_core::syncmeta::stable_id(&format!("free_day|{y}|{d}")),
                kind,
                start: d,
                end: d,
                label,
                course_ids: vec![],
            }],
            "manual",
        )?;
        store.apply_schedule(&year, year.start)?;
        Ok(())
    }

    pub fn courses(&self, school_year_id: String) -> Result<Vec<CourseInfo>, NokusError> {
        Ok(self
            .lock()?
            .courses(id(&school_year_id)?)?
            .into_iter()
            .map(|c| CourseInfo {
                id: c.id.to_string(),
                label: c.label,
                code_prefix: c.code_prefix,
            })
            .collect())
    }

    /// Speichert den bestätigten Stundenplan (ab `valid_from`), legt fehlende Lerngruppen an
    /// und erzeugt bzw. gleicht die Stunden bis Schuljahresende ab.
    pub fn apply_timetable(
        &self,
        school_year_id: String,
        valid_from: String,
        assignments: Vec<SlotAssignment>,
    ) -> Result<ScheduleSummary, NokusError> {
        let y = id(&school_year_id)?;
        let from = date(&valid_from)?;
        let mut store = self.lock()?;
        let year = find_year(&store, y)?;
        let mut courses = store.courses(y)?;
        let mut slots = Vec::new();
        for a in assignments {
            let label = a.course_label.trim();
            if label.is_empty() {
                return Err(invalid("Jeder Termin braucht eine Lerngruppe."));
            }
            let course = match courses.iter().find(|c| c.label == label) {
                Some(c) => c.id,
                None => {
                    let c = store.create_course(y, label, "", "", "")?;
                    let id = c.id;
                    courses.push(c);
                    id
                }
            };
            slots.push(Slot {
                id: Uuid::now_v7(),
                course_id: course,
                weekday: weekday(a.weekday)?,
                start: time_of(&a.start)?,
                end: time_of(&a.end)?,
                periods: a
                    .periods
                    .iter()
                    .map(|p| u8::try_from(*p).map_err(|_| invalid("Ungültige Stundennummer.")))
                    .collect::<Result<_, _>>()?,
                pattern: pattern_from(&a.pattern)?,
                room: a.room,
            });
        }
        store.save_timetable(y, from, &slots, "ical")?;
        let s = store.apply_schedule(&year, from)?;
        Ok(ScheduleSummary {
            added: s.added,
            kept: s.kept,
            removed: s.removed,
            to_review: s.to_review,
        })
    }

    /// Nimmt bestätigte Namen in eine Lerngruppe auf. Gibt die Zahl neuer Personen zurück.
    pub fn add_members(
        &self,
        course_id: String,
        names: Vec<NameProposal>,
        valid_from: String,
    ) -> Result<u32, NokusError> {
        let names: Vec<NameCandidate> = names
            .into_iter()
            .map(|n| NameCandidate {
                last_name: n.last_name,
                first_name: n.first_name,
                line: n.line as usize,
                notes: n.notes,
            })
            .collect();
        Ok(self
            .lock()?
            .add_members(id(&course_id)?, &names, date(&valid_from)?)?)
    }

    /// Übernimmt die Personen einer Noten42-Datei in eine Lerngruppe.
    /// Gespeichert werden Name, Vorname, die Noten42-ID (zum Abgleich) und – nur wenn
    /// `take_gender` – das Geschlecht. Gibt die Zahl neuer Personen zurück.
    pub fn import_noten42(
        &self,
        course_id: String,
        data: Vec<u8>,
        take_gender: bool,
        valid_from: String,
    ) -> Result<u32, NokusError> {
        let f = nokus_core::noten42::parse(&data).map_err(|e| invalid(e.to_string()))?;
        let people: Vec<setup::ImportPerson> = f
            .students
            .into_iter()
            .map(|s| setup::ImportPerson {
                last_name: s.last_name,
                first_name: s.first_name,
                gender: if take_gender { s.gender } else { String::new() },
                source_ref: format!("noten42:{}", s.internal_id),
            })
            .collect();
        Ok(self
            .lock()?
            .add_people(id(&course_id)?, &people, date(&valid_from)?)?)
    }

    pub fn members(&self, course_id: String, on: String) -> Result<Vec<MemberInfo>, NokusError> {
        Ok(self
            .lock()?
            .members(id(&course_id)?, date(&on)?)?
            .into_iter()
            .map(|m| MemberInfo {
                person_id: m.person_id.to_string(),
                last_name: m.last_name,
                first_name: m.first_name,
            })
            .collect())
    }

    pub fn lessons_on(&self, day: String) -> Result<Vec<LessonInfo>, NokusError> {
        let store = self.lock()?;
        store
            .lessons_on(date(&day)?)?
            .into_iter()
            .map(|l| {
                let marks = store.lesson_marks(l.id)?;
                let mut info = lesson_info(l);
                info.impressions = marks.impressions;
                info.absent = marks.absent;
                info.assessments = marks.assessments;
                Ok(info)
            })
            .collect()
    }

    // ------------------------------------------------------------ Unterricht (M2)

    /// Lädt eine Stunde mit allen Personen, Einträgen, Sitzplätzen und Verlauf.
    pub fn roster(&self, lesson_id: String) -> Result<RosterInfo, NokusError> {
        let r = self.lock()?.roster(id(&lesson_id)?)?;
        Ok(roster_info(r))
    }

    /// Anwesenheit weiterschalten. Gibt ein Rückgängig-Zeichen zurück.
    pub fn cycle_attendance(
        &self,
        lesson_id: String,
        person_id: String,
        late_minutes: u32,
    ) -> Result<String, NokusError> {
        let u = self
            .lock()?
            .cycle_attendance(id(&lesson_id)?, id(&person_id)?, late_minutes)?;
        undo_token(&u)
    }

    /// Verspätung in Minuten setzen (macht die Person zu „verspätet“). Rückgängig-Zeichen.
    pub fn set_late_minutes(
        &self,
        lesson_id: String,
        person_id: String,
        minutes: u32,
    ) -> Result<String, NokusError> {
        let u = self
            .lock()?
            .set_late_minutes(id(&lesson_id)?, id(&person_id)?, minutes)?;
        undo_token(&u)
    }

    /// Eindruck setzen (`value` = "++", "+", "o", "-", "--") oder mit `None` entfernen.
    pub fn set_impression(
        &self,
        lesson_id: String,
        person_id: String,
        value: Option<String>,
        comment: Option<String>,
    ) -> Result<String, NokusError> {
        let u = self.lock()?.set_impression(
            id(&lesson_id)?,
            id(&person_id)?,
            value.as_deref(),
            comment.as_deref(),
        )?;
        undo_token(&u)
    }

    /// Schnellmarkierung umschalten (`kind` = "homework_missing" oder "material_missing").
    pub fn toggle_mark(
        &self,
        lesson_id: String,
        person_id: String,
        kind: String,
    ) -> Result<String, NokusError> {
        let u = self
            .lock()?
            .toggle_mark(id(&lesson_id)?, id(&person_id)?, &kind)?;
        undo_token(&u)
    }

    /// Macht eine Eingabe anhand ihres Rückgängig-Zeichens rückgängig.
    pub fn undo(&self, token: String) -> Result<(), NokusError> {
        let u: teaching::Undo = serde_json::from_str(&token)
            .map_err(|_| invalid("Rückgängig nicht möglich (unbekanntes Zeichen)."))?;
        Ok(self.lock()?.undo(&u)?)
    }

    /// Wer heute in einer früheren Stunde fehlte und hier noch ohne Eintrag ist (Vorschlag
    /// „Hier auch?“; die App trägt nichts selbst ein).
    pub fn absent_earlier_today(
        &self,
        lesson_id: String,
    ) -> Result<Vec<EarlierAbsenceInfo>, NokusError> {
        let v = self.lock()?.absent_earlier_today(id(&lesson_id)?)?;
        Ok(v.into_iter()
            .map(|a| EarlierAbsenceInfo {
                person_id: a.person_id.to_string(),
                last_name: a.last_name,
                first_name: a.first_name,
                periods: a.periods,
                courses: a.courses,
            })
            .collect())
    }

    /// Nächste anwesende Person ohne Eindruck nach `after_person_id` (mit Umlauf).
    pub fn next_person(
        &self,
        lesson_id: String,
        after_person_id: Option<String>,
        seat_order: bool,
    ) -> Result<Option<String>, NokusError> {
        let store = self.lock()?;
        let roster = store.roster(id(&lesson_id)?)?;
        let after = after_person_id.as_deref().map(id).transpose()?;
        let order = if seat_order {
            teaching::Order::Seats
        } else {
            teaching::Order::List
        };
        Ok(teaching::next_person(&roster, after, order).map(|p| p.to_string()))
    }

    /// Person auf einen Sitzplatz setzen (tauscht mit einer dort sitzenden Person).
    pub fn move_seat(
        &self,
        course_id: String,
        person_id: String,
        col: u32,
        row: u32,
        on: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .move_seat(id(&course_id)?, id(&person_id)?, col, row, date(&on)?)?)
    }

    /// Status einer Stunde ändern: "planned", "cancelled", "moved", "special".
    pub fn set_lesson_status(
        &self,
        lesson_id: String,
        status: String,
        note: Option<String>,
    ) -> Result<(), NokusError> {
        let s = match status.as_str() {
            "planned" => LessonStatus::Planned,
            "cancelled" => LessonStatus::Cancelled,
            "moved" => LessonStatus::Moved,
            "special" => LessonStatus::Special,
            "held" => LessonStatus::Held,
            _ => return Err(invalid("Unbekannter Status.")),
        };
        Ok(self
            .lock()?
            .set_lesson_status(id(&lesson_id)?, s, note.as_deref())?)
    }

    // ------------------------------------------------------------ WebUntis-Abgleich

    /// Vergleicht die Stunden ab `today` mit dem aktuellen WebUntis-Kalender.
    pub fn check_webuntis(
        &self,
        ics_text: String,
        today: String,
    ) -> Result<Vec<DeviationInfo>, NokusError> {
        let events = ical::parse(&ics_text)?;
        Ok(self
            .lock()?
            .compare_webuntis(&events, date(&today)?)?
            .into_iter()
            .map(|d| DeviationInfo {
                key: d.key,
                kind: match d.kind {
                    DeviationKind::Missing => "missing",
                    DeviationKind::Back => "back",
                    DeviationKind::Room => "room",
                    DeviationKind::Extra => "extra",
                }
                .to_string(),
                date: d.date.to_string(),
                start: hm(&d.start),
                end: hm(&d.end),
                lesson_id: d.lesson_id.map(|i| i.to_string()),
                title: d.title,
                room: d.room,
                detail: d.detail,
            })
            .collect())
    }

    /// Blendet eine Abweichung dauerhaft aus.
    pub fn dismiss_deviation(&self, key: String) -> Result<(), NokusError> {
        Ok(self.lock()?.dismiss_deviation(&key)?)
    }

    /// Ändert den Raum einer einzelnen Stunde.
    pub fn set_lesson_room(&self, lesson_id: String, room: String) -> Result<(), NokusError> {
        Ok(self.lock()?.set_lesson_room(id(&lesson_id)?, &room)?)
    }

    /// Zusatz- oder Nachholstunde anlegen; gibt die Kennung zurück.
    #[allow(clippy::too_many_arguments)]
    pub fn add_lesson(
        &self,
        course_id: String,
        day: String,
        start: String,
        end: String,
        periods: Vec<u32>,
        room: String,
        note: Option<String>,
    ) -> Result<String, NokusError> {
        let periods = periods
            .iter()
            .map(|p| u8::try_from(*p).map_err(|_| invalid("Ungültige Stundennummer.")))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self
            .lock()?
            .add_lesson(
                id(&course_id)?,
                date(&day)?,
                time_of(&start)?,
                time_of(&end)?,
                &periods,
                &room,
                note.as_deref(),
            )?
            .to_string())
    }

    /// Stunde mit ihren Einträgen auf einen anderen Termin verlegen; gibt die neue Stunde zurück.
    pub fn move_lesson(
        &self,
        lesson_id: String,
        day: String,
        start: String,
        end: String,
    ) -> Result<String, NokusError> {
        Ok(self
            .lock()?
            .move_lesson(
                id(&lesson_id)?,
                date(&day)?,
                time_of(&start)?,
                time_of(&end)?,
            )?
            .to_string())
    }

    /// Zusatzstunde ohne Einträge löschen.
    pub fn delete_lesson(&self, lesson_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.delete_lesson(id(&lesson_id)?)?)
    }
}

/// Eine Abweichung zwischen gespeicherten Stunden und WebUntis.
/// `kind`: "missing" (entfällt?), "back" (findet wieder statt?), "room", "extra" (Zusatztermin)
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DeviationInfo {
    pub key: String,
    pub kind: String,
    pub date: String,
    pub start: String,
    pub end: String,
    pub lesson_id: Option<String>,
    pub title: String,
    pub room: String,
    pub detail: String,
}

/// Person, die heute schon in einer früheren Stunde fehlte.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct EarlierAbsenceInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    /// Unterrichtsstunden, in denen die Person heute schon fehlte (z. B. [1, 2])
    pub periods: Vec<u8>,
    /// Lerngruppen dieser Stunden
    pub courses: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct RosterEntryInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    /// "present", "absent", "late"
    pub attendance: String,
    pub late_minutes: u32,
    pub impression: Option<String>,
    pub comment: String,
    pub marks: Vec<String>,
    pub seat_col: u32,
    pub seat_row: u32,
    /// Eindrücke der bisherigen Stunden im Halbjahr ("" = kein Eindruck), letzte = diese Stunde
    pub history: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct RosterInfo {
    pub lesson: LessonInfo,
    pub entries: Vec<RosterEntryInfo>,
}

fn lesson_info(l: setup::Lesson) -> LessonInfo {
    LessonInfo {
        id: l.id.to_string(),
        course_id: l.course_id.to_string(),
        course_label: l.course_label,
        date: l.date.to_string(),
        start: hm(&l.start),
        end: hm(&l.end),
        periods: l.periods.into_iter().map(u32::from).collect(),
        room: l.room,
        status: status_str(l.status),
        status_note: l.status_note,
        topic: l.topic,
        impressions: 0,
        absent: 0,
        assessments: vec![],
    }
}

fn roster_info(r: teaching::Roster) -> RosterInfo {
    RosterInfo {
        lesson: lesson_info(r.lesson),
        entries: r
            .entries
            .into_iter()
            .map(|e| RosterEntryInfo {
                person_id: e.person_id.to_string(),
                last_name: e.last_name,
                first_name: e.first_name,
                attendance: e.attendance.as_str().into(),
                late_minutes: e.late_minutes,
                impression: e.impression,
                comment: e.comment,
                marks: e.marks,
                seat_col: e.seat_col,
                seat_row: e.seat_row,
                history: e
                    .history
                    .into_iter()
                    .map(|h| h.unwrap_or_default())
                    .collect(),
            })
            .collect(),
    }
}

fn undo_token(u: &teaching::Undo) -> Result<String, NokusError> {
    serde_json::to_string(u).map_err(|e| NokusError::Storage {
        message: e.to_string(),
    })
}

// ---------------------------------------------------------------- Notenbuch (M3)

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct GradeNodeInfo {
    pub id: String,
    pub parent: Option<String>,
    pub label: String,
    pub weight: f64,
    /// "mean", "mean_drop_worst"
    pub method: String,
    /// "group", "impressions", "assessments"
    pub kind: String,
    /// Gewicht durch Vorschrift festgelegt
    pub locked: bool,
    pub position: u32,
    /// eigene Farbe (Index der Palette, -1 = keine)
    pub color: i64,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct AssessmentInfo {
    pub id: String,
    pub node_id: String,
    pub label: String,
    pub date: String,
    /// "grades_tendency", "points", "percent"
    pub scale: String,
    pub counts: bool,
    /// eigene Farbe (-1 = die des Bereichs)
    pub color: i64,
    /// angezeigte Farbe: eigene oder geerbte (-1 = keine)
    pub shown_color: i64,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ScoreInfo {
    pub assessment_id: String,
    pub raw: String,
    /// "value", "makeup_pending", "exempt"
    pub status: String,
    /// Bei Leistungen in Prozent: errechnete Note mit Tendenz (Notenschlüssel)
    pub percent_grade: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct NodeValueInfo {
    pub node_id: String,
    /// Anzeige („2,17“ bzw. „10,5 P“), leer ohne Wert
    pub display: Option<String>,
    /// Note dazu („2+“ bzw. „11“), leer ohne Wert
    pub grade: Option<String>,
    pub uncertain: bool,
}

/// Ein Bereich in „So wurde gerechnet“ (Aufstellung, 13.12.2026)
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct BreakdownRowInfo {
    pub node_id: String,
    pub label: String,
    pub depth: u32,
    pub group: bool,
    /// eingestelltes Gewicht in Prozent
    pub weight: f64,
    /// tatsächlicher Anteil auf seiner Ebene, leer: zählt (noch) nicht
    pub share: Option<f64>,
    /// Anteil an der Gesamtnote, leer: zählt (noch) nicht
    pub total_share: Option<f64>,
    /// „1,67“ bzw. „11,0 P“
    pub display: Option<String>,
    /// „2+“ bzw. „11“
    pub grade: Option<String>,
    /// von Hand gesetzte Teilnote
    pub fixed: Option<String>,
    pub detail: Option<String>,
    pub items: Vec<BreakdownItemInfo>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct BreakdownItemInfo {
    pub label: String,
    pub display: Option<String>,
    pub counts: bool,
    pub note: Option<String>,
}

fn breakdown_info(rows: &[grades::BreakdownRow], scale: grades::Scale) -> Vec<BreakdownRowInfo> {
    rows.iter()
        .map(|r| BreakdownRowInfo {
            node_id: r.node.to_string(),
            label: r.label.clone(),
            depth: r.depth,
            group: r.group,
            weight: r.weight,
            share: r.share,
            total_share: r.total_share,
            display: r.value.map(|v| grade_display(v, scale)),
            grade: r.value.map(|v| grade_label(v, scale)),
            fixed: r.fixed.clone(),
            detail: r.detail.clone(),
            items: r
                .items
                .iter()
                .map(|i| BreakdownItemInfo {
                    label: i.label.clone(),
                    display: i.value.map(|v| grade_display(v, scale)),
                    counts: i.counts,
                    note: i.note.clone(),
                })
                .collect(),
        })
        .collect()
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct GradeRowInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    pub impressions: Vec<String>,
    pub impression_display: Option<String>,
    /// Note zum Eindruckswert („2+“ bzw. „11“)
    pub impression_grade: Option<String>,
    pub impressions_below_threshold: bool,
    pub scores: Vec<ScoreInfo>,
    pub node_values: Vec<NodeValueInfo>,
    /// Gesamtwert als Anzeige („2,17“ / „10,5 P“)
    pub total_display: Option<String>,
    pub proposal: Option<String>,
    /// Grenzfall: die andere Stufe
    pub proposal_alternative: Option<String>,
    pub uncertain: bool,
    /// „So wurde gerechnet“
    pub explanation: Vec<String>,
    /// „So wurde gerechnet“ als Aufstellung für die Ansicht
    #[serde(default)]
    pub breakdown: Vec<BreakdownRowInfo>,
    /// Hinweise in ganzen Sätzen
    #[serde(default)]
    pub breakdown_notes: Vec<String>,
    pub set_grade: Option<String>,
    /// Gesetzte Teilnoten (SoMi je Quartal und Halbjahr)
    pub part_grades: Vec<PartGradeInfo>,
    /// Quartalsrückmeldung gegeben am (Oberstufe)
    pub feedback_given: Option<String>,
    /// Im Halbjahr ausgetreten (letzter Tag): bleibt bis zum Notenschluss in der Liste
    #[serde(default)]
    pub left: Option<String>,
    /// Im Halbjahr dazugekommen (erster Tag): frühere Leistungen sind nicht fällig
    #[serde(default)]
    pub joined: Option<String>,
    /// In diesem Halbjahr nicht benotet (Gast, Austausch)
    #[serde(default)]
    pub ungraded: bool,
    /// Vor dem Notenschluss in diese Lerngruppe gewechselt: hier keine Note nötig
    #[serde(default)]
    pub moved_to: Option<String>,
    /// mündlich: ohne Klausuren
    #[serde(default)]
    pub oral: bool,
    /// Pausen im Halbjahr: Leistungen darin sind nicht fällig
    #[serde(default)]
    pub pauses: Vec<DateRangeInfo>,
    /// Vorher im Halbjahr in anderen Lerngruppen (Kurswechsel): Noten zum Nachsehen
    #[serde(default)]
    pub earlier: Vec<EarlierInfo>,
}

/// Klausur mit ihrer Noten42-Spalte.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct KlausurSlotInfo {
    pub assessment_id: String,
    pub label: String,
    /// gewählt: 0 = nach Datum, 1 = K1, 2 = K2, 3 = keine
    pub chosen: u8,
    /// tatsächlich: 1 = K1, 2 = K2, None = wird nicht geschrieben
    pub slot: Option<u8>,
}

/// Zurückgestellte Löschung.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct RetentionHoldInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    pub until: String,
    pub reason: String,
    pub expired: bool,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CurveInfo {
    /// "linear", "teachertool" oder "custom"
    pub kind: String,
    pub dampen_outliers: bool,
    pub develop: bool,
    pub min_count: u32,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct GradeBookInfo {
    pub course_id: String,
    pub half: u8,
    /// 0 = Halbjahr, 1/2 = Quartal
    pub part: u8,
    pub start: String,
    pub end: String,
    pub template: String,
    pub scale: String,
    pub curve: CurveInfo,
    pub nodes: Vec<GradeNodeInfo>,
    pub assessments: Vec<AssessmentInfo>,
    pub rows: Vec<GradeRowInfo>,
    /// Stellen gelöschter Personen (ausgegraute Zeilen), aufsteigend ab 0
    pub gaps: Vec<u32>,
    /// Lerngruppe in NRW: nur dort Noten42 und die Teilnoten SoMi/KG
    pub nrw: bool,
    /// Kursdurchschnitt der gerechneten Werte („2,74“ bzw. „9,8 P“), nur zur Übersicht
    pub mean_display: Option<String>,
    /// Personen mit gerechnetem Wert / Personen, die eine Note brauchen
    pub mean_n: u32,
    pub mean_of: u32,
}

fn grade_display(v: f64, scale: grades::Scale) -> String {
    match scale {
        grades::Scale::Points => {
            format!("{:.1} P", (17.0 - 3.0 * v).clamp(0.0, 15.0)).replace('.', ",")
        }
        _ => format!("{v:.2}").replace('.', ","),
    }
}

/// Note zu einem Notenwert, wie der Vorschlag sie bildet: Drittelstufe („2+“), ganze Note („2“)
/// bzw. Punkte („11“).
fn grade_label(v: f64, scale: grades::Scale) -> String {
    match scale {
        grades::Scale::Points => grades::propose_points(v).label,
        grades::Scale::Grades => grades::propose_whole(v).label,
        _ => grades::propose_tendency(v).label,
    }
}

fn scale_of(s: &str) -> Result<grades::Scale, NokusError> {
    grades::Scale::parse(s).ok_or_else(|| invalid("Unbekannte Skala."))
}

#[uniffi::export]
impl NokusStore {
    /// Notenbuch einer Lerngruppe für ein Halbjahr (legt es beim ersten Öffnen nach Vorlage an).
    pub fn gradebook(
        &self,
        course_id: String,
        half: u8,
        part: u8,
        today: String,
    ) -> Result<GradeBookInfo, NokusError> {
        if !(1..=2).contains(&half) {
            return Err(invalid("Halbjahr 1 oder 2."));
        }
        let course = id(&course_id)?;
        let mut store = self.lock()?;
        let b = store.gradebook(course, half, part, date(&today)?)?;
        let parts = store.part_grades(course, half)?;
        let feedback = store.feedback_given(course, half)?;
        drop(store);
        let linear = grades::Curve::linear();
        let tt = grades::Curve::teachertool();
        let kind = if b.curve.values == linear.values {
            "linear"
        } else if b.curve.values == tt.values {
            "teachertool"
        } else {
            "custom"
        };
        Ok(GradeBookInfo {
            course_id: b.course.to_string(),
            half: b.half,
            part,
            start: b.start.to_string(),
            end: b.end.to_string(),
            template: b.template.as_str().into(),
            scale: b.scale.as_str().into(),
            curve: CurveInfo {
                kind: kind.into(),
                dampen_outliers: b.curve.dampen_outliers,
                develop: b.curve.develop,
                min_count: b.curve.min_count,
            },
            nodes: b
                .nodes
                .iter()
                .map(|n| GradeNodeInfo {
                    id: n.id.to_string(),
                    parent: n.parent.map(|p| p.to_string()),
                    label: n.label.clone(),
                    weight: n.weight,
                    method: match n.method {
                        grades::Method::Mean => "mean",
                        grades::Method::MeanDropWorst => "mean_drop_worst",
                    }
                    .into(),
                    kind: match n.kind {
                        grades::NodeKind::Group => "group",
                        grades::NodeKind::Impressions => "impressions",
                        grades::NodeKind::Assessments => "assessments",
                    }
                    .into(),
                    locked: n.locked,
                    position: n.position,
                    color: color_of(&b.colors.nodes, n.id),
                })
                .collect(),
            assessments: b
                .assessments
                .iter()
                .map(|(a, d)| AssessmentInfo {
                    id: a.id.to_string(),
                    node_id: a.node.to_string(),
                    label: a.label.clone(),
                    date: d.to_string(),
                    scale: a.scale.as_str().into(),
                    counts: a.counts,
                    color: color_of(&b.colors.assessments, a.id),
                    shown_color: color_of(&b.colors.columns, a.id),
                })
                .collect(),
            gaps: b.gaps.clone(),
            nrw: b.nrw,
            mean_display: b.mean.as_ref().map(|m| grade_display(m.value, b.scale)),
            mean_n: b.mean.as_ref().map_or(0, |m| m.n),
            mean_of: b.mean.as_ref().map_or(0, |m| m.of),
            rows: b
                .rows
                .into_iter()
                .map(|r| GradeRowInfo {
                    person_id: r.person_id.to_string(),
                    last_name: r.last_name,
                    first_name: r.first_name,
                    impression_display: r
                        .impression_result
                        .as_ref()
                        .map(|i| grade_display(i.value, b.scale)),
                    impression_grade: r
                        .impression_result
                        .as_ref()
                        .map(|i| grade_label(i.value, b.scale)),
                    impressions_below_threshold: r
                        .impression_result
                        .as_ref()
                        .is_some_and(|i| i.below_threshold),
                    impressions: r.impressions,
                    scores: r
                        .scores
                        .iter()
                        .map(|(a, (raw, st))| ScoreInfo {
                            assessment_id: a.to_string(),
                            percent_grade: r.percent_grades.get(a).cloned(),
                            raw: raw.clone(),
                            status: match st {
                                grades::ScoreStatus::Value => "value",
                                grades::ScoreStatus::MakeupPending => "makeup_pending",
                                grades::ScoreStatus::Exempt => "exempt",
                            }
                            .into(),
                        })
                        .collect(),
                    node_values: r
                        .evaluation
                        .nodes
                        .iter()
                        .map(|n| NodeValueInfo {
                            node_id: n.node.to_string(),
                            display: n.value.map(|v| grade_display(v, b.scale)),
                            grade: n.value.map(|v| grade_label(v, b.scale)),
                            uncertain: n.uncertain,
                        })
                        .collect(),
                    total_display: r.evaluation.value.map(|v| grade_display(v, b.scale)),
                    proposal: r.proposal.as_ref().map(|p| p.label.clone()),
                    proposal_alternative: r.proposal.as_ref().and_then(|p| p.alternative.clone()),
                    uncertain: r.evaluation.uncertain,
                    breakdown: breakdown_info(&r.evaluation.breakdown, b.scale),
                    breakdown_notes: r.evaluation.notes.clone(),
                    explanation: r.evaluation.explanation,
                    left: r.left.map(|d| d.to_string()),
                    joined: r.joined.map(|d| d.to_string()),
                    ungraded: r.ungraded,
                    moved_to: r.moved_to.clone(),
                    oral: r.oral,
                    pauses: ranges(r.pauses),
                    earlier: r
                        .earlier
                        .into_iter()
                        .map(|e| EarlierInfo {
                            course_id: e.course.to_string(),
                            course_label: e.course_label,
                            left: e.left.to_string(),
                            grade: e.grade,
                            entries: e
                                .entries
                                .into_iter()
                                .map(|(label, date, value)| EarlierEntryInfo {
                                    label,
                                    date: date.to_string(),
                                    value,
                                })
                                .collect(),
                        })
                        .collect(),
                    set_grade: r.set_grade,
                    feedback_given: feedback.get(&r.person_id).map(|d| d.to_string()),
                    part_grades: parts
                        .iter()
                        .filter(|((p, _), _)| *p == r.person_id)
                        .map(|((_, part), v)| PartGradeInfo {
                            part: part.clone(),
                            value: v.clone(),
                        })
                        .collect(),
                })
                .collect(),
        })
    }

    /// Neue Leistungsspalte. Gibt ihre ID zurück.
    pub fn add_assessment(
        &self,
        node_id: String,
        label: String,
        day: String,
        scale: String,
    ) -> Result<String, NokusError> {
        let label = label.trim();
        if label.is_empty() {
            return Err(invalid("Die Leistung braucht einen Namen."));
        }
        Ok(self
            .lock()?
            .add_assessment(id(&node_id)?, label, date(&day)?, scale_of(&scale)?)?
            .to_string())
    }

    pub fn update_assessment(
        &self,
        assessment_id: String,
        label: String,
        day: String,
        counts: bool,
    ) -> Result<(), NokusError> {
        Ok(self.lock()?.update_assessment(
            id(&assessment_id)?,
            label.trim(),
            date(&day)?,
            counts,
        )?)
    }

    pub fn delete_assessment(&self, assessment_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.delete_assessment(id(&assessment_id)?)?)
    }

    /// Farbe einer Leistung (Index der Palette 0–7, `None` = die des Bereichs).
    pub fn set_assessment_color(
        &self,
        assessment_id: String,
        color: Option<i64>,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_assessment_color(id(&assessment_id)?, color)?)
    }

    /// Farbe eines Bereichs als Vorgabe für seine Leistungen (`None` = keine).
    pub fn set_node_color(&self, node_id: String, color: Option<i64>) -> Result<(), NokusError> {
        Ok(self.lock()?.set_node_color(id(&node_id)?, color)?)
    }

    /// Wert setzen; `status`: "value", "makeup_pending" (nachschreiben), "exempt" (befreit).
    pub fn set_score(
        &self,
        assessment_id: String,
        person_id: String,
        raw: String,
        status: String,
    ) -> Result<(), NokusError> {
        let st = match status.as_str() {
            "value" => grades::ScoreStatus::Value,
            "makeup_pending" => grades::ScoreStatus::MakeupPending,
            "exempt" => grades::ScoreStatus::Exempt,
            _ => return Err(invalid("Unbekannter Status.")),
        };
        Ok(self
            .lock()?
            .set_score(id(&assessment_id)?, id(&person_id)?, &raw, st)?)
    }

    pub fn set_node_weight(&self, node_id: String, weight: f64) -> Result<(), NokusError> {
        Ok(self.lock()?.set_node_weight(id(&node_id)?, weight)?)
    }

    /// `method`: "mean" oder "mean_drop_worst"
    pub fn set_node_method(&self, node_id: String, method: String) -> Result<(), NokusError> {
        let m = match method.as_str() {
            "mean" => grades::Method::Mean,
            "mean_drop_worst" => grades::Method::MeanDropWorst,
            _ => return Err(invalid("Unbekannte Rechenart.")),
        };
        Ok(self.lock()?.set_node_method(id(&node_id)?, m)?)
    }

    /// Hinweis zu den Gewichten (z. B. Berlin: Klausuranteil nach Zahl der Klausuren).
    pub fn weights_hint(&self, course_id: String, half: u8) -> Result<Option<String>, NokusError> {
        Ok(self.lock()?.weights_hint(id(&course_id)?, half)?)
    }

    /// Kennlinie: `kind` "linear" oder "teachertool".
    pub fn set_curve(
        &self,
        course_id: String,
        half: u8,
        kind: String,
        dampen_outliers: bool,
        develop: bool,
        min_count: u32,
    ) -> Result<(), NokusError> {
        let mut c = match kind.as_str() {
            "teachertool" => grades::Curve::teachertool(),
            _ => grades::Curve::linear(),
        };
        c.dampen_outliers = dampen_outliers;
        c.develop = develop;
        c.min_count = min_count;
        Ok(self.lock()?.set_curve(id(&course_id)?, half, &c)?)
    }

    /// Ganze Noten ohne Tendenz (`true`) oder Noten mit Tendenz (`false`); nur bei Noten, nicht
    /// bei Punkten. Vorhandene Leistungen behalten ihre Skala.
    pub fn set_whole_grades(
        &self,
        course_id: String,
        half: u8,
        whole: bool,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_whole_grades(id(&course_id)?, half, whole)?)
    }

    /// Vorlage: "deutsch_sek1", "geschichte_sek1", "oberstufe_schriftlich", "oberstufe_muendlich"
    pub fn apply_template(
        &self,
        course_id: String,
        half: u8,
        template: String,
    ) -> Result<(), NokusError> {
        let t = grades::Template::parse(&template).ok_or_else(|| invalid("Unbekannte Vorlage."))?;
        Ok(self.lock()?.apply_template(id(&course_id)?, half, t)?)
    }

    /// Note setzen (nur die Lehrkraft); `None` entfernt sie.
    pub fn set_grade(
        &self,
        course_id: String,
        half: u8,
        person_id: String,
        value: Option<String>,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_grade(id(&course_id)?, half, id(&person_id)?, value.as_deref())?)
    }
}

// ---------------------------------------------------------------- Zeiträume, Ereignisse, Personen, Sitzplan

/// Halbjahre und Quartalsgrenzen (letzter Tag des 1. bzw. 3. Quartals).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PeriodsInfo {
    pub half1_start: String,
    pub half1_end: String,
    pub half2_start: String,
    pub half2_end: String,
    pub q1_end: Option<String>,
    pub q3_end: Option<String>,
    /// Weicht für diese Lerngruppe vom Schuljahr ab
    pub course_specific: bool,
}

fn periods_info(p: nokus_core::periods::Periods) -> PeriodsInfo {
    PeriodsInfo {
        half1_start: p.halves[0].0.to_string(),
        half1_end: p.halves[0].1.to_string(),
        half2_start: p.halves[1].0.to_string(),
        half2_end: p.halves[1].1.to_string(),
        q1_end: p.quarter_split.map(|q| q[0].to_string()),
        q3_end: p.quarter_split.map(|q| q[1].to_string()),
        course_specific: p.course_specific,
    }
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct MembershipInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    pub valid_from: String,
    /// Letzter Tag in der Lerngruppe; leer = noch dabei
    pub valid_to: Option<String>,
    /// Pausen dazwischen (gegangen und wiedergekommen)
    #[serde(default)]
    pub pauses: Vec<DateRangeInfo>,
}

/// Noten aus einer Lerngruppe, aus der eine Person im Halbjahr gewechselt ist.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct EarlierInfo {
    pub course_id: String,
    pub course_label: String,
    /// letzter Tag dort
    pub left: String,
    /// gesetzte Note, sonst der Vorschlag
    pub grade: Option<String>,
    pub entries: Vec<EarlierEntryInfo>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct EarlierEntryInfo {
    pub label: String,
    pub date: String,
    pub value: String,
}

/// Zeitraum mit erstem und letztem Tag (z. B. eine Pause in der Lerngruppe).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DateRangeInfo {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SeatLayoutInfo {
    pub cols: u32,
    pub rows: u32,
    /// "top" oder "bottom"
    pub board: String,
    /// "left", "center", "right"
    pub desk: String,
}

#[uniffi::export]
impl NokusStore {
    /// Wirksame Zeiträume einer Lerngruppe.
    pub fn periods(&self, course_id: String) -> Result<PeriodsInfo, NokusError> {
        Ok(periods_info(self.lock()?.periods_for(id(&course_id)?)?))
    }

    /// Zeiträume des Schuljahres (ohne Abweichungen einzelner Lerngruppen).
    pub fn school_periods(&self, school_year_id: String) -> Result<PeriodsInfo, NokusError> {
        Ok(periods_info(
            self.lock()?.school_periods(id(&school_year_id)?)?,
        ))
    }

    /// Zeiträume festlegen – für das Schuljahr (`course_id` leer) oder abweichend für eine
    /// Lerngruppe (z. B. Q2). Quartalsgrenzen optional (beide oder keine).
    #[allow(clippy::too_many_arguments)]
    pub fn set_periods(
        &self,
        school_year_id: String,
        course_id: Option<String>,
        half1_start: String,
        half1_end: String,
        half2_start: String,
        half2_end: String,
        q1_end: Option<String>,
        q3_end: Option<String>,
    ) -> Result<(), NokusError> {
        let split = match (q1_end, q3_end) {
            (Some(a), Some(b)) => Some([date(&a)?, date(&b)?]),
            (None, None) => None,
            _ => return Err(invalid("Beide Quartalsgrenzen angeben oder keine.")),
        };
        Ok(self.lock()?.set_periods(
            id(&school_year_id)?,
            course_id.map(|c| id(&c)).transpose()?,
            [
                (date(&half1_start)?, date(&half1_end)?),
                (date(&half2_start)?, date(&half2_end)?),
            ],
            split,
        )?)
    }

    pub fn clear_course_periods(&self, course_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.clear_course_periods(id(&course_id)?)?)
    }

    /// Zeitraum für einzelne Lerngruppen sperren (Fahrt, Praktikum, Exkursion): die Stunden darin entfallen.
    pub fn add_course_event(
        &self,
        school_year_id: String,
        course_ids: Vec<String>,
        start: String,
        end: String,
        label: String,
    ) -> Result<(), NokusError> {
        let y = id(&school_year_id)?;
        let (s, e) = (date(&start)?, date(&end)?);
        if e < s {
            return Err(invalid("Das Ende liegt vor dem Beginn."));
        }
        if course_ids.is_empty() {
            return Err(invalid("Mindestens eine Lerngruppe wählen."));
        }
        let ids = course_ids
            .iter()
            .map(|c| id(c))
            .collect::<Result<Vec<_>, _>>()?;
        let mut store = self.lock()?;
        let year = find_year(&store, y)?;
        store.add_exceptions(
            y,
            &[nokus_core::calendar::CalendarException {
                id: Uuid::now_v7(),
                kind: ExceptionKind::Event,
                start: s,
                end: e,
                label: label.trim().to_string(),
                course_ids: ids,
            }],
            "manual",
        )?;
        store.apply_schedule(&year, year.start)?;
        Ok(())
    }

    /// Alle Mitgliedschaften, auch beendete.
    pub fn memberships(&self, course_id: String) -> Result<Vec<MembershipInfo>, NokusError> {
        let store = self.lock()?;
        let course = id(&course_id)?;
        let mut pauses = store.pauses(course)?;
        Ok(store
            .memberships(course)?
            .into_iter()
            .map(|m| MembershipInfo {
                pauses: ranges(pauses.remove(&m.person_id).unwrap_or_default()),
                person_id: m.person_id.to_string(),
                last_name: m.last_name,
                first_name: m.first_name,
                valid_from: m.valid_from.to_string(),
                valid_to: m.valid_to.map(|d| d.to_string()),
            })
            .collect())
    }

    /// Kurswechsel, Teilung, Zusammenlegung: Personen wechseln ab `first_day` in eine andere
    /// Lerngruppe desselben Schuljahres und bleiben dieselbe Person. Rückgabe: Zahl.
    pub fn transfer_members(
        &self,
        from_course_id: String,
        to_course_id: String,
        person_ids: Vec<String>,
        first_day: String,
    ) -> Result<u32, NokusError> {
        let persons = person_ids
            .iter()
            .map(|p| id(p))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self.lock()?.transfer_members(
            id(&from_course_id)?,
            id(&to_course_id)?,
            &persons,
            date(&first_day)?,
        )?)
    }

    /// Ausgetretene Person ab `first_day` wieder eintragen; die Zeit dazwischen wird eine Pause.
    pub fn rejoin_membership(
        &self,
        course_id: String,
        person_id: String,
        first_day: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .rejoin_membership(id(&course_id)?, id(&person_id)?, date(&first_day)?)?)
    }

    /// Pause aufheben (falsch eingetragen).
    pub fn delete_pause(
        &self,
        course_id: String,
        person_id: String,
        start: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .delete_pause(id(&course_id)?, id(&person_id)?, date(&start)?)?)
    }

    /// Eine Person von Hand aufnehmen. Gibt 0 zurück, wenn sie schon dabei ist.
    pub fn add_person(
        &self,
        course_id: String,
        last_name: String,
        first_name: String,
        valid_from: String,
    ) -> Result<u32, NokusError> {
        if last_name.trim().is_empty() || first_name.trim().is_empty() {
            return Err(invalid("Vor- und Nachname angeben."));
        }
        Ok(self.lock()?.add_people(
            id(&course_id)?,
            &[setup::ImportPerson {
                last_name,
                first_name,
                gender: String::new(),
                source_ref: String::new(),
            }],
            date(&valid_from)?,
        )?)
    }

    /// Ersten Tag in der Lerngruppe korrigieren.
    pub fn start_membership(
        &self,
        course_id: String,
        person_id: String,
        first_day: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .start_membership(id(&course_id)?, id(&person_id)?, date(&first_day)?)?)
    }

    /// Hinweise zu den Halbjahren (z. B. Sachsen 12: eigene Grenze festlegen).
    pub fn period_hints(&self, school_year_id: String) -> Result<Vec<String>, NokusError> {
        Ok(self.lock()?.period_hints(id(&school_year_id)?)?)
    }

    /// Was sich an der Rechnung ändert, wenn die Lerngruppe so heißt (leer = nichts).
    pub fn rename_effects(
        &self,
        course_id: String,
        label: String,
    ) -> Result<Vec<String>, NokusError> {
        Ok(self.lock()?.rename_effects(id(&course_id)?, &label)?)
    }

    /// Was sich an der Rechnung der Lerngruppen ändert, wenn das Schuljahr dieses Land bekommt.
    pub fn land_change_effects(
        &self,
        school_year_id: String,
        land: String,
    ) -> Result<Vec<String>, NokusError> {
        Ok(self
            .lock()?
            .land_change_effects(id(&school_year_id)?, &land)?)
    }

    /// Lerngruppe umbenennen.
    pub fn rename_course(&self, course_id: String, label: String) -> Result<(), NokusError> {
        Ok(self.lock()?.rename_course(id(&course_id)?, &label)?)
    }

    /// Einträge einer Lerngruppe (0 = sie kann gelöscht werden).
    pub fn course_entry_count(&self, course_id: String) -> Result<i64, NokusError> {
        Ok(self.lock()?.course_entry_count(id(&course_id)?)?)
    }

    /// Leere Lerngruppe löschen (sonst Fehler).
    pub fn delete_course(&self, course_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.delete_course(id(&course_id)?)?)
    }

    /// Austragen ab einem Tag (`last_day` = letzter Tag); leer trägt wieder ein.
    pub fn end_membership(
        &self,
        course_id: String,
        person_id: String,
        last_day: Option<String>,
    ) -> Result<(), NokusError> {
        let d = last_day.map(|d| date(&d)).transpose()?;
        Ok(self
            .lock()?
            .end_membership(id(&course_id)?, id(&person_id)?, d)?)
    }

    /// Einträge zu einer Person in dieser Lerngruppe (0 = sie kann dort gelöscht werden).
    pub fn person_entry_count(
        &self,
        course_id: String,
        person_id: String,
    ) -> Result<i64, NokusError> {
        Ok(self
            .lock()?
            .person_entry_count_in(id(&course_id)?, id(&person_id)?)?)
    }

    /// Person ohne Einträge aus der Lerngruppe löschen (sonst Fehler → austragen).
    pub fn delete_person(&self, course_id: String, person_id: String) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .delete_person(id(&course_id)?, id(&person_id)?)?)
    }

    pub fn rename_person(
        &self,
        person_id: String,
        last_name: String,
        first_name: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .rename_person(id(&person_id)?, &last_name, &first_name)?)
    }

    pub fn seat_layout(&self, course_id: String) -> Result<SeatLayoutInfo, NokusError> {
        let l = self.lock()?.seat_layout(id(&course_id)?)?;
        Ok(SeatLayoutInfo {
            cols: l.cols,
            rows: l.rows,
            board: l.board,
            desk: l.desk,
        })
    }

    pub fn set_seat_layout(
        &self,
        course_id: String,
        layout: SeatLayoutInfo,
    ) -> Result<(), NokusError> {
        Ok(self.lock()?.set_seat_layout(
            id(&course_id)?,
            &nokus_core::classroom::SeatLayout {
                cols: layout.cols,
                rows: layout.rows,
                board: layout.board,
                desk: layout.desk,
            },
        )?)
    }
}

// ---------------------------------------------------------------- Notenspiegel

/// Notenspiegel einer Leistung.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct AssessmentStatsInfo {
    pub label: String,
    pub course_label: String,
    pub date: String,
    pub scale: String,
    /// Anzahl je Notenstufe 1–6
    pub counts: Vec<u32>,
    pub n: u32,
    /// Durchschnitt („2,74“ bzw. „8,3 P“)
    pub mean_display: Option<String>,
    pub makeup: u32,
    pub exempt: u32,
    pub missing: u32,
}

#[uniffi::export]
impl NokusStore {
    pub fn assessment_stats(
        &self,
        assessment_id: String,
    ) -> Result<AssessmentStatsInfo, NokusError> {
        let s = self.lock()?.assessment_stats(id(&assessment_id)?)?;
        Ok(AssessmentStatsInfo {
            label: s.label,
            course_label: s.course_label,
            date: s.date.to_string(),
            scale: s.scale.as_str().into(),
            counts: s.distribution.counts.to_vec(),
            n: s.distribution.n,
            mean_display: s.distribution.mean.map(|m| grade_display(m, s.scale)),
            makeup: s.makeup,
            exempt: s.exempt,
            missing: s.missing,
        })
    }
}

// ---------------------------------------------------------------- Noten42-Export

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PartGradeInfo {
    /// "somi_q1", "somi_q2", "somi", "klausur"; Sek I: "note_q1", "note_q2" (Gesamtnote)
    pub part: String,
    pub value: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct Noten42RowInfo {
    pub last_name: String,
    pub first_name: String,
    pub internal_id: Option<u32>,
    /// z. B. ["So1 11", "SoG 12", "Fehl 4"]
    pub fields: Vec<String>,
    /// Dieselben Felder getrennt nach Spalte und Wert, in derselben Reihenfolge
    pub cells: Vec<Noten42CellInfo>,
}

/// Ein Feld, das in die Noten42-Datei geschrieben wird: Spalte („So1“) und Wert („11“).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct Noten42CellInfo {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct Noten42ExportInfo {
    pub file_course: String,
    pub rows: Vec<Noten42RowInfo>,
    pub without_id: Vec<String>,
    pub not_in_file: Vec<u32>,
    pub notes: Vec<String>,
    /// Gefüllte Kopie der Datei
    pub data: Vec<u8>,
}

#[uniffi::export]
impl NokusStore {
    /// Teilnote setzen: `part` "somi_q1", "somi_q2", "somi" oder "klausur" (KG), Sek I "note_q1"/"note_q2"; `None` entfernt sie.
    /// Notenvermerk je Person und Halbjahr: `kind` = "ungraded" (nicht benotet) oder "oral"
    /// (mündlich, ohne Klausuren).
    pub fn set_grade_flag(
        &self,
        course_id: String,
        half: u8,
        person_id: String,
        kind: String,
        on: bool,
    ) -> Result<(), NokusError> {
        let flag = nokus_core::flags::GradeFlag::parse(&kind)
            .ok_or_else(|| invalid("Unbekannter Vermerk."))?;
        Ok(self
            .lock()?
            .set_grade_flag(id(&course_id)?, half, id(&person_id)?, flag, on)?)
    }

    /// Klausuren im Bereich „Klausuren“ mit ihrer Noten42-Spalte (nach Datum).
    pub fn klausur_slots(
        &self,
        course_id: String,
        half: u8,
    ) -> Result<Vec<KlausurSlotInfo>, NokusError> {
        Ok(self
            .lock()?
            .klausur_slots(id(&course_id)?, half)?
            .into_iter()
            .map(|(a, label, _, chosen, slot)| KlausurSlotInfo {
                assessment_id: a.to_string(),
                label,
                chosen,
                slot,
            })
            .collect())
    }

    /// Noten42-Spalte einer Klausur: 0 = nach Datum, 1 = K1, 2 = K2, 3 = keine.
    pub fn set_assessment_n42(&self, assessment_id: String, slot: u8) -> Result<(), NokusError> {
        Ok(self.lock()?.set_assessment_n42(id(&assessment_id)?, slot)?)
    }

    pub fn set_part_grade(
        &self,
        course_id: String,
        half: u8,
        part: String,
        person_id: String,
        value: Option<String>,
    ) -> Result<(), NokusError> {
        Ok(self.lock()?.set_part_grade(
            id(&course_id)?,
            half,
            &part,
            id(&person_id)?,
            value.as_deref(),
        )?)
    }

    /// Füllt eine Kopie der Noten42-Datei mit So1, So2, SoG, K1, K2, KG, Fehl1 und Fehl dieses Halbjahres.
    pub fn noten42_export(
        &self,
        course_id: String,
        half: u8,
        data: Vec<u8>,
        file_course: String,
    ) -> Result<Noten42ExportInfo, NokusError> {
        let e = self
            .lock()?
            .noten42_export(id(&course_id)?, half, &data, &file_course)?;
        Ok(Noten42ExportInfo {
            file_course: e.file_course,
            rows: e
                .rows
                .into_iter()
                .map(|r| {
                    let v = r.values;
                    let mut cells = Vec::new();
                    for (n, x) in [
                        ("So1", v.so1),
                        ("So2", v.so2),
                        ("SoG", v.sog),
                        ("K1", v.k1),
                        ("K2", v.k2),
                        ("KG", v.kg),
                    ] {
                        if let Some(p) = x {
                            cells.push(Noten42CellInfo {
                                key: n.into(),
                                value: p.to_string(),
                            });
                        }
                    }
                    if let Some(f) = v.fehl1 {
                        cells.push(Noten42CellInfo {
                            key: "Fehl1".into(),
                            value: f.to_string(),
                        });
                    }
                    if let Some(f) = v.fehl {
                        cells.push(Noten42CellInfo {
                            key: "Fehl".into(),
                            value: f.to_string(),
                        });
                    }
                    let fields = cells
                        .iter()
                        .map(|c| format!("{} {}", c.key, c.value))
                        .collect();
                    Noten42RowInfo {
                        last_name: r.last_name,
                        first_name: r.first_name,
                        internal_id: r.internal_id,
                        fields,
                        cells,
                    }
                })
                .collect(),
            without_id: e.without_id,
            not_in_file: e.not_in_file,
            notes: e.notes,
            data: e.data,
        })
    }
}

// ---------------------------------------------------------------- Abschluss-Prüfliste

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ClosingItemInfo {
    /// leer = betrifft die ganze Lerngruppe (Noten42)
    pub person_id: Option<String>,
    pub last_name: String,
    pub first_name: String,
    /// z. B. "grade_missing", "makeup_pending", "few_impressions"
    pub kind: String,
    pub detail: String,
    pub assessment_id: Option<String>,
    /// „prüfen“-Punkt (abhakbar) statt „muss“
    pub is_check: bool,
    pub seen: bool,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ClosingCourseInfo {
    pub course_id: String,
    pub course_label: String,
    pub half: u8,
    /// 0 = Halbjahr, 1/2 = Quartal darin (dann ist `grade_close` das Quartalsende)
    pub part: u8,
    pub grade_close: String,
    pub grade_close_set: bool,
    pub items: Vec<ClosingItemInfo>,
    pub open: u32,
}

impl From<nokus_core::closing::ClosingCourse> for ClosingCourseInfo {
    fn from(c: nokus_core::closing::ClosingCourse) -> Self {
        ClosingCourseInfo {
            course_id: c.course.to_string(),
            course_label: c.course_label,
            half: c.half,
            part: c.part,
            grade_close: c.grade_close.to_string(),
            grade_close_set: c.grade_close_set,
            items: c
                .items
                .into_iter()
                .map(|i| ClosingItemInfo {
                    person_id: i.person.map(|p| p.to_string()),
                    last_name: i.last_name,
                    first_name: i.first_name,
                    kind: i.kind.as_str().into(),
                    detail: i.detail,
                    assessment_id: i.assessment.map(|a| a.to_string()),
                    is_check: i.kind.is_check(),
                    seen: i.seen,
                })
                .collect(),
            open: c.open,
        }
    }
}

#[uniffi::export]
impl NokusStore {
    /// „Offen“ → Halbjahresabschluss: Lerngruppen ab drei Wochen vor dem Notenschluss.
    pub fn closing_overview(
        &self,
        school_year_id: String,
        today: String,
    ) -> Result<Vec<ClosingCourseInfo>, NokusError> {
        Ok(self
            .lock()?
            .closing_overview(id(&school_year_id)?, date(&today)?)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// „Abschluss prüfen“ im Notenbuch: Prüfliste einer Lerngruppe, jederzeit.
    pub fn closing_check(
        &self,
        course_id: String,
        half: u8,
        today: String,
    ) -> Result<ClosingCourseInfo, NokusError> {
        Ok(self
            .lock()?
            .closing_check(id(&course_id)?, half, date(&today)?)?
            .into())
    }

    /// „Was ist noch offen?“ für alle Lerngruppen: `part` 0 = Halbjahr, 1/2 = Quartal darin.
    /// Lerngruppen ohne offene Punkte kommen mit.
    pub fn closing_for(
        &self,
        school_year_id: String,
        half: u8,
        part: u8,
        today: String,
    ) -> Result<Vec<ClosingCourseInfo>, NokusError> {
        Ok(self
            .lock()?
            .closing_for(id(&school_year_id)?, half, part, date(&today)?)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// „prüfen“-Punkt abhaken (`seen` = true) oder Haken entfernen.
    pub fn set_closing_seen(
        &self,
        course_id: String,
        half: u8,
        person_id: String,
        kind: String,
        seen: bool,
        today: String,
    ) -> Result<(), NokusError> {
        let k = nokus_core::closing::ClosingKind::parse(&kind)
            .ok_or_else(|| invalid("Unbekannte Art."))?;
        Ok(self.lock()?.set_closing_seen(
            id(&course_id)?,
            half,
            id(&person_id)?,
            k,
            seen,
            date(&today)?,
        )?)
    }

    /// Eingetragener Notenschluss (Schuljahr: `course_id` leer; sonst nur die Lerngruppe).
    pub fn grade_close_entry(
        &self,
        school_year_id: String,
        course_id: Option<String>,
        half: u8,
    ) -> Result<Option<String>, NokusError> {
        let c = course_id.as_deref().map(id).transpose()?;
        Ok(self
            .lock()?
            .grade_close_entry(id(&school_year_id)?, c, half)?
            .map(|d| d.to_string()))
    }

    /// Notenschluss setzen oder entfernen (`date` leer).
    pub fn set_grade_close(
        &self,
        school_year_id: String,
        course_id: Option<String>,
        half: u8,
        date_value: Option<String>,
    ) -> Result<(), NokusError> {
        let c = course_id.as_deref().map(id).transpose()?;
        let dt = date_value.as_deref().map(date).transpose()?;
        Ok(self
            .lock()?
            .set_grade_close(id(&school_year_id)?, c, half, dt)?)
    }

    /// Nach dem Speichern einer gefüllten Noten42-Kopie: Zeitpunkt merken.
    pub fn mark_noten42_filled(&self, course_id: String, half: u8) -> Result<(), NokusError> {
        Ok(self.lock()?.mark_noten42_filled(id(&course_id)?, half)?)
    }
}

// ---------------------------------------------------------------- Offen (Sammelstelle)

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct MakeupPersonInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
}

/// Leistung mit offenem Nachschreiben.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct MakeupGroupInfo {
    pub course_id: String,
    pub course_label: String,
    pub half: u8,
    pub assessment_id: String,
    pub assessment_label: String,
    pub date: String,
    pub persons: Vec<MakeupPersonInfo>,
}

/// Stunde unter „Stunden ohne Eintrag“ oder „Kursbuch fehlt“.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct OpenLessonInfo {
    pub lesson_id: String,
    pub course_id: String,
    pub course_label: String,
    pub date: String,
    pub start: String,
    pub end: String,
    pub periods: Vec<u32>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct FollowUpInfo {
    pub note_id: String,
    pub course_id: String,
    pub course_label: String,
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    pub date: String,
    pub follow_up: String,
    pub text: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct OverdueChecklistInfo {
    pub checklist_id: String,
    pub course_id: String,
    pub course_label: String,
    pub label: String,
    pub due: String,
    pub missing: Vec<MakeupPersonInfo>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct OpenOverviewInfo {
    pub deadlines: Vec<DeadlineInfo>,
    pub follow_ups: Vec<FollowUpInfo>,
    pub checklists: Vec<OverdueChecklistInfo>,
    /// Fehlende Quartalsnoten ab zwei Wochen vor dem Quartalsende
    #[serde(default)]
    pub quarters: Vec<ClosingCourseInfo>,
    pub closing: Vec<ClosingCourseInfo>,
    pub makeups: Vec<MakeupGroupInfo>,
    pub unrecorded: Vec<OpenLessonInfo>,
    pub course_book: Vec<OpenLessonInfo>,
    pub course_book_on: bool,
    pub open: u32,
    /// Abschnitte, die sich nicht prüfen ließen
    #[serde(default)]
    pub errors: Vec<String>,
    /// Einrichtung, die noch fehlt (z. B. Halbjahresgrenze Sachsen 12)
    #[serde(default)]
    pub setup_hints: Vec<String>,
}

fn open_lesson_info(l: nokus_core::inbox::OpenLesson) -> OpenLessonInfo {
    OpenLessonInfo {
        lesson_id: l.lesson.to_string(),
        course_id: l.course.to_string(),
        course_label: l.course_label,
        date: l.date.to_string(),
        start: l.start,
        end: l.end,
        periods: l.periods,
    }
}

#[uniffi::export]
impl NokusStore {
    /// Alles unter „Offen“: Fristen, Quartalsnoten, Halbjahresabschluss, Nachschreiben, Stunden ohne Eintrag,
    /// Kursbuch fehlt (20 Konzept/Offen.md).
    pub fn open_overview(
        &self,
        school_year_id: String,
        today: String,
    ) -> Result<OpenOverviewInfo, NokusError> {
        let t = date(&today)?;
        let o = self.lock()?.open_overview(id(&school_year_id)?, t)?;
        Ok(OpenOverviewInfo {
            deadlines: o
                .deadlines
                .into_iter()
                .map(|i| deadline_info(i, t))
                .collect(),
            follow_ups: o
                .follow_ups
                .into_iter()
                .map(|f| FollowUpInfo {
                    note_id: f.note.to_string(),
                    course_id: f.course.to_string(),
                    course_label: f.course_label,
                    person_id: f.person.to_string(),
                    last_name: f.last_name,
                    first_name: f.first_name,
                    date: f.date.to_string(),
                    follow_up: f.follow_up.to_string(),
                    text: f.text,
                })
                .collect(),
            quarters: o.quarters.into_iter().map(Into::into).collect(),
            closing: o.closing.into_iter().map(Into::into).collect(),
            checklists: o
                .checklists
                .into_iter()
                .map(|c| OverdueChecklistInfo {
                    checklist_id: c.checklist.to_string(),
                    course_id: c.course.to_string(),
                    course_label: c.course_label,
                    label: c.label,
                    due: c.due.to_string(),
                    missing: c
                        .missing
                        .into_iter()
                        .map(|(p, last_name, first_name)| MakeupPersonInfo {
                            person_id: p.to_string(),
                            last_name,
                            first_name,
                        })
                        .collect(),
                })
                .collect(),
            makeups: o
                .makeups
                .into_iter()
                .map(|m| MakeupGroupInfo {
                    course_id: m.course.to_string(),
                    course_label: m.course_label,
                    half: m.half,
                    assessment_id: m.assessment.to_string(),
                    assessment_label: m.assessment_label,
                    date: m.date.to_string(),
                    persons: m
                        .persons
                        .into_iter()
                        .map(|p| MakeupPersonInfo {
                            person_id: p.person.to_string(),
                            last_name: p.last_name,
                            first_name: p.first_name,
                        })
                        .collect(),
                })
                .collect(),
            unrecorded: o.unrecorded.into_iter().map(open_lesson_info).collect(),
            course_book: o.course_book.into_iter().map(open_lesson_info).collect(),
            course_book_on: o.course_book_on,
            open: o.open,
            errors: o.errors,
            setup_hints: o.setup_hints,
        })
    }

    /// „nichts einzutragen“ an einer Stunde setzen oder entfernen.
    pub fn set_nothing_to_record(
        &self,
        lesson_id: String,
        on: bool,
        today: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_nothing_to_record(id(&lesson_id)?, on, date(&today)?)?)
    }

    /// „Thema bleibt leer“ an einer Stunde setzen oder entfernen (Kursbuch fehlt nicht).
    pub fn set_no_topic(
        &self,
        lesson_id: String,
        on: bool,
        today: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_no_topic(id(&lesson_id)?, on, date(&today)?)?)
    }

    /// Thema einer Stunde von Hand (leer = entfernen).
    pub fn set_topic(&self, lesson_id: String, topic: String) -> Result<(), NokusError> {
        Ok(self.lock()?.set_topic(id(&lesson_id)?, &topic)?)
    }

    /// Kursbuch in NoKuS führen (Thema von Hand, „Kursbuch fehlt“ unter „Offen“).
    pub fn course_book_on(&self) -> Result<bool, NokusError> {
        Ok(self.lock()?.course_book_on()?)
    }

    pub fn set_course_book_on(&self, on: bool) -> Result<(), NokusError> {
        Ok(self.lock()?.set_course_book_on(on)?)
    }
}

// ---------------------------------------------------------------- Thema aus Obsidian

/// Eine Notiz aus dem Vault: Pfad und Frontmatter (mit den `---`-Zeilen). Bei Stundenentwürfen
/// zusätzlich der Anfang des Textes (bis 32 KB), damit das Thema wie im Wochen-Dashboard aus
/// „Thema der Stunde“ bzw. der H1 kommt (Feldname aus Kompatibilität unverändert).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PlanNoteInput {
    pub path: String,
    pub frontmatter: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct TopicSummaryInfo {
    /// Erkannte Stundenentwürfe
    pub notes: u32,
    /// Stunden mit neuem oder aktualisiertem Thema
    pub set: u32,
    /// Kursnamen aus Obsidian ohne passende Lerngruppe
    pub unknown_courses: Vec<String>,
    /// Entwürfe mit Datum, an dem die Lerngruppe keine Stunde hat
    pub without_lesson: u32,
}

#[uniffi::export]
impl NokusStore {
    /// Übernimmt die Themen aus den Stundenentwürfen (von Hand gesetzte Themen bleiben).
    pub fn apply_plan_topics(
        &self,
        school_year_id: String,
        notes: Vec<PlanNoteInput>,
    ) -> Result<TopicSummaryInfo, NokusError> {
        let parsed: Vec<_> = notes
            .iter()
            .filter_map(|n| nokus_core::obsidian::parse_note(&n.path, &n.frontmatter))
            .collect();
        let s = self
            .lock()?
            .apply_plan_topics(id(&school_year_id)?, &parsed)?;
        Ok(TopicSummaryInfo {
            notes: parsed.len() as u32,
            set: s.set,
            unknown_courses: s.unknown_courses,
            without_lesson: s.without_lesson.len() as u32,
        })
    }

    pub fn obsidian_name(&self, course_id: String) -> Result<String, NokusError> {
        Ok(self.lock()?.obsidian_name(id(&course_id)?)?)
    }

    pub fn set_obsidian_name(&self, course_id: String, name: String) -> Result<(), NokusError> {
        Ok(self.lock()?.set_obsidian_name(id(&course_id)?, &name)?)
    }
}

// ---------------------------------------------------------------- Fehlzeiten, Fristen

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct AbsenceTotalsInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    /// Einzelstunden
    pub total: u32,
    pub excused: u32,
    pub unexcused: u32,
    pub open: u32,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct AbsenceEntryInfo {
    pub lesson_id: String,
    pub date: String,
    pub start: String,
    pub periods: u32,
    /// "open", "yes", "no"
    pub excused: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DeadlineInfo {
    pub course_id: String,
    pub course_label: String,
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    /// "mahnung" oder "vermerk"
    pub kind: String,
    pub half: u8,
    pub current: String,
    pub first_half: Option<String>,
    pub deadline: String,
    pub days_left: i64,
    pub done_on: Option<String>,
    pub norm: String,
}

fn deadline_info(i: nokus_core::deadlines::DeadlineItem, today: Date) -> DeadlineInfo {
    DeadlineInfo {
        course_id: i.course.to_string(),
        course_label: i.course_label,
        person_id: i.person.to_string(),
        last_name: i.last_name,
        first_name: i.first_name,
        kind: i.kind.as_str().into(),
        half: i.half,
        current: i.current,
        first_half: i.first_half,
        deadline: i.deadline.to_string(),
        days_left: (i.deadline - today).whole_days(),
        done_on: i.done_on.map(|d| d.to_string()),
        norm: i.norm,
    }
}

fn deadline_kind(s: &str) -> Result<nokus_core::deadlines::DeadlineKind, NokusError> {
    match s {
        "mahnung" => Ok(nokus_core::deadlines::DeadlineKind::Mahnung),
        "vermerk" => Ok(nokus_core::deadlines::DeadlineKind::Vermerk),
        "rueckmeldung" => Ok(nokus_core::deadlines::DeadlineKind::Rueckmeldung),
        _ => Err(invalid("Unbekannte Art.")),
    }
}

#[uniffi::export]
impl NokusStore {
    /// Entschuldigt-Status: "open", "yes", "no".
    pub fn set_excused(
        &self,
        lesson_id: String,
        person_id: String,
        excused: String,
    ) -> Result<(), NokusError> {
        let e = nokus_core::absences::Excused::parse(&excused)
            .ok_or_else(|| invalid("Unbekannter Status."))?;
        Ok(self
            .lock()?
            .set_excused(id(&lesson_id)?, id(&person_id)?, e)?)
    }

    /// Fehlstunden je Person im Zeitraum (alle Mitglieder, auch ohne Fehlen).
    pub fn absence_totals(
        &self,
        course_id: String,
        start: String,
        end: String,
    ) -> Result<Vec<AbsenceTotalsInfo>, NokusError> {
        let (c, s, e) = (id(&course_id)?, date(&start)?, date(&end)?);
        let store = self.lock()?;
        let totals = store.absence_totals(c, s, e)?;
        Ok(store
            .memberships(c)?
            .into_iter()
            .filter(|m| m.valid_from <= e && m.valid_to.is_none_or(|t| t >= s))
            .map(|m| {
                let t = totals.get(&m.person_id).cloned().unwrap_or_default();
                AbsenceTotalsInfo {
                    person_id: m.person_id.to_string(),
                    last_name: m.last_name,
                    first_name: m.first_name,
                    total: t.total,
                    excused: t.excused,
                    unexcused: t.unexcused,
                    open: t.open,
                }
            })
            .collect())
    }

    pub fn absence_entries(
        &self,
        course_id: String,
        person_id: String,
        start: String,
        end: String,
    ) -> Result<Vec<AbsenceEntryInfo>, NokusError> {
        Ok(self
            .lock()?
            .absence_entries(id(&course_id)?, id(&person_id)?, date(&start)?, date(&end)?)?
            .into_iter()
            .map(|a| AbsenceEntryInfo {
                lesson_id: a.lesson.to_string(),
                date: a.date.to_string(),
                start: a.start,
                periods: a.periods,
                excused: a.excused.as_str().into(),
            })
            .collect())
    }

    /// Fristen des aktuellen Halbjahres (Mahnung, Zeugnisvermerk) für Sek I und EF.
    pub fn deadlines(
        &self,
        school_year_id: String,
        today: String,
    ) -> Result<Vec<DeadlineInfo>, NokusError> {
        let t = date(&today)?;
        Ok(self
            .lock()?
            .deadlines(id(&school_year_id)?, t)?
            .into_iter()
            .map(|i| deadline_info(i, t))
            .collect())
    }

    /// Vermerkt eine erledigte Mahnung bzw. einen Zeugnisvermerk.
    pub fn record_warning(
        &self,
        course_id: String,
        person_id: String,
        half: u8,
        kind: String,
        done_on: String,
    ) -> Result<(), NokusError> {
        Ok(self.lock()?.record_warning(
            id(&course_id)?,
            id(&person_id)?,
            half,
            deadline_kind(&kind)?,
            date(&done_on)?,
            "",
        )?)
    }

    pub fn remove_warning(
        &self,
        course_id: String,
        person_id: String,
        half: u8,
        kind: String,
    ) -> Result<(), NokusError> {
        Ok(self.lock()?.remove_warning(
            id(&course_id)?,
            id(&person_id)?,
            half,
            deadline_kind(&kind)?,
        )?)
    }
}

// ---------------------------------------------------------------- Jahresnote, Auskunft

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct YearRowInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    pub half1: Option<String>,
    pub half2: Option<String>,
    pub half2_is_set: bool,
    pub proposal: Option<String>,
    pub proposal_alternative: Option<String>,
    pub year_grade: Option<String>,
    pub explanation: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct YearOverviewInfo {
    pub applicable: bool,
    /// false in Bayern: kein Regler, Vorschlag aus allen Leistungen des Schuljahres
    pub uses_share: bool,
    /// kleinster Anteil 2. Halbjahr je Land (0,5; Hessen und Rheinland-Pfalz 0,55)
    pub min_share: f64,
    /// Anteil 2. Halbjahr (min_share … 0,667), leer = noch nicht festgelegt
    pub share: Option<f64>,
    pub share_set_on: Option<String>,
    pub norm_title: String,
    pub norm_text: String,
    pub rows: Vec<YearRowInfo>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ReportLineInfo {
    pub date: String,
    pub title: String,
    pub value: String,
    pub detail: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ReportHalfInfo {
    pub half: u8,
    pub start: String,
    pub end: String,
    pub impressions: Vec<ReportLineInfo>,
    pub scores: Vec<ReportLineInfo>,
    pub set_grade: Option<String>,
    pub part_grades: Vec<PartGradeInfo>,
    pub absences: Vec<AbsenceEntryInfo>,
    pub absence_total: u32,
    pub absence_excused: u32,
    pub absence_unexcused: u32,
    pub absence_open: u32,
    pub feedback_given: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PersonReportInfo {
    pub last_name: String,
    pub first_name: String,
    pub course_label: String,
    pub member_from: String,
    pub member_to: Option<String>,
    /// Pausen (gegangen und wiedergekommen)
    #[serde(default)]
    pub pauses: Vec<DateRangeInfo>,
    pub halves: Vec<ReportHalfInfo>,
    pub year_grade: Option<String>,
    /// z. B. „Mahnung (2. Halbjahr) am 2027-03-10“
    pub warnings: Vec<String>,
    /// Gesprächsnotizen, neueste zuerst
    pub notes: Vec<PersonNoteInfo>,
    /// Häkchen, z. B. „Einverständnis zurück: 08.12.2026“
    pub checks: Vec<String>,
    /// Weitere gespeicherte Angaben als fertige Zeilen (Sitzplatz, Verspätungen, Vermerke …)
    #[serde(default)]
    pub extra: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PersonNoteInfo {
    pub id: String,
    pub date: String,
    pub text: String,
    /// Wiedervorlage (leer = keine)
    pub follow_up: String,
    /// Aus einer früheren Lerngruppe (leer = aus dieser); dort zu bearbeiten
    #[serde(default)]
    pub from_course: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ProfileImpressionInfo {
    pub lesson_id: String,
    pub date: String,
    pub value: String,
    pub comment: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ProfileMarkInfo {
    pub lesson_id: String,
    pub date: String,
    /// "homework_missing" oder "material_missing"
    pub kind: String,
}

/// Personenprofil: alles zu einer Person in einem Halbjahr (Notenbesprechung, Elternsprechtag).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct QuarterGradeInfo {
    /// Quartal im Schuljahr (1–4)
    pub quarter: u8,
    pub value: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PersonProfileInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    pub course_label: String,
    pub half: u8,
    pub start: String,
    pub end: String,
    pub proposal: Option<String>,
    pub proposal_alternative: Option<String>,
    pub set_grade: Option<String>,
    /// gesetzte Quartalsnoten
    #[serde(default)]
    pub quarter_grades: Vec<QuarterGradeInfo>,
    /// neueste zuerst
    pub impressions: Vec<ProfileImpressionInfo>,
    pub marks: Vec<ProfileMarkInfo>,
    pub scores: Vec<ReportLineInfo>,
    /// neueste zuerst
    pub absences: Vec<AbsenceEntryInfo>,
    pub absence_total: u32,
    pub absence_excused: u32,
    pub absence_unexcused: u32,
    pub absence_open: u32,
    pub warnings: Vec<String>,
    pub notes: Vec<PersonNoteInfo>,
    /// Leistungen mit Wert, chronologisch (Verlaufsgrafik)
    pub grade_points: Vec<ProfileGradePointInfo>,
    /// Gesamt und oberste Bereiche: Notenwert, Anzeige, Note
    pub areas: Vec<ProfileAreaInfo>,
    pub total: Option<ProfileAreaInfo>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ProfileGradePointInfo {
    pub date: String,
    pub label: String,
    pub area: String,
    /// Notenwert (1,0 = 1), auch bei Punkten und Prozent
    pub value: f64,
    /// Note dazu („2+“ bzw. „11“)
    pub grade: String,
    pub counts: bool,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ProfileAreaInfo {
    pub label: String,
    pub value: f64,
    /// „2,17“ bzw. „10,5 P“
    pub display: String,
    /// „2+“ bzw. „11“
    pub grade: String,
}

fn warning_text((k, h, d): (String, u8, time::Date)) -> String {
    let what = match k.as_str() {
        "mahnung" => "Mahnung",
        "rueckmeldung" => "Quartalsrückmeldung",
        _ => "Zeugnisvermerk",
    };
    format!("{what} ({h}. Halbjahr) am {d}")
}

fn note_info(n: nokus_core::profile::PersonNote) -> PersonNoteInfo {
    PersonNoteInfo {
        id: n.id.to_string(),
        date: n.date.to_string(),
        text: n.text,
        follow_up: n.follow_up.map(|x| x.to_string()).unwrap_or_default(),
        from_course: n.from.unwrap_or_default(),
    }
}

fn score_line_info(s: nokus_core::report::ScoreLine) -> ReportLineInfo {
    ReportLineInfo {
        date: s.date.to_string(),
        title: s.label,
        value: s.value,
        detail: if s.counts {
            s.area
        } else {
            format!("{} (zählt nicht)", s.area)
        },
    }
}

fn absence_info(a: nokus_core::absences::AbsenceEntry) -> AbsenceEntryInfo {
    AbsenceEntryInfo {
        lesson_id: a.lesson.to_string(),
        date: a.date.to_string(),
        start: a.start,
        periods: a.periods,
        excused: a.excused.as_str().into(),
    }
}

#[uniffi::export]
impl NokusStore {
    pub fn year_overview(
        &self,
        course_id: String,
        today: String,
    ) -> Result<YearOverviewInfo, NokusError> {
        let o = self.lock()?.year_overview(id(&course_id)?, date(&today)?)?;
        Ok(YearOverviewInfo {
            applicable: o.applicable,
            uses_share: o.uses_share,
            min_share: o.min_share,
            share: o.share.map(|s| s.0),
            share_set_on: o.share.map(|s| s.1.to_string()),
            norm_title: o.norm_title,
            norm_text: o.norm_text,
            rows: o
                .rows
                .into_iter()
                .map(|r| YearRowInfo {
                    person_id: r.person.to_string(),
                    last_name: r.last_name,
                    first_name: r.first_name,
                    half1: r.half1,
                    half2: r.half2,
                    half2_is_set: r.half2_is_set,
                    proposal: r.proposal.as_ref().map(|p| p.label.clone()),
                    proposal_alternative: r.proposal.and_then(|p| p.alternative),
                    year_grade: r.year_grade,
                    explanation: r.explanation,
                })
                .collect(),
        })
    }

    pub fn set_year_share(
        &self,
        course_id: String,
        share: f64,
        today: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_year_share(id(&course_id)?, share, date(&today)?)?)
    }

    pub fn set_year_grade(
        &self,
        course_id: String,
        person_id: String,
        value: Option<String>,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_year_grade(id(&course_id)?, id(&person_id)?, value.as_deref())?)
    }

    /// Auskunft je Person (§ 120 Abs. 9 SchulG, Art. 15 DSGVO).
    pub fn person_report(
        &self,
        course_id: String,
        person_id: String,
    ) -> Result<PersonReportInfo, NokusError> {
        let r = self
            .lock()?
            .person_report(id(&course_id)?, id(&person_id)?)?;
        Ok(PersonReportInfo {
            last_name: r.last_name,
            first_name: r.first_name,
            course_label: r.course_label,
            member_from: r.member_from.to_string(),
            member_to: r.member_to.map(|d| d.to_string()),
            pauses: ranges(r.pauses),
            halves: r
                .halves
                .into_iter()
                .map(|h| ReportHalfInfo {
                    half: h.half,
                    start: h.start.to_string(),
                    end: h.end.to_string(),
                    impressions: h
                        .impressions
                        .into_iter()
                        .map(|i| ReportLineInfo {
                            date: i.date.to_string(),
                            title: String::new(),
                            value: i.value,
                            detail: i.comment,
                        })
                        .collect(),
                    scores: h.scores.into_iter().map(score_line_info).collect(),
                    set_grade: h.set_grade,
                    part_grades: h
                        .part_grades
                        .into_iter()
                        .map(|(part, value)| PartGradeInfo { part, value })
                        .collect(),
                    absences: h.absences.into_iter().map(absence_info).collect(),
                    absence_total: h.absence_totals.total,
                    absence_excused: h.absence_totals.excused,
                    absence_unexcused: h.absence_totals.unexcused,
                    absence_open: h.absence_totals.open,
                    feedback_given: h.feedback_given.map(|d| d.to_string()),
                })
                .collect(),
            year_grade: r.year_grade,
            warnings: r.warnings.into_iter().map(warning_text).collect(),
            notes: r.notes.into_iter().map(note_info).collect(),
            checks: r
                .checks
                .into_iter()
                .map(|(l, on)| {
                    format!("{l}: {:02}.{:02}.{}", on.day(), on.month() as u8, on.year())
                })
                .collect(),
            extra: r.extra,
        })
    }

    /// Personenprofil eines Halbjahres (Notenbesprechung, Elternsprechtag).
    pub fn person_profile(
        &self,
        course_id: String,
        person_id: String,
        half: u8,
        today: String,
    ) -> Result<PersonProfileInfo, NokusError> {
        let p =
            self.lock()?
                .person_profile(id(&course_id)?, id(&person_id)?, half, date(&today)?)?;
        Ok(PersonProfileInfo {
            person_id: p.person.to_string(),
            last_name: p.last_name,
            first_name: p.first_name,
            course_label: p.course_label,
            half: p.half,
            start: p.start.to_string(),
            end: p.end.to_string(),
            proposal: p.proposal,
            proposal_alternative: p.proposal_alternative,
            set_grade: p.set_grade,
            quarter_grades: p
                .quarter_grades
                .into_iter()
                .map(|(quarter, value)| QuarterGradeInfo { quarter, value })
                .collect(),
            impressions: p
                .impressions
                .into_iter()
                .map(|i| ProfileImpressionInfo {
                    lesson_id: i.lesson.to_string(),
                    date: i.date.to_string(),
                    value: i.value,
                    comment: i.comment,
                })
                .collect(),
            marks: p
                .marks
                .into_iter()
                .map(|m| ProfileMarkInfo {
                    lesson_id: m.lesson.to_string(),
                    date: m.date.to_string(),
                    kind: m.kind,
                })
                .collect(),
            scores: p.scores.into_iter().map(score_line_info).collect(),
            absences: p.absences.into_iter().map(absence_info).collect(),
            absence_total: p.absence_totals.total,
            absence_excused: p.absence_totals.excused,
            absence_unexcused: p.absence_totals.unexcused,
            absence_open: p.absence_totals.open,
            warnings: p.warnings.into_iter().map(warning_text).collect(),
            notes: p.notes.into_iter().map(note_info).collect(),
            grade_points: p
                .grade_points
                .into_iter()
                .map(|g| ProfileGradePointInfo {
                    date: g.date.to_string(),
                    label: g.label,
                    area: g.area,
                    value: g.value,
                    grade: grade_label(g.value, p.scale),
                    counts: g.counts,
                })
                .collect(),
            areas: p
                .area_values
                .into_iter()
                .map(|(label, v)| ProfileAreaInfo {
                    label,
                    value: v,
                    display: grade_display(v, p.scale),
                    grade: grade_label(v, p.scale),
                })
                .collect(),
            total: p.total_value.map(|v| ProfileAreaInfo {
                label: "Gesamt".into(),
                value: v,
                display: grade_display(v, p.scale),
                grade: grade_label(v, p.scale),
            }),
        })
    }

    /// Gesprächsnotiz anlegen (`id` leer) oder ändern; leerer Text löscht. Gibt die ID zurück.
    pub fn save_person_note(
        &self,
        note_id: Option<String>,
        course_id: String,
        person_id: String,
        day: String,
        text: String,
    ) -> Result<Option<String>, NokusError> {
        let note = match note_id {
            Some(s) => Some(id(&s)?),
            None => None,
        };
        Ok(self
            .lock()?
            .save_person_note(note, id(&course_id)?, id(&person_id)?, date(&day)?, &text)?
            .map(|u| u.to_string()))
    }

    pub fn delete_person_note(&self, note_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.delete_person_note(id(&note_id)?)?)
    }

    /// Wiedervorlage einer Notiz setzen (`day` = Tag, ab dem sie unter „Offen“ steht) oder
    /// entfernen (`None` = erledigt).
    pub fn set_note_follow_up(
        &self,
        note_id: String,
        day: Option<String>,
    ) -> Result<(), NokusError> {
        let day = match day.filter(|s| !s.is_empty()) {
            Some(s) => Some(date(&s)?),
            None => None,
        };
        Ok(self.lock()?.set_note_follow_up(id(&note_id)?, day)?)
    }
}

// ---------------------------------------------------------------- Häkchen-Listen

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ChecklistInfo {
    pub id: String,
    pub label: String,
    /// Frist (leer = keine)
    pub due: String,
    pub done: u32,
    pub total: u32,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CheckRowInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    /// je Liste: Tag des Häkchens oder leer
    pub marks: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CheckBoardInfo {
    pub lists: Vec<ChecklistInfo>,
    pub rows: Vec<CheckRowInfo>,
}

fn opt_day(s: Option<String>) -> Result<Option<Date>, NokusError> {
    match s.filter(|x| !x.is_empty()) {
        Some(x) => Ok(Some(date(&x)?)),
        None => Ok(None),
    }
}

#[uniffi::export]
impl NokusStore {
    /// Häkchen-Listen einer Lerngruppe mit den aktuellen Mitgliedern.
    pub fn check_board(
        &self,
        course_id: String,
        today: String,
    ) -> Result<CheckBoardInfo, NokusError> {
        let b = self.lock()?.check_board(id(&course_id)?, date(&today)?)?;
        Ok(CheckBoardInfo {
            lists: b
                .lists
                .into_iter()
                .map(|l| ChecklistInfo {
                    id: l.id.to_string(),
                    label: l.label,
                    due: l.due.map(|x| x.to_string()).unwrap_or_default(),
                    done: l.done,
                    total: l.total,
                })
                .collect(),
            rows: b
                .rows
                .into_iter()
                .map(|r| CheckRowInfo {
                    person_id: r.person.to_string(),
                    last_name: r.last_name,
                    first_name: r.first_name,
                    marks: r
                        .marks
                        .into_iter()
                        .map(|m| m.map(|x| x.to_string()).unwrap_or_default())
                        .collect(),
                })
                .collect(),
        })
    }

    pub fn add_checklist(
        &self,
        course_id: String,
        label: String,
        due: Option<String>,
    ) -> Result<String, NokusError> {
        Ok(self
            .lock()?
            .add_checklist(id(&course_id)?, &label, opt_day(due)?)?
            .to_string())
    }

    pub fn update_checklist(
        &self,
        checklist_id: String,
        label: String,
        due: Option<String>,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .update_checklist(id(&checklist_id)?, &label, opt_day(due)?)?)
    }

    pub fn delete_checklist(&self, checklist_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.delete_checklist(id(&checklist_id)?)?)
    }

    pub fn set_check(
        &self,
        checklist_id: String,
        person_id: String,
        on: bool,
        today: String,
    ) -> Result<(), NokusError> {
        Ok(self
            .lock()?
            .set_check(id(&checklist_id)?, id(&person_id)?, on, date(&today)?)?)
    }

    /// Alle aktuellen Mitglieder abhaken; gibt die Zahl der neuen Häkchen zurück.
    pub fn check_all(&self, checklist_id: String, today: String) -> Result<u32, NokusError> {
        Ok(self.lock()?.check_all(id(&checklist_id)?, date(&today)?)?)
    }
}

// ---------------------------------------------------------------- Papierkorb und Textbausteine

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct TrashInfo {
    pub id: String,
    /// `assessment` oder `person_note`
    pub kind: String,
    pub label: String,
    pub deleted_on: String,
    pub days_left: u32,
}

#[uniffi::export]
impl NokusStore {
    /// Papierkorb (nur dieses Gerät): gelöschte Leistungen und Notizen der letzten 30 Tage.
    pub fn trash_list(&self) -> Result<Vec<TrashInfo>, NokusError> {
        Ok(self
            .lock()?
            .trash_list()?
            .into_iter()
            .map(|t| TrashInfo {
                id: t.id.to_string(),
                kind: t.kind,
                label: t.label,
                deleted_on: t.deleted_on.to_string(),
                days_left: t.days_left,
            })
            .collect())
    }

    pub fn restore_trash(&self, trash_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.restore_trash(id(&trash_id)?)?)
    }

    pub fn delete_trash(&self, trash_id: String) -> Result<(), NokusError> {
        Ok(self.lock()?.delete_trash(id(&trash_id)?)?)
    }

    pub fn empty_trash(&self) -> Result<(), NokusError> {
        Ok(self.lock()?.empty_trash()?)
    }

    /// Textbausteine für Kommentare (abgeglichen).
    pub fn snippets(&self) -> Result<Vec<String>, NokusError> {
        Ok(self.lock()?.snippets()?)
    }

    /// Textbausteine speichern; `reset` stellt die Vorgabe wieder her.
    pub fn set_snippets(&self, list: Vec<String>, reset: bool) -> Result<(), NokusError> {
        Ok(self.lock()?.set_snippets(&list, reset)?)
    }
}

// ---------------------------------------------------------------- Sicherung

#[uniffi::export]
impl NokusStore {
    /// Schreibt eine mit `password` verschlüsselte Sicherung nach `path` (mind. 8 Zeichen).
    pub fn export_backup(&self, path: String, password: String) -> Result<(), NokusError> {
        let password = Zeroizing::new(password);
        Ok(self
            .lock()?
            .export_backup(&PathBuf::from(path), &password)?)
    }

    /// Sicherung wurde abgelegt (am iPad: „Sichern unter …“ getippt).
    pub fn backup_saved(&self, today: String) -> Result<(), NokusError> {
        Ok(self.lock()?.set_last_backup(date(&today)?)?)
    }

    /// Tag der letzten Sicherung dieses Geräts.
    pub fn last_backup(&self) -> Result<Option<String>, NokusError> {
        Ok(self.lock()?.last_backup()?.map(|d| d.to_string()))
    }

    /// Schreibt alle Daten als ZIP mit AES-256 (`password`, mind. 8 Zeichen) nach `path`:
    /// je Lerngruppe Kursbuch (Markdown), Notenbücher, Fehlzeiten, Eindrücke (CSV), dazu
    /// Rohdaten und Datenformat. Lesbar ohne NoKuS. Rückgabe: Anzahl der Lerngruppen.
    pub fn export_archive(
        &self,
        path: String,
        password: String,
        today: String,
    ) -> Result<u32, NokusError> {
        let password = Zeroizing::new(password);
        let day = date(&today)?;
        Ok(self
            .lock()?
            .export_archive(&PathBuf::from(path), &password, day)?
            .courses)
    }
}

/// Stellt eine Sicherung wieder her und ersetzt die Datenbank unter `target_path`.
/// Die App muss die Datenbank vorher schließen und danach neu öffnen.
#[uniffi::export]
pub fn restore_backup(
    backup_path: String,
    password: String,
    target_path: String,
    key: Vec<u8>,
) -> Result<(), NokusError> {
    let (password, key) = (Zeroizing::new(password), Zeroizing::new(key));
    Ok(nokus_core::backup::restore_backup(
        &PathBuf::from(backup_path),
        &password,
        &PathBuf::from(target_path),
        &key,
    )?)
}

/// Zeitpunkt (Unixzeit) der jüngsten automatischen Wochenkopie neben der Datenbank
/// `db_path`, oder nichts. Geht ohne geöffnete Datenbank (Startbildschirm nach einem Fehler).
#[uniffi::export]
pub fn latest_auto_copy(db_path: String) -> Option<i64> {
    nokus_core::integrity::latest_copy(&PathBuf::from(db_path)).map(|t| t as i64)
}

/// Übernimmt die jüngste lesbare Wochenkopie als Datenbank `db_path`; der bisherige Stand wird
/// zur Seite gelegt. Die App muss die Datenbank vorher schließen und danach neu öffnen.
/// Danach ist das Gerät neu wie nach einer Sicherung (neu koppeln). Rückgabe: Zeitpunkt der
/// übernommenen Kopie (Unixzeit).
#[uniffi::export]
pub fn restore_auto_copy(db_path: String, key: Vec<u8>) -> Result<i64, NokusError> {
    Ok(nokus_core::integrity::restore_latest_copy(&PathBuf::from(db_path), &key)? as i64)
}

// ---------------------------------------------------------------- Kursbuch, Fächerfarben, Einstellungen

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CourseSeatInfo {
    pub person_id: String,
    pub last_name: String,
    pub first_name: String,
    pub col: u32,
    pub row: u32,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SubjectColorInfo {
    pub subject: String,
    /// Index in der Farbpalette der App
    pub palette: i64,
}

#[uniffi::export]
impl NokusStore {
    /// Kursbuch: alle Stunden einer Lerngruppe im Zeitraum mit Thema, Status und Markierungen.
    pub fn course_lessons(
        &self,
        course_id: String,
        start: String,
        end: String,
    ) -> Result<Vec<LessonInfo>, NokusError> {
        let store = self.lock()?;
        store
            .lessons_of_course(id(&course_id)?, date(&start)?, date(&end)?)?
            .into_iter()
            .map(|l| {
                let marks = store.lesson_marks(l.id)?;
                let mut info = lesson_info(l);
                info.impressions = marks.impressions;
                info.absent = marks.absent;
                info.assessments = marks.assessments;
                Ok(info)
            })
            .collect()
    }

    /// Sitzplan einer Lerngruppe ohne Bezug zu einer Stunde (Mitglieder am Tag `on`).
    pub fn course_seats(
        &self,
        course_id: String,
        on: String,
    ) -> Result<Vec<CourseSeatInfo>, NokusError> {
        let store = self.lock()?;
        let c = id(&course_id)?;
        let members = store.members(c, date(&on)?)?;
        let ids: Vec<Uuid> = members.iter().map(|m| m.person_id).collect();
        let seats = store.seats(c, &ids)?;
        Ok(members
            .into_iter()
            .map(|m| {
                let (col, row) = seats.get(&m.person_id).copied().unwrap_or((0, 0));
                CourseSeatInfo {
                    person_id: m.person_id.to_string(),
                    last_name: m.last_name,
                    first_name: m.first_name,
                    col,
                    row,
                }
            })
            .collect())
    }

    /// Fächerfarben (werden zwischen iPad und PC abgeglichen).
    pub fn subject_colors(&self) -> Result<Vec<SubjectColorInfo>, NokusError> {
        Ok(self
            .lock()?
            .subject_colors()?
            .into_iter()
            .map(|(subject, palette)| SubjectColorInfo { subject, palette })
            .collect())
    }

    pub fn set_subject_color(
        &self,
        subject: String,
        palette: Option<i64>,
    ) -> Result<(), NokusError> {
        Ok(self.lock()?.set_subject_color(&subject, palette)?)
    }

    /// Abgeglichene Einstellung, z. B. "webuntis_link".
    pub fn setting(&self, key: String) -> Result<Option<String>, NokusError> {
        Ok(self.lock()?.setting(&key)?)
    }

    pub fn set_setting(&self, key: String, value: Option<String>) -> Result<(), NokusError> {
        Ok(self.lock()?.set_setting(&key, value.as_deref())?)
    }

    /// Stundenzeiten der Schule (eigene oder Vorlage).
    pub fn bell_schedule(&self) -> Result<Vec<BellPeriodInfo>, NokusError> {
        Ok(self
            .lock()?
            .bell_schedule()?
            .periods
            .iter()
            .map(|p| BellPeriodInfo {
                number: p.number,
                start: hm(&p.start),
                end: hm(&p.end),
            })
            .collect())
    }

    /// Eigene Stundenzeiten speichern; eine leere Liste stellt die Vorlage wieder her.
    pub fn set_bell_schedule(&self, periods: Vec<BellPeriodInfo>) -> Result<(), NokusError> {
        let bell = if periods.is_empty() {
            None
        } else {
            Some(bell_from(&periods)?)
        };
        Ok(self.lock()?.set_bell_schedule(bell.as_ref())?)
    }

    /// Notenschlüssel für Prozentwerte: der eigene, sonst der Vorschlag nach Land (Sek I).
    pub fn grading_key(&self, land: String) -> Result<GradingKeyInfo, NokusError> {
        let store = self.lock()?;
        let own = store
            .setting(nokus_core::setup::GRADING_KEY_SETTING)?
            .and_then(|t| nokus_core::grades::GradingKey::parse(&t).ok());
        let custom = own.is_some();
        let key = own.unwrap_or_else(|| nokus_core::grades::GradingKey::for_land(&land, ""));
        Ok(GradingKeyInfo {
            custom,
            label: key.label.clone(),
            text: key.to_text(),
        })
    }

    /// Notenschlüssel, mit dem diese Lerngruppe Prozent umrechnet, als Stufen (absteigend).
    /// In der Qualifikationsphase steht `grade` in Punkten („11“), sonst als Note („2−“).
    pub fn course_grading_key(
        &self,
        course_id: String,
    ) -> Result<CourseGradingKeyInfo, NokusError> {
        let (key, stage) = self.lock()?.grading_key_with_stage(id(&course_id)?)?;
        let points = stage == nokus_core::laender::Stage::Qualifikation;
        let scale = if points {
            grades::Scale::Points
        } else {
            grades::Scale::GradesTendency
        };
        Ok(CourseGradingKeyInfo {
            label: key.label.clone(),
            points,
            steps: key
                .thresholds
                .iter()
                .map(|(p, g)| GradingKeyStepInfo {
                    min_percent: *p,
                    grade: if points {
                        grade_label(*g, scale)
                    } else {
                        grades::tendency_label(*g)
                    },
                })
                .collect(),
        })
    }

    /// Eigenen Notenschlüssel setzen (je Zeile „ab Prozent Note“); `None` = Vorgabe nach Land.
    /// Ein fehlerhafter Text wird abgelehnt und nichts geändert.
    pub fn set_grading_key(&self, text: Option<String>) -> Result<(), NokusError> {
        let text = text.filter(|t| !t.trim().is_empty());
        if let Some(t) = &text {
            nokus_core::grades::GradingKey::parse(t).map_err(nokus_core::CoreError::Data)?;
        }
        Ok(self
            .lock()?
            .set_setting(nokus_core::setup::GRADING_KEY_SETTING, text.as_deref())?)
    }

    /// Eigene Löschfrist in Monaten nach Schuljahresende; `None` = Frist des Landes.
    pub fn retention_months(&self) -> Result<Option<u32>, NokusError> {
        Ok(self.lock()?.retention_months()?)
    }

    /// Eigene Löschfrist setzen (0 bis 120 Monate); `None` = Frist des Landes. In einem Land
    /// gilt die frühere von eigener und gesetzlicher Frist.
    pub fn set_retention_months(&self, months: Option<u32>) -> Result<(), NokusError> {
        Ok(self.lock()?.set_retention_months(months)?)
    }
}

/// Eine Stufe des Notenschlüssels: ab `min_percent` gilt `grade` („1+“, „4−“).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct GradingKeyStepInfo {
    pub min_percent: f64,
    pub grade: String,
}

/// Notenschlüssel einer Lerngruppe für die Oberfläche.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CourseGradingKeyInfo {
    pub label: String,
    /// `grade` in Punkten (Qualifikationsphase)
    pub points: bool,
    pub steps: Vec<GradingKeyStepInfo>,
}

/// Vorschau eines Schlüsseltexts (je Zeile „ab Prozent Note“), absteigend nach Prozent.
/// Nachsichtig: ungültige oder unpassende Zeilen fallen weg; ohne gültige Zeile leer.
#[uniffi::export]
pub fn grading_key_steps(text: String) -> Vec<GradingKeyStepInfo> {
    nokus_core::grades::GradingKey::parse_lenient(&text)
        .into_iter()
        .map(|(p, g)| GradingKeyStepInfo {
            min_percent: p,
            grade: grades::tendency_label(g),
        })
        .collect()
}

/// Ein Zeichen der Kennlinie mit Notenwert und Note („++“, 0,67, „1+“).
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CurveStepInfo {
    /// "++", "+", "o", "-", "--"
    pub symbol: String,
    pub value: f64,
    pub grade: String,
}

/// Werte der Kennlinie `kind` ("linear" oder "teachertool"; sonst linear) für ++ + o − −−.
#[uniffi::export]
pub fn curve_values(kind: String) -> Vec<CurveStepInfo> {
    let curve = match kind.as_str() {
        "teachertool" => grades::Curve::teachertool(),
        _ => grades::Curve::linear(),
    };
    ["++", "+", "o", "-", "--"]
        .iter()
        .zip(curve.values)
        .map(|(s, v)| CurveStepInfo {
            symbol: (*s).into(),
            value: v,
            grade: grade_label(v, grades::Scale::GradesTendency),
        })
        .collect()
}

/// Notenschlüssel für die Oberfläche.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct GradingKeyInfo {
    /// eigener Schlüssel statt Vorgabe nach Land
    pub custom: bool,
    pub label: String,
    /// je Zeile „ab Prozent Note“
    pub text: String,
}

// ---------------------------------------------------------------- Beispiel („Beispiel ansehen“)

#[uniffi::export]
impl NokusStore {
    /// Baut das erfundene Beispiel-Schuljahr zum Datum `today` in diese (leere) Datenbank.
    /// Danach sind Abgleich, Kopplung, Sicherung und Noten42-Export darin gesperrt.
    pub fn build_demo(&self, today: String) -> Result<(), NokusError> {
        let day = date(&today)?;
        let mut store = self.lock()?;
        Ok(nokus_core::demo::build(&mut store, day)?)
    }

    /// Ist diese Datenbank das Beispiel?
    pub fn is_demo(&self) -> Result<bool, NokusError> {
        Ok(self.lock()?.is_demo()?)
    }
}

// ---------------------------------------------------------------- Löschfristen (§ 9 Abs. 2 VO-DV I)

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct RetentionGroupInfo {
    pub school_year: String,
    pub school_year_end: Option<String>,
    pub deadline: String,
    pub persons: u32,
    pub courses: Vec<String>,
    pub due: bool,
    pub soon: bool,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DeletionReportInfo {
    pub persons: u32,
    pub courses: u32,
    pub school_years: u32,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DeletionLogInfo {
    pub done_on: String,
    pub persons: u32,
    pub courses: u32,
    pub school_years: u32,
}

#[uniffi::export]
impl NokusStore {
    /// Löschung einer Person zurückstellen bis `until` mit Grund; `until` = None hebt es auf.
    pub fn set_retention_hold(
        &self,
        person_id: String,
        until: Option<String>,
        reason: String,
        today: String,
    ) -> Result<(), NokusError> {
        let until = until.as_deref().map(date).transpose()?;
        Ok(self
            .lock()?
            .set_retention_hold(id(&person_id)?, until, &reason, date(&today)?)?)
    }

    /// Zurückgestellte Löschungen (früheste zuerst); `expired`: Datum erreicht, Frist gilt wieder.
    pub fn retention_holds(&self, today: String) -> Result<Vec<RetentionHoldInfo>, NokusError> {
        Ok(self
            .lock()?
            .retention_holds(date(&today)?)?
            .into_iter()
            .map(|h| RetentionHoldInfo {
                person_id: h.person_id.to_string(),
                last_name: h.last_name,
                first_name: h.first_name,
                until: h.until.to_string(),
                reason: h.reason,
                expired: h.expired,
            })
            .collect())
    }

    /// Löschfristen je Schuljahr (früheste zuerst).
    pub fn retention_overview(&self, today: String) -> Result<Vec<RetentionGroupInfo>, NokusError> {
        Ok(self
            .lock()?
            .retention_overview(date(&today)?)?
            .into_iter()
            .map(|g| RetentionGroupInfo {
                school_year: g.school_year,
                school_year_end: g.school_year_end.map(|d| d.to_string()),
                deadline: g.deadline.to_string(),
                persons: g.persons,
                courses: g.courses,
                due: g.due,
                soon: g.soon,
            })
            .collect())
    }

    /// Alles löschen, dessen Frist erreicht ist (auch auf dem gekoppelten Gerät, über den Abgleich).
    pub fn delete_due_data(&self, today: String) -> Result<DeletionReportInfo, NokusError> {
        let r = self.lock()?.delete_due_data(date(&today)?)?;
        Ok(DeletionReportInfo {
            persons: r.persons,
            courses: r.courses,
            school_years: r.school_years,
        })
    }

    /// Löschprotokoll ohne Personendaten.
    pub fn deletion_log(&self) -> Result<Vec<DeletionLogInfo>, NokusError> {
        Ok(self
            .lock()?
            .deletion_log()?
            .into_iter()
            .map(|e| DeletionLogInfo {
                done_on: e.done_on,
                persons: e.persons,
                courses: e.courses,
                school_years: e.school_years,
            })
            .collect())
    }
}

// ---------------------------------------------------------------- Selbstdokumentation (§ 2 Abs. 2 VO-DV I)

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DocRowInfo {
    pub left: String,
    pub right: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DocSectionInfo {
    pub heading: String,
    pub paragraphs: Vec<String>,
    pub rows: Vec<DocRowInfo>,
    /// Text nach der Tabelle
    pub after: Vec<String>,
    pub checklist: Vec<String>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SelfDocInfo {
    pub title: String,
    pub subtitle: String,
    pub sections: Vec<DocSectionInfo>,
    pub footer: String,
    /// Geräte mit den Einstellungs-Schlüsseln für Eigentum und Bezeichnung (dieses zuerst)
    pub devices: Vec<DocDeviceInfo>,
}

/// Gerät in Abschnitt 6; `owner` ist `privat`, `dienstlich` oder leer. Gesetzt wird über
/// `set_setting(owner_key | name_key, …)`; Lehrkraft, Schule, Ort über `selfdoc_teacher`,
/// `selfdoc_school`, `selfdoc_place`, Datenschutzbeauftragte/r über `selfdoc_dpo`.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct DocDeviceInfo {
    pub label: String,
    pub owner_key: String,
    pub owner: String,
    pub name_key: String,
    pub name: String,
}

#[uniffi::export]
impl NokusStore {
    /// Anlage zur Genehmigung mit dem aktuellen Stand. `sync_mode`: "off", "wlan", "folder";
    /// `cloud_kit`: iCloud-Abgleich zwischen iPad und iPhone an (am PC None);
    /// `lock_minutes`: App-Sperre (iPad), None am PC; `hello_minutes`: Windows-Hello-Sperre (nur PC).
    #[allow(clippy::too_many_arguments)]
    pub fn self_documentation(
        &self,
        device: String,
        sync_mode: String,
        cloud_service: String,
        cloud_kit: Option<bool>,
        lock_minutes: Option<u32>,
        hello_minutes: Option<u32>,
        today: String,
    ) -> Result<SelfDocInfo, NokusError> {
        let d = self
            .lock()?
            .self_documentation(&nokus_core::selfdoc::SelfDocInput {
                device,
                sync_mode,
                cloud_service,
                cloudkit: cloud_kit.unwrap_or(false),
                lock_minutes,
                hello_minutes,
                today: date(&today)?,
            })?;
        Ok(SelfDocInfo {
            title: d.title,
            subtitle: d.subtitle,
            footer: d.footer,
            devices: d
                .devices
                .into_iter()
                .map(|v| DocDeviceInfo {
                    label: v.label,
                    owner_key: v.owner_key,
                    owner: v.owner,
                    name_key: v.name_key,
                    name: v.name,
                })
                .collect(),
            sections: d
                .sections
                .into_iter()
                .map(|s| DocSectionInfo {
                    heading: s.heading,
                    paragraphs: s.paragraphs,
                    after: s.after,
                    checklist: s.checklist,
                    rows: s
                        .rows
                        .into_iter()
                        .map(|(left, right)| DocRowInfo { left, right })
                        .collect(),
                })
                .collect(),
        })
    }
}

// ---------------------------------------------------------------- Dauerkürzel

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CodeEntryInfo {
    pub person_id: String,
    pub membership_id: String,
    pub last_name: String,
    pub first_name: String,
    /// „K07“, leer ohne Kürzel
    pub code: String,
    /// „9b_K07“, leer ohne Kürzel
    pub long: String,
    pub active: bool,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CodeListInfo {
    pub course_id: String,
    pub course_label: String,
    pub prefix: String,
    pub high: u32,
    pub entries: Vec<CodeEntryInfo>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct CodeImportRowInfo {
    pub line: u32,
    pub text: String,
    pub code: String,
    pub person_id: Option<String>,
    pub last_name: String,
    pub first_name: String,
    /// leer = wird übernommen
    pub problem: String,
}

#[uniffi::export]
impl NokusStore {
    /// Modul „Pseudonyme für Korrekturen“ (Standard aus).
    pub fn pseudonyms_on(&self) -> Result<bool, NokusError> {
        Ok(self.lock()?.pseudonyms_on()?)
    }

    pub fn set_pseudonyms_on(&self, on: bool) -> Result<(), NokusError> {
        Ok(self.lock()?.set_pseudonyms_on(on)?)
    }

    pub fn course_codes(
        &self,
        course_id: String,
        today: String,
    ) -> Result<CodeListInfo, NokusError> {
        let l = self.lock()?.course_codes(id(&course_id)?, date(&today)?)?;
        Ok(CodeListInfo {
            course_id: l.course.to_string(),
            course_label: l.course_label,
            prefix: l.prefix,
            high: l.high,
            entries: l
                .entries
                .into_iter()
                .map(|e| CodeEntryInfo {
                    person_id: e.person.to_string(),
                    membership_id: e.membership.to_string(),
                    last_name: e.last_name,
                    first_name: e.first_name,
                    code: e.code,
                    long: e.long,
                    active: e.active,
                })
                .collect(),
        })
    }

    /// Vergibt Kürzel an alle derzeitigen Mitglieder ohne (alphabetisch nach Nachname, nächste
    /// nie benutzte Nummer).
    pub fn assign_codes(&self, course_id: String, today: String) -> Result<u32, NokusError> {
        Ok(self.lock()?.assign_codes(id(&course_id)?, date(&today)?)?)
    }

    pub fn set_code_prefix(&self, course_id: String, prefix: String) -> Result<(), NokusError> {
        Ok(self.lock()?.set_code_prefix(id(&course_id)?, &prefix)?)
    }

    pub fn preview_code_import(
        &self,
        course_id: String,
        text: String,
        today: String,
    ) -> Result<Vec<CodeImportRowInfo>, NokusError> {
        Ok(self
            .lock()?
            .preview_code_import(id(&course_id)?, &text, date(&today)?)?
            .into_iter()
            .map(|r| CodeImportRowInfo {
                line: r.line,
                text: r.text,
                code: r.code,
                person_id: r.person.map(|p| p.to_string()),
                last_name: r.last_name,
                first_name: r.first_name,
                problem: r.problem,
            })
            .collect())
    }

    /// Übernimmt die Zeilen ohne Problem; Rückgabe = Zahl übernommener Kürzel.
    pub fn apply_code_import(
        &self,
        course_id: String,
        text: String,
        today: String,
    ) -> Result<u32, NokusError> {
        Ok(self
            .lock()?
            .apply_code_import(id(&course_id)?, &text, date(&today)?)?)
    }
}

// ---------------------------------------------------------------- Lerngruppe fortführen

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ContinuationInfo {
    pub course_id: String,
    pub label: String,
    pub school_year_label: String,
    pub members: u32,
    /// Vorschlag, z. B. „10b Deutsch“
    pub suggestion: String,
    /// schon fortgeführt als …, sonst leer
    pub continued_to: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ContinuationResult {
    pub course_id: String,
    pub added: u32,
}

#[uniffi::export]
impl NokusStore {
    /// Lerngruppen des Vorjahres, die sich ins Schuljahr `school_year_id` fortführen lassen.
    pub fn continuation_candidates(
        &self,
        school_year_id: String,
    ) -> Result<Vec<ContinuationInfo>, NokusError> {
        Ok(self
            .lock()?
            .continuation_candidates(id(&school_year_id)?)?
            .into_iter()
            .map(|c| ContinuationInfo {
                course_id: c.course.to_string(),
                label: c.label,
                school_year_label: c.school_year_label,
                members: c.members,
                suggestion: c.suggestion,
                continued_to: c.continued_to,
            })
            .collect())
    }

    /// Führt eine Lerngruppe mit ihren Personen und Dauerkürzeln im neuen Schuljahr fort.
    pub fn continue_course(
        &self,
        course_id: String,
        school_year_id: String,
        label: String,
        valid_from: String,
    ) -> Result<ContinuationResult, NokusError> {
        let (c, added) = self.lock()?.continue_course(
            id(&course_id)?,
            id(&school_year_id)?,
            &label,
            date(&valid_from)?,
        )?;
        Ok(ContinuationResult {
            course_id: c.to_string(),
            added,
        })
    }
}

// ---------------------------------------------------------------- Abgleich iPad ↔ PC

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PairingRecord {
    pub peer: String,
    pub label: String,
    pub created: String,
    pub check_code: String,
    /// Letzter Abgleich mit diesem Gerät (UTC, RFC 3339), falls schon einer war
    pub last_sync: Option<String>,
    /// Prüfcode auf diesem Gerät bestätigt; vorher gehen keine Daten hin und her
    pub confirmed: bool,
}

impl From<nokus_core::pairing::PairingInfo> for PairingRecord {
    fn from(p: nokus_core::pairing::PairingInfo) -> Self {
        Self {
            peer: p.peer,
            label: p.label,
            created: p.created,
            check_code: p.check_code,
            last_sync: p.last_sync,
            confirmed: p.confirmed,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct PairingAccepted {
    pub pairing: PairingRecord,
    /// Hallo-Nachricht: über den Ordner (`write_sync_hello`) oder beim ersten WLAN-Abgleich mitgeben
    pub hello: Vec<u8>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SyncStampRecord {
    /// lokale Änderungsnummer
    pub local: i64,
    /// Fingerabdruck der Dateien an dieses Gerät im Ordner (leer ohne Ordner)
    pub folder: String,
}

#[derive(Debug, Clone, Default, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct SyncResult {
    pub received_rows: u32,
    pub received_deletes: u32,
    pub conflicts: u32,
    pub notices: u32,
    pub written: u32,
    pub removed: u32,
    pub snapshot: bool,
    pub paired: Option<PairingRecord>,
    /// Dateien, die iCloud noch nicht geladen hat (Pfade); die App stößt das Laden an
    pub pending_downloads: Vec<String>,
    pub errors: Vec<String>,
    /// Ein Partner wurde getrennt eingerichtet (eigenes Schuljahr): nichts übernommen
    pub separate_setup: bool,
}

fn add_apply(r: &mut SyncResult, a: &nokus_core::replica::ApplyReport) {
    r.received_rows += a.rows;
    r.received_deletes += a.deletes;
    r.conflicts += a.conflicts;
    r.notices += a.notices;
    // Partner mit neuerer Fassung: Hinweis zum Aktualisieren (Datenbankprüfung 19.12.2026, H1)
    let hint = nokus_core::replica::NEWER_PEER_HINT.to_string();
    if a.newer_peer && !r.errors.contains(&hint) {
        r.errors.push(hint);
    }
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct ConflictRecord {
    pub id: i64,
    /// grade | changed_here_deleted_there | deleted_here_changed_there | orphan | duplicate | timetable
    pub kind: String,
    /// true: bitte entscheiden (Note); false: Hinweis zum Ausblenden
    pub needs_decision: bool,
    pub subject: String,
    pub text: String,
    pub local_value: String,
    pub remote_value: String,
    pub created: String,
}

fn conflict_kind(k: nokus_core::replica::ConflictKind) -> &'static str {
    use nokus_core::replica::ConflictKind as K;
    match k {
        K::Grade => "grade",
        K::ChangedHereDeletedThere => "changed_here_deleted_there",
        K::DeletedHereChangedThere => "deleted_here_changed_there",
        K::Orphan => "orphan",
        K::Duplicate => "duplicate",
        K::Timetable => "timetable",
    }
}

#[uniffi::export]
impl NokusStore {
    /// Gerätekennung (zufällig, ohne Personenbezug).
    pub fn device_id(&self) -> Result<String, NokusError> {
        Ok(self.lock()?.device_id()?)
    }

    /// Name dieses Geräts für andere Geräte (z. B. „iPhone“); geht beim Koppeln mit.
    pub fn device_name(&self) -> Result<Option<String>, NokusError> {
        Ok(self.lock()?.device_name()?)
    }

    pub fn set_device_name(&self, name: String) -> Result<(), NokusError> {
        Ok(self.lock()?.set_device_name(&name)?)
    }

    /// Kopplung beginnen: Inhalt für den QR-Code (15 Minuten gültig). `label`: Name des anderen
    /// Geräts, falls es seinen Namen nicht mitschickt.
    pub fn start_pairing(&self, label: String) -> Result<String, NokusError> {
        Ok(self.lock()?.start_pairing(&label)?)
    }

    pub fn cancel_pairing(&self) -> Result<(), NokusError> {
        Ok(self.lock()?.cancel_pairing()?)
    }

    /// Gescannten QR-Code übernehmen.
    pub fn accept_pairing(&self, qr: String, label: String) -> Result<PairingAccepted, NokusError> {
        let (info, hello) = self.lock()?.accept_pairing(&qr, &label)?;
        Ok(PairingAccepted {
            pairing: info.into(),
            hello,
        })
    }

    pub fn pairings(&self) -> Result<Vec<PairingRecord>, NokusError> {
        Ok(self
            .lock()?
            .pairings()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Die Lehrkraft bestätigt, dass auf beiden Geräten derselbe Prüfcode steht. Erst danach
    /// gehen Daten an dieses Gerät und kommen von ihm an (auf beiden Geräten nötig).
    /// `check_code`: der Prüfcode, den die Oberfläche dabei angezeigt hat. Ergibt der
    /// gespeicherte Schlüssel inzwischen einen anderen, wird nicht bestätigt.
    pub fn confirm_pairing(
        &self,
        peer: String,
        check_code: String,
    ) -> Result<PairingRecord, NokusError> {
        Ok(self.lock()?.confirm_pairing(&peer, &check_code)?.into())
    }

    pub fn unpair(&self, peer: String) -> Result<(), NokusError> {
        Ok(self.lock()?.unpair(&peer)?)
    }

    /// Billiger Stand für den Abgleich-Takt: Ändert sich `local` oder `folder`, lohnt ein Abgleich.
    pub fn sync_stamp(&self, dir: Option<String>) -> Result<SyncStampRecord, NokusError> {
        let dir = dir.map(PathBuf::from);
        let st = self.lock()?.sync_stamp(dir.as_deref())?;
        Ok(SyncStampRecord {
            local: st.local,
            folder: st.folder,
        })
    }

    /// Abgleich über den Ordner `dir`. `snapshot`: Pfad für die Sicherung vor dem Zusammenführen
    /// (neben der Datenbank, nicht im Cloud-Ordner).
    pub fn sync_folder(
        &self,
        dir: String,
        snapshot: Option<String>,
    ) -> Result<SyncResult, NokusError> {
        self.sync_folder_only(dir, snapshot, None)
    }

    /// Wie `sync_folder`, aber Pakete nur mit den Geräten `only` (Kennungen aus `pairings`).
    /// Für zwei Wege nebeneinander: iPad und iPhone über CloudKit, der PC über den Ordner.
    pub fn sync_folder_only(
        &self,
        dir: String,
        snapshot: Option<String>,
        only: Option<Vec<String>>,
    ) -> Result<SyncResult, NokusError> {
        let snap = snapshot.map(PathBuf::from);
        let rep =
            self.lock()?
                .sync_folder_only(&PathBuf::from(dir), snap.as_deref(), only.as_deref())?;
        let mut out = SyncResult {
            written: rep.written,
            removed: rep.removed,
            snapshot: rep.snapshot,
            paired: rep.paired.map(Into::into),
            pending_downloads: rep
                .pending_downloads
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect(),
            errors: rep.errors,
            separate_setup: rep.separate_setup,
            ..Default::default()
        };
        for (_, a) in &rep.received {
            add_apply(&mut out, a);
        }
        Ok(out)
    }

    /// Abgleich im WLAN mit dem gekoppelten Gerät `peer` unter `host:port` (Bonjour liefert beides).
    /// Blockiert bis zu einigen Sekunden – nicht im Haupt-Thread aufrufen.
    pub fn sync_wlan(
        &self,
        host: String,
        port: u16,
        peer: String,
        hello: Option<Vec<u8>>,
        snapshot: Option<String>,
    ) -> Result<SyncResult, NokusError> {
        use std::net::ToSocketAddrs;
        let addr = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|_| invalid("Die Adresse des PCs ist ungültig."))?
            .next()
            .ok_or_else(|| invalid("Die Adresse des PCs ist ungültig."))?;
        let snap = snapshot.map(PathBuf::from);
        // Datenbank nur für einzelne Schritte sperren, nicht während auf den PC gewartet wird:
        // Sonst hinge die ganze App an einer langsamen Verbindung (Sicherheitsprüfung
        // 14.12.2026, X-c22e5cb290).
        let rep = nokus_core::wlan::sync_connection(
            &self.inner,
            addr,
            &peer,
            hello.as_deref(),
            snap.as_deref(),
        )?;
        let mut out = SyncResult {
            snapshot: rep.snapshot,
            ..Default::default()
        };
        add_apply(&mut out, &rep.received);
        Ok(out)
    }

    /// Offene Einträge „Bitte entscheiden“ und Hinweise.
    pub fn sync_conflicts(&self) -> Result<Vec<ConflictRecord>, NokusError> {
        let store = self.lock()?;
        Ok(store
            .sync_conflicts()?
            .into_iter()
            .map(|c| {
                let d = store.describe_conflict(&c);
                ConflictRecord {
                    id: c.id,
                    kind: conflict_kind(c.kind).into(),
                    needs_decision: c.kind == nokus_core::replica::ConflictKind::Grade,
                    subject: d.subject,
                    text: d.text,
                    local_value: d.local_value,
                    remote_value: d.remote_value,
                    created: c.created,
                }
            })
            .collect())
    }

    /// Notenkonflikt entscheiden (`keep_local`: eigenen Wert behalten).
    pub fn resolve_conflict(&self, id: i64, keep_local: bool) -> Result<(), NokusError> {
        Ok(self.lock()?.resolve_conflict(id, keep_local)?)
    }

    pub fn dismiss_conflict(&self, id: i64) -> Result<(), NokusError> {
        Ok(self.lock()?.dismiss_conflict(id)?)
    }

    /// Verschlüsselte Kopie des eigenen Stands (für „Stand vor dem Abgleich“).
    pub fn snapshot_to(&self, path: String) -> Result<(), NokusError> {
        Ok(self.lock()?.snapshot_to(&PathBuf::from(path))?)
    }
}

/// Hallo-Nachricht der Kopplung in den Abgleichordner legen.
#[uniffi::export]
pub fn write_sync_hello(dir: String, hello: Vec<u8>) -> Result<(), NokusError> {
    nokus_core::folder::write_hello(&PathBuf::from(dir), &hello)?;
    Ok(())
}

/// Stand vor dem letzten Abgleich zurückholen. Die App schließt die Datenbank vorher und öffnet
/// sie danach neu; den Abgleich danach anhalten.
#[uniffi::export]
pub fn restore_sync_snapshot(
    db_path: String,
    snapshot_path: String,
    key: Vec<u8>,
) -> Result<(), NokusError> {
    let key = Zeroizing::new(key);
    Ok(nokus_core::folder::restore_snapshot(
        &PathBuf::from(db_path),
        &PathBuf::from(snapshot_path),
        &key,
    )?)
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct LegalNormInfo {
    pub id: String,
    pub title: String,
    pub source: String,
    pub text: String,
    pub in_app: String,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct LegalGroupInfo {
    pub title: String,
    pub norms: Vec<LegalNormInfo>,
}

#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct LegalBasisInfo {
    pub note: String,
    pub disclaimer: String,
    pub checked: String,
    pub sources: Vec<String>,
    pub groups: Vec<LegalGroupInfo>,
}

/// Rechtsgrundlagen (NRW) mit Wortlaut – eine Quelle für iPad und PC.
#[uniffi::export]
pub fn legal_basis() -> LegalBasisInfo {
    legal_info(nokus_core::legal::legal_basis())
}

/// Rechtsgrundlagen des Landes (Kürzel wie im Schuljahr, z. B. „NRW“, „NI“); `None`, solange
/// die Regeln des Landes nicht geprüft sind.
#[uniffi::export]
pub fn legal_basis_for(land: String) -> Option<LegalBasisInfo> {
    nokus_core::legal::legal_basis_for(&land).map(legal_info)
}

/// Regel zur Löschfrist des Landes für die Oberfläche.
#[derive(Debug, Clone, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct RetentionRuleInfo {
    /// Kurze Normangabe, z. B. „§ 9 Abs. 2 VO-DV I“
    pub norm: String,
    /// Erklärung in einem Absatz
    pub text: String,
}

/// Löschfrist-Regel des Landes (Kürzel wie im Schuljahr); ungeprüfte Länder: NRW-Regel mit Hinweis.
#[uniffi::export]
pub fn retention_rule(land: String) -> RetentionRuleInfo {
    let (norm, text) = nokus_core::retention::rule_for_land(&land);
    RetentionRuleInfo {
        norm: norm.into(),
        text: text.into(),
    }
}

fn legal_info(b: nokus_core::legal::LegalBasis) -> LegalBasisInfo {
    LegalBasisInfo {
        note: b.note,
        disclaimer: b.disclaimer,
        checked: b.checked,
        sources: b.sources,
        groups: b
            .groups
            .into_iter()
            .map(|g| LegalGroupInfo {
                title: g.title,
                norms: g
                    .norms
                    .into_iter()
                    .map(|n| LegalNormInfo {
                        id: n.id,
                        title: n.title,
                        source: n.source,
                        text: n.text,
                        in_app: n.in_app,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// Bonjour-Diensttyp des PCs.
#[uniffi::export]
pub fn sync_service_type() -> String {
    nokus_core::wlan::SERVICE_TYPE.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "BEGIN:VCALENDAR\n\
BEGIN:VEVENT\nUID:1\nSUMMARY:D 9b\nLOCATION:B104\nDTSTART;TZID=Europe/Berlin:20261106T094500\nDTEND;TZID=Europe/Berlin:20261106T111500\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:2\nSUMMARY:D 9b\nLOCATION:B104\nDTSTART;TZID=Europe/Berlin:20261113T094500\nDTEND;TZID=Europe/Berlin:20261113T111500\nEND:VEVENT\n\
END:VCALENDAR\n";

    #[test]
    fn schluessel_und_kennlinie_als_vorschau() {
        let s = grading_key_steps("92 1\nunsinn\n45 4-\n0 6".into());
        assert_eq!(s.len(), 3);
        assert_eq!(s[1].grade, "4\u{2212}");
        assert_eq!(s[2].min_percent, 0.0);
        assert!(grading_key_steps("".into()).is_empty());
        let tt = curve_values("teachertool".into());
        let g: Vec<&str> = tt.iter().map(|c| c.grade.as_str()).collect();
        assert_eq!(g, ["1+", "2", "3", "4\u{2212}", "6"]);
        assert_eq!(tt[0].symbol, "++");
        let lin = curve_values("linear".into());
        assert_eq!(lin[4].grade, "5");
        assert_eq!(lin[4].value, 5.0);
    }

    #[test]
    fn einrichtung_ueber_die_schnittstelle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db").to_string_lossy().to_string();
        let store = NokusStore::open(path, vec![9; 32]).unwrap();
        let y = store
            .create_school_year(
                "2026/27".into(),
                "2026-09-02".into(),
                "2027-07-16".into(),
                "2027-02-01".into(),
                "NRW".into(),
            )
            .unwrap();

        let props = preview_timetable(
            PLAN.into(),
            "2026-11-02".into(),
            "2026-09-02".into(),
            vec![],
            vec![],
        )
        .unwrap();
        assert_eq!(props.len(), 1);
        let weeks = timetable_weeks(PLAN.into(), "2026-11-02".into(), "2026-09-02".into()).unwrap();
        assert!(weeks.iter().any(|w| w.automatic));
        assert_eq!(store.bell_schedule().unwrap().len(), 8);
        store
            .set_bell_schedule(vec![BellPeriodInfo {
                number: 1,
                start: "08:00".into(),
                end: "08:45".into(),
            }])
            .unwrap();
        let bell = store.bell_schedule().unwrap();
        assert_eq!(free_cells(bell, true, vec![]).unwrap().len(), 5);
        store.set_bell_schedule(vec![]).unwrap();
        assert_eq!(store.bell_schedule().unwrap().len(), 8);
        assert_eq!((props[0].weekday, props[0].pattern.as_str()), (4, "all"));

        let a = SlotAssignment {
            course_label: "9b Deutsch".into(),
            weekday: props[0].weekday,
            start: props[0].start.clone(),
            end: props[0].end.clone(),
            periods: props[0].periods.clone(),
            pattern: props[0].pattern.clone(),
            room: props[0].room.clone(),
        };
        let s = store
            .apply_timetable(y.id.clone(), "2026-11-02".into(), vec![a])
            .unwrap();
        assert!(s.added > 20);

        let courses = store.courses(y.id.clone()).unwrap();
        assert_eq!(courses.len(), 1);
        let k = store.course_grading_key(courses[0].id.clone()).unwrap();
        assert!(!k.steps.is_empty());
        assert_eq!(k.steps.last().unwrap().min_percent, 0.0);
        let names = preview_names("Muster, Anna\n".into(), true);
        assert_eq!(
            store
                .add_members(courses[0].id.clone(), names, "2026-11-02".into())
                .unwrap(),
            1
        );
        let heute = store.lessons_on("2026-11-27".into()).unwrap();
        assert_eq!(heute.len(), 1);
        assert_eq!(heute[0].start, "09:45");

        // Unterricht: Eindruck setzen, Weiterspringen, Rückgängig über das Zeichen
        let l = heute[0].id.clone();
        let r = store.roster(l.clone()).unwrap();
        let anna = r.entries[0].person_id.clone();
        let token = store
            .set_impression(l.clone(), anna.clone(), Some("+".into()), None)
            .unwrap();
        assert_eq!(
            store.roster(l.clone()).unwrap().entries[0]
                .impression
                .as_deref(),
            Some("+")
        );
        assert_eq!(
            store.next_person(l.clone(), Some(anna), false).unwrap(),
            None
        );
        store.undo(token).unwrap();
        assert_eq!(store.roster(l).unwrap().entries[0].impression, None);

        // Kalender: Ferien + Feiertage nachträglich laden entfernt Stunden in den Ferien
        assert_eq!(store.lessons_on("2027-01-01".into()).unwrap().len(), 1);
        let c = store.load_official_calendar(y.id.clone()).unwrap();
        assert!(c.holidays_available);
        assert_eq!(c.public_holidays, 11);
        assert!(store.lessons_on("2027-01-01".into()).unwrap().is_empty());
        // zweimal laden verdoppelt nichts
        let n = store.calendar_entries(y.id.clone()).unwrap().len();
        store.load_official_calendar(y.id.clone()).unwrap();
        assert_eq!(store.calendar_entries(y.id.clone()).unwrap().len(), n);

        // Beweglicher Ferientag aus dem Vorschlag
        let v = store.movable_day_suggestions(y.id.clone()).unwrap();
        let fr = v.iter().find(|p| p.day == "2027-05-07").unwrap();
        assert_eq!(store.lessons_on(fr.day.clone()).unwrap().len(), 1);
        store
            .add_free_day(y.id.clone(), fr.day.clone(), fr.label.clone(), false)
            .unwrap();
        assert!(store.lessons_on(fr.day.clone()).unwrap().is_empty());
        let entry = store
            .calendar_entries(y.id.clone())
            .unwrap()
            .into_iter()
            .find(|e| e.kind == "movable_day")
            .unwrap();
        store.remove_calendar_entry(y.id.clone(), entry.id).unwrap();
        assert_eq!(store.lessons_on(fr.day.clone()).unwrap().len(), 1);
        assert_eq!(store.timetables(y.id.clone()).unwrap()[0].slots.len(), 1);

        // Ohne Bundesland: amtliche Termine verschwinden, selbst eingetragene bleiben
        let c = store
            .set_school_year_land(y.id.clone(), "XX".into())
            .unwrap();
        assert_eq!((c.holidays, c.public_holidays), (0, 0));
        assert!(store.calendar_entries(y.id.clone()).unwrap().is_empty());
        assert_eq!(store.lessons_on("2027-01-01".into()).unwrap().len(), 1);
        store
            .add_holiday_range(
                y.id.clone(),
                "2026-12-21".into(),
                "2027-01-02".into(),
                "Weihnachtsferien".into(),
                false,
            )
            .unwrap();
        store
            .add_holiday_range(
                y.id.clone(),
                "2027-05-07".into(),
                "2027-05-07".into(),
                "".into(),
                true,
            )
            .unwrap();
        assert!(store
            .add_holiday_range(
                y.id.clone(),
                "2027-01-05".into(),
                "2027-01-02".into(),
                "".into(),
                false
            )
            .is_err());
        store.load_official_calendar(y.id.clone()).unwrap();
        let e = store.calendar_entries(y.id.clone()).unwrap();
        assert_eq!(e.len(), 2);
        assert!(e
            .iter()
            .any(|x| x.kind == "public_holiday" && x.label == "Feiertag"));
        assert!(store.lessons_on("2027-01-01".into()).unwrap().is_empty());
        assert!(store.lessons_on("2027-05-07".into()).unwrap().is_empty());
        // zurück nach NRW: amtliche Termine kommen wieder
        let c = store
            .set_school_year_land(y.id.clone(), "NW".into())
            .unwrap();
        assert!(c.holidays_available && c.public_holidays == 11);

        // Notenschlüssel und Löschfrist selbst einstellen
        let k = store.grading_key("NW".into()).unwrap();
        assert!(!k.custom && k.text.starts_with("97 1+"));
        assert!(store.set_grading_key(Some("50 4\n60 5".into())).is_err());
        assert!(!store.grading_key("NW".into()).unwrap().custom);
        store.set_grading_key(Some("50 4\n0 6".into())).unwrap();
        let k = store.grading_key("NW".into()).unwrap();
        assert!(k.custom && k.text == "50 4\n0 6");
        store.set_grading_key(None).unwrap();
        assert!(!store.grading_key("NW".into()).unwrap().custom);
        store.set_retention_months(Some(12)).unwrap();
        assert_eq!(store.retention_months().unwrap(), Some(12));
        assert!(store.set_retention_months(Some(500)).is_err());

        // Noten42: Vorschau und Übernahme in eine Lerngruppe (erfundene Namen)
        let data = nokus_core::noten42::fixture(&[
            ("Ahrens", "Mila", 4, 501, &["GE-ZK2"]),
            ("Becker", "Jonas", 3, 502, &["GE-ZK2"]),
        ]);
        let p = preview_noten42(data.clone()).unwrap();
        assert_eq!(p.people.len(), 2);
        let n = store
            .import_noten42(
                courses[0].id.clone(),
                data.clone(),
                true,
                "2026-11-02".into(),
            )
            .unwrap();
        assert_eq!(n, 2);
        // erneut: keine Dubletten
        let again = store
            .import_noten42(courses[0].id.clone(), data, true, "2026-11-02".into())
            .unwrap();
        assert_eq!(again, 0);
        assert_eq!(
            store
                .members(courses[0].id.clone(), "2026-11-30".into())
                .unwrap()
                .len(),
            3
        );
    }
}
