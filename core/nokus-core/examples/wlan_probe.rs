//! Probe für den WLAN-Weg mit zwei getrennten Prozessen (erfundene Testdaten).
//!
//! Terminal 1: `cargo run --example wlan_probe -- pc <ordner>`
//! Terminal 2: `cargo run --example wlan_probe -- ipad <ordner>`
//!
//! Der „PC“ legt einen QR-Inhalt und seine Adresse in `<ordner>` ab und wartet auf eine
//! Verbindung; das „iPad“ baut die erfundenen Testdaten auf, koppelt und gleicht ab.

use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use nokus_core::store::Store;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(role), Some(dir)) = (args.get(1), args.get(2)) else {
        eprintln!("Aufruf: wlan_probe pc|ipad <ordner>");
        std::process::exit(2);
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    match role.as_str() {
        "pc" => {
            let mut pc = Store::open(&dir.join("pc.db"), &[21u8; 32]).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let qr = pc.start_pairing("iPad").unwrap();
            std::fs::write(dir.join("qr.txt"), &qr).unwrap();
            std::fs::write(
                dir.join("addr.txt"),
                listener.local_addr().unwrap().to_string(),
            )
            .unwrap();
            println!("PC wartet auf {}", listener.local_addr().unwrap());
            let r = pc
                .serve_once(&listener, Some(&dir.join("pc-vor-abgleich.db")))
                .unwrap();
            println!(
                "PC: gekoppelt mit „{}“ (Prüfcode {}), {} Zeilen übernommen, Schuljahre: {}",
                r.paired.as_ref().map(|p| p.label.as_str()).unwrap_or("?"),
                r.paired
                    .as_ref()
                    .map(|p| p.check_code.as_str())
                    .unwrap_or("?"),
                r.received.rows,
                pc.school_years().unwrap().len()
            );
        }
        "ipad" => {
            let start = Instant::now();
            while !dir.join("addr.txt").exists() {
                assert!(
                    start.elapsed() < Duration::from_secs(60),
                    "PC startet nicht"
                );
                std::thread::sleep(Duration::from_millis(200));
            }
            let qr = std::fs::read_to_string(dir.join("qr.txt")).unwrap();
            let addr = std::fs::read_to_string(dir.join("addr.txt"))
                .unwrap()
                .parse()
                .unwrap();
            let mut ipad = Store::open(&dir.join("ipad.db"), &[22u8; 32]).unwrap();
            nokus_core::demo::build_unmarked(&mut ipad, time::macros::date!(2026 - 11 - 30))
                .unwrap();
            let (info, hello) = ipad.accept_pairing(&qr, "PC").unwrap();
            let r = ipad
                .sync_wlan(addr, &info.peer, Some(&hello), None)
                .unwrap();
            println!(
                "iPad: Prüfcode {}, {} Zeilen übernommen, offen für den PC: {}",
                info.check_code,
                r.received.rows,
                ipad.export_changes(&info.peer).unwrap().rows.len()
            );
        }
        _ => {
            eprintln!("Rolle muss pc oder ipad sein");
            std::process::exit(2);
        }
    }
}
