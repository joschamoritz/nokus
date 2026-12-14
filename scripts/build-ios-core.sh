#!/usr/bin/env bash
# Baut nokus-ffi für iOS (Gerät + Simulator), erzeugt die Swift-Bindings
# und packt alles als NokusCore.xcframework nach apps/ios/Generated/.
# Läuft auf macOS (GitHub Actions oder Mac). Aufruf aus dem Repo-Stamm.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CORE="$ROOT/core"
OUT="$ROOT/apps/ios/Generated"
PROFILE="${PROFILE:-release}"
# Gleiches Mindest-iOS wie die App (project.yml), sonst wird C-Code (SQLCipher) für das
# neueste iOS übersetzt und könnte auf älteren iPads abstürzen.
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-26.0}"
FLAG=$([ "$PROFILE" = "release" ] && echo "--release" || echo "")

rustup target add aarch64-apple-ios aarch64-apple-ios-sim >/dev/null

cd "$CORE"
# --locked: genau die Versionen aus Cargo.lock, keine stillen Aktualisierungen
# (Sicherheitsprüfung 14.12.2026)
echo "== Rust für iOS-Gerät und -Simulator bauen ($PROFILE)"
cargo build --locked -p nokus-ffi $FLAG --target aarch64-apple-ios
cargo build --locked -p nokus-ffi $FLAG --target aarch64-apple-ios-sim

echo "== Host-Bibliothek für die Binding-Erzeugung bauen"
cargo build --locked -p nokus-ffi $FLAG

rm -rf "$OUT"
mkdir -p "$OUT/headers"

echo "== Swift-Bindings erzeugen"
cargo run --locked -q -p uniffi-bindgen -- generate \
  --library "target/$PROFILE/libnokus_ffi.dylib" \
  --language swift \
  --out-dir "$OUT/bindings"

mv "$OUT/bindings/"*.h "$OUT/headers/"
mv "$OUT/bindings/"*.modulemap "$OUT/headers/module.modulemap"
mkdir -p "$OUT/Swift"
mv "$OUT/bindings/"*.swift "$OUT/Swift/"
rm -rf "$OUT/bindings"

echo "== XCFramework packen"
xcodebuild -create-xcframework \
  -library "target/aarch64-apple-ios/$PROFILE/libnokus_ffi.a" -headers "$OUT/headers" \
  -library "target/aarch64-apple-ios-sim/$PROFILE/libnokus_ffi.a" -headers "$OUT/headers" \
  -output "$OUT/NokusCore.xcframework"

echo "== Fertig: $OUT"
ls -la "$OUT"
