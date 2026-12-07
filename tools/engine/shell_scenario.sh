#!/usr/bin/env bash
# vigie-shell scenario under Xvfb: start-up marker, then a window title that comes from the page.
# The page title differs from the default "Vigie" title to prove it comes from the page. It is
# read by `find_window_title.py` (libX11), without x11-utils: a missing title is a failure.
# Every wait on the shell or on the local server is bounded: a regression fails, it never hangs.
# Sourcing this file defines the helpers, sets strict mode, moves to the repo root and sets here/self (see shell_scenario_test.sh).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
here=$(pwd)/tools/engine
self=$(pwd)/tools/engine/shell_scenario.sh

# wait_ready OUT CASE [SECONDS]: waits for the ready marker in OUT, else names CASE and fails.
wait_ready() {
  local i
  for i in $(seq "$((${3:-10} * 10))"); do
    grep -qxF VIGIE_SPIKE_READY "$1" && return 0
    sleep 0.1
  done
  echo "$2: no ready marker" >&2
  return 1
}

# wait_exit PID CASE [SECONDS]: waits for the child PID to end and sets WAIT_CODE to its exit
# code. Past the deadline it names CASE, kills the process and fails.
wait_exit() {
  local i
  WAIT_CODE=0
  for i in $(seq "$((${3:-10} * 10))"); do
    if ! kill -0 "$1" 2>/dev/null; then
      wait "$1" || WAIT_CODE=$?
      return 0
    fi
    sleep 0.1
  done
  echo "$2: shell still running after ${3:-10} s, killed" >&2
  kill -KILL "$1" 2>/dev/null || true
  wait "$1" 2>/dev/null || true
  return 1
}

# stop PID CASE: asks the shell to end, then reaps it within a deadline. Its exit code does not matter.
stop() {
  kill "$1" 2>/dev/null || true
  wait_exit "$1" "$2" || true
}

# wait_server URL NAME [SECONDS]: waits until the local server NAME answers at URL.
wait_server() {
  local i
  for i in $(seq "$((${3:-5} * 10))"); do
    python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' \
      "$1" 2>/dev/null && return 0
    sleep 0.1
  done
  echo "$2: local server never answered at $1" >&2
  return 1
}

# serve_dir DIR NAME: serves DIR on a free loopback port (SRV_PID, SRV_PORT) once it answers.
serve_dir() {
  SRV_PORT=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$SRV_PORT" --bind 127.0.0.1 --directory "$1" >/dev/null 2>&1 &
  SRV_PID=$!
  wait_server "http://127.0.0.1:$SRV_PORT/" "$2" || { kill "$SRV_PID" 2>/dev/null || true; return 1; }
}

# has_layout W H: in the window titled "Vigie page locale", the bar takes 300 px on the left and the
# page view the rest (width W - 300), over the full height H. Views are no longer X windows
# (ADR-0011): the layout is read from pixels (`ui_drive.py layout`).
has_layout() {
  local i
  for i in $(seq 50); do
    python3 -I "$here/ui_drive.py" layout "$1" "$2" && return 0
    sleep 0.1
  done
  return 1
}

run() {
  local site out err shell_pid i rc=1
  site=$(mktemp -d) out=$(mktemp) err=$(mktemp)
  printf '<title>Vigie page locale</title><p>ok</p>' >"$site/index.html"
  # The page must be served before the shell starts.
  serve_dir "$site" "page scenario" || { rm -rf "$site" "$out" "$err"; return 1; }
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker "http://127.0.0.1:$SRV_PORT/" >"$out" 2>"$err" &
  shell_pid=$!
  if wait_ready "$out" "page scenario"; then
    for i in $(seq 50); do
      if python3 -I "$here/find_window_title.py" "Vigie page locale"; then rc=0; break; fi
      sleep 0.1
    done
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
        for i in $(seq 50); do grep -q "fenêtre trop étroite" "$err" && break; sleep 0.1; done
        grep -q "fenêtre trop étroite" "$err" || rc=1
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
  stop "$shell_pid" "page scenario"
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
  if wait_ready "$out" "config scenario ($mode)"; then
    kill -0 "$pid" && rc=0
    if [ "$mode" = invalid ]; then
      grep -q '^vigie-shell : ' "$err" || rc=1
      ! grep -q SECRET-TOKEN "$err" || rc=1
    else
      ! grep -q '^vigie-shell : ' "$err" || rc=1
    fi
  fi
  [ "$rc" -eq 0 ] || { echo "config scenario ($mode) failed" >&2; cat "$err" >&2; }
  stop "$pid" "config scenario ($mode)"
  rm -rf "$cfg" "$out" "$err"
  return "$rc"
}

# Typing "127.0.0.1:PORT/b" + Enter in the bar: the default scheme is https (decision 3 of #116)
# and the local server does not speak TLS, so the attempt is checked, not the page: a raw TCP
# listener receives a TLS ClientHello (first byte 0x16) for an "https" connection.
typed_case() {
  local port out hello pid lis rc=1
  out=$(mktemp) hello=$(mktemp)
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -c '
import socket, sys
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen(1); s.settimeout(20)
c, _ = s.accept(); c.settimeout(5)
open(sys.argv[2], "wb").write(c.recv(1))' "$port" "$hello" &
  lis=$!
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  if wait_ready "$out" "typed address scenario"; then
    sleep 1
    python3 -I "$here/xtest_input.py" click 150 24
    sleep 0.5
    python3 -I "$here/xtest_input.py" type "127.0.0.1:$port/b"
    python3 -I "$here/xtest_input.py" enter
    # The listener ends by itself: accept times out after 20 s, recv after 5 s.
    wait "$lis" 2>/dev/null || true
    [ "$(od -An -tx1 "$hello" | tr -d ' \n')" = 16 ] && rc=0
    [ "$rc" -eq 0 ] || echo "typed address scenario: no https ClientHello received" >&2
  fi
  kill "$lis" 2>/dev/null || true
  stop "$pid" "typed address scenario"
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
  if wait_ready "$out" "history scenario ($mode)"; then
    python3 -I "$here/find_window_title.py" Historique || true
    sleep 0.5
    stop "$pid" "history scenario ($mode)"
    if [ "$mode" = on ]; then
      [ -f "$db" ] && grep -aqF "127.0.0.1:$port" "$db" && rc=0
    else
      [ ! -e "$data/vigie" ] && rc=0
    fi
    [ "$rc" -eq 0 ] || echo "history scenario ($mode) failed" >&2
  else
    stop "$pid" "history scenario ($mode)"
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
  if wait_ready "$out" "signal $sig"; then
    if ! kill "-$sig" "$pid" 2>/dev/null; then
      echo "signal $sig: shell already dead before the signal" >&2
    elif wait_exit "$pid" "signal $sig"; then
      if [ "$WAIT_CODE" -eq 0 ]; then rc=0; else echo "signal $sig: exit code $WAIT_CODE, expected 0" >&2; fi
    fi
  else
    stop "$pid" "signal $sig"
  fi
  rm -f "$out"
  return "$rc"
}

# Close request: WM_DELETE_WINDOW (a window manager's close button) ends the shell with 0, with no window manager.
close_case() {
  local out pid i r rc=1
  out=$(mktemp)
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  if wait_ready "$out" "close scenario"; then
    local sent=1
    # The top-level may not be mapped right after the marker: retry the send.
    for i in $(seq 30); do r=0; python3 -I "$here/close_window.py" || r=$?; [ "$r" -eq 0 ] && { sent=0; break; }; [ "$r" -eq 2 ] && break; sleep 0.1; done
    if [ "$sent" -ne 0 ]; then
      echo "close scenario: no Vigie window to send WM_DELETE_WINDOW to" >&2
      kill -KILL "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    # Close request ignored: wait_exit fails and kills, we do not trust the exit code of our own kill.
    elif wait_exit "$pid" "close scenario" 5; then
      if [ "$WAIT_CODE" -eq 0 ]; then rc=0; else echo "close scenario: exit code $WAIT_CODE, expected 0" >&2; fi
    fi
  else
    stop "$pid" "close scenario"
  fi
  rm -f "$out"
  return "$rc"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  : # sourced: helpers only
elif [ "${1:-}" = --inner ]; then
  run && signal_case TERM && signal_case INT && signal_case HUP && close_case && config_case missing && config_case invalid && typed_case && history_case on && history_case off
else
  cargo build -p vigie-shell --locked
  xvfb-run -a "$self" --inner
fi
