#!/usr/bin/env bash
# Screenshots of the four themes with the card on and off, plus the AI panel (textarea#ai-prompt) per theme (story #945).
# Usage: theme-shots.sh OUT_DIR       Requirements: cargo build --release -p vigie-shell (or BIN=...); xvfb-run, dbus-run-session, python3.
# Per theme and card setting a fresh shell on a stored appearance (gradient backdrop): <theme>-card-<on|off>.png, and with the
# AI panel open <theme>-card-<on|off>-ai.png (one tab: AI_OPEN is only right then, #1034). Review the PNGs by hand, then publish
# with tools/screenshots/publish.sh. Exit 0 when every PNG was written.
# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
CALLER=$PWD
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/theme-shots.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
if [ "${1:-}" != --inner ]; then
  [ -n "${1:-}" ] || { echo "usage: theme-shots.sh OUT_DIR" >&2; exit 2; }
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
n=0
for theme in light dark high-contrast sage; do
  for card in true false; do
    name="$theme-card-$([ $card = true ] && echo on || echo off)"
    printf 'theme = "%s"\naccent = "blue"\nbackdrop = "gradient"\ncard = %s\n' "$theme" "$card" >"$XDG_CONFIG_HOME/vigie/appearance.toml"
    for view in plain ai; do
      start "$name-$view"
      if [ $view = ai ]; then drive ai-open any-theme; file="$OUT/$name-ai.png"; else sleep 2; file="$OUT/$name.png"; fi
      drive shot "$file"
      stop
      echo "wrote $file"; n=$((n + 1))
    done
  done
done
[ "$n" = 16 ] || { echo "theme-shots: $n of 16 PNGs" >&2; exit 1; }
