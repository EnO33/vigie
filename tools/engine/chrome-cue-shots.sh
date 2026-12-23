#!/usr/bin/env bash
# Screenshots of the hover cues and of the closed AI provider select, real WebKit under Xvfb (story #1001).
# Usage: chrome-cue-shots.sh OUT_DIR
#   per theme (Light, Dark, High contrast, Sage), a fresh shell with the default accent (Blue); the theme is chosen in the Appearance section:
#   option-hover   pointer on an option of the open AI provider popup: the pixel at its left edge is the theme's --accent
#   button-hover   pointer on an enabled button: the pixel on its border is the theme's --accent
#   select-closed  popup closed: the face pixel of #ai-provider next to the theme's --control (a mismatch is reported, not fixed)
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, python3.
# Every row prints the raw values and PASS, FAIL or NOT-VERIFIED (a row whose precondition did not hold is never PASS).
# The PNGs are reviewed by hand before they are linked (publish with tools/screenshots/publish.sh).
# Sourced by chrome-cue-shots_test.sh: only the helpers below run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

THEMES="light dark high-contrast sage"

# Copy of crates/vigie-app/src/design.rs: accent_colour(Accent::Blue, theme) and the palette `control` of each theme.
# expected_accent <theme> / expected_control <theme> : the colour as #rrggbb.
expected_accent() {
  case $1 in
    light|sage) echo '#0b57d0' ;; dark) echo '#7fb0ff' ;; high-contrast) echo '#6cb6ff' ;;
    *) echo "expected_accent: unknown theme $1" >&2; return 1 ;;
  esac
}
expected_control() {
  case $1 in
    light|sage) echo '#ffffff' ;; dark) echo '#2c2d32' ;; high-contrast) echo '#000000' ;;
    *) echo "expected_control: unknown theme $1" >&2; return 1 ;;
  esac
}

# shot_names <theme> : the PNGs of one theme, one per line.
shot_names() {
  case $1 in light|dark|high-contrast|sage) ;; *) echo "shot_names: unknown theme $1" >&2; return 1 ;; esac
  printf '%s\n' "$1-option-hover.png" "$1-button-hover.png" "$1-select-closed.png"
}

# value <driver output> <key> : the value of the `key=value` line (empty when absent).
value() { { grep -a "^$2=" "$1" 2>/dev/null | tail -n1; } | cut -d= -f2- || true; }

# cue_ok <precondition yes|other> <observed> <expected> : 1 when the cue may not be called FAIL (precondition not held, or colours equal).
cue_ok() { if [ "$1" != yes ] || [ "$2" = "$3" ]; then echo 1; else echo 0; fi; }
# cue_reached <precondition yes|other> <observed> : 1 when the precondition held and a pixel was read.
cue_reached() { if [ "$1" = yes ] && [ -n "$2" ] && [ "$2" != none ]; then echo 1; else echo 0; fi; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
CALLER=$PWD
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/chrome-cue-shots.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
OUT=${2:-}
if [ "${1:-}" != --inner ]; then
  [ -n "${1:-}" ] || { echo "usage: chrome-cue-shots.sh OUT_DIR" >&2; exit 2; }
  [ -x "$BIN" ] || { echo "missing $BIN: cargo build --release -p vigie-shell" >&2; exit 1; }
  case $1 in /*) ;; *) set -- "$CALLER/$1" ;; esac # relative to the caller, not to the repo root
  mkdir -p "$1"
  # 24-bit screen: the driver reads BGRX pixels; the positions of ui_drive.py are measured on an 800x600 window
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- "$SELF" --inner "$(cd "$1" && pwd)"
fi
T=$(mktemp -d)
cleanup() {
  local p
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  rm -rf "$T"
}
trap cleanup EXIT
temp_home
FAILED=0
LABEL=

for theme in $THEMES; do
  echo "=== $theme: hover cues and closed select"
  card_off "$XDG_CONFIG_HOME" # every theme starts from the same stored state (Blue accent, no card)
  rm -f "$OUT/$theme"-*.png # stale shots of an older run must not count
  start "c-$theme"
  ok=1
  drive cue-shots "$OUT" "$theme" >"$T/cue-$theme.out" 2>"$T/cue-$theme.msg" || ok=0
  sed 's/^/  /' "$T/cue-$theme.out" "$T/cue-$theme.msg"
  stop
  w="$T/cue-$theme.out"
  accent=$(expected_accent "$theme"); control=$(expected_control "$theme")
  switched=no; [ "$(value "$w" theme_observed)" = "$theme" ] && switched=yes
  popup=no; [ "$switched" = yes ] && [ "$ok" = 1 ] && [ "$(value "$w" popup_observed)" = yes ] && popup=yes
  panel=no; [ "$switched" = yes ] && [ "$ok" = 1 ] && [ "$(value "$w" panel_observed)" = yes ] && panel=yes
  for shot in $(shot_names "$theme"); do [ -s "$OUT/$shot" ] || { ok=0; panel=no; popup=no; }; done
  o=$(value "$w" option_hover_pixel); b=$(value "$w" button_hover_pixel); f=$(value "$w" select_face_pixel)
  row "$theme-option-hover" "$(cue_ok "$popup" "$o" "$accent")" "$(cue_reached "$popup" "$o")" "pixel=$o want=$accent (--accent) switched=$switched popup=$popup"
  row "$theme-button-hover" "$(cue_ok "$panel" "$b" "$accent")" "$(cue_reached "$panel" "$b")" "pixel=$b want=$accent (--accent) switched=$switched panel=$panel"
  row "$theme-select-closed" "$(cue_ok "$panel" "$f" "$control")" "$(cue_reached "$panel" "$f")" "face=$f want=$control (--control) switched=$switched panel=$panel; review $OUT/$theme-select-closed.png by hand"
done

exit "$FAILED"
