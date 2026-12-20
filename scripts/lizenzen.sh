#!/usr/bin/env bash
# Erzeugt die Lizenzhinweise für „Über NoKuS → Lizenzen und Hinweise“ aus den tatsächlich
# ausgelieferten Abhängigkeiten (Prüfung Abhängigkeiten und Lizenzen 20.12.2026):
#   apps/ios/Sources/Lizenzen.json   (iPad/iPhone: nokus-ffi für aarch64-apple-ios)
#   apps/desktop/ui/lizenzen.json    (PC: nokus-desktop für Windows)
# Dazu kommen die Bestandteile aus core/licenses/zusatz.json (SQLCipher, SQLite, OpenSSL, …).
#
# Nach jedem Abhängigkeits-Update und vor jeder Einreichung laufen lassen und die beiden Dateien
# mit committen. Braucht cargo-about (cargo install --locked cargo-about --features cli) und node.
#
# Aufruf aus dem Repo-Stamm:  bash scripts/lizenzen.sh           # Dateien schreiben
#                             bash scripts/lizenzen.sh --check   # nur prüfen, Exit 1 wenn veraltet
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

cd "$ROOT/core"
cargo about generate --locked --format json -c about.toml \
  -m nokus-ffi/Cargo.toml --target aarch64-apple-ios -o "$TMP/ios.json"
cargo about generate --locked --format json -c about.toml \
  -m ../apps/desktop/src-tauri/Cargo.toml --target x86_64-pc-windows-msvc -o "$TMP/pc.json"
cargo metadata --locked --format-version 1 >"$TMP/meta-ios.json"
(cd "$ROOT/apps/desktop/src-tauri" && cargo metadata --locked --format-version 1) >"$TMP/meta-pc.json"

node "$ROOT/scripts/lizenzen.js" "$ROOT" "$TMP" "${1:-}"
