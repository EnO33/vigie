#!/usr/bin/env bash
set -euo pipefail
VIGIE_REQUIRE_X11=1 xvfb-run -a cargo test -p vigie-adapter-wry --test x11 --locked

tools/engine/shell_scenario.sh
