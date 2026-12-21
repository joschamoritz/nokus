//! Einstellungen, die zwischen iPad und PC abgeglichen werden: Fächerfarben und einfache
//! Schlüssel-Wert-Einträge (z. B. der WebUntis-Kalenderlink). Beides liegt in der
//! verschlüsselten Datenbank und wandert nur verschlüsselt zum anderen Gerät.

use rusqlite::{params, OptionalExtension};

use crate::calendar::{BellPeriod, BellSchedule};
use crate::store::Store;
use crate::CoreError;

/// Schlüssel des WebUntis-Kalenderlinks.
pub const WEBUNTIS_LINK: &str = "webuntis_link";

/// Schlüssel der eigenen Stundenzeiten: JSON-Liste `[{"number":1,"start":"07:55","end":"08:40"}]`.
pub const BELL_SCHEDULE: &str = "bell_schedule";

#[derive(serde::Serialize, serde::Deserialize)]
struct BellRow {
    number: u8,
    start: String,
    end: String,
}

fn hm(s: &str) -> Option<time::Time> {
    let (h, m) = s.split_once(':')?;
    time::Time::from_hms(h.parse().ok()?, m.parse().ok()?, 0).ok()
}

fn parse_bell(json: &str) -> Option<BellSchedule> {
    let rows: Vec<BellRow> = serde_json::from_str(json).ok()?;
    let periods = rows
        .iter()
        .map(|r| {
            Some(BellPeriod {
                number: r.number,
                start: hm(&r.start)?,
                end: hm(&r.end)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let bell = BellSchedule { periods };
    bell.check().is_ok().then_some(bell)
}

impl Store {
    /// Stundenzeiten der Schule; ohne eigene (oder mit unlesbaren) die Vorlage.
    pub fn bell_schedule(&self) -> Result<BellSchedule, CoreError> {
        Ok(self
            .setting(BELL_SCHEDULE)?
            .and_then(|j| parse_bell(&j))
            .unwrap_or_else(BellSchedule::asgsg))
    }

    /// Eigene Stundenzeiten speichern; `None` stellt die Vorlage wieder her.
    pub fn set_bell_schedule(&mut self, bell: Option<&BellSchedule>) -> Result<(), CoreError> {
        let Some(bell) = bell else {
            return self.set_setting(BELL_SCHEDULE, None);
        };
        bell.check().map_err(CoreError::Data)?;
        let t = |t: time::Time| format!("{:02}:{:02}", t.hour(), t.minute());
        let rows: Vec<BellRow> = bell
            .periods
            .iter()
            .map(|p| BellRow {
                number: p.number,
                start: t(p.start),
                end: t(p.end),
            })
            .collect();
        let json = serde_json::to_string(&rows).map_err(|e| CoreError::Data(e.to_string()))?;
        self.set_setting(BELL_SCHEDULE, Some(&json))
    }

    /// Fächerfarben: (Fach, Index in der Farbpalette), nach Fach sortiert.
    pub fn subject_colors(&self) -> Result<Vec<(String, i64)>, CoreError> {
        let mut st = self
            .conn()
            .prepare("SELECT subject, palette FROM subject_color ORDER BY subject")?;
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Farbe eines Fachs setzen; `None` entfernt sie.
    pub fn set_subject_color(
        &mut self,
        subject: &str,
        palette: Option<i64>,
    ) -> Result<(), CoreError> {
        let subject = subject.trim();
        if subject.is_empty() {
            return Err(CoreError::Data("Fach fehlt.".into()));
        }
        match palette {
            Some(p) => self.conn().execute(
                "INSERT INTO subject_color(subject, palette) VALUES (?1, ?2)
                 ON CONFLICT(subject) DO UPDATE SET palette = excluded.palette",
                params![subject, p],
            )?,
            None => self
                .conn()
                .execute("DELETE FROM subject_color WHERE subject = ?1", [subject])?,
        };
        Ok(())
    }

    /// Abgeglichene Einstellung lesen.
    pub fn setting(&self, key: &str) -> Result<Option<String>, CoreError> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM app_setting WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Abgeglichene Einstellung setzen; `None` oder leer entfernt sie.
    pub fn set_setting(&mut self, key: &str, value: Option<&str>) -> Result<(), CoreError> {
        match value.map(str::trim).filter(|v| !v.is_empty()) {
            Some(v) => self.conn().execute(
                "INSERT INTO app_setting(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?,
            None => self
                .conn()
                .execute("DELETE FROM app_setting WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    /// Textbausteine für Kommentare zu Eindrücken. Ohne eigene Liste die Vorgabe.
    pub fn snippets(&self) -> Result<Vec<String>, CoreError> {
        match self.setting(SETTING_SNIPPETS)? {
            Some(json) => serde_json::from_str(&json).map_err(|e| CoreError::Data(e.to_string())),
            None => Ok(DEFAULT_SNIPPETS.iter().map(|s| s.to_string()).collect()),
        }
    }

    /// Textbausteine speichern (leere und doppelte fallen weg). Eine leere Liste bleibt leer;
    /// `reset` stellt die Vorgabe wieder her.
    pub fn set_snippets(&mut self, list: &[String], reset: bool) -> Result<(), CoreError> {
        if reset {
            return self.set_setting(SETTING_SNIPPETS, None);
        }
        let mut clean: Vec<String> = Vec::new();
        for s in list {
            let s = s.trim();
            if s.chars().count() > MAX_SNIPPET_CHARS {
                return Err(CoreError::Data(format!(
                    "Textbaustein zu lang (höchstens {MAX_SNIPPET_CHARS} Zeichen): „{s}“"
                )));
            }
            if !s.is_empty() && !clean.iter().any(|c| c == s) {
                clean.push(s.to_string());
            }
        }
        let json = serde_json::to_string(&clean).map_err(|e| CoreError::Data(e.to_string()))?;
        self.set_setting(SETTING_SNIPPETS, Some(&json))
    }
}

/// Schlüssel der Textbausteine (JSON-Liste).
pub const SETTING_SNIPPETS: &str = "snippets";
const MAX_SNIPPET_CHARS: usize = 120;
/// Vorgabe, bis die Lehrkraft eine eigene Liste speichert.
const DEFAULT_SNIPPETS: &[&str] = &[
    "Hausaufgabe fehlt",
    "Material fehlt",
    "gute Beiträge",
    "bringt eigene Ideen ein",
    "arbeitet konzentriert",
    "hilft anderen",
    "abgelenkt",
    "nach Aufforderung",
];

#[cfg(test)]
mod tests {
    use crate::store::Store;

    #[test]
    fn farben_und_einstellungen_wandern_mit() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Store::open(&dir.path().join("a.db"), &[1; 32]).unwrap();
        let mut b = Store::open(&dir.path().join("b.db"), &[2; 32]).unwrap();
        a.set_subject_color("Deutsch", Some(3)).unwrap();
        a.set_subject_color("Geschichte", Some(5)).unwrap();
        a.set_setting(super::WEBUNTIS_LINK, Some("https://beispiel.invalid/ical"))
            .unwrap();
        let (ida, idb) = (a.device_id().unwrap(), b.device_id().unwrap());
        b.apply_changes(&a.export_changes(&idb).unwrap()).unwrap();
        assert_eq!(
            b.subject_colors().unwrap(),
            vec![("Deutsch".to_string(), 3), ("Geschichte".to_string(), 5)]
        );
        assert_eq!(
            b.setting(super::WEBUNTIS_LINK).unwrap().as_deref(),
            Some("https://beispiel.invalid/ical")
        );
        // Entfernen wandert als Löschung zurück
        b.set_subject_color("Geschichte", None).unwrap();
        a.apply_changes(&b.export_changes(&ida).unwrap()).unwrap();
        assert_eq!(a.subject_colors().unwrap().len(), 1);
        assert!(a.set_subject_color(" ", Some(1)).is_err());
    }

    #[test]
    fn stundenzeiten_speichern_und_zuruecksetzen() {
        use crate::calendar::{BellPeriod, BellSchedule};
        use time::macros::time;
        let dir = tempfile::tempdir().unwrap();
        let mut a = Store::open(&dir.path().join("a.db"), &[1; 32]).unwrap();
        assert_eq!(a.bell_schedule().unwrap(), BellSchedule::asgsg());
        let own = BellSchedule {
            periods: vec![
                BellPeriod {
                    number: 1,
                    start: time!(8:00),
                    end: time!(8:45),
                },
                BellPeriod {
                    number: 2,
                    start: time!(8:50),
                    end: time!(9:35),
                },
            ],
        };
        a.set_bell_schedule(Some(&own)).unwrap();
        assert_eq!(a.bell_schedule().unwrap(), own);
        assert_eq!(
            a.setting(super::BELL_SCHEDULE).unwrap().unwrap(),
            r#"[{"number":1,"start":"08:00","end":"08:45"},{"number":2,"start":"08:50","end":"09:35"}]"#
        );
        assert!(a
            .set_bell_schedule(Some(&BellSchedule { periods: vec![] }))
            .is_err());
        // Unlesbares (z. B. von Hand in der Datenbank geändert) fällt auf die Vorlage zurück
        a.set_setting(super::BELL_SCHEDULE, Some("kaputt")).unwrap();
        assert_eq!(a.bell_schedule().unwrap(), BellSchedule::asgsg());
        a.set_bell_schedule(None).unwrap();
        assert_eq!(a.setting(super::BELL_SCHEDULE).unwrap(), None);
    }

    #[test]
    fn textbausteine() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Store::open(&dir.path().join("a.db"), &[1; 32]).unwrap();
        assert!(a
            .snippets()
            .unwrap()
            .contains(&"Hausaufgabe fehlt".to_string()));
        a.set_snippets(
            &[" eins ".into(), "".into(), "eins".into(), "zwei".into()],
            false,
        )
        .unwrap();
        assert_eq!(a.snippets().unwrap(), vec!["eins", "zwei"]);
        a.set_snippets(&[], false).unwrap();
        assert!(a.snippets().unwrap().is_empty());
        a.set_snippets(&[], true).unwrap();
        assert_eq!(a.snippets().unwrap().len(), 8);
        assert!(a.set_snippets(&["x".repeat(121)], false).is_err());
    }
}
