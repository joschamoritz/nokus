//! Leser für Noten42-Dateien (`.not`, Kurs42-Notenmodul), nur zum Einlesen der Schülerliste.
//!
//! Format (entschlüsselt an der eigenen Datei der Lehrkraft, siehe `10 Recherche/Noten42-Dateiformat.md`):
//! binärer Delphi-Speicherabzug, Kopf mit Blockungsname, Jahrgang und Schuljahr/Halbjahr,
//! danach je Person ein Record `TSchueler` mit ID, Geschlecht, Jahrgang, Klasse, Name, Vorname
//! (UTF-16), Geburtsdatum u. a., gefolgt von einer Fächerliste mit Kursbezeichnungen.
//!
//! **Datenminimierung:** Übernommen werden nur Name, Vorname, interne ID, Geschlecht (auf Wunsch)
//! und die Kursbezeichnungen. Geburtsdatum, E-Mail-Adressen und Noten werden nicht gelesen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Kennung, mit der jeder Schüler-Record beginnt.
const STUDENT_HEADER: &[u8] = b"\x1a\x04\x09TSchueler\x10\x00";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct N42Student {
    /// Interne ID aus Noten42 (zum Abgleich bei erneutem Import)
    pub internal_id: u32,
    pub last_name: String,
    pub first_name: String,
    /// `m`, `w` oder leer (nur übernehmen, wenn die Lehrkraft es wünscht)
    pub gender: String,
    /// Alle Kursbezeichnungen dieser Person (z. B. „GE-ZK2“, „D-GK2“)
    pub courses: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct N42File {
    /// Name der Blockung, z. B. „Blockung (11.05.2026)“
    pub label: String,
    /// Jahrgang, z. B. „Q2“
    pub level: String,
    /// Schuljahr und Halbjahr, z. B. (2026, 1)
    pub term: Option<(u16, u8)>,
    pub students: Vec<N42Student>,
    /// Kursbezeichnungen mit Anzahl Personen, häufigste zuerst
    pub courses: Vec<(String, usize)>,
    /// Kurs, den alle Personen der Datei gemeinsam haben – in der Regel der eigene Kurs
    pub own_course: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum N42Error {
    #[error("Das ist keine Noten42-Datei (Schülerliste nicht gefunden).")]
    NotNoten42,
    #[error("Die Datei enthält keine Personen.")]
    Empty,
    #[error("Die Datei ist an Stelle {0} beschädigt oder hat ein unbekanntes Format.")]
    Corrupt(usize),
}

/// Liest eine Noten42-Datei.
pub fn parse(data: &[u8]) -> Result<N42File, N42Error> {
    if !contains(data, b"\x0eTSchuelerListe") {
        return Err(N42Error::NotNoten42);
    }
    let mut r = Reader { data, pos: 6 };
    let label = r.short_string().unwrap_or_default();
    let level = r.short_string().unwrap_or_default();
    let term = r.u32().map(|t| ((t / 10) as u16, (t % 10) as u8));

    let starts = positions(data, STUDENT_HEADER);
    if starts.is_empty() {
        return Err(N42Error::Empty);
    }
    let mut students = Vec::with_capacity(starts.len());
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(data.len());
        students.push(parse_student(data, start, end)?);
    }

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for s in &students {
        for c in &s.courses {
            *counts.entry(c.clone()).or_default() += 1;
        }
    }
    let mut courses: Vec<(String, usize)> = counts.into_iter().collect();
    courses.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let own_course = courses
        .iter()
        .filter(|(_, n)| *n == students.len())
        .map(|(c, _)| c.clone())
        .next();

    Ok(N42File {
        label,
        level,
        term,
        students,
        courses,
        own_course,
    })
}

fn parse_student(data: &[u8], start: usize, end: usize) -> Result<N42Student, N42Error> {
    let mut r = Reader {
        data: &data[..end],
        pos: start + STUDENT_HEADER.len(),
    };
    let corrupt = || N42Error::Corrupt(start);
    let internal_id = r.u32().ok_or_else(corrupt)?;
    let _kind = r.u8().ok_or_else(corrupt)?;
    let gender = match r.u8().ok_or_else(corrupt)? {
        3 => "m",
        4 => "w",
        _ => "",
    }
    .to_string();
    let _level = r.utf16().ok_or_else(corrupt)?;
    let _class = r.utf16().ok_or_else(corrupt)?;
    let last_name = r.utf16().ok_or_else(corrupt)?.trim().to_string();
    let first_name = r.utf16().ok_or_else(corrupt)?.trim().to_string();
    if last_name.is_empty() {
        return Err(corrupt());
    }
    // Rest des Records: Kursbezeichnungen suchen (Geburtsdatum, E-Mails und Noten werden übersprungen)
    let mut courses: Vec<String> = Vec::new();
    for c in course_labels(&data[r.pos..end]) {
        if !courses.contains(&c) {
            courses.push(c);
        }
    }
    Ok(N42Student {
        internal_id,
        last_name,
        first_name,
        gender,
        courses,
    })
}

/// Kursbezeichnungen der Form `GE-ZK2`, `D-GK2`, `IF-GK1 k`, `SP-3GK` als Delphi-ShortString.
fn course_labels(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let len = bytes[i] as usize;
        if (4..=12).contains(&len) && i + 1 + len <= bytes.len() {
            if let Ok(s) = std::str::from_utf8(&bytes[i + 1..i + 1 + len]) {
                if is_course_label(s) {
                    out.push(s.to_string());
                    i += 1 + len;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn is_course_label(s: &str) -> bool {
    let Some((subject, rest)) = s.split_once('-') else {
        return false;
    };
    let rest = rest
        .strip_suffix(" k")
        .or(rest.strip_suffix('k'))
        .unwrap_or(rest);
    (1..=3).contains(&subject.len())
        && subject
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && subject
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
        && (2..=4).contains(&rest.len())
        && rest
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && rest.chars().filter(|c| c.is_ascii_uppercase()).count() >= 2
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn short_string(&mut self) -> Option<String> {
        let len = self.u8()? as usize;
        let b = self.data.get(self.pos..self.pos + len)?;
        self.pos += len;
        Some(b.iter().map(|&c| c as char).collect())
    }

    /// Delphi-UnicodeString: int32 Länge (Zeichen) + UTF-16LE.
    fn utf16(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        if len > 200 {
            return None;
        }
        let b = self.data.get(self.pos..self.pos + 2 * len)?;
        self.pos += 2 * len;
        let units = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]));
        Some(
            char::decode_utf16(units)
                .map(|c| c.unwrap_or('\u{FFFD}'))
                .collect(),
        )
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn positions(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    hay.windows(needle.len())
        .enumerate()
        .filter(|(_, w)| *w == needle)
        .map(|(i, _)| i)
        .collect()
}

/// Erzeugt eine Noten42-ähnliche Datei mit **erfundenen** Personen – für Tests.
/// Nachgebaut nach dem echten Aufbau: Kopf, Schüler-Records, Fächerlisten mit Kursbezeichnungen,
/// Restmüll in Puffern und E-Mail-Feld am Ende (das der Leser ignorieren muss).
#[doc(hidden)]
pub fn fixture(students: &[(&str, &str, u8, u32, &[&str])]) -> Vec<u8> {
    fn short(out: &mut Vec<u8>, s: &str) {
        out.push(s.len() as u8);
        out.extend_from_slice(s.as_bytes());
    }
    fn utf16(out: &mut Vec<u8>, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        out.extend_from_slice(&(units.len() as u32).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }
    let mut out = vec![0xc2, 0xf9, 0x03, 0x00, 0x11, 0x29];
    short(&mut out, "Blockung (01.01.2026)");
    short(&mut out, "Q2");
    out.extend_from_slice(&20261u32.to_le_bytes());
    short(&mut out, "TSchuelerListe");
    out.extend_from_slice(&[0, 0, students.len() as u8, 0]);
    for (last, first, gender, id, courses) in students {
        out.extend_from_slice(STUDENT_HEADER);
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&[2, *gender]);
        utf16(&mut out, "Q2");
        utf16(&mut out, "Q2");
        utf16(&mut out, last);
        utf16(&mut out, first);
        out.extend_from_slice(&[0, 0, 0, 0, 0xa0, 0x58, 0xe3, 0x40]); // Geburtsdatum (Fantasie)
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        utf16(&mut out, "APO-GOSt(C)10/G9");
        short(&mut out, "TFaecherListe");
        for c in courses.iter() {
            out.extend_from_slice(&[0xe8, 0x00, 0x14, 0, 0, 0, 0x77, 0x01]);
            short(&mut out, "GE");
            out.extend_from_slice(b"chuelerListe\x00"); // Restmüll wie im Original
            out.extend_from_slice(&[0x05, 0x01, 0, 0, 0, 0, 0, 0, 0, 0]); // Notenslot
            short(&mut out, c);
            out.extend_from_slice(&[0x95, 0x3d, 0xfe, 0xff, 0xff, 0xff]); // Zeiger
            short(&mut out, "GK");
        }
        short(&mut out, "erfunden@example.org");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        fixture(&[
            ("Muster", "Anna", 4, 101, &["GE-ZK2", "D-GK2", "IF-GK1 k"]),
            (
                "Beispiel",
                "Ben Luca",
                3,
                102,
                &["GE-ZK2", "M-LK1", "SP-3GK"],
            ),
            ("Probe", "Clara", 0, 103, &["GE-ZK2", "D-GK2"]),
        ])
    }

    #[test]
    fn liest_kopf_personen_und_eigenen_kurs() {
        let f = parse(&sample()).unwrap();
        assert_eq!(f.label, "Blockung (01.01.2026)");
        assert_eq!(f.level, "Q2");
        assert_eq!(f.term, Some((2026, 1)));
        assert_eq!(f.students.len(), 3);
        let s = &f.students[1];
        assert_eq!(
            (s.last_name.as_str(), s.first_name.as_str()),
            ("Beispiel", "Ben Luca")
        );
        assert_eq!((s.internal_id, s.gender.as_str()), (102, "m"));
        assert_eq!(f.students[2].gender, "");
        assert_eq!(f.own_course.as_deref(), Some("GE-ZK2"));
        assert_eq!(f.courses[0], ("GE-ZK2".to_string(), 3));
        assert!(s.courses.contains(&"SP-3GK".to_string()));
    }

    #[test]
    fn email_und_restmuell_werden_nicht_als_kurs_gelesen() {
        let f = parse(&sample()).unwrap();
        assert!(f
            .courses
            .iter()
            .all(|(c, _)| !c.contains('@') && c.contains('-')));
    }

    #[test]
    fn kursbezeichnungen_erkennen() {
        for ok in ["GE-ZK2", "D-GK2", "IF-GK1 k", "SP-3GK", "S0-GK2k", "M-LK1"] {
            assert!(is_course_label(ok), "{ok}");
        }
        for no in ["APO-GOSt", "a-b", "GE-", "-GK2", "Q2", "ZK2", "x@y.de-AB"] {
            assert!(!is_course_label(no), "{no}");
        }
    }

    /// Prüft den Leser lokal an einer echten Datei, **ohne Personendaten auszugeben**.
    /// Aufruf: `NOKUS_N42_REAL=<Pfad> cargo test -p nokus-core echte_datei -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn echte_datei_nur_kennzahlen() {
        let Ok(path) = std::env::var("NOKUS_N42_REAL") else {
            return;
        };
        let f = parse(&std::fs::read(path).unwrap()).unwrap();
        let named = f
            .students
            .iter()
            .filter(|s| !s.last_name.is_empty() && !s.first_name.is_empty())
            .count();
        let m = f.students.iter().filter(|s| s.gender == "m").count();
        let w = f.students.iter().filter(|s| s.gender == "w").count();
        let ids: std::collections::BTreeSet<u32> =
            f.students.iter().map(|s| s.internal_id).collect();
        println!(
            "Jahrgang {} · Term {:?} · Personen {} · mit Vor- und Nachname {} · m {} · w {} · eindeutige IDs {} · Kurse gesamt {} · eigener Kurs {:?}",
            f.level, f.term, f.students.len(), named, m, w, ids.len(), f.courses.len(), f.own_course
        );
        println!(
            "Häufigste Kurse: {:?}",
            &f.courses[..f.courses.len().min(5)]
        );
    }

    #[test]
    fn fremde_dateien_werden_abgelehnt() {
        assert_eq!(parse(b"hallo welt"), Err(N42Error::NotNoten42));
    }
}

/// Erzeugt eine Noten42-Testdatei mit erfundenen Namen (Kurs GE-ZK2, Stufe Q2) zum Ausprobieren
/// auf dem iPad: `NOKUS_N42_OUT=pfad cargo test -- --ignored testdatei_schreiben`
#[cfg(test)]
mod testfile {
    #[test]
    #[ignore]
    fn testdatei_schreiben() {
        let names: [(&str, &str, u8); 14] = [
            ("Ahrens", "Mila", 4),
            ("Becker", "Jonas", 3),
            ("Celik", "Emir", 3),
            ("Dorn", "Lea", 4),
            ("Engel", "Paul", 3),
            ("Fischer", "Hanna", 4),
            ("Gruber", "Noah", 3),
            ("Hoffmann", "Lina", 4),
            ("Iwanow", "Mark", 3),
            ("Jansen", "Sophie", 4),
            ("Krüger", "Ben", 3),
            ("Lorenz", "Ella", 4),
            ("Meyer", "Tim", 3),
            ("Nowak", "Zoe", 4),
        ];
        let students: Vec<(&str, &str, u8, u32, &[&str])> = names
            .iter()
            .enumerate()
            .map(|(i, (l, f, g))| (*l, *f, *g, 500 + i as u32, &["GE-ZK2", "D-GK2"][..]))
            .collect();
        let path = std::env::var("NOKUS_N42_OUT").expect("NOKUS_N42_OUT setzen");
        std::fs::write(path, super::fixture(&students)).unwrap();
    }
}
