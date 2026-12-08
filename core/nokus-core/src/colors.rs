//! Farben im Notenbuch: ein Bereich (z. B. „Klassenarbeiten“) kann eine Farbe als Vorgabe haben,
//! jede Leistung eine eigene. Die Spalte zeigt ihre eigene Farbe, sonst die des nächsten Bereichs
//! darüber. Gespeichert wird der Index der Palette (wie bei den Fächerfarben), -1 heißt keine.
//! Farben sind reine Darstellung: Sie ändern keine Rechnung.

use std::collections::HashMap;

use rusqlite::params;
use uuid::Uuid;

use crate::error::CoreError;
use crate::grades::{Assessment, Node};
use crate::store::Store;

/// So viele Farben hat die Palette (PC: `PALETTE`, iPad: `SubjectPalette`).
pub const PALETTE_SIZE: i64 = 8;

/// Eigene Farben, geerbte Farbe je Spalte.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct BookColors {
    /// eigene Farbe je Bereich
    pub nodes: Vec<(Uuid, i64)>,
    /// eigene Farbe je Leistung
    pub assessments: Vec<(Uuid, i64)>,
    /// angezeigte Farbe je Leistung (eigene, sonst vom Bereich geerbt)
    pub columns: Vec<(Uuid, i64)>,
}

fn check(color: Option<i64>) -> Result<i64, CoreError> {
    match color {
        None => Ok(-1),
        Some(c) if (0..PALETTE_SIZE).contains(&c) => Ok(c),
        Some(c) => Err(CoreError::Data(format!("Farbe {c} gibt es nicht."))),
    }
}

/// Farbe eines Bereichs oder, wenn er keine hat, des nächsten darüber.
fn inherited(node: Uuid, nodes: &[Node], own: &HashMap<Uuid, i64>) -> Option<i64> {
    let mut cur = Some(node);
    let mut guard = 0;
    while let Some(id) = cur {
        if let Some(c) = own.get(&id) {
            return Some(*c);
        }
        cur = nodes.iter().find(|n| n.id == id).and_then(|n| n.parent);
        guard += 1;
        if guard > 32 {
            break;
        }
    }
    None
}

impl Store {
    pub(crate) fn book_colors(
        &self,
        nodes: &[Node],
        assessments: &[(Assessment, time::Date)],
    ) -> Result<BookColors, CoreError> {
        let mut own_nodes = HashMap::new();
        for n in nodes {
            let c: i64 = self.conn().query_row(
                "SELECT color FROM grade_node WHERE id = ?1",
                [n.id.to_string()],
                |r| r.get(0),
            )?;
            if c >= 0 {
                own_nodes.insert(n.id, c);
            }
        }
        let mut out = BookColors::default();
        for (a, _) in assessments {
            let c: i64 = self.conn().query_row(
                "SELECT color FROM assessment WHERE id = ?1",
                [a.id.to_string()],
                |r| r.get(0),
            )?;
            if c >= 0 {
                out.assessments.push((a.id, c));
            }
            let shown = if c >= 0 {
                Some(c)
            } else {
                inherited(a.node, nodes, &own_nodes)
            };
            if let Some(s) = shown {
                out.columns.push((a.id, s));
            }
        }
        let mut list: Vec<(Uuid, i64)> = own_nodes.into_iter().collect();
        list.sort();
        out.nodes = list;
        Ok(out)
    }

    /// Farbe einer Leistung setzen (`None` = keine, dann gilt die des Bereichs).
    pub fn set_assessment_color(&mut self, id: Uuid, color: Option<i64>) -> Result<(), CoreError> {
        let c = check(color)?;
        let n = self.conn().execute(
            "UPDATE assessment SET color = ?2 WHERE id = ?1",
            params![id.to_string(), c],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Leistung nicht gefunden.".into()));
        }
        Ok(())
    }

    /// Farbe eines Bereichs setzen (Vorgabe für alle Leistungen darin ohne eigene Farbe).
    pub fn set_node_color(&mut self, id: Uuid, color: Option<i64>) -> Result<(), CoreError> {
        let c = check(color)?;
        let n = self.conn().execute(
            "UPDATE grade_node SET color = ?2 WHERE id = ?1",
            params![id.to_string(), c],
        )?;
        if n == 0 {
            return Err(CoreError::Data("Bereich nicht gefunden.".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::grades::{NodeKind, Scale};
    use crate::store::Store;
    use time::macros::date;

    #[test]
    fn farben_erben_vom_bereich() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[7; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        let today = date!(2026 - 12 - 08);
        let b = s.gradebook(c.id, 1, 0, today).unwrap();
        let node = b
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .clone();
        let ka1 = s
            .add_assessment(
                node.id,
                "KA 1",
                date!(2026 - 10 - 01),
                Scale::GradesTendency,
            )
            .unwrap();
        let ka2 = s
            .add_assessment(
                node.id,
                "KA 2",
                date!(2026 - 11 - 01),
                Scale::GradesTendency,
            )
            .unwrap();
        assert!(s
            .gradebook(c.id, 1, 0, today)
            .unwrap()
            .colors
            .columns
            .is_empty());

        // Bereich rot (Index 2): beide Spalten erben
        let top = node.parent.unwrap_or(node.id);
        s.set_node_color(top, Some(2)).unwrap();
        let col = s.gradebook(c.id, 1, 0, today).unwrap().colors;
        assert_eq!(col.columns, vec![(ka1, 2), (ka2, 2)]);
        assert_eq!(col.nodes, vec![(top, 2)]);

        // Eigene Farbe gewinnt, None nimmt sie wieder weg
        s.set_assessment_color(ka2, Some(4)).unwrap();
        let col = s.gradebook(c.id, 1, 0, today).unwrap().colors;
        assert_eq!(col.columns, vec![(ka1, 2), (ka2, 4)]);
        assert_eq!(col.assessments, vec![(ka2, 4)]);
        s.set_assessment_color(ka2, None).unwrap();
        s.set_node_color(top, None).unwrap();
        assert!(s
            .gradebook(c.id, 1, 0, today)
            .unwrap()
            .colors
            .columns
            .is_empty());

        assert!(s.set_assessment_color(ka1, Some(8)).is_err());
        assert!(s.set_node_color(ka1, Some(1)).is_err());
    }
}
