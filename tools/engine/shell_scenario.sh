#!/usr/bin/env bash
# vigie-shell scenario under Xvfb: start-up marker, then a window title that comes from the page.
# The page title differs from the default "Vigie" title to prove it comes from the page. It is
# read by `find_window_title.py` (libX11), without x11-utils: a missing title is a failure.
# Every wait on the shell or on the local server is bounded: a regression fails, it never hangs.
# Sourcing this file defines the helpers, sets strict mode, moves to the repo root and sets here/self (see shell_scenario_test.sh).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
here=$(pwd)/tools/engine
self=$here/shell_scenario.sh

# poll SECONDS CMD...: CMD succeeds, waiting at least SECONDS (and under SECONDS + 1) of wall-clock time. CMD runs once more at the deadline.
# SECONDS is a whole-second counter that may be about to tick: the +1 keeps the wait from being cut short.
poll() {
  local end=$((SECONDS + $1 + 1))
  shift
  while :; do
    "$@" && return 0
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.1
  done
}

# free_port: prints a free loopback TCP port.
free_port() {
  python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

gone() { ! kill -0 "$1" 2>/dev/null; }
ready_or_gone() { grep -qxF VIGIE_SPIKE_READY "$2" || gone "$1"; }

# wait_ready PID OUT CASE [SECONDS]: waits for the ready marker in OUT. Fails, naming CASE, if the
# marker never comes or if the process PID ends first (its exit code is reported).
wait_ready() {
  poll "${4:-10}" ready_or_gone "$1" "$2"
  grep -qxF VIGIE_SPIKE_READY "$2" && return 0
  if gone "$1"; then
    local code=0
    wait "$1" || code=$?
    echo "$3: exited before ready marker (code $code)" >&2
  else
    echo "$3: no ready marker" >&2
  fi
  return 1
}

# wait_exit PID CASE [SECONDS]: waits for the child PID to end and sets WAIT_CODE to its exit
# code. Past the deadline it names CASE, kills the process and fails.
wait_exit() {
  WAIT_CODE=0
  if poll "${3:-10}" gone "$1"; then
    wait "$1" || WAIT_CODE=$?
    return 0
  fi
  echo "$2: shell still running after ${3:-10} s, killed" >&2
  kill -KILL "$1" 2>/dev/null || true
  wait "$1" 2>/dev/null || true
  return 1
}

# stop PID CASE [SECONDS]: asks the shell to end, then reaps it within a deadline (default
# STOP_SECONDS or 10). Fails if it had to be killed; its exit code does not matter.
stop() {
  kill "$1" 2>/dev/null || true
  wait_exit "$1" "$2" "${3:-${STOP_SECONDS:-10}}"
}

# wait_server URL NAME [SECONDS]: waits until the local server NAME answers at URL, one Python
# loop with a monotonic deadline (a server that stalls cannot stretch it).
wait_server() {
  python3 -I -c '
import sys, time, urllib.request
end = time.monotonic() + float(sys.argv[2])
while True:
    left = end - time.monotonic()
    if left <= 0:
        sys.exit(1)
    try:
        urllib.request.urlopen(sys.argv[1], timeout=min(1.0, left))
        sys.exit(0)
    except Exception:
        time.sleep(min(0.1, left))' "$1" "${3:-5}" 2>/dev/null && return 0
  echo "$2: local server never answered at $1" >&2
  return 1
}

# serve_dir DIR NAME: serves DIR on a free loopback port (SRV_PID, SRV_PORT) once it answers.
serve_dir() {
  SRV_PORT=$(free_port)
  python3 -I -m http.server "$SRV_PORT" --bind 127.0.0.1 --directory "$1" >/dev/null 2>&1 &
  SRV_PID=$!
  wait_server "http://127.0.0.1:$SRV_PORT/" "$2" || { kill "$SRV_PID" 2>/dev/null || true; return 1; }
}

# has_layout W H: in the window titled "Vigie page locale", the bar takes 300 px on the left and the
# page view the rest (width W - 300), over the full height H. Views are no longer X windows
# (ADR-0011): the layout is read from pixels (`ui_drive.py layout`), which checks four conditions:
# bar colour, active row, white page body, blue marker in the corner. It only works with the page
# built by run() below (white body plus the marker block).
has_layout() {
  # Transient failures stay quiet; one last run prints the failed condition.
  poll 5 python3 -I "$here/ui_drive.py" layout "$1" "$2" 2>/dev/null ||
    python3 -I "$here/ui_drive.py" layout "$1" "$2"
}

# scenario_profile: the whole --inner run (all cases) shares one empty XDG profile and a private runtime
# dir, so the caller's session bus (DBUS_SESSION_BUS_ADDRESS, $XDG_RUNTIME_DIR/bus, /run/user/UID/bus) is
# out of reach and a run never writes into the developer's history, config or keyring
# (SCENARIO_PROFILE: the directory to remove).
scenario_profile() {
  SCENARIO_PROFILE=$(mktemp -d)
  mkdir "$SCENARIO_PROFILE"/{data,config,cache,state,run}
  chmod 700 "$SCENARIO_PROFILE/run"
  export XDG_RUNTIME_DIR=$SCENARIO_PROFILE/run
  export XDG_DATA_HOME=$SCENARIO_PROFILE/data XDG_CONFIG_HOME=$SCENARIO_PROFILE/config
  export XDG_CACHE_HOME=$SCENARIO_PROFILE/cache XDG_STATE_HOME=$SCENARIO_PROFILE/state
  unset DBUS_SESSION_BUS_ADDRESS
}

run() {
  local site out err shell_pid size marker rc=1
  site=$(mktemp -d) out=$(mktemp) err=$(mktemp)
  # The marker block (colour from ui_drive.py) sits at the page view's bottom-right corner: it proves the view shrank.
  marker=$(python3 -I "$here/ui_drive.py" marker-color) || { rm -rf "$site" "$out" "$err"; return 1; }
  printf '<title>Vigie page locale</title><p>ok</p><div style="position:fixed;right:0;bottom:0;width:20px;height:20px;background:%s"></div>' "$marker" >"$site/index.html"
  # The page must be served before the shell starts.
  serve_dir "$site" "page scenario" || { rm -rf "$site" "$out" "$err"; return 1; }
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker "http://127.0.0.1:$SRV_PORT/" >"$out" 2>"$err" &
  shell_pid=$!
  if wait_ready "$shell_pid" "$out" "page scenario"; then
    poll 5 python3 -I "$here/find_window_title.py" "Vigie page locale" && rc=0
    # Bar and page shown, then resizes (layout read from pixels).
    if [ "$rc" -eq 0 ]; then
      rc=1
      size=$(python3 -I "$here/window_tree.py" | awk '$1 == 1 { print $4, $5 }')
      # shellcheck disable=SC2086
      if has_layout ${size:-0 0}; then
        rc=0
        for size in "1280 800" "800 600"; do
          python3 -I "$here/resize_window.py" "Vigie page locale" $size || rc=1
          has_layout $size || rc=1
        done
        # Window too narrow: logged, process alive (views are checked again after widening).
        python3 -I "$here/resize_window.py" "Vigie page locale" 200 600 || rc=1
        poll 5 grep -q "fenêtre trop étroite" "$err" || rc=1
        # The window itself is 200 px wide now, so pixels cannot show the views: widen it again.
        python3 -I "$here/resize_window.py" "Vigie page locale" 800 600 || rc=1
        has_layout 800 600 || rc=1
        kill -0 "$shell_pid" || rc=1
      fi
    fi
  fi
  if [ "$rc" -ne 0 ]; then
    echo "page scenario failed (marker, title, bar, bounds or narrow window)" >&2
    cat "$err" >&2
  fi
  kill "$SRV_PID" 2>/dev/null || true
  stop "$shell_pid" "page scenario" || rc=1
  rm -rf "$site" "$out" "$err"
  return "$rc"
}

# Configuration: started with XDG_CONFIG_HOME=$1 (optional config.toml), the shell starts (the
# marker appears), logs no "vigie-shell : " line if $1 = missing, and otherwise one such line
# without the secret SECRET-TOKEN. Only non-fatality is checked (process alive), not the exit code.
config_case() {
  local cfg out err pid rc=1 mode=$1
  cfg=$(mktemp -d) out=$(mktemp) err=$(mktemp)
  mkdir -p "$cfg/vigie"
  [ "$mode" = invalid ] && printf 'search_engine = "SECRET-TOKEN\n' >"$cfg/vigie/config.toml"
  XDG_CONFIG_HOME=$cfg "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>"$err" &
  pid=$!
  if wait_ready "$pid" "$out" "config scenario ($mode)"; then
    kill -0 "$pid" && rc=0
    if [ "$mode" = invalid ]; then
      grep -q '^vigie-shell : ' "$err" || rc=1
      ! grep -q SECRET-TOKEN "$err" || rc=1
    else
      ! grep -q '^vigie-shell : ' "$err" || rc=1
    fi
  fi
  [ "$rc" -eq 0 ] || { echo "config scenario ($mode) failed" >&2; cat "$err" >&2; }
  stop "$pid" "config scenario ($mode)" || rc=1
  rm -rf "$cfg" "$out" "$err"
  return "$rc"
}

# Typing "127.0.0.1:PORT/b" + Enter in the bar: the default scheme is https (decision 3 of #116)
# and the local server does not speak TLS, so the attempt is checked, not the page: a raw TCP
# listener receives a TLS ClientHello (first byte 0x16) for an "https" connection.
typed_case() {
  local port out hello pid lis rc=1
  out=$(mktemp) hello=$(mktemp)
  port=$(free_port)
  python3 -I -c '
import socket, sys
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen(1); s.settimeout(20)
c, _ = s.accept(); c.settimeout(5)
open(sys.argv[2], "wb").write(c.recv(1))' "$port" "$hello" &
  lis=$!
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  if wait_ready "$pid" "$out" "typed address scenario"; then
    python3 -I "$here/ui_drive.py" address || echo "typed address scenario: ui_drive.py address failed" >&2
    sleep 0.5
    python3 -I "$here/xtest_input.py" type "127.0.0.1:$port/b"
    python3 -I "$here/xtest_input.py" enter
    # The listener ends once it has read the byte; a shell that never connects must not hold us for its 20 s accept timeout.
    poll 5 gone "$lis" || true
    [ "$(od -An -tx1 "$hello" | tr -d ' \n')" = 16 ] && rc=0
    [ "$rc" -eq 0 ] || echo "typed address scenario: no https ClientHello received" >&2
  fi
  kill "$lis" 2>/dev/null || true
  wait "$lis" 2>/dev/null || true
  stop "$pid" "typed address scenario" || rc=1
  rm -f "$out" "$hello"
  return "$rc"
}

# History: navigation to a local page; after closing, the database holds the address (mode
# "on"), or no database exists (mode "off", [history] enabled = false).
history_case() {
  local mode=$1 data cfg site out pid port rc=1 db
  data=$(mktemp -d) cfg=$(mktemp -d) site=$(mktemp -d) out=$(mktemp)
  db=$data/vigie/history.sqlite
  mkdir -p "$cfg/vigie"
  [ "$mode" = off ] && printf '[history]\nenabled = false\n' >"$cfg/vigie/config.toml"
  printf '<title>Historique</title><p>ok</p>' >"$site/index.html"
  serve_dir "$site" "history scenario ($mode)" || { rm -rf "$data" "$cfg" "$site" "$out"; return 1; }
  port=$SRV_PORT
  XDG_DATA_HOME=$data XDG_CONFIG_HOME=$cfg "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" \
    --ready-marker "http://127.0.0.1:$port/" >"$out" 2>/dev/null &
  pid=$!
  # A shell that never started must fail both modes, not pass "off" for lack of a database.
  if wait_ready "$pid" "$out" "history scenario ($mode)"; then
    local ok=1
    # The visit is recorded once the page title shows: wait for it, then check the shell is alive.
    poll 10 python3 -I "$here/find_window_title.py" Historique || { echo "history scenario ($mode): page never loaded" >&2; ok=0; }
    kill -0 "$pid" 2>/dev/null || { echo "history scenario ($mode): shell crashed after the marker" >&2; ok=0; }
    stop "$pid" "history scenario ($mode)" || ok=0
    if [ "$ok" -eq 1 ]; then
      if [ "$mode" = on ]; then
        [ -f "$db" ] && grep -aqF "127.0.0.1:$port" "$db" && rc=0
      else
        [ ! -e "$data/vigie" ] && rc=0
      fi
    fi
    [ "$rc" -eq 0 ] || echo "history scenario ($mode) failed" >&2
  else
    stop "$pid" "history scenario ($mode)" || true
  fi
  kill "$SRV_PID" 2>/dev/null || true
  rm -rf "$data" "$cfg" "$site" "$out"
  return "$rc"
}

# Termination signals: the shell exits 0 (not 128 + signal) on SIGTERM, SIGINT and SIGHUP.
signal_case() {
  local sig=$1 out pid rc=1
  out=$(mktemp)
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  if wait_ready "$pid" "$out" "signal $sig"; then
    if ! kill "-$sig" "$pid" 2>/dev/null; then
      wait_exit "$pid" "signal $sig" 1 || true
      echo "signal $sig: shell already dead before the signal (exit code $WAIT_CODE)" >&2
    elif wait_exit "$pid" "signal $sig"; then
      if [ "$WAIT_CODE" -eq 0 ]; then rc=0; else echo "signal $sig: exit code $WAIT_CODE, expected 0" >&2; fi
    fi
  else
    stop "$pid" "signal $sig" || true
  fi
  rm -f "$out"
  return "$rc"
}

# close_try: one send of WM_DELETE_WINDOW (CLOSE_RC = close_window.py exit code). Succeeds when poll
# must stop: sent (0) or setup failure (2, no point retrying).
close_try() {
  CLOSE_RC=0
  python3 -I "$here/close_window.py" || CLOSE_RC=$?
  [ "$CLOSE_RC" -eq 0 ] || [ "$CLOSE_RC" -eq 2 ]
}

# Close request: WM_DELETE_WINDOW (a window manager's close button) ends the shell with 0, with no window manager.
close_case() {
  local out pid rc=1
  out=$(mktemp)
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  if wait_ready "$pid" "$out" "close scenario"; then
    # The top-level may not be mapped right after the marker: retry the send.
    if ! poll 5 close_try || [ "$CLOSE_RC" -ne 0 ]; then
      if [ "$CLOSE_RC" -eq 2 ]; then echo "close scenario: setup failure (close_window.py exit 2, see its stderr)" >&2
      else echo "close scenario: no Vigie window to send WM_DELETE_WINDOW to" >&2; fi
      stop "$pid" "close scenario" 2 || true
    # Close request ignored: wait_exit fails and kills, we do not trust the exit code of our own kill.
    elif wait_exit "$pid" "close scenario" 5; then
      if [ "$WAIT_CODE" -eq 0 ]; then rc=0; else echo "close scenario: exit code $WAIT_CODE, expected 0" >&2; fi
    fi
  else
    stop "$pid" "close scenario" || true
  fi
  rm -f "$out"
  return "$rc"
}

# now_ms: prints the wall-clock time in milliseconds.
now_ms() { local t=${EPOCHREALTIME//[.,]/}; echo $((t / 1000)); }

# highest_pid: prints the highest of the pids read on stdin (nothing for empty input).
highest_pid() { sort -n | tail -n1; }

# web_pids SHELL: the WebKitWebProcess children of SHELL, one pid per line (none: empty, status 0).
web_pids() { pgrep -P "$1" -f WebKitWebProcess || true; }

# dead PID: PID is gone or a zombie (a killed child stays listed until it is reaped).
dead() {
  local stat
  stat=$(cat "/proc/$1/stat" 2>/dev/null) || return 0
  stat=${stat##*) }
  [ "${stat:0:1}" = Z ]
}

# interface_of PIDS OLD: the interface process among the 2 web pids: the highest at first (OLD = 0), then the one that is
# not the page process (pids may wrap around, so the highest is only trusted before the page pid is known).
interface_of() {
  if [ "$2" = 0 ]; then highest_pid <<<"$1"; else grep -vx "$PAGE_WEB_PID" <<<"$1" || true; fi
}

# interface_row: the interface shows an active row (ui_drive.py probe prints "None None" otherwise).
interface_row() {
  local seen
  seen=$(python3 -I "$here/ui_drive.py" probe 2>/dev/null) || return 1
  [ "$seen" != "None None" ]
}

# freeze_interface SHELL OLD: waits (10 s, 10 ms steps) for 2 web processes whose highest pid is not OLD (the page
# view is built before the interface view, as in measure-scenarios.sh crash interface), freezes that one with SIGSTOP
# (FROZEN_PID, FROZEN_AT in ms, PAGE_WEB_PID) and checks no row was painted yet. 0: frozen before first paint,
# 3: inconclusive (a row was already visible), 1: no interface process.
freeze_interface() {
  local end=$((SECONDS + 11)) pids
  FROZEN_PID=
  while :; do
    pids=$(web_pids "$1")
    if [ "$(grep -c . <<<"$pids")" -eq 2 ] && [ "$(interface_of "$pids" "$2")" != "$2" ]; then break; fi
    [ "$SECONDS" -ge "$end" ] && { echo "hung interface scenario: no new interface process within 10 s" >&2; return 1; }
    sleep 0.01
  done
  FROZEN_PID=$(interface_of "$pids" "$2")
  [ "$2" != 0 ] || PAGE_WEB_PID=$(grep -vx "$FROZEN_PID" <<<"$pids")
  kill -STOP "$FROZEN_PID" 2>/dev/null || return 1
  FROZEN_AT=$(now_ms)
  # Valid only if the probe says "None None": any other answer (a row, or a probe failure) is inconclusive.
  if [ "$(python3 -I "$here/ui_drive.py" probe 2>/dev/null)" != "None None" ]; then
    echo "hung interface scenario: frozen after the first paint (inconclusive)" >&2
    return 3
  fi
}

# await_gone PID SINCE: PID must still be there before 9 s after SINCE (ms) and gone by 15 s; polls every 10 ms.
await_gone() {
  local t
  while :; do
    t=$(($(now_ms) - $2))
    if dead "$1"; then
      [ "$t" -ge 9000 ] || { echo "hung interface scenario: process $1 gone after only $t ms (expected >= 9000)" >&2; return 1; }
      echo "hung interface scenario: process $1 gone $t ms after the freeze" >&2
      return 0
    fi
    [ "$t" -le 15000 ] || { echo "hung interface scenario: process $1 still there $t ms after the freeze (deadline not applied)" >&2; return 1; }
    sleep 0.01
  done
}

# await_paint SHELL OLD: a new interface process (not OLD) alongside the page process paints a row within 5 s.
await_paint() {
  local end=$((SECONDS + 6)) pids
  while :; do
    pids=$(web_pids "$1")
    if [ "$(grep -c . <<<"$pids")" -eq 2 ] && grep -qx "$PAGE_WEB_PID" <<<"$pids" && [ "$(interface_of "$pids" "$2")" != "$2" ] && interface_row; then
      NEW_PID=$(interface_of "$pids" "$2")
      return 0
    fi
    [ "$SECONDS" -ge "$end" ] && { echo "hung interface scenario: no repainted interface after the recovery" >&2; return 1; }
    sleep 0.05
  done
}

# hung_try MODE ERR OUT: one attempt. recover: freeze, one recovery, no spurious second one. again: the replacement is frozen as
# well and a third process paints. Starts and stops its own shell. 0 pass, 3 inconclusive, else failure.
hung_try() {
  local mode=$1 err=$2 out=$3 pid rc=0 p1 p2 frozen=()
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker "http://127.0.0.1:$SRV_PORT/" >"$out" 2>"$err" &
  pid=$!
  freeze_interface "$pid" 0 || rc=$?
  [ -z "$FROZEN_PID" ] || frozen+=("$FROZEN_PID")
  if [ "$rc" -eq 0 ]; then
    p1=$FROZEN_PID
    await_gone "$p1" "$FROZEN_AT" || rc=1
  fi
  if [ "$rc" -eq 0 ] && [ "$mode" = again ]; then
    # The replacement is frozen as soon as it appears; the freeze rule applies to it too.
    freeze_interface "$pid" "$p1" || rc=$?
    [ -z "$FROZEN_PID" ] || frozen+=("$FROZEN_PID")
    p2=$FROZEN_PID
    [ "$rc" -ne 0 ] || await_gone "$p2" "$FROZEN_AT" || rc=1
    [ "$rc" -ne 0 ] || await_paint "$pid" "$p2" || rc=1
  elif [ "$rc" -eq 0 ]; then
    await_paint "$pid" "$p1" || rc=1
    if [ "$rc" -eq 0 ]; then
      p2=$NEW_PID
      sleep 12
      [ "$(interface_of "$(web_pids "$pid")" "$p1")" = "$p2" ] || { echo "hung interface scenario: second recovery without a hang" >&2; rc=1; }
      ! grep -qi 'InterfaceLost\|interface lost' "$err" || { echo "hung interface scenario: InterfaceLost in stderr" >&2; rc=1; }
    fi
  fi
  kill -0 "$pid" 2>/dev/null || { echo "hung interface scenario: shell died" >&2; rc=1; }
  # Every frozen process is released (it may have been reparented if the shell died), then the shell ends.
  [ "${#frozen[@]}" -eq 0 ] || kill -CONT "${frozen[@]}" 2>/dev/null || true
  stop "$pid" "hung interface scenario" || rc=1
  return "$rc"
}

# Hung interface (RELOAD_DEADLINE, #625/#638): the interface web process is frozen with SIGSTOP at the first load, before it
# paints. MODE recover: one recovery and no spurious one after it. MODE again: a second hang after a recovery. A freeze that
# came after the first paint is inconclusive: new attempt, 3 at most, never a pass.
hung_interface_case() {
  local mode=$1 err out site attempt rc=0
  err=$(mktemp) out=$(mktemp) site=$(mktemp -d)
  # Two web processes exist only once a page is loaded: the page view is built with a URL.
  printf '<title>Vigie hang</title><p>ok</p>' >"$site/index.html"
  serve_dir "$site" "hung interface scenario" || { rm -rf "$err" "$out" "$site"; return 1; }
  for attempt in 1 2 3; do
    rc=0
    hung_try "$mode" "$err" "$out" || rc=$?
    [ "$rc" -eq 3 ] || break
  done
  if [ "$rc" -eq 3 ]; then
    echo "hung interface scenario: could not freeze before first paint" >&2
  fi
  if [ "$rc" -ne 0 ]; then
    echo "hung interface scenario ($mode) failed (attempt $attempt)" >&2
    cat "$err" >&2
    rc=1
  else
    echo "hung interface scenario ($mode): passed on attempt $attempt" >&2
  fi
  kill "$SRV_PID" 2>/dev/null || true
  rm -rf "$err" "$out" "$site"
  return "$rc"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  : # sourced: helpers only
elif [ "${1:-}" = --inner ]; then
  scenario_profile
  trap 'rm -rf "$SCENARIO_PROFILE"' EXIT
  run && signal_case TERM && signal_case INT && signal_case HUP && close_case && config_case missing && config_case invalid && typed_case && history_case on && history_case off && hung_interface_case recover && hung_interface_case again
else
  cargo build -p vigie-shell --locked
  # The whole inner run is bounded: a stuck Xvfb or X helper cannot hang the gates.
  # shortcut: on a timeout KILL skips the EXIT trap, the /tmp profile stays; clean it by hand.
  timeout -k 10 600 xvfb-run -a "$self" --inner || { rc=$?; [ "$rc" -ne 124 ] && [ "$rc" -ne 137 ] || echo "shell_scenario: inner run timed out (exit $rc)" >&2; exit "$rc"; }
fi
