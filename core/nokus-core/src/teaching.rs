//! Unterricht: eine Stunde laden (Liste/Sitzplan), Anwesenheit, Eindrücke, Schnellmarkierungen,
//! Rückgängig und „Weiterspringen zur nächsten anwesenden Person ohne Eintrag“.
//!
//! Regeln (UX-Konzept Abschnitt 3, Datenmodell Abschnitt 4):
//! - Gespeichert werden nur Abweichungen: anwesend und „kein Eindruck“ erzeugen keinen Datensatz.
//! - Genau ein Eindruck je Person und Stunde; ein neuer ersetzt den alten.
//! - Wer fehlt, bekommt keinen Eindruck.
//! - Fehlen zählt je Einzelstunde (Doppelstunde = zwei Fehlstunden).

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::schedule::LessonStatus;
use crate::setup::{d, pd, pt, pu, record, status_from, status_str, t, Lesson};
use crate::store::Store;
use crate::CoreError;

/// Anzahl Spalten im Standard-Sitzplan (bis die Lehrkraft umsetzt).
pub const DEFAULT_SEAT_COLUMNS: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Attendance {
    Present,
    Absent,
    Late,
}

impl Attendance {
    pub fn as_str(self) -> &'static str {
        match self {
            Attendance::Present => "present",
            Attendance::Absent => "absent",
            Attendance::Late => "late",
        }
    }
    fn from_str(s: &str) -> Self {
        match s {
            "absent" => Attendance::Absent,
            "late" => Attendance::Late,
            _ => Attendance::Present,
        }
    }
    /// Ein Tap schaltet weiter: anwesend → fehlt → verspätet → anwesend.
    pub fn next(self) -> Self {
        match self {
            Attendance::Present => Attendance::Absent,
            Attendance::Absent => Attendance::Late,
            Attendance::Late => Attendance::Present,
        }
    }
}

/// Gültige Eindrücke.
pub const IMPRESSIONS: [&str; 5] = ["++", "+", "o", "-", "--"];

/// Schnellmarkierungen.
pub const MARKS: [&str; 2] = ["homework_missing", "material_missing"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RosterEntry {
    pub person_id: Uuid,
    pub last_name: String,
    pub first_name: String,
    pub attendance: Attendance,
    pub late_minutes: u32,
    pub impression: Option<String>,
    pub comment: String,
    pub marks: Vec<String>,
    pub seat_col: u32,
    pub seat_row: u32,
    /// Eindrücke der bisherigen Stunden im Halbjahr bis einschließlich dieser (None = kein Eindruck)
    pub history: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Roster {
    pub lesson: Lesson,
    pub entries: Vec<RosterEntry>,
}

/// Person, die heute schon in einer früheren Stunde gefehlt hat und in dieser Stunde noch als
/// anwesend gilt (ohne Eintrag). Die App schlägt „fehlt“ vor, trägt aber nichts selbst ein
/// (DESIGN.md, Anwesenheitssymbol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EarlierAbsence {
    pub person_id: Uuid,
    pub last_name: String,
    pub first_name: String,
    /// Unterrichtsstunden (Nummern), in denen die Person heute schon fehlte, aufsteigend
    pub periods: Vec<u8>,
    /// Lerngruppen dieser Stunden, in zeitlicher Reihenfolge
    pub courses: Vec<String>,
}

/// Umkehrung einer Eingabe – die App legt sie auf einen Stapel für „Rückgängig“.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Undo {
    Attendance {
        lesson: Uuid,
        person: Uuid,
        previous: Attendance,
        previous_minutes: u32,
    },
    Impression {
        lesson: Uuid,
        person: Uuid,
        previous: Option<(String, String)>,
    },
    Mark {
        lesson: Uuid,
        person: Uuid,
        kind: String,
        was_set: bool,
    },
}

/// Reihenfolge für das Weiterspringen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Alphabetisch wie in der Liste
    List,
    /// Nach Sitzplan: Reihe für Reihe, von links nach rechts
    Seats,
}

/// Stufe einer Lerngruppe: das Feld `level`, sonst der Anfang des Namens („9b Deutsch“ → „9“,
/// „Q1 Deutsch G2“ → „Q1“, „EF Mathe“ → „EF“). Leer, wenn nichts erkennbar ist.
pub fn level_of(level: &str, label: &str) -> String {
    let level = level.trim();
    if !level.is_empty() {
        return level.to_uppercase();
    }
    let first = label.split_whitespace().next().unwrap_or("");
    let digits: String = first.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() {
        return digits;
    }
    let up = first.to_uppercase();
    let known = [
        "EF", "Q1", "Q2", "E1", "E2", "Q3", "Q4", "J1", "J2", "11", "12", "13",
    ];
    if known.contains(&up.as_str()) {
        up
    } else {
        String::new()
    }
}

/// Nächste anwesende (oder verspätete) Person **ohne** Eindruck nach `after`, mit Umlauf.
/// Ohne `after` beginnt die Suche vorn.
pub fn next_person(roster: &Roster, after: Option<Uuid>, order: Order) -> Option<Uuid> {
    let mut entries: Vec<&RosterEntry> = roster.entries.iter().collect();
    if order == Order::Seats {
        entries.sort_by_key(|e| (e.seat_row, e.seat_col));
    }
    let start = after
        .and_then(|a| entries.iter().position(|e| e.person_id == a))
        .map(|i| i + 1)
        .unwrap_or(0);
    let n = entries.len();
    (0..n)
        .map(|k| entries[(start + k) % n])
        .find(|e| {
            e.attendance != Attendance::Absent
                && e.impression.is_none()
                && Some(e.person_id) != after
        })
        .map(|e| e.person_id)
}

fn data_err(e: impl std::fmt::Display) -> CoreError {
    CoreError::Data(e.to_string())
}

impl Store {
    pub fn lesson_by_id(&self, id: Uuid) -> Result<Lesson, CoreError> {
        let row = self
            .conn()
            .query_row(
                "SELECT l.id, l.course, c.label, l.date, l.start, l.end, l.periods, l.room, l.status,
                        l.status_note, l.topic
                 FROM lesson l JOIN course c ON c.id = l.course WHERE l.id = ?1",
                [id.to_string()],
                |r| {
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
                },
            )
            .optional()?
            .ok_or_else(|| CoreError::Data("Stunde nicht gefunden.".into()))?;
        let (id, course, label, date, s, e, periods, room, status, note, topic) = row;
        Ok(Lesson {
            id: pu(&id)?,
            course_id: pu(&course)?,
            course_label: label,
            date: pd(&date)?,
            start: pt(&s)?,
            end: pt(&e)?,
            periods: serde_json::from_str(&periods).map_err(data_err)?,
            room,
            status: status_from(&status),
            status_note: note,
            topic,
        })
    }

    /// Lädt eine Stunde mit allen aktiven Mitgliedern, ihren Einträgen, Sitzplätzen und Verlauf.
    pub fn roster(&self, lesson_id: Uuid) -> Result<Roster, CoreError> {
        let lesson = self.lesson_by_id(lesson_id)?;
        let members = self.members(lesson.course_id, lesson.date)?;
        let lid = lesson_id.to_string();

        let mut attendance: HashMap<String, (String, u32)> = HashMap::new();
        {
            let mut st = self
                .conn()
                .prepare("SELECT person, state, late_minutes FROM attendance WHERE lesson = ?1")?;
            for row in st.query_map([&lid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })? {
                let (p, s, m) = row?;
                attendance.insert(p, (s, m as u32));
            }
        }
        let mut impressions: HashMap<String, (String, String)> = HashMap::new();
        {
            let mut st = self
                .conn()
                .prepare("SELECT person, value, comment FROM impression WHERE lesson = ?1")?;
            for row in st.query_map([&lid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })? {
                let (p, v, c) = row?;
                impressions.insert(p, (v, c));
            }
        }
        let mut marks: HashMap<String, Vec<String>> = HashMap::new();
        {
            let mut st = self
                .conn()
                .prepare("SELECT person, kind FROM quick_mark WHERE lesson = ?1 ORDER BY kind")?;
            for row in st.query_map([&lid], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })? {
                let (p, k) = row?;
                marks.entry(p).or_default().push(k);
            }
        }
        let seats = self.seats(
            lesson.course_id,
            &members.iter().map(|m| m.person_id).collect::<Vec<_>>(),
        )?;

        // Verlauf: Stunden der Lerngruppe im Halbjahr der Stunde bis einschließlich dieser
        let (from, _to) = self.half_of(lesson.course_id, lesson.date)?;
        let lesson_ids: Vec<String> = {
            let mut st = self.conn().prepare(
                "SELECT id FROM lesson WHERE course = ?1 AND date >= ?2 AND date <= ?3
                 AND status NOT IN ('cancelled', 'moved') ORDER BY date, start",
            )?;
            let rows = st.query_map(
                params![lesson.course_id.to_string(), d(&from), d(&lesson.date)],
                |r| r.get::<_, String>(0),
            )?;
            rows.collect::<Result<_, _>>()?
        };
        let mut hist: HashMap<(String, String), String> = HashMap::new();
        {
            let mut st = self.conn().prepare(
                "SELECT i.lesson, i.person, i.value FROM impression i JOIN lesson l ON l.id = i.lesson
                 WHERE l.course = ?1 AND l.date >= ?2 AND l.date <= ?3",
            )?;
            for row in st.query_map(
                params![lesson.course_id.to_string(), d(&from), d(&lesson.date)],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )? {
                let (l, p, v) = row?;
                hist.insert((l, p), v);
            }
        }

        let entries = members
            .into_iter()
            .map(|m| {
                let pid = m.person_id.to_string();
                let (att, minutes) = attendance
                    .get(&pid)
                    .map(|(s, mi)| (Attendance::from_str(s), *mi))
                    .unwrap_or((Attendance::Present, 0));
                let (imp, comment) = impressions
                    .get(&pid)
                    .map(|(v, c)| (Some(v.clone()), c.clone()))
                    .unwrap_or((None, String::new()));
                let (col, row) = seats.get(&m.person_id).copied().unwrap_or((0, 0));
                let history = lesson_ids
                    .iter()
                    .map(|l| hist.get(&(l.clone(), pid.clone())).cloned())
                    .collect();
                RosterEntry {
                    person_id: m.person_id,
                    last_name: m.last_name,
                    first_name: m.first_name,
                    attendance: att,
                    late_minutes: minutes,
                    impression: imp,
                    comment,
                    marks: marks.remove(&pid).unwrap_or_default(),
                    seat_col: col,
                    seat_row: row,
                    history,
                }
            })
            .collect();
        Ok(Roster { lesson, entries })
    }

    /// Wer heute in einer früheren Stunde gefehlt hat und hier noch ohne Eintrag ist (keine
    /// Anwesenheit erfasst, kein Eindruck). Reihenfolge wie in der Liste. Ausgefallene und verlegte
    /// Stunden zählen nicht.
    ///
    /// Dieselbe Person erkennt NoKuS an der Kennung oder, weil Namenslisten je Lerngruppe eigene
    /// Personen anlegen, an Vor- und Nachname (ohne Groß-/Kleinschreibung) in derselben Stufe,
    /// sofern beide Lerngruppen eine haben. Das ist nur ein Vorschlag: Die App nennt die andere
    /// Lerngruppe, die Lehrkraft entscheidet.
    pub fn absent_earlier_today(&self, lesson_id: Uuid) -> Result<Vec<EarlierAbsence>, CoreError> {
        let lesson = self.lesson_by_id(lesson_id)?;
        let here: String = self.conn().query_row(
            "SELECT level, label FROM course WHERE id = ?1",
            [lesson.course_id.to_string()],
            |r| Ok(level_of(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?)),
        )?;
        // (Person, Nachname, Vorname, Stunden, Lerngruppe, Stufe)
        type Row = (String, String, String, Vec<u8>, String, String);
        let absent: Vec<Row> = {
            let mut st = self.conn().prepare(
                "SELECT a.person, p.last_name, p.first_name, l.periods, c.label, c.level
                 FROM attendance a JOIN lesson l ON l.id = a.lesson
                 JOIN person p ON p.id = a.person JOIN course c ON c.id = l.course
                 WHERE l.date = ?1 AND l.start < ?2 AND l.id <> ?3 AND a.state = 'absent'
                 AND l.status NOT IN ('cancelled', 'moved')
                 ORDER BY l.start",
            )?;
            let rows = st.query_map(
                params![d(&lesson.date), t(&lesson.start), lesson_id.to_string()],
                |r| {
                    let periods: String = r.get(3)?;
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        serde_json::from_str(&periods).unwrap_or_default(),
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )?;
            rows.collect::<Result<_, _>>()?
        };
        if absent.is_empty() {
            return Ok(Vec::new());
        }
        let key = |s: &str| crate::names::nfc(s.trim()).to_lowercase();
        let same_level = |level: &str, label: &str| {
            let other = level_of(level, label);
            here.is_empty() || other.is_empty() || here == other
        };
        let roster = self.roster(lesson_id)?;
        Ok(roster
            .entries
            .into_iter()
            .filter(|e| e.attendance == Attendance::Present && e.impression.is_none())
            .filter_map(|e| {
                let pid = e.person_id.to_string();
                let (last, first) = (key(&e.last_name), key(&e.first_name));
                let hits: Vec<_> = absent
                    .iter()
                    .filter(|a| {
                        a.0 == pid
                            || (key(&a.1) == last && key(&a.2) == first && same_level(&a.5, &a.4))
                    })
                    .collect();
                if hits.is_empty() {
                    return None;
                }
                let mut periods: Vec<u8> = hits.iter().flat_map(|a| a.3.clone()).collect();
                periods.sort_unstable();
                periods.dedup();
                let mut courses: Vec<String> = Vec::new();
                for a in &hits {
                    if !courses.contains(&a.4) {
                        courses.push(a.4.clone());
                    }
                }
                Some(EarlierAbsence {
                    person_id: e.person_id,
                    last_name: e.last_name,
                    first_name: e.first_name,
                    periods,
                    courses,
                })
            })
            .collect())
    }

    /// Halbjahr, in dem ein Datum liegt (Lerngruppen-Abweichung zuerst, sonst Schuljahr).
    fn half_of(
        &self,
        course: Uuid,
        date: time::Date,
    ) -> Result<(time::Date, time::Date), CoreError> {
        let row: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT p.start, p.end FROM period p JOIN course c ON c.school_year = p.school_year
                 WHERE c.id = ?1 AND p.kind = 'half' AND p.start <= ?2 AND p.end >= ?2
                 AND (p.course IS NULL OR p.course = ?1)
                 ORDER BY p.course IS NULL LIMIT 1",
                params![course.to_string(), d(&date)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((s, e)) => Ok((pd(&s)?, pd(&e)?)),
            None => {
                let (s, e): (String, String) = self.conn().query_row(
                    "SELECT y.start, y.end FROM school_year y JOIN course c ON c.school_year = y.id WHERE c.id = ?1",
                    [course.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                Ok((pd(&s)?, pd(&e)?))
            }
        }
    }

    /// Schaltet die Anwesenheit weiter (anwesend → fehlt → verspätet → anwesend).
    /// `late_minutes` wird bei „verspätet“ übernommen (die App schlägt sie aus der Uhrzeit vor).
    pub fn cycle_attendance(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        late_minutes: u32,
    ) -> Result<Undo, CoreError> {
        let l = self.lesson_by_id(lesson)?;
        let (prev, prev_min) = self.attendance_of(lesson, person)?;
        let next = prev.next();
        if next == Attendance::Absent {
            // Wer fehlt, hat keinen Eindruck in dieser Stunde
            if self.impression_of(lesson, person)?.is_some() {
                return Err(CoreError::Data(
                    "Für diese Person gibt es schon einen Eindruck. Erst den Eindruck entfernen."
                        .into(),
                ));
            }
        }
        let periods = serde_json::to_string(&l.periods).map_err(data_err)?;
        self.write_attendance(lesson, person, next, late_minutes, &periods)?;
        Ok(Undo::Attendance {
            lesson,
            person,
            previous: prev,
            previous_minutes: prev_min,
        })
    }

    /// Minuten einer Verspätung nachträglich setzen (1–240); die Person gilt danach als verspätet.
    pub fn set_late_minutes(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        minutes: u32,
    ) -> Result<Undo, CoreError> {
        if !(1..=240).contains(&minutes) {
            return Err(CoreError::Data(
                "Verspätung zwischen 1 und 240 Minuten angeben.".into(),
            ));
        }
        let l = self.lesson_by_id(lesson)?;
        let (prev, prev_min) = self.attendance_of(lesson, person)?;
        let periods = serde_json::to_string(&l.periods).map_err(data_err)?;
        self.write_attendance(lesson, person, Attendance::Late, minutes, &periods)?;
        Ok(Undo::Attendance {
            lesson,
            person,
            previous: prev,
            previous_minutes: prev_min,
        })
    }

    fn attendance_of(&self, lesson: Uuid, person: Uuid) -> Result<(Attendance, u32), CoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT state, late_minutes FROM attendance WHERE lesson = ?1 AND person = ?2",
                params![lesson.to_string(), person.to_string()],
                |r| {
                    Ok((
                        Attendance::from_str(&r.get::<_, String>(0)?),
                        r.get::<_, i64>(1)? as u32,
                    ))
                },
            )
            .optional()?
            .unwrap_or((Attendance::Present, 0)))
    }

    fn write_attendance(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        state: Attendance,
        minutes: u32,
        periods: &str,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let key = Uuid::new_v5(&lesson, person.as_bytes());
        match state {
            Attendance::Present => {
                tx.execute(
                    "DELETE FROM attendance WHERE lesson = ?1 AND person = ?2",
                    params![lesson.to_string(), person.to_string()],
                )?;
                record::<()>(&tx, &device, "attendance", &key, None)?;
            }
            _ => {
                let (min, missed) = match state {
                    Attendance::Late => (minutes, "[]"),
                    _ => (0, periods),
                };
                tx.execute(
                    "INSERT INTO attendance(lesson, person, state, late_minutes, periods_missed)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(lesson, person) DO UPDATE SET state = excluded.state,
                       late_minutes = excluded.late_minutes, periods_missed = excluded.periods_missed",
                    params![lesson.to_string(), person.to_string(), state.as_str(), min as i64, missed],
                )?;
                record(
                    &tx,
                    &device,
                    "attendance",
                    &key,
                    Some(&(lesson, person, state, min)),
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn impression_of(
        &self,
        lesson: Uuid,
        person: Uuid,
    ) -> Result<Option<(String, String)>, CoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value, comment FROM impression WHERE lesson = ?1 AND person = ?2",
                params![lesson.to_string(), person.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Setzt (oder mit `None` entfernt) den Eindruck einer Person in einer Stunde.
    /// `comment = None` behält einen vorhandenen Kommentar.
    pub fn set_impression(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        value: Option<&str>,
        comment: Option<&str>,
    ) -> Result<Undo, CoreError> {
        if let Some(v) = value {
            if !IMPRESSIONS.contains(&v) {
                return Err(CoreError::Data(format!("Unbekannter Eindruck „{v}“.")));
            }
            if self.attendance_of(lesson, person)?.0 == Attendance::Absent {
                return Err(CoreError::Data(
                    "Wer fehlt, bekommt keinen Eindruck.".into(),
                ));
            }
        }
        let previous = self.impression_of(lesson, person)?;
        self.write_impression(
            lesson,
            person,
            value.map(|v| {
                let c = comment
                    .map(str::to_string)
                    .or_else(|| previous.as_ref().map(|p| p.1.clone()))
                    .unwrap_or_default();
                (v.to_string(), c)
            }),
        )?;
        Ok(Undo::Impression {
            lesson,
            person,
            previous,
        })
    }

    fn write_impression(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        value: Option<(String, String)>,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let key = Uuid::new_v5(&lesson, &[person.as_bytes().as_slice(), b"i"].concat());
        match &value {
            None => {
                tx.execute(
                    "DELETE FROM impression WHERE lesson = ?1 AND person = ?2",
                    params![lesson.to_string(), person.to_string()],
                )?;
                record::<()>(&tx, &device, "impression", &key, None)?;
            }
            Some((v, c)) => {
                tx.execute(
                    "INSERT INTO impression(lesson, person, value, comment, set_at) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(lesson, person) DO UPDATE SET value = excluded.value,
                       comment = excluded.comment, set_at = excluded.set_at",
                    params![lesson.to_string(), person.to_string(), v, c, crate::timestamp::now()],
                )?;
                record(
                    &tx,
                    &device,
                    "impression",
                    &key,
                    Some(&(lesson, person, v, c)),
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Schaltet eine Schnellmarkierung (HA fehlt, Material fehlt) an oder aus.
    pub fn toggle_mark(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        kind: &str,
    ) -> Result<Undo, CoreError> {
        if !MARKS.contains(&kind) {
            return Err(CoreError::Data(format!("Unbekannte Markierung „{kind}“.")));
        }
        let was_set: bool = self
            .conn()
            .query_row(
                "SELECT 1 FROM quick_mark WHERE lesson = ?1 AND person = ?2 AND kind = ?3",
                params![lesson.to_string(), person.to_string(), kind],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        self.write_mark(lesson, person, kind, !was_set)?;
        Ok(Undo::Mark {
            lesson,
            person,
            kind: kind.into(),
            was_set,
        })
    }

    fn write_mark(
        &mut self,
        lesson: Uuid,
        person: Uuid,
        kind: &str,
        set: bool,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let key = Uuid::new_v5(
            &lesson,
            &[person.as_bytes().as_slice(), kind.as_bytes()].concat(),
        );
        if set {
            tx.execute(
                "INSERT OR IGNORE INTO quick_mark(lesson, person, kind) VALUES (?1, ?2, ?3)",
                params![lesson.to_string(), person.to_string(), kind],
            )?;
            record(
                &tx,
                &device,
                "quick_mark",
                &key,
                Some(&(lesson, person, kind)),
            )?;
        } else {
            tx.execute(
                "DELETE FROM quick_mark WHERE lesson = ?1 AND person = ?2 AND kind = ?3",
                params![lesson.to_string(), person.to_string(), kind],
            )?;
            record::<()>(&tx, &device, "quick_mark", &key, None)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Macht eine Eingabe rückgängig.
    pub fn undo(&mut self, u: &Undo) -> Result<(), CoreError> {
        match u {
            Undo::Attendance {
                lesson,
                person,
                previous,
                previous_minutes,
            } => {
                let l = self.lesson_by_id(*lesson)?;
                let periods = serde_json::to_string(&l.periods).map_err(data_err)?;
                self.write_attendance(*lesson, *person, *previous, *previous_minutes, &periods)
            }
            Undo::Impression {
                lesson,
                person,
                previous,
            } => self.write_impression(*lesson, *person, previous.clone()),
            Undo::Mark {
                lesson,
                person,
                kind,
                was_set,
            } => self.write_mark(*lesson, *person, kind, *was_set),
        }
    }

    /// Sitzplätze der Personen einer Lerngruppe. Ohne gespeicherten Platz: alphabetisch in Reihen.
    pub fn seats(
        &self,
        course: Uuid,
        persons: &[Uuid],
    ) -> Result<HashMap<Uuid, (u32, u32)>, CoreError> {
        let mut out: HashMap<Uuid, (u32, u32)> = HashMap::new();
        let mut st = self
            .conn()
            .prepare("SELECT person, col, row FROM seat WHERE course = ?1 ORDER BY person")?;
        for row in st.query_map([course.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })? {
            let (p, c, r) = row?;
            let p = pu(&p)?;
            let pos = (c as u32, r as u32);
            // Doppelt belegt (z. B. auf zwei Geräten gleichzeitig umgesetzt): Die zweite Person
            // bekommt unten einen freien Platz, statt unsichtbar unter der ersten zu liegen
            if persons.contains(&p) && !out.values().any(|v| *v == pos) {
                out.insert(p, pos);
            }
        }
        // Neue Personen ohne Platz an freie Plätze hinten anhängen
        let mut next = 0u32;
        let cols = self.seat_layout(course)?.cols.max(1);
        for p in persons {
            if out.contains_key(p) {
                continue;
            }
            loop {
                let pos = (next % cols, next / cols);
                next += 1;
                if !out.values().any(|v| *v == pos) {
                    out.insert(*p, pos);
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Setzt eine Person auf einen Platz. Sitzt dort jemand, tauschen beide.
    pub fn move_seat(
        &mut self,
        course: Uuid,
        person: Uuid,
        col: u32,
        row: u32,
        on: time::Date,
    ) -> Result<(), CoreError> {
        let persons: Vec<Uuid> = self
            .members(course, on)?
            .iter()
            .map(|m| m.person_id)
            .collect();
        let mut seats = self.seats(course, &persons)?;
        let from = *seats
            .get(&person)
            .ok_or_else(|| CoreError::Data("Person ist nicht in der Lerngruppe.".into()))?;
        if let Some((&other, _)) = seats
            .iter()
            .find(|(p, pos)| **pos == (col, row) && **p != person)
        {
            seats.insert(other, from);
        }
        seats.insert(person, (col, row));
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        // Gespeicherte Plätze von Personen, die gerade nicht da sind (Pause, ausgetreten), auf
        // einem jetzt belegten Platz: weg damit. Sonst gilt beim Zurückkommen der alte Platz
        // doppelt (C-Punkt, zweite Runde); die Person bekommt dann einen freien.
        let stale: Vec<String> = {
            let mut st = tx.prepare("SELECT person, col, row FROM seat WHERE course = ?1")?;
            let rows = st
                .query_map([course.to_string()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows.into_iter()
                .filter(|(p, c, r)| {
                    !persons.iter().any(|x| x.to_string() == *p)
                        && seats.values().any(|v| *v == (*c as u32, *r as u32))
                })
                .map(|(p, _, _)| p)
                .collect()
        };
        for p in &stale {
            tx.execute(
                "DELETE FROM seat WHERE course = ?1 AND person = ?2",
                params![course.to_string(), p],
            )?;
        }
        for (p, (c, r)) in &seats {
            tx.execute(
                "INSERT INTO seat(course, person, col, row) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(course, person) DO UPDATE SET col = excluded.col, row = excluded.row",
                params![course.to_string(), p.to_string(), *c as i64, *r as i64],
            )?;
        }
        record(
            &tx,
            &device,
            "seat_plan",
            &course,
            Some(
                &seats
                    .iter()
                    .map(|(p, v)| (p.to_string(), *v))
                    .collect::<Vec<_>>(),
            ),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Ändert den Status einer Stunde (entfällt, verlegt, Sonderform, geplant) – gilt als manuelle Änderung.
    pub fn set_lesson_status(
        &mut self,
        lesson: Uuid,
        status: LessonStatus,
        note: Option<&str>,
    ) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let n = tx.execute(
            "UPDATE lesson SET status = ?2, status_note = ?3, manually_changed = 1 WHERE id = ?1",
            params![lesson.to_string(), status_str(status), note],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Stunde nicht gefunden.".into()));
        }
        record(
            &tx,
            &device,
            "lesson_status",
            &lesson,
            Some(&(status_str(status), note)),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Hat die Stunde Einträge (Anwesenheit, Eindrücke, Markierungen)? Für den Abgleich nach Planwechsel.
    pub fn lesson_has_entries(&self, lesson: Uuid) -> Result<bool, CoreError> {
        let id = lesson.to_string();
        let n: i64 = self.conn().query_row(
            "SELECT (SELECT count(*) FROM attendance WHERE lesson = ?1)
                  + (SELECT count(*) FROM impression WHERE lesson = ?1)
                  + (SELECT count(*) FROM quick_mark WHERE lesson = ?1)
                  + (SELECT count(*) FROM lesson_mark WHERE lesson = ?1)
                  + (SELECT count(*) FROM lesson WHERE id = ?1 AND topic <> '')",
            [&id],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Zusatz- oder Nachholstunde außerhalb des Stundenplans. Gilt als manuell angelegt: Ein
    /// späterer Planwechsel lässt sie stehen.
    #[allow(clippy::too_many_arguments)]
    pub fn add_lesson(
        &mut self,
        course: Uuid,
        date: time::Date,
        start: time::Time,
        end: time::Time,
        periods: &[u8],
        room: &str,
        note: Option<&str>,
    ) -> Result<Uuid, CoreError> {
        if end <= start {
            return Err(CoreError::Data("Das Ende liegt vor dem Beginn.".into()));
        }
        let id = crate::syncmeta::stable_id(&format!(
            "lesson|{course}|{}|{}",
            d(&date),
            crate::setup::t(&start)
        ));
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        let exists: i64 = tx.query_row(
            "SELECT count(*) FROM lesson WHERE course = ?1 AND date = ?2 AND start = ?3",
            params![course.to_string(), d(&date), crate::setup::t(&start)],
            |r| r.get(0),
        )?;
        if exists > 0 {
            return Err(CoreError::Data(
                "Zu dieser Zeit hat die Lerngruppe schon eine Stunde.".into(),
            ));
        }
        let periods = if periods.is_empty() {
            vec![1]
        } else {
            periods.to_vec()
        };
        tx.execute(
            "INSERT INTO lesson(id, course, date, start, end, periods, slot, room, status, status_note,
                                manually_changed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, 'planned', ?8, 1)",
            params![
                id.to_string(),
                course.to_string(),
                d(&date),
                crate::setup::t(&start),
                crate::setup::t(&end),
                serde_json::to_string(&periods).map_err(|e| CoreError::Data(e.to_string()))?,
                room.trim(),
                note.map(str::trim).filter(|n| !n.is_empty())
            ],
        )?;
        record(&tx, &device, "lesson", &id, Some(&"extra"))?;
        tx.commit()?;
        Ok(id)
    }

    /// Stunde verlegen: Einträge, Thema und Merker gehen in die Stunde am neuen Termin (gibt es dort
    /// schon eine Stunde der Lerngruppe, wird zusammengeführt). Eine Stunde aus dem Stundenplan
    /// bleibt als „verlegt“ stehen, damit der Plan sie nicht neu erzeugt; eine Zusatzstunde verschwindet.
    pub fn move_lesson(
        &mut self,
        lesson: Uuid,
        date: time::Date,
        start: time::Time,
        end: time::Time,
    ) -> Result<Uuid, CoreError> {
        let l = self.lesson_by_id(lesson)?;
        if (l.date, l.start) == (date, start) {
            return Ok(lesson);
        }
        let from_plan: bool = self.conn().query_row(
            "SELECT slot IS NOT NULL FROM lesson WHERE id = ?1",
            [lesson.to_string()],
            |r| r.get(0),
        )?;
        let target: Option<String> = self
            .conn()
            .query_row(
                "SELECT id FROM lesson WHERE course = ?1 AND date = ?2 AND start = ?3",
                params![l.course_id.to_string(), d(&date), crate::setup::t(&start)],
                |r| r.get(0),
            )
            .optional()?;
        let new = match target {
            Some(t) => pu(&t)?,
            None => self.add_lesson(l.course_id, date, start, end, &l.periods, &l.room, None)?,
        };
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        crate::setup::move_lesson_entries(&tx, lesson, new)?;
        if from_plan {
            let note = format!(
                "verlegt auf {:02}.{:02}. {}",
                date.day(),
                date.month() as u8,
                crate::setup::t(&start).chars().take(5).collect::<String>()
            );
            tx.execute(
                "UPDATE lesson SET status = 'moved', status_note = ?2, manually_changed = 1, topic = ''
                  WHERE id = ?1",
                params![lesson.to_string(), note],
            )?;
            record(&tx, &device, "lesson_status", &lesson, Some(&note))?;
        } else {
            tx.execute("DELETE FROM lesson WHERE id = ?1", [lesson.to_string()])?;
            record::<()>(&tx, &device, "lesson", &lesson, None)?;
        }
        tx.commit()?;
        Ok(new)
    }

    /// Zusatzstunde ohne Einträge löschen. Stunden aus dem Stundenplan entfallen stattdessen
    /// (sonst legt der Plan sie wieder an); Stunden mit Einträgen werden verlegt.
    pub fn delete_lesson(&mut self, lesson: Uuid) -> Result<(), CoreError> {
        let from_plan: Option<bool> = self
            .conn()
            .query_row(
                "SELECT slot IS NOT NULL FROM lesson WHERE id = ?1",
                [lesson.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(from_plan) = from_plan else {
            return Err(CoreError::Data("Stunde nicht gefunden.".into()));
        };
        if from_plan {
            return Err(CoreError::Data(
                "Die Stunde stammt aus dem Stundenplan. Setze sie auf „entfällt“ oder verlege sie."
                    .into(),
            ));
        }
        if self.lesson_has_entries(lesson)? {
            return Err(CoreError::Data(
                "In der Stunde ist schon etwas eingetragen. Verlege sie, dann bleiben die Einträge erhalten.".into(),
            ));
        }
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute("DELETE FROM lesson WHERE id = ?1", [lesson.to_string()])?;
        record::<()>(&tx, &device, "lesson", &lesson, None)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{BellSchedule, WeekPattern};
    use crate::import::{parse_name_list, NameOrder};
    use crate::schedule::Slot;
    use crate::store::KEY_LEN;
    use time::macros::{date, time};
    use time::Weekday;

    /// Lerngruppe mit drei erfundenen Personen und Freitagsstunden.
    fn setup() -> (tempfile::TempDir, Store, Uuid, Uuid) {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[5u8; KEY_LEN]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 09 - 02),
                date!(2027 - 07 - 16),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "D", "9", "").unwrap();
        let names = parse_name_list("Adam, Ada\nBerg, Ben\nCorn, Cem\n", NameOrder::LastFirst);
        s.add_members(c.id, &names, y.start).unwrap();
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c.id,
            weekday: Weekday::Friday,
            start: time!(9:45),
            end: time!(11:15),
            periods: BellSchedule::asgsg().periods_for(time!(9:45), time!(11:15)),
            pattern: WeekPattern::All,
            room: "B104".into(),
        };
        s.save_timetable(y.id, y.start, &[slot], "test").unwrap();
        s.apply_schedule(&y, y.start).unwrap();
        let lesson = s.lessons_on(date!(2026 - 11 - 27)).unwrap()[0].id;
        (dir, s, c.id, lesson)
    }

    /// Fehlen in der 1./2. Stunde einer anderen Lerngruppe wird für die 3./4. vorgeschlagen.
    #[test]
    fn fehlen_aus_frueherer_stunde_wird_vorgeschlagen() {
        let (_d, mut s, c, later) = setup();
        let y = s.school_years().unwrap().remove(0);
        let day = date!(2026 - 11 - 27);
        let r = s.roster(later).unwrap();
        let (ada, ben, cem) = (
            r.entries[0].person_id,
            r.entries[1].person_id,
            r.entries[2].person_id,
        );
        // Zweite Lerngruppe aus einer eigenen Namensliste (eigene Personen, gleiche Namen,
        // anders geschrieben) plus eine Person, die es hier nicht gibt. Stunde vorher (1./2.)
        let other = s.create_course(y.id, "9b Mathe", "M", "", "").unwrap();
        let names = parse_name_list(
            "Adam, Ada\nberg, BEN\nCorn, Cem\nDorn, Dana\n",
            NameOrder::LastFirst,
        );
        s.add_members(other.id, &names, y.start).unwrap();
        let m = s.roster_members_for_test(other.id, day);
        let first = s
            .add_lesson(other.id, day, time!(8:00), time!(9:30), &[1, 2], "", None)
            .unwrap();
        assert!(s.absent_earlier_today(later).unwrap().is_empty());

        assert!(
            m.iter().all(|x| x.0 != ben),
            "Namenslisten legen eigene Personen an"
        );
        // In Mathe fehlen alle außer Ada (Dana gibt es in Deutsch nicht)
        for (p, first_name) in &m {
            if first_name != "Ada" {
                s.cycle_attendance(first, *p, 0).unwrap();
            }
        }
        let v = s.absent_earlier_today(later).unwrap();
        assert_eq!(
            v.iter().map(|a| a.person_id).collect::<Vec<_>>(),
            vec![ben, cem]
        );
        assert_eq!(v[0].periods, vec![1, 2]);
        assert_eq!(v[0].first_name, "Ben");
        assert_eq!(v[0].courses, vec!["9b Mathe".to_string()]);

        // Gleicher Name in einer anderen Stufe ist nicht dieselbe Person
        let q1 = s.create_course(y.id, "Q1 Bio", "BI", "", "").unwrap();
        let names = parse_name_list("Adam, Ada\n", NameOrder::LastFirst);
        s.add_members(q1.id, &names, y.start).unwrap();
        let bio = s
            .add_lesson(q1.id, day, time!(7:00), time!(7:45), &[0], "", None)
            .unwrap();
        let q1_ada = s.roster_members_for_test(q1.id, day)[0].0;
        s.cycle_attendance(bio, q1_ada, 0).unwrap();
        assert!(s
            .absent_earlier_today(later)
            .unwrap()
            .iter()
            .all(|a| a.person_id != ada));

        // Wer hier schon erfasst ist (fehlt, verspätet oder mit Eindruck), wird nicht vorgeschlagen
        s.set_impression(later, cem, Some("+"), None).unwrap();
        let v = s.absent_earlier_today(later).unwrap();
        assert_eq!(v.iter().map(|a| a.person_id).collect::<Vec<_>>(), vec![ben]);
        assert!(v.iter().all(|a| a.person_id != ada));
        let u = s.cycle_attendance(later, ben, 0).unwrap();
        assert!(s.absent_earlier_today(later).unwrap().is_empty());
        s.undo(&u).unwrap();
        assert_eq!(s.absent_earlier_today(later).unwrap().len(), 1);

        // Nur frühere Stunden: Aus der späteren gibt es keinen Vorschlag für die frühere
        s.cycle_attendance(later, ben, 0).unwrap();
        assert!(s.absent_earlier_today(first).unwrap().is_empty());

        // Ausgefallene Stunden zählen nicht (Ben erst zurück auf anwesend: fehlt → verspätet → da)
        s.cycle_attendance(later, ben, 0).unwrap();
        s.cycle_attendance(later, ben, 0).unwrap();
        assert_eq!(s.absent_earlier_today(later).unwrap().len(), 1);
        s.set_lesson_status(first, LessonStatus::Cancelled, None)
            .unwrap();
        assert!(s.absent_earlier_today(later).unwrap().is_empty());
        assert_eq!(s.lesson_by_id(later).unwrap().course_id, c);
    }

    impl Store {
        /// Personen einer Lerngruppe an einem Tag mit Vorname.
        fn roster_members_for_test(&self, course: Uuid, on: time::Date) -> Vec<(Uuid, String)> {
            self.members(course, on)
                .unwrap()
                .into_iter()
                .map(|m| (m.person_id, m.first_name))
                .collect()
        }
    }

    #[test]
    fn stufe_aus_feld_oder_name() {
        assert_eq!(level_of("", "9b Deutsch"), "9");
        assert_eq!(level_of("", "10c Mathe"), "10");
        assert_eq!(level_of("", "Q1 Deutsch G2"), "Q1");
        assert_eq!(level_of("", "ef Mathe"), "EF");
        assert_eq!(level_of("q2", "Deutsch"), "Q2");
        assert_eq!(level_of("", "Förderband"), "");
    }

    #[test]
    fn zusatzstunde_anlegen_verlegen_loeschen() {
        let (_d, mut s, c, l) = setup();
        let y = s.school_years().unwrap().remove(0);
        // Nachholstunde am Mittwoch, bleibt beim nächsten Planlauf stehen
        let extra = s
            .add_lesson(
                c,
                date!(2026 - 11 - 25),
                time!(13:50),
                time!(15:20),
                &[7, 8],
                "A12",
                Some("Nachholstunde"),
            )
            .unwrap();
        assert!(s
            .add_lesson(
                c,
                date!(2026 - 11 - 25),
                time!(13:50),
                time!(14:35),
                &[7],
                "",
                None
            )
            .is_err());
        s.apply_schedule(&y, y.start).unwrap();
        assert_eq!(s.lessons_on(date!(2026 - 11 - 25)).unwrap().len(), 1);
        // leere Zusatzstunde lässt sich löschen, Planstunde nicht
        assert!(s.delete_lesson(l).is_err());
        s.delete_lesson(extra).unwrap();
        assert!(s.lessons_on(date!(2026 - 11 - 25)).unwrap().is_empty());

        // Planstunde mit Fehlen und Thema auf Montag verlegen
        let ben = s.roster(l).unwrap().entries[1].person_id;
        s.cycle_attendance(l, ben, 0).unwrap();
        s.set_topic(l, "Kurzgeschichte").unwrap();
        let moved = s
            .move_lesson(l, date!(2026 - 11 - 30), time!(8:00), time!(9:30))
            .unwrap();
        assert!(s.lesson_has_entries(moved).unwrap());
        assert_eq!(s.lesson_by_id(moved).unwrap().topic, "Kurzgeschichte");
        let old = s.lesson_by_id(l).unwrap();
        assert_eq!(old.status, LessonStatus::Moved);
        assert!(!s.lesson_has_entries(l).unwrap());
        // Planlauf erzeugt die alte Stunde nicht neu und löscht die neue nicht
        s.apply_schedule(&y, y.start).unwrap();
        assert_eq!(s.lessons_on(date!(2026 - 11 - 27)).unwrap().len(), 1);
        assert!(s.lesson_has_entries(moved).unwrap());
    }

    #[test]
    fn spaeter_planwechsel_nimmt_eintraege_mit() {
        let (_d, mut s, c, l) = setup();
        let y = s.school_years().unwrap().remove(0);
        // Freitag 27.11.: Fehlen und Thema in der alten 9:45-Stunde erfasst
        let ben = s.roster(l).unwrap().entries[1].person_id;
        s.cycle_attendance(l, ben, 0).unwrap();
        s.set_topic(l, "Kurzgeschichte").unwrap();
        // Freitag 20.11.: nur ein Thema – darf beim Planwechsel nicht verloren gehen
        let early = s.lessons_on(date!(2026 - 11 - 20)).unwrap()[0].id;
        s.set_topic(early, "Erzählperspektive").unwrap();
        // Neuer Plan ab 16.11. (erst danach eingelesen): Freitag 8:00–9:30, Doppelstunde
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c,
            weekday: Weekday::Friday,
            start: time!(8:00),
            end: time!(9:30),
            periods: BellSchedule::asgsg().periods_for(time!(8:00), time!(9:30)),
            pattern: WeekPattern::All,
            room: "A12".into(),
        };
        s.save_timetable(y.id, date!(2026 - 11 - 16), &[slot], "test")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 16)).unwrap();
        for day in [date!(2026 - 11 - 20), date!(2026 - 11 - 27)] {
            let ls = s.lessons_on(day).unwrap();
            assert_eq!(ls.len(), 1, "keine doppelte Stunde am {day}");
            assert_eq!(ls[0].start, time!(8:00));
        }
        let neu = s.lessons_on(date!(2026 - 11 - 27)).unwrap()[0].clone();
        assert_eq!(neu.topic, "Kurzgeschichte");
        assert_eq!(
            s.roster(neu.id).unwrap().entries[1].attendance,
            Attendance::Absent
        );
        assert_eq!(
            s.lessons_on(date!(2026 - 11 - 20)).unwrap()[0].topic,
            "Erzählperspektive"
        );
    }

    #[test]
    fn neuer_plan_mit_gleichem_beginn_uebernimmt_ende_und_raum() {
        let (_d, mut s, c, _l) = setup();
        let y = s.school_years().unwrap().remove(0);
        let slot = Slot {
            id: Uuid::now_v7(),
            course_id: c,
            weekday: Weekday::Friday,
            start: time!(9:45),
            end: time!(12:15),
            periods: vec![3, 4, 5],
            pattern: WeekPattern::All,
            room: "C3".into(),
        };
        s.save_timetable(y.id, date!(2026 - 11 - 16), &[slot], "test")
            .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 16)).unwrap();
        let l = s.lessons_on(date!(2026 - 11 - 27)).unwrap()[0].clone();
        assert_eq!(
            (l.end, l.periods.clone(), l.room.as_str()),
            (time!(12:15), vec![3, 4, 5], "C3")
        );
    }

    #[test]
    fn eindruck_setzen_ersetzen_und_rueckgaengig() {
        let (_d, mut s, _c, l) = setup();
        let r = s.roster(l).unwrap();
        assert_eq!(r.entries.len(), 3);
        let ada = r.entries[0].person_id;
        let u1 = s.set_impression(l, ada, Some("+"), None).unwrap();
        let u2 = s
            .set_impression(l, ada, Some("++"), Some("Präsentation"))
            .unwrap();
        assert_eq!(
            s.roster(l).unwrap().entries[0].impression.as_deref(),
            Some("++")
        );
        s.undo(&u2).unwrap();
        let e = &s.roster(l).unwrap().entries[0];
        assert_eq!(
            (e.impression.as_deref(), e.comment.as_str()),
            (Some("+"), "")
        );
        s.undo(&u1).unwrap();
        assert_eq!(s.roster(l).unwrap().entries[0].impression, None);
        assert!(s.set_impression(l, ada, Some("+++"), None).is_err());
    }

    #[test]
    fn anwesenheit_dreistufig_und_kein_eindruck_bei_fehlen() {
        let (_d, mut s, _c, l) = setup();
        let ben = s.roster(l).unwrap().entries[1].person_id;
        s.cycle_attendance(l, ben, 0).unwrap();
        assert_eq!(
            s.roster(l).unwrap().entries[1].attendance,
            Attendance::Absent
        );
        assert!(s.set_impression(l, ben, Some("+"), None).is_err());
        s.cycle_attendance(l, ben, 7).unwrap();
        let e = &s.roster(l).unwrap().entries[1];
        assert_eq!((e.attendance, e.late_minutes), (Attendance::Late, 7));
        let u = s.cycle_attendance(l, ben, 0).unwrap();
        assert_eq!(
            s.roster(l).unwrap().entries[1].attendance,
            Attendance::Present
        );
        s.undo(&u).unwrap();
        assert_eq!(s.roster(l).unwrap().entries[1].attendance, Attendance::Late);
        assert!(s.lesson_has_entries(l).unwrap());

        // Minuten nachträglich ändern, rückgängig, ungültige Werte
        let u = s.set_late_minutes(l, ben, 20).unwrap();
        let e = &s.roster(l).unwrap().entries[1];
        assert_eq!((e.attendance, e.late_minutes), (Attendance::Late, 20));
        s.undo(&u).unwrap();
        assert_eq!(s.roster(l).unwrap().entries[1].late_minutes, 7);
        assert!(s.set_late_minutes(l, ben, 0).is_err());
        // Auch von „anwesend“ aus: Person wird verspätet
        let ada = s.roster(l).unwrap().entries[0].person_id;
        s.set_late_minutes(l, ada, 10).unwrap();
        assert_eq!(s.roster(l).unwrap().entries[0].attendance, Attendance::Late);
    }

    #[test]
    fn weiterspringen_ueberspringt_fehlende_und_bewertete() {
        let (_d, mut s, _c, l) = setup();
        let r = s.roster(l).unwrap();
        let (ada, ben, cem) = (
            r.entries[0].person_id,
            r.entries[1].person_id,
            r.entries[2].person_id,
        );
        s.cycle_attendance(l, ben, 0).unwrap(); // Ben fehlt
        let r = s.roster(l).unwrap();
        assert_eq!(next_person(&r, Some(ada), Order::List), Some(cem));
        s.set_impression(l, cem, Some("o"), None).unwrap();
        let r = s.roster(l).unwrap();
        // Nach Cem: Umlauf zu Ada (ohne Eindruck)
        assert_eq!(next_person(&r, Some(cem), Order::List), Some(ada));
        s.set_impression(l, ada, Some("+"), None).unwrap();
        let r = s.roster(l).unwrap();
        assert_eq!(next_person(&r, Some(ada), Order::List), None);
    }

    #[test]
    fn markierungen_umschalten() {
        let (_d, mut s, _c, l) = setup();
        let ada = s.roster(l).unwrap().entries[0].person_id;
        s.toggle_mark(l, ada, "homework_missing").unwrap();
        assert_eq!(
            s.roster(l).unwrap().entries[0].marks,
            vec!["homework_missing".to_string()]
        );
        let u = s.toggle_mark(l, ada, "homework_missing").unwrap();
        assert!(s.roster(l).unwrap().entries[0].marks.is_empty());
        s.undo(&u).unwrap();
        assert_eq!(s.roster(l).unwrap().entries[0].marks.len(), 1);
        assert!(s.toggle_mark(l, ada, "unbekannt").is_err());
    }

    #[test]
    fn sitzplan_standard_und_tauschen() {
        let (_d, mut s, c, l) = setup();
        let r = s.roster(l).unwrap();
        assert_eq!((r.entries[0].seat_col, r.entries[0].seat_row), (0, 0));
        assert_eq!((r.entries[2].seat_col, r.entries[2].seat_row), (2, 0));
        let (ada, cem) = (r.entries[0].person_id, r.entries[2].person_id);
        s.move_seat(c, ada, 2, 0, date!(2026 - 11 - 27)).unwrap(); // auf Cems Platz → tauschen
        let r = s.roster(l).unwrap();
        let pos = |p: Uuid| {
            r.entries
                .iter()
                .find(|e| e.person_id == p)
                .map(|e| (e.seat_col, e.seat_row))
                .unwrap()
        };
        assert_eq!(pos(ada), (2, 0));
        assert_eq!(pos(cem), (0, 0));
        // Weiterspringen nach Sitzplan: Reihe für Reihe
        assert_eq!(next_person(&r, None, Order::Seats), Some(cem));
    }

    /// C-Punkt (zweite Runde): Wer zurückkommt, bekommt einen freien Platz, wenn sein alter
    /// inzwischen belegt ist.
    #[test]
    fn sitzplatz_nach_rueckkehr() {
        let (_d, mut s, c, l) = setup();
        let r = s.roster(l).unwrap();
        let (ada, cem) = (r.entries[0].person_id, r.entries[2].person_id);
        s.move_seat(c, ada, 0, 0, date!(2026 - 11 - 27)).unwrap();
        s.end_membership(c, ada, Some(date!(2026 - 11 - 27)))
            .unwrap();
        s.move_seat(c, cem, 0, 0, date!(2026 - 12 - 01)).unwrap();
        s.rejoin_membership(c, ada, date!(2026 - 12 - 07)).unwrap();
        let all: Vec<Uuid> = s
            .members(c, date!(2026 - 12 - 07))
            .unwrap()
            .iter()
            .map(|m| m.person_id)
            .collect();
        let seats = s.seats(c, &all).unwrap();
        assert_eq!(seats[&cem], (0, 0));
        assert_ne!(seats[&ada], (0, 0));
    }

    #[test]
    fn verlauf_und_stundenstatus() {
        let (_d, mut s, _c, l) = setup();
        let ada = s.roster(l).unwrap().entries[0].person_id;
        let frueher = s.lessons_on(date!(2026 - 11 - 20)).unwrap()[0].id;
        s.set_impression(frueher, ada, Some("++"), None).unwrap();
        s.set_impression(l, ada, Some("o"), None).unwrap();
        let h = &s.roster(l).unwrap().entries[0].history;
        assert_eq!(h.last().unwrap().as_deref(), Some("o"));
        assert_eq!(h[h.len() - 2].as_deref(), Some("++"));
        assert!(h.len() >= 12, "Freitage seit 02.09.: {}", h.len());
        // Eine ausgefallene Stunde verschwindet aus dem Verlauf
        s.set_lesson_status(frueher, LessonStatus::Cancelled, Some("Exkursion"))
            .unwrap();
        let h2 = &s.roster(l).unwrap().entries[0].history;
        assert_eq!(h2.len(), h.len() - 1);
    }
}
