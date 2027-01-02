#!/usr/bin/env bash
# Screenshots of compact mode (story #1117, ADR-0014 "Screenshots"): the chrome hidden and revealed by Ctrl+Shift+S, in both
# densities, under each theme, card on. The AI keys view is never opened, so no key can be on screen.
# Usage: compact-shots.sh OUT_DIR       Requirements: cargo build --release -p vigie-shell (or BIN=...); xvfb-run, dbus-run-session, python3.
# Writes <theme>-<standard|dense>-<hidden|revealed>.png (16 files). Review the PNGs by hand, then publish with tools/screenshots/publish.sh.
# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
CALLER=$PWD
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/compact-shots.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
if [ "${1:-}" != --inner ]; then
  [ -n "${1:-}" ] || { echo "usage: compact-shots.sh OUT_DIR" >&2; exit 2; }
  [ -x "$BIN" ] || { echo "missing $BIN: cargo build --release -p vigie-shell" >&2; exit 2; }
  case $1 in /*) ;; *) set -- "$CALLER/$1" ;; esac
  mkdir -p "$1"
  NOSVC_CONF=$(nosvc_conf); export NOSVC_CONF
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session --config-file="$NOSVC_CONF" -- "$SELF" --inner "$(cd "$1" && pwd)"
fi
OUT=$2
T=$(mktemp -d)
trap 'for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done; rm -rf "$T" "${NOSVC_CONF:-}"' EXIT
temp_home
for theme in light dark high-contrast sage; do
  for density in standard dense; do
    store_appearance "$theme" blue gradient true "$XDG_CONFIG_HOME" true "$density"
    start "$theme-$density"
    sleep 2
    drive shot "$OUT/$theme-$density-hidden.png"
    python3 -I "$ROOT/tools/engine/xtest_input.py" chord ctrl,shift s
    sleep 1
    drive shot "$OUT/$theme-$density-revealed.png"
    stop
    echo "wrote $OUT/$theme-$density-{hidden,revealed}.png"
  done
done
