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
    #[error("Das ist keine Noten42-Datei (Schülerliste nicht gefunden). Wähle die .not-Datei, die du aus Noten42 gespeichert hast.")]
    NotNoten42,
    #[error("NoKuS kann diese Datei nicht lesen: Sie ist vermutlich mit Kennwort geschützt oder als komprimierte .znot-Datei gespeichert. Speichere sie in Noten42 ohne Kennwort als .not-Datei und wähle sie erneut. An der Datei wurde nichts geändert.")]
    Protected,
    #[error("Die Datei enthält keine Personen.")]
    Empty,
    #[error("Die Datei ist an Stelle {0} beschädigt oder hat ein unbekanntes Format.")]
    Corrupt(usize),
}

/// Verschlüsselt oder komprimiert? Eine echte `.not` besteht zu großen Teilen aus Nullbytes
/// (Records fester Länge); verschlüsselte oder gepackte Daten haben fast keine. Dazu ZIP-Kopf.
/// Wie Noten42 Dateien mit Kennwort speichert, ist nicht bekannt – das ist nur eine Einordnung
/// für eine verständliche Meldung, kein Entschlüsseln.
fn looks_protected(data: &[u8]) -> bool {
    if data.starts_with(b"PK\x03\x04") {
        return true;
    }
    let head = &data[..data.len().min(8192)];
    head.len() >= 512 && head.iter().filter(|&&b| b == 0).count() * 100 < head.len() * 2
}

/// Liest eine Noten42-Datei.
pub fn parse(data: &[u8]) -> Result<N42File, N42Error> {
    if !contains(data, b"\x0eTSchuelerListe") {
        return Err(if looks_protected(data) {
            N42Error::Protected
        } else {
            N42Error::NotNoten42
        });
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

// ---------------------------------------------------------------- Schreiben (Kopie füllen)

/// Offsets relativ zum Längenbyte der Kursbezeichnung im Fach-Record
/// (Unterschiedsanalysen 24.11. und 08.12.2026, siehe Formatnotiz). Am 08.12. mit
/// Fehl1 = 4, Fehl2 = 8, Fehl = 12 geklärt: −77 ist Fehl **gesamt**, +33 ist Fehl1
/// (vorher vertauscht, weil im 1. Quartal Fehl1 = Fehl war).
const FIELD_FEHL: isize = -77;
const FIELD_SO1: isize = -70;
const FIELD_SO2: isize = -60;
const FIELD_SOG: isize = -50;
const FIELD_K1: isize = -40;
const FIELD_K2: isize = -30;
const FIELD_KG: isize = -20;
const FIELD_FEHL1: isize = 33;
// Ebenfalls bestätigt (08.12.2026), von NoKuS noch nicht geschrieben:
// uFehl −75, Fehl2 +34, uFehl1 +36, uFehl2 +37. Die Spalte „Note“ ist nicht entschlüsselt.

/// Werte, die NoKuS in eine Noten42-Datei schreibt. `None` = Feld bleibt unverändert.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct N42Values {
    /// Punkte 0–15
    pub so1: Option<u8>,
    pub so2: Option<u8>,
    pub sog: Option<u8>,
    /// Klausuren (Punkte 0–15)
    pub k1: Option<u8>,
    pub k2: Option<u8>,
    pub kg: Option<u8>,
    /// Fehlstunden
    pub fehl1: Option<u8>,
    pub fehl: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FillReport {
    /// Interne ID → geschriebene Felder (z. B. „So1 11“)
    pub written: Vec<(u32, Vec<String>)>,
    /// IDs mit Werten in NoKuS, die in der Datei nicht vorkommen oder den Kurs nicht haben
    pub not_in_file: Vec<u32>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FillError {
    #[error(transparent)]
    Read(#[from] N42Error),
    #[error("Der Aufbau der Datei weicht vom bekannten Muster ab (Person {0}). NoKuS schreibt deshalb nichts.")]
    UnknownLayout(u32),
    #[error("Ungültiger Punktwert {0}.")]
    BadPoints(u8),
}

/// Schreibt Noten (Punkte, Code = 17 − P) und Fehlstunden für den Kurs `course_label` in eine
/// **Kopie** der Datei. Vor dem Schreiben wird je Person geprüft, dass die Notenslots dem bekannten
/// Muster entsprechen (Flag 0/1, acht Nullbytes); sonst wird gar nichts geschrieben.
pub fn fill(
    data: &[u8],
    course_label: &str,
    values: &BTreeMap<u32, N42Values>,
) -> Result<(Vec<u8>, FillReport), FillError> {
    parse(data)?;
    let mut needle = vec![course_label.len() as u8];
    needle.extend_from_slice(course_label.as_bytes());
    let mut out = data.to_vec();
    let mut report = FillReport::default();
    let starts = positions(data, STUDENT_HEADER);
    let mut seen = Vec::new();

    // Erst alles prüfen und planen, dann schreiben
    let mut plan: Vec<(usize, u8, Option<u8>)> = Vec::new(); // (Position, Wert, Flag)
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(data.len());
        let id_pos = start + STUDENT_HEADER.len();
        let Some(id_bytes) = data.get(id_pos..id_pos + 4) else {
            continue;
        };
        let id = u32::from_le_bytes([id_bytes[0], id_bytes[1], id_bytes[2], id_bytes[3]]);
        let Some(v) = values.get(&id) else { continue };
        let Some(rel) = data[start..end]
            .windows(needle.len())
            .position(|w| w == needle.as_slice())
        else {
            continue;
        };
        let p = start + rel;
        let at = |off: isize| p.checked_add_signed(off).filter(|x| *x < data.len());
        // Plausibilität: sechs Notenslots mit Flag 0/1 und acht Nullbytes
        for off in [
            FIELD_SO1, FIELD_SO2, FIELD_SOG, FIELD_K1, FIELD_K2, FIELD_KG,
        ] {
            let ok = at(off)
                .and_then(|s| data.get(s..s + 10))
                .is_some_and(|slot| {
                    slot[0] <= 17 && slot[1] <= 1 && slot[2..].iter().all(|b| *b == 0)
                });
            if !ok {
                return Err(FillError::UnknownLayout(id));
            }
        }
        let (Some(f1), Some(f)) = (at(FIELD_FEHL1), at(FIELD_FEHL)) else {
            return Err(FillError::UnknownLayout(id));
        };
        let mut fields = Vec::new();
        for (name, off, points) in [
            ("So1", FIELD_SO1, v.so1),
            ("So2", FIELD_SO2, v.so2),
            ("SoG", FIELD_SOG, v.sog),
            ("K1", FIELD_K1, v.k1),
            ("K2", FIELD_K2, v.k2),
            ("KG", FIELD_KG, v.kg),
        ] {
            if let Some(pts) = points {
                if pts > 15 {
                    return Err(FillError::BadPoints(pts));
                }
                plan.push((at(off).expect("geprüft"), 17 - pts, Some(1)));
                fields.push(format!("{name} {pts}"));
            }
        }
        if let Some(n) = v.fehl1 {
            plan.push((f1, n, None));
            fields.push(format!("Fehl1 {n}"));
        }
        if let Some(n) = v.fehl {
            plan.push((f, n, None));
            fields.push(format!("Fehl {n}"));
        }
        seen.push(id);
        if !fields.is_empty() {
            report.written.push((id, fields));
        }
    }
    for (pos, value, flag) in plan {
        out[pos] = value;
        if let Some(fl) = flag {
            out[pos + 1] = fl;
        }
    }
    report.not_in_file = values
        .keys()
        .filter(|id| !seen.contains(id))
        .copied()
        .collect();
    Ok((out, report))
}

/// Liest die geschriebenen Felder einer Person zurück (für Tests und die Kontrolle nach dem Füllen).
pub fn read_values(data: &[u8], course_label: &str, id: u32) -> Option<N42Values> {
    let mut needle = vec![course_label.len() as u8];
    needle.extend_from_slice(course_label.as_bytes());
    let starts = positions(data, STUDENT_HEADER);
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(data.len());
        let id_pos = start + STUDENT_HEADER.len();
        let b = data.get(id_pos..id_pos + 4)?;
        if u32::from_le_bytes([b[0], b[1], b[2], b[3]]) != id {
            continue;
        }
        let p = start
            + data[start..end]
                .windows(needle.len())
                .position(|w| w == needle.as_slice())?;
        let byte = |off: isize| p.checked_add_signed(off).and_then(|x| data.get(x)).copied();
        let pts = |off: isize| byte(off).filter(|c| (2..=17).contains(c)).map(|c| 17 - c);
        return Some(N42Values {
            so1: pts(FIELD_SO1),
            so2: pts(FIELD_SO2),
            sog: pts(FIELD_SOG),
            k1: pts(FIELD_K1),
            k2: pts(FIELD_K2),
            kg: pts(FIELD_KG),
            fehl1: byte(FIELD_FEHL1),
            fehl: byte(FIELD_FEHL),
        });
    }
    None
}

// ---------------------------------------------------------------- Unterschiedsanalyse

/// Bereich um die Kursbezeichnung, in dem die Notenfelder liegen (Offsets wie oben).
pub const COMPARE_WINDOW: std::ops::Range<isize> = -100..60;

/// Ein abweichendes Byte im Fach-Record des eigenen Kurses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldDiff {
    /// laufende Nummer der Person in der Datei (1, 2, …) – bewusst weder Name noch Kennung
    pub person: usize,
    /// Offset relativ zum Längenbyte der Kursbezeichnung
    pub offset: isize,
    pub before: u8,
    pub after: u8,
}

/// Vergleicht zwei Fassungen derselben Noten42-Datei nur im Bereich um die Kursbezeichnung
/// (`COMPARE_WINDOW`). Dient der Testrunde für die noch unbestätigten Felder (K1, K2, KG, Note,
/// Fehl2, uFehl): Ausgangsstand und eine in Noten42 geänderte Kopie vergleichen. Die Ausgabe
/// enthält keine Namen, Kennungen oder Geburtsdaten. Personen werden über die interne Kennung
/// zugeordnet, sodass eine andere Reihenfolge nicht stört.
pub fn compare_fields(
    before: &[u8],
    after: &[u8],
    course_label: &str,
) -> Result<Vec<FieldDiff>, N42Error> {
    parse(before)?;
    parse(after)?;
    let mut needle = vec![course_label.len() as u8];
    needle.extend_from_slice(course_label.as_bytes());
    // Kennung → Position der Kursbezeichnung
    let anchors = |data: &[u8]| -> Vec<(u32, usize)> {
        let starts = positions(data, STUDENT_HEADER);
        let mut out = Vec::new();
        for (i, &start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(data.len());
            let id_pos = start + STUDENT_HEADER.len();
            let Some(b) = data.get(id_pos..id_pos + 4) else {
                continue;
            };
            let id = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if let Some(rel) = data[start..end]
                .windows(needle.len())
                .position(|w| w == needle.as_slice())
            {
                out.push((id, start + rel));
            }
        }
        out
    };
    let after_anchors: BTreeMap<u32, usize> = anchors(after).into_iter().collect();
    let mut diffs = Vec::new();
    for (n, (id, p)) in anchors(before).into_iter().enumerate() {
        let Some(&q) = after_anchors.get(&id) else {
            continue;
        };
        for off in COMPARE_WINDOW {
            let x = p.checked_add_signed(off).and_then(|i| before.get(i));
            let y = q.checked_add_signed(off).and_then(|i| after.get(i));
            if let (Some(&x), Some(&y)) = (x, y) {
                if x != y {
                    diffs.push(FieldDiff {
                        person: n + 1,
                        offset: off,
                        before: x,
                        after: y,
                    });
                }
            }
        }
    }
    Ok(diffs)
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
                                                        // 79 Byte vor der Kursbezeichnung (Offsets wie in der echten Datei, siehe FIELD_*)
            out.extend_from_slice(&[0x34, 0x12]); // Zeiger
            out.push(0); // Fehl (gesamt), −77
            out.extend_from_slice(&[0; 6]); // −75 uFehl (gesamt), Rest unbekannt
            for _ in 0..6 {
                out.extend_from_slice(&[0; 10]); // Notenslots So1, So2, SoG, K1, K2, KG (leer)
            }
            out.push(0); // vermutlich Endnote
            out.extend_from_slice(&300u16.to_le_bytes());
            out.extend_from_slice(&[0; 7]);
            short(&mut out, c);
            // bis +33 Zeiger, dann Fehl1 (+33), Fehl2 (+34), uFehl1 (+36), uFehl2 (+37)
            out.extend(std::iter::repeat_n(0x95u8, 33 - (1 + c.len())));
            out.push(0);
            out.extend_from_slice(&[0, 0, 0]);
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

    /// Kopie füllen: nur die eigenen Felder ändern sich, andere Kurse und Personen bleiben gleich.
    #[test]
    fn kopie_fuellen() {
        let data = sample();
        let mut values = BTreeMap::new();
        values.insert(
            101,
            N42Values {
                so1: Some(11),
                so2: Some(12),
                sog: Some(12),
                k1: Some(9),
                k2: Some(0),
                kg: Some(15),
                fehl1: Some(2),
                fehl: Some(4),
            },
        );
        values.insert(
            103,
            N42Values {
                so1: Some(7),
                ..Default::default()
            },
        );
        values.insert(
            999,
            N42Values {
                sog: Some(5),
                ..Default::default()
            },
        );
        let (out, report) = fill(&data, "GE-ZK2", &values).unwrap();
        assert_eq!(out.len(), data.len());
        assert_eq!(report.not_in_file, vec![999]);
        assert_eq!(report.written.len(), 2);
        assert_eq!(read_values(&out, "GE-ZK2", 101).unwrap(), values[&101]);
        let clara = read_values(&out, "GE-ZK2", 103).unwrap();
        assert_eq!((clara.so1, clara.so2, clara.fehl), (Some(7), None, Some(0)));
        // Ben unverändert, Annas anderer Kurs unverändert
        assert_eq!(
            read_values(&out, "GE-ZK2", 102),
            read_values(&data, "GE-ZK2", 102)
        );
        assert_eq!(
            read_values(&out, "D-GK2", 101),
            read_values(&data, "D-GK2", 101)
        );
        // Die gefüllte Datei bleibt lesbar
        assert_eq!(parse(&out).unwrap().students.len(), 3);
        // Ungültige Punkte
        let mut bad = BTreeMap::new();
        bad.insert(
            101,
            N42Values {
                so1: Some(16),
                ..Default::default()
            },
        );
        assert!(fill(&data, "GE-ZK2", &bad).is_err());
        // Unbekannter Aufbau → nichts schreiben
        let mut broken = data.clone();
        let p = broken.windows(7).position(|w| w == b"\x06GE-ZK2").unwrap();
        broken[p - 65] = 0xff; // mitten im So1-Slot
        assert!(matches!(
            fill(&broken, "GE-ZK2", &values),
            Err(FillError::UnknownLayout(101))
        ));
        let mut broken = data.clone();
        broken[p - 15] = 0xff; // mitten im KG-Slot
        assert!(matches!(
            fill(&broken, "GE-ZK2", &values),
            Err(FillError::UnknownLayout(101))
        ));
        // Klausurslots: Code 17 − P mit Flag 1 an −40/−30/−20
        assert_eq!(&out[p - 40..p - 38], &[8, 1]);
        assert_eq!(&out[p - 30..p - 28], &[17, 1]);
        assert_eq!(&out[p - 20..p - 18], &[2, 1]);
    }

    /// Unterschiedsanalyse: findet genau die geänderten Felder, mit Offset und laufender Nummer.
    #[test]
    fn unterschiede_nur_im_eigenen_kurs() {
        let data = sample();
        let mut values = BTreeMap::new();
        values.insert(
            102,
            N42Values {
                so1: Some(11),
                fehl1: Some(2),
                ..Default::default()
            },
        );
        let (out, _) = fill(&data, "GE-ZK2", &values).unwrap();
        let diffs = compare_fields(&data, &out, "GE-ZK2").unwrap();
        let seen: Vec<(usize, isize, u8)> = diffs
            .iter()
            .map(|d| (d.person, d.offset, d.after))
            .collect();
        // Ben ist Person 2; So1 = Code 6 mit Flag 1, Fehl1 = 2
        assert!(seen.contains(&(2, FIELD_SO1, 6)));
        assert!(seen.contains(&(2, FIELD_FEHL1, 2)));
        assert!(diffs.iter().all(|d| d.person == 2));
        // Im anderen Kurs keine Abweichung, gleiche Datei ergibt nichts
        assert!(compare_fields(&data, &out, "D-GK2").unwrap().is_empty());
        assert!(compare_fields(&data, &data, "GE-ZK2").unwrap().is_empty());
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

    /// Liest die geschriebenen Felder einer echten Datei zurück, nur laufende Nummer und Werte
    /// (keine Namen). Prüft die Fehl-Zuordnung: in der Testdatei vom 08.12.2026 hat eine Person
    /// Fehl1 = 4 und Fehl = 12.
    /// Aufruf: `NOKUS_N42_FILLED=<Pfad> cargo test -p nokus-core echte_werte -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn echte_werte_zurueckgelesen() {
        let Ok(path) = std::env::var("NOKUS_N42_FILLED") else {
            return;
        };
        let data = std::fs::read(path).unwrap();
        let f = parse(&data).unwrap();
        let course = f.own_course.clone().unwrap_or_else(|| "GE-ZK2".into());
        for (i, s) in f.students.iter().enumerate() {
            let v = read_values(&data, &course, s.internal_id).unwrap();
            if v != N42Values::default() && v.fehl1.unwrap_or(0) + v.fehl.unwrap_or(0) > 0 {
                println!(
                    "Nr. {:>2}: So1 {:?} So2 {:?} SoG {:?} K1 {:?} K2 {:?} KG {:?} Fehl1 {:?} Fehl {:?}",
                    i + 1,
                    v.so1,
                    v.so2,
                    v.sog,
                    v.k1,
                    v.k2,
                    v.kg,
                    v.fehl1,
                    v.fehl
                );
            }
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

    #[test]
    fn geschuetzte_dateien_werden_erkannt() {
        // Pseudozufall wie verschlüsselte Daten: kaum Nullbytes
        let mut x: u32 = 12345;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (x >> 16) as u8
            })
            .collect();
        assert_eq!(parse(&noise), Err(N42Error::Protected));
        let mut zip = b"PK\x03\x04".to_vec();
        zip.extend_from_slice(&[0; 100]);
        assert_eq!(parse(&zip), Err(N42Error::Protected));
        // ohne Schülerliste, aber nicht verschlüsselt: „keine Noten42-Datei“
        assert_eq!(parse(&[0u8; 2048]), Err(N42Error::NotNoten42));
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
