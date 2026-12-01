#!/usr/bin/env bash
# SessionStart hook: injects the reality of the moment into the agent's context
# (date, toolchain, resolved versions) to counter its cutoff date.
set -uo pipefail
echo "## Factual context (injected at startup, takes precedence over your memory)"
echo "- Today's date: $(date +%F)"
echo "- $(rustc -V 2>/dev/null || echo 'rustc missing')"
echo "- $(cargo -V 2>/dev/null || echo 'cargo missing')"
echo "- Resolved direct dependencies (Cargo.lock):"
cargo tree --workspace --depth 1 --edges normal --prefix none 2>/dev/null \
  | grep -v ' (/' | grep -v '^vigie-\|^xtask' | sort -u | sed 's/^/  - /'
echo "- Your knowledge of APIs may be outdated: check in ~/.cargo/registry/src/ (docs/engineering/FRESHNESS.md)."
