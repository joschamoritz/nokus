//! Thema der Stunde aus Obsidian, nur lesend (v0.1 Umfang, Soll): Aus dem Frontmatter der
//! Stundenentwürfe (`kurs`, `datum`, `datum_<Klasse>`, `typ`, `status`) kommen Lerngruppe und Tag,
//! das Thema wie im Wochen-Dashboard aus „Thema der Stunde“ bzw. der H1 (seit 08.12.2026), zuletzt
//! aus dem Dateinamen. NoKuS schreibt nie in den Vault.

use std::collections::HashMap;

use rusqlite::params;
use serde::Serialize;
use time::macros::format_description;
use time::Date;
use uuid::Uuid;

use crate::setup::{d, pu, record};
use crate::store::Store;
use crate::CoreError;

/// Ein Stundenentwurf, wie NoKuS ihn braucht.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanNote {
    pub path: String,
    pub topic: String,
    /// Lerngruppe (Name wie in Obsidian, z. B. „9b Deutsch“) und Datum
    pub dates: Vec<(String, Date)>,
}

/// Logseq-Eigenschaften am Anfang einer Seite (`kurs:: 9b Deutsch`, `datum:: [[2027-02-03]]`).
fn logseq_properties(text: &str) -> Option<HashMap<String, Vec<String>>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for line in text.lines() {
        let line = line.trim_start_matches(['-', ' ']).trim();
        let Some((k, v)) = line.split_once("::") else {
            break;
        };
        let clean = |s: &str| {
            s.trim()
                .trim_start_matches("[[")
                .trim_end_matches("]]")
                .trim()
                .to_string()
        };
        let values: Vec<String> = v.split(',').map(clean).filter(|s| !s.is_empty()).collect();
        out.insert(k.trim().to_lowercase(), values);
    }
    (!out.is_empty()).then_some(out)
}

/// Frontmatter (Text zwischen den ersten beiden `---`) als einfache Schlüssel/Wert-Liste;
/// alternativ Logseq-Eigenschaften (`schlüssel:: wert`) am Seitenanfang.
fn frontmatter(text: &str) -> Option<HashMap<String, Vec<String>>> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return logseq_properties(text);
    }
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let mut last: Option<String> = None;
    for line in lines {
        if line.trim() == "---" {
            return Some(out);
        }
        let unquote = |s: &str| {
            s.trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string()
        };
        if let Some(item) = line.trim_start().strip_prefix("- ") {
            if let Some(k) = &last {
                out.entry(k.clone()).or_default().push(unquote(item));
            }
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if k.starts_with(' ') {
            continue;
        }
        let k = k.trim().to_string();
        let v = v.trim();
        let values = if let Some(list) = v.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            list.split(',')
                .map(unquote)
                .filter(|s| !s.is_empty())
                .collect()
        } else if v.is_empty() {
            vec![]
        } else {
            vec![unquote(v)]
        };
        out.insert(k.clone(), values);
        last = Some(k);
    }
    None
}

fn date(s: &str) -> Option<Date> {
    Date::parse(s.trim(), format_description!("[year]-[month]-[day]")).ok()
}

/// Markdown-Auszeichnung aus einer Zeile entfernen (wie `j()` im Wochen-Dashboard):
/// Wikilinks → Anzeigename, Inline-Felder, Durchgestrichenes, Fett/Kursiv/Code, Leerraum.
fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("[[") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let Some(j) = after.find("]]") else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let link = &after[..j];
        match link.split_once('|') {
            Some((_, shown)) => out.push_str(shown),
            None => {
                let base = link.rsplit('/').next().unwrap_or(link);
                out.push_str(
                    base.strip_suffix(".md")
                        .or(base.strip_suffix(".pdf"))
                        .unwrap_or(base),
                );
            }
        }
        rest = &after[j + 2..];
    }
    out.push_str(rest);
    // (prio:: …) und (frist:: …)
    for key in ["(prio::", "(frist::"] {
        while let Some(i) = out.find(key) {
            let end = out[i..].find(')').map(|e| i + e + 1).unwrap_or(out.len());
            out.replace_range(i..end, "");
        }
    }
    // ~~durchgestrichen~~
    while let Some(i) = out.find("~~") {
        let Some(e) = out[i + 2..].find("~~") else {
            break;
        };
        out.replace_range(i..i + 2 + e + 2, "");
    }
    let out = out.replace(['*', '`'], "").replace("__", "");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out.trim_matches([' ', '–', '-', '·']).to_string()
}

/// „Thema“ als eigenes Wort (nicht „Themen“, „Unterthema“).
fn has_word(s: &str, word: &str) -> bool {
    s.match_indices(word).any(|(i, _)| {
        let before = s[..i].chars().next_back();
        let after = s[i + word.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// „Thema: …“ oder „Thema (der Stunde): …“ in einer Zeile → Text danach.
fn thema_colon(d: &str) -> Option<&str> {
    for (i, _) in d.match_indices("Thema") {
        if d[..i]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace())
        {
            continue;
        }
        let mut rest = &d[i + "Thema".len()..];
        let trimmed = rest.trim_start();
        if let Some(inner) = trimmed.strip_prefix('(') {
            match inner.find(')') {
                Some(e) => rest = &inner[e + 1..],
                None => continue,
            }
        }
        let Some(after) = rest.strip_prefix(':') else {
            continue;
        };
        return Some(after.trim());
    }
    None
}

/// Thema aus dem Text des Entwurfs, Regel wie im Wochen-Dashboard (Spezifikation, „Thema“):
/// Abschnitt mit „Thema“ in der Überschrift (nicht Sequenz/Reihe) → Tabellenzeile „Thema | …“
/// oder Zeile „Thema: …“; unter „Thema der Stunde“ sonst der erste Absatz; zuletzt die H1
/// (ohne Präfix bis zum ersten „: “). Leer, wenn nichts davon passt.
pub fn topic_from_body(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    // Frontmatter überspringen (YAML-Kommentare mit # sind keine Überschriften)
    if lines.first().is_some_and(|l| l.trim() == "---") {
        if let Some(end) = lines.iter().skip(1).position(|l| l.trim() == "---") {
            lines.drain(..end + 2);
        }
    }
    let heading = |l: &str| -> Option<(usize, String)> {
        let level = l.chars().take_while(|&c| c == '#').count();
        (level > 0).then(|| (level, l[level..].trim().to_string()))
    };
    for (t, line) in lines.iter().enumerate() {
        let Some((level, title)) = heading(line) else {
            continue;
        };
        if !has_word(&title, "Thema") || title.contains("Sequenz") || title.contains("Reihe") {
            continue;
        }
        let of_lesson = title.contains("Thema der Stunde");
        let mut paragraph = String::new();
        for o in &lines[t + 1..] {
            let h =
                heading(o).filter(|_| o.trim_start_matches('#').starts_with(char::is_whitespace));
            if let Some((l, _)) = &h {
                if *l <= level {
                    break;
                }
            }
            if o.starts_with('|') {
                let cells: Vec<String> = o
                    .trim()
                    .trim_matches('|')
                    .split('|')
                    .map(|c| clean(c.trim()))
                    .collect();
                let thema_cell = cells[0]
                    .strip_prefix("Thema")
                    .is_some_and(|r| !r.chars().next().is_some_and(char::is_alphanumeric));
                if cells.len() > 1 && thema_cell && !cells[1].is_empty() {
                    return cells[1].clone();
                }
                continue;
            }
            if o.trim().is_empty() || o.starts_with('>') || o.trim() == "---" || h.is_some() {
                continue;
            }
            let d = clean(o);
            if let Some(rest) = thema_colon(&d) {
                if rest
                    .chars()
                    .any(|c| !matches!(c, '…' | '.' | '*') && !c.is_whitespace())
                {
                    return rest.to_string();
                }
                // Platzhalter „Thema: …“ ist auch kein Absatz (das Dashboard nähme ihn)
                continue;
            }
            if of_lesson
                && paragraph.is_empty()
                && !d.starts_with("Gegenstand")
                && !d.contains("getrennt ausweisen")
                && !d.contains("nicht das Gegenstandsetikett")
            {
                paragraph = d;
            }
        }
        if !paragraph.is_empty() {
            return paragraph;
        }
    }
    for l in &lines {
        if let Some(h1) = l.strip_prefix("# ") {
            let n = clean(h1);
            return match n.find(": ") {
                Some(i) => n[i + 1..].trim_start().to_string(),
                None => n,
            };
        }
    }
    String::new()
}

/// Liest einen Stundenentwurf. `None`, wenn es keiner ist, er ersetzt wurde oder kein Datum hat.
pub fn parse_note(path: &str, text: &str) -> Option<PlanNote> {
    let fm = frontmatter(text)?;
    let first = |k: &str| fm.get(k).and_then(|v| v.first()).map(String::as_str);
    if first("typ") != Some("Stundenentwurf") {
        return None;
    }
    if matches!(first("status"), Some("ersetzt") | Some("verworfen")) {
        return None;
    }
    let courses = fm.get("kurs").cloned().unwrap_or_default();
    let main_date = first("datum").and_then(date);
    let mut dates = Vec::new();
    for c in &courses {
        // datum_8e gilt für „8e Geschichte“, sonst datum
        let class = c.split_whitespace().next().unwrap_or("").to_lowercase();
        let own = first(&format!("datum_{class}")).and_then(date);
        if let Some(day) = own.or(main_date) {
            dates.push((c.clone(), day));
        }
    }
    if dates.is_empty() {
        return None;
    }
    // Thema: Feld „thema“, sonst wie im Wochen-Dashboard aus dem Entwurf („Thema der Stunde“, H1),
    // zuletzt der Dateiname ohne Kurs und ohne „Stundenentwurf“
    let from_body = topic_from_body(text);
    let topic = first("thema")
        .map(str::to_string)
        .or((!from_body.is_empty()).then_some(from_body))
        .unwrap_or_else(|| {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            let mut stem = name.strip_suffix(".md").unwrap_or(name).to_string();
            for c in &courses {
                if let Some(rest) = stem.strip_prefix(&format!("{c} - ")) {
                    stem = rest.to_string();
                }
            }
            stem.replace(" Stundenentwurf", "")
                .trim_end_matches("Stundenentwurf")
                .trim()
                .trim_end_matches('-')
                .trim()
                .to_string()
        });
    Some(PlanNote {
        path: path.to_string(),
        topic,
        dates,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TopicSummary {
    /// Stunden, deren Thema gesetzt oder aktualisiert wurde
    pub set: u32,
    /// Namen aus Obsidian ohne passende Lerngruppe
    pub unknown_courses: Vec<String>,
    /// (Lerngruppe, Datum) ohne Stunde an diesem Tag
    pub without_lesson: Vec<(String, Date)>,
}

impl Store {
    /// Name der Lerngruppe in Obsidian, falls er vom Namen in NoKuS abweicht (z. B. „Q1 Deutsch GK“).
    pub fn set_obsidian_name(&mut self, course: Uuid, name: &str) -> Result<(), CoreError> {
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "UPDATE course SET obsidian_name = ?2 WHERE id = ?1",
            params![course.to_string(), name.trim()],
        )?;
        record(
            &tx,
            &device,
            "course_obsidian_name",
            &course,
            Some(&name.trim()),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn obsidian_name(&self, course: Uuid) -> Result<String, CoreError> {
        Ok(self.conn().query_row(
            "SELECT obsidian_name FROM course WHERE id = ?1",
            [course.to_string()],
            |r| r.get(0),
        )?)
    }

    /// Übernimmt die Themen der Stundenentwürfe in die Stunden. Von Hand gesetzte Themen bleiben;
    /// nur Themen, die schon aus Obsidian stammen, werden aktualisiert.
    pub fn apply_plan_topics(
        &mut self,
        school_year: Uuid,
        notes: &[PlanNote],
    ) -> Result<TopicSummary, CoreError> {
        let mut names: HashMap<String, Uuid> = HashMap::new();
        {
            let mut st = self
                .conn()
                .prepare("SELECT id, label, obsidian_name FROM course WHERE school_year = ?1")?;
            let rows = st.query_map([school_year.to_string()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (id, label, alias) = row?;
                let id = pu(&id)?;
                names.insert(label.to_lowercase(), id);
                if !alias.is_empty() {
                    names.insert(alias.to_lowercase(), id);
                }
            }
        }
        let mut summary = TopicSummary::default();
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        for n in notes {
            for (course_name, day) in &n.dates {
                let Some(course) = names.get(&course_name.to_lowercase()) else {
                    if !summary.unknown_courses.contains(course_name) {
                        summary.unknown_courses.push(course_name.clone());
                    }
                    continue;
                };
                let lesson: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT id, topic, topic_source FROM lesson WHERE course = ?1 AND date = ?2
                         ORDER BY start LIMIT 1",
                        params![course.to_string(), d(day)],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .ok();
                let Some((id, topic, source)) = lesson else {
                    summary.without_lesson.push((course_name.clone(), *day));
                    continue;
                };
                let from_obsidian = source.starts_with("obsidian:");
                if (!topic.is_empty() && !from_obsidian) || topic == n.topic {
                    continue;
                }
                tx.execute(
                    "UPDATE lesson SET topic = ?2, topic_source = ?3 WHERE id = ?1",
                    params![id, n.topic, format!("obsidian:{}", n.path)],
                )?;
                record(&tx, &device, "lesson_topic", &pu(&id)?, Some(&n.topic))?;
                summary.set += 1;
            }
        }
        tx.commit()?;
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::WeekPattern;
    use crate::schedule::Slot;
    use time::macros::{date, time};
    use time::Weekday;

    const DS1: &str = "---\nklasse: 10c\nfach: Deutsch\ndatum: 2026-11-03\nblock: 3./4. (9:45–11:15)\ntyp: Stundenentwurf\nkurs: 10c Deutsch\n---\n# D10.3 – Stundenentwurf DS 1\n## Übersicht\n| UV | Thema |\n|---|---|\n| D10.3 | Kurzprosa |\n## Thema der Stunde\n| | |\n|---|---|\n| **Thema** | **Was ist rätselhaft?** |\n## Verlaufsplan\nText\n";
    // ohne H1 → Dateiname
    const DS8: &str = "---\nuv: G8.1\ndatum: 2026-11-26\ndatum_8e: 2026-11-30\ntyp: Stundenentwurf\nkurs: [8a Geschichte, 8e Geschichte]\nmaterial: \"[[Pfad/G8.1 DS8 - Kreuzzüge im Urteil]]\"\n---\nText\n";

    #[test]
    fn thema_wie_im_dashboard() {
        // Zeile „Thema: …“ mit Auszeichnung und Wikilink
        assert_eq!(
            topic_from_body("## Gegenstand und Thema\nGegenstand: Kleist\n**Thema:** Wer hat das Wort in [[Pfad/Der zerbrochne Krug|Kleists Krug]]?\n"),
            "Wer hat das Wort in Kleists Krug?"
        );
        // Platzhalter zählt nicht; unter „Thema der Stunde“ dann der erste Absatz
        assert_eq!(
            topic_from_body("## Thema der Stunde\n> Hinweis\nThema: …\nWarum steht nirgends ‚Mord'?\n## Lernziel\nx\n"),
            "Warum steht nirgends ‚Mord'?"
        );
        // Sequenz-Überschrift wird übergangen, dann H1 ohne Präfix
        assert_eq!(
            topic_from_body("---\n# kein Titel: im YAML\n---\n# G6.1 DS 3: Vom Lager zum Dorf\n## Thema der Sequenz\nThema: falsch\n"),
            "Vom Lager zum Dorf"
        );
        assert_eq!(topic_from_body("nur Text\n"), "");
    }

    #[test]
    fn stundenentwuerfe_lesen() {
        let a = parse_note("10c Deutsch/10c Deutsch - D10.3 DS1 Stundenentwurf.md", DS1).unwrap();
        assert_eq!(a.topic, "Was ist rätselhaft?");
        assert_eq!(a.dates, vec![("10c Deutsch".into(), date!(2026 - 11 - 03))]);
        let b = parse_note("8 Geschichte/G8.1 DS8 - Kreuzzüge im Urteil.md", DS8).unwrap();
        assert_eq!(b.topic, "G8.1 DS8 - Kreuzzüge im Urteil");
        assert_eq!(
            b.dates,
            vec![
                ("8a Geschichte".into(), date!(2026 - 11 - 26)),
                ("8e Geschichte".into(), date!(2026 - 11 - 30)),
            ]
        );
        // Block-Liste, Thema-Feld, ersetzt, keine Stunde
        let c = parse_note(
            "x.md",
            "---\ntyp: Stundenentwurf\nthema: Rosenmontag fällt aus\nkurs:\n  - 9b Deutsch\ndatum: 2027-02-05\n---\n",
        )
        .unwrap();
        assert_eq!(
            (c.topic.as_str(), c.dates.len()),
            ("Rosenmontag fällt aus", 1)
        );
        assert!(parse_note(
            "y.md",
            "---\ntyp: Stundenentwurf\nstatus: ersetzt\nkurs: 9b Deutsch\ndatum: 2026-11-03\n---\n"
        )
        .is_none());
        assert!(parse_note("z.md", "---\ntyp: Reihenplanung\nkurs: 9b Deutsch\n---\n").is_none());
        assert!(parse_note("w.md", "# kein Frontmatter\n").is_none());
        // Logseq: Eigenschaften mit „::“ am Seitenanfang
        let l = parse_note(
            "pages/9b Erörterung.md",
            "typ:: Stundenentwurf\nkurs:: 9b Deutsch\ndatum:: [[2027-02-03]]\n\n- Inhalt\n",
        )
        .unwrap();
        assert_eq!(l.dates, vec![("9b Deutsch".into(), date!(2027 - 02 - 03))]);
        assert_eq!(l.topic, "9b Erörterung");
    }

    #[test]
    fn themen_den_stunden_zuordnen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[3; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let c = s.create_course(y.id, "10c Deutsch", "", "", "").unwrap();
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        let slot = |course: Uuid, wd: Weekday| Slot {
            id: Uuid::now_v7(),
            course_id: course,
            weekday: wd,
            start: time!(9:45),
            end: time!(11:15),
            periods: vec![3, 4],
            pattern: WeekPattern::All,
            room: "B047".into(),
        };
        s.save_timetable(
            y.id,
            date!(2026 - 11 - 02),
            &[slot(c.id, Weekday::Tuesday), slot(q.id, Weekday::Wednesday)],
            "t",
        )
        .unwrap();
        s.apply_schedule(&y, date!(2026 - 11 - 02)).unwrap();

        let ds1 = parse_note("10c Deutsch - D10.3 DS1 Stundenentwurf.md", DS1).unwrap();
        let q1 = parse_note(
            "Q1 Deutsch GK - DQ1.GK.2 DS3 Stundenentwurf.md",
            "---\ntyp: Stundenentwurf\nkurs: Q1 Deutsch GK\ndatum: 2026-11-04\n---\n",
        )
        .unwrap();
        let none = parse_note(
            "a.md",
            "---\ntyp: Stundenentwurf\nkurs: 10c Deutsch\ndatum: 2026-11-04\n---\n",
        )
        .unwrap();
        let r = s
            .apply_plan_topics(y.id, &[ds1.clone(), q1.clone(), none])
            .unwrap();
        assert_eq!(r.set, 1);
        assert_eq!(r.unknown_courses, vec!["Q1 Deutsch GK".to_string()]);
        assert_eq!(r.without_lesson.len(), 1);
        assert_eq!(
            s.lessons_on(date!(2026 - 11 - 03)).unwrap()[0].topic,
            "Was ist rätselhaft?"
        );

        // Obsidian-Name der Q1 hinterlegen → Thema wird zugeordnet
        s.set_obsidian_name(q.id, "Q1 Deutsch GK").unwrap();
        assert_eq!(s.obsidian_name(q.id).unwrap(), "Q1 Deutsch GK");
        let r = s.apply_plan_topics(y.id, &[ds1, q1]).unwrap();
        assert_eq!(r.set, 1); // DS1 unverändert, Q1 neu
        assert_eq!(
            s.lessons_on(date!(2026 - 11 - 04)).unwrap()[0].topic,
            "DQ1.GK.2 DS3"
        );
    }
}

#[cfg(test)]
mod real {
    /// Lokal, nur lesend: `NOKUS_VAULT=pfad cargo test -- --ignored echte_entwuerfe --nocapture`
    #[test]
    #[ignore]
    fn echte_entwuerfe() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "md") {
                    out.push(p);
                }
            }
        }
        let root = std::path::PathBuf::from(std::env::var("NOKUS_VAULT").unwrap());
        let mut files = Vec::new();
        walk(&root, &mut files);
        let mut n = 0;
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            if let Some(p) = super::parse_note(&f.to_string_lossy(), &text) {
                n += 1;
                println!("{:?} → {}", p.dates, p.topic);
            }
        }
        println!("{n} Stundenentwürfe");
    }
}
