#!/usr/bin/env bash
# Test of wm_focus_scenario.sh: it passes under openbox, and refuses to run (never skips) without it.
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }

# No openbox on PATH: failure with a clear message.
out=$(PATH=/nonexistent /bin/bash ./wm_focus_scenario.sh 2>&1) && fail "scenario passed without openbox"
case $out in *"openbox not found"*) ;; *) fail "unclear message without openbox: $out" ;; esac

# The scenario itself: it checks that openbox manages the Vigie window (_NET_ACTIVE_WINDOW) before any case.
./wm_focus_scenario.sh || fail "wm_focus_scenario.sh failed"
echo "wm_focus_scenario_test: ok"
