#!/usr/bin/env bash
# Test of wm_focus_scenario.sh: it passes under openbox, and refuses to run (never skips) without it.
set -uo pipefail
self=$(readlink -f "$0"); cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }

# No openbox on PATH: failure with a clear message.
out=$(PATH=/nonexistent /bin/bash ./wm_focus_scenario.sh 2>&1) && fail "scenario passed without openbox"
case $out in *"openbox not found"*) ;; *) fail "unclear message without openbox: $out" ;; esac

# wm_probe.py hash --samples: one process, distinct digests; bad arguments refused with exit 2, a message and no stdout.
# One Xvfb for all the cases: the test re-runs itself under xvfb-run with --static.
static_cases() {
  probe_static() { python3 -I ./wm_probe.py hash 0 0 50 50 "$@"; }
  local out rc err bad
  out=$(probe_static --samples 3 --interval 0) || fail "hash --samples 3 failed"
  [ -n "$out" ] && [ "$(wc -l <<<"$out")" -eq 1 ] || fail "static screen should give one digest, got: '$out'"
  for bad in "--samples 0" "--samples 51" "--samples 3 --interval -1" "--samples 3 --interval 2" \
             "--samples" "--samples 3 --interval" "--bogus 1" "--samples x"; do
    out=$(probe_static $bad 2>"${TMPDIR:-/tmp}/wm_probe_err.$$"); rc=$?
    err=$(cat "${TMPDIR:-/tmp}/wm_probe_err.$$"); rm -f "${TMPDIR:-/tmp}/wm_probe_err.$$"
    [ "$rc" -eq 2 ] && [ -z "$out" ] && [ -n "$err" ] || fail "'$bad' should exit 2 with a message and no output (rc=$rc, out=$out, err=$err)"
  done
}
if [ "${1:-}" = --static ]; then static_cases; exit 0; fi
xvfb-run -a bash "$self" --static || exit 1

# The scenario itself: it checks that openbox manages the Vigie window (_NET_ACTIVE_WINDOW) before any case.
./wm_focus_scenario.sh || fail "wm_focus_scenario.sh failed"
echo "wm_focus_scenario_test: ok"
