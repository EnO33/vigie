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
here=$(pwd)/tools/engine
probe() { python3 -I "$here/wm_probe.py" "$@"; }
xin() { python3 -I "$here/xtest_input.py" "$@"; }

PROBE_PAGE='<body style="margin:0"><input style="position:absolute;left:20px;top:20px;width:200px;height:30px">
<script>const i=document.querySelector("input");
function r(){document.title="in="+i.value+"|f="+document.hasFocus()}
i.oninput=r;setInterval(r,100);r()</script>'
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
  BAR_X=$((ox + 150)) BAR_Y=$((oy + 24))
  INPUT_X=$((ox + 420)) INPUT_Y=$((oy + 35))
  BLANK_X=$((ox + 600)) BLANK_Y=$((oy + 300))
  BAR_REGION="$((ox + 10)) $((oy + 8)) 280 32"
  # The URL is in the bar: the first 24x20 px of the input's text area are stable over one digests window and differ
  # from the same-size, always empty end of the input (an empty bordered bar passes neither the difference nor, once
  # the URL arrives late, the window). The chrome is ~300 px wide and the URL ends before x+264.
  URL_REGION="$((ox + 17)) $((oy + 14)) 24 20" EMPTY_REGION="$((ox + 264)) $((oy + 14)) 24 20"
  KEY_REGION="$((ox + 4)) $((oy + 149)) 292 36"
  # Only the keys view has a white input here: its inside reads like the white page (the other views show the grey chrome).
  KEYS_FIELD_REGION="$((ox + 12)) $((oy + 160)) 100 12"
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
keys_types() { local region=$KEY_REGION before
  open_keys; click "$((ox + 150))" "$((oy + 167))"; before=$(digests $region) || { fail "pixel probe failed"; return 1; }
  expect_typing_lands "$before" $region
}
c_keys()            { keys_types; expect_input ""; }

# Kill what is still running and remove the temp dirs, also when a command aborts the script.
cleanup() {
  kill "${shell_pid:-}" "${wm:-}" "${srv:-}" "${keyring:-}" 2>/dev/null || true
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
# keychain_unlocked: re-reads the property on each call (a frozen string would make poll useless).
# The name owner is checked first with NameHasOwner, which is false for an activatable-only name and never
# activates a service (plain `busctl list` would match the activatable row): reading the property before the
# unlocked daemon owns the name makes D-Bus start a second, password-less instance that stays locked for good
# (the race documented in measure-keychain.sh). Not reproduced here (40/40 isolated runs plus 120/120 under load
# unlocked on the first poll), so this cause is the likely one, not a proven one. --timeout bounds a hung bus.
keychain_unlocked() {
  [ "$(busctl --user --timeout=2 call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus NameHasOwner s org.freedesktop.secrets)" = "b true" ] &&
  [ "$(busctl --user --timeout=2 get-property org.freedesktop.secrets /org/freedesktop/secrets/collection/login org.freedesktop.Secret.Collection Locked)" = "b false" ]
}

http_up() { python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' "http://127.0.0.1:$port/probe.html"; }

run() {
  local rc=0 case_name=setup
  tmp=$(mktemp -d) site=$(mktemp -d)
  trap cleanup EXIT
  # Never touch the real profile: keyring, history.sqlite and config.toml live under these.
  mkdir -p "$tmp"/{home,data,config,run}; chmod 700 "$tmp/run"
  export HOME="$tmp/home" XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="$tmp/run"
  printf '%s' "$PROBE_PAGE" >"$site/probe.html"
  printf '%s' "$THEFT_PAGE" >"$site/theft.html"
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$site" >/dev/null 2>"$tmp/http.log" &
  srv=$!
  poll http_up || fail "the HTTP server never answered"
  # The AI-keys fields are disabled without a keychain service: a private one, unlocked with a throwaway password.
  printf 'throwaway-password' | gnome-keyring-daemon --unlock --components=secrets >/dev/null
  # Bound: 200 x (0.1 s + two single-call busctl invocations of at most 2 s each) = 820 s worst case, a hung bus included.
  POLL_TRIES=200 poll keychain_unlocked || fail "the keychain service did not unlock"
  # Its pid is the owner of the secrets name on our private bus; cleanup kills it (as measure-keychain.sh does).
  keyring=$(busctl --user --timeout=2 list | awk '$1 == "org.freedesktop.secrets" { print $2 }')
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
