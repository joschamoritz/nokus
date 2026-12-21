//! Schuljahr als Dateien („Datei vor App“, Entscheidung 07.12.2026).
//!
//! Eine ZIP-Datei mit AES-256 und dem Passwort der Lehrkraft, lesbar mit jedem Packprogramm
//! (7-Zip, WinRAR, macOS-Archivprogramm mit AES-Unterstützung) – ohne NoKuS:
//! - `LIESMICH.md` und `Datenformat.md`
//! - je Lerngruppe `Kursbuch.md`, `Notenbuch 1./2. Halbjahr.csv`, `Fehlzeiten.csv`, `Eindrücke.csv`
//! - `Rohdaten/` mit allen Tabellen mit Unterrichtsdaten als CSV (vollständig, wie in der Datenbank)
//!
//! CSV wie am PC: Semikolon, Zeilenende CRLF, UTF-8 mit BOM (damit Excel Umlaute erkennt).
//! Abgleichsdaten (Kopplungsschlüssel, Protokoll) kommen nicht hinein.

use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::types::ValueRef;
use time::Date;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

use crate::grades::ScoreStatus;
use crate::{CoreError, Store};

/// Mindestlänge des Exportpassworts. Höher als bei der Sicherung: WinZip-AES leitet den
/// Schlüssel mit nur 1000 Runden PBKDF2-HMAC-SHA1 ab (vom ZIP-Format festgelegt, nicht
/// einstellbar), und ein kurzes Passwort ließe sich an einer kopierten Datei durchprobieren
/// (Sicherheitsprüfung 14.12.2026, X-1fee3964a9). Die Sicherung nutzt SQLCipher mit weit
/// teurerer Ableitung; seit dem Gerätetest 14.12.2026 gilt dort dieselbe Mindestregel
/// (`backup::MIN_PASSWORD_LEN`), weil „12345678“ auch eine teure Ableitung nicht schützt.
pub const MIN_EXPORT_PASSWORD_LEN: usize = 12;
/// So viele verschiedene Zeichen braucht das Exportpasswort mindestens („aaaaaaaaaaaa“ und
/// „121212121212“ reichen nicht).
pub const MIN_EXPORT_PASSWORD_DISTINCT: usize = 6;

pub(crate) fn check_export_password(password: &str) -> Result<(), CoreError> {
    let chars: Vec<char> = password.chars().collect();
    let distinct: std::collections::HashSet<char> = chars.iter().copied().collect();
    if chars.len() < MIN_EXPORT_PASSWORD_LEN || distinct.len() < MIN_EXPORT_PASSWORD_DISTINCT {
        return Err(CoreError::Data(format!(
            "Das Exportpasswort braucht mindestens {MIN_EXPORT_PASSWORD_LEN} Zeichen und darf \
             sich nicht nur wiederholen. Gut geht ein Satz aus vier, fünf Wörtern."
        )));
    }
    Ok(())
}

const DATENFORMAT: &str = include_str!("../../Datenformat.md");

/// Tabellen ohne Unterrichtsdaten: Abgleich, Kopplungsschlüssel, Änderungsprotokoll.
const SKIP_TABLES: &[&str] = &[
    "ops",
    "tombstone",
    "meta",
    "sync_dismissed",
    "sync_peer",
    "sync_counter",
    "sync_conflict",
    "sync_pairing",
    "sync_pairing_pending",
    "trash",
];

/// Spalten nur für den Abgleich, ohne Bedeutung für den Inhalt.
const SKIP_COLUMNS: &[&str] = &["hlc", "origin", "lseq"];

/// Was im Paket steckt (für die Meldung nach dem Export).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSummary {
    pub courses: u32,
    pub files: u32,
}

fn data(e: impl std::fmt::Display) -> CoreError {
    CoreError::Data(e.to_string())
}

/// Dateiname ohne Zeichen, die Windows oder ZIP stören („2026/27“ → „2026-27“).
fn safe_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let t = cleaned.trim().trim_end_matches('.').to_string();
    if t.is_empty() {
        "Lerngruppe".into()
    } else {
        t
    }
}

/// „2026-09-02“ → „02.09.2026“; anderes bleibt, wie es ist.
fn date_de(iso: &str) -> String {
    let p: Vec<&str> = iso.split('-').collect();
    if p.len() == 3 && p[0].len() == 4 {
        format!("{}.{}.{}", p[2], p[1], p[0])
    } else {
        iso.to_string()
    }
}

/// „[3,4]“ → „3./4.“
fn periods_de(json: &str) -> String {
    serde_json::from_str::<Vec<u8>>(json)
        .map(|v| {
            v.iter()
                .map(|p| format!("{p}."))
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_else(|_| json.to_string())
}

fn status_de(s: &str) -> &str {
    match s {
        // wie in der Oberfläche: der Normalfall bleibt leer
        "planned" => "",
        "held" => "gehalten",
        "cancelled" => "entfällt",
        "moved" => "verlegt",
        "special" => "Sonderform",
        other => other,
    }
}

/// Ein CSV-Feld (Semikolon als Trenner, RFC 4180). Gleiche Regeln am PC (`app.js`, `esc`) und
/// am iPad (`Export.csv`):
/// - Excel liest „+“, „-“, „=“, „@“ am Anfang als Formel (Eindrücke „+“, „--“): ein Apostroph
///   davor hält die Zelle als Text (C-Punkt, zweite Runde) – auch wenn Leerraum davor steht.
/// - Dasselbe nach jedem Komma: Ein Programm, das Komma statt Semikolon als Trenner nimmt,
///   machte aus dem Teil nach dem Komma eine eigene Zelle (Sicherheitsprüfung 14.12.2026,
///   F-7dbd9cc723, X-1df8269cbb).
/// - Ebenso nach jedem Zeilenumbruch (`\n`, `\r`): Im Komma-Modus beginnt dort ein neuer
///   Datensatz (zweite Prüfung 14.12.2026).
/// - Übersprungen werden davor Leerraum, Steuer- und Formatzeichen (`csv_blank`, dieselbe feste
///   Liste in allen drei Fassungen) und Anführungszeichen (`a,"=2+3,b`).
/// - Ebenso nach jedem Tabulator: Ein Programm mit Tab als Trenner (LibreOffice-Import,
///   Einfügen in eine Tabelle) machte daraus eine eigene Zelle (Property-Test 19.12.2026).
/// - In Anführungszeichen, sobald Semikolon, Komma, Anführungszeichen, Tabulator oder
///   Zeilenumbruch vorkommt.
pub(crate) fn csv_field(v: &str) -> String {
    const FORMULA: [char; 4] = ['=', '+', '-', '@'];
    let skip = |c: char| c == '"' || csv_blank(c);
    let mut out = String::with_capacity(v.len() + 2);
    if v.trim_start_matches(skip).starts_with(FORMULA) || v.starts_with(['\t', '\r']) {
        out.push('\'');
    }
    // nach Komma, Tabulator oder Zeilenumbruch: Apostroph vor das erste Zeichen, das nicht
    // übersprungen wird, wenn es ein Formelzeichen ist
    let mut pending = false;
    for c in v.chars() {
        if pending {
            if FORMULA.contains(&c) {
                out.push('\'');
                pending = false;
            } else if !skip(c) {
                pending = false;
            }
        }
        out.push(c);
        if matches!(c, ',' | '\t' | '\n' | '\r') {
            pending = true;
        }
    }
    if out.contains([';', ',', '"', '\t', '\n', '\r']) {
        format!("\"{}\"", out.replace('"', "\"\""))
    } else {
        out
    }
}

/// Leerraum (Unicode White_Space), Steuerzeichen (Cc) und Formatzeichen (Cf, u. a. U+FEFF,
/// U+200B–U+200F) als feste Liste (Unicode 16). Dieselben Bereiche stehen in `app.js`
/// (`CSV_BLANK`) und `Export.swift` (`csvBlank`), damit alle drei Fassungen gleich entscheiden,
/// unabhängig von der Unicode-Version der Laufzeit.
pub(crate) fn csv_blank(c: char) -> bool {
    const RANGES: [(u32, u32); 25] = [
        (0x0000, 0x0020),
        (0x007F, 0x00A0),
        (0x00AD, 0x00AD),
        (0x0600, 0x0605),
        (0x061C, 0x061C),
        (0x06DD, 0x06DD),
        (0x070F, 0x070F),
        (0x0890, 0x0891),
        (0x08E2, 0x08E2),
        (0x1680, 0x1680),
        (0x180E, 0x180E),
        (0x2000, 0x200F),
        (0x2028, 0x202F),
        (0x205F, 0x2064),
        (0x2066, 0x206F),
        (0x3000, 0x3000),
        (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0001, 0xE0001),
        (0xE0020, 0xE007F),
    ];
    let c = c as u32;
    RANGES.iter().any(|&(a, b)| (a..=b).contains(&c))
}

fn csv(rows: &[Vec<String>]) -> Vec<u8> {
    let esc = |v: &String| csv_field(v);
    let mut out = String::from("\u{feff}");
    for r in rows {
        out.push_str(&r.iter().map(esc).collect::<Vec<_>>().join(";"));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\n', '\r'], " ")
}

/// Zeilen eines Notenbuchs für den Export: innen der Fehler dieses Notenbuchs (wird im Paket
/// benannt), außen ein Fehler, der den ganzen Export abbricht.
type BookRows = Result<Option<Vec<Vec<String>>>, CoreError>;

fn readme(today: Date, courses: &[(String, String)]) -> String {
    let mut s = format!(
        "# NoKuS – Export vom {}\n\n\
         Dieses Paket enthält die Daten aus NoKuS als offene Dateien. Es lässt sich ohne NoKuS lesen: \
         CSV mit jeder Tabellenkalkulation (Trennzeichen Semikolon), Markdown mit jedem Texteditor oder Obsidian.\n\n\
         **Datenschutz:** Die Dateien enthalten Schülerdaten. Entpackt nur auf einem verschlüsselten Datenträger \
         ablegen und nach Ablauf der Löschfrist löschen (§ 9 Abs. 2 VO-DV I) – NoKuS kann Kopien außerhalb der App \
         nicht löschen.\n\n\
         ## Inhalt\n\n\
         - je Lerngruppe ein Ordner mit `Kursbuch.md` (Stunden und Themen, ohne Namen), \
         `Notenbuch 1. Halbjahr.csv` / `Notenbuch 2. Halbjahr.csv`, `Fehlzeiten.csv`, `Eindrücke.csv`\n\
         - `Rohdaten/`: alle Tabellen mit Unterrichtsdaten vollständig als CSV, wie sie in der Datenbank stehen\n\
         - `Datenformat.md`: Bedeutung aller Tabellen, Spalten und Kürzel\n\n\
         ## Lerngruppen\n\n",
        date_de(&today.to_string())
    );
    for (year, label) in courses {
        s.push_str(&format!("- {label} ({year})\n"));
    }
    s
}

impl Store {
    /// Schreibt alle Daten als ZIP mit AES-256 (`password`) nach `path`.
    pub fn export_archive(
        &mut self,
        path: &Path,
        password: &str,
        today: Date,
    ) -> Result<ArchiveSummary, CoreError> {
        self.refuse_in_demo("das Exportieren")?;
        check_export_password(password)?;

        let courses: Vec<(Uuid, String, String)> = {
            let mut stmt = self.conn().prepare(
                "SELECT c.id, c.label, y.label FROM course c JOIN school_year y ON y.id = c.school_year
                 ORDER BY y.start, c.label",
            )?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))?;
            let mut v = Vec::new();
            for r in rows {
                let (id, label, year) = r?;
                v.push((Uuid::parse_str(&id).map_err(data)?, label, year));
            }
            v
        };

        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let overview: Vec<(String, String)> = courses
            .iter()
            .map(|(_, l, y)| (y.clone(), l.clone()))
            .collect();
        files.push(("LIESMICH.md".into(), readme(today, &overview).into_bytes()));
        files.push(("Datenformat.md".into(), DATENFORMAT.as_bytes().to_vec()));

        // Notenbücher, die sich nicht lesen ließen: nicht still weglassen, sondern benennen
        let mut problems: Vec<String> = Vec::new();
        for (id, label, year) in &courses {
            let dir = format!("{} {}", safe_name(year), safe_name(label));
            files.push((
                format!("{dir}/Kursbuch.md"),
                self.course_book_md(*id, label, year)?.into_bytes(),
            ));
            for half in [1u8, 2] {
                match self.grade_book_rows(*id, half, today)? {
                    Ok(Some(rows)) => {
                        files.push((format!("{dir}/Notenbuch {half}. Halbjahr.csv"), csv(&rows)))
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let text = format!(
                            "Notenbuch {half}. Halbjahr von {year} {label} ließ sich nicht aufbereiten: {e}\n\
                             Die Einträge stehen vollständig unter Rohdaten/ (score, set_grade, grade_node)."
                        );
                        files.push((
                            format!("{dir}/Notenbuch {half}. Halbjahr – nicht exportiert.txt"),
                            text.clone().into_bytes(),
                        ));
                        problems.push(text);
                    }
                }
            }
            files.push((
                format!("{dir}/Fehlzeiten.csv"),
                csv(&self.absence_rows(*id)?),
            ));
            files.push((
                format!("{dir}/Eindrücke.csv"),
                csv(&self.impression_rows(*id)?),
            ));
        }

        for t in self.content_tables()? {
            files.push((format!("Rohdaten/{t}.csv"), csv(&self.table_rows(&t)?)));
        }

        if !problems.is_empty() {
            let mut s = String::from_utf8(std::mem::take(&mut files[0].1)).unwrap_or_default();
            let head = format!(
                "\n## Achtung: nicht vollständig aufbereitet\n\n{}\n",
                problems
                    .iter()
                    .map(|p| format!("- {}", p.replace('\n', " ")))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            // gleich unter die Überschrift
            let at = s.find("\n\n").map(|i| i + 2).unwrap_or(0);
            s.insert_str(at, &head);
            files[0].1 = s.into_bytes();
        }
        write_zip(path, password, &files)?;
        Ok(ArchiveSummary {
            courses: courses.len() as u32,
            files: files.len() as u32,
        })
    }

    fn content_tables(&self) -> Result<Vec<String>, CoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(names
            .into_iter()
            .filter(|n| !SKIP_TABLES.contains(&n.as_str()))
            .collect())
    }

    fn table_rows(&self, table: &str) -> Result<Vec<Vec<String>>, CoreError> {
        let mut stmt = self.conn().prepare(&format!("SELECT * FROM \"{table}\""))?;
        let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let keep: Vec<usize> = (0..names.len())
            .filter(|&i| !SKIP_COLUMNS.contains(&names[i].as_str()))
            .collect();
        let mut out = vec![keep.iter().map(|&i| names[i].clone()).collect::<Vec<_>>()];
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let mut line = Vec::with_capacity(keep.len());
            for &i in &keep {
                line.push(match r.get_ref(i)? {
                    ValueRef::Null => String::new(),
                    ValueRef::Integer(n) => n.to_string(),
                    ValueRef::Real(f) => f.to_string(),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                    ValueRef::Blob(_) => "(binär)".into(),
                });
            }
            out.push(line);
        }
        Ok(out)
    }

    fn course_book_md(&self, course: Uuid, label: &str, year: &str) -> Result<String, CoreError> {
        let mut s = format!(
            "# Kursbuch {label} ({year})\n\n| Datum | Stunde | Zeit | Status | Thema |\n|---|---|---|---|---|\n"
        );
        let mut stmt = self.conn().prepare(
            "SELECT date, periods, start, end, status, COALESCE(status_note, ''), topic FROM lesson
             WHERE course = ?1 ORDER BY date, start",
        )?;
        let mut rows = stmt.query([course.to_string()])?;
        while let Some(r) = rows.next()? {
            let (date, periods, start, end): (String, String, String, String) =
                (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            let (status, note, topic): (String, String, String) = (r.get(4)?, r.get(5)?, r.get(6)?);
            let status = match (status_de(&status), note.is_empty()) {
                (s, true) => s.to_string(),
                ("", false) => note,
                (s, false) => format!("{s} ({note})"),
            };
            s.push_str(&format!(
                "| {} | {} | {start}–{end} | {} | {} |\n",
                date_de(&date),
                periods_de(&periods),
                md_cell(&status),
                md_cell(&topic)
            ));
        }
        Ok(s)
    }

    fn absence_rows(&self, course: Uuid) -> Result<Vec<Vec<String>>, CoreError> {
        let mut out = vec![[
            "Datum",
            "Stunde",
            "Name",
            "Vorname",
            "Art",
            "Minuten zu spät",
            "entschuldigt",
            "versäumte Stunden",
        ]
        .map(String::from)
        .to_vec()];
        let mut stmt = self.conn().prepare(
            "SELECT l.date, l.periods, p.last_name, p.first_name, a.state, a.late_minutes, a.excused,
                    a.periods_missed
             FROM attendance a JOIN lesson l ON l.id = a.lesson JOIN person p ON p.id = a.person
             WHERE l.course = ?1 ORDER BY l.date, l.start, nokus_name_key(p.last_name), nokus_name_key(p.first_name)",
        )?;
        let mut rows = stmt.query([course.to_string()])?;
        while let Some(r) = rows.next()? {
            let state: String = r.get(4)?;
            let excused: String = r.get(6)?;
            let missed: String = r.get(7)?;
            out.push(vec![
                date_de(&r.get::<_, String>(0)?),
                periods_de(&r.get::<_, String>(1)?),
                r.get(2)?,
                r.get(3)?,
                match state.as_str() {
                    "absent" => "fehlt".into(),
                    "late" => "verspätet".into(),
                    other => other.to_string(),
                },
                r.get::<_, i64>(5)?.to_string(),
                match excused.as_str() {
                    "yes" => "ja".into(),
                    "no" => "nein".into(),
                    "open" => "offen".into(),
                    other => other.to_string(),
                },
                if missed == "[]" {
                    String::new()
                } else {
                    periods_de(&missed)
                },
            ]);
        }
        Ok(out)
    }

    fn impression_rows(&self, course: Uuid) -> Result<Vec<Vec<String>>, CoreError> {
        let mut out = vec![[
            "Datum",
            "Stunde",
            "Name",
            "Vorname",
            "Eindruck",
            "Kommentar",
        ]
        .map(String::from)
        .to_vec()];
        let mut stmt = self.conn().prepare(
            "SELECT l.date, l.periods, p.last_name, p.first_name, i.value, i.comment
             FROM impression i JOIN lesson l ON l.id = i.lesson JOIN person p ON p.id = i.person
             WHERE l.course = ?1 ORDER BY l.date, l.start, nokus_name_key(p.last_name), nokus_name_key(p.first_name)",
        )?;
        let mut rows = stmt.query([course.to_string()])?;
        while let Some(r) = rows.next()? {
            out.push(vec![
                date_de(&r.get::<_, String>(0)?),
                periods_de(&r.get::<_, String>(1)?),
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ]);
        }
        Ok(out)
    }

    /// Notenbuch eines Halbjahres als Tabelle; `None`, wenn es nichts zu zeigen gibt
    /// (keine Zeiträume festgelegt oder niemand in der Lerngruppe).
    fn grade_book_rows(
        &mut self,
        course: Uuid,
        half: u8,
        today: Date,
    ) -> Result<BookRows, CoreError> {
        let book = match self.gradebook_peek(course, half, 0, today) {
            Ok(b) => b,
            Err(e) => return Ok(Err(e)),
        };
        if book.rows.is_empty() {
            return Ok(Ok(None));
        }
        let mut head = vec!["Name".to_string(), "Vorname".into(), "Eindrücke".into()];
        for (a, d) in &book.assessments {
            head.push(format!("{} ({})", a.label, date_de(&d.to_string())));
        }
        head.extend(["Vorschlag".to_string(), "gesetzte Note".into()]);
        // Gesetzte Quartals- und Teilnoten, soweit in diesem Halbjahr vorhanden
        let set_parts = self.part_grades(course, half)?;
        let parts: Vec<&str> = crate::n42export::PARTS
            .into_iter()
            .filter(|p| set_parts.keys().any(|(_, k)| k == p))
            .collect();
        head.extend(parts.iter().map(|p| crate::n42export::part_label(p, half)));
        let mut out = vec![head];
        for r in &book.rows {
            let mut line = vec![
                r.last_name.clone(),
                r.first_name.clone(),
                r.impressions.join(" "),
            ];
            for (a, _) in &book.assessments {
                line.push(match r.scores.get(&a.id) {
                    Some((raw, ScoreStatus::Value)) => match r.percent_grades.get(&a.id) {
                        Some(g) => format!("{raw} ({g})"),
                        None => raw.clone(),
                    },
                    Some((_, ScoreStatus::MakeupPending)) => "Nachschreiben".into(),
                    Some((_, ScoreStatus::Exempt)) => "befreit".into(),
                    None => String::new(),
                });
            }
            line.push(match &r.proposal {
                Some(p) => match &p.alternative {
                    Some(alt) => format!("{} (Grenzfall: {alt})", p.label),
                    None => p.label.clone(),
                },
                None => String::new(),
            });
            line.push(r.set_grade.clone().unwrap_or_default());
            line.extend(parts.iter().map(|p| {
                let set = set_parts.get(&(r.person_id, p.to_string()));
                set.cloned().unwrap_or_default()
            }));
            out.push(line);
        }
        Ok(Ok(Some(out)))
    }
}

/// Schreibt erst in eine Nachbardatei und benennt sie dann um: Eine vorhandene Datei wird nie
/// halb überschrieben.
fn write_zip(path: &Path, password: &str, files: &[(String, Vec<u8>)]) -> Result<(), CoreError> {
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    let result = (|| -> Result<(), CoreError> {
        let f = std::fs::File::create(&tmp).map_err(data)?;
        let mut zip = ZipWriter::new(f);
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .with_aes_encryption(AesMode::Aes256, password);
        for (name, bytes) in files {
            zip.start_file(name.as_str(), opts).map_err(data)?;
            zip.write_all(bytes).map_err(data)?;
        }
        zip.finish().map_err(data)?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).map_err(data)
}

#[cfg(test)]
mod csv_tests {
    #[test]
    fn keine_formeln_in_excel() {
        let out = String::from_utf8(super::csv(&[vec![
            "+".into(),
            "--".into(),
            "=1+1".into(),
            "2-".into(),
            "a;b".into(),
        ]]))
        .unwrap();
        assert_eq!(out, "\u{feff}'+;'--;'=1+1;2-;\"a;b\"\r\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use time::macros::date;

    fn store_with_demo(today: Date) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("nokus.db"), &[9u8; crate::KEY_LEN]).unwrap();
        crate::demo::build_unmarked(&mut s, today).unwrap();
        (dir, s)
    }

    fn read_all(path: &Path, password: &str) -> Vec<(String, String)> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut out = Vec::new();
        for i in 0..zip.len() {
            let mut f = zip.by_index_decrypt(i, password.as_bytes()).unwrap();
            let mut s = String::new();
            f.read_to_string(&mut s).unwrap();
            out.push((f.name().to_string(), s));
        }
        out
    }

    #[test]
    fn export_ist_vollstaendig_und_ohne_kopplungsdaten() {
        let today = date!(2027 - 03 - 15);
        let (dir, mut s) = store_with_demo(today);
        let path = dir.path().join("export.zip");
        let sum = s.export_archive(&path, "Probe-Passwort", today).unwrap();
        assert_eq!(sum.courses, 5);

        let files = read_all(&path, "Probe-Passwort");
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"LIESMICH.md"));
        assert!(names.contains(&"Datenformat.md"));
        assert!(names.contains(&"Rohdaten/person.csv"));
        assert!(names.contains(&"Rohdaten/score.csv"));
        assert!(names.contains(&"2026-27 9b Deutsch/Kursbuch.md"));
        assert!(names.contains(&"2026-27 9b Deutsch/Notenbuch 1. Halbjahr.csv"));
        assert!(names.contains(&"2026-27 9b Deutsch/Fehlzeiten.csv"));
        for n in &names {
            assert!(
                !n.contains("sync_") && !n.contains("ops.csv") && !n.contains("tombstone"),
                "Abgleichsdaten im Export: {n}"
            );
        }

        let get = |n: &str| &files.iter().find(|(f, _)| f == n).unwrap().1;
        // Kursbuch: Tabelle mit Datum TT.MM.JJJJ, ohne Personennamen
        let kb = get("2026-27 9b Deutsch/Kursbuch.md");
        assert!(kb.starts_with("# Kursbuch 9b Deutsch (2026/27)"));
        assert!(kb.contains("| Datum | Stunde |"));
        let persons = get("Rohdaten/person.csv");
        let some_last = persons.lines().nth(1).unwrap().split(';').nth(1).unwrap();
        assert!(!kb.contains(some_last), "Kursbuch enthält Namen");
        // CSV mit BOM, Semikolon und ohne Abgleichsspalten
        assert!(persons.starts_with('\u{feff}'));
        assert!(persons
            .lines()
            .next()
            .unwrap()
            .contains("last_name;first_name"));
        assert!(!persons.lines().next().unwrap().contains("hlc"));
        // Notenbuch hat Kopfzeile und je Person eine Zeile
        let nb = get("2026-27 9b Deutsch/Notenbuch 1. Halbjahr.csv");
        assert!(nb
            .lines()
            .next()
            .unwrap()
            .contains("Vorschlag;gesetzte Note"));
        assert!(nb.lines().count() > 10);
    }

    #[test]
    fn falsches_passwort_oeffnet_nichts() {
        let today = date!(2027 - 03 - 15);
        let (dir, mut s) = store_with_demo(today);
        let path = dir.path().join("export.zip");
        s.export_archive(&path, "Probe-Passwort", today).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        assert!(zip.by_index_decrypt(0, b"falsch-falsch").is_err());
        // Ohne Passwort lesbar ist nur das Inhaltsverzeichnis (Dateinamen), nicht der Inhalt.
        assert!(zip.by_index(0).is_err());
    }

    #[test]
    fn kurzes_passwort_und_beispiel_werden_abgelehnt() {
        let today = date!(2027 - 03 - 15);
        let (dir, mut s) = store_with_demo(today);
        let path = dir.path().join("export.zip");
        assert!(s.export_archive(&path, "kurz", today).is_err());
        // Sicherheitsprüfung 14.12.2026 (X-1fee3964a9): mindestens 12 Zeichen (seit dem
        // Gerätetest 14.12.2026 auch für die Sicherung); bloße Wiederholungen reichen nicht
        assert!(s.export_archive(&path, "Acht-Zei", today).is_err());
        assert!(s.export_archive(&path, "elf-Zeichen", today).is_err());
        assert!(s.export_archive(&path, "aaaaaaaaaaaaaaaa", today).is_err());
        assert!(s.export_archive(&path, "121212121212", today).is_err());
        assert!(!path.exists());
        assert!(s.export_archive(&path, "Baum Haus rot See", today).is_ok());
        std::fs::remove_file(&path).unwrap();

        let dir2 = tempfile::tempdir().unwrap();
        let mut demo = Store::open(&dir2.path().join("b.db"), &[4u8; crate::KEY_LEN]).unwrap();
        crate::demo::build(&mut demo, today).unwrap();
        assert!(demo.export_archive(&path, "Probe-Passwort", today).is_err());
    }

    /// Schreibt ein Export-Paket mit erfundenen Daten (Passwort `NoKuS-Probe-Export`; das
    /// Exportpasswort braucht seit 14.12.2026 mindestens 12 Zeichen) zum Prüfen mit
    /// fremden Packprogrammen: `NOKUS_EXPORT_OUT=… cargo test -p nokus-core -- --ignored export_schreiben`
    #[test]
    #[ignore]
    fn export_schreiben() {
        let out = std::env::var("NOKUS_EXPORT_OUT").expect("NOKUS_EXPORT_OUT setzen");
        let today = date!(2027 - 03 - 15);
        let (_dir, mut s) = store_with_demo(today);
        s.export_archive(Path::new(&out), "NoKuS-Probe-Export", today)
            .unwrap();
    }

    #[test]
    fn csv_felder_ohne_formeln() {
        // Sicherheitsprüfung 14.12.2026 (F-7dbd9cc723, X-1df8269cbb)
        assert_eq!(csv_field("Ada"), "Ada");
        assert_eq!(csv_field("++"), "'++");
        assert_eq!(csv_field("--"), "'--");
        assert_eq!(csv_field("  =1+1"), "'  =1+1");
        assert_eq!(csv_field("\t@SUM(A1)"), "\"'\t'@SUM(A1)\"");
        // Property-Test 19.12.2026: auch nach einem Tabulator (Tab als Trenner)
        assert_eq!(csv_field("a\t=1+1"), "\"a\t'=1+1\"");
        assert_eq!(csv_field("a\tb"), "\"a\tb\"");
        assert_eq!(csv_field("2,5"), "\"2,5\"");
        assert_eq!(csv_field("x,=cmd|'/C calc'!A0"), "\"x,'=cmd|'/C calc'!A0\"");
        assert_eq!(csv_field("Doe, +1"), "\"Doe, '+1\"");
        assert_eq!(csv_field("a;b"), "\"a;b\"");
        assert_eq!(csv_field("Sie sagte \"ja\""), "\"Sie sagte \"\"ja\"\"\"");
        assert_eq!(csv_field("Zeile\nzwei"), "\"Zeile\nzwei\"");
        // zweite Prüfung 14.12.2026: Anführungszeichen, Zeilenumbruch, Formatzeichen
        assert_eq!(csv_field("a,\"=2+3,b"), "\"a,\"\"'=2+3,b\"");
        assert_eq!(csv_field("x\n=1+1,"), "\"x\n'=1+1,\"");
        assert_eq!(csv_field("\u{FEFF}=1"), "'\u{FEFF}=1");
        assert_eq!(csv_field("x\r\n -1"), "\"x\r\n '-1\"");
        assert_eq!(csv_field("\"@a"), "\"'\"\"@a\"");
        assert_eq!(csv_field("a,\u{200B}+1"), "\"a,\u{200B}'+1\"");
        assert_eq!(csv_field("a,=1"), "\"a,'=1\"");
        assert_eq!(csv_field("b, -2,@3"), "\"b, '-2,'@3\"");
        assert_eq!(csv_field(""), "");
        assert_eq!(csv_field("\u{E0020}=x"), "'\u{E0020}=x");
        // Mit Komma als Trenner oder zeilenweise gelesen beginnt kein Teil mit einem Formelzeichen
        let line = format!(
            "{};{};{};{}",
            csv_field("a,=1"),
            csv_field("b, -2,@3"),
            csv_field("a,\"=2+3,b"),
            csv_field("x\n=1+1,")
        );
        for part in line.split([',', ';', '\n', '\r']) {
            let p = part.trim_start_matches(|c: char| c == '"' || csv_blank(c));
            assert!(!p.starts_with(['=', '+', '-', '@']), "{line}");
        }
    }

    #[test]
    fn csv_leerraum_liste_vollstaendig() {
        // Die feste Liste deckt alles ab, was Rust als Leerraum oder Steuerzeichen kennt
        for c in (0..=0x10FFFF).filter_map(char::from_u32) {
            if c.is_whitespace() || c.is_control() {
                assert!(csv_blank(c), "U+{:04X}", c as u32);
            }
        }
        assert!(csv_blank('\u{FEFF}') && csv_blank('\u{200B}') && csv_blank('\u{00AD}'));
        assert!(!csv_blank('a') && !csv_blank('=') && !csv_blank('"'));
    }

    #[test]
    fn hilfsformate() {
        assert_eq!(safe_name("2026/27"), "2026-27");
        assert_eq!(safe_name("Q1: D|G3."), "Q1- D-G3");
        assert_eq!(date_de("2026-09-02"), "02.09.2026");
        assert_eq!(periods_de("[3,4]"), "3./4.");
        assert_eq!(
            String::from_utf8(csv(&[vec!["a;b".into(), "c\"d".into()]])).unwrap(),
            "\u{feff}\"a;b\";\"c\"\"d\"\r\n"
        );
    }
}
