#!/usr/bin/env bash
# Richtet den Pre-Commit-Hook ein (einmal pro Klon ausführen).
set -euo pipefail
ROOT="$(git rev-parse --show-toplevel)"
cat > "$ROOT/.git/hooks/pre-commit" << 'EOF'
#!/usr/bin/env bash
exec bash "$(git rev-parse --show-toplevel)/scripts/check-no-schooldata.sh" --staged
EOF
chmod +x "$ROOT/.git/hooks/pre-commit"
echo "Pre-Commit-Hook eingerichtet."
