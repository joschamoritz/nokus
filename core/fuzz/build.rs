// Unter Windows fehlen ohne ASan-Laufzeit die Grenzen der Abdeckungsabschnitte (siehe
// `sancov_win.c`).
fn main() {
    println!("cargo:rerun-if-changed=sancov_win.c");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        cc::Build::new().file("sancov_win.c").compile("sancov_win");
    }
}
