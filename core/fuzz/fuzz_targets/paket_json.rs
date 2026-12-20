//! Abgleichpakete als JSON-Bytes (`Package::from_json`), übernommen beim Empfänger
//! (`check_package`, `apply_changes`) und danach benutzt (Konflikte, Antwortpaket, Öffnen).
//! Absender und Empfänger werden auf die Vorlage gesetzt, sonst endete fast jede Eingabe an
//! diesem einfachen Vergleich.
#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use nokus_core::replica::Package;
use nokus_fuzz::{apply_and_use, package_template, seed, PackageTemplate};

const NAME: &str = "paket_json";

fn template() -> &'static PackageTemplate {
    static T: OnceLock<PackageTemplate> = OnceLock::new();
    T.get_or_init(|| package_template(NAME))
}

fuzz_target!(
    init: {
        let t = template();
        for (i, s) in t.seeds.iter().enumerate() {
            seed(NAME, &format!("seed-{i}.json"), s);
        }
    },
    |data: &[u8]| {
        let t = template();
        let Ok(mut pkg) = Package::from_json(data) else {
            return;
        };
        pkg.from = t.sender_id.clone();
        pkg.to = t.receiver_id.clone();
        apply_and_use(t, &pkg);
    }
);
