#!/usr/bin/env bash
set -euo pipefail
VIGIE_REQUIRE_X11=1 xvfb-run -a cargo test -p vigie-adapter-wry --test x11 --locked

# Window-manager run (ADR-0007 §6): deactivated window keeps the draft. An absent openbox is a failure.
command -v openbox >/dev/null || { echo "x11_test: openbox not found" >&2; exit 1; }
VIGIE_REQUIRE_X11=1 VIGIE_X11_WM=1 xvfb-run -a bash -c 'openbox >/dev/null 2>&1 & wm=$!; sleep 1; rc=0; cargo test -p vigie-adapter-wry --test x11 --locked || rc=$?; kill $wm; exit $rc'

tools/engine/shell_scenario.sh
