#!/usr/bin/env bash
# Theme measures of the appearance epic (story #945), card and gradient on, real WebKit under Xvfb.
# Usage: theme-measure.sh [switch|restart]       (the strace measure is scheme-e2e.sh: its `strace` scenario)
#   switch   20 switches Light <-> Dark by arrow key from the Appearance section: per switch, the time from the key to the
#            new sidebar colour (chrome class) and to a changed pixel of the window background (repainted); median and p95
#            of the slower of the two, target < 200 ms. The key's XTest delivery is inside the time (an upper bound).
#   restart  one walk over theme, accent, backdrop and card (appearance-walk): same shell and WebKit processes (pid and start time)
#            before and after, the ready marker printed once: 0 restarts.
# Requirements: cargo build --release -p vigie-shell (or BIN=...); xvfb-run, dbus-run-session, python3.
# Verdicts: PASS, FAIL or NOT-VERIFIED. Exit 0 all PASS, 1 otherwise, 2 environment missing.
# Sourced by theme-measure_test.sh: only the helpers run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

# percentile <p> <v>...: nearest-rank percentile of the numbers.
percentile() {
  local p=$1; shift
  printf '%s\n' "$@" | sort -g | awk -v p="$p" '{ v[NR] = $1 } END { r = int((p * NR + 99) / 100); if (r < 1) r = 1; print v[r] }'
}

# switch_values <driver output>: per switch the slower of chrome_ms and margin_ms, `none` when either was not seen.
switch_values() {
  grep -a '^switch ' "$1" | sed 's/.*chrome_ms=\([^ ]*\) margin_ms=\(.*\)$/\1 \2/' |
    awk '{ if ($1 == "none" || $2 == "none") print "none"; else print ($1 > $2 ? $1 : $2) }' | paste -sd' '
}

# switch_verdict <p95 ms> <seen> <wanted>: every switch seen, p95 under 200 ms.
switch_verdict() { if [ "$2" != "$3" ]; then echo NOT-VERIFIED; elif awk -v v="$1" 'BEGIN { exit !(v < 200) }'; then echo PASS; else echo FAIL; fi; }

# restart_verdict <processes before> <after>: an empty snapshot proves nothing.
restart_verdict() { if [ -z "$1" ]; then echo NOT-VERIFIED; elif [ "$1" = "$2" ]; then echo PASS; else echo FAIL; fi; }

# walk_verdict <walk output> <base verdict>: PASS only when the card really toggled and every accent, backdrop and card control was reached.
walk_verdict() {
  if [ "$2" != PASS ]; then echo "$2"; return; fi
  # 5 accents + 2 backdrops + 1 card: fewer lines than that would pass on missing observations
  local shots reached
  shots=$(grep -ac '^shot .*-\(accent\|backdrop\|card\)-' "$1" || true); reached=$(grep -ac '^shot .*-\(accent\|backdrop\|card\)-.* reached=yes$' "$1" || true)
  if grep -aq '^card_toggled=yes$' "$1" && [ "$shots" = 8 ] && [ "$reached" = 8 ]; then echo PASS; else echo NOT-VERIFIED; fi
}

# count_seen <values>: switches seen, i.e. values that are not `none` (an empty list is 0, not one empty line).
count_seen() { printf '%s\n' $1 | grep -v '^$' | grep -vc none || true; }

# seen_list <values>: the values that are not `none`, one per line; nothing when all are (grep exits 1 then, which must not stop the script).
seen_list() { printf '%s\n' $1 | grep -v none || true; }

# procs <pid>: pid and start time of the process and its descendants, one line each, sorted.
procs() {
  local p
  # fields after the last ")" (comm may hold spaces): state is the 1st, starttime the 20th
  for p in $(descendants "$1"); do echo "$p $(sed 's/.*) //' "${PROC_ROOT:-/proc}/$p/stat" 2>/dev/null | awk '{ print $20 }')"; done | sort
}

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/theme-measure.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
case ${1:-} in switch|restart|--inner) ;; *) echo "usage: theme-measure.sh switch|restart" >&2; exit 2 ;; esac
if [ "${1:-}" != --inner ]; then
  for c in xvfb-run dbus-run-session python3; do command -v "$c" >/dev/null || { echo "theme-measure: $c missing" >&2; exit 2; }; done
  [ -x "$BIN" ] || { echo "theme-measure: missing $BIN (cargo build --release -p vigie-shell)" >&2; exit 2; }
  NOSVC_CONF=$(nosvc_conf); export NOSVC_CONF
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session --config-file="$NOSVC_CONF" -- "$SELF" --inner "$1"
fi
what=$2
source tools/engine/measure-shell.sh
source tools/engine/measure-calc.sh # descendants
T=$(mktemp -d)
trap 'for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done; rm -rf "$T" "${NOSVC_CONF:-}"' EXIT
temp_home
# Card on, gradient backdrop, Light theme (the driver's pixel probes read the Light palette).
printf 'theme = "light"\naccent = "blue"\nbackdrop = "gradient"\ncard = true\n' >"$XDG_CONFIG_HOME/vigie/appearance.toml"
echo "binary=$BIN"
echo "appearance=$(tr '\n' ' ' <"$XDG_CONFIG_HOME/vigie/appearance.toml")"
start "$what"

case $what in
switch)
  drive theme-switch 20 >"$T/switch.out" 2>"$T/switch.err" || { cat "$T/switch.err" >&2; echo "switch NOT-VERIFIED: driver failed"; exit 1; }
  cat "$T/switch.out"
  values=$(switch_values "$T/switch.out"); seen=$(count_seen "$values")
  # shellcheck disable=SC2086
  seen_values=$(seen_list "$values"); med=$(percentile 50 $seen_values); p95=$(percentile 95 $seen_values)
  v=$(switch_verdict "${p95:-999}" "$seen" 20)
  echo "switch seen=$seen/20 median_ms=$med p95_ms=$p95 (target p95 < 200) verdict=$v"
  stop; [ "$v" = PASS ] ;;
restart)
  # a late WebKit fork would look like a restart: wait for two identical snapshots
  before=$(procs "$SPID"); for _ in 1 2 3 4 5 6 7 8 9 10; do sleep 0.5; again=$(procs "$SPID"); [ "$again" = "$before" ] && break; before=$again; done
  drive appearance-walk "$T/shots" dark >"$T/walk.out" 2>"$T/walk.err" || { cat "$T/walk.err" >&2; echo "restart NOT-VERIFIED: walk failed"; exit 1; }
  grep -a "^theme_observed=\|^card_toggled=" "$T/walk.out"
  after=$(procs "$SPID"); markers=$(grep -acx VIGIE_SPIKE_READY "$T/restart.out")
  v=$(restart_verdict "$before" "$after"); [ "$markers" = 1 ] || v=FAIL
  v=$(walk_verdict "$T/walk.out" "$v")
  echo "restart processes_before=$(wc -l <<<"$before") processes_after=$(wc -l <<<"$after") ready_markers=$markers verdict=$v"
  stop; [ "$v" = PASS ] ;;
esac
