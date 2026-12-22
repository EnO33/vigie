#!/usr/bin/env bash
# Keyboard-driven screenshots of the Appearance section and of the AI keys view, real WebKit under Xvfb (story #988).
# Usage: appearance-shots.sh OUT_DIR
#   per theme (Light, Dark, High contrast, Sage), a fresh shell; the theme is chosen with the keys in the section itself:
#   T-reach  every radio and the card checkbox of the four groups is reached by keys alone, one PNG per focused control
#   T-ring   the focus ring (var(--accent), :focus-visible) shows on each PNG (accent pixels on both sides of the control)
#   T-close  closed with the keyboard: the focus is back on #appearance-open, one more Enter reopens the section
#   keys     one test key saved with keys-set, PNG of the AI keys view: the view shows it as configured and no field shows text
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, gnome-keyring-daemon, python3.
# Every row prints the raw values and PASS, FAIL or NOT-VERIFIED (a row whose precondition did not hold is never PASS).
# The PNGs are reviewed by hand before they are linked (publish with tools/screenshots/publish.sh).
# Sourced by appearance-shots_test.sh: only the helpers below run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

THEMES="light dark high-contrast sage"

# shot_name <theme> <group> <n> : file name of the PNG of the nth control of a group, as appearance-walk writes it.
shot_name() { echo "$1-$2-$3.png"; }

# expected_shots <theme> : PNGs of one walk. The theme group goes down the 5 options (System first), then up to the wanted theme;
# then 5 accents, 2 backdrops, 1 card.
expected_shots() {
  local up
  case $1 in
    light) up=3 ;; dark) up=2 ;; high-contrast) up=1 ;; sage) up=0 ;;
    *) echo "expected_shots: unknown theme $1" >&2; return 1 ;;
  esac
  echo $((5 + up + 5 + 2 + 1))
}

# shot_count <walk output> <ring|reached> <yes|no|unknown> : `shot FILE ring=<v> reached=<v>` lines with that value (0 for a missing file).
shot_count() { local n; n=$(grep -ac "^shot .* $2=$3\( \|\$\)" "$1" 2>/dev/null || true); echo "${n:-0}"; }

# value <walk output> <key> : the value of the `key=value` line (empty when absent).
value() { { grep -a "^$2=" "$1" 2>/dev/null | tail -n1; } | cut -d= -f2- || true; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
CALLER=$PWD
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/appearance-shots.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
PASSWORD=throwaway-password
OUT=${2:-}
if [ "${1:-}" != --inner ]; then
  [ -n "${1:-}" ] || { echo "usage: appearance-shots.sh OUT_DIR" >&2; exit 2; }
  [ -x "$BIN" ] || { echo "missing $BIN: cargo build --release -p vigie-shell" >&2; exit 1; }
  case $1 in /*) ;; *) set -- "$CALLER/$1" ;; esac # relative to the caller, not to the repo root
  mkdir -p "$1"
  # 24-bit screen: the driver reads BGRX pixels; the positions of ui_drive.py are measured on an 800x600 window
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- "$SELF" --inner "$(cd "$1" && pwd)"
fi
source tools/engine/measure-shell.sh
T=$(mktemp -d)
PRE_PIDS=$(keyring_snapshot)
cleanup() {
  local p
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  keyring_kill_since "$PRE_PIDS"
  rm -rf "$T"
}
trap cleanup EXIT
temp_home
keyring_start_unlocked "$PASSWORD" || exit 1
FAILED=0
LABEL=

for theme in $THEMES; do
  echo "=== $theme: Appearance section with the keyboard alone"
  card_off "$XDG_CONFIG_HOME" # the walk saves its choices (Orange accent...): every theme starts from the same stored state
  rm -f "$OUT/$theme"-*.png # stale shots of an older run must not count
  start "w-$theme"
  ok=1
  drive appearance-walk "$OUT" "$theme" >"$T/walk-$theme.out" 2>"$T/walk-$theme.msg" || ok=0
  sed 's/^/  /' "$T/walk-$theme.out" "$T/walk-$theme.msg"
  stop
  want=$(expected_shots "$theme")
  w="$T/walk-$theme.out"
  have=$(grep -ac '^shot ' "$w" || true) # the walk's own shot lines: stale PNGs of older runs do not count
  yes=$(shot_count "$w" ring yes); no=$(shot_count "$w" ring no); unknown=$(shot_count "$w" ring unknown)
  r_yes=$(shot_count "$w" reached yes); r_no=$(shot_count "$w" reached no)
  # reach: every shot carries a proof that the focus was on that control (ring, or the checked dot of a radio); no proof is NOT-VERIFIED
  row "$theme-reach" "$([ "$ok" = 1 ] && [ "$have" = "$want" ] && [ "$r_no" = 0 ] && echo 1 || echo 0)" "$([ "$r_yes" = "$want" ] && echo 1 || echo 0)" "walk_ok=$ok opener_tabs=$(value "$w" opener_tabs) shots=$have (want $want) reached_yes=$r_yes reached_no=$r_no (want yes=$want)"
  observed=$(value "$w" theme_observed)
  row "$theme-ring" "$([ "$no" = 0 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$unknown" = 0 ] && [ "$yes" = "$want" ] && [ "$observed" = "$theme" ] && echo 1 || echo 0)" "ring_yes=$yes ring_no=$no ring_unknown=$unknown (want yes=$want) theme_observed=$observed (want $theme)"
  closed=$(value "$w" closed_focus_on_opener); reopened=$(value "$w" reopened)
  row "$theme-close" "$([ "$closed" != no ] && [ "$reopened" != no ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$closed" = yes ] && [ "$reopened" = yes ] && echo 1 || echo 0)" "closed_focus_on_opener=$closed reopened=$reopened (want yes yes)"
done

echo "=== keys: AI keys view with one saved test key"
card_off "$XDG_CONFIG_HOME" # same stored state as the walks started from, not the last walk
start keys
ok=1
drive keys-open && drive keys-set 0 sk-vigie-shot-key || ok=0
drive shot "$OUT/keys-view.png" || ok=0
view=$(drive keys-view-check 0 2>"$T/view.msg") || ok=0
echo "  $view"; sed 's/^/  /' "$T/view.msg"
stop
row keys "$([ "$view" = "configured=yes field_text=no" ] && echo 1 || echo 0)" "$ok" "driven=$ok $view (want configured=yes field_text=no); review $OUT/keys-view.png by hand before linking it"

exit "$FAILED"
