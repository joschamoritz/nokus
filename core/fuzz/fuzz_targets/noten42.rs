//! Noten42-Dateien (`noten42`): Lesen, Werte auslesen, Kopie füllen, Unterschiede vergleichen.
//! Gesucht: Abstürze, Endlosschleifen, Überläufe, übermäßiger Speicher. Inhaltlich richtige
//! Ergebnisse prüft das nicht.
#![no_main]

use std::collections::BTreeMap;

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use nokus_core::noten42::{self, N42Values};

#[derive(Debug, Arbitrary)]
struct Fill {
    id: u32,
    so1: Option<u8>,
    so2: Option<u8>,
    sog: Option<u8>,
    k1: Option<u8>,
    k2: Option<u8>,
    kg: Option<u8>,
    fehl1: Option<u8>,
    fehl: Option<u8>,
}

fuzz_target!(
    init: {
        // Startkorpus: nur erfundene Personen aus `noten42::fixture` (keine echten .not-Dateien)
        let files = [
            noten42::fixture(&[
                ("Muster", "Anna", 4, 101, &["GE-ZK2"]),
                ("Beispiel", "Ben", 3, 102, &["GE-ZK2", "D-GK2"]),
                ("Probe", "Clara", 4, 103, &["GE-ZK2", "IF-GK1 k"]),
            ]),
            noten42::fixture(&[("Einzel", "Eva", 0, 7, &["SP-3GK"])]),
        ];
        for (i, f) in files.iter().enumerate() {
            for (j, ctl) in [[0u8; 64], [0x5au8; 64], [0x03u8; 64]].iter().enumerate() {
                nokus_fuzz::seed("noten42", &format!("seed-{i}-{j}"), &[&ctl[..], f].concat());
            }
        }
    },
   |data: &[u8]| {
    // Erste Bytes steuern Kurswahl und Füllwerte, der Rest ist die Datei.
    let split = data.len().min(64);
    let (ctl, file) = data.split_at(split);
    let mut u = Unstructured::new(ctl);

    let parsed = noten42::parse(file);
    // Kurs aus der Datei (wie in der App) oder frei gewählt
    let course: String = match &parsed {
        Ok(f) if !f.courses.is_empty() => {
            let i = u.int_in_range(0..=f.courses.len() - 1).unwrap_or(0);
            f.courses[i].0.clone()
        }
        _ => String::arbitrary(&mut u).unwrap_or_default(),
    };
    if let Ok(f) = &parsed {
        for s in &f.students {
            let _ = noten42::read_values(file, &course, s.internal_id);
        }
    }
    let _ = noten42::read_values(file, &course, u32::arbitrary(&mut u).unwrap_or(0));

    let mut values = BTreeMap::new();
    let fills: Vec<Fill> = Vec::arbitrary(&mut u).unwrap_or_default();
    let ids: Vec<u32> = parsed
        .as_ref()
        .map(|f| f.students.iter().map(|s| s.internal_id).collect())
        .unwrap_or_default();
    for (n, f) in fills.into_iter().enumerate() {
        // meist echte Kennungen aus der Datei, damit `fill` wirklich schreibt
        let id = if !ids.is_empty() && n % 4 != 3 {
            ids[(f.id as usize) % ids.len()]
        } else {
            f.id
        };
        values.insert(
            id,
            N42Values {
                so1: f.so1,
                so2: f.so2,
                sog: f.sog,
                k1: f.k1,
                k2: f.k2,
                kg: f.kg,
                fehl1: f.fehl1,
                fehl: f.fehl,
            },
        );
    }
    if let Ok((out, _)) = noten42::fill(file, &course, &values) {
        assert_eq!(out.len(), file.len(), "fill ändert die Dateilänge");
        let _ = noten42::parse(&out);
        let _ = noten42::compare_fields(file, &out, &course);
    }
    let _ = noten42::compare_fields(file, file, &course);
});
