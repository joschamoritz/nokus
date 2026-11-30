//! Einstellungen, die zwischen iPad und PC abgeglichen werden: Fächerfarben und einfache
//! Schlüssel-Wert-Einträge (z. B. der WebUntis-Kalenderlink). Beides liegt in der
//! verschlüsselten Datenbank und wandert nur verschlüsselt zum anderen Gerät.

use rusqlite::{params, OptionalExtension};

use crate::store::Store;
use crate::CoreError;

/// Schlüssel des WebUntis-Kalenderlinks.
pub const WEBUNTIS_LINK: &str = "webuntis_link";

impl Store {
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
}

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
}
