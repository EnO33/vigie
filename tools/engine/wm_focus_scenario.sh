#!/usr/bin/env bash
# Keyboard-focus regression scenario for #247: vigie-shell under Xvfb WITH a window manager (openbox).
# Without a window manager focus follows the pointer, so the other keyboard checks cannot see #247.
# Black box: XTest clicks and keys, then
#   - the page <input> reports its value and document.hasFocus() in the window title (probe page);
#   - the URL bar and the AI-keys fields are checked by pixel digests of the field (a typed value is
#     never read back; there is no IPC to ask for it).
# Typed text is dummy, non-secret. An absent or non-working openbox is a failure, never a skip.
set -euo pipefail
if ! command -v openbox >/dev/null 2>&1; then
  echo "wm_focus_scenario: openbox not found on PATH (it is part of the factory image, docker/agent.Dockerfile)" >&2
  exit 1
fi
self=$(readlink -f "$0")
cd "$(dirname "$0")/../.."
source tools/engine/measure-shell.sh
source tools/engine/poll.sh
quiet_poll() { poll "$@" >/dev/null 2>&1; }
here=$(pwd)/tools/engine
probe() { python3 -I "$here/wm_probe.py" "$@"; }
xin() { python3 -I "$here/xtest_input.py" "$@"; }

PROBE_PAGE='<body style="margin:0"><input style="position:absolute;left:20px;top:20px;width:200px;height:30px">
<script>const i=document.querySelector("input");
function r(){document.title="in="+i.value+"|f="+document.hasFocus()}
i.oninput=r;setInterval(r,100);r()</script>'
# Same page, but the title logs the printable keys the page's keydown handler sees (ai-shortcut cases, #717).
KEYS_PAGE='<body style="margin:0"><input style="position:absolute;left:20px;top:20px;width:200px;height:30px">
<script>let log="";function r(){document.title="in="+log+"|f="+document.hasFocus()}
addEventListener("keydown",e=>{if(e.key.length===1){log+=e.key;r()}});setInterval(r,100);r()</script>'
# Same page, plus a page script that keeps taking the focus back (security audit of #267).
THEFT_PAGE="${PROBE_PAGE%</script>}"';setInterval(()=>{window.focus();document.querySelector("input").focus()},50)</script>'

# Same page, plus the page's own size: a compact reveal overlays the page, it never resizes it (#1115).
SIZE_PAGE='<body style="margin:0"><script>function r(){document.title="in=|s="+innerWidth+"x"+innerHeight+"|f="+document.hasFocus()}
setInterval(r,100);r()</script>'

# A failure is also recorded in a file: case bodies run in a subshell, where `rc` is not visible.
# The state line is the evidence a flake leaves behind (#832); `state` exits 0 once the display opens; the `|| true` covers the rest.
fail() { echo "FAIL [$case_name]: $*" >&2
  echo "state: $(probe state 2>&1 || true) origin_at_start=${origin_at_start:-?}" >&2
  rc=1; : >"$tmp/failed.$case_name"; }

start_shell_process() { # PAGE (file name under $site)
  local page=$1
  "${VIGIE_BIN:-${CARGO_TARGET_DIR:-target}/debug/vigie-shell}" --ready-marker "http://127.0.0.1:$port/$page" >"$tmp/out" 2>"$tmp/err.$case_name" &
  shell_pid=$!
  quiet_poll 5 grep -qxF VIGIE_SPIKE_READY "$tmp/out" || { fail "shell never became ready"; return 1; }
  quiet_poll 5 probe title || { fail "no Vigie window with a probe title"; return 1; }
}
set_regions() { # from ox, oy: every click point and probed region is window-relative
  BAR_X=$((ox + 150)) BAR_Y=$((oy + 24))
  INPUT_X=$((ox + 420)) INPUT_Y=$((oy + 35))
  BLANK_X=$((ox + 600)) BLANK_Y=$((oy + 300))
  BAR_REGION="$((ox + 10)) $((oy + 8)) 280 32"
  # The URL is in the bar: the first 24x20 px of the input's text area are stable over one digests window and differ
  # from the same-size, always empty end of the input (an empty bordered bar passes neither the difference nor, once
  # the URL arrives late, the window). The chrome is ~300 px wide and the URL ends before x+264.
  URL_REGION="$((ox + 17)) $((oy + 14)) 24 20" EMPTY_REGION="$((ox + 264)) $((oy + 14)) 24 20"
  # Window-relative like ui_drive.py's AI_SEND_LABEL (dark "Send" label: only the open panel paints it) and AI_FIELD.
  AI_OPEN_REGION="$((ox + 340)) $((oy + 560)) 50 20" AI_FIELD_REGION="$((ox + 320)) $((oy + 494)) 340 44"
  KEY_REGION="$((ox + 4)) $((oy + 149)) 292 36"
  # Only the keys view has a white input here: its inside reads like the white page (the other views show the grey chrome).
  KEYS_FIELD_REGION="$((ox + 12)) $((oy + 160)) 100 12"
}
start_shell() { # PAGE (file name under $site)
  local page=$1
  origin_at_start=  # this case's origin, never the previous case's
  start_shell_process "$page" || return 1
  # A window manager that failed to start must not give a false green.
  quiet_poll 5 probe active || { fail "openbox does not report the Vigie window as active (_NET_ACTIVE_WINDOW)"; return 1; }
  origin=$(probe origin) && read -r ox oy <<<"$origin" && [ -n "${oy:-}" ] || { fail "cannot read the window origin"; return 1; }
  origin_at_start="$ox,$oy"
  set_regions
  # Compact starts with the chrome concealed: nothing to wait for before the chord reveals it.
  [ -z "${compact_case:-}" ] || return 0
  # Interface view drawn: the URL is painted in the bar (see bar_drawn).
  quiet_poll 30 bar_drawn || { fail "the interface view was never drawn (no URL in the bar, or still changing)"; return 1; }
  # After the paint: the position is read from the live tab list column.
  keys_xy=$(VIGIE_ORIGIN="$ox $oy" python3 -I "$here/ui_drive.py" keys-open-xy) && read -r keys_x keys_y <<<"$keys_xy" || { fail "cannot read the AI-keys tab position"; return 1; }
}
stop_shell() { kill "$shell_pid" 2>/dev/null || true; wait "$shell_pid" 2>/dev/null || true; }

click() { xin click "$1" "$2"; sleep "${3:-0.4}"; }
settle() { sleep 0.7; }  # the probe page republishes its title every 100 ms
# Polled, not read once: a late title and a lost key look the same in one read, but a lost key never shows up. The
# settle first keeps the empty case honest: a stray key must have time to arrive before "in=|" is accepted.
title_starts() { probe title | grep -q "^in=$1|"; }
expect_input() { # VALUE: the page <input> holds exactly VALUE
  settle
  quiet_poll 5 title_starts "$1" || fail "page input should hold '$1', title is '$(probe title)'"
}
page_focus() { probe title | grep -q "|f=$1$"; }  # true|false
# await_focus true|false: the page reports that document.hasFocus() state within the poll bound.
await_focus() { quiet_poll 5 page_focus "$1" || { fail "the page did not report focus=$1: '$(probe title)'"; return 1; }; }
# digests REGION: distinct pixel digests of the region over ~1 s (the caret blinks, so one sample is not enough).
# A failing probe or an empty set is an error: two empty sets must never compare equal.
digests() { local out; out=$(probe hash "$@" --samples 8 --interval 0.12 | sort) && [ -n "$out" ] || return 1; echo "$out"; }
bar_drawn() { local url empty
  url=$(digests $URL_REGION) && [ "$(wc -l <<<"$url")" -eq 1 ] && empty=$(probe hash $EMPTY_REGION) || return 1
  [ "$url" != "$empty" ]; }
# Only the keys view has a white input here: its inside reads like the white page (the other views show the grey chrome).
# BLANK_HASH is the white page region, hashed once by open_keys. A failing probe or an empty digest never matches.
keys_view() { local k; k=$(probe hash $KEYS_FIELD_REGION) && [ -n "$k" ] && [ "$k" = "$BLANK_HASH" ]; }
# await_change BEFORE MSG REGION...: the region leaves its BEFORE digest set within 5 samples (each takes ~1 s), else MSG.
# GTK may not have redrawn yet when the keys or the click arrive, hence the bounded sampling.
await_change() {
  local before=$1 msg=$2 after i; shift 2
  for i in $(seq 5); do
    after=$(digests "$@") || { fail "pixel probe failed"; return 1; }
    [ -z "$(comm -12 <(echo "$before") <(echo "$after"))" ] && return 0
  done
  fail "$msg"; return 1
}
# Types a dummy into the already clicked field; the field must look different (digest sets disjoint from BEFORE).
# Typing lands in the middle of the bar's current URL (the click sets the caret): any change proves arrival.
expect_typing_lands() { # BEFORE REGION...
  local before=$1; shift
  xin type zzz
  await_change "$before" "the field did not change after typing: the keys did not reach it" "$@"
}
open_keys() { # "Clés IA": the keys view must replace the page and show its input, else the layout moved or "Historique" opened
  local region=$KEY_REGION before
  before=$(digests $region) || { fail "pixel probe failed"; return 1; }
  BLANK_HASH=$(probe hash "$BLANK_X" "$BLANK_Y" 100 12) && [ -n "$BLANK_HASH" ] || { fail "pixel probe failed"; return 1; }
  click "$((ox + keys_x))" "$((oy + keys_y))" 0.05
  await_change "$before" "the AI-keys view did not open" $region || return 1
  quiet_poll 5 keys_view || { fail "the region changed but it is not the enabled AI-keys view (a locked keychain disables the input)"; return 1; }
}

# The body runs in a subshell under set -e: a failing command ends this case only, never the whole run.
run_case() {
  local status=0; case_name=$1; shift
  [ -z "${ONLY:-}" ] || [ "$ONLY" = "$case_name" ] || return 0
  if start_shell "$1"; then
    ( set -e; "${@:2}" ) & wait $! || status=$?
    [ "$status" -eq 0 ] || fail "a command failed (exit $status)"
  fi
  stop_shell
}

# Compact cases (#1115): the stored appearance has compact on, the chrome starts concealed and the chord reveals it.
run_compact_case() {
  store_appearance light blue tint false "$XDG_CONFIG_HOME" true; compact_case=1
  run_case "$@"
  compact_case=; card_off "$XDG_CONFIG_HOME"
}
# shown BEFORE: the bar region differs from BEFORE (the digests of the concealed chrome) in every sample.
expect_shown() { local after; after=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  [ -z "$(comm -12 <(echo "$1") <(echo "$after"))" ] || fail "$2"; }
# await_back BEFORE MSG: the bar region is back to BEFORE within 5 samples (each takes ~1 s).
await_back() { local i after
  for i in $(seq 5); do
    after=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
    [ "$after" = "$1" ] && return 0
  done
  fail "$2"; return 1; }
# The hover watch keeps a chrome shown while the pointer rests on it (#1116): compact cases start with it on the page.
park_pointer() { xin move "$INPUT_X" "$INPUT_Y"; }
reveal_chrome() { # sets hidden: digests of the concealed chrome's place
  park_pointer
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  xin chord ctrl,shift s
  await_change "$hidden" "the chord did not reveal the chrome" $BAR_REGION; }

# bar_types: after a bar click, type: the bar changes. Callers click first; it samples the bar before typing.
bar_types() {
  local region=$BAR_REGION before
  before=$(digests $region) || { fail "pixel probe failed"; return 1; }
  expect_typing_lands "$before" $region
}
# The page starts unfocused here, so no "focus left the page" poll: it would pass on the first sample and prove nothing.
c_bar_types()       { click "$BAR_X" "$BAR_Y" 0.05; bar_types; expect_input ""; }
c_input_then_type() { click "$INPUT_X" "$INPUT_Y"; xin type abc; expect_input abc
  settle; page_focus true || fail "document.hasFocus() is not true: '$(probe title)'"; }
c_page_then_bar()   { click "$INPUT_X" "$INPUT_Y" 0.05
  # The page starts unfocused: without this, a stale f=false could satisfy the unfocused poll after the bar click.
  await_focus true
  # Keys are typed without waiting for the page to learn it lost the focus (document.hasFocus() is an
  # asynchronous echo, not the routing). bar_types samples the bar first, so typing is not instant.
  click "$BAR_X" "$BAR_Y" 0.05
  bar_types; expect_input ""
  await_focus false; expect_input ""; }
c_bar_then_page()   { click "$BAR_X" "$BAR_Y" 0.05
  # Without this, an f=true title from before the bar click could satisfy the poll below.
  await_focus false
  click "$INPUT_X" "$INPUT_Y" 0.05
  # Unlike page-then-bar, this waits: a key within 50 ms of the click is lost here (#530).
  await_focus true
  xin type abc; expect_input abc; }
c_outside_field()   { local region=$BAR_REGION before after
  click "$BLANK_X" "$BLANK_Y"; before=$(digests $region) || { fail "pixel probe failed"; return 1; }
  xin type qqq; after=$(digests $region) || { fail "pixel probe failed"; return 1; }
  [ "$before" = "$after" ] || fail "the URL bar changed after typing outside any field"
  expect_input ""; }
# Positive control for the theft cases: same blank click as c_outside_field, but on theft.html the script must move the caret to its input.
c_theft_control()   { click "$BLANK_X" "$BLANK_Y"; xin type abc; expect_input abc; }
# Ctrl+Shift+A toggles the AI panel from any focus and the page never sees it (#717). Where the focus is shows in
# the page's key log: a key typed after the chord reaches the page only if the page still holds the focus.
# chord_opens: the chord changes the open-panel region, so the toggle handler ran (a still-closed panel keeps its digests).
chord_opens() { local before; before=$(digests $AI_OPEN_REGION) || { fail "pixel probe failed"; return 1; }
  xin chord ctrl,shift a
  await_change "$before" "the AI panel did not open after the chord" $AI_OPEN_REGION; }
# expect_closed CLOSED: the open-panel region shows its closed digests again (the panel is not drawn).
expect_closed() { local after; settle; after=$(digests $AI_OPEN_REGION) || { fail "pixel probe failed"; return 1; }
  [ "$after" = "$1" ] || fail "the AI panel is still drawn: the open-panel region is not back to its closed digests"; }
c_chord_page()  { local before; click "$INPUT_X" "$INPUT_Y" 0.05; await_focus true
  chord_opens || return 1; expect_input ""         # the page saw no keydown for the chord
  # After the open: the field's baseline does not depend on the probe page's background colour.
  before=$(digests $AI_FIELD_REGION) || { fail "pixel probe failed"; return 1; }
  expect_typing_lands "$before" $AI_FIELD_REGION   # opened: typed keys reach the panel's message field...
  expect_input ""                                  # ...and not the page
  xin chord ctrl,shift a; settle; xin type y; expect_input y; }  # closed: the focus is back on the page
c_chord_bar()   { local before after closed  # compared with the caret gone (a click outside), so only inserted text differs
  click "$BLANK_X" "$BLANK_Y" 0.05; before=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  closed=$(digests $AI_OPEN_REGION) || { fail "pixel probe failed"; return 1; }
  click "$BAR_X" "$BAR_Y" 0.05; await_focus false
  chord_opens || return 1                          # the toggle happened: the panel is drawn
  xin chord ctrl,shift a; expect_closed "$closed"  # closes it: the panel is gone, no character inserted in the bar
  click "$BLANK_X" "$BLANK_Y" 0.05; after=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  [ "$before" = "$after" ] || fail "the URL bar changed after the chord"; }
# A window too narrow for the panel (#771, PO decision): the layout refuses the open, nothing appears, so the focus
# stays in the URL bar and typed text lands there.
c_chord_narrow() { local closed
  probe resize 450 600; settle
  origin=$(probe origin) && read -r ox oy <<<"$origin" && [ -n "${oy:-}" ] || { fail "cannot read the window origin"; return 1; }
  set_regions  # the window manager may have moved the window
  closed=$(digests $AI_OPEN_REGION) || { fail "pixel probe failed"; return 1; }
  click "$BAR_X" "$BAR_Y" 0.05; await_focus false
  xin chord ctrl,shift a; expect_closed "$closed"  # refused: the panel did not open
  bar_types; expect_input ""; }                    # the focus stayed in the bar: typed text lands there, not in the page
c_other_keys()  { click "$INPUT_X" "$INPUT_Y" 0.05; await_focus true
  xin chord ctrl a; xin chord shift a; xin chord ctrl,shift b; xin chord - a
  expect_input "aABa"; }  # Ctrl+A, Shift+A, Ctrl+Shift+B, A each reach the page (logged as a A B a)
# The pointer on the left edge shows the concealed chrome; back on the page hides it again (#1116).
c_reveal_hover() { local hidden
  park_pointer; settle
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  xin move "$((ox + 1))" "$INPUT_Y"; settle
  expect_shown "$hidden" "the pointer on the left edge did not reveal the chrome"
  park_pointer
  await_back "$hidden" "the pointer back on the page did not hide the chrome"; }
# Deactivating the window sends the chrome's webview a focus-out; the shell must not read it as a move away (#1115).
c_reveal_deactivate() { local hidden draft after
  reveal_chrome || return 1
  click "$BAR_X" "$BAR_Y" 0.05; xin type zzz
  draft=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  python3 -I "$here/wm_probe.py" other & other_pid=$!  # not the `probe` function: kill must reach python
  # Killed on any exit of this case body (a subshell): a second window left up would break the next cases.
  trap 'kill "$other_pid" 2>/dev/null || true' EXIT
  # `active` fails both when another window is active and when Vigie cannot be found: ask for the latter explicitly.
  quiet_poll 5 bash -c "! python3 -I '$here/wm_probe.py' active && python3 -I '$here/wm_probe.py' origin" || { fail "the second window did not take the focus"; return 1; }
  settle; expect_shown "$hidden" "deactivating the window hid the chrome"
  kill "$other_pid"; wait "$other_pid" 2>/dev/null || true
  quiet_poll 5 probe active || { fail "the Vigie window was not activated again"; return 1; }
  settle; expect_shown "$hidden" "activating the window again hid the chrome"
  after=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  [ -n "$(comm -12 <(echo "$draft") <(echo "$after"))" ] || fail "the address bar lost its draft"; }
c_reveal_panel() { local hidden closed size
  park_pointer
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  closed=$(digests $AI_OPEN_REGION) || { fail "pixel probe failed"; return 1; }
  size=$(page_size) && [ -n "$size" ] || { fail "the page reports no size: '$(probe title)'"; return 1; }
  chord_opens || return 1
  expect_shown "$hidden" "the open panel did not reveal the chrome"
  xin chord ctrl,shift s; xin escape; settle
  expect_shown "$hidden" "Ctrl+Shift+S or Escape hid the chrome while the panel is open"
  [ "$(digests $AI_OPEN_REGION)" != "$closed" ] || fail "the panel closed on Ctrl+Shift+S or Escape"
  [ "$(page_size)" = "$size" ] || fail "the page was resized by the open panel: $size -> $(page_size)"
  xin chord ctrl,shift a; expect_closed "$closed"
  await_back "$hidden" "closing the panel did not hide the chrome"; }
# Escape in the chrome hides it and the keys typed next all reach the page (#1183).
c_reveal_escape() { local hidden
  click "$INPUT_X" "$INPUT_Y" 0.05; await_focus true
  reveal_chrome || return 1
  await_focus false
  xin escape
  await_back "$hidden" "Escape in the chrome did not hide it" || return 1
  await_focus true
  xin type ab; expect_input "ab"; }
# A second reveal by the chord after a chord hide: the chrome's first keys reach the address bar (#1183).
c_reveal_again() { local hidden
  reveal_chrome || return 1
  xin chord ctrl,shift s; await_back "$hidden" "the second chord did not hide the chrome" || return 1
  xin chord ctrl,shift s; await_change "$hidden" "the third chord did not reveal the chrome" $BAR_REGION || return 1
  # A lost first key leaves "b" in the bar, a pixel change too: so compare with the same text typed again over the
  # selection (the flag is spent by then; a Ctrl+A would spend it, so the selection is a triple click, sent by one process).
  # The check is an overlap: the two digest sets must share at least one digest; "b" and "ab" share none.
  local first second
  xin click "$BAR_X" "$BAR_Y" 3; xin type ab; settle
  first=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  xin chord ctrl a; xin type ab; settle
  second=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  [ -n "$(comm -12 <(echo "$first") <(echo "$second"))" ] || fail "the address bar does not hold 'ab' after the first typing: a key was lost"; }
# The provider picker lives in the AI panel: its native popup grabs the pointer and the chrome's webview gets a
# focus-out; the chrome must stay shown, and Escape closes the popup only (#1115, decision 3).
c_reveal_picker() { local hidden closed popup before
  park_pointer
  hidden=$(digests $BAR_REGION) || { fail "pixel probe failed"; return 1; }
  closed=$(digests $AI_OPEN_REGION) || { fail "pixel probe failed"; return 1; }
  chord_opens || return 1
  popup="$((ox + 305)) $((oy + 36)) 316 160"
  before=$(digests $popup) || { fail "pixel probe failed"; return 1; }
  click "$((ox + 460))" "$((oy + 22))" 0.5
  await_change "$before" "the provider popup did not open" $popup || return 1
  expect_shown "$hidden" "the open provider popup hid the chrome"
  xin escape; settle
  expect_shown "$hidden" "Escape in the open popup hid the chrome"
  [ "$(digests $AI_OPEN_REGION)" != "$closed" ] || fail "Escape in the open popup closed the panel"; }
page_size() { probe title | sed -n 's/.*|s=\([0-9]*x[0-9]*\)|.*/\1/p'; }
keys_types() { local region=$KEY_REGION before
  open_keys; click "$((ox + 150))" "$((oy + 167))"; before=$(digests $region) || { fail "pixel probe failed"; return 1; }
  expect_typing_lands "$before" $region
}
c_keys()            { keys_types; expect_input ""; }

# Kill what is still running and remove the temp dirs, also when a command aborts the script.
cleanup() {
  kill "${shell_pid:-}" "${wm:-}" "${srv:-}" 2>/dev/null || true
  # Every keyring daemon started after the run began (as measure-keychain.sh does): the user's own one survives.
  [ -z "${pre_pids:-}" ] || keyring_kill_since "$pre_pids"
  wait 2>/dev/null || true
  # Keep the evidence of a failing run: $tmp is deleted below.
  if compgen -G "${tmp:-/nonexistent}/failed.*" >/dev/null; then
    local f
    for f in "$tmp"/failed.*; do  # each failed case: its own shell stderr
      echo "--- shell stderr [${f##*/failed.}] ---" >&2; cat "$tmp/err.${f##*/failed.}" >&2 2>/dev/null || true
    done
    echo "--- openbox.log ---" >&2; cat "$tmp/openbox.log" >&2 2>/dev/null || true
    echo "--- http.log ---" >&2; cat "$tmp/http.log" >&2 2>/dev/null || true
  fi
  rm -rf "${tmp:-}" "${site:-}"
}

http_up() { python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' "http://127.0.0.1:$port/probe.html"; }

# setup_run: the private profile, page server, keychain and window manager every case needs (sets tmp, site, port, wm, srv).
setup_run() {
  case_name=setup
  tmp=$(mktemp -d) site=$(mktemp -d)
  pre_pids=$(keyring_snapshot)
  trap cleanup EXIT
  # Never touch the real profile: keyring, history.sqlite and config.toml live under these.
  mkdir -p "$tmp"/{home,data,config,run}; chmod 700 "$tmp/run"
  export HOME="$tmp/home" XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="$tmp/run"
  card_off "$XDG_CONFIG_HOME"
  printf '%s' "$PROBE_PAGE" >"$site/probe.html"
  printf '%s' "$KEYS_PAGE" >"$site/keys.html"
  printf '%s' "$THEFT_PAGE" >"$site/theft.html"
  printf '%s' "$SIZE_PAGE" >"$site/size.html"
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$site" >/dev/null 2>"$tmp/http.log" &
  srv=$!
  quiet_poll 5 http_up || fail "the HTTP server never answered"
  # The AI-keys fields are disabled without a keychain service: a private one, unlocked with a throwaway password.
  # Computed upper bound, not measured: 200 x (0.1 s + two busctl calls of at most 2 s each) = 820 s. With a hung
  # keyring service only get-property waits (the bus answers NameHasOwner), so about 420 s.
  # A hung bus daemon is not covered: the connection is not bounded by --timeout (measured 91 s per call).
  # See secrets_unlocked in measure-shell.sh for the activation race the poll avoids. Not reproduced here (40/40 isolated
  # runs plus 120/120 under load unlocked on the first poll), so that cause is the likely one, not a proven one.
  keyring_start_unlocked throwaway-password 200 || fail "the keychain service did not unlock"
  openbox >"$tmp/openbox.log" 2>&1 &
  wm=$!
  # 'wm' also waits for openbox's startup input focus: a window mapped before it never becomes active (#342).
  quiet_poll 5 probe wm || fail "openbox did not take over the display (no Openbox _NET_SUPPORTING_WM_CHECK window, or the input focus is not on that check window yet)"
}

run() {
  local rc=0 case_name=setup
  setup_run
  if ! compgen -G "$tmp/failed.*" >/dev/null; then
    run_case bar-click-then-type    probe.html c_bar_types
    run_case page-input-focus       probe.html c_input_then_type
    run_case page-then-bar          probe.html c_page_then_bar
    run_case bar-then-page          probe.html c_bar_then_page
    run_case click-outside-field    probe.html c_outside_field
    run_case ai-keys-field          probe.html c_keys
    run_case ai-chord-from-page     keys.html c_chord_page
    run_case ai-chord-from-bar      keys.html c_chord_bar
    run_case ai-chord-narrow-window keys.html c_chord_narrow
    run_case ai-other-keys-reach    keys.html c_other_keys
    run_case focus-theft-control    theft.html c_theft_control
    run_case focus-theft-bar        theft.html c_bar_types
    run_case focus-theft-ai-keys    theft.html c_keys
    run_compact_case reveal-hover      keys.html c_reveal_hover
    run_compact_case reveal-deactivate keys.html c_reveal_deactivate
    run_compact_case reveal-panel      size.html c_reveal_panel
    run_compact_case reveal-picker     keys.html c_reveal_picker
    run_compact_case reveal-escape     keys.html c_reveal_escape
    run_compact_case reveal-again      keys.html c_reveal_again
  fi
  compgen -G "$tmp/failed.*" >/dev/null && rc=1
  return "$rc"
}

# Sourced by compact-evidence.sh: the helpers and setup_run are defined, nothing runs.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
if [ "${1:-}" = --inner ]; then
  run
else
  cargo build -p vigie-shell --locked
  xvfb-run -a dbus-run-session -- "$self" --inner
fi
