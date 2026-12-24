#!/usr/bin/env bash
# Restart run of the stored appearance, real WebKit under Xvfb (story #994, AC3 of #943).
# Usage: appearance-restart.sh OUT_DIR
#   restart     fresh profile (Light), Dark picked through the UI, Vigie stopped and started again on the same profile:
#               Dark shows and appearance.toml says theme = "dark"
#   unreadable  malformed appearance.toml, Appearance section opened: the defaults show (Light sidebar); the PNG
#               OUT_DIR/unreadable-notice.png is reviewed by hand (the notice text is not read from the pixels)
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, python3.
# Every row prints the raw values and PASS, FAIL or NOT-VERIFIED (a row whose precondition did not hold is never PASS).
# Sourced by appearance-restart_test.sh: only the helpers below run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

# picked_seen <theme-pick output> <theme> : 1 when the pick of <theme> was seen on screen (`picked T sidebar=T`), else 0.
picked_seen() { grep -aqx "picked $2 sidebar=$2" "$1" 2>/dev/null && echo 1 || echo 0; }

# restart_checks <picked 0|1> <theme shown after the restart> <stored theme> : arguments of `row` (ok, reached).
# Pick not observed: a driver problem, so only a shown/stored mismatch (a real inconsistency) is a FAIL.
restart_checks() {
  if [ "$1" = 1 ]; then echo "$([ "$2" = dark ] && [ "$3" = dark ] && echo 1 || echo 0) 1"
  else echo "$([ -n "$2" ] && [ "$2" = "$3" ] && echo 1 || echo 0) 0"; fi
}

# unreadable_checks <theme shown> <driven 0|1> : arguments of `row` (ok, reached).
unreadable_checks() { echo "$([ "$1" = light ] && echo 1 || echo 0) $2"; }

# shown_theme : theme whose sidebar colour is on screen now (empty when none is known). Needs $LIGHT, $DARK, $T, $LABEL.
shown_theme() {
  case $(drive sidebar-pixel 2>/dev/null) in
    "$LIGHT") echo light ;; "$DARK") echo dark ;; *) echo ;;
  esac
}
drawn() { [ -n "$(shown_theme)" ]; }
shown_dark() { [ "$(shown_theme)" = dark ]; }
stored_dark() { [ "$(stored_theme "$XDG_CONFIG_HOME")" = dark ]; }

# stored_theme <config home> : the `theme` value of appearance.toml (empty when absent).
stored_theme() { { grep -a '^theme *=' "$1/vigie/appearance.toml" 2>/dev/null | head -n1; } | cut -s -d'"' -f2 || true; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
CALLER=$PWD
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/appearance-restart.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
OUT=${2:-}
if [ "${1:-}" != --inner ]; then
  [ -n "${1:-}" ] || { echo "usage: appearance-restart.sh OUT_DIR" >&2; exit 2; }
  for c in xvfb-run dbus-run-session python3; do command -v "$c" >/dev/null || { echo "appearance-restart: $c missing" >&2; exit 2; }; done
  [ -x "$BIN" ] || { echo "appearance-restart: missing $BIN (cargo build --release -p vigie-shell)" >&2; exit 2; }
  case $1 in /*) ;; *) set -- "$CALLER/$1" ;; esac # relative to the caller, not to the repo root
  mkdir -p "$1"
  # own session bus without activatable services: no host portal (colour scheme) or Secret Service starts on demand
  NOSVC_CONF=$(nosvc_conf); export NOSVC_CONF
  # 24-bit screen: the driver reads BGRX pixels; the positions of ui_drive.py are measured on an 800x600 window
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session --config-file="$NOSVC_CONF" -- "$SELF" --inner "$(cd "$1" && pwd)"
fi
T=$(mktemp -d)
cleanup() {
  local p
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  rm -rf "$T" "${NOSVC_CONF:-}"
}
trap cleanup EXIT
temp_home # card_off: Light, no card
FAILED=0
LABEL=
LIGHT=$(colour light)
DARK=$(colour dark)

echo "=== restart: pick Dark, restart on the same profile"
start restart-1 || exit 2
drive theme-pick dark >"$T/pick.out" 2>"$T/pick.msg" || true
sed 's/^/  /' "$T/pick.out" "$T/pick.msg"
picked=$(picked_seen "$T/pick.out" dark)
# the save runs after the paint, in another process: wait for it before the kill
[ "$picked" = 0 ] || poll 5 stored_dark || true
stop
start restart-2 || exit 2
poll 20 shown_dark || poll 1 drawn || true # a Light first frame must not end the wait
after=$(shown_theme)
stop
stored=$(stored_theme "$XDG_CONFIG_HOME")
# shellcheck disable=SC2046
row restart $(restart_checks "$picked" "$after" "$stored") "pick_seen=$picked shown_after_restart=${after:-none} stored_theme=${stored:-none} (want 1 dark dark)"

echo "=== unreadable: malformed appearance.toml, Appearance section open"
# the malformed file also drops card = false: this row runs with the default card inset, which the probes do not assume (poll.sh); it passes, check it if the probe moves
printf 'theme = [this is not toml\n' >"$XDG_CONFIG_HOME/vigie/appearance.toml"
start unreadable || exit 2
poll 20 drawn || true
driven=1
drive theme-pick >/dev/null 2>"$T/open.msg" || driven=0 # no theme: opens the section only
sed 's/^/  /' "$T/open.msg"
rm -f "$OUT/unreadable-notice.png"
drive shot "$OUT/unreadable-notice.png" || driven=0
shown=$(shown_theme)
stop
# shellcheck disable=SC2046
row unreadable $(unreadable_checks "$shown" "$driven") "driven=$driven shown=${shown:-none} (want light); review $OUT/unreadable-notice.png by hand before linking it"

exit "$FAILED"
