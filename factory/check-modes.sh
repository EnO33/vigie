#!/usr/bin/env bash
# Fails if a script (*.sh) or a Git hook (.githooks/*) is not 100755 in the index.
# Cause: on Windows (core.fileMode=false), git records new files as 100644;
# on Linux (container), git then ignores the hooks and refuses to run the scripts.
#   bash factory/check-modes.sh      (tests: bash factory/check-modes.test.sh)
set -euo pipefail

# "git ls-files -s" format: <mode> <object> <stage>\t<path>
bad="$(git ls-files -s -- '*.sh' '.githooks/*' | awk -F '\t' '{ split($1, m, " "); if (m[1] != "100755") print m[1] "  " $2 }')"
if [ -n "$bad" ]; then
  echo "non-executable files in the index (expected 100755):"
  echo "$bad"
  echo "fix: git update-index --chmod=+x <file>"
  exit 1
fi
echo "modes: scripts and hooks are 100755"
