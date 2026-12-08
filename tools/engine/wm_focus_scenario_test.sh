#!/usr/bin/env bash
# Test of wm_focus_scenario.sh: it passes under openbox, and refuses to run (never skips) without it.
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }

# No openbox on PATH: failure with a clear message.
out=$(PATH=/nonexistent /bin/bash ./wm_focus_scenario.sh 2>&1) && fail "scenario passed without openbox"
case $out in *"openbox not found"*) ;; *) fail "unclear message without openbox: $out" ;; esac

# wm_probe.py hash --samples: one process, distinct digests; bounds refused with exit 2 and nothing on stdout.
probe_static() { # ARGS...: wm_probe.py hash on a static Xvfb screen
  xvfb-run -a python3 -I ./wm_probe.py hash 0 0 50 50 "$@"
}
out=$(probe_static --samples 3 --interval 0) || fail "hash --samples 3 failed"
[ "$(wc -l <<<"$out")" -eq 1 ] || fail "static screen should give one digest, got: $out"
for bad in "--samples 0" "--samples 51" "--samples 3 --interval -1" "--samples 3 --interval 2"; do
  out=$(probe_static $bad 2>/dev/null); rc=$?
  [ "$rc" -eq 2 ] && [ -z "$out" ] || fail "'$bad' should exit 2 with no output (rc=$rc, out=$out)"
done

# The scenario itself: it checks that openbox manages the Vigie window (_NET_ACTIVE_WINDOW) before any case.
./wm_focus_scenario.sh || fail "wm_focus_scenario.sh failed"
echo "wm_focus_scenario_test: ok"
