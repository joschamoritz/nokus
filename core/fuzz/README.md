# Fuzzing der Eingänge mit fremden Dateien

Entscheidung 20.12.2026: Fuzzing nur für Eingänge, die Dateien oder Nachrichten von außen
lesen, zeitlich begrenzt und von Hand, **nicht in CI**. Eigener Cargo-Workspace, daher
unberührt von `cargo test --workspace` in `core/`.

| Ziel | Was | Startpunkt |
|---|---|---|
| `paket_json` | Abgleichpaket als JSON-Bytes → `check_package`, `apply_changes`, Konflikte, Antwortpaket, erneutes Öffnen | Pakete aus `demo::build_unmarked` |
| `paket_struktur` | dasselbe, aber strukturierte Änderungen (Tabelle, Spalte, Wert, Version, Schlüssel, Löschmarke, Paketfelder) an einem echten Paket | wie oben |
| `umschlag` | Umschlag `NKS1`, Hallo der Kopplung, WLAN `NKW2` (PC- und iPad-Seite, ohne Netz), Abgleichordner | echtes verschlüsseltes Paket, Hallo, WLAN-Rahmen |
| `sicherung` | `restore_backup` mit verändertem Inhalt einer Sicherung, auch Zeitspalten am Rand des Wertebereichs, danach Öffnen, Migration, Konflikte, Löschmarken | Sicherung aus `export_backup`, `testdata/schema/schema-27` |
| `noten42` | `noten42::parse`, `read_values`, `fill`, `compare_fields` | nur erzeugte Bytes und `noten42::fixture` |

Alle Daten sind erfunden. Keine echten Noten42-Dateien in `corpus/` legen.

## Lauf (Windows, MSVC)

Braucht `rustup toolchain install nightly` und `cargo install cargo-fuzz`. In **PowerShell**
(Git Bash bringt ein Perl mit, mit dem OpenSSL nicht baut), mit kurzem Zielordner (sonst
scheitert der OpenSSL-Build an der Pfadlänge) und ohne AddressSanitizer (die x64-Laufzeit fehlt
in den Build Tools; für sicheres Rust genügen Panics, Überlaufprüfung, Zeit- und
Speichergrenze):

```powershell
$env:CARGO_TARGET_DIR = 'D:\nkft'
cargo +nightly fuzz build -s none -a
cargo +nightly fuzz run -s none -a paket_struktur -- -max_total_time=1200 -rss_limit_mb=2048 -timeout=10
```

Die strukturierten Ziele (`paket_struktur`, `sicherung`) sind langsam (5–20 bzw. etwa 1 Lauf/s);
dort `-max_len=1024 -len_control=0 -timeout=60` setzen, sonst bleibt libFuzzer bei winzigen
Eingaben hängen. Mit `-jobs=N -workers=N` laufen mehrere Prozesse nebeneinander.

Die Vorlagen entstehen beim ersten Start in `vorlagen/<ziel>/`, der Startkorpus in
`corpus/<ziel>/`. Funde landen in `artifacts/<ziel>/`; nachspielen mit
`cargo +nightly fuzz run -s none -a <ziel> artifacts/<ziel>/<datei>`. Jeder Fund wird als
kleiner Regressionstest im Kern nachgebaut.
