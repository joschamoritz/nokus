//! Importe für die Einrichtung: Ferien (ics), Stundenplan (WebUntis-ics), Namenslisten (Text).
//!
//! Jeder Import liefert **Vorschläge** mit Hinweisen. Gespeichert wird erst, wenn die Lehrkraft
//! die Vorschau bestätigt hat (UX-Konzept, Abschnitt 8).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{Date, Time, Weekday};
use uuid::Uuid;

use crate::calendar::{
    week_type, BellSchedule, CalendarException, ExceptionKind, WeekPattern, WeekType,
};
use crate::ical::{IcsEvent, IcsTime};

// ---------------------------------------------------------------- Ferien

/// Ganztägige Termine (Ferien-ics des Ministeriums) → Ferien-Ausnahmen.
/// DTEND ist in iCalendar ausschließlich; hier wird es zum letzten Ferientag.
pub fn holidays_from_ics(events: &[IcsEvent]) -> Vec<CalendarException> {
    events
        .iter()
        .filter_map(|e| match (e.start, e.end) {
            (IcsTime::Date(start), IcsTime::Date(end_excl)) => {
                let end = end_excl.previous_day().unwrap_or(start).max(start);
                Some(CalendarException {
                    id: Uuid::now_v7(),
                    kind: ExceptionKind::Holiday,
                    start,
                    end,
                    label: e.summary.trim().to_string(),
                    course_ids: vec![],
                })
            }
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------- Stundenplan

/// Ein aus dem Kalender erkannter Stundenplan-Slot – zur Bestätigung in der Vorschau.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotCandidate {
    /// Titel aus WebUntis, z. B. „D“, „GE Z2“ oder (ältere Freigaben) „D 9b“
    pub summary: String,
    /// Klasse oder Stufe, z. B. „9b“, „Q1“ (aus der Beschreibung oder dem Titel); leer, wenn keine
    pub class_name: String,
    /// Fachkürzel, z. B. „D“, „GE“
    pub subject: String,
    /// Vorschlag für den Namen der Lerngruppe, z. B. „9b Deutsch“, „Q2 Geschichte Z2“
    pub course_label: String,
    /// Gesetzt, wenn der Slot vermutlich kein eigener Unterricht ist (Aufsicht, Bereitschaft,
    /// Einzeltermin) – die Vorschau schlägt dann „nicht übernehmen“ vor.
    pub skip_reason: Option<String>,
    pub location: String,
    pub weekday: Weekday,
    pub start: Time,
    pub end: Time,
    pub periods: Vec<u8>,
    pub pattern: WeekPattern,
    /// Anzahl gefundener Termine
    pub occurrences: usize,
    pub first: Date,
    pub last: Date,
    /// Hinweise für die Vorschau (z. B. unregelmäßige Termine)
    pub notes: Vec<String>,
}

/// Klasse oder Stufe: „5a“, „10d“, „EF“, „Q1“, „Q2“ (auch mehrere Buchstaben wie „7ab“).
pub(crate) fn is_class(token: &str) -> bool {
    let t = token.to_ascii_uppercase();
    if matches!(t.as_str(), "EF" | "Q1" | "Q2" | "E1" | "E2" | "Q3" | "Q4") {
        return true;
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    let rest = &t[digits.len()..];
    !digits.is_empty()
        && digits.len() <= 2
        && (5..=13).contains(&digits.parse::<u32>().unwrap_or(0))
        && rest.len() <= 3
        && rest.chars().all(|c| c.is_ascii_alphabetic())
}

/// Fachname zum Untis-Kürzel (gängige Kürzel; Unbekanntes bleibt Kürzel).
pub(crate) fn subject_name(code: &str) -> String {
    let name = match code.to_ascii_uppercase().as_str() {
        "D" => "Deutsch",
        "GE" | "G" => "Geschichte",
        "E" => "Englisch",
        "M" => "Mathematik",
        "F" => "Französisch",
        "L" => "Latein",
        "S" => "Spanisch",
        "BI" => "Biologie",
        "CH" => "Chemie",
        "PH" => "Physik",
        "EK" => "Erdkunde",
        "PK" | "PO" => "Politik",
        "SW" => "Sozialwissenschaften",
        "PL" => "Philosophie",
        "PP" => "Praktische Philosophie",
        "KR" => "Kath. Religion",
        "ER" => "Ev. Religion",
        "KU" => "Kunst",
        "MU" => "Musik",
        "SP" => "Sport",
        "IF" => "Informatik",
        _ => return code.to_string(),
    };
    name.to_string()
}

/// Termine, die keine eigene Lerngruppe sind (Vertretungsbereitschaft, Präsenzzeiten).
pub(crate) fn is_duty(summary: &str) -> bool {
    let s = summary.to_lowercase().replace([' ', '.'], "");
    [
        "v-ber",
        "vber",
        "bereitschaft",
        "präsenz",
        "praesenz",
        "aufsicht",
        "pause",
    ]
    .iter()
    .any(|k| s.starts_with(k))
}

/// Klasse, Fach und Zusatz (z. B. Kursbezeichnung „G3“) aus Titel und Beschreibung.
pub(crate) fn split_title(summary: &str, description: &str) -> (String, String, String) {
    let desc_classes: Vec<&str> = description
        .split_whitespace()
        .filter(|t| is_class(t))
        .collect();
    let title: Vec<&str> = summary.split_whitespace().collect();
    let title_classes: Vec<&str> = title.iter().copied().filter(|t| is_class(t)).collect();
    let class = if !desc_classes.is_empty() {
        desc_classes.join("/")
    } else {
        title_classes.join("/")
    };
    let rest: Vec<&str> = title.into_iter().filter(|t| !is_class(t)).collect();
    let subject = rest.first().copied().unwrap_or("").to_string();
    let extra = rest.get(1..).unwrap_or(&[]).join(" ");
    (class, subject, extra)
}

/// Vorschlag „Klasse Fach Zusatz“ (z. B. „Q1 Deutsch G3“) aus Titel und Beschreibung.
pub fn label_for(summary: &str, description: &str) -> String {
    let (class, subject, extra) = split_title(summary, description);
    if subject.is_empty() {
        return summary.trim().to_string();
    }
    [class.as_str(), &subject_name(&subject), extra.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Termin ohne eigene Lerngruppe (Bereitschaft, Präsenz, Aufsicht).
pub fn is_duty_title(summary: &str) -> bool {
    is_duty(summary)
}

/// Erkennt aus einzelnen Unterrichtsterminen (WebUntis liefert jede Stunde als eigenen Termin)
/// die wiederkehrenden Slots und ihr Wochenmuster (jede Woche, nur uW, nur gW).
///
/// Termine ab `from` werden berücksichtigt (z. B. Gültigkeitsbeginn eines neuen Plans).
/// WebUntis schreibt (Stand 2026) das Fach in den Titel und Klasse + Lehrkraft in die Beschreibung;
/// ältere Freigaben hatten die Klasse im Titel. Beides wird erkannt.
pub fn slots_from_ics(events: &[IcsEvent], bell: &BellSchedule, from: Date) -> Vec<SlotCandidate> {
    slots_where(events, bell, |d| d >= from)
}

/// Eine Kalenderwoche der Freigabe, aus der gelesen werden kann.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarWeek {
    pub monday: Date,
    pub week_type: WeekType,
    /// Unterrichtstermine in dieser Woche (ohne Aufsichten und Bereitschaft)
    pub lessons: usize,
    /// Tage mit Unterricht (0–7)
    pub days: usize,
    /// So voll wie die übrigen Wochen (mindestens drei Viertel der vollsten)
    pub full: bool,
    /// Wird ohne eigene Auswahl zum Erkennen genommen
    pub automatic: bool,
}

fn monday_of(d: Date) -> Date {
    d - time::Duration::days(i64::from(d.weekday().number_days_from_monday()))
}

/// Tag eines Termins, wenn er nach Unterricht aussieht (mindestens 30 Minuten, mit Fach,
/// keine Aufsicht oder Bereitschaft).
fn teaching_day(e: &IcsEvent) -> Option<Date> {
    match (e.start, e.end) {
        (IcsTime::Local(s), IcsTime::Local(en))
            if s.date() == en.date()
                && (en.time() - s.time()).whole_minutes() >= 30
                && !e.summary.trim().is_empty()
                && !is_duty(&e.summary) =>
        {
            Some(s.date())
        }
        _ => None,
    }
}

/// Wochen des Kalenders und welche davon von selbst zum Erkennen taugen.
///
/// Wochen mit Ferien, Feiertagen oder viel Ausfall zeigen den Plan nur zum Teil (Rückmeldung
/// 21.12.2026: Link in der Woche vor den Weihnachtsferien geladen, kein Plan erkannt). Genommen
/// werden deshalb die vollen Wochen ab `from`. Fehlt dort die gerade oder ungerade Woche ganz,
/// kommen die letzten vollen Wochen davor dazu, höchstens zwei je Wochentyp.
///
/// Weiter zurück als `earliest` (Schuljahresbeginn) geht es nie von selbst: Wer in den
/// Sommerferien einrichtet, bekäme sonst den Plan der letzten Wochen des alten Schuljahres.
pub fn calendar_weeks(events: &[IcsEvent], from: Date, earliest: Date) -> Vec<CalendarWeek> {
    // Die Woche des Schuljahresbeginns selbst zählt mit
    let earliest = monday_of(earliest);
    let mut by_week: BTreeMap<Date, (usize, std::collections::BTreeSet<Date>)> = BTreeMap::new();
    for d in events.iter().filter_map(teaching_day) {
        let w = by_week.entry(monday_of(d)).or_default();
        w.0 += 1;
        w.1.insert(d);
    }
    let most_since = |from: Option<Date>| {
        by_week
            .iter()
            .filter(|(m, _)| from.is_none_or(|f| **m >= f))
            .map(|(_, (n, _))| *n)
            .max()
    };
    let most = most_since(Some(earliest))
        .or_else(|| most_since(None))
        .unwrap_or(0);
    let mut weeks: Vec<CalendarWeek> = by_week
        .into_iter()
        .map(|(monday, (lessons, days))| CalendarWeek {
            monday,
            week_type: week_type(monday),
            lessons,
            days: days.len(),
            full: lessons * 4 >= most * 3,
            automatic: false,
        })
        .collect();
    // Die laufende Woche zählt nur, wenn sie ganz ab `from` liegt
    for w in weeks.iter_mut() {
        w.automatic = w.full && w.monday >= from.max(earliest);
    }
    for t in [WeekType::Odd, WeekType::Even] {
        if weeks.iter().any(|w| w.automatic && w.week_type == t) {
            continue;
        }
        let mut left = 2;
        for w in weeks.iter_mut().rev() {
            if left > 0 && w.full && w.week_type == t && !w.automatic && w.monday >= earliest {
                w.automatic = true;
                left -= 1;
            }
        }
    }
    weeks
}

/// Wie `slots_from_ics`, aber nur aus den angegebenen Wochen (Montage).
pub fn slots_from_weeks(
    events: &[IcsEvent],
    bell: &BellSchedule,
    mondays: &[Date],
) -> Vec<SlotCandidate> {
    slots_where(events, bell, |d| mondays.contains(&monday_of(d)))
}

fn slots_where(
    events: &[IcsEvent],
    bell: &BellSchedule,
    take: impl Fn(Date) -> bool,
) -> Vec<SlotCandidate> {
    // An welchen Tagen hätte eine Stunde stehen können? Tage mit Unterricht; in vollen Wochen
    // auch Tage ohne (dort ist dann wirklich frei – oder Feiertag, dann mit Hinweis).
    let mut busy: std::collections::BTreeSet<Date> = Default::default();
    let mut per_week: BTreeMap<Date, usize> = BTreeMap::new();
    for d in events.iter().filter_map(teaching_day).filter(|d| take(*d)) {
        busy.insert(d);
        *per_week.entry(monday_of(d)).or_default() += 1;
    }
    let most = per_week.values().copied().max().unwrap_or(0);
    let mut possible = busy.clone();
    for (monday, n) in &per_week {
        if n * 4 >= most * 3 {
            for i in 0..5 {
                let d = *monday + time::Duration::days(i);
                if take(d) {
                    possible.insert(d);
                }
            }
        }
    }
    let days_of = |set: &std::collections::BTreeSet<Date>, wd: Weekday, t: WeekType| {
        set.iter()
            .filter(|d| d.weekday() == wd && week_type(**d) == t)
            .count()
    };
    type Key = (String, String, u8, Time, Time);
    let mut groups: BTreeMap<Key, Vec<(Date, String)>> = BTreeMap::new();
    for e in events {
        let (IcsTime::Local(s), IcsTime::Local(en)) = (e.start, e.end) else {
            continue;
        };
        if !take(s.date()) || s.date() != en.date() {
            continue;
        }
        let (class, _, _) = split_title(&e.summary, &e.description);
        let key = (
            e.summary.split_whitespace().collect::<Vec<_>>().join(" "),
            class,
            s.weekday().number_days_from_monday(),
            s.time(),
            en.time(),
        );
        groups
            .entry(key)
            .or_default()
            .push((s.date(), e.location.trim().to_string()));
    }

    // Wie viele verschiedene Stunden je Woche hat eine Lerngruppe (Titel und Klasse)?
    let mut slots_per_course: BTreeMap<(String, String), usize> = BTreeMap::new();
    for k in groups.keys() {
        *slots_per_course
            .entry((k.0.clone(), k.1.clone()))
            .or_default() += 1;
    }

    // Steht zur selben Zeit in den anderen Wochen etwas anderes (8a/8e im Wechsel, Bereitschaft)?
    let times: Vec<(u8, Time, Time, bool, bool)> = groups
        .iter()
        .map(|(k, dates)| {
            let odd = dates.iter().any(|(d, _)| week_type(*d) == WeekType::Odd);
            let even = dates.iter().any(|(d, _)| week_type(*d) == WeekType::Even);
            (k.2, k.3, k.4, odd, even)
        })
        .collect();
    let has_partner = |wd: u8, start: Time, end: Time, own: WeekType| {
        times.iter().any(|(d, s, e, odd, even)| {
            *d == wd
                && *s < end
                && start < *e
                && match own {
                    WeekType::Odd => *even && !*odd,
                    WeekType::Even => *odd && !*even,
                }
        })
    };

    let mut out: Vec<SlotCandidate> = groups
        .into_iter()
        .map(|((summary, class_name, _, start, end), mut dates)| {
            dates.sort();
            let odd = dates
                .iter()
                .filter(|(d, _)| week_type(*d) == WeekType::Odd)
                .count();
            let even = dates.len() - odd;
            let mut notes = Vec::new();
            let wd = dates[0].0.weekday();
            let pattern = if odd > 0 && even > 0 {
                WeekPattern::All
            } else {
                let (own, other, this, that) = if odd > 0 {
                    (WeekPattern::Odd, WeekType::Even, "ungeraden", "geraden")
                } else {
                    (WeekPattern::Even, WeekType::Odd, "geraden", "ungeraden")
                };
                if days_of(&possible, wd, other) == 0 {
                    notes.push(format!(
                        "Nur in {this} Wochen nachgesehen – prüfe, ob die Stunde jede Woche stattfindet."
                    ));
                    WeekPattern::All
                } else {
                    if days_of(&busy, wd, other) == 0 {
                        notes.push(format!(
                            "In den {that} Wochen ist dieser Tag im Kalender leer – prüfe uW/gW."
                        ));
                    }
                    own
                }
            };
            if pattern == WeekPattern::All && dates.len() > 1 && odd.min(even) * 3 < odd.max(even) {
                notes.push(format!(
                    "Unregelmäßig: {odd} Termine in ungeraden, {even} in geraden Wochen."
                ));
            }
            let mut rooms: Vec<&String> = dates.iter().map(|(_, r)| r).collect();
            rooms.sort();
            rooms.dedup();
            if rooms.len() > 1 {
                notes.push(format!(
                    "Wechselnde Räume: {}",
                    rooms
                        .iter()
                        .map(|r| r.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let location = most_common(dates.iter().map(|(_, r)| r.clone()));
            let (_, subject, extra) = split_title(&summary, &class_name);
            let minutes = (end - start).whole_minutes();

            let at = if location.is_empty() {
                String::new()
            } else {
                format!(" ({location})")
            };
            let skip_reason = if minutes < 30 {
                Some(format!("Aufsicht{at}"))
            } else if summary.is_empty() {
                Some(format!("Termin ohne Fach{at}"))
            } else if is_duty(&summary) {
                Some(format!("Kein Unterricht ({summary})"))
            } else if class_name.is_empty() {
                Some("Keine Klasse oder Stufe angegeben".to_string())
            } else if dates.len() == 1 {
                // Hätte die Stunde öfter vorkommen können? Dann ist ein einzelner Termin keine
                // Planstunde. Gab es nur diese eine Gelegenheit, zählt sie mit Hinweis.
                let own = if odd > 0 {
                    WeekType::Odd
                } else {
                    WeekType::Even
                };
                let single = slots_per_course[&(summary.clone(), class_name.clone())] == 1
                    && !has_partner(wd.number_days_from_monday(), start, end, own);
                if days_of(&possible, wd, own) > 1 || (pattern != WeekPattern::All && single) {
                    Some("Nur ein Termin – vermutlich Vertretung oder Verlegung".to_string())
                } else {
                    notes.push("Nur einmal im Kalender gefunden – bitte prüfen.".to_string());
                    None
                }
            } else {
                None
            };

            let course_label = if subject.is_empty() {
                summary.clone()
            } else {
                [class_name.as_str(), &subject_name(&subject), extra.as_str()]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ")
            };

            SlotCandidate {
                weekday: wd,
                periods: bell.periods_for(start, end),
                first: dates[0].0,
                last: dates[dates.len() - 1].0,
                occurrences: dates.len(),
                summary,
                class_name,
                subject,
                course_label,
                skip_reason,
                location,
                start,
                end,
                pattern,
                notes,
            }
        })
        .collect();
    out.sort_by_key(|c| {
        (
            c.weekday.number_days_from_monday(),
            c.start,
            c.course_label.clone(),
        )
    });
    out
}

fn most_common(items: impl Iterator<Item = String>) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for i in items {
        *counts.entry(i).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(_, c)| *c)
        .map(|(k, _)| k)
        .unwrap_or_default()
}

// ---------------------------------------------------------------- Namenslisten

/// Reihenfolge der Namen in einer eingefügten Liste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameOrder {
    /// „Nachname, Vorname“ oder „Nachname Vorname“
    LastFirst,
    /// „Vorname Nachname“
    FirstLast,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameCandidate {
    pub last_name: String,
    pub first_name: String,
    /// Zeile in der Eingabe (1-basiert)
    pub line: usize,
    pub notes: Vec<String>,
}

/// Liest eine eingefügte Namensliste (aus WebUntis, Excel, Word …).
///
/// - Leere Zeilen, Nummerierungen („1.“, „12)“) und Kopfzeilen („Name“, „Nachname“) werden übersprungen.
/// - Tabulatoren und Semikolons (CSV aus Excel) trennen Spalten: Die ersten beiden Spalten, die
///   wie Namen aussehen (ohne Ziffern, nicht „m“/„w“/„d“), gelten als Namen. Anführungszeichen um
///   Zellen fallen weg.
/// - Ein Komma bedeutet immer „Nachname, Vorname“.
/// - Ohne Komma entscheidet `order`; bei mehr als zwei Wörtern gibt es einen Hinweis.
pub fn parse_name_list(text: &str, order: NameOrder) -> Vec<NameCandidate> {
    let mut out: Vec<NameCandidate> = Vec::new();
    for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || is_header(line) {
            continue;
        }
        let mut notes = Vec::new();
        let (last, first) = if line.contains('\t') || line.contains(';') {
            let cols: Vec<&str> = line
                .split(['\t', ';'])
                .map(|c| c.trim().trim_matches('"').trim())
                .filter(|c| !c.is_empty() && is_name_cell(c))
                .collect();
            match (order, cols.as_slice()) {
                (_, [a]) => match a.split_once(',') {
                    Some((l, f)) => (l.trim().to_string(), f.trim().to_string()),
                    None => split_words(a, order, &mut notes),
                },
                (NameOrder::LastFirst, [a, b, ..]) => (a.to_string(), b.to_string()),
                (NameOrder::FirstLast, [a, b, ..]) => (b.to_string(), a.to_string()),
                (_, []) => continue,
            }
        } else if let Some((a, b)) = strip_number(line).split_once(',') {
            (a.trim().to_string(), b.trim().to_string())
        } else {
            split_words(strip_number(line), order, &mut notes)
        };
        if last.is_empty() || first.is_empty() {
            notes.push("Vor- oder Nachname fehlt.".into());
        }
        if out
            .iter()
            .any(|c| c.last_name == last && c.first_name == first)
        {
            notes.push("Doppelt in der Liste – wird als zweite Person aufgenommen.".into());
        }
        out.push(NameCandidate {
            last_name: last,
            first_name: first,
            line: i + 1,
            notes,
        });
    }
    out
}

/// Kopfzeile: ein Spaltentitel irgendwo in der Zeile („Klasse;Nachname;Vorname“), nicht nur
/// vorn (C-Punkt, zweite Runde: sonst wurde die Kopfzeile zur Person).
fn is_header(line: &str) -> bool {
    let l = line.to_lowercase();
    l.split(['\t', ';', ',', ' '])
        .map(|w| w.trim().trim_matches('"'))
        .any(|w| {
            matches!(
                w,
                "name"
                    | "nachname"
                    | "vorname"
                    | "vornamen"
                    | "familienname"
                    | "rufname"
                    | "schüler"
                    | "schülerin"
                    | "schüler*in"
                    | "nr"
                    | "nr."
                    | "lfd."
                    | "klasse"
                    | "geschlecht"
                    | "geburtsdatum"
            )
        })
}

/// Zelle, die ein Name sein kann: keine Ziffern (Nummer, Klasse „9b“, Datum), kein Geschlecht.
fn is_name_cell(c: &str) -> bool {
    !c.chars().any(|x| x.is_ascii_digit())
        && !matches!(
            c.to_lowercase().as_str(),
            "m" | "w" | "d" | "x" | "männlich" | "weiblich" | "divers"
        )
}

fn is_number(s: &str) -> bool {
    s.trim_end_matches(['.', ')'])
        .chars()
        .all(|c| c.is_ascii_digit())
        && !s.is_empty()
}

fn strip_number(line: &str) -> &str {
    let mut parts = line.splitn(2, char::is_whitespace);
    match (parts.next(), parts.next()) {
        (Some(first), Some(rest)) if is_number(first) => rest.trim(),
        _ => line,
    }
}

fn split_words(s: &str, order: NameOrder, notes: &mut Vec<String>) -> (String, String) {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.len() > 2 {
        notes.push(format!(
            "Mehr als zwei Wörter – bitte prüfen, was Vor- und was Nachname ist: „{s}“"
        ));
    }
    match (order, words.as_slice()) {
        (_, []) => (String::new(), String::new()),
        (_, [one]) => (one.to_string(), String::new()),
        // Nachname zuerst: erstes Wort Nachname, Rest Vorname(n)
        (NameOrder::LastFirst, [last, rest @ ..]) => (last.to_string(), rest.join(" ")),
        // Vorname zuerst: letztes Wort Nachname, davor Vorname(n)
        (NameOrder::FirstLast, [rest @ .., last]) => (last.to_string(), rest.join(" ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical;
    use time::macros::{date, time};

    fn ev(summary: &str, room: &str, day: &str, from: &str, to: &str) -> String {
        format!(
            "BEGIN:VEVENT\nUID:{summary}{day}{from}\nSUMMARY:{summary}\nLOCATION:{room}\n\
DTSTART;TZID=Europe/Berlin:{day}T{from}00\nDTEND;TZID=Europe/Berlin:{day}T{to}00\nEND:VEVENT\n"
        )
    }

    /// Erfundener Ausschnitt nach dem Muster des echten Plans ab 02.11.2026 (KW 45 = ungerade).
    fn plan() -> Vec<IcsEvent> {
        let mut s = String::from("BEGIN:VCALENDAR\n");
        // 9b D: Fr 3./4. jede Woche, Mi 3./4. nur gW
        for d in ["20261106", "20261113", "20261120", "20261127"] {
            s += &ev("D 9b", "B104", d, "0945", "1115");
        }
        for d in ["20261111", "20261125"] {
            s += &ev("D 9b", "B104", d, "0945", "1115");
        }
        // 10d GE: Mo 7./8. nur uW (Sek I 13:50–15:20)
        for d in ["20261102", "20261116", "20261130"] {
            s += &ev("GE 10d", "B204", d, "1350", "1520");
        }
        // Termin vor Gültigkeitsbeginn wird ignoriert
        s += &ev("D 9b", "B104", "20261028", "0945", "1115");
        s += "END:VCALENDAR\n";
        ical::parse(&s).unwrap()
    }

    /// Neues WebUntis-Format: Fach im Titel, Klasse + Kürzel in der Beschreibung,
    /// Aufsichten ohne Titel, Vertretungsbereitschaft, Wechsel 8a/8e (uW/gW) im selben Slot.
    #[test]
    fn neues_webuntis_format() {
        fn e(summary: &str, desc: &str, room: &str, day: &str, from: &str, to: &str) -> String {
            let title = if summary.is_empty() {
                String::new()
            } else {
                format!("SUMMARY:{summary}\n")
            };
            let loc = if room.is_empty() {
                String::new()
            } else {
                format!("LOCATION:{room}\n")
            };
            format!(
                "BEGIN:VEVENT\nUID:{summary}{desc}{day}{from}\n{title}{loc}DESCRIPTION:{desc}\n\
DTSTART;TZID=Europe/Vienna:{day}T{from}00\nDTEND;TZID=Europe/Vienna:{day}T{to}00\nEND:VEVENT\n"
            )
        }
        let mut s = String::from("BEGIN:VCALENDAR\n");
        // KW 48 (gerade): 23.–27.11., KW 49 (ungerade): 30.11.–4.12., KW 50 (gerade): 7.–11.12.
        for d in ["20261123", "20261130", "20261207"] {
            s += &e("GE Z2", "Q2 Abc", "C104", d, "0945", "1115");
        }
        // Di 5./6.: 8e in geraden, 8a in ungeraden Wochen
        for d in ["20261124", "20261208"] {
            s += &e("GE", "8e Abc", "B108", d, "1135", "1305");
        }
        s += &e("GE", "8a Abc", "B208", "20261201", "1135", "1305");
        s += &e("GE", "8a Abc", "B208", "20261215", "1135", "1305");
        for d in ["20261125", "20261202"] {
            s += &e("D  G3", "Q1 Abc", "D315", d, "1135", "1305");
            s += &e("", "Abc", "Foyer B", d, "1115", "1135");
            s += &e("V-Ber", "Abc", "", d, "0755", "0925");
        }
        // Einzeltermin (Vertretung)
        s += &e("PH G1", "Q2 Abc", "C004", "20261204", "1135", "1305");
        s += "END:VCALENDAR\n";
        let c = slots_from_ics(
            &ical::parse(&s).unwrap(),
            &BellSchedule::asgsg(),
            date!(2026 - 11 - 23),
        );
        let find = |label: &str| c.iter().find(|x| x.course_label == label).unwrap();

        let q2 = find("Q2 Geschichte Z2");
        assert_eq!((q2.class_name.as_str(), q2.subject.as_str()), ("Q2", "GE"));
        assert_eq!(q2.skip_reason, None);

        assert_eq!(find("8e Geschichte").pattern, WeekPattern::Even);
        assert_eq!(find("8a Geschichte").pattern, WeekPattern::Odd);
        assert_eq!(find("Q1 Deutsch G3").periods, vec![5, 6]);

        let aufsicht = c.iter().find(|x| x.summary.is_empty()).unwrap();
        assert_eq!(aufsicht.skip_reason.as_deref(), Some("Aufsicht (Foyer B)"));
        let vber = c.iter().find(|x| x.summary == "V-Ber").unwrap();
        assert!(vber.skip_reason.is_some());
        assert!(find("Q2 Physik G1").skip_reason.is_some());
        assert_eq!(c.iter().filter(|x| x.skip_reason.is_none()).count(), 4);
    }

    /// Sechs Wochen Plan (Mo–Fr je zwei Stunden, Di 3./4. im Wechsel), davon KW 52 mit nur zwei
    /// Schultagen vor den Ferien, danach Ferien bis 6.1., dann wieder volle Wochen.
    fn vor_den_ferien(until: Date) -> Vec<IcsEvent> {
        let mut s = String::from("BEGIN:VCALENDAR\n");
        let mut d = date!(2026 - 11 - 30);
        while d <= until {
            let wd = d.weekday().number_days_from_monday();
            let free = d >= date!(2026 - 12 - 23) && d <= date!(2027 - 01 - 06);
            if wd < 5 && !free {
                let day = format!("{}{:02}{:02}", d.year(), u8::from(d.month()), d.day());
                let class = ["9b", "10c", "8e", "9b", "10c"][wd as usize];
                s += &ev(&format!("D {class}"), "B104", &day, "0755", "0925");
                if wd == 1 {
                    let odd = week_type(d) == WeekType::Odd;
                    let c = if odd { "GE 8a" } else { "GE 8e" };
                    s += &ev(c, "B108", &day, "0945", "1115");
                } else {
                    s += &ev(&format!("GE {class}"), "B104", &day, "0945", "1115");
                }
            }
            d += time::Duration::days(1);
        }
        s += "END:VCALENDAR\n";
        ical::parse(&s).unwrap()
    }

    fn auto(events: &[IcsEvent], from: Date) -> Vec<Date> {
        calendar_weeks(events, from, date!(2026 - 09 - 02))
            .iter()
            .filter(|w| w.automatic)
            .map(|w| w.monday)
            .collect()
    }

    /// Rückmeldung 21.12.2026: Link in der Woche vor den Weihnachtsferien geladen.
    #[test]
    fn plan_trotz_ferienwoche() {
        let bell = BellSchedule::asgsg();
        let from = date!(2026 - 12 - 21);
        // Vorher: Ab heute steht fast alles nur einmal im Kalender
        let events = vor_den_ferien(date!(2027 - 01 - 22));
        assert_eq!(
            auto(&events, from),
            vec![date!(2027 - 01 - 11), date!(2027 - 01 - 18)],
            "die vollen Wochen nach den Ferien, nicht KW 52 und nicht KW 1"
        );
        let c = slots_from_weeks(&events, &bell, &auto(&events, from));
        assert_eq!(c.len(), 11, "zehn Stunden, Di 3./4. zweimal: {c:#?}");
        assert!(c.iter().all(|x| x.skip_reason.is_none()), "{c:#?}");
        let find = |l: &str| c.iter().find(|x| x.course_label == l).unwrap();
        assert_eq!(find("8a Geschichte").pattern, WeekPattern::Odd);
        assert_eq!(find("9b Deutsch").pattern, WeekPattern::All);
        assert_eq!(
            c.iter()
                .find(|x| x.course_label == "8e Geschichte" && x.weekday == Weekday::Tuesday)
                .unwrap()
                .pattern,
            WeekPattern::Even
        );

        // Reicht der Kalender nur bis vor die Ferien, gelten die letzten vollen Wochen davor
        let events = vor_den_ferien(date!(2026 - 12 - 22));
        assert_eq!(
            auto(&events, from),
            vec![
                date!(2026 - 11 - 30),
                date!(2026 - 12 - 07),
                date!(2026 - 12 - 14)
            ]
        );
        let c = slots_from_weeks(&events, &bell, &auto(&events, from));
        assert_eq!(c.iter().filter(|x| x.skip_reason.is_none()).count(), 11);
    }

    /// Einrichtung in den Sommerferien: Die letzten Wochen des alten Schuljahres stehen noch im
    /// Kalender, gelten aber nicht für das neue. Auswählen lassen sie sich trotzdem.
    #[test]
    fn altes_schuljahr_nie_von_selbst() {
        let events = vor_den_ferien(date!(2026 - 12 - 18));
        let start = date!(2027 - 01 - 07);
        let weeks = calendar_weeks(&events, start, start);
        assert_eq!(weeks.len(), 3);
        assert!(weeks.iter().all(|w| w.full && !w.automatic));
    }

    #[test]
    fn eine_einzige_woche_reicht_mit_hinweis() {
        let events = vor_den_ferien(date!(2027 - 01 - 22));
        let c = slots_from_weeks(&events, &BellSchedule::asgsg(), &[date!(2027 - 01 - 11)]);
        assert_eq!(c.len(), 10);
        assert!(c.iter().all(|x| x.skip_reason.is_none()
            && x.pattern == WeekPattern::All
            && !x.notes.is_empty()));
    }

    #[test]
    fn leerer_kalender_ohne_wochen() {
        assert!(calendar_weeks(&[], date!(2026 - 12 - 21), date!(2026 - 09 - 02)).is_empty());
        assert!(slots_from_weeks(&[], &BellSchedule::asgsg(), &[]).is_empty());
    }

    /// Lokal mit echter Freigabe: `NOKUS_ICS_REAL=pfad cargo test -- --ignored echte_webuntis`
    #[test]
    #[ignore]
    fn echte_webuntis_datei() {
        let path = std::env::var("NOKUS_ICS_REAL").expect("NOKUS_ICS_REAL setzen");
        let text = std::fs::read_to_string(path).unwrap();
        let c = slots_from_ics(
            &ical::parse(&text).unwrap(),
            &BellSchedule::asgsg(),
            date!(2026 - 11 - 23),
        );
        for x in &c {
            println!(
                "{:?} {}–{} {:?} {:<22} {:<5} n={} {:?}",
                x.weekday,
                x.start,
                x.end,
                x.pattern,
                x.course_label,
                x.location,
                x.occurrences,
                x.skip_reason
            );
        }
    }

    #[test]
    fn slots_und_wochenmuster_erkennen() {
        let c = slots_from_ics(&plan(), &BellSchedule::asgsg(), date!(2026 - 11 - 02));
        assert_eq!(c.len(), 3);

        let mo = &c[0];
        assert_eq!(
            (mo.summary.as_str(), mo.weekday),
            ("GE 10d", Weekday::Monday)
        );
        assert_eq!(mo.pattern, WeekPattern::Odd);
        assert_eq!(mo.periods, vec![7, 8]);

        let mi = &c[1];
        assert_eq!(mi.weekday, Weekday::Wednesday);
        assert_eq!(mi.pattern, WeekPattern::Even);
        assert_eq!(mi.periods, vec![3, 4]);

        let fr = &c[2];
        assert_eq!(fr.weekday, Weekday::Friday);
        assert_eq!(fr.pattern, WeekPattern::All);
        assert_eq!(fr.occurrences, 4);
        assert_eq!((fr.start, fr.end), (time!(9:45), time!(11:15)));
        assert!(fr.notes.is_empty());
    }

    #[test]
    fn ferien_aus_ics_mit_letztem_ferientag() {
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:w\nSUMMARY:Weihnachtsferien\n\
DTSTART;VALUE=DATE:20261223\nDTEND;VALUE=DATE:20270107\nEND:VEVENT\nEND:VCALENDAR\n";
        let h = holidays_from_ics(&ical::parse(ics).unwrap());
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].start, date!(2026 - 12 - 23));
        assert_eq!(h[0].end, date!(2027 - 01 - 06));
        assert_eq!(h[0].kind, ExceptionKind::Holiday);
    }

    /// So kommt eine Liste aus der Screenshot-Erkennung: Spalten per Tabulator.
    #[test]
    fn namen_aus_texterkennung() {
        let text = "Nr\tName\tVorname\n1\tMuster\tAnna\tm\n2\tBeispiel, Ben\n3.\tProbe\tClara Marie\t12.03.2010\n";
        let n = parse_name_list(text, NameOrder::LastFirst);
        let names: Vec<_> = n
            .iter()
            .map(|c| (c.last_name.as_str(), c.first_name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Muster", "Anna"),
                ("Beispiel", "Ben"),
                ("Probe", "Clara Marie")
            ]
        );
    }

    #[test]
    fn namenslisten_in_verschiedenen_formen() {
        let text = "Name\n1. Muster, Anna\n\n2. Beispiel, Ben Luca\nTest\tClara\n";
        let n = parse_name_list(text, NameOrder::LastFirst);
        assert_eq!(n.len(), 3);
        assert_eq!(
            (n[0].last_name.as_str(), n[0].first_name.as_str()),
            ("Muster", "Anna")
        );
        assert_eq!(n[1].first_name, "Ben Luca");
        assert_eq!(
            (n[2].last_name.as_str(), n[2].first_name.as_str()),
            ("Test", "Clara")
        );
        assert!(n.iter().all(|c| c.notes.is_empty()));
    }

    /// C-Punkt (zweite Runde): CSV aus Excel mit Semikolon, Kopfzeile, BOM, Klasse und Geschlecht
    #[test]
    fn namensliste_aus_excel_csv() {
        let n = parse_name_list(
            "\u{feff}Klasse;Nachname;Vorname;Geschlecht\n9b;\"Özdemir\";\"Elif\";w\n9b;Test;Ben;m\n",
            NameOrder::LastFirst,
        );
        assert_eq!(n.len(), 2, "{n:?}");
        assert_eq!(
            (n[0].last_name.as_str(), n[0].first_name.as_str()),
            ("Özdemir", "Elif")
        );
        assert_eq!(
            (n[1].last_name.as_str(), n[1].first_name.as_str()),
            ("Test", "Ben")
        );
        // Kopfzeile mit „Lfd. Nr.“ vorn
        assert_eq!(
            parse_name_list(
                "Lfd. Nr.\tName\tVorname\n1\tTest\tBen",
                NameOrder::LastFirst
            )
            .len(),
            1
        );
    }

    #[test]
    fn namen_vorname_zuerst_und_hinweise() {
        let n = parse_name_list(
            "Anna Maria Muster\nBen Beispiel\nBen Beispiel\n",
            NameOrder::FirstLast,
        );
        assert_eq!(
            (n[0].last_name.as_str(), n[0].first_name.as_str()),
            ("Muster", "Anna Maria")
        );
        assert_eq!(n[0].notes.len(), 1, "mehr als zwei Wörter → Hinweis");
        assert_eq!(
            n[2].notes,
            vec!["Doppelt in der Liste – wird als zweite Person aufgenommen.".to_string()]
        );
    }
}
