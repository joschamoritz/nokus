//! Unterschiedsanalyse für Noten42-Dateien (Testrunde für K1, K2, KG, Note, Fehl2, uFehl).
//!
//! `cargo run --example n42_vergleich -- <ausgang.not> <geaendert.not> [Kursbezeichnung]`
//!
//! Vergleicht nur den Bereich um die Kursbezeichnung des eigenen Kurses und gibt je Abweichung
//! laufende Nummer der Person, Offset und die beiden Bytes aus. **Keine Namen, keine Kennungen,
//! keine Geburtsdaten.** Ohne Kursbezeichnung nimmt das Werkzeug den Kurs, den alle Personen der
//! Datei gemeinsam haben. Die Dateien bleiben unverändert und gehören nie ins Repository.

use std::collections::BTreeMap;

use nokus_core::noten42::{compare_fields, parse};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(a), Some(b)) = (args.get(1), args.get(2)) else {
        eprintln!("Aufruf: n42_vergleich <ausgang.not> <geaendert.not> [Kursbezeichnung]");
        std::process::exit(2);
    };
    let before = std::fs::read(a).expect("Ausgangsdatei nicht lesbar");
    let after = std::fs::read(b).expect("geänderte Datei nicht lesbar");
    let course = match args.get(3) {
        Some(c) => c.clone(),
        None => match parse(&before).ok().and_then(|f| f.own_course) {
            Some(c) => c,
            None => {
                eprintln!("Kein gemeinsamer Kurs gefunden; bitte Kursbezeichnung angeben.");
                std::process::exit(2);
            }
        },
    };
    let diffs = match compare_fields(&before, &after, &course) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!("Kurs {course}: {} abweichende Bytes", diffs.len());
    println!("Person  Offset  vorher  nachher");
    for d in &diffs {
        println!(
            "{:>6}  {:>6}  {:>6}  {:>7}",
            d.person, d.offset, d.before, d.after
        );
    }
    // Zusammenfassung je Offset: welche Stelle hat sich bei wie vielen Personen geändert?
    let mut by_offset: BTreeMap<isize, usize> = BTreeMap::new();
    for d in &diffs {
        *by_offset.entry(d.offset).or_default() += 1;
    }
    println!("\nOffset  Personen");
    for (off, n) in by_offset {
        println!("{off:>6}  {n:>8}");
    }
    println!(
        "\nNotencode = 17 − Punkte (0 = leer). Bekannt: Fehl −77, uFehl −75, So1 −70, So2 −60, SoG −50, K1 −40, K2 −30, KG −20, Fehl1 +33, Fehl2 +34, uFehl1 +36, uFehl2 +37."
    );
}
