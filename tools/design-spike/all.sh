#!/usr/bin/env bash
# Combined measurement of epic #856: the design-spike prototype with every feasible effect on, against the #858 baseline.
#   all.sh <prototype-binary> <vigie-shell-binary> <font-file> [output-dir]   (screenshots go to output-dir, default: a new temporary directory)
# 1. startup (median/min/max of 10) of: the combined prototype, the prototype with no effect, vigie-shell (release); the difference to vigie-shell.
# 2. RSS (prototype and descendants), effects on vs off, and the difference.
# 3. one screenshot per effect combination (tools/screenshots/capture.sh).
# 4. the C1/C2 pixel checks (card.sh) and the C3 checks, hostile page included (compact.sh), run on the combined binary:
#    a shim adds the font (compact.sh: with and without motion) to every `--effects` the scripts pass.
# Exit codes: 0 done, 1 a startup median is >= 1 s or a check failed, 2 usage or environment error.
# Combined = card + tint + compact + motion + font. A gradient replaces the tint (one background), so it is a separate combination.
COMBINED=card,tint,compact,motion,font
WIDTH=1280 HEIGHT=800   # the prototype's window

die() { echo "all.sh: $*" >&2; exit 2; }

# value_of <key> <text>: the value of the first `key=value` line of <text>, empty if absent.
value_of() { sed -n "s/^$1=//p" <<<"$2" | head -n 1; }

# signed <a> <b>: "+N" or "-N" for a - b (integers).
signed() {
  [[ $1 =~ ^[0-9]+$ && $2 =~ ^[0-9]+$ ]] || return 2
  local d=$(( $1 - $2 )); [ "$d" -lt 0 ] && echo "$d" || echo "+$d"
}

# make_shim <real-binary> <extra-effects> <font-file> <out>: an executable that runs the real binary with <extra-effects> added to
# the value of `--effects` (or alone when it is empty) and `--font-file <font-file>` appended.
make_shim() {
  {
    echo '#!/usr/bin/env bash'
    printf 'args=(); prev=""\nfor a in "$@"; do\n  if [ "$prev" = --effects ]; then a="${a:+$a,}"%q; fi\n  args+=("$a"); prev="$a"\ndone\n' "$2"
    printf 'exec %q "${args[@]}" --font-file %q\n' "$1" "$3"
  } >"$4"
  chmod +x "$4"
}

# unexpected_fails <compact.sh log>: the FAIL lines that do not come from a variant #861 rejected (`overlay` with pass_through=false, `overlay-box`).
# Each FAIL line belongs to the last `== [mechanism pt=N]` header before it; a FAIL before any header counts.
unexpected_fails() {
  awk '/^== \[/ { m = $0; sub(/^== \[/, "", m); sub(/\].*/, "", m) }
       /^FAIL/ && m != "overlay pt=0" && m !~ /^overlay-box/' "$1"
}

# exit_ok <what> <exit code>: dies "<what> (exit N)" when a script exited above 1 (could not run); exit 1 (checks failed) passes.
exit_ok() { [ "$2" -le 1 ] || die "$1 (exit $2)"; }

# capture_png <name> <file>: screenshot of the window 'spike-m3' into <file>; dies naming the failure (exit code or size).
# A PNG from an earlier run is deleted first, so it can never pass the size check.
capture_png() {
  local code=0 got
  rm -f "$2"
  "$ALL_CAPTURE" spike-m3 "$2" || code=$?
  [ "$code" -eq 0 ] || die "$1: capture.sh failed (exit $code)"
  got="$(identify -format '%wx%h' "$2" 2>&1)" || got="unreadable image: $got"
  [ "$got" = "${WIDTH}x${HEIGHT}" ] || die "$1: screenshot is $got, expected ${WIDTH}x${HEIGHT}"
}

# card_verdict <exit code of card.sh>: dies when card.sh could not run (anything above 1); returns 1 when its checks failed.
card_verdict() {
  exit_ok "card.sh could not run" "$1"
  [ "$1" -eq 0 ] || { echo "card.sh failed" >&2; return 1; }
}

# check_median <label> <ms>: prints only on failure (a message on stderr) and returns 1 when it is 1 s or more.
check_median() {
  [ "$2" -lt 1000 ] || { echo "$1 startup median ${2} ms >= 1000 ms" >&2; return 1; }
}

# Lets all_test.sh load the functions without measuring.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

set -euo pipefail
# Inner run: the marker comes first, so a missing marker means xvfb-run never started the script (before any setup that can fail).
[ -z "${ALL_MARK:-}" ] || : >"$ALL_MARK"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
D="$ROOT/tools/design-spike"
# ALL_MEASURE is a test hook: it replaces measure.sh in this (inner) run only; baseline.sh keeps the real one.
BASELINE="${ALL_BASELINE:-$D/baseline.sh}"   # test hook, like ALL_MEASURE
SHOT_DELAY="${ALL_SHOT_DELAY:-1}"             # seconds between the prototype being ready and its screenshot
M="${ALL_MEASURE:-$ROOT/tools/spike-moteur/measure.sh}"
ALL_CAPTURE="${ALL_CAPTURE:-$ROOT/tools/screenshots/capture.sh}"
source "$ROOT/tools/engine/poll.sh"

[ $# -ge 3 ] && [ $# -le 4 ] || die "usage: all.sh <prototype-binary> <vigie-shell-binary> <font-file> [output-dir]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
SHELL_BIN="$(realpath -- "$2" 2>/dev/null)" && [ -x "$SHELL_BIN" ] || die "vigie-shell binary not executable: $2"
FONT="$(realpath -- "$3" 2>/dev/null)" && [ -f "$FONT" ] || die "font file not found: $3"
OUT="${4:-$(mktemp -d)}"; mkdir -p "$OUT"; OUT="$(realpath "$OUT")"

if [ "${ALL_INNER:-}" != 1 ]; then
  for t in xvfb-run dbus-run-session import identify openbox python3; do command -v "$t" >/dev/null || die "$t is required"; done
  status=0 xcode=0
  # One work directory (bus config, marker, shims), removed by one trap.
  WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
  # Part A: baseline.sh measures the prototype with no effect and vigie-shell (it opens its own Xvfb); then this script, under Xvfb.
  echo "== baseline.sh: no effect and vigie-shell"
  BASE="$("$BASELINE" "$PROTO" "$SHELL_BIN")" || status=$?
  exit_ok "baseline.sh failed" "$status"
  echo "$BASE"
  CONF="$(nosvc_conf)"; mv "$CONF" "$WORK/bus.conf"; CONF="$WORK/bus.conf"
  MARK="$WORK/started"   # the inner run creates it first thing: without it, xvfb-run never started the script (e.g. Xvfb failed)
  ALL_MARK="$MARK" ALL_INNER=1 BASE_OUT="$BASE" xvfb-run -a -s "-screen 0 1600x1000x24" dbus-run-session --config-file="$CONF" -- \
    "$0" "$PROTO" "$SHELL_BIN" "$FONT" "$OUT" || xcode=$?
  [ -e "$MARK" ] || die "no measurement was made: the run under Xvfb never started (xvfb-run exit $xcode)"
  exit_ok "measurement run failed" "$xcode"
  [ "$xcode" -eq 0 ] || status=1
  # Part B: the scripts of #860 and #861 on the combined binary (each opens its own Xvfb).
  SHIM="$WORK/shims"; mkdir "$SHIM"

  make_shim "$PROTO" font "$FONT" "$SHIM/font-shim"
  make_shim "$PROTO" font,motion "$FONT" "$SHIM/font-motion-shim"
  echo "== card.sh (C1, C2) on the prototype with the font added"
  code=0; "$D/card.sh" "$SHIM/font-shim" "$OUT/card" || code=$?
  card_verdict "$code" || status=1
  # compact.sh also runs the variants #861 rejected, so it exits 1 by design: only its exit 2 (could not run) is an error here, and only the
  # FAIL lines of the other variants count (the list is in docs/knowledge/design-spike/c3-compact.md).
  for v in font font-motion; do
    echo "== compact.sh (C3, hostile page) on the prototype with the effects of $v-shim added"
    code=0; "$D/compact.sh" "$SHIM/$v-shim" "$OUT/compact-$v" >"$OUT/compact-$v.log" 2>&1 || code=$?
    cat "$OUT/compact-$v.log"
    exit_ok "compact.sh ($v) could not run" "$code"
    unexpected="$(unexpected_fails "$OUT/compact-$v.log")"
    [ -z "$unexpected" ] || { echo "$v: unexpected failures:" >&2; echo "$unexpected" >&2; status=1; }
  done
  exit "$status"
fi

# --- under Xvfb, with an empty XDG profile ---
TMP="$(mktemp -d)"; PID=""
stop_proto() { [ -z "$PID" ] || { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }; }
trap 'stop_proto; rm -rf "$TMP"' EXIT
mkdir "$TMP/data" "$TMP/config" "$TMP/cache" "$TMP/state"
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" XDG_STATE_HOME="$TMP/state" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
PAGE="$D/fixtures/white.html"
status=0

# measure <label> <effects> [extra args]: startup then memory of the prototype; sets MED and RSS. Same page and screen for every label.
measure() {
  local label="$1" eff="$2"; shift 2
  local s r
  s="$("$M" startup --runs 10 -- "$PROTO" --page "$PAGE" --effects "$eff" "$@" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "$label startup failed"; }
  r="$("$M" memory --settle 3 -- "$PROTO" --page "$PAGE" --effects "$eff" "$@" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "$label memory failed"; }
  sed "s/^/$label /" <<<"$s"$'\n'"$r" | grep -v ' env_'
  MED="$(value_of startup_median_ms "$s")"; RSS="$(value_of memory_rss_mb "$r")"
  [[ $MED =~ ^[0-9]+$ && $RSS =~ ^[0-9]+$ ]] || die "$label: missing startup median or RSS (median='$MED' rss='$RSS')"
}
echo "== combined prototype: --effects $COMBINED"
measure combined "$COMBINED" --font-file "$FONT"; med_on=$MED rss_on=$RSS
echo "== prototype with no effect (same page, same screen)"
measure no-effect ""; med_off=$MED rss_off=$RSS

# vigie-shell comes from baseline.sh (its own Xvfb, 1280x800, inline red page): not the same page as the two rows above.
med_shell="$(value_of "vigie-shell startup_median_ms" "${BASE_OUT:-}")"
[[ $med_shell =~ ^[0-9]+$ ]] || die "missing vigie-shell startup median"
echo "startup median ms: combined $med_on, no effect $med_off, vigie-shell $med_shell (vigie-shell: baseline.sh conditions)"
echo "startup difference: combined - vigie-shell = $(signed "$med_on" "$med_shell") ms; combined - no effect = $(signed "$med_on" "$med_off") ms"
echo "rss MB: effects on $rss_on, effects off $rss_off, difference $(signed "$rss_on" "$rss_off") MB"
check_median combined "$med_on" || status=1
check_median no-effect "$med_off" || status=1

echo "== screenshots (capture.sh, window 'spike-m3')"
# shot_ready <name>: true when the prototype is ready; dies if it exited first.
shot_ready() {
  grep -qxF VIGIE_SPIKE_READY "$TMP/out" && return 0
  kill -0 "$PID" 2>/dev/null || { cat "$TMP/err" >&2; die "$1: prototype exited before VIGIE_SPIKE_READY"; }
  return 1
}
shot() { # <name> <effects>
  stop_proto; : >"$TMP/out"
  "$PROTO" --page "$PAGE" --effects "$2" --font-file "$FONT" >"$TMP/out" 2>"$TMP/err" &
  PID=$!
  poll 30 shot_ready "$1" || die "$1: VIGIE_SPIKE_READY absent after 30 s"
  sleep "$SHOT_DELAY"
  local f="$OUT/$1.png"
  capture_png "$1" "$f"
  echo "screenshot $f (${WIDTH}x${HEIGHT}, effects '$2')"
}
shot none ""
shot card-tint card,tint
shot card-gradient card,gradient
shot font font
shot combined "$COMBINED"
shot combined-gradient card,gradient,compact,motion,font
exit "$status"
