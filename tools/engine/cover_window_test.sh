#!/usr/bin/env bash
# Test of cover_window.py under Xvfb: bad arguments and X protocol errors exit 2 (fixture unusable), not 1.
set -uo pipefail
self=$(readlink -f "$0"); cd "$(dirname "$0")"; here=$PWD
fail() { echo "FAIL: $*" >&2; exit 1; }

cases() {
  python3 -I -B "$here/cover_window.py" 0 0 10 </dev/null >/dev/null 2>&1; rc=$?
  [ "$rc" -eq 2 ] || fail "wrong argument count should exit 2, got $rc"
  python3 -I -B "$here/cover_window.py" 0 0 zero 10 </dev/null >/dev/null 2>&1; rc=$?
  [ "$rc" -eq 2 ] || fail "non-numeric argument should exit 2, got $rc"
  # A zero width is rejected by the server with BadValue.
  err=$(python3 -I -B "$here/cover_window.py" 0 0 0 10 </dev/null 2>&1 >/dev/null); rc=$?
  [ "$rc" -eq 2 ] || fail "X protocol error should exit 2, got $rc"
  [ "$(printf '%s\n' "$err" | wc -l)" -eq 1 ] || fail "expected one stderr line, got: $err"
  out=$(python3 -I -B "$here/cover_window.py" 0 0 50 50 </dev/null 2>&1); rc=$?
  [ "$rc" -eq 0 ] && [ "$out" = ready ] || fail "valid cover should print ready and exit 0, got rc=$rc out=$out"
}
if [ "${1:-}" = --cases ]; then cases; exit 0; fi
command -v xvfb-run >/dev/null || fail "xvfb-run not found"
xvfb-run -a -s "-noreset -screen 0 1024x768x24" bash "$self" --cases || exit 1
echo "cover_window_test: ok"
