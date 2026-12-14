//! Abgleich-Simulation (Entscheidung 14.12.2026): drei Geräte (iPad, iPhone, PC) mit dem
//! Beispiel-Datensatz. Viele zufällige Schritte – Eintragen, Ändern, Löschen, Abgleich in
//! beliebiger Richtung und Reihenfolge, alte Pakete erneut einspielen, Uhr vorstellen. Am Ende
//! gleichen alle ab und müssen denselben Stand haben; danach geht keine Änderung mehr verloren.
//!
//! Zufall mit festem Startwert: Ein Fehlschlag nennt den Startwert und lässt sich genau
//! nachstellen. Mehr Durchläufe lokal: `NOKUS_SIM_LAEUFE=200 cargo test -p nokus-core --lib simulation`.

use super::*;
use crate::schedule::LessonStatus;
use time::macros::date;
use uuid::Uuid;

/// Kleiner Zufallsgenerator (xorshift), damit keine Abhängigkeit nötig ist.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

struct World {
    _dir: tempfile::TempDir,
    dev: Vec<Store>,
    ids: Vec<String>,
    /// (Stunde, Person) aus dem Beispiel: Ziel der zufälligen Einträge
    slots: Vec<(Uuid, Uuid)>,
    lessons: Vec<Uuid>,
    /// Alle verschickten Pakete (Empfänger, Bytes) zum erneuten Einspielen
    sent: Vec<(usize, Vec<u8>)>,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let mut dev: Vec<Store> = ["ipad", "iphone", "pc"]
            .iter()
            .enumerate()
            .map(|(i, n)| {
                Store::open(&dir.path().join(format!("{n}.db")), &[i as u8 + 1; 32]).unwrap()
            })
            .collect();
        crate::demo::build_unmarked(&mut dev[0], date!(2026 - 11 - 30)).unwrap();
        let ids = dev.iter().map(|s| s.device_id().unwrap()).collect();
        let lessons: Vec<Uuid> = {
            let mut st = dev[0]
                .conn()
                .prepare(
                    "SELECT id FROM lesson WHERE date > '2026-12-01' ORDER BY date, start LIMIT 12",
                )
                .unwrap();
            let rows: Vec<String> = st
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            rows.iter().map(|s| Uuid::parse_str(s).unwrap()).collect()
        };
        let mut slots = Vec::new();
        for l in &lessons {
            for e in dev[0].roster(*l).unwrap().entries.iter().take(4) {
                slots.push((*l, e.person_id));
            }
        }
        assert!(
            slots.len() >= 20,
            "Beispiel liefert zu wenig Stunden/Personen"
        );
        let mut w = World {
            _dir: dir,
            dev,
            ids,
            slots,
            lessons,
            sent: Vec::new(),
        };
        w.settle();
        w
    }

    /// Paket von `from` an `to` über die Bytes, wie beim Transport.
    fn send(&mut self, from: usize, to: usize) {
        let pkg = self.dev[from].export_changes(&self.ids[to]).unwrap();
        let bytes = pkg.to_json().unwrap();
        let pkg = Package::from_json(&bytes).unwrap();
        self.dev[to]
            .apply_changes(&pkg)
            .unwrap_or_else(|e| panic!("Paket {from}→{to} abgelehnt: {e}"));
        self.sent.push((to, bytes));
    }

    /// Altes Paket erneut einspielen: darf abgelehnt werden, aber nichts kaputt machen.
    fn replay(&mut self, rng: &mut Rng) {
        if self.sent.is_empty() {
            return;
        }
        let (to, bytes) = self.sent[rng.below(self.sent.len())].clone();
        let pkg = Package::from_json(&bytes).unwrap();
        let _ = self.dev[to].apply_changes(&pkg);
    }

    /// Alle Richtungen, mehrfach, bis nichts mehr unterwegs ist.
    fn settle(&mut self) {
        for _ in 0..3 {
            for from in 0..3 {
                for to in 0..3 {
                    if from != to {
                        self.send(from, to);
                    }
                }
            }
        }
    }

    /// Eine zufällige Änderung auf einem zufälligen Gerät. Fachlich abgelehnte Schritte (z. B.
    /// Eindruck bei Fehlen) sind erlaubt; gezählt werden die gelungenen.
    fn edit(&mut self, rng: &mut Rng, step: usize) -> bool {
        let d = rng.below(3);
        let (l, p) = *rng.pick(&self.slots);
        let s = &mut self.dev[d];
        match rng.below(6) {
            0 | 1 => s.cycle_attendance(l, p, 0).is_ok(),
            2 => {
                let v = *rng.pick(&["++", "+", "o", "-", "--"]);
                s.set_impression(l, p, Some(v), Some(&format!("Schritt {step}")))
                    .is_ok()
            }
            3 => s.set_impression(l, p, None, None).is_ok(),
            4 => {
                let l = *rng.pick(&self.lessons);
                s.set_lesson_room(l, &format!("R{step}")).is_ok()
            }
            _ => {
                let l = *rng.pick(&self.lessons);
                let st = if rng.below(2) == 0 {
                    LessonStatus::Cancelled
                } else {
                    LessonStatus::Planned
                };
                s.set_lesson_status(l, st, None).is_ok()
            }
        }
    }

    /// Uhr eines Geräts bis zu einer Stunde vorstellen (innerhalb der erlaubten Abweichung).
    fn skew(&mut self, rng: &mut Rng) {
        let d = rng.below(3);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let ahead = now + 1 + rng.below(3_600_000) as u64;
        self.dev[d].observe_hlc(&format!("{ahead:013}-0000-uhr"));
    }

    fn snapshot(&self, d: usize) -> Vec<String> {
        let s = &self.dev[d];
        let mut out = Vec::new();
        for (t, keys) in SYNC_TABLES {
            let cols = columns(s.conn(), t).unwrap();
            let sql = format!(
                "SELECT {}, hlc FROM {t} ORDER BY {}",
                cols.join(", "),
                keys.join(", ")
            );
            let mut st = s.conn().prepare(&sql).unwrap();
            let rows = st
                .query_map([], |r| {
                    let mut line = format!("{t}:");
                    for i in 0..=cols.len() {
                        line.push_str(&format!("{:?}|", r.get::<_, SqlValue>(i)?));
                    }
                    Ok(line)
                })
                .unwrap();
            out.extend(rows.map(|r| r.unwrap()));
        }
        out
    }

    /// Gleichzeitige Änderungen an Noten, Fehlzeiten, Mitgliedschaften landen bewusst unter
    /// „Bitte entscheiden“ (B18). Wie die Lehrkraft: auf einem zufälligen Gerät entscheiden,
    /// abgleichen, bis keine offen sind. Vorher dürfen Geräte nur dort abweichen.
    fn decide_all(&mut self, rng: &mut Rng, seed: u64) {
        for round in 0..6 {
            let open: Vec<usize> = (0..3)
                .filter(|d| {
                    self.dev[*d]
                        .sync_conflicts()
                        .unwrap()
                        .iter()
                        .any(|c| c.kind == ConflictKind::Grade)
                })
                .collect();
            if open.is_empty() {
                return;
            }
            let d = *rng.pick(&open);
            let ids: Vec<i64> = self.dev[d]
                .sync_conflicts()
                .unwrap()
                .iter()
                .filter(|c| c.kind == ConflictKind::Grade)
                .map(|c| c.id)
                .collect();
            for id in ids {
                let keep = rng.below(2) == 0;
                // Kann schon durch eine frühere Entscheidung erledigt sein
                let _ = self.dev[d].resolve_conflict(id, keep);
            }
            self.settle();
            assert!(
                round < 5,
                "Startwert {seed}: Konflikte lösen sich nicht auf"
            );
        }
    }

    fn diagnose(&self) {
        for (i, s) in self.dev.iter().enumerate() {
            let peers: Vec<(String, i64, i64)> = s
                .conn()
                .prepare("SELECT device, sent_seq, recv_seq FROM sync_peer")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            let n: i64 = s
                .conn()
                .query_row("SELECT n FROM sync_counter", [], |r| r.get(0))
                .unwrap();
            println!("Gerät {i} ({}): Zähler {n}, Partner {peers:?}", self.ids[i]);
        }
    }

    fn assert_same(&self, seed: u64, phase: &str) {
        let a = self.snapshot(0);
        for d in 1..3 {
            let b = self.snapshot(d);
            if a != b {
                self.diagnose();
                for (i, s) in self.dev.iter().enumerate() {
                    let c: Vec<String> = s
                        .sync_conflicts()
                        .unwrap()
                        .iter()
                        .map(|c| format!("{:?} {} {}", c.kind, c.table, c.pk))
                        .collect();
                    println!("Gerät {i} offene Konflikte: {c:?}");
                }
                let only_a: Vec<_> = a.iter().filter(|x| !b.contains(x)).take(3).collect();
                let only_b: Vec<_> = b.iter().filter(|x| !a.contains(x)).take(3).collect();
                panic!(
                    "Startwert {seed}, {phase}: Gerät 0 und {d} weichen ab.\n nur 0: {only_a:?}\n nur {d}: {only_b:?}"
                );
            }
        }
    }
}

fn run(seed: u64, steps: usize) {
    run_with(seed, steps, true, true)
}

fn run_with(seed: u64, steps: usize, replay: bool, skew: bool) {
    let mut rng = Rng(seed.max(1));
    let mut w = World::new();
    let mut edits = 0;
    for step in 0..steps {
        match rng.below(10) {
            0..=5 => edits += usize::from(w.edit(&mut rng, step)),
            6 | 7 => {
                let from = rng.below(3);
                let to = (from + 1 + rng.below(2)) % 3;
                w.send(from, to);
            }
            8 if replay => w.replay(&mut rng),
            9 if skew => w.skew(&mut rng),
            _ => {}
        }
    }
    assert!(
        edits > steps / 5,
        "Startwert {seed}: nur {edits} Änderungen gelungen"
    );

    w.settle();
    w.decide_all(&mut rng, seed);
    w.assert_same(seed, "nach dem Zufallslauf");

    // Danach geht keine Änderung verloren: jedes Gerät ändert eine eigene Stunde, Abgleich,
    // überall steht der neue Raum – auch nach vorgestellten Uhren und alten Paketen.
    for d in 0..3 {
        let l = w.lessons[d];
        w.dev[d].set_lesson_room(l, &format!("Ende-{d}")).unwrap();
    }
    w.replay(&mut rng);
    w.settle();
    w.decide_all(&mut rng, seed);
    w.assert_same(seed, "nach den Schlussänderungen");
    for d in 0..3 {
        let l = w.lessons[d].to_string();
        for s in &w.dev {
            let room: String = s
                .conn()
                .query_row("SELECT room FROM lesson WHERE id = ?1", [&l], |r| r.get(0))
                .unwrap();
            assert_eq!(
                room,
                format!("Ende-{d}"),
                "Startwert {seed}: Änderung von Gerät {d} verloren"
            );
        }
    }
}

/// Bei einem Fehlschlag: welche Störung ihn auslöst (alte Pakete, Uhr, oder schon der
/// normale Abgleich). `cargo test -p nokus-core --lib -- --ignored eingrenzen --nocapture`
#[test]
#[ignore]
fn eingrenzen() {
    let runs: u64 = std::env::var("NOKUS_SIM_LAEUFE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    for (r, s) in [(false, false), (true, false), (false, true)] {
        let mut bad = Vec::new();
        for seed in 1..=runs {
            if std::panic::catch_unwind(|| run_with(seed * 7919, 250, r, s)).is_err() {
                bad.push(seed * 7919);
            }
        }
        println!(
            "ERGEBNIS replay={r} skew={s}: {} von {runs} fehlgeschlagen {bad:?}",
            bad.len()
        );
    }
}

#[test]
fn drei_geraete_kommen_zum_selben_stand() {
    let runs: u64 = std::env::var("NOKUS_SIM_LAEUFE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    for seed in 1..=runs {
        run(seed * 7919, 250);
    }
}
