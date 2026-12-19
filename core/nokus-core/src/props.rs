//! Eigenschaften mit erzeugten Eingaben (proptest), Property-Tests 19.12.2026
//! (`40 Planung/Prüfungen/property-tests-2026-12-19.md`).
//!
//! Ergänzt die von Hand vorgerechneten Beispiele in `grades.rs` und `testreihe.rs`, ersetzt sie
//! nicht: Hier steht, was für **jede** Eingabe gelten muss (Ergebnis im Bereich, Monotonie,
//! gültiger Vorschlag, lückenloser Schlüssel, eindeutige Kürzel, CSV ohne Formeln).
//! Mehr Fälle lokal: `PROPTEST_CASES=20000 cargo test -p nokus-core props`.
//! Gefundene Gegenbeispiele legt proptest in `proptest-regressions/` ab (nur erzeugte Werte,
//! keine Personendaten): mitcommitten, damit sie dauerhaft geprüft werden.

use std::collections::{BTreeMap, HashMap};

use proptest::prelude::*;
use uuid::Uuid;

use crate::grades::*;

const GRADES: [&str; 16] = [
    "1+", "1", "1-", "2+", "2", "2-", "3+", "3", "3-", "4+", "4", "4-", "5+", "5", "5-", "6",
];
const EPS: f64 = 1e-9;

/// Fallzahl je Gruppe; `PROPTEST_CASES` (gesetzt) gilt stattdessen für alle Gruppen.
fn cases(n: u32) -> ProptestConfig {
    let default = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_some() {
        default
    } else {
        ProptestConfig {
            cases: n,
            ..default
        }
    }
}

// ---------------------------------------------------------------- Notenbaum-Generator

#[derive(Debug, Clone)]
struct Leaf {
    weight: f64,
    drop_worst: bool,
    /// Index in `GRADES`; `None` = noch offen
    scores: Vec<Option<usize>>,
}

#[derive(Debug, Clone)]
enum Child {
    Leaf(Leaf),
    Group(f64, Vec<Leaf>),
}

fn weight() -> impl Strategy<Value = f64> {
    prop_oneof![Just(0.0), (1u32..=100).prop_map(f64::from), 0.0f64..100.0]
}

fn leaf() -> impl Strategy<Value = Leaf> {
    (
        weight(),
        any::<bool>(),
        prop::collection::vec(prop::option::weighted(0.85, 0usize..16), 0..5),
    )
        .prop_map(|(weight, drop_worst, scores)| Leaf {
            weight,
            drop_worst,
            scores,
        })
}

fn child() -> impl Strategy<Value = Child> {
    prop_oneof![
        3 => leaf().prop_map(Child::Leaf),
        1 => (weight(), prop::collection::vec(leaf(), 1..4))
            .prop_map(|(w, l)| Child::Group(w, l)),
    ]
}

/// Ein bis vier Bereiche auf oberster Ebene: Leistungsbereiche oder Gruppen davon.
fn tree() -> impl Strategy<Value = Vec<Child>> {
    prop::collection::vec(child(), 1..5)
}

/// Baum mit mindestens einer gesetzten Note (statt `prop_assume!`, das bei hohen Fallzahlen
/// ans Ablehnungslimit stößt).
fn tree_with_score() -> impl Strategy<Value = Vec<Child>> {
    (tree(), 0usize..16).prop_map(|(mut t, g)| {
        t.push(Child::Leaf(Leaf {
            weight: 50.0,
            drop_worst: false,
            scores: vec![Some(g)],
        }));
        t
    })
}

struct Built {
    nodes: Vec<Node>,
    assessments: Vec<Assessment>,
    scores: HashMap<Uuid, String>,
}

/// Baut Bereiche und Leistungen mit festen IDs. `reverse`: Positionen und Eingabereihenfolge
/// umgedreht (darf am Ergebnis nichts ändern).
fn build(t: &[Child], reverse: bool) -> Built {
    let mut next = 1u128;
    let mut id = move || {
        next += 1;
        Uuid::from_u128(next)
    };
    let pos = |i: usize, n: usize| if reverse { (n - i) as u32 } else { i as u32 };
    let mut b = Built {
        nodes: vec![],
        assessments: vec![],
        scores: HashMap::new(),
    };
    let add_leaf = |b: &mut Built, l: &Leaf, parent, position, id: &mut dyn FnMut() -> Uuid| {
        let nid = id();
        b.nodes.push(Node {
            id: nid,
            parent,
            label: format!("N{nid}"),
            weight: l.weight,
            method: if l.drop_worst {
                Method::MeanDropWorst
            } else {
                Method::Mean
            },
            kind: NodeKind::Assessments,
            locked: false,
            position,
        });
        for (i, s) in l.scores.iter().enumerate() {
            let aid = id();
            b.assessments.push(Assessment {
                id: aid,
                node: nid,
                label: format!("A{i}"),
                scale: Scale::GradesTendency,
                counts: true,
                position: pos(i, l.scores.len()),
            });
            if let Some(g) = s {
                b.scores.insert(aid, GRADES[*g].to_string());
            }
        }
    };
    for (i, c) in t.iter().enumerate() {
        match c {
            Child::Leaf(l) => add_leaf(&mut b, l, None, pos(i, t.len()), &mut id),
            Child::Group(w, leaves) => {
                let gid = id();
                b.nodes.push(Node {
                    id: gid,
                    parent: None,
                    label: format!("G{gid}"),
                    weight: *w,
                    method: Method::Mean,
                    kind: NodeKind::Group,
                    locked: false,
                    position: pos(i, t.len()),
                });
                for (j, l) in leaves.iter().enumerate() {
                    add_leaf(&mut b, l, Some(gid), pos(j, leaves.len()), &mut id);
                }
            }
        }
    }
    if reverse {
        b.nodes.reverse();
        b.assessments.reverse();
    }
    b
}

fn eval(t: &[Child], reverse: bool) -> Option<f64> {
    let b = build(t, reverse);
    let scores = b.scores;
    evaluate(
        &b.nodes,
        &b.assessments,
        &move |id| scores.get(&id).map(|s| (s.clone(), ScoreStatus::Value)),
        None,
        &GradingKey::deutsch_sek1(),
    )
    .value
}

fn leaves(t: &[Child]) -> impl Iterator<Item = &Leaf> {
    t.iter().flat_map(|c| match c {
        Child::Leaf(l) => std::slice::from_ref(l).iter(),
        Child::Group(_, ls) => ls.iter(),
    })
}

// ---------------------------------------------------------------- Notenbaum

proptest! {
    #![proptest_config(cases(1000))]

    /// Das Ergebnis liegt zwischen bester und schlechtester gesetzter Note (also in 1+ … 6).
    #[test]
    fn ergebnis_zwischen_bester_und_schlechtester_note(t in tree()) {
        let Some(v) = eval(&t, false) else { return Ok(()) };
        let vals: Vec<f64> = leaves(&t)
            .flat_map(|l| l.scores.iter().flatten())
            .map(|g| parse_tendency(GRADES[*g]).unwrap())
            .collect();
        let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        prop_assert!(v.is_finite());
        prop_assert!(v >= lo - EPS && v <= hi + EPS, "{v} nicht in [{lo}, {hi}]");
    }

    /// Eine bessere Einzelnote macht das Ergebnis nie schlechter, auch bei „schlechteste zählt
    /// nicht“.
    #[test]
    fn bessere_note_nie_schlechteres_ergebnis(
        t in tree_with_score(),
        pick in any::<prop::sample::Index>(),
        better in 0usize..16,
    ) {
        // alle gesetzten Noten als (Bereich, Leistung) durchnummerieren
        let slots: Vec<(usize, usize)> = leaves(&t)
            .enumerate()
            .flat_map(|(li, l)| {
                l.scores
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.is_some())
                    .map(move |(si, _)| (li, si))
            })
            .collect();
        let (li, si) = slots[pick.index(slots.len())];
        let mut t2 = t.clone();
        let leaf = t2
            .iter_mut()
            .flat_map(|c| match c {
                Child::Leaf(l) => std::slice::from_mut(l).iter_mut(),
                Child::Group(_, ls) => ls.iter_mut(),
            })
            .nth(li)
            .unwrap();
        let old = leaf.scores[si].unwrap();
        leaf.scores[si] = Some(old.saturating_sub(better));
        let (a, b) = (eval(&t, false), eval(&t2, false));
        prop_assert_eq!(a.is_some(), b.is_some());
        if let (Some(a), Some(b)) = (a, b) {
            prop_assert!(b <= a + EPS, "vorher {a}, nach Verbesserung {b}");
        }
    }
}

// ---------------------------------------------------------------- Vorschlag

proptest! {
    #![proptest_config(cases(1000))]

    /// Gültige Stufe (keine 6+), höchstens eine Drittelstufe daneben; ein Grenzfall nennt eine
    /// andere, benachbarte Stufe.
    #[test]
    fn vorschlag_tendenz_gueltig_und_naechstliegend(v in 2.0f64 / 3.0..=6.0) {
        let p = propose_tendency(v);
        let x = parse_tendency(&p.label).expect("gültige Stufe");
        prop_assert!((x - v).abs() <= 1.0 / 3.0 + EPS, "{v} → {}", p.label);
        if let Some(a) = &p.alternative {
            let y = parse_tendency(a).expect("gültige Alternative");
            prop_assert!(x != y && (x - y).abs() <= 2.0 / 3.0 + EPS, "{v}: {} / {a}", p.label);
        }
    }

    #[test]
    fn vorschlag_tendenz_monoton(a in 2.0f64 / 3.0..=6.0, b in 2.0f64 / 3.0..=6.0) {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let x = parse_tendency(&propose_tendency(lo).label).unwrap();
        let y = parse_tendency(&propose_tendency(hi).label).unwrap();
        prop_assert!(x <= y + EPS, "{lo} → {x}, {hi} → {y}");
    }

    /// Punkte 0–15, höchstens 0,5 daneben, monoton, Alternative ein Punkt daneben; Bayern rundet
    /// nie auf 1 Punkt auf (§ 29 Abs. 2 Satz 5 GSO).
    #[test]
    fn vorschlag_punkte(a in 2.0f64 / 3.0..=6.0, b in 2.0f64 / 3.0..=6.0) {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let pl: i64 = propose_points(lo).label.parse().unwrap();
        let ph: i64 = propose_points(hi).label.parse().unwrap();
        prop_assert!((0..=15).contains(&pl) && (0..=15).contains(&ph));
        prop_assert!(pl >= ph, "{lo} → {pl}, {hi} → {ph}");
        let exact = (17.0 - 3.0 * lo).clamp(0.0, 15.0);
        prop_assert!((pl as f64 - exact).abs() <= 0.5 + EPS);
        if let Some(alt) = propose_points(lo).alternative {
            let alt: i64 = alt.parse().unwrap();
            prop_assert!((alt - pl).abs() == 1 && (0..=15).contains(&alt));
        }
        let by: i64 = propose_points_by(lo).label.parse().unwrap();
        prop_assert!(by != 1 || exact >= 1.0 - 1e-9, "Bayern: keine Aufrundung auf 1 ({exact})");
    }
}

// ---------------------------------------------------------------- Eigener Notenschlüssel

/// Gültiger Schlüsseltext: Prozent (in Zehnteln) fallend, Noten nicht besser werdend, letzte
/// Zeile 0 %.
fn key_text() -> impl Strategy<Value = String> {
    prop::collection::btree_map(1u32..1000, 0usize..16, 0..10).prop_map(|steps| {
        let mut rows: Vec<(f64, usize)> = steps
            .into_iter()
            .rev()
            .map(|(p, g)| (f64::from(p) / 10.0, g))
            .collect();
        let mut worst = 0;
        for r in rows.iter_mut() {
            r.1 = r.1.max(worst);
            worst = r.1;
        }
        rows.push((0.0, 15));
        rows.iter()
            .map(|(p, g)| format!("{} % {}\n", format!("{p}").replace('.', ","), GRADES[*g]))
            .collect()
    })
}

proptest! {
    /// Vorschau (`parse_lenient`), Speichern (`parse`) und Anzeige (`to_text`) passen zusammen;
    /// jede Prozentzahl bekommt eine Note aus dem Schlüssel, mehr Prozent nie eine schlechtere.
    #[test]
    fn eigener_schluessel(text in key_text(), a in 0.0f64..=100.0, b in 0.0f64..=100.0) {
        let key = GradingKey::parse(&text).expect("gültiger Schlüssel");
        prop_assert_eq!(&GradingKey::parse_lenient(&text), &key.thresholds);
        let again = GradingKey::parse(&key.to_text()).expect("to_text lesbar");
        prop_assert_eq!(again.thresholds.len(), key.thresholds.len());
        for (x, y) in again.thresholds.iter().zip(&key.thresholds) {
            prop_assert!((x.0 - y.0).abs() < EPS && (x.1 - y.1).abs() < EPS, "{x:?} ≠ {y:?}");
        }
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let (glo, ghi) = (key.grade_for(lo), key.grade_for(hi));
        prop_assert!(key.thresholds.iter().any(|t| t.1 == glo), "Lücke bei {lo} %");
        prop_assert!(ghi <= glo + EPS, "{lo} % → {glo}, {hi} % → {ghi}");
    }
}

// ---------------------------------------------------------------- Kürzel

proptest! {
    /// Jedes Kürzel, das `code_of` schreibt, liest `number_of` zurück (bis 19.12.2026 nicht ab
    /// K1000).
    #[test]
    fn kuerzel_rundweg(n in 1u32..1_000_000) {
        let code = crate::codes::code_of(n);
        prop_assert_eq!(crate::codes::number_of(&code), Some(n), "{}", code);
    }
}

#[derive(Debug, Clone)]
enum Op {
    Add(u8),
    Remove(prop::sample::Index),
    Assign,
    Import(Vec<(prop::sample::Index, u32)>),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        2 => (0u8..30).prop_map(Op::Add),
        1 => any::<prop::sample::Index>().prop_map(Op::Remove),
        2 => Just(Op::Assign),
        1 => prop::collection::vec((any::<prop::sample::Index>(), 1u32..15), 1..4)
            .prop_map(Op::Import),
    ]
}

proptest! {
    // SQLCipher je Fall (etwa 1 s je Abfolge): wenige Fälle, dafür lange Abfolgen
    #![proptest_config(cases(20))]

    /// Nach beliebigen Schritten (aufnehmen, löschen, vergeben, Liste übernehmen) hängt keine
    /// Nummer an zwei Mitgliedschaften, und eine einmal vergebene Nummer kommt nie an eine
    /// andere Person. Prüft ein Gerät; das Zusammenführen zweier Geräte ist nicht abgedeckt.
    #[test]
    fn kuerzel_nie_doppelt_nie_neu(ops in prop::collection::vec(op(), 1..25)) {
        use crate::setup::ImportPerson;
        use time::macros::date;
        let today = date!(2026 - 11 - 01);
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::Store::open(&dir.path().join("t.db"), &[9; 32]).unwrap();
        let y = s
            .create_school_year("2026/27", date!(2026 - 08 - 01), date!(2027 - 07 - 31), "NRW")
            .unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap().id;
        let mut owner: BTreeMap<u32, Uuid> = BTreeMap::new(); // Nummer → erste Person
        for op in ops {
            match op {
                Op::Add(k) => {
                    let p = ImportPerson {
                        last_name: format!("Nach{k}"),
                        first_name: format!("Vor{k}"),
                        gender: String::new(),
                        source_ref: String::new(),
                    };
                    s.add_people(c, &[p], date!(2026 - 09 - 01)).unwrap();
                }
                Op::Remove(i) => {
                    let l = s.course_codes(c, today).unwrap();
                    if !l.entries.is_empty() {
                        let p = l.entries[i.index(l.entries.len())].person;
                        s.conn()
                            .execute("DELETE FROM membership WHERE person = ?1", [p.to_string()])
                            .unwrap();
                    }
                }
                Op::Assign => {
                    s.assign_codes(c, today).unwrap();
                }
                Op::Import(rows) => {
                    let l = s.course_codes(c, today).unwrap();
                    if l.entries.is_empty() {
                        continue;
                    }
                    let text: String = rows
                        .iter()
                        .map(|(i, n)| {
                            let e = &l.entries[i.index(l.entries.len())];
                            format!("K{n:02} {}, {}\n", e.last_name, e.first_name)
                        })
                        .collect();
                    s.apply_code_import(c, &text, today).unwrap();
                }
            }
            let l = s.course_codes(c, today).unwrap();
            let mut seen = BTreeMap::new();
            for e in &l.entries {
                if let Some(n) = crate::codes::number_of(&e.code) {
                    prop_assert!(seen.insert(n, e.membership).is_none(), "Nummer {n} doppelt");
                    let first = *owner.entry(n).or_insert(e.person);
                    prop_assert_eq!(first, e.person, "Nummer {} neu vergeben", n);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- CSV-Formelschutz

proptest! {
    #![proptest_config(cases(2000))]

    /// Zurückgelesen bleibt der Inhalt (nur Apostrophe eingefügt), und mit Komma oder Tab als
    /// Trenner oder zeilenweise gelesen beginnt kein Teil mit einem Formelzeichen. Der kleine
    /// Zeichenvorrat trifft die kritischen Kombinationen oft.
    #[test]
    fn csv_feld_ohne_formel_in_keinem_teil(v in "[a-z=+\\-@ ,;\t\n\r\"\u{200B}\u{FEFF}]{0,12}") {
        let f = crate::archive::csv_field(&v);
        let inner = match f.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
            Some(x) if f.len() >= 2 => x.replace("\"\"", "\""),
            _ => f.clone(),
        };
        prop_assert_eq!(inner.replace('\'', ""), v.replace('\'', ""));
        for sep in [',', '\t', '\n', '\r'] {
            for part in f.split(sep) {
                let p = part.trim_start_matches(|c: char| c == '"' || crate::archive::csv_blank(c));
                prop_assert!(!p.starts_with(['=', '+', '-', '@']), "Trenner {sep:?}: {v:?} → {f:?}");
            }
        }
    }
}
