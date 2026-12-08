//! Stundenplan aus einem Screenshot (z. B. Untis-App, WebUntis-Wochenansicht, Plan als Bild).
//!
//! Die Texterkennung läuft am Gerät (iPad: Vision). Hierher kommen nur die erkannten Textstücke
//! mit ihrer Lage im Bild (0…1, Ursprung oben links). Daraus entsteht wie beim Kalenderimport
//! eine **Vorschau**, die die Lehrkraft prüft und korrigiert, bevor etwas gespeichert wird.
//!
//! Verfahren:
//! 1. Kopfzeile: Wochentage (Mo, Di … oder Montag …) geben die Spalten; fehlende Tage werden aus
//!    dem gleichmäßigen Abstand ergänzt.
//! 2. Links neben dem Raster: Stundennummern („1“, „3.“) und Uhrzeiten („7:55“) geben die Zeilen.
//!    Ohne Nummern gliedern die Uhrzeiten allein.
//! 3. Jedes übrige Textstück fällt in die Zelle (Tag, Stunde) seiner Mitte; Text einer Zelle wird
//!    zusammengesetzt und wie beim Kalender in Klasse, Fach, Zusatz und Raum zerlegt.
//! 4. Gleiche Zellen in aufeinanderfolgenden Stunden werden zur Doppelstunde. Steht der Text nur in
//!    der ersten Stunde eines Blocks (`fill_down`), wird eine folgende leere Stunde angehängt.
//!
//! Die Woche (uW/gW) lässt sich aus einem einzelnen Screenshot nicht erkennen: Alles ist zunächst
//! „jede Woche“.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{Date, Time};

use crate::calendar::{BellSchedule, WeekPattern};
use crate::import::{is_class, is_duty, subject_name, SlotCandidate};

/// Ein erkanntes Textstück; Lage und Größe relativ zum Bild (0…1, Ursprung oben links).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextBox {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl TextBox {
    fn cx(&self) -> f64 {
        self.x + self.w / 2.0
    }
    fn cy(&self) -> f64 {
        self.y + self.h / 2.0
    }
}

fn weekday_of(text: &str) -> Option<u8> {
    let first = text.split_whitespace().next()?;
    let t = first
        .trim_matches(|c: char| c == '.' || c == ',' || c == ':')
        .to_lowercase();
    Some(match t.as_str() {
        "mo" | "montag" => 0,
        "di" | "dienstag" => 1,
        "mi" | "mittwoch" => 2,
        "do" | "donnerstag" => 3,
        "fr" | "freitag" => 4,
        _ => return None,
    })
}

fn time_of(token: &str) -> Option<Time> {
    let t = token.trim_matches(|c: char| !c.is_ascii_digit());
    let (h, m) = t.split_once([':', '.'])?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    Time::from_hms(h.parse().ok()?, m.parse().ok()?, 0).ok()
}

fn tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '|' | ','))
        .filter(|t| !t.is_empty())
        .collect()
}

/// „3“, „3.“ → 3 (Stunden 1–12)
fn period_of(token: &str) -> Option<u8> {
    let t = token.trim_end_matches('.');
    if t.is_empty() || t.len() > 2 || !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    t.parse().ok().filter(|n| (1..=12).contains(n))
}

struct Row {
    number: u8,
    cy: f64,
    times: Vec<Time>,
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// Liest den Wochenplan aus den Textstücken. `known` sind vorhandene Lerngruppen; passt ein
/// Vorschlag zu einer davon („9b“ + „Deutsch“), wird deren Name übernommen.
pub fn slots_from_screenshot(
    boxes: &[TextBox],
    bell: &BellSchedule,
    known: &[String],
    from: Date,
    fill_down: bool,
) -> Result<Vec<SlotCandidate>, String> {
    // 1. Spalten aus der Kopfzeile
    let mut headers: BTreeMap<u8, usize> = BTreeMap::new();
    for (i, b) in boxes.iter().enumerate() {
        if let Some(d) = weekday_of(&b.text) {
            let keep = headers.get(&d).is_none_or(|&j| b.cy() < boxes[j].cy());
            if keep {
                headers.insert(d, i);
            }
        }
    }
    if headers.len() < 2 {
        return Err("Im Bild wurden keine Wochentage (Mo, Di …) erkannt. Nimm einen Screenshot der Wochenansicht mit der Kopfzeile.".into());
    }
    // Gerade durch (Tag, Spaltenmitte): Mitte = a + b·Tag
    let pts: Vec<(f64, f64)> = headers
        .iter()
        .map(|(&d, &i)| (f64::from(d), boxes[i].cx()))
        .collect();
    let n = pts.len() as f64;
    let (sx, sy) = pts
        .iter()
        .fold((0.0, 0.0), |(sx, sy), (x, y)| (sx + x, sy + y));
    let (mx, my) = (sx / n, sy / n);
    let var: f64 = pts.iter().map(|(x, _)| (x - mx).powi(2)).sum();
    let cov: f64 = pts.iter().map(|(x, y)| (x - mx) * (y - my)).sum();
    let slope = cov / var;
    if slope < 0.03 {
        return Err("Die Wochentage stehen nicht nebeneinander. Erkannt wird die Wochenansicht (Tage als Spalten).".into());
    }
    let a = my - slope * mx;
    let header_bottom = headers
        .values()
        .map(|&i| boxes[i].y + boxes[i].h)
        .fold(0.0, f64::max);
    let left = a - slope / 2.0;
    let is_header = |i: usize| headers.values().any(|&j| j == i);

    // 2. Zeilen aus Stundennummern und Uhrzeiten links neben dem Raster
    let mut rows: Vec<Row> = Vec::new();
    let mut marks: Vec<(f64, Time)> = Vec::new();
    let line_h = median(boxes.iter().map(|b| b.h).collect());
    for (i, b) in boxes.iter().enumerate() {
        if is_header(i) || b.cx() >= left || b.cy() <= header_bottom {
            continue;
        }
        let toks = tokens(&b.text);
        if let Some(n) = toks.first().and_then(|t| period_of(t)) {
            if !rows.iter().any(|r| r.number == n) {
                rows.push(Row {
                    number: n,
                    cy: b.cy(),
                    times: vec![],
                });
            }
        }
        for t in &toks {
            if let Some(tm) = time_of(t) {
                marks.push((b.cy(), tm));
            }
        }
    }
    if rows.is_empty() && !marks.is_empty() {
        // Nur Uhrzeiten: Beginn und Ende einer Stunde stehen dicht untereinander
        marks.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut groups: Vec<Vec<(f64, Time)>> = Vec::new();
        for m in &marks {
            match groups.last_mut() {
                Some(g) if m.0 - g[g.len() - 1].0 < line_h * 1.6 => g.push(*m),
                _ => groups.push(vec![*m]),
            }
        }
        for (k, g) in groups.iter().enumerate() {
            let start = g.iter().map(|m| m.1).min().unwrap_or(Time::MIDNIGHT);
            let number = bell
                .periods
                .iter()
                .find(|p| p.start <= start && start < p.end)
                .map(|p| p.number)
                .unwrap_or(k as u8 + 1);
            let cy = g.iter().map(|m| m.0).sum::<f64>() / g.len() as f64;
            rows.push(Row {
                number,
                cy,
                times: vec![],
            });
        }
    }
    if rows.is_empty() {
        return Err(
            "Links neben dem Raster wurden keine Stundennummern oder Uhrzeiten erkannt.".into(),
        );
    }
    rows.sort_by(|x, y| x.cy.total_cmp(&y.cy));
    for (cy, tm) in marks {
        if let Some(r) = rows
            .iter_mut()
            .min_by(|x, y| (x.cy - cy).abs().total_cmp(&(y.cy - cy).abs()))
        {
            r.times.push(tm);
        }
    }
    let gaps: Vec<f64> = rows.windows(2).map(|w| w[1].cy - w[0].cy).collect();
    let gap = if gaps.is_empty() { 1.0 } else { median(gaps) };
    let band = |cy: f64| -> Option<usize> {
        (0..rows.len()).find(|&k| {
            let lo = if k == 0 {
                header_bottom
            } else {
                (rows[k - 1].cy + rows[k].cy) / 2.0
            };
            let hi = if k + 1 == rows.len() {
                rows[k].cy + gap / 2.0
            } else {
                (rows[k].cy + rows[k + 1].cy) / 2.0
            };
            cy > lo && cy <= hi
        })
    };

    // 3. Zellen
    let mut cells: BTreeMap<(u8, usize), Vec<&TextBox>> = BTreeMap::new();
    for (i, b) in boxes.iter().enumerate() {
        if is_header(i) || b.cx() < left || b.cy() <= header_bottom {
            continue;
        }
        let d = ((b.cx() - a) / slope).round();
        if !(0.0..=4.0).contains(&d) {
            continue;
        }
        if let Some(k) = band(b.cy()) {
            cells.entry((d as u8, k)).or_default().push(b);
        }
    }
    let text_of = |v: &Vec<&TextBox>| -> String {
        let mut v = v.clone();
        v.sort_by(|x, y| x.y.total_cmp(&y.y).then(x.x.total_cmp(&y.x)));
        v.iter()
            .map(|b| b.text.trim())
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    // 4. Doppelstunden zusammenfassen
    let mut out = Vec::new();
    for day in 0..5u8 {
        let mut k = 0;
        while k < rows.len() {
            let Some(c) = cells.get(&(day, k)) else {
                k += 1;
                continue;
            };
            let text = text_of(c);
            let mut last = k;
            while last + 1 < rows.len() && rows[last + 1].number == rows[last].number + 1 {
                match cells.get(&(day, last + 1)) {
                    Some(next) if text_of(next) == text => last += 1,
                    None if fill_down && last == k => last += 1,
                    _ => break,
                }
            }
            out.push(candidate(&text, day, &rows[k..=last], bell, known, from));
            k = last + 1;
        }
    }
    if out.is_empty() {
        return Err("Im Raster wurden keine Stunden erkannt.".into());
    }
    Ok(out)
}

fn candidate(
    text: &str,
    day: u8,
    rows: &[Row],
    bell: &BellSchedule,
    known: &[String],
    from: Date,
) -> SlotCandidate {
    let toks: Vec<&str> = text.split_whitespace().collect();
    let class: Vec<&str> = toks
        .iter()
        .copied()
        .filter(|t| is_class(t) && t.chars().any(|c| c.is_ascii_alphabetic()))
        .collect();
    let class_name = class.join("/");
    let subject = toks
        .iter()
        .copied()
        .find(|t| subject_name(t) != *t || is_subject_word(t))
        .unwrap_or("")
        .to_string();
    let oberstufe = class
        .iter()
        .any(|c| matches!(c.to_ascii_uppercase().as_str(), "EF" | "Q1" | "Q2"));
    // Kurszusatz der Oberstufe („G3“, „Z2“)
    let extra = if oberstufe {
        toks.iter()
            .copied()
            .find(|t| {
                t.len() == 2
                    && t.starts_with(|c: char| c.is_ascii_uppercase())
                    && t.ends_with(|c: char| c.is_ascii_digit())
                    && !class.contains(t)
            })
            .unwrap_or("")
    } else {
        ""
    };
    let room = toks
        .iter()
        .copied()
        .find(|t| {
            t.chars().any(|c| c.is_ascii_digit())
                && !class.contains(t)
                && *t != extra
                && time_of(t).is_none()
        })
        .unwrap_or("")
        .to_string();

    let mut notes = Vec::new();
    let mut label = if subject.is_empty() {
        text.to_string()
    } else {
        [class_name.as_str(), &subject_name(&subject), extra]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ")
    };
    if let Some(k) = match_known(&label, &class, &subject_name(&subject), known) {
        label = k;
    }

    let first = &rows[0];
    let last = &rows[rows.len() - 1];
    let bell_of = |n: u8| bell.periods.iter().find(|p| p.number == n);
    let start = first
        .times
        .iter()
        .min()
        .copied()
        .or_else(|| bell_of(first.number).map(|p| p.start));
    let end = last
        .times
        .iter()
        .max()
        .copied()
        .filter(|e| Some(*e) > start)
        .or_else(|| bell_of(last.number).map(|p| p.end));
    if first.times.is_empty() || last.times.len() < 2 {
        notes.push("Uhrzeit aus dem Stundenraster ergänzt – bitte prüfen.".to_string());
    }
    let (start, end, skip) = match (start, end) {
        (Some(s), Some(e)) if s < e => (s, e, None),
        _ => (
            Time::from_hms(8, 0, 0).unwrap_or(Time::MIDNIGHT),
            Time::from_hms(8, 45, 0).unwrap_or(Time::MIDNIGHT),
            Some("Uhrzeit nicht erkannt – von Hand eintragen".to_string()),
        ),
    };
    let skip_reason = skip.or_else(|| {
        if is_duty(text) {
            Some(format!("Kein Unterricht ({text})"))
        } else if subject.is_empty() {
            Some("Kein Fach erkannt".to_string())
        } else {
            None
        }
    });

    SlotCandidate {
        summary: text.to_string(),
        class_name,
        subject,
        course_label: label,
        skip_reason,
        location: room,
        weekday: match day {
            0 => time::Weekday::Monday,
            1 => time::Weekday::Tuesday,
            2 => time::Weekday::Wednesday,
            3 => time::Weekday::Thursday,
            _ => time::Weekday::Friday,
        },
        start,
        end,
        periods: rows.iter().map(|r| r.number).collect(),
        pattern: WeekPattern::All,
        occurrences: 0,
        first: from,
        last: from,
        notes,
    }
}

fn is_subject_word(t: &str) -> bool {
    matches!(
        t.to_lowercase().as_str(),
        "deutsch"
            | "geschichte"
            | "englisch"
            | "mathematik"
            | "mathe"
            | "biologie"
            | "erdkunde"
            | "politik"
            | "kunst"
            | "musik"
            | "sport"
    )
}

/// Vorhandene Lerngruppe mit gleicher Klasse und gleichem Fach (Groß-/Kleinschreibung egal).
fn match_known(label: &str, class: &[&str], subject: &str, known: &[String]) -> Option<String> {
    if let Some(k) = known.iter().find(|k| k.eq_ignore_ascii_case(label)) {
        return Some(k.clone());
    }
    if class.is_empty() || subject.is_empty() {
        return None;
    }
    let hits: Vec<&String> = known
        .iter()
        .filter(|k| {
            let words: Vec<String> = k.split_whitespace().map(str::to_lowercase).collect();
            class.iter().all(|c| words.contains(&c.to_lowercase()))
                && words.contains(&subject.to_lowercase())
        })
        .collect();
    (hits.len() == 1).then(|| hits[0].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, time};

    fn b(text: &str, x: f64, y: f64) -> TextBox {
        TextBox {
            text: text.into(),
            x,
            y,
            w: 0.06,
            h: 0.02,
        }
    }

    /// Wochenansicht wie in der Untis-App: Spalten Mo–Fr, links Nummer und Uhrzeiten.
    fn plan() -> Vec<TextBox> {
        let col = |d: f64| 0.15 + d * 0.17;
        let row = |n: f64| 0.12 + (n - 1.0) * 0.1;
        let mut v = vec![
            b("Mo 07.12.", col(0.0), 0.05),
            b("Di 08.12.", col(1.0), 0.05),
            // Mittwoch nicht erkannt
            b("Do 10.12.", col(3.0), 0.05),
            b("Fr 11.12.", col(4.0), 0.05),
        ];
        for n in 1..=6 {
            v.push(b(&n.to_string(), 0.02, row(f64::from(n))));
        }
        v.push(b("7:55", 0.06, row(1.0) - 0.012));
        v.push(b("8:40", 0.06, row(1.0) + 0.012));
        v.push(b("8:40", 0.06, row(2.0) - 0.012));
        v.push(b("9:25", 0.06, row(2.0) + 0.012));
        // Mo 1./2.: 9b Deutsch (Text in beiden Stunden)
        for n in [1.0, 2.0] {
            v.push(b("D", col(0.0), row(n) - 0.01));
            v.push(b("9b A12", col(0.0), row(n) + 0.01));
        }
        // Mi 3.: Geschichte 8a (Spalte ohne Kopf)
        v.push(b("GE 8a", col(2.0), row(3.0)));
        v.push(b("B104", col(2.0), row(3.0) + 0.015));
        // Do 5./6.: Q1 Deutsch G3, Text nur in der ersten Stunde
        v.push(b("D G3 Q1", col(3.0), row(5.0)));
        v.push(b("D315", col(3.0), row(5.0) + 0.015));
        // Fr 4.: Aufsicht
        v.push(b("Aufsicht Hof", col(4.0), row(4.0)));
        v
    }

    #[test]
    fn wochenplan_aus_textstuecken() {
        let known = vec!["9b Deutsch".to_string(), "8A Geschichte".to_string()];
        let s = slots_from_screenshot(
            &plan(),
            &BellSchedule::asgsg(),
            &known,
            date!(2026 - 12 - 07),
            false,
        )
        .unwrap();
        let get = |d: time::Weekday| s.iter().find(|c| c.weekday == d).unwrap();

        let mo = get(time::Weekday::Monday);
        assert_eq!(mo.course_label, "9b Deutsch");
        assert_eq!(mo.periods, vec![1, 2]);
        assert_eq!((mo.start, mo.end), (time!(7:55), time!(9:25)));
        assert_eq!(mo.location, "A12");
        assert!(mo.notes.is_empty(), "{:?}", mo.notes);

        let mi = get(time::Weekday::Wednesday);
        assert_eq!(
            mi.course_label, "8A Geschichte",
            "vorhandene Lerngruppe trotz Schreibweise"
        );
        assert_eq!(mi.location, "B104");
        assert_eq!(
            (mi.start, mi.end),
            (time!(9:45), time!(10:30)),
            "aus dem Stundenraster"
        );
        assert!(!mi.notes.is_empty());

        let dos: Vec<_> = s
            .iter()
            .filter(|c| c.weekday == time::Weekday::Thursday)
            .collect();
        assert_eq!(dos.len(), 1);
        assert_eq!(dos[0].course_label, "Q1 Deutsch G3");
        assert_eq!(
            dos[0].periods,
            vec![5],
            "ohne fill_down nur die erste Stunde"
        );
        assert_eq!(dos[0].location, "D315");

        let fr = get(time::Weekday::Friday);
        assert!(fr
            .skip_reason
            .as_deref()
            .unwrap()
            .starts_with("Kein Unterricht"));

        let s = slots_from_screenshot(
            &plan(),
            &BellSchedule::asgsg(),
            &known,
            date!(2026 - 12 - 07),
            true,
        )
        .unwrap();
        let q1 = s
            .iter()
            .find(|c| c.course_label == "Q1 Deutsch G3")
            .unwrap();
        assert_eq!(q1.periods, vec![5, 6]);
        assert_eq!((q1.start, q1.end), (time!(11:35), time!(13:05)));
        // Mo bleibt eine Doppelstunde, keine dritte Stunde angehängt
        assert_eq!(
            s.iter()
                .find(|c| c.weekday == time::Weekday::Monday)
                .unwrap()
                .periods,
            vec![1, 2]
        );
    }

    #[test]
    fn nur_uhrzeiten_ohne_nummern() {
        let mut v: Vec<TextBox> = plan()
            .into_iter()
            .filter(|t| period_of(&t.text).is_none())
            .collect();
        // dritte Stunde nur über Uhrzeiten
        v.push(b("9:45", 0.06, 0.32 - 0.012));
        v.push(b("10:30", 0.06, 0.32 + 0.012));
        let s = slots_from_screenshot(
            &v,
            &BellSchedule::asgsg(),
            &[],
            date!(2026 - 12 - 07),
            false,
        )
        .unwrap();
        let mo = s
            .iter()
            .find(|c| c.weekday == time::Weekday::Monday)
            .unwrap();
        assert_eq!(mo.periods, vec![1, 2]);
        let mi = s
            .iter()
            .find(|c| c.weekday == time::Weekday::Wednesday)
            .unwrap();
        assert_eq!(mi.periods, vec![3]);
        assert_eq!(mi.course_label, "8a Geschichte");
    }

    #[test]
    fn ohne_kopfzeile_klare_meldung() {
        let v = vec![b("D 9b", 0.3, 0.3)];
        assert!(slots_from_screenshot(
            &v,
            &BellSchedule::asgsg(),
            &[],
            date!(2026 - 12 - 07),
            false
        )
        .unwrap_err()
        .contains("Wochentage"));
    }
}
