#!/usr/bin/env bash
# Prüft ohne Mac und ohne Swift-Compiler, ob die iPad-App den Rust-Kern richtig aufruft
# (Funktionsnamen und Argument-Labels). Erzeugt die Swift-Bindings aus der Host-Bibliothek
# in einen temporären Ordner und vergleicht alle Aufrufe in apps/ios/Sources damit.
# Vor jedem iOS-Build laufen lassen: spart fehlgeschlagene macOS-Läufe.
# Aufruf aus dem Repo-Stamm: bash scripts/check-swift-calls.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT

cd "$ROOT/core"
cargo build -q -p nokus-ffi

case "$(uname -s)" in
  Darwin) LIB="target/debug/libnokus_ffi.dylib" ;;
  Linux) LIB="target/debug/libnokus_ffi.so" ;;
  *) LIB="target/debug/nokus_ffi.dll" ;;
esac

# swiftformat fehlt unter Windows – die Warnung dazu ist harmlos
cargo run -q -p uniffi-bindgen -- generate --library "$LIB" --language swift --out-dir "$OUT" >/dev/null 2>&1

# Parameternamen landen im C-Header: Schlüsselwörter wie `double` brechen dort den Build
# (Lauf vom 21.12.2026). rustc und Swift stören sich nicht daran.
C_KEYWORDS='auto|break|case|char|const|continue|default|do|double|else|enum|extern|float|for|goto|if|inline|int|long|register|restrict|return|short|signed|sizeof|static|struct|switch|typedef|union|unsigned|void|volatile|while|bool|true|false'
if grep -nE "[A-Za-z0-9_*]+ +($C_KEYWORDS) *[,)]" "$OUT/nokus_ffiFFI.h"; then
  echo "FEHLER: Parametername ist ein C-Schlüsselwort (Zeilen oben). In core/nokus-ffi umbenennen."
  exit 1
fi

node "$ROOT/scripts/check-swift-calls.js" "$OUT/nokus_ffi.swift" "$ROOT/apps/ios/Sources"
