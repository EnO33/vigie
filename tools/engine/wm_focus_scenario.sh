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

# A failure is also recorded in a file: case bodies run in a subshell, where `rc` is not visible.
fail() { echo "FAIL [$case_name]: $*" >&2; rc=1; : >"$tmp/failed.$case_name"; }

# poll CMD...: the command succeeds within POLL_TRIES (default 50) attempts. Each takes 0.1 s plus the command's own time,
# so the bound is POLL_TRIES x (0.1 s + that time): about 60 s for http_up (timeout=1, 50 x 1.1 s) when it hangs.
poll() { local i; for i in $(seq "${POLL_TRIES:-50}"); do "$@" >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }

start_shell_process() { # PAGE (file name under $site)
  local page=$1
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker "http://127.0.0.1:$port/$page" >"$tmp/out" 2>>"$tmp/err.$case_name" &  # appended: a retry keeps the first attempt's stderr
  shell_pid=$!
  poll grep -qxF VIGIE_SPIKE_READY "$tmp/out" || { fail "shell never became ready"; return 1; }
  poll probe title || { fail "no Vigie window with a probe title"; return 1; }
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
  start_shell_process "$page" || return 1
  # A window manager that failed to start must not give a false green.
  # Under CPU load openbox sometimes never activates the first window it sees (_NET_ACTIVE_WINDOW stays
  # unset for 20 s; reproduced on main too, not root-caused). A second window then gets focus, so remap once.
  if ! POLL_TRIES=100 poll probe active; then
    echo "retry [$case_name]: openbox did not activate the first window, restarting the shell" >&2
    stop_shell; start_shell_process "$page" || return 1
    POLL_TRIES=100 poll probe active || { fail "openbox does not report the Vigie window as active (_NET_ACTIVE_WINDOW)"; return 1; }
  fi
  origin=$(probe origin) && read -r ox oy <<<"$origin" && [ -n "${oy:-}" ] || { fail "cannot read the window origin"; return 1; }
  set_regions
  read -r keys_x keys_y < <(python3 -I "$here/ui_drive.py" keys-open-xy) || { fail "cannot read the AI-keys tab position"; return 1; }
  # Interface view drawn: the URL is painted in the bar (see bar_drawn).
  poll bar_drawn || { fail "the interface view was never drawn (no URL in the bar, or still changing)"; return 1; }
}
stop_shell() { kill "$shell_pid" 2>/dev/null || true; wait "$shell_pid" 2>/dev/null || true; }

click() { xin click "$1" "$2"; sleep "${3:-0.4}"; }
settle() { sleep 0.7; }  # the probe page republishes its title every 100 ms
# Polled, not read once: a late title and a lost key look the same in one read, but a lost key never shows up. The
# settle first keeps the empty case honest: a stray key must have time to arrive before "in=|" is accepted.
title_starts() { probe title | grep -q "^in=$1|"; }
expect_input() { # VALUE: the page <input> holds exactly VALUE
  settle
  poll title_starts "$1" || fail "page input should hold '$1', title is '$(probe title)'"
}
page_focus() { probe title | grep -q "|f=$1$"; }  # true|false
# await_focus true|false: the page reports that document.hasFocus() state within the poll bound.
await_focus() { poll page_focus "$1" || { fail "the page did not report focus=$1: '$(probe title)'"; return 1; }; }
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
  poll keys_view || { fail "the region changed but it is not the enabled AI-keys view (a locked keychain disables the input)"; return 1; }
}

# The body runs in a subshell under set -e: a failing command ends this case only, never the whole run.
run_case() {
  local status=0; case_name=$1; shift
  if start_shell "$1"; then
    ( set -e; "${@:2}" ) & wait $! || status=$?
    [ "$status" -eq 0 ] || fail "a command failed (exit $status)"
  fi
  stop_shell
}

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

run() {
  local rc=0 case_name=setup
  tmp=$(mktemp -d) site=$(mktemp -d)
  pre_pids=$(keyring_snapshot)
  trap cleanup EXIT
  # Never touch the real profile: keyring, history.sqlite and config.toml live under these.
  mkdir -p "$tmp"/{home,data,config,run}; chmod 700 "$tmp/run"
  export HOME="$tmp/home" XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="$tmp/run"
  printf '%s' "$PROBE_PAGE" >"$site/probe.html"
  printf '%s' "$KEYS_PAGE" >"$site/keys.html"
  printf '%s' "$THEFT_PAGE" >"$site/theft.html"
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$site" >/dev/null 2>"$tmp/http.log" &
  srv=$!
  poll http_up || fail "the HTTP server never answered"
  # The AI-keys fields are disabled without a keychain service: a private one, unlocked with a throwaway password.
  # Computed upper bound, not measured: 200 x (0.1 s + two busctl calls of at most 2 s each) = 820 s. With a hung
  # keyring service only get-property waits (the bus answers NameHasOwner), so about 420 s.
  # A hung bus daemon is not covered: the connection is not bounded by --timeout (measured 91 s per call).
  # See secrets_unlocked in measure-shell.sh for the activation race the poll avoids. Not reproduced here (40/40 isolated
  # runs plus 120/120 under load unlocked on the first poll), so that cause is the likely one, not a proven one.
  keyring_start_unlocked throwaway-password 200 || fail "the keychain service did not unlock"
  openbox >"$tmp/openbox.log" 2>&1 &
  wm=$!
  poll probe wm || fail "openbox did not take over the display"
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
  fi
  compgen -G "$tmp/failed.*" >/dev/null && rc=1
  return "$rc"
}

if [ "${1:-}" = --inner ]; then
  run
else
  cargo build -p vigie-shell --locked
  xvfb-run -a dbus-run-session -- "$self" --inner
fi
