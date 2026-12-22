#!/usr/bin/env bash
# Brückentests Swift ↔ Rust (apps/ios/Tests) direkt auf dem Mac, ohne iOS-Simulator.
#
# Die Tests nutzen nur die UniFFI-Bindings und Foundation, nichts vom iPad. Der Simulator auf dem
# GitHub-Mac hing am 20., 21. und 22.12.2026 zwischen Simulatorstart und Testbeginn (bis über eine
# Stunde, macOS-Minuten zählen zehnfach). Hier laufen dieselben Testdateien mit denselben Bindings
# als Swift-Paket gegen die Mac-Bibliothek des Kerns, die scripts/build-ios-core.sh für die
# Binding-Erzeugung ohnehin baut.
#
# Aufruf aus dem Repo-Stamm, nach scripts/build-ios-core.sh. Läuft nur auf macOS.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GEN="$ROOT/apps/ios/Generated"
PROFILE="${PROFILE:-release}"
LIB="${NOKUS_HOST_LIB:-$ROOT/core/target/$PROFILE/libnokus_ffi.a}"
LIMIT="${NOKUS_TEST_LIMIT:-600}"

test -f "$LIB" || { echo "::error::Mac-Bibliothek fehlt: $LIB (erst scripts/build-ios-core.sh)"; exit 1; }
test -d "$GEN/Swift" || { echo "::error::Swift-Bindings fehlen in $GEN (erst scripts/build-ios-core.sh)"; exit 1; }

# Bricht nach $1 Sekunden ab und beendet dabei die ganze Prozessgruppe. Ein einfaches
# `alarm; exec` beendet nur den ersten Prozess; Kindprozesse hielten die Ausgabe offen und der
# Schritt lief bis zum Zeitlimit von GitHub weiter (22.12.2026).
limit() {
  perl -e '
    my $t = shift;
    my $pid = fork() // die "fork: $!";
    if ($pid == 0) { setpgrp(0, 0); exec(@ARGV) or die "exec: $!"; }
    $SIG{ALRM} = sub { print STDERR "== Zeitlimit von $t s erreicht, Tests abgebrochen\n"; kill("KILL", -$pid); exit 124; };
    alarm($t);
    waitpid($pid, 0);
    exit($? & 127 ? 128 + ($? & 127) : $? >> 8);
  ' "$@"
}

PKG="$(mktemp -d)/BridgeTests"
mkdir -p "$PKG/Sources/nokus_ffiFFI" "$PKG/Tests/CoreBridgeTests"
cp "$GEN/headers/"*.h "$PKG/Sources/nokus_ffiFFI/"
cp "$GEN/headers/module.modulemap" "$PKG/Sources/nokus_ffiFFI/module.modulemap"
# Bindings und Tests in dasselbe Modul, wie im Xcode-Testziel (project.yml, NoKuSTests)
cp "$GEN/Swift/"*.swift "$ROOT/apps/ios/Tests/"*.swift "$PKG/Tests/CoreBridgeTests/"

# Swift-Sprachmodus 5 wie in der App (UniFFI-Code ist noch nicht Swift-6-streng)
cat > "$PKG/Package.swift" <<EOF
// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "BridgeTests",
    platforms: [.macOS(.v14)],
    targets: [
        .systemLibrary(name: "nokus_ffiFFI", path: "Sources/nokus_ffiFFI"),
        .testTarget(
            name: "CoreBridgeTests",
            dependencies: ["nokus_ffiFFI"],
            path: "Tests/CoreBridgeTests",
            linkerSettings: [
                .unsafeFlags(["$LIB"]),
                .linkedFramework("Security", .when(platforms: [.macOS])),
                .linkedFramework("CoreFoundation", .when(platforms: [.macOS])),
                .linkedLibrary("iconv", .when(platforms: [.macOS])),
                // Nur für einen Gegencheck unter Linux (Docker): dort nutzt SQLCipher OpenSSL
                .linkedLibrary("crypto", .when(platforms: [.linux])),
            ]
        ),
    ]
)
EOF

echo "== Brückentests ($(date +%T)), Bibliothek: $LIB"
cd "$PKG"
set +e
limit "$LIMIT" swift test
RC=$?
set -e
echo "== Ende der Brückentests ($(date +%T)), Exit $RC"
exit $RC
