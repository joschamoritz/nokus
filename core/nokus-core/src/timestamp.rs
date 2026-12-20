//! Zeitpunkte in der Datenbank (Datenbankprüfung 19.12.2026, M6): immer UTC im Standardformat
//! RFC 3339 mit fester Länge, z. B. `2026-12-07T08:41:04.450Z`. So lesen Fremdwerkzeuge sie
//! ohne NoKuS („Datei vor App“), und als Text sortiert stimmt die Reihenfolge.
//!
//! Bis Fassung 27 stand dort die Textform der Rust-Bibliothek `time`, etwa
//! `2026-12-07 8:41:04.45 +00:00:00`: Stunde ohne führende Null und wechselnd viele
//! Nachkommastellen. Als Text verglichen kam „13:00“ dann vor „8:00“. Migration 28 schreibt alte
//! Werte um; Werte, die noch von einem Gerät mit älterer Fassung kommen, bringt der Abgleich beim
//! Übernehmen ins neue Format ([`normalize_row`]).

use serde_json::{Map, Value};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

/// Abgeglichene Spalten mit einem Zeitpunkt: (Tabelle, Spalte). Dazu kommt `closing_mark.value`
/// bei `kind = 'noten42_filled'` (siehe [`normalize_row`]).
pub(crate) const SYNCED_COLUMNS: &[(&str, &str)] = &[
    ("person", "created_at"),
    ("timetable_version", "imported_at"),
    ("impression", "set_at"),
    ("sync_dismissed", "dismissed_at"),
    ("set_grade", "set_at"),
    ("set_part_grade", "set_at"),
    ("year_grade", "set_at"),
];

/// Art des Merkers „Noten42 gefüllt“; sein Wert ist ein Zeitpunkt.
pub(crate) const NOTEN42_FILLED: &str = "noten42_filled";

/// Jetzt, als Zeitpunkt für die Datenbank.
pub(crate) fn now() -> String {
    format(OffsetDateTime::now_utc())
}

/// `t` in UTC, RFC 3339, auf Millisekunden, immer 24 Zeichen.
pub(crate) fn format(t: OffsetDateTime) -> String {
    // `to_offset` bräche ab, wenn die Umrechnung über das Jahr 9999 oder unter −9999 fiele
    // (Fuzzing 20.12.2026). `parse` lässt solche Werte nicht durch; hier nur zur Sicherheit.
    let Some(t) = t.checked_to_offset(UtcOffset::UTC) else {
        return t.to_string();
    };
    let fmt =
        format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");
    t.format(fmt).unwrap_or_else(|_| t.to_string())
}

/// Liest einen gespeicherten Zeitpunkt im alten oder neuen Format.
pub(crate) fn parse(stored: &str) -> Option<OffsetDateTime> {
    // Alte Textform von `time`: Stunde ohne führende Null, Nachkommastellen beliebig lang
    let old = format_description!(
        "[year]-[month]-[day] [hour padding:none]:[minute]:[second].[subsecond] [offset_hour sign:mandatory]:[offset_minute]:[offset_second]"
    );
    OffsetDateTime::parse(stored, old)
        .or_else(|_| OffsetDateTime::parse(stored, &Rfc3339))
        .ok()
        // In UTC nicht darstellbar (z. B. „9999-12-31 23:00 -05:00“): gilt als unlesbar und bleibt
        // beim Angleichen stehen. Sonst brach `format` beim Übernehmen eines Pakets und in
        // Migration 28 ab (Fuzzing 20.12.2026).
        .filter(|t| t.checked_to_offset(UtcOffset::UTC).is_some())
}

/// Ein gespeicherter Zeitpunkt im neuen Format; Unlesbares bleibt, wie es ist.
pub(crate) fn normalize(stored: &str) -> String {
    parse(stored)
        .map(format)
        .unwrap_or_else(|| stored.to_string())
}

/// Ob Zeilen dieser Tabelle Zeitpunkte enthalten können.
pub(crate) fn has_timestamps(table: &str) -> bool {
    table == "closing_mark" || SYNCED_COLUMNS.iter().any(|(t, _)| *t == table)
}

/// Bringt die Zeitpunkte einer empfangenen Zeile ins neue Format. Rückgabe: ob sich etwas
/// geändert hat.
pub(crate) fn normalize_row(table: &str, data: &mut Map<String, Value>) -> bool {
    let mut cols: Vec<&str> = SYNCED_COLUMNS
        .iter()
        .filter(|(t, _)| *t == table)
        .map(|(_, c)| *c)
        .collect();
    if table == "closing_mark" && data.get("kind").and_then(Value::as_str) == Some(NOTEN42_FILLED) {
        cols.push("value");
    }
    let mut changed = false;
    for c in cols {
        if let Some(Value::String(s)) = data.get_mut(c) {
            let n = normalize(s);
            if n != *s {
                *s = n;
                changed = true;
            }
        }
    }
    changed
}

/// SQL-Funktion `nokus_ts(x)` für Migration 28: `normalize`, `NULL` bleibt `NULL`.
pub(crate) fn register(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        "nokus_ts",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|s| normalize(&s))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn feste_laenge_und_utc() {
        let t = datetime!(2026-12-07 08:41:04.45 +01:00);
        assert_eq!(format(t), "2026-12-07T07:41:04.450Z");
        let n = now();
        assert_eq!(n.len(), 24);
        assert!(n.ends_with('Z'));
        assert_eq!(&n[10..11], "T");
    }

    #[test]
    fn alte_werte_werden_umgeschrieben() {
        assert_eq!(
            normalize("2026-12-14 8:24:31.1039419 +00:00:00"),
            "2026-12-14T08:24:31.103Z"
        );
        assert_eq!(
            normalize("2026-12-14 13:05:00.5 +00:00:00"),
            "2026-12-14T13:05:00.500Z"
        );
        assert_eq!(
            normalize("2026-12-14 0:00:00.0 +00:00:00"),
            "2026-12-14T00:00:00.000Z"
        );
        // Neues Format bleibt gleich, anderes RFC 3339 wird angeglichen
        assert_eq!(
            normalize("2026-12-14T08:24:31.103Z"),
            "2026-12-14T08:24:31.103Z"
        );
        assert_eq!(
            normalize("2026-12-14T09:24:31+01:00"),
            "2026-12-14T08:24:31.000Z"
        );
        // Unlesbares bleibt stehen
        assert_eq!(normalize(""), "");
        assert_eq!(normalize("kaputt"), "kaputt");
    }

    /// Der Grund für M6: Als Text verglichen stimmt die Reihenfolge erst im neuen Format.
    #[test]
    fn als_text_sortiert_stimmt_die_reihenfolge() {
        let morgens = "2026-12-14 8:00:00.0 +00:00:00";
        let mittags = "2026-12-14 13:00:00.0 +00:00:00";
        assert!(mittags < morgens, "altes Format sortiert falsch");
        assert!(normalize(mittags) > normalize(morgens));
    }

    #[test]
    fn zeile_aus_aelterer_fassung() {
        let mut d = Map::new();
        d.insert("set_at".into(), "2026-12-14 8:24:31.1 +00:00:00".into());
        d.insert("value".into(), "2-".into());
        assert!(normalize_row("set_grade", &mut d));
        assert_eq!(d["set_at"], "2026-12-14T08:24:31.100Z");
        assert_eq!(d["value"], "2-");
        assert!(
            !normalize_row("set_grade", &mut d),
            "zweites Mal ändert nichts"
        );

        let mut m = Map::new();
        m.insert("kind".into(), NOTEN42_FILLED.into());
        m.insert("value".into(), "2026-12-14 8:24:31.1 +00:00:00".into());
        assert!(normalize_row("closing_mark", &mut m));
        let mut other = Map::new();
        other.insert("kind".into(), "seen".into());
        other.insert("value".into(), "2026-12-14 8:24:31.1 +00:00:00".into());
        assert!(!normalize_row("closing_mark", &mut other));
    }

    #[test]
    fn zeitpunkt_am_rand_des_wertebereichs_bleibt_stehen() {
        // Fuzzing 20.12.2026: Die Umrechnung nach UTC fiel aus dem Wertebereich von `time`, und
        // `to_offset` brach ab. Erreichbar über ein Abgleichpaket (`normalize_row`) und über
        // Migration 28 beim Öffnen oder Wiederherstellen einer älteren Datenbank.
        for s in [
            "9999-12-31 23:00:00.0 -05:00:00",
            "9999-12-31T23:00:00.000-05:00",
            "-9999-01-01 0:00:00.0 +05:00:00",
        ] {
            assert_eq!(parse(s), None, "{s}");
            assert_eq!(normalize(s), s);
            let mut d = Map::new();
            d.insert("set_at".into(), s.into());
            assert!(!normalize_row("set_grade", &mut d));
            assert_eq!(d["set_at"], s);
        }
        // knapp innerhalb bleibt lesbar
        assert_eq!(
            normalize("9999-12-31 18:59:59.0 -05:00:00"),
            "9999-12-31T23:59:59.000Z"
        );
    }
}
