#!/usr/bin/env bash
# Bricht ab, wenn Dateien im Repository liegen, die echte Schuldaten enthalten könnten.
# Läuft in CI und als Pre-Commit-Hook (scripts/install-hooks.sh).
set -euo pipefail

if git rev-parse --verify HEAD >/dev/null 2>&1 && [ "${1:-}" = "--staged" ]; then
  FILES=$(git diff --cached --name-only --diff-filter=ACM)
else
  FILES=$(git ls-files)
fi

BAD=$(printf '%s\n' "$FILES" | grep -E -i '\.(not|znot|enm|enz|nokus-backup)$|schuelerliste|klassenliste' || true)
PLANNING=$(printf '%s\n' "$FILES" | grep -E '^(CLAUDE\.md|README\.md|DESIGN\.md|[Bb]acklog\.md|0[01] |[1-4]0 )' || true)

if [ -n "$BAD" ]; then
  echo "Abbruch: mögliche Schuldaten im Repository:"; echo "$BAD"; exit 1
fi
if [ -n "$PLANNING" ]; then
  echo "Abbruch: Planungsdateien gehören nicht ins Repository:"; echo "$PLANNING"; exit 1
fi
echo "OK: keine Schuldaten, keine Planungsdateien."
