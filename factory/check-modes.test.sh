#!/usr/bin/env bash
# Tests of factory/check-modes.sh, on throwaway Git repositories.
#   bash factory/check-modes.test.sh
set -uo pipefail

CHECK="$(cd "$(dirname "$0")" && pwd)/check-modes.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
failures=0

# New empty repository, with core.fileMode=false as on Windows.
new_repo() {
  rm -rf "$TMP/r"
  git init -q "$TMP/r"
  git -C "$TMP/r" config core.fileMode false
  git -C "$TMP/r" config core.autocrlf false
}

# Adds a file to the index with the requested mode: +x (100755) or -x (100644).
add_file() {
  mkdir -p "$TMP/r/$(dirname "$1")"
  echo 'echo x' >"$TMP/r/$1"
  git -C "$TMP/r" add -- "$1"
  git -C "$TMP/r" update-index --chmod="$2" -- "$1"
}

expect() {
  local want="$1" label="$2" rc=0
  (cd "$TMP/r" && bash "$CHECK" >/dev/null 2>&1) || rc=$?
  if [ "$rc" = "$want" ]; then echo "ok   $label"
  else echo "FAIL $label (code $rc, expected $want)"; failures=$((failures + 1)); fi
}

new_repo
expect 0 "repository without scripts: accepted"

new_repo; add_file run.sh +x; add_file factory/bin/x.sh +x; add_file .githooks/commit-msg +x
expect 0 "scripts and hooks at 100755: accepted"

new_repo; add_file run.sh -x
expect 1 "root script at 100644: rejected"

new_repo; add_file factory/bin/x.sh +x; add_file factory/hooks/y.sh -x
expect 1 "script in a subfolder at 100644: rejected"

new_repo; add_file .githooks/commit-msg -x
expect 1 "Git hook without extension at 100644: rejected"

new_repo; add_file run.sh +x; add_file README.md -x; add_file factory/plugins.lock -x
expect 0 "non-script files at 100644: ignored"

echo
if [ "$failures" -eq 0 ]; then echo "✓ check-modes.sh: all tests pass"
else echo "✗ check-modes.sh: $failures failure(s)"; exit 1; fi
