//! Einrichtung und Kalenderpflege im Speicher: Schuljahr, Zeiträume, Ausnahmen,
//! Lerngruppen, Personen, Stundenplan-Versionen und erzeugte Stunden.
//!
//! Jede Schreiboperation schreibt die Tabelle **und** einen Eintrag ins Änderungsprotokoll
//! (`ops`) in derselben Transaktion.

use rusqlite::{params, OptionalExtension, Transaction};
use serde::Serialize;
use time::macros::format_description;
use time::{Date, Time, Weekday};
use uuid::Uuid;

use crate::calendar::{CalendarException, ExceptionKind, WeekPattern};
use crate::import::NameCandidate;
use crate::schedule::{self, ExistingLesson, LessonStatus, Slot, TimetableVersion};
use crate::store::Store;
use crate::CoreError;

/// Einstellung mit dem eigenen Notenschlüssel als Text ([`crate::grades::GradingKey::parse`]);
/// gilt für alle Lerngruppen und wird mit den anderen Geräten abgeglichen.
pub const GRADING_KEY_SETTING: &str = "grading_key";

// ---------------------------------------------------------------- Hilfen: Text ↔ Werte

pub(crate) fn d(s: &Date) -> String {
    s.to_string() // YYYY-MM-DD
}

pub(crate) fn t(s: &Time) -> String {
    s.format(format_description!("[hour]:[minute]"))
        .expect("gültiges Format")
}

pub(crate) fn pd(s: &str) -> Result<Date, CoreError> {
    Date::parse(s, format_description!("[year]-[month]-[day]"))
        .map_err(|_| CoreError::Data(format!("Datum „{s}“ unlesbar")))
}

pub(crate) fn pt(s: &str) -> Result<Time, CoreError> {
    Time::parse(s, format_description!("[hour]:[minute]"))
        .map_err(|_| CoreError::Data(format!("Uhrzeit „{s}“ unlesbar")))
}

pub(crate) fn pu(s: &str) -> Result<Uuid, CoreError> {
    Uuid::parse_str(s).map_err(|_| CoreError::Data(format!("ID „{s}“ unlesbar")))
}

fn kind_str(k: ExceptionKind) -> &'static str {
    match k {
        ExceptionKind::Holiday => "holiday",
        ExceptionKind::PublicHoliday => "public_holiday",
        ExceptionKind::MovableDay => "movable_day",
        ExceptionKind::PedagogicalDay => "pedagogical_day",
        ExceptionKind::Event => "event",
    }
}

fn kind_from(s: &str) -> Result<ExceptionKind, CoreError> {
    Ok(match s {
        "holiday" => ExceptionKind::Holiday,
        "public_holiday" => ExceptionKind::PublicHoliday,
        "movable_day" => ExceptionKind::MovableDay,
        "pedagogical_day" => ExceptionKind::PedagogicalDay,
        "event" => ExceptionKind::Event,
        other => return Err(CoreError::Data(format!("Unbekannte Ausnahme „{other}“"))),
    })
}

fn pattern_str(p: WeekPattern) -> &'static str {
    match p {
        WeekPattern::All => "all",
        WeekPattern::Odd => "odd",
        WeekPattern::Even => "even",
    }
}

fn pattern_from(s: &str) -> WeekPattern {
    match s {
        "odd" => WeekPattern::Odd,
        "even" => WeekPattern::Even,
        _ => WeekPattern::All,
    }
}

pub(crate) fn status_str(s: LessonStatus) -> &'static str {
    match s {
        LessonStatus::Planned => "planned",
        LessonStatus::Held => "held",
        LessonStatus::Cancelled => "cancelled",
        LessonStatus::Moved => "moved",
        LessonStatus::Special => "special",
    }
}

pub(crate) fn status_from(s: &str) -> LessonStatus {
    match s {
        "held" => LessonStatus::Held,
        "cancelled" => LessonStatus::Cancelled,
        "moved" => LessonStatus::Moved,
        "special" => LessonStatus::Special,
        _ => LessonStatus::Planned,
    }
}

fn weekday_from(n: u8) -> Weekday {
    let mut w = Weekday::Monday;
    for _ in 0..n {
        w = w.next();
    }
    w
}

/// Überträgt alle Einträge einer Stunde (Anwesenheit, Eindrücke, Markierungen, Merker, Thema)
/// auf eine andere Stunde. Kopieren und Löschen statt Umschreiben: So entstehen Löschmarken für
/// die alten Zeilen, und die anderen Geräte vollziehen den Umzug beim Abgleich nach. Was in der
/// Zielstunde schon steht, bleibt.
pub(crate) fn move_lesson_entries(
    tx: &Transaction<'_>,
    old: Uuid,
    new: Uuid,
) -> Result<(), CoreError> {
    for table in ["attendance", "impression", "quick_mark", "lesson_mark"] {
        let cols: Vec<String> = {
            let mut st = tx.prepare(&format!("PRAGMA table_info({table})"))?;
            let v = st
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            v.into_iter()
                .filter(|c| c != "hlc" && c != "origin" && c != "lseq")
                .collect()
        };
        let select: Vec<String> = cols
            .iter()
            .map(|c| {
                if c == "lesson" {
                    "?2".to_string()
                } else {
                    c.clone()
                }
            })
            .collect();
        tx.execute(
            &format!(
                "INSERT OR IGNORE INTO {table}({}) SELECT {} FROM {table} WHERE lesson = ?1",
                cols.join(", "),
                select.join(", ")
            ),
            params![old.to_string(), new.to_string()],
        )?;
        tx.execute(
            &format!("DELETE FROM {table} WHERE lesson = ?1"),
            [old.to_string()],
        )?;
    }
    tx.execute(
        "UPDATE lesson SET topic = o.topic, topic_source = o.topic_source
           FROM (SELECT topic, topic_source FROM lesson WHERE id = ?1) o
          WHERE lesson.id = ?2 AND lesson.topic = '' AND o.topic <> ''",
        params![old.to_string(), new.to_string()],
    )?;
    Ok(())
}

/// Früher: Eintrag ins Änderungsprotokoll `ops`. Seit 19.12.2026 (Datenbankprüfung, M4) schreibt
/// NoKuS dort nichts mehr: Gelesen wurde das Protokoll nie, der Abgleich arbeitet mit den Zeilen
/// selbst, und Zeitpunkte von Änderungen an Personen ohne Zweck zu speichern widerspricht der
/// Datensparsamkeit. Die Aufrufe bleiben vorerst stehen und können entfallen.
pub(crate) fn record<T: Serialize>(
    _tx: &rusqlite::Connection,
    _device: &str,
    _entity: &str,
    _id: &Uuid,
    _value: Option<&T>,
) -> Result<(), CoreError> {
    Ok(())
}

/// Das laufende Schuljahr aus `years` (nach Beginn sortiert): das, das `today` enthält, sonst
/// das zuletzt begonnene, sonst das früheste kommende.
pub fn running_year(years: &[SchoolYear], today: Date) -> Option<&SchoolYear> {
    years
        .iter()
        .find(|y| y.start <= today && today <= y.end)
        .or_else(|| years.iter().rev().find(|y| y.start <= today))
        .or_else(|| years.first())
}

/// Vorschlag für das nächste Schuljahr: Bezeichnung weitergezählt („2026/27“ → „2027/28“,
/// „Schuljahr 26/27“ → „Schuljahr 27/28“), Beginn und Ende ein Jahr später, zweites Halbjahr
/// ab 1. Februar. Die genauen Tage stehen meist erst mit den Ferien fest; die Lehrkraft prüft sie.
pub fn next_school_year(y: &SchoolYear) -> (String, Date, Date, Date) {
    // 29. Februar → 28. Februar, sonst derselbe Tag
    let plus = |d: Date| {
        Date::from_calendar_date(d.year() + 1, d.month(), d.day())
            .or_else(|_| Date::from_calendar_date(d.year() + 1, d.month(), d.day() - 1))
            .unwrap_or(d)
    };
    // Jede Zahl um eins erhöhen, zweistellige Endungen bleiben zweistellig (99 → 00)
    let mut label = String::new();
    let mut digits = String::new();
    let flush = |digits: &mut String, label: &mut String| {
        if !digits.is_empty() {
            let width = digits.len();
            let n: u64 = digits.parse().unwrap_or(0) + 1;
            let s = if width == 2 {
                format!("{:02}", n % 100)
            } else {
                format!("{n:0width$}")
            };
            label.push_str(&s);
            digits.clear();
        }
    };
    for ch in y.label.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else {
            flush(&mut digits, &mut label);
            label.push(ch);
        }
    }
    flush(&mut digits, &mut label);
    // Sind die Sommerferien des Landes hinterlegt, ergeben sie den ersten und letzten Schultag
    let (first, last) = crate::laender::school_days(&y.land, y.start.year() + 1);
    let start = first.unwrap_or_else(|| plus(y.start));
    let end = last.unwrap_or_else(|| plus(y.end));
    let second = Date::from_calendar_date(end.year(), time::Month::February, 1).unwrap_or(end);
    (label, start, end, second)
}

/// Ein Schuljahr zur Auswahl beim Einrichten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YearOption {
    pub label: String,
    pub start: Date,
    pub end: Date,
    pub second_half_start: Date,
    /// Ferien dieses Schuljahres sind für das Land hinterlegt
    pub holidays_known: bool,
}

/// So viele Schuljahre stehen beim Einrichten zur Auswahl.
pub const YEAR_OPTIONS: i32 = 4;

/// Schuljahre zur Auswahl: ohne vorhandenes Jahr ab dem laufenden (ab Juli dem kommenden), sonst
/// ab dem Jahr nach dem letzten vorhandenen. Erster und letzter Schultag aus den hinterlegten
/// Sommerferien des Landes, sonst 1. August bis 31. Juli; zweites Halbjahr ab 1. Februar.
pub fn year_options(land: &str, today: Date, existing: &[SchoolYear]) -> Vec<YearOption> {
    let summer = |d: Date| {
        if d.month() as u8 >= 7 {
            d.year()
        } else {
            d.year() - 1
        }
    };
    let first = existing
        .iter()
        .map(|y| summer(y.start) + 1)
        .max()
        .unwrap_or_else(|| summer(today));
    let day =
        |y: i32, m: time::Month, d: u8| Date::from_calendar_date(y, m, d).expect("gültiges Datum");
    (first..first + YEAR_OPTIONS)
        .map(|y| {
            let (s, e) = crate::laender::school_days(land, y);
            let start = s.unwrap_or_else(|| day(y, time::Month::August, 1));
            let end = e.unwrap_or_else(|| day(y + 1, time::Month::July, 31));
            YearOption {
                label: format!("{y}/{:02}", (y + 1).rem_euclid(100)),
                start,
                end,
                second_half_start: day(y + 1, time::Month::February, 1),
                holidays_known: crate::laender::code(land) != crate::laender::OHNE_LAND
                    && crate::laender::holidays(land, start, end).is_some(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------- Datentypen

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SchoolYear {
    pub id: Uuid,
    pub label: String,
    pub start: Date,
    pub end: Date,
    pub land: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Course {
    pub id: Uuid,
    pub school_year: Uuid,
    pub label: String,
    pub subject: String,
    pub level: String,
    pub course_type: String,
    pub code_prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub person_id: Uuid,
    pub membership_id: Uuid,
    pub last_name: String,
    pub first_name: String,
    pub valid_from: Date,
    pub valid_to: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lesson {
    pub id: Uuid,
    pub course_id: Uuid,
    pub course_label: String,
    pub date: Date,
    pub start: Time,
    pub end: Time,
    pub periods: Vec<u8>,
    pub room: String,
    pub status: LessonStatus,
    pub status_note: Option<String>,
    pub topic: String,
}

/// Eine Person für den Import (aus Namensliste oder Noten42).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportPerson {
    pub last_name: String,
    pub first_name: String,
    /// `m`, `w`, `d` oder leer – nur auf Wunsch der Lehrkraft gefüllt
    pub gender: String,
    /// Fremde Kennung zum Abgleich, z. B. `noten42:4548`
    pub source_ref: String,
}

/// Ergebnis nach dem Erzeugen bzw. Abgleichen der Stunden.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScheduleSummary {
    pub added: u32,
    pub kept: u32,
    pub removed: u32,
    /// Bleiben erhalten, weil sie Einträge haben oder manuell geändert wurden – zur Prüfung
    pub to_review: u32,
}

// ---------------------------------------------------------------- Schreiben und Lesen

impl Store {
    pub fn create_school_year(
        &mut self,
        label: &str,
        start: Date,
        end: Date,
        land: &str,
    ) -> Result<SchoolYear, CoreError> {
        let device = self.device_id()?;
        let y = SchoolYear {
            id: crate::syncmeta::stable_id(&format!("school_year|{}", label.trim())),
            label: label.into(),
            start,
            end,
            land: land.into(),
        };
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "INSERT INTO school_year(id, label, start, end, land) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![y.id.to_string(), y.label, d(&y.start), d(&y.end), y.land],
        )?;
        record(&tx, &device, "school_year", &y.id, Some(&y))?;
        tx.commit()?;
        Ok(y)
    }

    pub fn school_years(&self) -> Result<Vec<SchoolYear>, CoreError> {
        let mut st = self
            .conn()
            .prepare("SELECT id, label, start, end, land FROM school_year ORDER BY start")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        rows.map(|row| {
            let (id, label, s, e, land) = row?;
            Ok(SchoolYear {
                id: pu(&id)?,
                label,
                start: pd(&s)?,
                end: pd(&e)?,
                land,
            })
        })
        .collect()
    }

    /// Das Schuljahr, das die Oberfläche zeigt: das gewählte (`preferred`, falls es noch
    /// existiert), sonst das laufende (enthält `today`), sonst das zuletzt begonnene, sonst das
    /// früheste kommende. Ein schon angelegtes nächstes Schuljahr wird so erst mit seinem
    /// Beginn zum laufenden; bis dahin öffnet man es über den Umschalter.
    pub fn current_school_year(
        &self,
        today: Date,
        preferred: Option<Uuid>,
    ) -> Result<Option<SchoolYear>, CoreError> {
        let years = self.school_years()?;
        if let Some(y) = preferred.and_then(|p| years.iter().find(|y| y.id == p)) {
            return Ok(Some(y.clone()));
        }
        Ok(running_year(&years, today).cloned())
    }

    /// Setzt das Bundesland des Schuljahres (Kürzel wie in `laender::LAENDER`). Ferien und
    /// Feiertage lädt danach `load_official_calendar` neu.
    pub fn set_school_year_land(&mut self, year: Uuid, land: &str) -> Result<(), CoreError> {
        if !crate::laender::is_known(land) {
            return Err(CoreError::Data(format!("Unbekanntes Bundesland „{land}“.")));
        }
        let mut y = self
            .school_years()?
            .into_iter()
            .find(|s| s.id == year)
            .ok_or_else(|| CoreError::Data("Schuljahr nicht gefunden.".into()))?;
        y.land = crate::laender::code(land);
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "UPDATE school_year SET land = ?2 WHERE id = ?1",
            params![y.id.to_string(), y.land],
        )?;
        record(&tx, &device, "school_year", &y.id, Some(&y))?;
        tx.commit()?;
        Ok(())
    }

    /// Beginn des 2. Halbjahres, wenn die Halbjahre schon angelegt sind.
    pub fn second_half_start(&self, year: Uuid) -> Result<Option<Date>, CoreError> {
        let s: Option<String> = self
            .conn()
            .query_row(
                "SELECT start FROM period WHERE school_year = ?1 AND kind = 'half'
                   AND course IS NULL AND idx = 2",
                [year.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        s.as_deref().map(pd).transpose()
    }

    /// Schuljahr korrigieren: Name, erster und letzter Schultag. Die Halbjahre folgen (das 2.
    /// beginnt wie bisher, wenn nichts anderes angegeben ist). Die Stunden gleicht danach
    /// `apply_schedule` ab; Stunden mit Einträgen außerhalb des neuen Zeitraums bleiben.
    pub fn update_school_year(
        &mut self,
        year: Uuid,
        label: &str,
        start: Date,
        end: Date,
        second_half_start: Option<Date>,
    ) -> Result<SchoolYear, CoreError> {
        let label = label.trim();
        if label.is_empty() {
            return Err(CoreError::Data(
                "Bitte einen Namen für das Schuljahr angeben.".into(),
            ));
        }
        if end <= start {
            return Err(CoreError::Data(
                "Das Schuljahresende liegt vor dem Beginn.".into(),
            ));
        }
        let years = self.school_years()?;
        if years.iter().any(|y| y.id != year && y.label == label) {
            return Err(CoreError::Data(format!(
                "Ein Schuljahr „{label}“ gibt es schon."
            )));
        }
        let mut y = years
            .into_iter()
            .find(|s| s.id == year)
            .ok_or_else(|| CoreError::Data("Schuljahr nicht gefunden.".into()))?;
        let half = match second_half_start {
            Some(h) => Some(h),
            None => self.second_half_start(year)?,
        };
        if let Some(h) = half {
            if h <= start || h > end {
                return Err(CoreError::Data(
                    "Das 2. Halbjahr muss im Schuljahr beginnen – bitte die Halbjahresgrenze mit anpassen."
                        .into(),
                ));
            }
        }
        y.label = label.to_string();
        y.start = start;
        y.end = end;
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "UPDATE school_year SET label = ?2, start = ?3, end = ?4 WHERE id = ?1",
            params![y.id.to_string(), y.label, d(&y.start), d(&y.end)],
        )?;
        record(&tx, &device, "school_year", &y.id, Some(&y))?;
        tx.commit()?;
        if let Some(h) = half {
            self.set_half_years(&y, h)?;
        }
        Ok(y)
    }

    /// Bundesland des Schuljahres (Kürzel, `NRW` → `NW`).
    pub fn school_year_land(&self, year: Uuid) -> Result<String, CoreError> {
        let land: String = self.conn().query_row(
            "SELECT land FROM school_year WHERE id = ?1",
            [year.to_string()],
            |r| r.get(0),
        )?;
        Ok(crate::laender::code(&land))
    }

    /// Land des Schuljahres, zu dem die Lerngruppe gehört (Kürzel wie `laender::code`).
    pub fn course_land(&self, course: Uuid) -> Result<String, CoreError> {
        let land: String = self.conn().query_row(
            "SELECT sy.land FROM course c JOIN school_year sy ON sy.id = c.school_year WHERE c.id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?;
        Ok(crate::laender::code(&land))
    }

    /// Notenschlüssel für Prozentwerte der Lerngruppe: der eigene Schlüssel aus den Einstellungen
    /// ([`GRADING_KEY_SETTING`]) für die Sek I, sonst nach Land und Stufe
    /// ([`crate::grades::GradingKey::for_land`]). Die Oberstufe rechnet immer mit dem Schlüssel
    /// des Landes: Der eigene Schlüssel ist der der Fachkonferenz für Klassenarbeiten.
    pub fn grading_key(&self, course: Uuid) -> Result<crate::grades::GradingKey, CoreError> {
        let (land, label) = self.land_and_label(course)?;
        self.grading_key_for(&land, &label)
    }

    /// Wie [`Self::grading_key`], dazu die Stufe der Lerngruppe (für die Anzeige in Punkten).
    pub fn grading_key_with_stage(
        &self,
        course: Uuid,
    ) -> Result<(crate::grades::GradingKey, crate::laender::Stage), CoreError> {
        let (land, label) = self.land_and_label(course)?;
        let stage = crate::laender::stage(&land, &label);
        Ok((self.grading_key_for(&land, &label)?, stage))
    }

    /// Land (mit Startjahr, [`crate::laender::in_year`]) und Name einer Lerngruppe – für Stufe,
    /// Vorlage und Notenschlüssel.
    pub(crate) fn land_and_label(&self, course: Uuid) -> Result<(String, String), CoreError> {
        let (land, label, start): (String, String, String) = self.conn().query_row(
            "SELECT sy.land, c.label, sy.start FROM course c JOIN school_year sy ON sy.id = c.school_year WHERE c.id = ?1",
            [course.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok((crate::laender::in_year(&land, pd(&start)?), label))
    }

    /// Hinweise zu den Halbjahren (B24, Entscheidung 11.12.2026): In Sachsen endet das
    /// Kurshalbjahr 12/I vor Weihnachten, das der Klasse 11 erst im Februar (VwV
    /// Schuljahresablauf 2026/27, Teil C; § 22 Abs. 1 SOGYA: jährlich neu festgesetzt). Solange
    /// eine Lerngruppe „12 …“ keine eigene Halbjahresgrenze hat, ein Hinweis je Lerngruppe.
    pub fn period_hints(&self, school_year: Uuid) -> Result<Vec<String>, CoreError> {
        if self.school_year_land(school_year)? != "SN" {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for c in self.courses(school_year)? {
            let first = c.label.split_whitespace().next().unwrap_or_default();
            let digits: String = first.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            if digits != "12" || self.periods_for(c.id)?.course_specific {
                continue;
            }
            out.push(format!(
                "{}: In Sachsen endet das Kurshalbjahr 12/I vor Weihnachten. Lege im Notenbuch unter „Zeiträume dieser Lerngruppe …“ die eigene Halbjahresgrenze fest.",
                c.label
            ));
        }
        Ok(out)
    }

    /// Was sich an der Rechnung einer Lerngruppe ändert, wenn ihr Land oder Name wechselt
    /// (B8, zweite Runde): Stufe und Notenschlüssel hängen an beidem, Vorlage und Skala nicht.
    /// `None`, wenn sich nichts ändert.
    fn course_effects(
        &self,
        course: Uuid,
        land: &str,
        label: &str,
    ) -> Result<Option<String>, CoreError> {
        use crate::laender::Stage;
        let (old_land, old_label) = self.land_and_label(course)?;
        let name = |s: Stage| match s {
            Stage::SekI => "Sek I",
            Stage::Einfuehrung => "Einführungsphase",
            Stage::Qualifikation => "Qualifikationsphase",
        };
        let (s0, s1) = (
            crate::laender::stage(&old_land, &old_label),
            crate::laender::stage(land, label),
        );
        let (k0, k1) = (
            self.grading_key_for(&old_land, &old_label)?,
            self.grading_key_for(land, label)?,
        );
        let mut parts = Vec::new();
        if s0 != s1 {
            parts.push(format!("zählt dann als {} statt {}", name(s1), name(s0)));
        }
        if k0.thresholds != k1.thresholds {
            let n: i64 = self.conn().query_row(
                "SELECT count(*) FROM assessment a JOIN grade_node g ON g.id = a.node
                 WHERE g.course = ?1 AND a.scale = 'percent'",
                [course.to_string()],
                |r| r.get(0),
            )?;
            parts.push(if n > 0 {
                format!(
                    "Notenschlüssel „{}“ statt „{}“ – {n} Prozent-Leistung{} ergeben dann andere Noten",
                    k1.label,
                    k0.label,
                    if n == 1 { "" } else { "en" }
                )
            } else {
                format!("Notenschlüssel „{}“ statt „{}“", k1.label, k0.label)
            });
        }
        Ok((!parts.is_empty()).then(|| format!("{old_label}: {}.", parts.join("; "))))
    }

    /// Teilnoten dürfen hier nicht gerundet in die Kursnote eingehen (A13, zweite Runde):
    /// Thüringen, Qualifikationsphase – „Zwischenrundungen sind nicht zulässig“ (§ 74 Abs. 11
    /// ThürSchulO); Bayern, Qualifikationsphase – die Endpunktzahl ist der Durchschnitt aus der
    /// Schulaufgabe und dem *Durchschnitt* der kleinen Leistungsnachweise, gerundet wird nur
    /// „das Ergebnis“ (§ 29 Abs. 2 GSO). Eine von Hand gesetzte ganze Teilnote wäre eine
    /// Zwischenrundung. Sek I und Einführungsphase sind frei. Geprüft 11.12.2026.
    pub fn no_rounded_parts(&self, course: Uuid) -> Result<bool, CoreError> {
        let (land, label) = self.land_and_label(course)?;
        Ok(matches!(crate::laender::code(&land).as_str(), "TH" | "BY")
            && crate::laender::stage(&land, &label) == crate::laender::Stage::Qualifikation)
    }

    /// Folgen eines Landwechsels für alle Lerngruppen des Schuljahres, zum Anzeigen vor dem
    /// Bestätigen. Leer = an der Rechnung ändert sich nichts.
    pub fn land_change_effects(&self, year: Uuid, land: &str) -> Result<Vec<String>, CoreError> {
        let start = self
            .school_years()?
            .into_iter()
            .find(|y| y.id == year)
            .ok_or_else(|| CoreError::Data("Schuljahr nicht gefunden.".into()))?
            .start;
        let land = crate::laender::in_year(land, start);
        let mut out = Vec::new();
        for c in self.courses(year)? {
            out.extend(self.course_effects(c.id, &land, &c.label)?);
        }
        Ok(out)
    }

    /// Folgen einer Umbenennung (z. B. „Q1 Deutsch“ → „Deutsch Q1“ wird zur Sek I).
    pub fn rename_effects(&self, course: Uuid, label: &str) -> Result<Vec<String>, CoreError> {
        let (land, _) = self.land_and_label(course)?;
        Ok(self
            .course_effects(course, &land, label.trim())?
            .into_iter()
            .collect())
    }

    fn grading_key_for(
        &self,
        land: &str,
        label: &str,
    ) -> Result<crate::grades::GradingKey, CoreError> {
        // In MV ist der Landesschlüssel verbindlich (§ 4 Abs. 3 LeistBewVO M-V), ein eigener
        // Schlüssel ersetzt ihn nicht (A14, zweite Runde).
        if crate::laender::stage(land, label) == crate::laender::Stage::SekI
            && crate::laender::code(land) != "MV"
        {
            if let Some(text) = self.setting(GRADING_KEY_SETTING)? {
                if let Ok(key) = crate::grades::GradingKey::parse(&text) {
                    return Ok(key);
                }
            }
        }
        Ok(crate::grades::GradingKey::for_land(land, label))
    }

    /// Legt die Halbjahresgrenze fest (jedes Schuljahr neu, Entscheidung 25.11.2026).
    /// Erzeugt zwei Halbjahre; Quartale folgen in M3 mit dem Notenbuch.
    pub fn set_half_years(
        &mut self,
        school_year: &SchoolYear,
        second_half_start: Date,
    ) -> Result<(), CoreError> {
        if second_half_start <= school_year.start || second_half_start > school_year.end {
            return Err(CoreError::Data(
                "Die Halbjahresgrenze muss im Schuljahr liegen.".into(),
            ));
        }
        let device = self.device_id()?;
        let first_end = second_half_start
            .previous_day()
            .expect("nach Schuljahresbeginn");
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "DELETE FROM period WHERE school_year = ?1 AND kind = 'half' AND course IS NULL",
            [school_year.id.to_string()],
        )?;
        for (idx, (s, e)) in [
            (school_year.start, first_end),
            (second_half_start, school_year.end),
        ]
        .into_iter()
        .enumerate()
        {
            let id = crate::syncmeta::stable_id(&format!(
                "period|{}|global|half|{}",
                school_year.id,
                idx + 1
            ));
            tx.execute(
                "INSERT INTO period(id, school_year, kind, idx, start, end) VALUES (?1, ?2, 'half', ?3, ?4, ?5)",
                params![id.to_string(), school_year.id.to_string(), idx as i64 + 1, d(&s), d(&e)],
            )?;
            record(&tx, &device, "period", &id, Some(&(idx + 1, d(&s), d(&e))))?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_exceptions(
        &mut self,
        school_year: Uuid,
        exceptions: &[CalendarException],
        source: &str,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        for e in exceptions {
            let courses =
                serde_json::to_string(&e.course_ids).map_err(|x| CoreError::Data(x.to_string()))?;
            // Feste Kennungen (Ferien, Feiertage) gelten je Schuljahr: Sommerferien berühren das
            // alte und das neue Jahr und dürfen dort nicht dieselbe Kennung tragen
            let mut e = e.clone();
            if e.id.get_version_num() == 5 {
                e.id = crate::syncmeta::stable_id(&format!("{school_year}|{}", e.id));
            }
            let e = &e;
            tx.execute(
                "INSERT INTO calendar_exception(id, school_year, kind, start, end, label, course_ids, source)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    e.id.to_string(),
                    school_year.to_string(),
                    kind_str(e.kind),
                    d(&e.start),
                    d(&e.end),
                    e.label,
                    courses,
                    source
                ],
            )?;
            record(&tx, &device, "calendar_exception", &e.id, Some(e))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Entfernt Kalenderausnahmen eines Schuljahres – alle der genannten Arten oder einzelne IDs.
    pub fn remove_exceptions(
        &mut self,
        school_year: Uuid,
        kinds: &[ExceptionKind],
        ids: &[Uuid],
    ) -> Result<u32, CoreError> {
        let victims: Vec<Uuid> = self
            .exceptions(school_year)?
            .into_iter()
            .filter(|e| kinds.contains(&e.kind) || ids.contains(&e.id))
            .map(|e| e.id)
            .collect();
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        for id in &victims {
            tx.execute(
                "DELETE FROM calendar_exception WHERE id = ?1",
                [id.to_string()],
            )?;
            record::<()>(&tx, &device, "calendar_exception", id, None)?;
        }
        tx.commit()?;
        Ok(victims.len() as u32)
    }

    /// Entfernt nur die amtlich geladenen Ferien und Feiertage eines Schuljahres (Quelle `nrw`,
    /// `ftg-…`, `ferien-…`); selbst eingetragene und aus einer eigenen ics gelesene bleiben. Für
    /// den Wechsel zu „ohne Bundesland“.
    pub fn remove_official_exceptions(&mut self, school_year: Uuid) -> Result<u32, CoreError> {
        let victims: Vec<String> = {
            let mut st = self.conn().prepare(
                "SELECT id FROM calendar_exception WHERE school_year = ?1
                 AND (source = 'nrw' OR source LIKE 'ftg-%' OR source LIKE 'ferien-%')",
            )?;
            let rows = st.query_map([school_year.to_string()], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        for id in &victims {
            tx.execute("DELETE FROM calendar_exception WHERE id = ?1", [id])?;
            record::<()>(&tx, &device, "calendar_exception", &pu(id)?, None)?;
        }
        tx.commit()?;
        Ok(victims.len() as u32)
    }

    pub fn exceptions(&self, school_year: Uuid) -> Result<Vec<CalendarException>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT id, kind, start, end, label, course_ids FROM calendar_exception
             WHERE school_year = ?1 ORDER BY start",
        )?;
        let rows = st.query_map([school_year.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (id, kind, s, e, label, courses) = row?;
            Ok(CalendarException {
                id: pu(&id)?,
                kind: kind_from(&kind)?,
                start: pd(&s)?,
                end: pd(&e)?,
                label,
                course_ids: serde_json::from_str(&courses)
                    .map_err(|x| CoreError::Data(x.to_string()))?,
            })
        })
        .collect()
    }

    pub fn create_course(
        &mut self,
        school_year: Uuid,
        label: &str,
        subject: &str,
        level: &str,
        course_type: &str,
    ) -> Result<Course, CoreError> {
        let device = self.device_id()?;
        let c = Course {
            id: crate::syncmeta::stable_id(&format!("course|{school_year}|{}", label.trim())),
            school_year,
            label: label.trim().into(),
            subject: subject.into(),
            level: level.into(),
            course_type: course_type.into(),
            // Stabiles Präfix für Dauerkürzel: Stufe bzw. Klasse zum Zeitpunkt der Anlage
            code_prefix: label.split_whitespace().next().unwrap_or("").into(),
        };
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "INSERT INTO course(id, school_year, label, subject, level, course_type, code_prefix)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                c.id.to_string(),
                school_year.to_string(),
                c.label,
                c.subject,
                c.level,
                c.course_type,
                c.code_prefix
            ],
        )?;
        record(&tx, &device, "course", &c.id, Some(&c))?;
        tx.commit()?;
        Ok(c)
    }

    /// Lerngruppe umbenennen (Kennung und Dauerkürzel bleiben). Der Name muss im Schuljahr frei sein.
    pub fn rename_course(&mut self, course: Uuid, label: &str) -> Result<(), CoreError> {
        let label = label.trim();
        if label.is_empty() {
            return Err(CoreError::Data(
                "Die Lerngruppe braucht einen Namen.".into(),
            ));
        }
        let taken: i64 = self.conn().query_row(
            "SELECT count(*) FROM course WHERE school_year = (SELECT school_year FROM course WHERE id = ?1)
               AND id <> ?1 AND label = ?2 COLLATE NOCASE",
            params![course.to_string(), label],
            |r| r.get(0),
        )?;
        if taken > 0 {
            return Err(CoreError::Data(format!(
                "Eine Lerngruppe „{label}“ gibt es in diesem Schuljahr schon."
            )));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE course SET label = ?2 WHERE id = ?1",
            params![course.to_string(), label],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Lerngruppe nicht gefunden.".into()));
        }
        record(&tx, &device, "course", &course, Some(&label))?;
        tx.commit()?;
        Ok(())
    }

    /// Was einer Lerngruppe schon eingetragen ist (0 = sie kann gelöscht werden): Leistungen,
    /// Noten, Mahnungen, Notizen, Listen und Stunden mit Einträgen.
    pub fn course_entry_count(&self, course: Uuid) -> Result<i64, CoreError> {
        let c = course.to_string();
        let mut n: i64 = 0;
        for sql in [
            "SELECT count(*) FROM assessment a JOIN grade_node g ON g.id = a.node WHERE g.course = ?1",
            "SELECT count(*) FROM set_grade WHERE course = ?1",
            "SELECT count(*) FROM set_part_grade WHERE course = ?1",
            "SELECT count(*) FROM year_grade WHERE course = ?1",
            "SELECT count(*) FROM warning WHERE course = ?1",
            "SELECT count(*) FROM feedback_given WHERE course = ?1",
            "SELECT count(*) FROM closing_mark WHERE course = ?1",
            "SELECT count(*) FROM grade_flag WHERE course = ?1",
            "SELECT count(*) FROM person_note WHERE course = ?1",
            "SELECT count(*) FROM checklist WHERE course = ?1",
            "SELECT count(*) FROM lesson WHERE course = ?1 AND trim(topic) <> ''",
            "SELECT count(*) FROM attendance x JOIN lesson l ON l.id = x.lesson WHERE l.course = ?1",
            "SELECT count(*) FROM impression x JOIN lesson l ON l.id = x.lesson WHERE l.course = ?1",
            "SELECT count(*) FROM quick_mark x JOIN lesson l ON l.id = x.lesson WHERE l.course = ?1",
            "SELECT count(*) FROM lesson_mark x JOIN lesson l ON l.id = x.lesson WHERE l.course = ?1",
        ] {
            n += self.conn().query_row(sql, [&c], |r| r.get::<_, i64>(0))?;
        }
        Ok(n)
    }

    /// Versehentlich angelegte Lerngruppe löschen – nur, solange nichts eingetragen ist. Nimmt
    /// Stunden, Stundenplan-Termine, Mitgliedschaften, Sitzplan und Notenbuchgerüst mit; Personen,
    /// die in keiner anderen Lerngruppe sind, ebenso.
    pub fn delete_course(&mut self, course: Uuid) -> Result<(), CoreError> {
        if self.course_entry_count(course)? > 0 {
            return Err(CoreError::Data(
                "In dieser Lerngruppe ist schon etwas eingetragen. Gelöscht werden kann nur eine leere Lerngruppe; umbenennen geht immer.".into(),
            ));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let c = course.to_string();
        let persons: Vec<String> = {
            let mut st = tx.prepare("SELECT DISTINCT person FROM membership WHERE course = ?1")?;
            let rows = st.query_map([&c], |r| r.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        for sql in [
            "DELETE FROM lesson WHERE course = ?1",
            "DELETE FROM timetable_slot WHERE course = ?1",
            "DELETE FROM seat WHERE course = ?1",
            "DELETE FROM seat_layout WHERE course = ?1",
            "DELETE FROM member_gap WHERE course = ?1",
            "DELETE FROM membership_pause WHERE course = ?1",
            "DELETE FROM membership WHERE course = ?1",
            "DELETE FROM grade_node WHERE course = ?1",
            "DELETE FROM grade_book WHERE course = ?1",
            "DELETE FROM year_share WHERE course = ?1",
            "DELETE FROM period WHERE course = ?1",
            "DELETE FROM course WHERE id = ?1",
        ] {
            tx.execute(sql, [&c])?;
        }
        for p in persons {
            let elsewhere: i64 = tx.query_row(
                "SELECT count(*) FROM membership WHERE person = ?1",
                [&p],
                |r| r.get(0),
            )?;
            if elsewhere == 0 {
                tx.execute("DELETE FROM seat WHERE person = ?1", [&p])?;
                tx.execute("DELETE FROM person WHERE id = ?1", [&p])?;
            }
        }
        record::<()>(&tx, &device, "course", &course, None)?;
        tx.commit()?;
        Ok(())
    }

    pub fn courses(&self, school_year: Uuid) -> Result<Vec<Course>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT id, label, subject, level, course_type, code_prefix FROM course
             WHERE school_year = ?1 ORDER BY label",
        )?;
        let rows = st.query_map([school_year.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (id, label, subject, level, course_type, code_prefix) = row?;
            Ok(Course {
                id: pu(&id)?,
                school_year,
                label,
                subject,
                level,
                course_type,
                code_prefix,
            })
        })
        .collect()
    }

    /// Fügt Personen aus einer bestätigten Namensliste einer Lerngruppe hinzu.
    /// Wer (gleicher Vor- und Nachname) schon aktiv in der Lerngruppe ist, wird übersprungen.
    /// Gibt die Anzahl neu aufgenommener Personen zurück.
    pub fn add_members(
        &mut self,
        course: Uuid,
        names: &[NameCandidate],
        valid_from: Date,
    ) -> Result<u32, CoreError> {
        let people: Vec<ImportPerson> = names
            .iter()
            .map(|n| ImportPerson {
                last_name: n.last_name.clone(),
                first_name: n.first_name.clone(),
                gender: String::new(),
                source_ref: String::new(),
            })
            .collect();
        self.add_people(course, &people, valid_from)
    }

    /// Wie `add_members`, aber mit fremder Kennung (z. B. Noten42-ID) und optionalem Geschlecht.
    /// Abgleich zuerst über die Kennung, dann über Vor- und Nachname – so entstehen bei erneutem
    /// Import keine Dubletten, auch wenn sich die Schreibweise eines Namens geändert hat.
    pub fn add_people(
        &mut self,
        course: Uuid,
        people: &[ImportPerson],
        valid_from: Date,
    ) -> Result<u32, CoreError> {
        // Alle, die je in dieser Lerngruppe waren (auch fortgeführte, die erst mit dem
        // Schuljahresbeginn zählen, und Ausgetretene): (Person, Nachname, Vorname, Kennung)
        let existing: Vec<(String, String, String, String)> = {
            let mut st = self.conn().prepare(
                "SELECT DISTINCT p.id, p.last_name, p.first_name, p.source_ref
                 FROM membership m JOIN person p ON p.id = m.person WHERE m.course = ?1",
            )?;
            let rows = st.query_map([course.to_string()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        let same = |a: &str, b: &str| {
            crate::names::nfc(a.trim()).to_lowercase() == crate::names::nfc(b.trim()).to_lowercase()
        };
        let device = self.device_id()?;
        let now = crate::timestamp::now();
        let tx = self.conn_mut().transaction()?;
        let mut added = 0;
        // Jede vorhandene Person deckt höchstens einen Listeneintrag ab: Steht ein Name in der
        // Liste zweimal, in der Lerngruppe aber nur einmal, kommt die zweite Person dazu
        // (zwei SuS mit gleichem Namen). Erneutes Einlesen derselben Liste bleibt ohne Dubletten.
        let mut used: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for n in people {
            let (last, first) = (
                crate::names::nfc(n.last_name.trim()),
                crate::names::nfc(n.first_name.trim()),
            );
            let (last, first) = (last.as_str(), first.as_str());
            if last.is_empty() {
                continue;
            }
            let has_ref = !n.source_ref.is_empty();
            if let Some(e) = existing.iter().find(|e| has_ref && e.3 == n.source_ref) {
                used.insert(e.0.as_str());
                continue;
            }
            // Bei Kennung zählt nur eine Person ohne Kennung als „dieselbe“: Zwei Noten42-
            // Personen mit gleichem Namen und verschiedener Kennung sind zwei Personen.
            if let Some(e) = existing.iter().find(|e| {
                !used.contains(e.0.as_str())
                    && same(&e.1, last)
                    && same(&e.2, first)
                    && (!has_ref || e.3.is_empty())
            }) {
                used.insert(e.0.as_str());
                // Schon da (z. B. aus einer Textliste oder fortgeführt): die Noten42-Kennung
                // nachtragen, damit der Export die Person findet
                if has_ref && e.3.is_empty() {
                    tx.execute(
                        "UPDATE person SET source_ref = ?2 WHERE id = ?1",
                        params![e.0, n.source_ref],
                    )?;
                }
                continue;
            }
            // Personen aus Noten42 haben eine feste Kennung (gleich auf allen Geräten). Steht
            // dieselbe Person schon in einer anderen eigenen Lerngruppe, bleibt es dieselbe Person.
            let pid = if has_ref {
                crate::syncmeta::stable_id(&format!("person|{}", n.source_ref))
            } else {
                Uuid::now_v7()
            };
            let mid = crate::syncmeta::stable_id(&format!("membership|{pid}|{course}"));
            tx.execute(
                "INSERT OR IGNORE INTO person(id, last_name, first_name, gender, source_ref, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![pid.to_string(), last, first, n.gender, n.source_ref, now],
            )?;
            tx.execute(
                "INSERT INTO membership(id, person, course, valid_from, reason) VALUES (?1, ?2, ?3, ?4, 'import')",
                params![mid.to_string(), pid.to_string(), course.to_string(), d(&valid_from)],
            )?;
            record(&tx, &device, "person", &pid, Some(&(last, first)))?;
            record(
                &tx,
                &device,
                "membership",
                &mid,
                Some(&(pid, course, d(&valid_from))),
            )?;
            added += 1;
        }
        tx.commit()?;
        Ok(added)
    }

    /// Mitglieder irgendwann im Zeitraum `from`–`to` (z. B. ein Halbjahr), alphabetisch. Wer im
    /// Halbjahr ausgetreten oder erst dazugekommen ist, gehört dazu – fürs Notenbuch, die
    /// Abschluss-Prüfliste und den Noten42-Export.
    pub fn members_between(
        &self,
        course: Uuid,
        from: Date,
        to: Date,
    ) -> Result<Vec<Member>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT p.id, m.id, p.last_name, p.first_name, m.valid_from, m.valid_to
             FROM membership m JOIN person p ON p.id = m.person
             WHERE m.course = ?1 AND m.valid_from <= ?3 AND (m.valid_to IS NULL OR m.valid_to >= ?2)
             ORDER BY nokus_name_key(p.last_name), nokus_name_key(p.first_name)",
        )?;
        let rows = st.query_map(params![course.to_string(), d(&from), d(&to)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        let all: Vec<Member> = rows
            .map(|row| {
                let (pid, mid, last, first, from, to) = row?;
                Ok(Member {
                    person_id: pu(&pid)?,
                    membership_id: pu(&mid)?,
                    last_name: last,
                    first_name: first,
                    valid_from: pd(&from)?,
                    valid_to: to.as_deref().map(pd).transpose()?,
                })
            })
            .collect::<Result<_, CoreError>>()?;
        // Wer im ganzen Zeitraum pausiert (gegangen und erst danach wiedergekommen), fehlt
        let pauses = self.pauses(course)?;
        Ok(all
            .into_iter()
            .filter(|m| match pauses.get(&m.person_id) {
                None => true,
                Some(ps) => {
                    let a = from.max(m.valid_from);
                    let b = m.valid_to.map_or(to, |t| t.min(to));
                    !crate::classroom::paused_throughout(ps, a, b)
                }
            })
            .collect())
    }

    /// Aktive Mitglieder einer Lerngruppe an einem Tag, alphabetisch.
    pub fn members(&self, course: Uuid, on: Date) -> Result<Vec<Member>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT p.id, m.id, p.last_name, p.first_name, m.valid_from, m.valid_to
             FROM membership m JOIN person p ON p.id = m.person
             WHERE m.course = ?1 AND m.valid_from <= ?2 AND (m.valid_to IS NULL OR m.valid_to >= ?2)
               AND NOT EXISTS (SELECT 1 FROM membership_pause x WHERE x.course = m.course
                               AND x.person = m.person AND x.start <= ?2 AND x.end >= ?2)
             ORDER BY nokus_name_key(p.last_name), nokus_name_key(p.first_name)",
        )?;
        let rows = st.query_map(params![course.to_string(), d(&on)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        rows.map(|row| {
            let (pid, mid, last, first, from, to) = row?;
            Ok(Member {
                person_id: pu(&pid)?,
                membership_id: pu(&mid)?,
                last_name: last,
                first_name: first,
                valid_from: pd(&from)?,
                valid_to: to.as_deref().map(pd).transpose()?,
            })
        })
        .collect()
    }

    /// Speichert eine Stundenplan-Version (gilt ab `valid_from`).
    pub fn save_timetable(
        &mut self,
        school_year: Uuid,
        valid_from: Date,
        slots: &[Slot],
        source: &str,
    ) -> Result<Uuid, CoreError> {
        let device = self.device_id()?;
        let id = Uuid::now_v7();
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "INSERT INTO timetable_version(id, school_year, valid_from, source, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id.to_string(),
                school_year.to_string(),
                d(&valid_from),
                source,
                crate::timestamp::now()
            ],
        )?;
        for s in slots {
            tx.execute(
                "INSERT INTO timetable_slot(id, version, course, weekday, start, end, periods, pattern, room)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    s.id.to_string(),
                    id.to_string(),
                    s.course_id.to_string(),
                    s.weekday.number_days_from_monday() as i64,
                    t(&s.start),
                    t(&s.end),
                    serde_json::to_string(&s.periods).map_err(|e| CoreError::Data(e.to_string()))?,
                    pattern_str(s.pattern),
                    s.room
                ],
            )?;
        }
        record(
            &tx,
            &device,
            "timetable_version",
            &id,
            Some(&(d(&valid_from), slots)),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn timetable_versions(
        &self,
        school_year: Uuid,
    ) -> Result<Vec<TimetableVersion>, CoreError> {
        let mut vs = self
            .conn()
            .prepare("SELECT id, valid_from FROM timetable_version WHERE school_year = ?1 ORDER BY valid_from, id")?;
        let versions: Vec<(String, String)> = vs
            .query_map([school_year.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (vid, from) in versions {
            let mut ss = self.conn().prepare(
                "SELECT id, course, weekday, start, end, periods, pattern, room FROM timetable_slot WHERE version = ?1",
            )?;
            let slots = ss
                .query_map([&vid], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                })?
                .map(|row| {
                    let (id, course, wd, s, e, periods, pattern, room) = row?;
                    Ok(Slot {
                        id: pu(&id)?,
                        course_id: pu(&course)?,
                        weekday: weekday_from(wd as u8),
                        start: pt(&s)?,
                        end: pt(&e)?,
                        periods: serde_json::from_str(&periods)
                            .map_err(|x| CoreError::Data(x.to_string()))?,
                        pattern: pattern_from(&pattern),
                        room,
                    })
                })
                .collect::<Result<Vec<_>, CoreError>>()?;
            out.push(TimetableVersion {
                id: pu(&vid)?,
                valid_from: pd(&from)?,
                slots,
            });
        }
        Ok(out)
    }

    /// Erzeugt bzw. gleicht die Stunden ab `from` bis Schuljahresende ab.
    /// Stunden mit Einträgen oder manuellen Änderungen werden nie gelöscht.
    pub fn apply_schedule(
        &mut self,
        school_year: &SchoolYear,
        from: Date,
    ) -> Result<ScheduleSummary, CoreError> {
        let versions = self.timetable_versions(school_year.id)?;
        let exceptions = self.exceptions(school_year.id)?;
        let mut planned = schedule::generate(
            &versions,
            &exceptions,
            from.max(school_year.start),
            school_year.end,
        );
        // Lerngruppen mit eigenem, kürzerem Schuljahr (z. B. Q2 bis zum Abitur)
        let course_ends = self.course_year_ends(school_year.id)?;
        planned.retain(|p| {
            course_ends
                .get(&p.course_id)
                .is_none_or(|end| p.date <= *end)
        });

        let existing: Vec<ExistingLesson> = {
            let mut st = self.conn().prepare(
                "SELECT l.id, l.course, l.date, l.start, l.manually_changed FROM lesson l
                 JOIN course c ON c.id = l.course WHERE c.school_year = ?1 AND l.date >= ?2",
            )?;
            let rows = st.query_map(params![school_year.id.to_string(), d(&from)], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            rows.map(|row| {
                let (id, course, date, start, manual) = row?;
                Ok(ExistingLesson {
                    id: pu(&id)?,
                    course_id: pu(&course)?,
                    date: pd(&date)?,
                    start: pt(&start)?,
                    manually_changed: manual != 0,
                    has_entries: false, // wird unten gefüllt
                })
            })
            .collect::<Result<_, CoreError>>()?
        };
        let mut existing = existing;
        for e in &mut existing {
            e.has_entries = self.lesson_has_entries(e.id)?;
        }

        let r = schedule::reconcile(&existing, &planned, from);
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        // Bestehende, nicht von Hand geänderte Stunden übernehmen den neuen Status
        // (z. B. „entfällt“ durch eine Klassenfahrt oder wieder „geplant“ nach ihrer Löschung).
        for p in &planned {
            if let Some(e) = existing
                .iter()
                .find(|e| !e.manually_changed && (e.course_id, e.date, e.start) == p.key())
            {
                tx.execute(
                    "UPDATE lesson SET status = ?2, status_note = ?3 WHERE id = ?1
                     AND (status IS NOT ?2 OR status_note IS NOT ?3)",
                    params![e.id.to_string(), status_str(p.status), p.status_note],
                )?;
                // Gleicher Beginn, aber neues Ende, andere Stundenzahl oder anderer Raum (z. B.
                // aus der Einzel- wird eine Doppelstunde): übernehmen, sonst zählen Fehlstunden falsch
                let periods = serde_json::to_string(&p.periods)
                    .map_err(|e| CoreError::Data(e.to_string()))?;
                tx.execute(
                    "UPDATE lesson SET end = ?2, periods = ?3, room = ?4, slot = ?5 WHERE id = ?1
                     AND (end IS NOT ?2 OR periods IS NOT ?3 OR room IS NOT ?4 OR slot IS NOT ?5)",
                    params![
                        e.id.to_string(),
                        t(&p.end),
                        periods,
                        p.room,
                        p.slot_id.to_string()
                    ],
                )?;
            }
        }
        for id in &r.remove {
            tx.execute(
                "DELETE FROM lesson_mark WHERE lesson = ?1",
                [id.to_string()],
            )?;
            tx.execute("DELETE FROM lesson WHERE id = ?1", [id.to_string()])?;
            record::<()>(&tx, &device, "lesson", id, None)?;
        }
        for l in &r.add {
            // Feste Kennung: dieselbe Stunde hat auf jedem Gerät dieselbe ID
            let id = crate::syncmeta::stable_id(&format!(
                "lesson|{}|{}|{}",
                l.course_id,
                d(&l.date),
                t(&l.start)
            ));
            tx.execute(
                "INSERT INTO lesson(id, course, date, start, end, periods, slot, room, status, status_note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    id.to_string(),
                    l.course_id.to_string(),
                    d(&l.date),
                    t(&l.start),
                    t(&l.end),
                    serde_json::to_string(&l.periods).map_err(|e| CoreError::Data(e.to_string()))?,
                    l.slot_id.to_string(),
                    l.room,
                    status_str(l.status),
                    l.status_note
                ],
            )?;
            record(&tx, &device, "lesson", &id, Some(l))?;
        }
        // Einträge alter Stunden in die neue Stunde desselben Tages übernehmen
        for (old, i) in &r.moved {
            let l = &r.add[*i];
            let new = crate::syncmeta::stable_id(&format!(
                "lesson|{}|{}|{}",
                l.course_id,
                d(&l.date),
                t(&l.start)
            ));
            move_lesson_entries(&tx, *old, new)?;
            tx.execute("DELETE FROM lesson WHERE id = ?1", [old.to_string()])?;
            record::<()>(&tx, &device, "lesson", old, None)?;
        }
        tx.commit()?;
        Ok(ScheduleSummary {
            added: (r.add.len() - r.moved.len()) as u32,
            kept: (r.keep.len() + r.moved.len()) as u32,
            removed: r.remove.len() as u32,
            to_review: r.review.len() as u32,
        })
    }

    /// Stunden eines Tages (für „Heute“), nach Beginn sortiert.
    pub fn lessons_on(&self, date: Date) -> Result<Vec<Lesson>, CoreError> {
        self.lessons_where("l.date = ?1", &[&d(&date)])
    }

    /// Kursbuch: alle Stunden einer Lerngruppe im Zeitraum, nach Datum und Beginn.
    pub fn lessons_of_course(
        &self,
        course: Uuid,
        from: Date,
        to: Date,
    ) -> Result<Vec<Lesson>, CoreError> {
        self.lessons_where(
            "l.course = ?1 AND l.date BETWEEN ?2 AND ?3",
            &[&course.to_string(), &d(&from), &d(&to)],
        )
    }

    fn lessons_where(
        &self,
        filter: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<Lesson>, CoreError> {
        let mut st = self.conn().prepare(&format!(
            "SELECT l.id, l.course, c.label, l.date, l.start, l.end, l.periods, l.room, l.status,
                    l.status_note, l.topic
             FROM lesson l JOIN course c ON c.id = l.course
             WHERE {filter} ORDER BY l.date, l.start"
        ))?;
        let rows = st.query_map(args, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, String>(10)?,
            ))
        })?;
        rows.map(|row| {
            let (id, course, label, date, s, e, periods, room, status, note, topic) = row?;
            Ok(Lesson {
                id: pu(&id)?,
                course_id: pu(&course)?,
                course_label: label,
                date: pd(&date)?,
                start: pt(&s)?,
                end: pt(&e)?,
                periods: serde_json::from_str(&periods)
                    .map_err(|x| CoreError::Data(x.to_string()))?,
                room,
                status: status_from(&status),
                status_note: note,
                topic,
            })
        })
        .collect()
    }

    /// Anzahl gespeicherter Stunden einer Lerngruppe (Diagnose, Tests).
    pub fn lesson_count(&self, course: Uuid) -> Result<u32, CoreError> {
        let n: Option<i64> = self
            .conn()
            .query_row(
                "SELECT count(*) FROM lesson WHERE course = ?1",
                [course.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(n.unwrap_or(0) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::BellSchedule;
    use crate::import::{parse_name_list, NameOrder};
    use crate::store::KEY_LEN;
    use time::macros::{date, time};

    #[test]
    fn laufendes_und_gewaehltes_schuljahr() {
        let (_d, mut s) = open();
        let alt = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NW",
            )
            .unwrap();
        let neu = s
            .create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "NW",
            )
            .unwrap();
        let cur =
            |s: &Store, d: Date, p: Option<Uuid>| s.current_school_year(d, p).unwrap().unwrap().id;
        // Im Juli: das alte läuft noch, das neue ist schon angelegt
        assert_eq!(cur(&s, date!(2027 - 07 - 10), None), alt.id);
        assert_eq!(cur(&s, date!(2027 - 07 - 10), Some(neu.id)), neu.id);
        // Ab August das neue, das alte bleibt wählbar
        assert_eq!(cur(&s, date!(2027 - 08 - 02), None), neu.id);
        assert_eq!(cur(&s, date!(2027 - 08 - 02), Some(alt.id)), alt.id);
        // Gelöschte Wahl fällt auf das laufende zurück; vor allem Beginn das früheste
        assert_eq!(cur(&s, date!(2027 - 08 - 02), Some(Uuid::nil())), neu.id);
        assert_eq!(cur(&s, date!(2026 - 06 - 01), None), alt.id);
        // Nach dem Ende aller Jahre das zuletzt begonnene
        assert_eq!(cur(&s, date!(2029 - 01 - 01), None), neu.id);
    }

    #[test]
    fn schuljahre_zur_auswahl() {
        let labels = |o: &[YearOption]| o.iter().map(|y| y.label.clone()).collect::<Vec<_>>();
        // Ohne Schuljahr: ab dem laufenden, im Juli schon ab dem kommenden
        let o = year_options("NW", date!(2027 - 06 - 10), &[]);
        assert_eq!(labels(&o), ["2026/27", "2027/28", "2028/29", "2029/30"]);
        assert_eq!(
            year_options("NW", date!(2027 - 07 - 01), &[])[0].label,
            "2027/28"
        );
        // Schultage und Ferien aus dem Kalender des Landes
        assert!(o.iter().all(|y| y.holidays_known));
        assert_eq!(
            (Some(o[1].start), Some(o[1].end)),
            crate::laender::school_days("NW", 2027)
        );
        assert!(o[0].end < o[1].start);
        assert_eq!(o[1].second_half_start, date!(2028 - 02 - 01));
        // Mit vorhandenem Schuljahr: ab dem folgenden, auch wenn das laufende noch läuft
        let old = SchoolYear {
            id: Uuid::nil(),
            label: "Mein Jahr".into(),
            start: date!(2026 - 08 - 31),
            end: date!(2027 - 07 - 16),
            land: "NW".into(),
        };
        let o = year_options("NW", date!(2026 - 12 - 21), &[old]);
        assert_eq!(o[0].label, "2027/28");
        // Nicht hinterlegt: 1.8. bis 31.7., und das ist erkennbar
        let o = year_options("NW", date!(2034 - 10 - 01), &[]);
        assert!(!o[0].holidays_known);
        assert_eq!(
            (o[0].start, o[0].end),
            (date!(2034 - 08 - 01), date!(2035 - 07 - 31))
        );
        // Ohne Bundesland gibt es keine hinterlegten Ferien
        assert!(!year_options("XX", date!(2026 - 10 - 01), &[])[0].holidays_known);
        assert_eq!(
            year_options("XX", date!(2098 - 10 - 01), &[])[1].label,
            "2099/00"
        );
    }

    #[test]
    fn vorschlag_fuer_das_naechste_schuljahr() {
        let y = |label: &str| SchoolYear {
            id: Uuid::nil(),
            label: label.into(),
            start: date!(2026 - 08 - 31),
            end: date!(2027 - 07 - 31),
            land: "NW".into(),
        };
        let (label, start, end, second) = next_school_year(&y("2026/27"));
        assert_eq!(label, "2027/28");
        // NRW: Sommerferien 2027 bis 31.08., 2028 ab Montag 10.07.
        assert_eq!((start, end), (date!(2027 - 09 - 01), date!(2028 - 07 - 07)));
        assert_eq!(second, date!(2028 - 02 - 01));
        // ohne Bundesland: ein Jahr weiter
        let mut ohne = y("2026/27");
        ohne.land = crate::laender::OHNE_LAND.into();
        let (_, start, end, _) = next_school_year(&ohne);
        assert_eq!((start, end), (date!(2027 - 08 - 31), date!(2028 - 07 - 31)));
        assert_eq!(next_school_year(&y("Schuljahr 26/27")).0, "Schuljahr 27/28");
        assert_eq!(next_school_year(&y("2099/00")).0, "2100/01");
        assert_eq!(next_school_year(&y("SJ 99/00")).0, "SJ 00/01");
        assert_eq!(next_school_year(&y("Mein Jahr")).0, "Mein Jahr");
    }

    fn open() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db"), &[3u8; KEY_LEN]).unwrap();
        (dir, s)
    }

    #[test]
    fn einrichtung_von_schuljahr_bis_heute() {
        let (_dir, mut s) = open();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 09 - 02),
                date!(2027 - 07 - 16),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        s.add_exceptions(
            y.id,
            &[CalendarException {
                id: Uuid::now_v7(),
                kind: ExceptionKind::Holiday,
                start: date!(2026 - 12 - 23),
                end: date!(2027 - 01 - 06),
                label: "Weihnachtsferien".into(),
                course_ids: vec![],
            }],
            "ics",
        )
        .unwrap();

        let c = s.create_course(y.id, "9b Deutsch", "D", "9", "").unwrap();
        assert_eq!(c.code_prefix, "9b");
        let names = parse_name_list("Muster, Anna\nBeispiel, Ben\n", NameOrder::LastFirst);
        assert_eq!(s.add_members(c.id, &names, y.start).unwrap(), 2);
        // Zweiter Import derselben Liste erzeugt keine Dubletten
        assert_eq!(s.add_members(c.id, &names, y.start).unwrap(), 0);
        let m = s.members(c.id, date!(2026 - 11 - 26)).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].last_name, "Beispiel");
        // Zwei SuS mit gleichem Namen: steht der Name zweimal in der Liste, kommt die zweite dazu
        let twice = parse_name_list("Muster, Anna\nMuster, Anna\n", NameOrder::LastFirst);
        assert_eq!(s.add_members(c.id, &twice, y.start).unwrap(), 1);
        assert_eq!(s.add_members(c.id, &twice, y.start).unwrap(), 0);
        assert_eq!(s.members(c.id, date!(2026 - 11 - 26)).unwrap().len(), 3);

        let bell = BellSchedule::asgsg();
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c.id,
            weekday: Weekday::Friday,
            start: time!(9:45),
            end: time!(11:15),
            periods: bell.periods_for(time!(9:45), time!(11:15)),
            pattern: WeekPattern::All,
            room: "B104".into(),
        };
        s.save_timetable(y.id, y.start, &[slot], "ical").unwrap();
        let sum = s.apply_schedule(&y, y.start).unwrap();
        assert!(
            sum.added > 30,
            "erwartet gut 35 Freitage, erhalten {}",
            sum.added
        );
        // Erneutes Anwenden ändert nichts
        let again = s.apply_schedule(&y, y.start).unwrap();
        assert_eq!((again.added, again.removed), (0, 0));
        assert_eq!(again.kept, sum.added);

        let heute = s.lessons_on(date!(2026 - 11 - 27)).unwrap();
        assert_eq!(heute.len(), 1);
        assert_eq!(heute[0].course_label, "9b Deutsch");
        assert_eq!(heute[0].periods, vec![3, 4]);
        // Ferien: keine Stunde am 01.01.2027 (Freitag)
        assert!(s.lessons_on(date!(2027 - 01 - 01)).unwrap().is_empty());

        // Das Änderungsprotokoll bleibt leer (seit 19.12.2026, M4)
        assert!(sum.added > 0);
        assert_eq!(s.status().unwrap().op_count, 0);
    }

    #[test]
    fn noten42_import_mit_kennung_ohne_dubletten() {
        let (_dir, mut s) = open();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 09 - 02),
                date!(2027 - 07 - 16),
                "NRW",
            )
            .unwrap();
        let c = s
            .create_course(y.id, "Q2 Geschichte ZK", "GE", "Q2", "ZK")
            .unwrap();
        let file = crate::noten42::parse(&crate::noten42::fixture(&[
            ("Muster", "Anna", 4, 101, &["GE-ZK2"]),
            ("Beispiel", "Ben", 3, 102, &["GE-ZK2"]),
        ]))
        .unwrap();
        let people: Vec<ImportPerson> = file
            .students
            .iter()
            .map(|p| ImportPerson {
                last_name: p.last_name.clone(),
                first_name: p.first_name.clone(),
                gender: String::new(), // Geschlecht nicht gewünscht
                source_ref: format!("noten42:{}", p.internal_id),
            })
            .collect();
        assert_eq!(s.add_people(c.id, &people, y.start).unwrap(), 2);
        // Erneuter Import, Name geändert, Kennung gleich → keine Dublette
        let mut again = people.clone();
        again[0].first_name = "Anna-Lena".into();
        assert_eq!(s.add_people(c.id, &again, y.start).unwrap(), 0);
        assert_eq!(s.members(c.id, y.start).unwrap().len(), 2);
    }

    #[test]
    fn halbjahresgrenze_muss_im_schuljahr_liegen() {
        let (_dir, mut s) = open();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 09 - 02),
                date!(2027 - 07 - 16),
                "NRW",
            )
            .unwrap();
        assert!(s.set_half_years(&y, date!(2027 - 08 - 01)).is_err());
    }

    #[test]
    fn leere_lerngruppe_loeschen_und_umbenennen() {
        use crate::grades::{NodeKind, Scale};
        let (_d, mut s) = open();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 26),
                date!(2027 - 07 - 02),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s
            .create_course(y.id, "9b Deutsch", "D", "9", "")
            .unwrap()
            .id;
        let d = s
            .create_course(y.id, "9b Geschichte", "GE", "9", "")
            .unwrap()
            .id;
        s.add_people(
            c,
            &[person("Muster", "Mia", ""), person("Beispiel", "Ben", "")],
            date!(2026 - 08 - 26),
        )
        .unwrap();
        s.add_people(d, &[person("Muster", "Mia", "")], date!(2026 - 08 - 26))
            .unwrap();
        let book = s.gradebook(c, 1, 0, date!(2026 - 10 - 01)).unwrap();

        // Umbenennen: frei wählbar, aber nicht doppelt
        assert!(s.rename_course(c, "9B geschichte").is_err());
        s.rename_course(c, "9b Deutsch (Förder)").unwrap();

        // Mit Leistung: nicht löschbar
        let node = book
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let a = s
            .add_assessment(node, "KA 1", date!(2026 - 10 - 01), Scale::GradesTendency)
            .unwrap();
        assert!(s.delete_course(c).is_err());
        s.delete_assessment(a).unwrap();

        // Leer: weg, samt Ben; Mia bleibt für Geschichte
        s.delete_course(c).unwrap();
        let labels: Vec<String> = s
            .courses(y.id)
            .unwrap()
            .into_iter()
            .map(|c| c.label)
            .collect();
        assert_eq!(labels, vec!["9b Geschichte".to_string()]);
        let people: i64 = s
            .conn()
            .query_row("SELECT count(*) FROM person", [], |r| r.get(0))
            .unwrap();
        assert_eq!(people, 1);
        let broken: i64 = s
            .conn()
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(broken, 0);
    }

    fn person(last: &str, first: &str, r: &str) -> ImportPerson {
        ImportPerson {
            last_name: last.into(),
            first_name: first.into(),
            gender: String::new(),
            source_ref: r.into(),
        }
    }

    #[test]
    fn noten42_person_in_zwei_kursen_und_kennung_nachtragen() {
        let (_d, mut s) = open();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 26),
                date!(2027 - 07 - 02),
                "NRW",
            )
            .unwrap();
        let d = s.create_course(y.id, "Q2 D", "D", "Q2", "").unwrap().id;
        let g = s.create_course(y.id, "Q2 GE", "GE", "Q2", "").unwrap().id;
        let from = date!(2026 - 08 - 26);
        // dieselbe Person aus zwei Noten42-Dateien: kein UNIQUE-Fehler, eine Person
        s.add_people(d, &[person("Muster", "Anna", "noten42:7")], from)
            .unwrap();
        assert_eq!(
            s.add_people(g, &[person("Muster", "Anna", "noten42:7")], from)
                .unwrap(),
            1
        );
        let (pd_, pg) = (s.members(d, from).unwrap(), s.members(g, from).unwrap());
        assert_eq!(pd_[0].person_id, pg[0].person_id);
        // per Textliste angelegt, später Noten42: keine Dublette, Kennung wird nachgetragen
        let t = s.create_course(y.id, "Q2 PL", "PL", "Q2", "").unwrap().id;
        s.add_people(t, &[person("Beispiel", "Ben", "")], from)
            .unwrap();
        assert_eq!(
            s.add_people(t, &[person("beispiel", "Ben", "noten42:9")], from)
                .unwrap(),
            0
        );
        let r: String = s
            .conn()
            .query_row(
                "SELECT source_ref FROM person WHERE last_name = 'Beispiel'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(r, "noten42:9");
        // Klassenliste in den Ferien in eine fortgeführte Gruppe (Mitglied erst ab Schuljahresbeginn)
        s.add_people(t, &[person("Später", "Sina", "")], date!(2026 - 09 - 01))
            .unwrap();
        assert_eq!(
            s.add_people(t, &[person("Später", "Sina", "")], from)
                .unwrap(),
            0
        );
    }

    #[test]
    fn ferien_im_sommer_in_beiden_schuljahren() {
        let (_d, mut s) = open();
        let a = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let b = s
            .create_school_year(
                "2027/28",
                date!(2027 - 07 - 01),
                date!(2028 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let sommer = CalendarException {
            id: crate::syncmeta::stable_id("holiday|2027-07-12|2027-08-24"),
            kind: ExceptionKind::Holiday,
            start: date!(2027 - 07 - 12),
            end: date!(2027 - 08 - 24),
            label: "Sommerferien".into(),
            course_ids: vec![],
        };
        s.add_exceptions(a.id, std::slice::from_ref(&sommer), "nrw")
            .unwrap();
        s.add_exceptions(b.id, &[sommer], "nrw").unwrap();
        assert_eq!(s.exceptions(a.id).unwrap().len(), 1);
        assert_eq!(s.exceptions(b.id).unwrap().len(), 1);
    }

    #[test]
    fn leistung_wandert_ins_halbjahr_ihres_datums_und_gewichte_bleiben() {
        use crate::grades::{NodeKind, Scale};
        let (_d, mut s) = open();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 26),
                date!(2027 - 07 - 02),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s
            .create_course(y.id, "9b Deutsch", "D", "9", "")
            .unwrap()
            .id;
        // Gewicht im 1. Halbjahr ändern, danach erst das 2. Halbjahr öffnen
        let b1 = s.gradebook(c, 1, 0, date!(2026 - 10 - 01)).unwrap();
        let n1 = b1
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .clone();
        // Bloßes Ansehen (Export, Jahresnote) legt das 2. Halbjahr nicht an
        s.gradebook_peek(c, 2, 0, date!(2026 - 10 - 01)).unwrap();
        let n: i64 = s
            .conn()
            .query_row(
                "SELECT count(*) FROM grade_book WHERE course = ?1 AND half = 2",
                [c.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
        s.set_node_weight(n1.id, 40.0).unwrap();
        s.set_node_method(n1.id, crate::grades::Method::MeanDropWorst)
            .unwrap();
        let w1 = s
            .gradebook(c, 1, 0, date!(2026 - 10 - 01))
            .unwrap()
            .nodes
            .iter()
            .find(|n| n.id == n1.id)
            .unwrap()
            .weight;
        let b2 = s.gradebook(c, 2, 0, date!(2027 - 02 - 10)).unwrap();
        let n2 = b2
            .nodes
            .iter()
            .find(|n| n.label == n1.label && n.kind == n1.kind)
            .unwrap();
        assert_eq!(n2.weight, w1);
        assert_eq!(n2.method, crate::grades::Method::MeanDropWorst);
        // Arbeit vom 26.01. im 2. Halbjahr eingetragen: landet im 1. Halbjahr
        let a = s
            .add_assessment(n2.id, "KA 3", date!(2027 - 01 - 26), Scale::GradesTendency)
            .unwrap();
        let b1 = s.gradebook(c, 1, 0, date!(2027 - 02 - 10)).unwrap();
        assert!(b1.assessments.iter().any(|(x, _)| x.id == a));
        let b2 = s.gradebook(c, 2, 0, date!(2027 - 02 - 10)).unwrap();
        assert!(!b2.assessments.iter().any(|(x, _)| x.id == a));
    }

    #[test]
    fn austritt_vor_halbjahresende_bleibt_im_notenbuch() {
        let (_d, mut s) = open();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 26),
                date!(2027 - 07 - 02),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s
            .create_course(y.id, "9b Deutsch", "D", "9", "")
            .unwrap()
            .id;
        s.add_people(
            c,
            &[person("A", "Anna", ""), person("B", "Ben", "")],
            y.start,
        )
        .unwrap();
        let ben = s.members(c, y.start).unwrap()[1].person_id;
        s.end_membership(c, ben, Some(date!(2027 - 01 - 28)))
            .unwrap();
        // im 1. Halbjahr: Ben bleibt bis zum Notenschluss in der Liste, als ausgetreten markiert
        let book = s.gradebook(c, 1, 0, date!(2027 - 01 - 30)).unwrap();
        assert_eq!(book.rows.len(), 2);
        assert_eq!(book.rows[1].left, Some(date!(2027 - 01 - 28)));
        // im 2. Halbjahr nicht mehr
        let book = s.gradebook(c, 2, 0, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(book.rows.len(), 1);
    }
}
