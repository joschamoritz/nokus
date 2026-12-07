//! Testreihe Notenberechnung (`40 Planung/v0.1 Umfang.md`, Abschnitt 4) – Abnahme über den
//! ganzen Weg: Stunden aus dem Stundenplan, Eindrücke an bestimmten Tagen, Leistungen mit Datum,
//! Quartale, gesetzte Noten, Jahresnote und Noten42-Kopie.
//!
//! Die Fälle bilden die Lerngruppen der Lehrkraft nach (9b Deutsch, 8a Geschichte, Q1 Deutsch GK,
//! Q2 Geschichte Zusatzkurs), **alle Namen und Werte sind erfunden**. Jede erwartete Note ist im
//! Kommentar von Hand vorgerechnet (Notenwert: 1+ = 0,67 · 2− = 2,33 · Punkte p = (17 − p) / 3),
//! damit der Test nicht nur den Code mit sich selbst vergleicht.
//!
//! Noch offen: Fall 6 mit **echten TeacherTool-Ergebnissen** vergleichen – dafür braucht es
//! Werte der Lehrkraft (Eindrücke und TeacherTool-Note je Person, ohne Namen).

use time::macros::{date, time};
use time::{Date, Weekday};
use uuid::Uuid;

use crate::calendar::WeekPattern;
use crate::grades::{Curve, Method, Scale, ScoreStatus, Template};
use crate::schedule::Slot;
use crate::setup::{ImportPerson, SchoolYear};
use crate::{noten42, Store};

const MINUS: &str = "\u{2212}";

fn approx(a: f64, b: f64) {
    assert!((a - b).abs() < 0.001, "{a} ≠ {b}");
}

/// Schuljahr 2026/27 mit Halbjahren und Quartalsgrenzen (13.11. / 16.04. = letzter Tag des
/// ersten bzw. dritten Quartals), dazu eine Lerngruppe mit einer Doppelstunde freitags.
struct Fall {
    _dir: tempfile::TempDir,
    s: Store,
    course: Uuid,
}

fn fall(label: &str, names: &[(&str, &str, &str)]) -> (Fall, Vec<Uuid>) {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(&dir.path().join("t.db"), &[5; 32]).unwrap();
    let y: SchoolYear = s
        .create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "NRW",
        )
        .unwrap();
    s.set_periods(
        y.id,
        None,
        [
            (date!(2026 - 08 - 01), date!(2027 - 01 - 31)),
            (date!(2027 - 02 - 01), date!(2027 - 07 - 31)),
        ],
        Some([date!(2026 - 11 - 13), date!(2027 - 04 - 16)]),
    )
    .unwrap();
    let c = s.create_course(y.id, label, "", "", "").unwrap();
    let people: Vec<ImportPerson> = names
        .iter()
        .map(|(l, f, r)| ImportPerson {
            last_name: (*l).into(),
            first_name: (*f).into(),
            gender: String::new(),
            source_ref: (*r).into(),
        })
        .collect();
    s.add_people(c.id, &people, date!(2026 - 08 - 20)).unwrap();
    let slot = Slot {
        id: Uuid::now_v7(),
        course_id: c.id,
        weekday: Weekday::Friday,
        start: time!(9:45),
        end: time!(11:15),
        periods: vec![3, 4],
        pattern: WeekPattern::All,
        room: "A1".into(),
    };
    s.save_timetable(y.id, date!(2026 - 09 - 01), &[slot], "test")
        .unwrap();
    s.apply_schedule(&y, date!(2026 - 09 - 01)).unwrap();
    let members = s.members(c.id, date!(2026 - 09 - 01)).unwrap();
    let ids = names
        .iter()
        .map(|(_, f, _)| {
            members
                .iter()
                .find(|m| m.first_name == *f)
                .unwrap()
                .person_id
        })
        .collect();
    (
        Fall {
            _dir: dir,
            s,
            course: c.id,
        },
        ids,
    )
}

impl Fall {
    fn lesson(&self, day: Date) -> Uuid {
        self.s
            .lessons_on(day)
            .unwrap()
            .into_iter()
            .find(|l| l.course_id == self.course)
            .unwrap_or_else(|| panic!("keine Stunde am {day}"))
            .id
    }
    /// Eindrücke an aufeinanderfolgenden Tagen (chronologisch)
    fn impressions(&mut self, person: Uuid, days: &[Date], symbols: &[&str]) {
        assert_eq!(days.len(), symbols.len());
        for (d, v) in days.iter().zip(symbols) {
            let l = self.lesson(*d);
            self.s.set_impression(l, person, Some(v), None).unwrap();
        }
    }
    fn node(&mut self, half: u8, label: &str) -> Uuid {
        self.s
            .gradebook(self.course, half, 0, date!(2026 - 09 - 01))
            .unwrap()
            .nodes
            .iter()
            .find(|n| n.label == label)
            .unwrap_or_else(|| panic!("Knoten {label} fehlt"))
            .id
    }
    fn assessment(&mut self, half: u8, node: &str, label: &str, day: Date, scale: Scale) -> Uuid {
        let n = self.node(half, node);
        self.s.add_assessment(n, label, day, scale).unwrap()
    }
    fn score(&mut self, a: Uuid, person: Uuid, raw: &str) {
        self.s
            .set_score(a, person, raw, ScoreStatus::Value)
            .unwrap();
    }
    /// Wert und Vorschlag einer Person (`part` 0 = Halbjahr, 1/2 = Quartal)
    fn result(
        &mut self,
        half: u8,
        part: u8,
        today: Date,
        person: Uuid,
    ) -> (f64, String, Option<String>, bool) {
        let b = self.s.gradebook(self.course, half, part, today).unwrap();
        let r = b.rows.iter().find(|r| r.person_id == person).unwrap();
        let p = r.proposal.clone().expect("Vorschlag");
        (
            r.evaluation.value.unwrap(),
            p.label,
            p.alternative,
            r.evaluation.uncertain,
        )
    }
}

// Freitage im 1. Halbjahr 2026/27
const F: [Date; 16] = [
    date!(2026 - 09 - 04),
    date!(2026 - 09 - 11),
    date!(2026 - 09 - 18),
    date!(2026 - 09 - 25),
    date!(2026 - 10 - 02),
    date!(2026 - 10 - 09),
    date!(2026 - 10 - 16),
    date!(2026 - 10 - 23),
    date!(2026 - 10 - 30),
    date!(2026 - 11 - 06),
    date!(2026 - 11 - 20), // 2. Quartal
    date!(2026 - 11 - 27),
    date!(2026 - 12 - 04),
    date!(2026 - 12 - 11),
    date!(2026 - 12 - 18),
    date!(2027 - 01 - 15),
];
const HALBJAHRESENDE: Date = date!(2027 - 01 - 20);

/// Fall 1 · Deutsch Sek I (9b): 2 KA (KA 1 in Prozent), SoMi mit Eindrücken und Abgaben,
/// ein Nachschreiber, Quartalsstand, Grenzfall, unsicher bei wenigen Eindrücken, Kennlinie
/// „wie TeacherTool“ (Fall 6).
#[test]
fn fall_1_deutsch_sek1_9b() {
    let (mut f, p) = fall(
        "9b Deutsch",
        &[
            ("Anders", "Anna", ""),
            ("Berg", "Ben", ""),
            ("Cramer", "Clara", ""),
        ],
    );
    let (anna, ben, clara) = (p[0], p[1], p[2]);
    assert_eq!(
        f.s.gradebook(f.course, 1, 0, HALBJAHRESENDE)
            .unwrap()
            .template,
        Template::DeutschSek1
    );

    let ka1 = f.assessment(1, "Schriftlich", "KA 1", F[5], Scale::Percent);
    let ka2 = f.assessment(1, "Schriftlich", "KA 2", F[13], Scale::GradesTendency);
    let su1 = f.assessment(1, "Abgaben/SÜ", "SÜ 1", F[4], Scale::GradesTendency);
    let su2 = f.assessment(1, "Abgaben/SÜ", "SÜ 2", F[11], Scale::GradesTendency);
    let ref1 = f.assessment(1, "Weitere", "Referat", F[12], Scale::GradesTendency);

    // Anna: Verlauf A aus Notenbuch.md – 5 Eindrücke im 1., 3 im 2. Quartal
    f.impressions(
        anna,
        &[F[0], F[1], F[2], F[3], F[4], F[10], F[11], F[12]],
        &["+", "+", "+", "o", "+", "--", "+", "+"],
    );
    f.score(ka1, anna, "73"); // 73 % → 2− (2,33), Schlüssel der FK
    f.score(ka2, anna, "3+"); // 2,67
    f.score(su1, anna, "2"); // 2,0
    f.score(su2, anna, "1-"); // 1,33
    f.score(ref1, anna, "2+"); // 1,67

    // Halbjahr: Schriftlich (2,33 + 2,67) / 2 = 2,5
    // Eindrücke: 8 → abgefedert, bester (+) und schlechtester (−−) fallen weg:
    //   + + o + + + = 13/6 = 2,167
    // Abgaben (2,0 + 1,33) / 2 = 1,667 · Weitere 1,667
    // SoMi = 2,167·0,60 + 1,667·0,25 + 1,667·0,15 = 1,967
    // Note = (2,5 + 1,967) / 2 = 2,233 → 2− (Mitte 2,167 liegt 0,067 entfernt, kein Grenzfall)
    let (v, label, alt, unsicher) = f.result(1, 0, HALBJAHRESENDE, anna);
    approx(v, (2.5 + (13.0 / 6.0 * 0.6 + 5.0 / 3.0 * 0.4)) / 2.0);
    assert_eq!(
        (label.as_str(), alt, unsicher),
        (&*format!("2{MINUS}"), None, false)
    );

    // 1. Quartal (bis 13.11.): KA 1, SÜ 1, Eindrücke + + + o + (5, nicht abgefedert) = 2,2
    // Referat und SÜ 2 liegen im 2. Quartal, Weitere fehlt → Gewicht umverteilt
    // SoMi = (2,2·60 + 2,0·25) / 85 = 2,141 · Note = (2,333 + 2,141) / 2 = 2,237 → 2−
    let (v, label, _, _) = f.result(1, 1, HALBJAHRESENDE, anna);
    approx(v, (7.0 / 3.0 + (2.2 * 60.0 + 2.0 * 25.0) / 85.0) / 2.0);
    assert_eq!(label, format!("2{MINUS}"));

    // Ben: KA 1 52 % → 4 · KA 2 nachschreiben · Eindrücke o o − o o = 3,2 · keine Abgaben
    f.impressions(ben, &F[0..5], &["o", "o", "-", "o", "o"]);
    f.score(ka1, ben, "52");
    f.s.set_score(ka2, ben, "", ScoreStatus::MakeupPending)
        .unwrap();
    // Note = (4,0 + 3,2) / 2 = 3,6 → 4+ (3,67; Mitte 3,5 liegt 0,1 entfernt)
    let (v, label, alt, _) = f.result(1, 0, HALBJAHRESENDE, ben);
    approx(v, 3.6);
    assert_eq!((label.as_str(), alt), ("4+", None));
    // nachgeschrieben mit 3: Schriftlich 3,5 → (3,5 + 3,2) / 2 = 3,35 → 3− (3,33)
    f.score(ka2, ben, "3");
    let (v, label, _, _) = f.result(1, 0, HALBJAHRESENDE, ben);
    approx(v, 3.35);
    assert_eq!(label, format!("3{MINUS}"));

    // Clara: 76,9 % liegt knapp unter 77 → 2− · nur 3 Eindrücke ++ + ++ = 1,333 → unsicher
    // Note = (2,333 + 1,333) / 2 = 1,833 = genau zwischen 2+ (1,67) und 2 (2,0) → Grenzfall
    f.impressions(clara, &F[0..3], &["++", "+", "++"]);
    f.score(ka1, clara, "76,9");
    let (v, label, alt, unsicher) = f.result(1, 0, HALBJAHRESENDE, clara);
    approx(v, 11.0 / 6.0);
    assert!(unsicher, "unter 4 Eindrücken");
    let mut both = vec![label, alt.expect("Grenzfall zeigt beide Stufen")];
    both.sort();
    assert_eq!(both, vec!["2".to_string(), "2+".to_string()]);

    // Fall 6 · Kennlinie „wie TeacherTool“ für Anna: ++ = 0,67, − = 4,33, −− = 6, nie abgefedert
    //   + + + o + −− + + = (2·6 + 3 + 6) / 8 = 2,625
    //   SoMi = 2,625·0,6 + 1,667·0,4 = 2,242 · Note = (2,5 + 2,242) / 2 = 2,371 → 2− (Mitte 2,5)
    f.s.set_curve(f.course, 1, &Curve::teachertool()).unwrap();
    let (v, label, _, _) = f.result(1, 0, HALBJAHRESENDE, anna);
    approx(v, (2.5 + 2.625 * 0.6 + 5.0 / 3.0 * 0.4) / 2.0);
    assert_eq!(label, format!("2{MINUS}"));

    // Gesetzt wird von der Lehrkraft – der Vorschlag ändert nichts daran
    f.s.set_grade(f.course, 1, anna, Some("2")).unwrap();
    let b = f.s.gradebook(f.course, 1, 0, HALBJAHRESENDE).unwrap();
    let r = b.rows.iter().find(|r| r.person_id == anna).unwrap();
    assert_eq!(r.set_grade.as_deref(), Some("2"));
    assert_eq!(r.proposal.as_ref().unwrap().label, format!("2{MINUS}"));
}

/// Fall 2 · Geschichte Sek I (6e/8a): nur SoMi mit Mappe und Überprüfung, 9 Eindrücke
/// (abgefedert), Jahresnote mit Anteil des 2. Halbjahres (Grenzfall).
#[test]
fn fall_2_geschichte_sek1_8a() {
    let (mut f, p) = fall("8a Geschichte", &[("Dahl", "Dana", "")]);
    let dana = p[0];
    assert_eq!(
        f.s.gradebook(f.course, 1, 0, HALBJAHRESENDE)
            .unwrap()
            .template,
        Template::GeschichteSek1
    );
    // ++ + + o + + o + − : bester (++) und schlechtester (−) fallen weg
    //   + + o + + o + = 16/7 = 2,286
    f.impressions(
        dana,
        &F[0..9],
        &["++", "+", "+", "o", "+", "+", "o", "+", "-"],
    );
    let mappe = f.assessment(1, "Mappe", "Mappe", F[13], Scale::GradesTendency);
    let pruef = f.assessment(
        1,
        "Überprüfung",
        "Test Lehnswesen",
        F[9],
        Scale::GradesTendency,
    );
    f.score(mappe, dana, "2+"); // 1,67
    f.score(pruef, dana, "3"); // 3,0
                               // SoMi = 2,286·0,6 + 1,667·0,2 + 3,0·0,2 = 2,305 → 2− (Mitte 2,167 liegt 0,14 entfernt)
    let (v, label, alt, _) = f.result(1, 0, HALBJAHRESENDE, dana);
    approx(v, 16.0 / 7.0 * 0.6 + 5.0 / 3.0 * 0.2 + 0.6);
    assert_eq!((label.as_str(), alt), (&*format!("2{MINUS}"), None));
    f.s.set_grade(f.course, 1, dana, Some("2")).unwrap();

    // 2. Halbjahr: 4 Eindrücke + + o + = 2,25 (genau an der Schwelle 4, nicht unsicher)
    let feb = [
        date!(2027 - 02 - 05),
        date!(2027 - 02 - 12),
        date!(2027 - 02 - 19),
        date!(2027 - 02 - 26),
    ];
    f.impressions(dana, &feb, &["+", "+", "o", "+"]);
    let juni = date!(2027 - 06 - 01);
    let (v, _, _, unsicher) = f.result(2, 0, juni, dana);
    approx(v, 2.25);
    assert!(!unsicher);

    // Jahresnote (§ 22 Abs. 2 APO-S I): Anteil 2. Halbjahr 60 %
    //   0,6 · 2,25 + 0,4 · 2,0 = 2,15 → 2 (Mitte 2,167 nur 0,017 entfernt → Grenzfall 2 / 2−)
    f.s.set_year_share(f.course, 0.6, juni).unwrap();
    let y = f.s.year_overview(f.course, juni).unwrap();
    assert!(y.applicable);
    let r = y.rows.iter().find(|r| r.person == dana).unwrap();
    assert_eq!(r.half1.as_deref(), Some("2"));
    assert!(!r.half2_is_set);
    let pr = r.proposal.as_ref().unwrap();
    assert_eq!(
        (pr.label.as_str(), pr.alternative.as_deref()),
        ("2", Some(&*format!("2{MINUS}")))
    );
    f.s.set_year_grade(f.course, dana, Some("2")).unwrap();
    let y = f.s.year_overview(f.course, juni).unwrap();
    assert_eq!(y.rows[0].year_grade.as_deref(), Some("2"));
}

/// Fall 3 · Q1 Deutsch GK: Klausuren und SoMi 50 : 50 (gesperrt), Punkte, Quartal 1/2.
#[test]
fn fall_3_q1_deutsch_gk() {
    let (mut f, p) = fall("Q1 Deutsch G3", &[("Engel", "Emil", "")]);
    let emil = p[0];
    let b = f.s.gradebook(f.course, 1, 0, HALBJAHRESENDE).unwrap();
    assert_eq!(
        (b.template, b.scale),
        (Template::OberstufeSchriftlich, Scale::Points)
    );
    let klausuren = f.node(1, "Klausuren");
    assert!(
        f.s.set_node_weight(klausuren, 60.0).is_err(),
        "50 : 50 nach § 13 Abs. 1 APO-GOSt"
    );

    let k1 = f.assessment(1, "Klausuren", "K1", F[5], Scale::Points);
    let k2 = f.assessment(1, "Klausuren", "K2", F[13], Scale::Points);
    let referat = f.assessment(1, "Weitere", "Referat", F[8], Scale::Points);
    f.score(k1, emil, "11"); // 2,0
    f.score(k2, emil, "8"); // 3,0
    f.score(referat, emil, "13"); // 1,333
    f.impressions(
        emil,
        &[F[0], F[1], F[2], F[3], F[10], F[11]],
        &["+", "+", "o", "+", "+", "o"],
    );

    // Halbjahr: Klausuren 2,5 · Eindrücke (6, nicht abgefedert) 14/6 = 2,333
    //   SoMi = 2,333·0,7 + 1,333·0,3 = 2,033 · Note = (2,5 + 2,033) / 2 = 2,267
    //   Punkte = 17 − 3 · 2,267 = 10,2 → 10
    let (v, label, alt, _) = f.result(1, 0, HALBJAHRESENDE, emil);
    approx(v, (2.5 + (14.0 / 6.0 * 0.7 + 4.0 / 3.0 * 0.3)) / 2.0);
    assert_eq!((label.as_str(), alt), ("10", None));

    // 1. Quartal: K1 2,0 · Eindrücke + + o + = 2,25 · Referat 1,333
    //   SoMi = 2,25·0,7 + 1,333·0,3 = 1,975 · Note = 1,9875 → 17 − 5,9625 = 11,04 → 11
    let (v, label, _, _) = f.result(1, 1, HALBJAHRESENDE, emil);
    approx(v, (2.0 + 1.975) / 2.0);
    assert_eq!(label, "11");
    // 2. Quartal: K2 3,0 · Eindrücke + o = 2,5 (unsicher) · kein Referat → SoMi 2,5
    //   Note = 2,75 → 17 − 8,25 = 8,75 → 9
    let (v, label, _, unsicher) = f.result(1, 2, HALBJAHRESENDE, emil);
    approx(v, 2.75);
    assert_eq!(label, "9");
    assert!(unsicher);
}

/// Fall 4 · Q2 Geschichte Zusatzkurs: nur SoMi, „zählt nicht“, 10 Eindrücke (abgefedert),
/// Kursnote → SoG in der Noten42-Kopie (Code = 17 − Punkte).
#[test]
fn fall_4_q2_geschichte_zusatzkurs() {
    let (mut f, p) = fall("Q2 Geschichte Z2", &[("Frey", "Fiona", "noten42:201")]);
    let fiona = p[0];
    assert_eq!(
        f.s.gradebook(f.course, 1, 0, HALBJAHRESENDE)
            .unwrap()
            .template,
        Template::OberstufeMuendlich
    );
    // ++ + + + o + + + − + : bester (++) und schlechtester (−) fallen weg
    //   + + + o + + + + = 17/8 = 2,125
    f.impressions(
        fiona,
        &F[0..10],
        &["++", "+", "+", "+", "o", "+", "+", "+", "-", "+"],
    );
    let test = f.assessment(1, "Weitere", "Test", F[6], Scale::Points);
    let probe = f.assessment(1, "Weitere", "Probetest", F[2], Scale::Points);
    f.score(test, fiona, "12"); // 1,667
    f.score(probe, fiona, "0"); // zählt nicht
    f.s.update_assessment(probe, "Probetest", F[2], false)
        .unwrap();
    // SoMi = 2,125·0,7 + 1,667·0,3 = 1,9875 → 17 − 5,9625 = 11,04 → 11
    let (v, label, _, _) = f.result(1, 0, HALBJAHRESENDE, fiona);
    approx(v, 2.125 * 0.7 + 5.0 / 3.0 * 0.3);
    assert_eq!(label, "11");

    // „schlechteste streicht“: mit einem zweiten Test (6 P = 3,67) zählt nur der bessere
    let weitere = f.node(1, "Weitere");
    f.s.set_node_method(weitere, Method::MeanDropWorst).unwrap();
    let t2 = f.assessment(1, "Weitere", "Test 2", F[7], Scale::Points);
    f.score(t2, fiona, "6");
    let (v, _, _, _) = f.result(1, 0, HALBJAHRESENDE, fiona);
    approx(v, 2.125 * 0.7 + 5.0 / 3.0 * 0.3);

    // Gesetzt: So1 12, Kursnote 11 → Noten42 So1 = 12, SoG = 11 (Code 17 − 11 = 6)
    f.s.set_part_grade(f.course, 1, "somi_q1", fiona, Some("12"))
        .unwrap();
    f.s.set_grade(f.course, 1, fiona, Some("11")).unwrap();
    let file = noten42::fixture(&[("Frey", "Fiona", 4, 201, &["GE-ZK2"])]);
    let e = f.s.noten42_export(f.course, 1, &file, "GE-ZK2").unwrap();
    let v = noten42::read_values(&e.data, "GE-ZK2", 201).unwrap();
    assert_eq!((v.so1, v.sog), (Some(12), Some(11)));
}
