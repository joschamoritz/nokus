//! Dauerkürzel für Korrekturen (Modul „Pseudonyme für Korrekturen“, Standard aus; Datenmodell 3a,
//! entschieden 25.11.2026): Je Lerngruppe bekommt jede Person ein festes Kürzel `K01`, `K02` …
//! Beim ersten Vergeben alphabetisch nach Nachname (08.12.2026), danach erhalten Neue die nächste
//! freie Nummer. Ein
//! Kürzel wird nie neu vergeben, auch nicht nach dem Löschen einer Person: Die höchste je
//! vergebene Nummer steht je Lerngruppe in `code_high:<Lerngruppe>` (abgeglichen).
//!
//! Gespeichert wird nur die Nummer an der Mitgliedschaft (`membership.permanent_code`).
//! Angezeigt und exportiert wird die Langform mit dem festen Präfix der Lerngruppe
//! (`course.code_prefix`, z. B. `9b_K07`), das beim Schuljahreswechsel mitwandert.

use std::collections::{HashMap, HashSet};

use rusqlite::params;
use serde::Serialize;
use uuid::Uuid;

use crate::setup::pu;
use crate::store::Store;
use crate::CoreError;

/// Einstellung: Modul eingeschaltet (`on`).
pub const SETTING_PSEUDONYMS: &str = "pseudonyms";

fn high_key(course: Uuid) -> String {
    format!("code_high:{course}")
}

/// Je vergebene Nummer ein eigener Schlüssel (nur hinzufügen, nie ändern): So geht beim Abgleich
/// keine Nummer verloren, wenn beide Geräte gleichzeitig vergeben.
fn used_key(course: Uuid, n: u32) -> String {
    format!("code_used:{course}:{n}")
}

/// Bis zu dieser Nummer gilt jede als vergeben: `code_high` zu dem Zeitpunkt, an dem die
/// Lerngruppe erstmals einzeln vergebene Nummern (`code_used`) bekam (14.12.2026). Vorher
/// gespeicherte Lücken lassen sich nicht von gelöschten Personen unterscheiden.
fn floor_key(course: Uuid) -> String {
    format!("code_floor:{course}")
}

/// „K07“ aus einer Nummer.
pub fn code_of(n: u32) -> String {
    format!("K{n:02}")
}

/// Nummer aus „K07“, „k7“, „9b_K07“, „K1000“. Bis sechs Ziffern: Vorher waren es drei, und
/// `code_of` schrieb ab 1000 ein Kürzel, das hier nicht mehr erkannt wurde (Property-Test
/// 19.12.2026; erreichbar über eine übernommene Liste mit K999).
pub fn number_of(code: &str) -> Option<u32> {
    let c = code.trim();
    let c = c.rsplit('_').next().unwrap_or(c);
    let rest = c.strip_prefix('K').or_else(|| c.strip_prefix('k'))?;
    if rest.is_empty() || rest.len() > 6 || !rest.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok().filter(|n| *n > 0)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeEntry {
    pub person: Uuid,
    pub membership: Uuid,
    pub last_name: String,
    pub first_name: String,
    /// „K07“, leer ohne Kürzel
    pub code: String,
    /// „9b_K07“, leer ohne Kürzel
    pub long: String,
    /// derzeit Mitglied (sonst ausgetreten; das Kürzel bleibt)
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeList {
    pub course: Uuid,
    pub course_label: String,
    pub prefix: String,
    /// höchste je vergebene Nummer (wird nie wieder vergeben)
    pub high: u32,
    /// nach Kürzel, ohne Kürzel am Ende nach Namen
    pub entries: Vec<CodeEntry>,
}

/// Eine Zeile der Vorschau beim Übernehmen einer vorhandenen Liste.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeImportRow {
    pub line: u32,
    pub text: String,
    /// „K07“, leer wenn keins erkannt
    pub code: String,
    pub person: Option<Uuid>,
    pub last_name: String,
    pub first_name: String,
    /// leer = übernehmbar; sonst der Grund, warum nicht
    pub problem: String,
}

fn fold(s: &str) -> String {
    s.to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss")
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Store {
    pub fn pseudonyms_on(&self) -> Result<bool, CoreError> {
        Ok(self.setting(SETTING_PSEUDONYMS)?.as_deref() == Some("on"))
    }

    pub fn set_pseudonyms_on(&mut self, on: bool) -> Result<(), CoreError> {
        self.set_setting(SETTING_PSEUDONYMS, on.then_some("on"))
    }

    fn code_high(&self, course: Uuid) -> Result<u32, CoreError> {
        Ok(self
            .setting(&high_key(course))?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0))
    }

    fn raise_code_high(&mut self, course: Uuid, n: u32) -> Result<(), CoreError> {
        if n > self.code_high(course)? {
            self.set_setting(&high_key(course), Some(&n.to_string()))?;
        }
        Ok(())
    }

    /// Fortführung ins neue Schuljahr: vergebene Nummern der alten Lerngruppe gelten auch in der
    /// neuen. `target_high_before` = `code_high` der neuen Lerngruppe vor der Fortführung.
    /// Läuft vor dem Erhöhen von `code_high` der neuen Lerngruppe.
    pub(crate) fn carry_issued_codes(
        &mut self,
        from: Uuid,
        to: Uuid,
        target_high_before: u32,
    ) -> Result<(), CoreError> {
        // ganz oder gar nicht (M5)
        self.atomic(|s| s.carry_issued_codes_steps(from, to, target_high_before))
    }

    fn carry_issued_codes_steps(
        &mut self,
        from: Uuid,
        to: Uuid,
        target_high_before: u32,
    ) -> Result<(), CoreError> {
        if self.setting(&floor_key(to))?.is_none() {
            let floor = self.code_floor(from)?.max(target_high_before);
            self.set_setting(&floor_key(to), Some(&floor.to_string()))?;
        }
        let prefix = format!("code_used:{from}:");
        let used: Vec<u32> = {
            let mut st = self
                .conn()
                .prepare("SELECT key FROM app_setting WHERE substr(key, 1, length(?1)) = ?1")?;
            let rows = st.query_map([&prefix], |r| r.get::<_, String>(0))?;
            rows.filter_map(|k| k.ok()?.strip_prefix(&prefix)?.parse().ok())
                .collect()
        };
        for n in used {
            self.set_setting(&used_key(to, n), Some("1"))?;
        }
        Ok(())
    }

    /// Grenze, bis zu der jede Nummer als vergeben gilt (ohne `code_floor`: `code_high`).
    fn code_floor(&self, course: Uuid) -> Result<u32, CoreError> {
        match self.setting(&floor_key(course))? {
            Some(v) => Ok(v.parse().unwrap_or(u32::MAX)),
            None => self.code_high(course),
        }
    }

    /// War die Nummer in der Lerngruppe je vergeben (auch an eine inzwischen gelöschte Person)?
    fn code_was_issued(&self, course: Uuid, n: u32) -> Result<bool, CoreError> {
        Ok(n <= self.code_floor(course)? || self.setting(&used_key(course, n))?.is_some())
    }

    /// Merkt vergebene Nummern. Beim ersten Mal wird die Grenze für ältere Daten festgehalten.
    fn mark_codes_issued(&mut self, course: Uuid, numbers: &[u32]) -> Result<(), CoreError> {
        if numbers.is_empty() {
            return Ok(());
        }
        if self.setting(&floor_key(course))?.is_none() {
            let high = self.code_high(course)?;
            self.set_setting(&floor_key(course), Some(&high.to_string()))?;
        }
        for &n in numbers {
            self.set_setting(&used_key(course, n), Some("1"))?;
        }
        Ok(())
    }

    fn course_prefix(&self, course: Uuid) -> Result<(String, String), CoreError> {
        Ok(self.conn().query_row(
            "SELECT label, code_prefix FROM course WHERE id = ?1",
            [course.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Kürzelliste einer Lerngruppe (alle Mitgliedschaften, auch ausgetretene).
    pub fn course_codes(&self, course: Uuid, today: time::Date) -> Result<CodeList, CoreError> {
        let (label, prefix) = self.course_prefix(course)?;
        let mut st = self.conn().prepare(
            "SELECT p.id, m.id, p.last_name, p.first_name, m.permanent_code, m.valid_from, m.valid_to
             FROM membership m JOIN person p ON p.id = m.person WHERE m.course = ?1",
        )?;
        let today_s = crate::setup::d(&today);
        let rows = st.query_map([course.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut entries = Vec::new();
        for row in rows {
            let (p, m, last, first, code, from, to) = row?;
            let active = from <= today_s && to.as_ref().is_none_or(|t| *t >= today_s);
            entries.push(CodeEntry {
                person: pu(&p)?,
                membership: pu(&m)?,
                last_name: last,
                first_name: first,
                long: if code.is_empty() {
                    String::new()
                } else {
                    format!("{prefix}_{code}")
                },
                code,
                active,
            });
        }
        entries.sort_by(|a, b| {
            let key = |e: &CodeEntry| {
                (
                    number_of(&e.code).unwrap_or(u32::MAX),
                    e.last_name.to_lowercase(),
                    e.first_name.to_lowercase(),
                )
            };
            key(a).cmp(&key(b))
        });
        Ok(CodeList {
            course,
            course_label: label,
            high: self.code_high(course)?,
            prefix,
            entries,
        })
    }

    /// Vergibt Kürzel an alle derzeitigen Mitglieder ohne Kürzel, **alphabetisch nach Nachname**
    /// (dann Vorname), ab der nächsten nie benutzten Nummer (entschieden 08.12.2026: Die Lehrkraft
    /// ordnet so selbst zu; beim ersten Vergeben ist K01 die erste Person der Kursliste). Wer später
    /// dazukommt, bekommt die nächste freie Nummer. Liefert die Zahl neu vergebener Kürzel.
    pub fn assign_codes(&mut self, course: Uuid, today: time::Date) -> Result<u32, CoreError> {
        // ganz oder gar nicht (M5)
        self.atomic(|s| s.assign_codes_steps(course, today))
    }

    fn assign_codes_steps(&mut self, course: Uuid, today: time::Date) -> Result<u32, CoreError> {
        let list = self.course_codes(course, today)?;
        let used = list
            .entries
            .iter()
            .filter_map(|e| number_of(&e.code))
            .max()
            .unwrap_or(0);
        let mut next = used.max(list.high) + 1;
        let mut open: Vec<((String, String), Uuid)> = list
            .entries
            .iter()
            .filter(|e| e.code.is_empty() && e.active)
            // wie die Kursliste (`members`), damit Nummer und Kürzel beim ersten Vergeben gleich sind
            .map(|e| {
                (
                    (e.last_name.to_lowercase(), e.first_name.to_lowercase()),
                    e.membership,
                )
            })
            .collect();
        open.sort();
        let n = open.len() as u32;
        let mut issued = Vec::with_capacity(open.len());
        for (_, m) in open {
            self.conn().execute(
                "UPDATE membership SET permanent_code = ?2 WHERE id = ?1",
                params![m.to_string(), code_of(next)],
            )?;
            issued.push(next);
            next += 1;
        }
        // erst merken (hält die Grenze mit dem bisherigen `code_high` fest), dann erhöhen
        self.mark_codes_issued(course, &issued)?;
        if n > 0 {
            self.raise_code_high(course, next - 1)?;
        }
        Ok(n)
    }

    /// Präfix der Lerngruppe für die Langform (bleibt beim Schuljahreswechsel).
    pub fn set_code_prefix(&mut self, course: Uuid, prefix: &str) -> Result<(), CoreError> {
        let p = prefix.trim();
        if p.is_empty() || p.contains(char::is_whitespace) || p.contains('_') {
            return Err(CoreError::Data(
                "Präfix: kurz, ohne Leerzeichen und ohne Unterstrich, z. B. „9b“ oder „EF“.".into(),
            ));
        }
        self.conn().execute(
            "UPDATE course SET code_prefix = ?2 WHERE id = ?1",
            params![course.to_string(), p],
        )?;
        Ok(())
    }

    /// Vorschau: vorhandene Liste (eine Person je Zeile, Kürzel irgendwo in der Zeile, z. B.
    /// „K07 Muster, Anna“ oder „Anna Muster;K07“) den Mitgliedern zuordnen.
    pub fn preview_code_import(
        &self,
        course: Uuid,
        text: &str,
        today: time::Date,
    ) -> Result<Vec<CodeImportRow>, CoreError> {
        let list = self.course_codes(course, today)?;
        let mut by_name: HashMap<String, Vec<&CodeEntry>> = HashMap::new();
        for e in &list.entries {
            for k in [
                fold(&format!("{} {}", e.last_name, e.first_name)),
                fold(&format!("{} {}", e.first_name, e.last_name)),
            ] {
                by_name.entry(k).or_default().push(e);
            }
        }
        let mut seen_codes: HashSet<u32> = HashSet::new();
        let mut seen_persons: HashSet<Uuid> = HashSet::new();
        let mut out = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            let tokens: Vec<&str> = line
                .split(|c: char| {
                    c.is_whitespace() || matches!(c, ',' | ';' | '\t' | ':' | '|' | '–' | '-')
                })
                .filter(|t| !t.is_empty())
                .collect();
            let num = tokens.iter().find_map(|t| number_of(t));
            let name: Vec<&str> = tokens
                .iter()
                .copied()
                .filter(|t| {
                    number_of(t).is_none() && !t.chars().all(|c| c.is_ascii_digit() || c == '.')
                })
                .collect();
            let key = fold(&name.join(" "));
            let mut row = CodeImportRow {
                line: i as u32 + 1,
                text: line.to_string(),
                code: num.map(code_of).unwrap_or_default(),
                person: None,
                last_name: String::new(),
                first_name: String::new(),
                problem: String::new(),
            };
            let hits: Vec<&&CodeEntry> = {
                let mut v: Vec<&&CodeEntry> = by_name
                    .get(&key)
                    .map(|v| v.iter().collect())
                    .unwrap_or_default();
                v.dedup_by_key(|e| e.membership);
                v
            };
            match (num, hits.as_slice()) {
                (None, _) => row.problem = "kein Kürzel (K01, K02 …) erkannt".into(),
                (_, []) => row.problem = "Name nicht in der Lerngruppe".into(),
                (_, [_, _, ..]) => row.problem = "Name mehrdeutig".into(),
                (Some(n), [e]) => {
                    row.person = Some(e.person);
                    row.last_name = e.last_name.clone();
                    row.first_name = e.first_name.clone();
                    let other = list
                        .entries
                        .iter()
                        .find(|x| number_of(&x.code) == Some(n) && x.membership != e.membership);
                    if !e.code.is_empty() && number_of(&e.code) != Some(n) {
                        row.problem = format!("hat schon {}", e.code);
                    } else if let Some(o) = other {
                        row.problem = format!(
                            "{} gehört schon {} {}",
                            code_of(n),
                            o.first_name,
                            o.last_name
                        );
                    } else if number_of(&e.code) != Some(n) && self.code_was_issued(course, n)? {
                        // Nummer war schon vergeben (Person inzwischen gelöscht): nie neu
                        // vergeben, siehe `Datenformat.md`. Nie vergebene Lücken (z. B. nach
                        // einer übernommenen Liste mit K05, aber ohne K02) sind frei
                        // (Sicherheitsprüfung 14.12.2026).
                        row.problem = format!("{} war schon vergeben", code_of(n));
                    } else if !seen_codes.insert(n) {
                        row.problem = format!("{} doppelt in der Liste", code_of(n));
                    } else if !seen_persons.insert(e.person) {
                        row.problem = "Person doppelt in der Liste".into();
                    }
                }
            }
            out.push(row);
        }
        Ok(out)
    }

    /// Übernimmt die Zeilen der Vorschau ohne Problem. Liefert die Zahl übernommener Kürzel.
    pub fn apply_code_import(
        &mut self,
        course: Uuid,
        text: &str,
        today: time::Date,
    ) -> Result<u32, CoreError> {
        // ganz oder gar nicht (M5)
        self.atomic(|s| s.apply_code_import_steps(course, text, today))
    }

    fn apply_code_import_steps(
        &mut self,
        course: Uuid,
        text: &str,
        today: time::Date,
    ) -> Result<u32, CoreError> {
        let rows = self.preview_code_import(course, text, today)?;
        let mut n = 0;
        let mut high = 0;
        let mut issued = Vec::new();
        for r in rows.iter().filter(|r| r.problem.is_empty()) {
            let (Some(p), Some(num)) = (r.person, number_of(&r.code)) else {
                continue;
            };
            n += self.conn().execute(
                "UPDATE membership SET permanent_code = ?3 WHERE course = ?1 AND person = ?2",
                params![course.to_string(), p.to_string(), code_of(num)],
            )? as u32;
            high = high.max(num);
            issued.push(num);
        }
        // erst merken (hält die Grenze mit dem bisherigen `code_high` fest), dann erhöhen
        self.mark_codes_issued(course, &issued)?;
        self.raise_code_high(course, high)?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::ImportPerson;
    use time::macros::date;

    fn kurs(names: &[(&str, &str)]) -> (tempfile::TempDir, Store, Uuid) {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[9; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        let people: Vec<ImportPerson> = names
            .iter()
            .map(|(l, f)| ImportPerson {
                last_name: (*l).into(),
                first_name: (*f).into(),
                gender: String::new(),
                source_ref: String::new(),
            })
            .collect();
        s.add_people(c.id, &people, date!(2026 - 09 - 01)).unwrap();
        (dir, s, c.id)
    }

    #[test]
    fn kuerzel_lesen() {
        assert_eq!(number_of("K07"), Some(7));
        assert_eq!(number_of("9b_K07"), Some(7));
        assert_eq!(number_of("k12"), Some(12));
        assert_eq!(number_of("K0"), None);
        assert_eq!(number_of("Kai"), None);
        assert_eq!(code_of(3), "K03");
        assert_eq!(code_of(104), "K104");
        // Property-Test 19.12.2026: ab 1000 vierstellig, muss lesbar bleiben
        assert_eq!(number_of(&code_of(1000)), Some(1000));
        assert_eq!(number_of("9b_K1234"), Some(1234));
        assert_eq!(number_of("K1234567"), None);
    }

    #[test]
    fn vergeben_nie_neu_vergeben() {
        let today = date!(2026 - 11 - 01);
        let (_d, mut s, c) = kurs(&[("Test", "Cem"), ("Probe", "Ben"), ("Muster", "Anna")]);
        assert!(!s.pseudonyms_on().unwrap());
        assert_eq!(s.assign_codes(c, today).unwrap(), 3);
        let l = s.course_codes(c, today).unwrap();
        let codes: Vec<_> = l
            .entries
            .iter()
            .map(|e| (e.code.as_str(), e.last_name.as_str()))
            .collect();
        // alphabetisch nach Nachname, in der Reihenfolge der Kursliste
        assert_eq!(
            codes,
            [("K01", "Muster"), ("K02", "Probe"), ("K03", "Test")]
        );
        let list: Vec<_> = s
            .members(c, today)
            .unwrap()
            .into_iter()
            .map(|m| m.last_name)
            .collect();
        assert_eq!(list, ["Muster", "Probe", "Test"]);
        assert_eq!(l.entries[0].long, "9b_K01");
        assert_eq!(l.high, 3);
        // zweites Vergeben ändert nichts
        assert_eq!(s.assign_codes(c, today).unwrap(), 0);

        // Person mit K03 wird gelöscht (Löschfrist): K03 bleibt gesperrt, die Neue bekommt K04
        let k3 = l.entries.iter().find(|e| e.code == "K03").unwrap().person;
        s.conn()
            .execute("DELETE FROM membership WHERE person = ?1", [k3.to_string()])
            .unwrap();
        s.add_people(
            c,
            &[ImportPerson {
                last_name: "Neu".into(),
                first_name: "Dana".into(),
                gender: String::new(),
                source_ref: String::new(),
            }],
            date!(2026 - 10 - 01),
        )
        .unwrap();
        assert_eq!(s.assign_codes(c, today).unwrap(), 1);
        let l = s.course_codes(c, today).unwrap();
        let dana = l.entries.iter().find(|e| e.first_name == "Dana").unwrap();
        assert_eq!(dana.code, "K04");

        // Präfix ändern: Langform folgt, Nummern bleiben
        s.set_code_prefix(c, "D9b").unwrap();
        assert!(s.set_code_prefix(c, "9 b").is_err());
        let l = s.course_codes(c, today).unwrap();
        assert!(l.entries.iter().all(|e| e.long.starts_with("D9b_K")));
    }

    #[test]
    fn vorhandene_liste_uebernehmen() {
        let today = date!(2026 - 11 - 01);
        let (_d, mut s, c) = kurs(&[
            ("Muster", "Anna"),
            ("Probe", "Ben"),
            ("Test", "Cem"),
            ("Weiß", "Jörg"),
        ]);
        let text = "K07 Muster, Anna\nBen Probe;K03\nK07 Test Cem\nUnbekannt Udo K09\nWeiss Joerg\n\n12. K11 Weiß, Jörg";
        let rows = s.preview_code_import(c, text, today).unwrap();
        let p: Vec<_> = rows
            .iter()
            .map(|r| (r.code.as_str(), r.problem.as_str()))
            .collect();
        assert_eq!(p[0], ("K07", ""));
        assert_eq!(p[1], ("K03", ""));
        assert_eq!(p[2], ("K07", "K07 doppelt in der Liste"));
        assert_eq!(p[3], ("K09", "Name nicht in der Lerngruppe"));
        assert_eq!(p[4].1, "kein Kürzel (K01, K02 …) erkannt");
        assert_eq!(p[5], ("K11", ""), "Umlaute und Nummerierung");
        assert_eq!(s.apply_code_import(c, text, today).unwrap(), 3);
        // Danach: Cem bekommt beim Vergeben K12 (nach der höchsten übernommenen Nummer)
        assert_eq!(s.assign_codes(c, today).unwrap(), 1);
        let l = s.course_codes(c, today).unwrap();
        assert_eq!(
            l.entries
                .iter()
                .find(|e| e.first_name == "Cem")
                .unwrap()
                .code,
            "K12"
        );
        // Feste Kürzel lassen sich nicht umschreiben
        let rows = s.preview_code_import(c, "K05 Muster Anna", today).unwrap();
        assert_eq!(rows[0].problem, "hat schon K07");
    }

    #[test]
    fn import_vergibt_kuerzel_geloeschter_personen_nicht_neu() {
        let today = date!(2026 - 11 - 01);
        let (_d, mut s, c) = kurs(&[("Muster", "Anna"), ("Probe", "Ben")]);
        assert_eq!(s.assign_codes(c, today).unwrap(), 2);
        // Ben (K02) wird gelöscht, eine Neue kommt ohne Kürzel dazu
        let ben = s
            .course_codes(c, today)
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.code == "K02")
            .unwrap()
            .person;
        s.conn()
            .execute(
                "DELETE FROM membership WHERE person = ?1",
                [ben.to_string()],
            )
            .unwrap();
        s.add_people(
            c,
            &[ImportPerson {
                last_name: "Neu".into(),
                first_name: "Dana".into(),
                gender: String::new(),
                source_ref: String::new(),
            }],
            date!(2026 - 10 - 01),
        )
        .unwrap();
        let text = "K02 Neu, Dana\nK01 Muster Anna\nK05 Neu Dana";
        let rows = s.preview_code_import(c, text, today).unwrap();
        assert_eq!(rows[0].problem, "K02 war schon vergeben");
        assert_eq!(rows[1].problem, "", "eigenes Kürzel bleibt gültig");
        assert_eq!(rows[2].problem, "", "neue Nummer über code_high");
        assert_eq!(s.apply_code_import(c, "K02 Neu, Dana", today).unwrap(), 0);
        let dana = s
            .course_codes(c, today)
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.first_name == "Dana")
            .unwrap();
        assert_eq!(dana.code, "");
    }

    #[test]
    fn nie_vergebene_luecken_sind_frei() {
        // Sicherheitsprüfung 14.12.2026: nur wirklich vergebene Nummern sperren
        let today = date!(2026 - 11 - 01);
        let (_d, mut s, c) = kurs(&[("Muster", "Anna"), ("Probe", "Ben"), ("Test", "Cem")]);
        assert_eq!(s.apply_code_import(c, "K05 Muster Anna", today).unwrap(), 1);
        assert_eq!(s.course_codes(c, today).unwrap().high, 5);
        // K02 war nie vergeben: frei
        let rows = s.preview_code_import(c, "K02 Probe Ben", today).unwrap();
        assert_eq!(rows[0].problem, "");
        assert_eq!(s.apply_code_import(c, "K02 Probe Ben", today).unwrap(), 1);
        // Ben wird gelöscht: K02 bleibt gesperrt, K03 bleibt frei
        let ben = s
            .course_codes(c, today)
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.code == "K02")
            .unwrap()
            .person;
        s.delete_person(c, ben).unwrap();
        let rows = s
            .preview_code_import(c, "K02 Test Cem\nK03 Test Cem", today)
            .unwrap();
        assert_eq!(rows[0].problem, "K02 war schon vergeben");
        assert_eq!(rows[1].problem, "");
        // auch vergebene Nummern aus `assign_codes` werden gemerkt
        assert_eq!(s.assign_codes(c, today).unwrap(), 1);
        let cem = s
            .course_codes(c, today)
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.first_name == "Cem")
            .unwrap();
        assert_eq!(cem.code, "K06");
        assert!(s.code_was_issued(c, 6).unwrap());
        assert!(!s.code_was_issued(c, 4).unwrap());
    }

    #[test]
    fn aeltere_daten_sperren_bis_code_high() {
        // Datenbestand vor dem 14.12.2026: nur `code_high`, keine einzelnen Nummern. Lücken
        // lassen sich dann nicht von gelöschten Personen unterscheiden: alles bis `code_high`
        // bleibt gesperrt, auch nach dem nächsten Vergeben.
        let today = date!(2026 - 11 - 01);
        let (_d, mut s, c) = kurs(&[("Muster", "Anna"), ("Probe", "Ben")]);
        s.set_setting(&high_key(c), Some("4")).unwrap();
        let rows = s.preview_code_import(c, "K03 Muster Anna", today).unwrap();
        assert_eq!(rows[0].problem, "K03 war schon vergeben");
        assert_eq!(s.apply_code_import(c, "K07 Muster Anna", today).unwrap(), 1);
        assert_eq!(s.setting(&floor_key(c)).unwrap().as_deref(), Some("4"));
        let rows = s
            .preview_code_import(c, "K03 Probe Ben\nK05 Probe Ben", today)
            .unwrap();
        assert_eq!(rows[0].problem, "K03 war schon vergeben");
        assert_eq!(rows[1].problem, "", "Lücke über der alten Grenze ist frei");
    }
}
