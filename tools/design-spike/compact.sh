#!/usr/bin/env bash
# Proofs of C3 (compact mode: the chrome slides over the page) for the design-spike prototype.
#   compact.sh <prototype-binary> [output-dir]   (screenshots go to output-dir, default: a new temporary directory)
# Per mechanism (fixed: gtk::Fixed + raise; overlay: gtk::Overlay, the chrome in a Fixed; overlay-box: the chrome in a Box): hover and shortcut proofs, 20 rapid toggles,
# a hostile page, a resize while shown, all under Xvfb without a window manager; then the focus scenario under openbox.
# Exit codes: 0 every check passed, 1 a check failed, 2 usage or environment error.
# Colours: page #22AA44, chrome #336699, hostile page #AA2222. Probe pixel: (150, 400), under the chrome (x 0..300).
PAGE=22AA44 CHROME=336699 HOSTILE=AA2222 TOL=8

die() { echo "compact.sh: $*" >&2; exit 2; }

# resize_spike <width> <height>: resizes the spike-m3 window; each exit code of resize_window.py has its own message.
resize_spike() {
  local rc=0
  python3 -I "$ROOT/tools/engine/resize_window.py" spike-m3 "$1" "$2" || rc=$?
  case $rc in
    0) ;;
    1) die "window spike-m3 not found" ;;
    2) die "resize_window.py: usage error, no X display or libX11 missing" ;;
    3) die "resize_window.py: the X server refused the resize" ;;
    *) die "resize_window.py: unexpected exit code $rc" ;;
  esac
}

# hex_rgb <RRGGBB|#RRGGBB>: prints "R G B" in decimal, exit 1 if the argument is not a colour.
hex_rgb() {
  local h="${1#\#}"
  [[ $h =~ ^[0-9A-Fa-f]{6}$ ]] || return 1
  echo $((16#${h:0:2})) $((16#${h:2:2})) $((16#${h:4:2}))
}

# near <hexA> <hexB> <tolerance>: exit 0 if every channel differs by at most the tolerance, 2 on bad arguments.
near() {
  local a b i
  a=($(hex_rgb "$1")) && b=($(hex_rgb "$2")) && [[ $3 =~ ^[0-9]+$ ]] || return 2
  for i in 0 1 2; do
    local d=$(( a[i] - b[i] )); [ "${d#-}" -le "$3" ] || return 1
  done
}

# last_input <CHROME|PAGE> <file>: the value of the last "<SOURCE> in=<value>" line of the prototype's stdout (empty if none).
last_input() { sed -n "s/^$1 in=//p" "$2" | tail -n 1; }
# count_lines <exact line> <file>: how many times the prototype printed that exact line.
count_lines() { grep -cxF -- "$1" "$2" || true; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: compact.sh <prototype-binary> [output-dir]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
OUT="$(realpath -m -- "${2:-$(mktemp -d)}")"
mkdir -p "$OUT"

if [ "${COMPACT_INNER:-}" != 1 ]; then
  for t in xvfb-run import openbox python3; do command -v "$t" >/dev/null || die "$t is required"; done
  COMPACT_INNER=1 xvfb-run -a -s "-screen 0 1600x1000x24" "$0" "$PROTO" "$OUT"
  exit $?
fi

source "$ROOT/tools/engine/poll.sh"
TMP="$(mktemp -d)"
PID="" WM=""
stop() { [ -z "$PID" ] || { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }; }
trap 'stop; [ -z "$WM" ] || kill "$WM" 2>/dev/null || true; rm -rf "$TMP"' EXIT
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
status=0 PT=0 CF=1 RS=readd   # defaults = chosen mechanism (a): chrome built before the page (starts below it), raised by remove + put
D="$ROOT/tools/design-spike"
xin() { python3 -I "$ROOT/tools/engine/xtest_input.py" "$@"; }
xd() { python3 -I "$D/xdrive.py" "$@"; }

# launch <fixture> <mechanism> (overlay pass-through from $PT): starts the prototype in compact mode, waits for VIGIE_SPIKE_READY.
launch() {
  stop
  : >"$TMP/out"
  "$PROTO" --page "$D/fixtures/$1.html" --effects compact --mechanism "$2" --pass-through "$PT" --chrome-first "$CF" --raise "$RS" >"$TMP/out" 2>"$TMP/err" &
  PID=$!
  local i
  for i in $(seq 150); do
    grep -qxF VIGIE_SPIKE_READY "$TMP/out" && { sleep 1; return 0; }
    kill -0 "$PID" 2>/dev/null || { cat "$TMP/err" >&2; die "prototype exited before VIGIE_SPIKE_READY"; }
    sleep 0.2
  done
  die "VIGIE_SPIKE_READY absent after 30 s"
}

pix() { "$D/pixel.sh" "$1" "$2" | cut -d' ' -f2 | tr -d '#'; }
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; status=1; }
# check <label> <x> <y> <expected-hex>
check() {
  local got; got="$(pix "$2" "$3")"
  if near "$got" "$4" "$TOL"; then ok "$1: $2,$3 #$got (want #$4)"; else bad "$1: $2,$3 #$got (want #$4)"; fi
}
# await <x> <y> <hex> <ms>: polls the pixel until it has that colour; prints the delay since the call, exit 1 on timeout.
await() {
  local t0 got; t0="$(now_ms)"
  while [ $(( $(now_ms) - t0 )) -lt "$4" ]; do
    got="$(pix "$1" "$2")"
    near "$got" "$3" "$TOL" && { echo $(( $(now_ms) - t0 )); return 0; }
  done
  return 1
}
# expect_after <label> <x> <y> <hex>: await 3 s, reports "delay N ms" (includes one `import` read, ~50 ms).
expect_after() {
  local ms
  if ms="$(await "$2" "$3" "$4" 3000)"; then ok "$1: #$4 after $ms ms (pixel read included)"; else bad "$1: never #$4 within 3 s (now #$(pix "$2" "$3"))"; fi
}
# alloc_report: where GTK allocated the overlay child (printed by the prototype on stderr, overlay mechanisms only).
alloc_report() { sleep 0.5; grep -h 'overlay child allocation' "$TMP/err" | tail -n 1 | sed 's/^spike-m3: /info /' || true; }
shot() { import -window root "$OUT/$1.png"; echo "screenshot $OUT/$1.png"; }
chord() { xin chord ctrl,shift s; }
settle() { sleep 0.5; }

hover_and_shortcut() { # $1 mechanism
  echo "== [$1 pt=$PT] hover and shortcut on the plain page"
  launch compact "$1"
  check "start: chrome hidden, page full width" 150 400 "$PAGE"
  check "start: page, right of the chrome strip" 900 400 "$PAGE"
  xd move 1 400; expect_after "pointer at x=1 shows the chrome" 150 400 "$CHROME"
  alloc_report
  shot "$1-pt$PT-hover-shown"
  xd move 800 400; expect_after "pointer leaves hides the chrome" 150 400 "$PAGE"
  chord; expect_after "shortcut shows" 150 400 "$CHROME"
  chord; expect_after "shortcut again hides" 150 400 "$PAGE"
}

rapid() { # $1 mechanism
  echo "== [$1 pt=$PT] 20 rapid shortcut presses"
  launch compact "$1"
  local i; for i in $(seq 20); do chord; done
  settle
  check "after 20 presses: hidden" 150 400 "$PAGE"
  [ "$(count_lines 'VIGIE_SPIKE_CHROME shown' "$TMP/out")" -eq 10 ] && [ "$(count_lines 'VIGIE_SPIKE_CHROME hidden' "$TMP/out")" -eq 10 ] \
    && ok "10 shown + 10 hidden transitions reported" || bad "transition count: $(count_lines 'VIGIE_SPIKE_CHROME shown' "$TMP/out") shown, $(count_lines 'VIGIE_SPIKE_CHROME hidden' "$TMP/out") hidden"
  chord; expect_after "21st press: shown" 150 400 "$CHROME"
}

hostile() { # $1 mechanism
  echo "== [$1 pt=$PT] hostile page, chrome shown"
  launch hostile-compact "$1"
  check "page covers everything (chrome hidden)" 150 400 "$HOSTILE"
  chord; expect_after "chrome shown over the z-index 2147483647 page" 150 400 "$CHROME"
  alloc_report
  xin click 800 400; sleep 1   # user gesture on the page: requestFullscreen() fires
  check "after the page's fullscreen request (click on the page)" 150 400 "$CHROME"
  local before; before="$(count_lines 'CHROME click' "$TMP/out")"
  xin click 150 400; sleep 0.5
  [ "$(count_lines 'CHROME click' "$TMP/out")" -gt "$before" ] && ok "click at 150,400 reached the chrome (IPC line)" || bad "click at 150,400 did not reach the chrome"
  [ "$(count_lines 'PAGE click' "$TMP/out")" -eq 1 ] && ok "the page saw only its own click (800,400)" || bad "page click count: $(count_lines 'PAGE click' "$TMP/out") (want 1)"
  shot "$1-hostile"
}

# The chrome is built BEFORE the page, so it starts below it (page views are created after the chrome in the product).
# "show" (hide at creation, then set_visible(true)) is a measurement, not a criterion; "readd" (remove + put) must work.
# Every transition is asserted through the prototype's "VIGIE_SPIKE_CHROME shown" line, so a lost chord is not read as "did not raise".
shown_count() { count_lines 'VIGIE_SPIKE_CHROME shown' "$TMP/out"; }
raise_on_show() {
  echo "== [fixed] chrome built first (below the page): does set_visible(true) alone raise it?"
  CF=1 RS=show launch compact fixed
  check "chrome below the page: page colour at 150,400" 150 400 "$PAGE"
  chord; quiet_poll 5 test "$(shown_count)" -eq 1 && ok "first show: transition reported" || bad "first show: no transition line"
  sleep 1; echo "info first show of a view hidden at creation, set_visible(true) only: 150,400 #$(pix 150 400) (chrome #$CHROME, page #$PAGE)"
  # interface.md section 5 sequence: the view was visible, hidden, shown again, while the page is visible.
  chord; sleep 0.5; chord; quiet_poll 5 test "$(shown_count)" -eq 2 && ok "second show: transition reported" || bad "second show: no transition line"
  sleep 1; echo "info show, hide, show again, set_visible(true) only: 150,400 #$(pix 150 400)"
  CF=1 RS=readd launch compact fixed
  chord; expect_after "remove + put raises the chrome" 150 400 "$CHROME"
  chord; chord; expect_after "hide + show again: still on top" 150 400 "$CHROME"
}

resize_shown() { # $1 mechanism
  echo "== [$1 pt=$PT] window grows to 1500x900 while the chrome is shown"
  launch compact "$1"
  chord; expect_after "shown" 150 400 "$CHROME"
  resize_spike 1500 900
  sleep 1.5
  check "chrome still shown" 150 400 "$CHROME"
  check "chrome follows the new height" 150 880 "$CHROME"
  check "page follows the new width" 1400 400 "$PAGE"
  check "page right of the chrome" 400 880 "$PAGE"
  shot "$1-pt$PT-resized"
}

for spec in fixed:0 overlay:0 overlay:1; do
  m="${spec%:*}" PT="${spec#*:}"
  hover_and_shortcut "$m"; rapid "$m"; hostile "$m"; resize_shown "$m"
done
PT=0
quiet_poll() { poll "$@" >/dev/null 2>&1; }
raise_on_show
echo "== overlay-box: first attempt, the chrome view sits in a gtk::Box that is the overlay child (kept for the notes)"
resize_shown overlay-box

# ---- focus under openbox ------------------------------------------------------------------------------------------
probe() { python3 -I "$ROOT/tools/engine/wm_probe.py" "$@"; }
# wait_input <CHROME|PAGE> <value>: the last reported value of that view's field is exactly <value> (polled, 5 s).
input_is() { [ "$(last_input "$1" "$TMP/out")" = "$2" ]; }
wait_input() { quiet_poll 5 input_is "$1" "$2"; }

focus() { # $1 mechanism
  echo "== [$1 pt=$PT] focus under openbox: type in the chrome field, then in the page field, 4 rounds"
  launch compact "$1"
  local ox oy
  quiet_poll 10 xd origin spike-m3 || { bad "window not found under openbox"; return; }
  read -r ox oy < <(xd origin spike-m3) || { bad "window origin lost"; return; }
  sleep 1
  xin click $((ox + 800)) $((oy + 400)); sleep 0.5   # activates the window; nothing typed
  local round exp_c="" exp_p="" lost=0
  for round in 1 2 3 4; do
    if [ "$round" -gt 1 ]; then chord; sleep 0.5; fi  # hide
    chord; sleep 0.5                                  # show (round 1: first show)
    near "$(pix $((ox + 150)) $((oy + 400)))" "$CHROME" "$TOL" || { bad "round $round: chrome not shown"; lost=1; }
    exp_c+=abc exp_p+=xyz
    xin click $((ox + 120)) $((oy + 35)); sleep 0.5; xin type abc
    wait_input CHROME "$exp_c" || { bad "round $round: chrome field should hold '$exp_c', last report '$(last_input CHROME "$TMP/out")'"; lost=1; }
    xin click $((ox + 600)) $((oy + 35)); sleep 0.5; xin type xyz
    wait_input PAGE "$exp_p" || { bad "round $round: page field should hold '$exp_p', last report '$(last_input PAGE "$TMP/out")'"; lost=1; }
  done
  [ "$lost" -eq 0 ] && ok "all 24 keystrokes reached the clicked view, 0 lost (chrome '$exp_c', page '$exp_p')"
  shot "$1-pt$PT-focus"
  stop
}

openbox >"$TMP/openbox.log" 2>&1 &
WM=$!
quiet_poll 5 probe wm || die "openbox did not take over the display"
focus fixed; PT=0 focus overlay; PT=1 focus overlay

# The page's fullscreen request only has an effect with a window manager: replay the hostile page here with the chosen mechanism.
hostile_wm() {
  echo "== [fixed] hostile page under openbox: fullscreen request resizes the toplevel"
  launch hostile-compact fixed
  quiet_poll 10 xd origin spike-m3 || { bad "window not found under openbox"; return; }
  local ox oy; read -r ox oy < <(xd origin spike-m3) || { bad "window origin lost"; return; }
  chord; sleep 1; check "chrome shown over the hostile page" $((ox + 150)) $((oy + 400)) "$CHROME"
  xin click $((ox + 800)) $((oy + 400)); sleep 2   # user gesture: requestFullscreen()
  read -r ox oy < <(xd origin spike-m3) || { bad "window origin lost"; return; }
  echo "info client area origin after the request: $ox $oy"
  check "after fullscreen: chrome still on top" $((ox + 150)) $((oy + 400)) "$CHROME"
  echo "info after fullscreen, below the chrome's old height (150,900): #$(pix $((ox + 150)) $((oy + 900))) (chrome #$CHROME, hostile page #$HOSTILE)"
  shot fixed-hostile-openbox
  stop
}
hostile_wm
exit "$status"
