//! Alles, was vor dem Entschlüsseln eines Pakets aus fremder Hand gelesen wird:
//! Umschlag (`sealed_sender`, `is_hello`, `open_sealed`, `apply_sealed`), Hallo-Nachricht der
//! Kopplung (`complete_pairing`), WLAN-Abgleich `NKW2` auf PC- und iPad-Seite (Rahmen,
//! Anmeldung, Ablehnungen) und der Abgleichordner (Dateinamen, Größen, Hallo, Pakete).
//! Der Inhalt eines echten Pakets nach dem Entschlüsseln läuft in `paket_json`/`paket_struktur`.
#![no_main]

use std::path::PathBuf;
use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use nokus_core::Store;
use nokus_fuzz::{
    frame, fresh_copy, remove_db, scratch, seed, store, template_dir, FakeConn, KEY_RECEIVER,
    KEY_SENDER,
};

const NAME: &str = "umschlag";

struct Tpl {
    pc_db: PathBuf,
    ipad_db: PathBuf,
    pc_id: String,
    ipad_id: String,
}

fn tpl() -> &'static Tpl {
    static T: OnceLock<Tpl> = OnceLock::new();
    T.get_or_init(|| {
        let (dir, _) = template_dir(NAME, |d| {
            let mut pc = store(&d.join("pc.db"), &KEY_RECEIVER);
            let mut ipad = store(&d.join("ipad.db"), &KEY_SENDER);
            let (pc_id, ipad_id) = (pc.device_id().unwrap(), ipad.device_id().unwrap());
            let qr = pc.start_pairing("iPad").unwrap();
            let (on_ipad, hello) = ipad.accept_pairing(&qr, "PC").unwrap();
            let on_pc = pc.complete_pairing(&hello).unwrap();
            pc.confirm_pairing(&ipad_id, &on_pc.check_code).unwrap();
            ipad.confirm_pairing(&pc_id, &on_ipad.check_code).unwrap();
            std::fs::write(d.join("ids.txt"), format!("{pc_id}\n{ipad_id}\n")).unwrap();
            // Startkorpus: echtes Paket iPad → PC, Hallo eines dritten Geräts, WLAN-Ströme
            let sealed = ipad.export_sealed(&pc_id).unwrap();
            let qr2 = pc.start_pairing("Drittes").unwrap();
            let mut third = store(&d.join("dritt.db"), &[0x45; 32]);
            let (_, hello2) = third.accept_pairing(&qr2, "PC").unwrap();
            pc.cancel_pairing().unwrap();
            drop(third);
            remove_db(&d.join("dritt.db"));
            let mut challenge = b"NKW2".to_vec();
            challenge.extend_from_slice(&[7u8; 32]);
            let seeds: Vec<(&str, Vec<u8>)> = vec![
                ("paket", [&[0u8][..], &sealed].concat()),
                ("hallo", [&[1u8][..], &hello2].concat()),
                ("pc-hallo", [&[2u8][..], &frame(&hello2)].concat()),
                (
                    "pc-anmeldung",
                    [&[2u8][..], &frame(&sealed[..sealed.len().min(400)])].concat(),
                ),
                (
                    "ipad-herausforderung",
                    [&[3u8][..], &frame(&challenge), &frame(b"NKER\x03")].concat(),
                ),
                (
                    "ipad-hallo",
                    [&[4u8][..], &frame(&challenge), &frame(b"NKPA")].concat(),
                ),
                ("ordner-paket", [&[5u8][..], &sealed].concat()),
                ("ordner-hallo", [&[6u8][..], &hello2].concat()),
            ];
            for (n, s) in seeds {
                std::fs::write(d.join(format!("seed-{n}")), s).unwrap();
            }
        });
        let ids = std::fs::read_to_string(dir.join("ids.txt")).unwrap();
        let mut ids = ids.lines();
        let pc_id = ids.next().unwrap().to_string();
        let ipad_id = ids.next().unwrap().to_string();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("seed-") {
                seed(NAME, &n, &std::fs::read(e.path()).unwrap());
            }
        }
        Tpl {
            pc_db: dir.join("pc.db"),
            ipad_db: dir.join("ipad.db"),
            pc_id,
            ipad_id,
        }
    })
}

fn pc() -> Store {
    store(&fresh_copy(&tpl().pc_db, "pc.db"), &KEY_RECEIVER)
}

fuzz_target!(
    init: {
        tpl();
    },
    |data: &[u8]| {
        let Some((&mode, bytes)) = data.split_first() else {
            return;
        };
        let t = tpl();
        match mode % 7 {
            0 => {
                let _ = Store::sealed_sender(bytes);
                let _ = Store::is_hello(bytes);
                let mut pc = pc();
                let _ = pc.open_sealed(bytes);
                let _ = pc.apply_sealed(bytes);
            }
            1 => {
                let mut pc = pc();
                // laufende Kopplung, damit die Hallo-Nachricht bis zum Entschlüsseln kommt
                let _ = pc.start_pairing("iPad");
                let _ = pc.complete_pairing(bytes);
            }
            2 => {
                let mut pc = pc();
                let mut conn = FakeConn { input: bytes, written: 0 };
                let _ = pc.serve_stream(&mut conn, None);
            }
            3 | 4 => {
                let mut ipad = store(&fresh_copy(&t.ipad_db, "ipad.db"), &KEY_SENDER);
                let mut conn = FakeConn { input: bytes, written: 0 };
                let hello: &[u8] = b"NKS1\x01\x00\x00";
                let hello = (mode % 7 == 4).then_some(hello);
                let _ = ipad.sync_stream(&mut conn, &t.pc_id, hello, None);
            }
            _ => {
                // Abgleichordner: die Bytes als Paket bzw. Hallo des iPads an den PC
                let dir = scratch().join("ordner");
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).unwrap();
                let mut pc = pc();
                let ext = if mode % 7 == 5 {
                    "nokus-sync"
                } else {
                    let _ = pc.start_pairing("iPad");
                    "nokus-hello"
                };
                std::fs::write(dir.join(format!("{}__{}.{ext}", t.ipad_id, t.pc_id)), bytes)
                    .unwrap();
                // auch eine Konfliktkopie und ein fremder Name
                std::fs::write(
                    dir.join(format!("{}__{} 2.{ext}", t.ipad_id, t.pc_id)),
                    bytes,
                )
                .unwrap();
                let snap = scratch().join("vor-abgleich.db");
                remove_db(&snap);
                let _ = pc.sync_folder(&dir, Some(&snap));
            }
        }
    }
);
