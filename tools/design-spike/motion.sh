#!/usr/bin/env bash
# Proofs of C4 (motion: sidebar slide, tab-switch fade, prefers-reduced-motion) for the design-spike prototype.
#   motion.sh <prototype-binary> [output-dir]   (screenshots go to output-dir, default: a new temporary directory)
# Method G: the chrome widget moves on every GDK frame-clock tick. Method W: the chrome view stays put, transparent, and its
# panel slides with CSS transform + opacity (requestAnimationFrame timestamps). Each animation is reported by the prototype as
# "VIGIE_SPIKE_ANIM <G|W> <in|out|tab-a|tab-b> <timestamps in microseconds, comma separated>".
# Xvfb has no GPU and no vblank: the figures are the CPU-side frame clock, not what a monitor would show.
# Exit codes: 0 every check passed, 1 a check failed, 2 usage or environment error.
# Colours: page #22AA44, chrome #336699, second tab #8844CC. Probe pixels: (2, 400) and (297, 400) at the two edges of the 300 px
# chrome (both must show the chrome colour for "fully in", the page colour for "fully out"), (800, 400) on the page.

die() { echo "motion.sh: $*" >&2; exit 2; }

# frame_stats: reads one animation per line on stdin (timestamps in microseconds, comma separated; an empty line is an animation
# with no frame, e.g. under reduced motion). Intervals are taken inside each line, never between lines. Prints
# "frames=N intervals=M median=X p95=Y over16.7=A over33=B" (ms; median and p95 are "n/a" with no interval; p95 is the
# nearest rank). Exit 1 when stdin holds no line at all (nothing was measured), 2 on a non-numeric timestamp.
frame_stats() {
  awk -F, '
    { lines++; if ($0 == "") next
      for (i = 1; i <= NF; i++) { if ($i !~ /^[0-9]+$/) bad = 1; frames++; if (i > 1) iv[++n] = $i - $(i - 1) } }
    END {
      if (bad) exit 2
      if (lines == 0) exit 1
      for (i = 2; i <= n; i++) { v = iv[i]; j = i - 1; while (j >= 1 && iv[j] > v) { iv[j + 1] = iv[j]; j-- } iv[j + 1] = v }
      for (i = 1; i <= n; i++) { if (iv[i] > 16700) a++; if (iv[i] > 33000) b++ }
      if (n == 0) { med = "n/a"; p95 = "n/a" } else {
        med = sprintf("%.2f", ((iv[int((n + 1) / 2)] + iv[int(n / 2) + 1]) / 2) / 1000)
        r = int(0.95 * n); if (r < 0.95 * n) r++
        p95 = sprintf("%.2f", iv[r] / 1000) }
      printf "frames=%d intervals=%d median=%s p95=%s over16.7=%d over33=%d\n", frames, n, med, p95, a, b
    }'
}

# anim_lines <method> <kind> <file>: the timestamp lists of the prototype stdout for that method and kind (one per line).
anim_lines() { sed -n "s/^VIGIE_SPIKE_ANIM $1 $2 //p" "$3"; }
# anim_count <method> <kind> <file>: how many of those animations finished.
anim_count() { grep -c "^VIGIE_SPIKE_ANIM $1 $2\( \|\$\)" "$3" || true; }
# media_reduce <file>: the chrome's matchMedia value ("true" or "false", empty if not reported yet).
media_reduce() { sed -n 's/^CHROME MM reduce=//p' "$1" | tail -n 1; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: motion.sh <prototype-binary> [output-dir]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
OUT="$(realpath -m -- "${2:-$(mktemp -d)}")"
mkdir -p "$OUT"

if [ "${MOTION_INNER:-}" != 1 ]; then
  for t in xvfb-run import openbox python3; do command -v "$t" >/dev/null || die "$t is required"; done
  MOTION_INNER=1 xvfb-run -a -s "-screen 0 1600x1000x24" "$0" "$PROTO" "$OUT"
  exit $?
fi

D="$ROOT/tools/design-spike"
source "$D/compact.sh"   # hex_rgb, near, last_input, count_lines (defines only)
die() { echo "motion.sh: $*" >&2; exit 2; }   # compact.sh redefines die
source "$ROOT/tools/engine/poll.sh"
PAGE=22AA44 CHROME=336699 TAB_B=8844CC TOL=8 ROUNDS=20
TMP="$(mktemp -d)"
PID="" WM=""
stop() { [ -z "$PID" ] || { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }; }
trap 'stop; [ -z "$WM" ] || kill "$WM" 2>/dev/null || true; rm -rf "$TMP"' EXIT
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
status=0
xin() { python3 -I "$ROOT/tools/engine/xtest_input.py" "$@"; }
xd() { python3 -I "$D/xdrive.py" "$@"; }
pix() { "$D/pixel.sh" "$1" "$2" | cut -d' ' -f2 | tr -d '#'; }
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; status=1; }
quiet_poll() { poll "$@" >/dev/null 2>&1; }
chord() { xin chord ctrl,shift "$1"; }

# launch <effects> <method g|w> <reduced 0|1>: starts the prototype, waits for VIGIE_SPIKE_READY.
launch() {
  stop
  : >"$TMP/out"
  "$PROTO" --page "$D/fixtures/compact.html" --effects "$1" --motion "$2" --reduced-motion "$3" >"$TMP/out" 2>"$TMP/err" &
  PID=$!
  local i
  for i in $(seq 150); do
    grep -qxF VIGIE_SPIKE_READY "$TMP/out" && { sleep 1; return 0; }
    kill -0 "$PID" 2>/dev/null || { cat "$TMP/err" >&2; die "prototype exited before VIGIE_SPIKE_READY"; }
    sleep 0.2
  done
  die "VIGIE_SPIKE_READY absent after 30 s"
}
# done_count <method> <kind> <n>: at least n animations of that kind finished.
done_count() { [ "$(anim_count "$1" "$2" "$TMP/out")" -ge "$3" ]; }
# expect_pixel <label> <x> <y> <hex>: the pixel has that colour within 3 s.
expect_pixel() {
  local got="" i
  for i in $(seq 30); do
    got="$(pix "$2" "$3")"; near "$got" "$4" "$TOL" && return 0; sleep 0.1
  done
  bad "$1: $2,$3 #$got (want #$4)"; return 1
}
# expect_edges <label> <hex>: both edges of the 300 px chrome strip have that colour (fully in = chrome, fully out = page).
expect_edges() { expect_pixel "$1 (x=2)" 2 400 "$2" && expect_pixel "$1 (x=297)" 297 400 "$2"; }
report() { # <label> <method> <kind>
  local line; line="$(anim_lines "$2" "$3" "$TMP/out" | frame_stats)" || { bad "$1: nothing measured"; return; }
  echo "stat $1: $line"
}

slide() { # $1 method
  echo "== [$1] sidebar slide in and out, $ROUNDS times (compact,motion)"
  launch compact,motion "$1" 0
  expect_edges "start: chrome out" "$PAGE" || true
  local i fails=0 M=${1^^}
  for i in $(seq "$ROUNDS"); do
    chord s; quiet_poll 5 done_count "$M" in "$i" || { bad "round $i: slide in not reported"; fails=1; break; }
    expect_edges "round $i in" "$CHROME" || fails=1
    chord s; quiet_poll 5 done_count "$M" out "$i" || { bad "round $i: slide out not reported"; fails=1; break; }
    expect_edges "round $i out" "$PAGE" || fails=1
  done
  [ "$fails" -eq 0 ] && ok "$ROUNDS in + $ROUNDS out: both edges (x=2, x=297) were the chrome after each in, the page after each out"
  report "$M in " "$M" in; report "$M out" "$M" out
}

# tab_done <n>: at least n tab switches finished (a function, so that the poll re-reads the file each time).
tab_done() { [ "$(grep -c '^VIGIE_SPIKE_TAB done' "$TMP/out" || true)" -ge "$1" ]; }
tabs() {
  echo "== [G] tab switch fade 150 ms, $ROUNDS times (--effects motion)"
  launch motion g 0
  expect_pixel "start: tab A" 800 400 "$PAGE" || true
  local i fails=0
  for i in $(seq "$ROUNDS"); do
    chord t; quiet_poll 5 tab_done $((2 * i - 1)) || { bad "round $i: switch to B not reported"; fails=1; break; }
    expect_pixel "round $i B" 800 400 "$TAB_B" || fails=1
    chord t; quiet_poll 5 tab_done $((2 * i)) || { bad "round $i: switch to A not reported"; fails=1; break; }
    expect_pixel "round $i A" 800 400 "$PAGE" || fails=1
  done
  [ "$fails" -eq 0 ] && ok "$ROUNDS switches to B and $ROUNDS back: final pixel was #$TAB_B, then #$PAGE"
  report "G tab-b" G tab-b; report "G tab-a" G tab-a
}

media_known() { [ -n "$(media_reduce "$TMP/out")" ]; }   # a function, so that the poll re-reads the file each time
reduced() { # $1 method
  local r M=${1^^}
  for r in 0 1; do
    launch compact,motion "$1" "$r"
    quiet_poll 5 media_known || { bad "[$M] reduced=$r: no matchMedia report"; continue; }
    chord s; quiet_poll 5 done_count "$M" in 1 || { bad "[$M] reduced=$r: no slide report"; continue; }
    local want=false; [ "$r" = 1 ] && want=true
    [ "$(media_reduce "$TMP/out")" = "$want" ] && ok "[$M] matchMedia('(prefers-reduced-motion: reduce)').matches = $(media_reduce "$TMP/out") with --reduced-motion $r" \
      || bad "[$M] matchMedia = $(media_reduce "$TMP/out") with --reduced-motion $r (want $want)"
    expect_edges "[$M] reduced=$r: chrome in" "$CHROME" || true
    local line; line="$(anim_lines "$M" in "$TMP/out" | frame_stats)" || { bad "[$M] reduced=$r: nothing measured"; continue; }
    echo "stat [$M] reduced=$r slide in: $line"
    if [ "$r" = 1 ]; then case "$line" in "frames=0 "*) ok "[$M] reduce: 0 intermediate frames";; *) bad "[$M] reduce: animation not skipped";; esac
    else case "$line" in "frames=0 "*) bad "[$M] no-preference: no frame at all";; *) ok "[$M] no-preference: animated";; esac; fi
  done
}

probe() { python3 -I "$ROOT/tools/engine/wm_probe.py" "$@"; }
input_is() { [ "$(last_input "$1" "$TMP/out")" = "$2" ]; }
wait_input() { quiet_poll 5 input_is "$1" "$2"; }
focus() { # $1 method: the #861 focus scenario with motion on
  local M=${1^^}
  echo "== [$M] focus under openbox with motion on: 4 rounds, 24 keystrokes"
  launch compact,motion "$1" 0
  quiet_poll 10 xd origin spike-m3 || { bad "window not found under openbox"; return; }
  local ox oy; read -r ox oy < <(xd origin spike-m3) || { bad "window origin lost"; return; }
  sleep 1
  xin click $((ox + 800)) $((oy + 400)); sleep 0.5
  local round exp_c="" exp_p="" lost=0
  for round in 1 2 3 4; do
    if [ "$round" -gt 1 ]; then chord s; sleep 0.8; fi   # hide, animation included
    chord s; sleep 0.8                                    # show
    near "$(pix $((ox + 150)) $((oy + 400)))" "$CHROME" "$TOL" || { bad "round $round: chrome not shown"; lost=1; }
    exp_c+=abc exp_p+=xyz
    xin click $((ox + 120)) $((oy + 35)); sleep 0.5; xin type abc
    wait_input CHROME "$exp_c" || { bad "round $round: chrome field should hold '$exp_c', last report '$(last_input CHROME "$TMP/out")'"; lost=1; }
    xin click $((ox + 600)) $((oy + 35)); sleep 0.5; xin type xyz
    wait_input PAGE "$exp_p" || { bad "round $round: page field should hold '$exp_p', last report '$(last_input PAGE "$TMP/out")'"; lost=1; }
  done
  [ "$lost" -eq 0 ] && ok "[$M] all 24 keystrokes reached the clicked view, 0 lost (chrome '$exp_c', page '$exp_p')"
  import -window root "$OUT/focus-$1.png"; echo "screenshot $OUT/focus-$1.png"
  stop
}

slide g; slide w
tabs
echo "== prefers-reduced-motion"
reduced g; reduced w
openbox >"$TMP/openbox.log" 2>&1 &
WM=$!
quiet_poll 5 probe wm || die "openbox did not take over the display"
focus g; focus w
exit "$status"
