#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
VIGIE_REQUIRE_X11=1 xvfb-run -a cargo test -p vigie-adapter-wry --test x11 --locked

# Window-manager run (ADR-0007 §6): deactivated window keeps the draft. An absent openbox is a failure.
command -v openbox >/dev/null || { echo "x11_test: openbox not found" >&2; exit 1; }
VIGIE_REQUIRE_X11=1 VIGIE_X11_WM=1 xvfb-run -a bash -c 'openbox >/dev/null 2>&1 & wm=$!; ok=0; for _ in $(seq 50); do python3 -I "$1" wm >/dev/null 2>&1 && ok=1 && break; sleep 0.1; done; [ $ok = 1 ] || { echo "x11_test: openbox did not take over" >&2; kill $wm; exit 1; }; rc=0; cargo test -p vigie-adapter-wry --test x11 --locked || rc=$?; kill $wm; exit $rc' _ "$(dirname "$0")/wm_probe.py"

tools/engine/shell_scenario.sh
