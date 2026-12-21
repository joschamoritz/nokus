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
//!
//! **Untis-Ausdruck** (Desktop-Untis, PDF oder Bild; Rückmeldung 21.12.2026): Links steht eine
//! Uhrzeitachse (8.00, 9.00 …), Beginn und Ende jeder Stunde stehen klein in den Ecken ihres
//! Kastens. Dafür gibt es ein eigenes Verfahren (`print_slots`): Aus der Achse entsteht der
//! Zusammenhang Höhe → Uhrzeit; eine Uhrzeit knapp unter ihrer Linie ist ein Beginn, knapp darüber
//! ein Ende. Der Kasten dazwischen gehört zu einer Stunde. Zwei gleiche Beginne am selben Tag sind
//! nebeneinander stehende Kästen (uW | gW).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::{Date, Time};

use crate::calendar::{BellSchedule, WeekPattern};
use crate::import::{is_class, is_duty, subject_name, SlotCandidate};

/// „09B“ → „9B“, „Q1.“ → „Q1“ (Untis-Ausdruck); andere Wörter bleiben.
fn clean_token(t: &str) -> &str {
    let bare = t.trim_end_matches(['.', ',']);
    if !is_class(bare) {
        return t;
    }
    if bare.len() > 2 && bare.starts_with('0') {
        &bare[1..]
    } else {
        bare
    }
}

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

    // Untis-Ausdruck mit Uhrzeiten in den Kästen
    let frame = Frame {
        a,
        slope,
        header_bottom,
    };
    let printed = print_slots(boxes, &frame, bell, known, from);
    if printed.iter().filter(|c| c.skip_reason.is_none()).count() >= 2 {
        return Ok(printed);
    }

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
        // Zeilenweise: Einzelne Wörter derselben Zeile liegen nie ganz genau auf einer Höhe
        v.sort_by(|x, y| x.cy().total_cmp(&y.cy()));
        let mut lines: Vec<Vec<&TextBox>> = Vec::new();
        for b in v {
            match lines.last_mut() {
                Some(l) if (b.cy() - l[0].cy()).abs() < 0.5 * l[0].h.min(b.h) => l.push(b),
                _ => lines.push(vec![b]),
            }
        }
        for l in lines.iter_mut() {
            l.sort_by(|x, y| x.x.total_cmp(&y.x));
        }
        lines
            .iter()
            .flatten()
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

/// Lage der Tagesspalten: Mitte = a + slope·Tag.
struct Frame {
    a: f64,
    slope: f64,
    header_bottom: f64,
}

/// Ein Wort mit seiner Mitte (aus einem Textstück anteilig zerlegt: Die Texterkennung fasst
/// nebeneinander stehende Kästen gern zu einem Stück zusammen).
struct Word {
    text: String,
    x: f64,
    y: f64,
}

fn words(boxes: &[TextBox]) -> Vec<Word> {
    let mut out = Vec::new();
    for b in boxes {
        let total = b.text.chars().count().max(1) as f64;
        let mut pos = 0usize;
        for part in b.text.split(' ') {
            let n = part.chars().count();
            if !part.trim().is_empty() {
                out.push(Word {
                    text: part.trim().to_string(),
                    x: b.x + b.w * (pos as f64 + n as f64 / 2.0) / total,
                    y: b.cy(),
                });
            }
            pos += n + 1;
        }
    }
    out
}

fn minutes(t: Time) -> f64 {
    f64::from(t.hour()) * 60.0 + f64::from(t.minute())
}

/// Uhrzeit im Kasten; auch mit Komma („7,55“) gelesen.
fn corner_time(token: &str) -> Option<Time> {
    time_of(&token.replace(',', ".")).filter(|t| (6..=21).contains(&t.hour()))
}

/// Sieht aus wie eine (womöglich falsch gelesene) Uhrzeit: „7.55“, „7.ss“, „S.4S“, „fl.fS“.
fn looks_like_time(token: &str) -> bool {
    let c: Vec<char> = token.chars().collect();
    let sep = |c: &char| matches!(c, '.' | ':' | ',');
    let Some(i) = c.iter().position(sep) else {
        return false;
    };
    let rest = c.len() - i - 1;
    (1..=2).contains(&i) && (1..=3).contains(&rest) && !c.last().is_some_and(sep) && c.len() >= 4
}

/// Stundenmarke der Achse: „8.00“, auch verkürzt gelesen als „8.“.
fn axis_time(token: &str) -> Option<Time> {
    corner_time(token).or_else(|| {
        let h = token.strip_suffix(['.', ',', ':'])?;
        Time::from_hms(h.parse().ok()?, 0, 0)
            .ok()
            .filter(|t| (6..=21).contains(&t.hour()))
    })
}

/// Klasse mit typischen Verwechslungen der Texterkennung in Ordnung bringen: „IOD“ → „10D“,
/// „098“ → „09B“, „02.“ → „Q2“. `None`, wenn nichts Eindeutiges herauskommt.
fn repair_class(token: &str) -> Option<String> {
    let bare = token.trim_end_matches(['.', ',']);
    match bare {
        "01" | "O1" | "Ql" | "QI" => return Some("Q1".into()),
        "02" | "O2" => return Some("Q2".into()),
        _ => {}
    }
    let c: Vec<char> = bare.chars().collect();
    let [a, b, letter] = c[..] else { return None };
    let digit = |c: char| match c {
        'I' | 'l' | 'i' => '1',
        'O' | 'o' => '0',
        c => c,
    };
    let letter = match letter {
        '8' | '3' => 'B',
        '0' => 'D',
        c => c,
    };
    let fixed: String = [digit(a), digit(b), letter].iter().collect();
    let year: u8 = fixed[..fixed.len() - letter.len_utf8()].parse().ok()?;
    ((5..=10).contains(&year) && is_class(&fixed)).then(|| clean_token(&fixed).to_string())
}

/// „GEZ2“ → („GE“, „Z2“), wenn vorn ein bekanntes Fachkürzel steht.
fn split_course(t: &str) -> Option<(&str, &str)> {
    if !t.is_ascii() || t.len() < 3 {
        return None;
    }
    let (subject, course) = t.split_at(t.len() - 2);
    let c = course.as_bytes();
    (c[0].is_ascii_uppercase()
        && c[1].is_ascii_digit()
        && !is_class(t)
        && subject_name(subject) != subject)
        .then_some((subject, course))
}

/// Raum oder Kurs mit l/I statt 1 und O statt 0: „Gl“ → „G1“, „CIOI“ → „C101“.
fn repair_digits(t: &str) -> Option<String> {
    let mut c = t.chars();
    let first = c.next().filter(|c| c.is_ascii_uppercase())?;
    let rest: Option<String> = c
        .map(|c| match c {
            'I' | 'l' => Some('1'),
            'O' => Some('0'),
            c if c.is_ascii_digit() => Some(c),
            _ => None,
        })
        .collect();
    let rest = rest.filter(|r| matches!(r.len(), 1 | 3))?;
    // Fachkürzel bleiben
    Some(format!("{first}{rest}")).filter(|f| f != t && subject_name(t) == t)
}

/// Gerade Höhe → Minuten aus Punkten (y, Minuten), unempfindlich gegen einzelne Lesefehler
/// (Median der Steigungen und Achsenabschnitte).
fn fit_axis(pts: &[(f64, f64)]) -> Option<(f64, f64)> {
    let mut slopes = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        for q in &pts[i + 1..] {
            if (q.0 - p.0).abs() > 0.03 {
                slopes.push((q.1 - p.1) / (q.0 - p.0));
            }
        }
    }
    if slopes.is_empty() {
        return None;
    }
    let m = median(slopes);
    (m > 0.0).then(|| (m, median(pts.iter().map(|p| p.1 - m * p.0).collect())))
}

/// Liest einen Untis-Ausdruck (Verfahren siehe oben). Leer, wenn das Bild keiner ist.
fn print_slots(
    boxes: &[TextBox],
    f: &Frame,
    bell: &BellSchedule,
    known: &[String],
    from: Date,
) -> Vec<SlotCandidate> {
    /// Uhrzeit in einer Kastenecke
    struct Corner {
        day: u8,
        t: Time,
        x: f64,
    }
    let left = f.a - f.slope / 2.0;
    let all = words(boxes);
    let below: Vec<&Word> = all.iter().filter(|w| w.y > f.header_bottom).collect();
    let axis: Vec<(f64, f64)> = below
        .iter()
        .filter(|w| w.x < left)
        .filter_map(|w| axis_time(&w.text).map(|t| (w.y, minutes(t))))
        .collect();
    let inside: Vec<(&Word, Time)> = below
        .iter()
        .filter(|w| w.x >= left)
        .filter_map(|w| corner_time(&w.text).map(|t| (*w, t)))
        .collect();
    if inside.len() < 4 {
        return vec![];
    }
    // Achse; fehlt sie im Ausschnitt, tragen Beginn und Ende der Kästen selbst die Gerade
    let own: Vec<(f64, f64)> = inside.iter().map(|(w, t)| (w.y, minutes(*t))).collect();
    let Some((m, b)) = (if axis.len() >= 3 {
        fit_axis(&axis)
    } else {
        fit_axis(&own)
    }) else {
        return vec![];
    };
    let at = |y: f64| m * y + b;
    let day_of = |x: f64| {
        let d = ((x - f.a) / f.slope).round();
        (0.0..=4.0).contains(&d).then_some(d as u8)
    };

    // So weit stehen die Uhrzeiten von ihrer Linie entfernt (in Minuten der Achse)
    let gap = median(
        inside
            .iter()
            .map(|(w, t)| (at(w.y) - minutes(*t)).abs())
            .filter(|o| *o <= 15.0)
            .collect(),
    );
    // Ohne Achse ist die Gerade aus Beginn und Ende gemischt und damit ungenauer
    let tolerance = if axis.len() >= 3 { 5.0 } else { 30.0 };
    let fits = |w: &Word, t: Time| ((at(w.y) - minutes(t)).abs() - gap).abs() <= tolerance;
    let (mut starts, mut ends) = (Vec::new(), Vec::new());
    for (w, t) in inside.iter().filter(|(w, t)| fits(w, *t)) {
        let Some(day) = day_of(w.x) else { continue };
        let c = Corner { day, t: *t, x: w.x };
        if at(w.y) > minutes(*t) {
            starts.push(c);
        } else {
            ends.push(c);
        }
    }
    // Falsch gelesene Uhrzeiten („7.ss“, „7.95“): Die Lage verrät, welche gemeint ist – sicher
    // gelesene Zeiten der Woche und die Stundenzeiten der Schule kommen in Frage
    let known_starts: Vec<Time> = starts
        .iter()
        .map(|c| c.t)
        .chain(bell.periods.iter().map(|p| p.start))
        .collect();
    let known_ends: Vec<Time> = ends
        .iter()
        .map(|c| c.t)
        .chain(bell.periods.iter().map(|p| p.end))
        .collect();
    for w in below.iter().filter(|w| w.x >= left) {
        if !looks_like_time(&w.text) || corner_time(&w.text).is_some_and(|t| fits(w, t)) {
            continue;
        }
        let Some(day) = day_of(w.x) else { continue };
        let nearest = |v: &[Time], line: f64| {
            v.iter()
                .map(|t| ((minutes(*t) - line).abs(), *t))
                .filter(|(d, _)| *d <= 5.0)
                .min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let s = nearest(&known_starts, at(w.y) - gap);
        let e = nearest(&known_ends, at(w.y) + gap);
        let c = |t: Time| Corner { day, t, x: w.x };
        match (s, e) {
            (Some(s), Some(e)) if e.0 < s.0 => ends.push(c(e.1)),
            (Some(s), _) => starts.push(c(s.1)),
            (None, Some(e)) => ends.push(c(e.1)),
            _ => {}
        }
    }
    // Häufigste Partnerzeit in der Woche, falls eine Ecke nicht gelesen wurde
    let mut pairs: BTreeMap<(Time, Time), usize> = BTreeMap::new();
    let next_end = |day: u8, s: Time| {
        let limit = starts
            .iter()
            .filter(|c| c.day == day && c.t > s)
            .map(|c| c.t)
            .min();
        ends.iter()
            .filter(|c| c.day == day && c.t > s && limit.is_none_or(|l| c.t <= l))
            .map(|c| c.t)
            .min()
    };
    for s in &starts {
        if let Some(e) = next_end(s.day, s.t) {
            *pairs.entry((s.t, e)).or_default() += 1;
        }
    }
    let usual = |hit: &dyn Fn(&(Time, Time)) -> bool| {
        pairs
            .iter()
            .filter(|(p, _)| hit(p))
            .max_by_key(|(_, n)| **n)
            .map(|(p, _)| *p)
    };
    let block_from = |s: Time| {
        bell.blocks(true)
            .into_iter()
            .find(|b| b.start == s)
            .map(|b| (b.start, b.end))
    };

    // Kästen je Tag: (Beginn, Ende, Zeit ergänzt?)
    let mut cells: Vec<(u8, Time, Time, bool)> = Vec::new();
    for s in &starts {
        // Reicht der Kasten über die übliche Dauer hinaus, fehlen dazwischen Uhrzeiten
        let typical = usual(&|p| p.0 == s.t && (p.1 - p.0).whole_minutes() <= 100)
            .or_else(|| block_from(s.t))
            .map(|p| p.1);
        let (e, guessed) = match (next_end(s.day, s.t), typical) {
            (Some(e), Some(u)) if e > u && (e - s.t).whole_minutes() > 100 => (Some(u), true),
            (Some(e), _) => (Some(e), false),
            (None, u) => (u, true),
        };
        if let Some(e) = e {
            if !cells.iter().any(|c| c.0 == s.day && c.1 == s.t) {
                cells.push((s.day, s.t, e, guessed));
            }
        }
    }
    for e in &ends {
        if cells
            .iter()
            .any(|c| c.0 == e.day && c.1 < e.t && e.t <= c.2)
        {
            continue;
        }
        let s = usual(&|p| p.1 == e.t).map(|p| p.0).or_else(|| {
            bell.blocks(true)
                .into_iter()
                .find(|b| b.end == e.t)
                .map(|b| b.start)
        });
        if let Some(s) = s {
            if !cells.iter().any(|c| c.0 == e.day && c.1 < e.t && s < c.2) {
                cells.push((e.day, s, e.t, true));
            }
        }
    }
    cells.sort();

    let mut out: Vec<(SlotCandidate, usize)> = Vec::new();
    for (day, s, e, guessed) in cells {
        let count = |v: &[Corner], t: Time| v.iter().filter(|c| c.day == day && c.t == t).count();
        let lanes = count(&starts, s).max(count(&ends, e)).clamp(1, 4);
        let col_left = f.a + f.slope * (f64::from(day) - 0.5);
        let lane_w = f.slope / lanes as f64;
        // Trennlinie zwischen zwei Kästen genauer aus der Lage der Beginnzeiten: Sie stehen
        // jeweils am linken Rand
        let mut lefts: Vec<f64> = starts
            .iter()
            .filter(|c| c.day == day && c.t == s)
            .map(|c| c.x)
            .collect();
        lefts.sort_by(f64::total_cmp);
        let bounds: Vec<f64> = (0..=lanes)
            .map(|i| {
                if lefts.len() == lanes && i > 0 && i < lanes {
                    col_left + (lefts[i] - lefts[0])
                } else {
                    col_left + lane_w * i as f64
                }
            })
            .collect();
        let first = out.len();
        for i in 0..lanes {
            let mut inside: Vec<&Word> = below
                .iter()
                .copied()
                .filter(|w| {
                    w.x >= bounds[i]
                        && w.x < bounds[i + 1]
                        && at(w.y) > minutes(s)
                        && at(w.y) < minutes(e)
                        && !looks_like_time(&w.text)
                })
                .collect();
            if inside.is_empty() {
                continue;
            }
            // Zeilen von oben nach unten, darin von links nach rechts
            inside.sort_by(|p, q| p.y.total_cmp(&q.y));
            let mut line = 0;
            let mut last_y = inside[0].y;
            let mut order: Vec<(i32, &Word)> = Vec::new();
            for w in inside {
                if (at(w.y) - at(last_y)).abs() > 7.0 {
                    line += 1;
                    last_y = w.y;
                }
                order.push((line, w));
            }
            order.sort_by(|p, q| p.0.cmp(&q.0).then(p.1.x.total_cmp(&q.1.x)));
            let mut pattern = WeekPattern::All;
            let mut toks: Vec<String> = Vec::new();
            // Der Raum steht unter Klasse und Fach; in halben Kästen sähe „C1“ sonst wie ein
            // Kurszusatz aus
            let mut room = String::new();
            for (line, w) in &order {
                let text = repair_digits(&w.text).unwrap_or_else(|| w.text.clone());
                match text.to_lowercase().trim_matches('.') {
                    "uw" | "uvv" => pattern = WeekPattern::Odd,
                    "gw" | "gvv" => pattern = WeekPattern::Even,
                    _ if *line > 0
                        && room.is_empty()
                        && text.chars().any(|c| c.is_ascii_digit()) =>
                    {
                        room = text;
                    }
                    _ => {
                        let repaired = (toks.is_empty() && !is_class(clean_token(&text)))
                            .then(|| repair_class(&text))
                            .flatten();
                        let t = repaired.as_deref().unwrap_or(clean_token(&text));
                        // „10D“ → „10d“ wie in WebUntis
                        // „GEZ2“: Fach und Kurs ohne Lücke gelesen
                        if let Some((subject, course)) = split_course(t) {
                            toks.push(subject.to_string());
                            toks.push(course.to_string());
                            continue;
                        }
                        toks.push(
                            if is_class(t) && t.starts_with(|c: char| c.is_ascii_digit()) {
                                t.to_lowercase()
                            } else {
                                t.to_string()
                            },
                        );
                    }
                }
            }
            if toks.is_empty() {
                continue;
            }
            let mut c = printed_candidate(&toks.join(" "), day, (s, e), bell, known, from);
            c.pattern = pattern;
            if !room.is_empty() {
                c.location = room;
            }
            if guessed {
                c.notes
                    .push("Beginn oder Ende nicht gelesen, ergänzt – bitte prüfen.".into());
            }
            out.push((c, lanes));
        }
        // Zwei Kästen, nur einer mit uW/gW: der andere gilt in den übrigen Wochen
        if let [(p, _), (q, _)] = &mut out[first..] {
            match (p.pattern, q.pattern) {
                (WeekPattern::Odd, WeekPattern::All) => q.pattern = WeekPattern::Even,
                (WeekPattern::Even, WeekPattern::All) => q.pattern = WeekPattern::Odd,
                (WeekPattern::All, WeekPattern::Odd) => p.pattern = WeekPattern::Even,
                (WeekPattern::All, WeekPattern::Even) => p.pattern = WeekPattern::Odd,
                (WeekPattern::All, WeekPattern::All) => {
                    for c in [p, q] {
                        c.notes
                            .push("Zwei Stunden zur selben Zeit – prüfe uW/gW.".into());
                    }
                }
                _ => {}
            }
        }
    }

    // In halben Kästen schneidet Untis Fach, Kurs und Raum ab („Q1. D“, „D3“): aus einer ganzen
    // Stunde derselben Lerngruppe ergänzen, wenn es genau eine passende gibt
    let whole: Vec<(String, String, String)> = out
        .iter()
        .filter(|(c, lanes)| *lanes == 1 && c.skip_reason.is_none())
        .map(|(c, _)| {
            (
                c.class_name.clone(),
                c.course_label.clone(),
                c.location.clone(),
            )
        })
        .collect();
    out.into_iter()
        .map(|(mut c, lanes)| {
            if lanes > 1 && c.skip_reason.is_none() {
                let mut labels: Vec<&str> = whole
                    .iter()
                    .filter(|w| w.0 == c.class_name && w.1.starts_with(&c.course_label))
                    .map(|w| w.1.as_str())
                    .collect();
                labels.sort_unstable();
                labels.dedup();
                if let [one] = labels[..] {
                    c.course_label = one.to_string();
                }
                let mut rooms: Vec<&str> = whole
                    .iter()
                    .filter(|w| w.1 == c.course_label && w.2.starts_with(&c.location))
                    .map(|w| w.2.as_str())
                    .collect();
                rooms.sort_unstable();
                rooms.dedup();
                match rooms[..] {
                    [one] => c.location = one.to_string(),
                    _ => c.notes.push(
                        "Schmaler Kasten: Raum vielleicht abgeschnitten – bitte prüfen.".into(),
                    ),
                }
            }
            c
        })
        .collect()
}

/// Stunde aus einem Kasten des Untis-Ausdrucks: Zeiten stehen fest, der Text wie beim Raster.
fn printed_candidate(
    text: &str,
    day: u8,
    (start, end): (Time, Time),
    bell: &BellSchedule,
    known: &[String],
    from: Date,
) -> SlotCandidate {
    let row = Row {
        number: 1,
        cy: 0.0,
        times: vec![start, end],
    };
    let mut c = candidate(text, day, &[row], bell, known, from);
    c.periods = bell.periods_for(start, end);
    // In halben Kästen bleibt von „V-Ber“ nur „V“
    if text.eq_ignore_ascii_case("V") {
        c.skip_reason = Some("Vermutlich Vertretungsbereitschaft (V)".into());
    } else if !c.class_name.is_empty() && c.subject.is_empty() {
        // Kasten mit Klasse ist Unterricht; nur das Fachkürzel wurde nicht gelesen
        c.skip_reason = None;
        c.notes.push("Fach nicht erkannt – bitte ergänzen.".into());
    }
    c
}

fn candidate(
    text: &str,
    day: u8,
    rows: &[Row],
    bell: &BellSchedule,
    known: &[String],
    from: Date,
) -> SlotCandidate {
    let toks: Vec<&str> = text.split_whitespace().map(clean_token).collect();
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

    /// Untis-Ausdruck (erfunden): Uhrzeitachse links, Zeiten in den Kastenecken, halbe Kästen.
    /// Maße wie im Ausdruck: Spalte 94, Stunde 55,7 von 541 × 632.
    fn ausdruck(axis: bool) -> Vec<TextBox> {
        let b = |t: &str, x: f64, y: f64| TextBox {
            text: t.into(),
            x: x / 541.0 - 0.02,
            y: y / 632.0 - 0.008,
            w: 0.04,
            h: 0.016,
        };
        let mut v = vec![];
        for (i, d) in ["Mo", "Di", "Mi", "Do", "Fr"].iter().enumerate() {
            v.push(b(d, 107.0 + 94.0 * i as f64, 45.0));
        }
        if axis {
            for h in 8..=17 {
                v.push(b(&format!("{h}.00"), 42.0, 65.0 + 55.7 * f64::from(h - 8)));
            }
        }
        let y = |hm: f64| 65.0 + 55.7 * (hm - 8.0);
        // Kasten: Tag, Anteil links/rechts, Beginn, Ende (Dezimalstunden), Texte
        let mut cell = |day: f64, l: f64, r: f64, s: (f64, &str), e: (f64, &str), t: [&str; 2]| {
            let x0 = 60.0 + 94.0 * day;
            let (left, right) = (x0 + 94.0 * l, x0 + 94.0 * r);
            v.push(b(s.1, left + 11.0, y(s.0) + 6.0));
            v.push(b(e.1, right - 11.0, y(e.0) - 6.0));
            v.push(b(t[0], (left + right) / 2.0, y(s.0) + 35.0));
            v.push(b(t[1], (left + right) / 2.0, y(s.0) + 48.0));
        };
        let (a, a2) = ((7.917, "7.55"), (9.417, "9.25"));
        let (c, c2) = ((9.75, "9.45"), (11.25, "11.15"));
        let (d, d2) = ((11.583, "11.35"), (13.083, "13.05"));
        cell(0.0, 0.0, 1.0, a, a2, ["10A GE", "gW A104"]);
        cell(0.0, 0.0, 1.0, c, c2, ["Q2. GE Z1", "C101"]);
        cell(0.0, 0.0, 0.5, d, d2, ["07C G", "uW A1"]);
        cell(0.0, 0.5, 1.0, d, d2, ["V", "gW"]);
        cell(
            0.0,
            0.0,
            1.0,
            (13.833, "13.50"),
            (15.333, "15.20"),
            ["10A GE", "uW A104"],
        );
        cell(1.0, 0.0, 1.0, a, a2, ["07C GE", "A109"]);
        cell(2.0, 0.0, 1.0, d, d2, ["Q1. D G2", "D301"]);
        cell(3.0, 0.0, 1.0, a, a2, ["EF. D G1", "D213"]);
        cell(4.0, 0.0, 1.0, a, a2, ["V-Ber", "uW"]);
        cell(4.0, 0.0, 0.5, d, d2, ["Q2. G", "uW C1"]);
        cell(4.0, 0.5, 1.0, d, d2, ["Q1. D", "gW D3"]);
        // Aufsicht zwischen zwei Kästen
        v.push(b("Hof B", 484.0, 152.0));
        v
    }

    #[test]
    fn untis_ausdruck() {
        for axis in [true, false] {
            let s = slots_from_screenshot(
                &ausdruck(axis),
                &BellSchedule::asgsg(),
                &["7c Geschichte".to_string()],
                date!(2026 - 11 - 02),
                false,
            )
            .unwrap();
            let line = |c: &SlotCandidate| {
                format!(
                    "{} {:02}:{:02}-{:02}:{:02} {:?} {} {}",
                    c.weekday.number_days_from_monday(),
                    c.start.hour(),
                    c.start.minute(),
                    c.end.hour(),
                    c.end.minute(),
                    c.pattern,
                    c.course_label,
                    c.location
                )
            };
            let got: Vec<String> = s
                .iter()
                .filter(|c| c.skip_reason.is_none())
                .map(line)
                .collect();
            assert_eq!(
                got,
                vec![
                    "0 07:55-09:25 Even 10a Geschichte A104",
                    "0 09:45-11:15 All Q2 Geschichte Z1 C101",
                    "0 11:35-13:05 Odd 7c Geschichte A109",
                    "0 13:50-15:20 Odd 10a Geschichte A104",
                    "1 07:55-09:25 All 7c Geschichte A109",
                    "2 11:35-13:05 All Q1 Deutsch G2 D301",
                    "3 07:55-09:25 All EF Deutsch G1 D213",
                    "4 11:35-13:05 Odd Q2 Geschichte Z1 C101",
                    "4 11:35-13:05 Even Q1 Deutsch G2 D301",
                ],
                "Achse: {axis}"
            );
            assert_eq!(
                s.iter().filter(|c| c.skip_reason.is_some()).count(),
                2,
                "V und V-Ber"
            );
            assert_eq!(s[0].periods, vec![1, 2]);
        }
    }

    #[test]
    fn verwechslungen_der_texterkennung() {
        assert_eq!(repair_class("IOD").as_deref(), Some("10D"));
        assert_eq!(repair_class("098").as_deref(), Some("9B"));
        assert_eq!(repair_class("02.").as_deref(), Some("Q2"));
        assert_eq!(repair_class("104"), None, "Raum, keine Klasse");
        assert_eq!(repair_class("V"), None);
        assert_eq!(split_course("GEZ2"), Some(("GE", "Z2")));
        assert_eq!(split_course("B104"), None);
        assert_eq!(repair_digits("Gl").as_deref(), Some("G1"));
        assert_eq!(repair_digits("CIOI").as_deref(), Some("C101"));
        assert_eq!(repair_digits("B104"), None);
        assert_eq!(repair_digits("BIO"), None);
        for t in ["7.55", "7.ss", "S.4S", "fl.fS", "13.32"] {
            assert!(looks_like_time(t), "{t}");
        }
        for t in ["Q2.", "EF.", "V-Ber", "B104", "02."] {
            assert!(!looks_like_time(t), "{t}");
        }
    }

    /// Einzelne Ecken falsch oder nicht gelesen: Zeiten aus den übrigen Tagen ergänzen
    #[test]
    fn untis_ausdruck_mit_lesefehlern() {
        let mut v = ausdruck(true);
        let mut hits = 0;
        for b in v.iter_mut() {
            // Mi: Beginn falsch gelesen (die Lage verrät ihn); Do: Ende fehlt ganz
            if b.text == "11.35" && b.x > 0.45 && b.x < 0.6 {
                b.text = "11.95".into();
                hits += 1;
            }
            if b.text == "9.25" && b.x > 0.7 && b.x < 0.8 {
                b.text = "~".into();
                hits += 1;
            }
        }
        assert_eq!(hits, 2);
        let s = slots_from_screenshot(
            &v,
            &BellSchedule::asgsg(),
            &[],
            date!(2026 - 11 - 02),
            false,
        )
        .unwrap();
        let get = |l: &str| s.iter().find(|c| c.course_label == l).unwrap();
        let q1 = s
            .iter()
            .find(|c| c.weekday == time::Weekday::Wednesday)
            .unwrap();
        assert_eq!((q1.start, q1.end), (time!(11:35), time!(13:05)));
        let ef = get("EF Deutsch G1");
        assert_eq!((ef.start, ef.end), (time!(7:55), time!(9:25)));
        assert!(!ef.notes.is_empty());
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
