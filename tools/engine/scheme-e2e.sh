#!/usr/bin/env bash
# Replayable end-to-end check of the OS colour scheme (story #1032): the shell follows the portal's `color-scheme`.
# Usage: scheme-e2e.sh        Requirements: cargo build --release -p vigie-shell (or BIN=...), Xvfb + xvfb-run, dbus-daemon,
#   python3 with gi (PyGObject), strace.
# Runs on a PRIVATE session bus (never the user's) with a fake org.freedesktop.portal.Settings (scheme_portal.py) whose
# value this script controls. One verdict line per scenario:
#   start-dark          stored theme System, portal says dark (1)  -> sidebar pixel is the Dark sidebar-bg
#   change-while-running portal emits SettingChanged light (2)     -> sidebar pixel becomes the Light sidebar-bg, no restart
#   no-portal           nothing owns the portal name               -> Light used, shell alive (the notice is derived by the app from the error)
#   strace              `strace -f -e trace=connect` over start + 4 theme changes (card and gradient on) + one scheme change
#                       -> 0 AF_INET/AF_INET6 connects, with a positive control: the same filter must see an inet connect made on purpose
# Verdicts: PASS, FAIL or NOT-VERIFIED (an unreadable pixel or a failed control is never PASS or FAIL).
# Exit: 0 all PASS, 1 any FAIL or NOT-VERIFIED, 2 environment missing (no Xvfb, no gi, ...).
# Expected colours come from SIDEBAR_BG of ui_drive.py (`sidebar-colour`), not from copies here.
# One trap tears down the bus, the portal, Xvfb and the temp dir. Sourced by scheme-e2e_test.sh: only the helpers run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

# pixel_verdict <expected #rrggbb> <observed>: an unreadable pixel (`none` or empty) is NOT-VERIFIED.
pixel_verdict() {
  case ${2:-} in ""|none) echo NOT-VERIFIED ;; "$1") echo PASS ;; *) echo FAIL ;; esac
}

# alive_verdict <pixel verdict> <alive 0|1>: a dead shell is FAIL whatever the pixel says.
alive_verdict() { if [ "$2" = 1 ]; then echo "$1"; else echo FAIL; fi; }

# inet_connect_count <strace output>: connect lines to an AF_INET or AF_INET6 address (0 for a missing file).
inet_connect_count() { local n; n=$(grep -cE 'sa_family=AF_INET6?[,}]' "$1" 2>/dev/null || true); echo "${n:-0}"; }

# change_verdict <verdict before the change> <verdict after>: Light after the change proves nothing unless the
# initial Dark was seen (Light is also the fallback of a shell that ignores the portal).
change_verdict() { if [ "$1" = PASS ]; then echo "$2"; else echo NOT-VERIFIED; fi; }

# net_verdict <shell inet connects> <control inet connects>: with no connect seen by the control, 0 proves nothing.
net_verdict() { if [ "${2:-0}" -lt 1 ]; then echo NOT-VERIFIED; elif [ "${1:-0}" = 0 ]; then echo PASS; else echo FAIL; fi; }

# exit_code <verdict>...: 0 when every verdict is PASS, else 1.
exit_code() { local v; for v in "$@"; do [ "$v" = PASS ] || { echo 1; return; }; done; echo 0; }

# report <name> <verdict> <detail>: the verdict line; records the verdict in $VERDICTS.
report() { echo "$1 $3 verdict=$2"; VERDICTS+=("$2"); }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/scheme-e2e.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"

if [ "${1:-}" != --inner ]; then
  missing=()
  for c in Xvfb xvfb-run dbus-daemon strace python3 pgrep; do command -v "$c" >/dev/null || missing+=("$c"); done
  python3 -c 'import gi; gi.require_version("Gio", "2.0"); from gi.repository import Gio' 2>/dev/null || missing+=("python3-gi")
  [ -x "$BIN" ] || missing+=("$BIN (cargo build --release -p vigie-shell)")
  [ ${#missing[@]} = 0 ] || { echo "scheme-e2e: environment missing: ${missing[*]}" >&2; exit 2; }
  exec xvfb-run -a -s "-screen 0 1280x800x24" "$SELF" --inner
fi

source tools/engine/measure-shell.sh
UI="$ROOT/tools/engine/ui_drive.py"
T=$(mktemp -d)
VERDICTS=()
BUS_PID="" PORTAL_PID=""
cleanup() {
  local p
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  wait 2>/dev/null || true
  rm -rf "$T"
}
trap cleanup EXIT
temp_home
printf 'theme = "system"\naccent = "blue"\nbackdrop = "tint"\ncard = false\n' >"$XDG_CONFIG_HOME/vigie/appearance.toml"

# Private session bus; the service file makes the portal name activatable, and activation fails (as with no portal installed).
mkdir "$T/services"
printf '[D-BUS Service]\nName=org.freedesktop.portal.Desktop\nExec=/bin/false\n' >"$T/services/portal.service"
printf '<busconfig><type>session</type><listen>unix:path=%s/bus</listen><auth>EXTERNAL</auth><servicedir>%s/services</servicedir><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>' "$T" "$T" >"$T/bus.conf"
dbus-daemon --config-file="$T/bus.conf" --nofork >/dev/null 2>&1 &
poll 5 test -S "$T/bus" || { echo "scheme-e2e: private bus did not start" >&2; exit 2; }
export DBUS_SESSION_BUS_ADDRESS="unix:path=$T/bus"

portal_start() {
  echo "$1" >"$T/value"
  python3 -I "$ROOT/tools/engine/scheme_portal.py" "$T/value" >"$T/portal.out" 2>&1 &
  PORTAL_PID=$!
  poll 10 grep -q READY "$T/portal.out" || { cat "$T/portal.out" >&2; return 1; }
}
portal_stop() { [ -z "$PORTAL_PID" ] || { kill "$PORTAL_PID" 2>/dev/null || true; wait "$PORTAL_PID" 2>/dev/null || true; PORTAL_PID=""; }; }
portal_set() { echo "$1" >"$T/value"; kill -USR1 "$PORTAL_PID"; }

colour() { python3 -I "$UI" sidebar-colour "$1"; }
sidebar() { drive sidebar-pixel 2>/dev/null || echo none; }
sidebar_is() { [ "$(sidebar)" = "$1" ]; }
# await <#rrggbb>: the sidebar shows that colour within 5 s; prints what was last read.
await() { poll 5 sidebar_is "$1" || true; sidebar; }
shell_alive() { kill -0 "$SPID" 2>/dev/null && pgrep -P "$SPID" >/dev/null && echo 1 || echo 0; }

LIGHT=$(colour light); DARK=$(colour dark)

echo "=== start-dark: stored System, portal dark"
portal_start 1 || exit 2
start start-dark || exit 2
seen=$(await "$DARK"); dark_v=$(pixel_verdict "$DARK" "$seen")
report start-dark "$dark_v" "sidebar=$seen (want $DARK)"
echo "=== change-while-running: portal emits light"
portal_set 2
seen=$(await "$LIGHT"); alive=$(shell_alive)
report change-while-running "$(alive_verdict "$(change_verdict "$dark_v" "$(pixel_verdict "$LIGHT" "$seen")")" "$alive")" "sidebar=$seen (want $LIGHT) alive=$alive; Dark seen before the change: $dark_v"
stop; portal_stop

echo "=== no-portal: nothing owns the portal name"
start no-portal || exit 2
seen=$(await "$LIGHT"); alive=$(shell_alive)
report no-portal "$(alive_verdict "$(pixel_verdict "$LIGHT" "$seen")" "$alive")" "sidebar=$seen (want $LIGHT) alive=$alive; evidence: the portal call can only fail (no owner, activation fails), the stored theme is System, so the app's Light fallback and SystemSchemeUnavailable notice apply; the notice text itself is not read from pixels"
stop

echo "=== strace: connect() over start + 4 theme changes + one scheme change"
printf 'theme = "system"\naccent = "blue"\nbackdrop = "gradient"\ncard = true\n' >"$XDG_CONFIG_HOME/vigie/appearance.toml"
printf '#!/bin/sh\nexec strace --kill-on-exit -f -e trace=connect -o "%s/trace.out" "%s" "$@"\n' "$T" "$BIN" >"$T/strace-bin"
chmod +x "$T/strace-bin"
# Starts Light: the driver's row probe reads the Light palette; the closing Dark proves the scheme change (not the fallback).
portal_start 2 || exit 2
BIN="$T/strace-bin" start strace || exit 2
await "$LIGHT" >/dev/null # the shell is up and Light before the first key
# Four picks by key (arrows also pass through the radios in between: more changes happen, 4 are checked), the last back to System: the portal change below is seen.
pick_out=$(drive theme-pick light dark sage system 2>"$T/pick.err" || true)
[ -s "$T/pick.err" ] && cat "$T/pick.err" >&2
printf '%s\n' "$pick_out"
# each pick counts only when the sidebar shows it (System resolves to Light: the portal says light until the end)
picked=0
for want in "light light" "dark dark" "sage sage" "system light"; do
  read -r name seen_as <<<"$want"
  ! grep -aqx "picked $name sidebar=$seen_as" <<<"$pick_out" || picked=$((picked + 1))
done
pre_system=$(pixel_verdict "$LIGHT" "$(await "$LIGHT")")
portal_set 1
seen=$(await "$DARK")
stop; portal_stop
strace -f -e trace=connect -o "$T/control.out" python3 -I -c 'import socket; s = socket.socket(); s.settimeout(1); s.connect_ex(("127.0.0.1", 9))' || true
shell_n=$(inet_connect_count "$T/trace.out"); control_n=$(inet_connect_count "$T/control.out")
v=$(net_verdict "$shell_n" "$control_n")
# a scheme change that never reached the shell would make the 0 meaningless
[ "$v" != PASS ] || [ "$(pixel_verdict "$DARK" "$seen")" = PASS ] || v=NOT-VERIFIED
# fewer than 4 theme changes driven, or System not back (Light again) before the scheme change: the 0 covers less than claimed
[ "$v" != PASS ] || { [ "$picked" = 4 ] && [ "$pre_system" = PASS ]; } || v=NOT-VERIFIED
report strace "$v" "inet_connects=$shell_n control_inet_connects=$control_n (want 0, control >= 1) theme_changes=$picked (want 4; 3 of 4 seen in pixels, the pick light light shows System's Light already) light_back_on_system=$pre_system sidebar_after_scheme_change=$seen"

exit "$(exit_code "${VERDICTS[@]}")"
