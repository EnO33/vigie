#!/usr/bin/env bash
# Tests of the bounded-wait helpers and of the cases' stop/ready paths, against stubs (no display needed).
set -euo pipefail
# shellcheck source=shell_scenario.sh
source "$(dirname "$0")/shell_scenario.sh"

tmp=$(mktemp -d)
pid="" lis_pid=""
# A failure must not leave the TERM-ignoring stub or the listener running.
# Each PID is cleared right after its process is reaped, so the trap never signals a reused PID.
trap 'kill -KILL ${pid:-} ${lis_pid:-} ${SRV_PID:-} 2>/dev/null || true; rm -rf "$tmp"' EXIT
fail() { echo "shell_scenario_test: $*" >&2; exit 1; }
# elapsed_under SECONDS: the time since `start` is below SECONDS.
start=$SECONDS
elapsed_under() { [ $((SECONDS - start)) -lt "$1" ] || fail "took $((SECONDS - start)) s, expected under $1 s"; }

# poll never gives up before its full deadline, whatever the position in the second.
for _ in 1 2; do
  t0=${EPOCHREALTIME//[.,]/} # the decimal separator follows the locale
  poll 1 false || true
  [ $((${EPOCHREALTIME//[.,]/} - t0)) -ge 1000000 ] || fail "poll 1 returned after under 1 s"
  sleep 0.37
done

# A process that ignores TERM must fail the bounded wait in time, be killed, and be named.
bash -c 'trap "" TERM INT HUP; while :; do sleep 0.1; done' &
pid=$!; sleep 0.3
start=$SECONDS
dead=$pid
rc=0; wait_exit "$pid" "stub case" 1 2>"$tmp/err" || rc=$?; pid=""
[ "$rc" -ne 0 ] || fail "wait_exit accepted a process that ignores signals"
elapsed_under 5
grep -q "stub case" "$tmp/err" || fail "wait_exit did not name the case"
if kill -0 "$dead" 2>/dev/null; then fail "wait_exit left the process alive"; fi

# stop sends TERM: a process that ignores it fails, is named and killed...
bash -c 'trap "" TERM INT HUP; while :; do sleep 0.1; done' &
pid=$!; sleep 0.3
start=$SECONDS
dead=$pid
rc=0; stop_case "$pid" "stop case" 1 2>"$tmp/err" || rc=$?; pid=""
[ "$rc" -ne 0 ] || fail "stop accepted a process that ignores TERM"
elapsed_under 5
grep -q "stop case" "$tmp/err" || fail "stop did not name the case"
if kill -0 "$dead" 2>/dev/null; then fail "stop left the process alive"; fi
# ...and a process that obeys it succeeds, whatever its exit code.
sleep 30 &
pid=$!; sleep 0.3
rc=0; stop_case "$pid" "stop case" 5 || rc=$?; pid=""
[ "$rc" -eq 0 ] || fail "stop failed on a process that obeys TERM"

# A process that ends keeps its exit code.
bash -c 'exit 7' &
wait_exit "$!" "exit case" 5 || fail "wait_exit failed on a finished process"
[ "$WAIT_CODE" -eq 7 ] || fail "wait_exit lost the exit code: $WAIT_CODE"

# A live shell that never prints the marker fails with "no ready marker", naming the case.
: >"$tmp/out"
sleep 30 &
pid=$!
start=$SECONDS
if wait_ready "$pid" "$tmp/out" "marker case" 1 2>"$tmp/err"; then fail "wait_ready accepted a missing marker"; fi
elapsed_under 4
grep -q "marker case: no ready marker" "$tmp/err" || fail "wait_ready message: $(cat "$tmp/err")"
echo VIGIE_SPIKE_READY >"$tmp/out"
wait_ready "$pid" "$tmp/out" "marker case" 1 || fail "wait_ready missed the marker"
kill -KILL "$pid"; wait "$pid" 2>/dev/null || true; pid=""

# A shell that exits before the marker fails fast with its exit code.
: >"$tmp/out"
bash -c 'exit 3' &
pid=$!
start=$SECONDS
if wait_ready "$pid" "$tmp/out" "early case" 10 2>"$tmp/err"; then fail "wait_ready accepted an early exit"; fi
elapsed_under 2
grep -q "early case: exited before ready marker (code 3)" "$tmp/err" || fail "early exit message: $(cat "$tmp/err")"
pid=""

# A server that accepts connections but never answers fails within the deadline.
port=$(free_port)
python3 -I -c '
import socket, sys, time
s = socket.socket(); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen(5); time.sleep(60)' "$port" &
lis_pid=$!
sleep 0.3
start=$SECONDS
if wait_server "http://127.0.0.1:$port/" "silent server" 2 2>"$tmp/err"; then fail "wait_server accepted a silent server"; fi
elapsed_under 4
grep -q "silent server: local server never answered" "$tmp/err" || fail "wait_server message: $(cat "$tmp/err")"
kill -KILL "$lis_pid"; wait "$lis_pid" 2>/dev/null || true; lis_pid=""

# A dead port fails naming the server.
port=$(free_port)
if wait_server "http://127.0.0.1:$port/" "stub server" 1 2>"$tmp/err"; then fail "wait_server accepted a dead server"; fi
grep -q "stub server: local server never answered" "$tmp/err" || fail "wait_server message: $(cat "$tmp/err")"

# serve_dir serves the directory, and wait_server succeeds on it.
mkdir "$tmp/site"; echo hello >"$tmp/site/index.html"
serve_dir "$tmp/site" "site server" || fail "serve_dir failed"
[ "$(python3 -I -c 'import sys, urllib.request; print(urllib.request.urlopen(sys.argv[1], timeout=2).read().decode().strip())' "http://127.0.0.1:$SRV_PORT/")" = hello ] || fail "serve_dir does not serve the directory"
wait_server "http://127.0.0.1:$SRV_PORT/" "site server" 2 || fail "wait_server missed a live server"
kill "$SRV_PID"; wait "$SRV_PID" 2>/dev/null || true; SRV_PID=""

# A cases' shell that ignores TERM fails the case; one that exits before the marker fails fast.
mkdir -p "$tmp/target/debug"
printf '#!/usr/bin/env bash\ntrap "" TERM INT HUP\necho VIGIE_SPIKE_READY\nwhile :; do sleep 0.1; done\n' >"$tmp/target/debug/vigie-shell"
chmod +x "$tmp/target/debug/vigie-shell"
export CARGO_TARGET_DIR=$tmp/target STOP_SECONDS=1
if config_case missing 2>"$tmp/err"; then fail "config_case passed a shell that ignores TERM"; fi
grep -q "config scenario (missing)" "$tmp/err" || fail "config_case did not name the case"
printf '#!/usr/bin/env bash\nexit 4\n' >"$tmp/target/debug/vigie-shell"
start=$SECONDS
if config_case missing 2>"$tmp/err"; then fail "config_case passed a shell that crashes at start"; fi
elapsed_under 2
grep -q "exited before ready marker (code 4)" "$tmp/err" || fail "config_case message: $(cat "$tmp/err")"

# The interface-shown notification, whenever it arrives, is not a config line: "missing" still passes.
printf '#!/usr/bin/env bash\necho "vigie-shell : interface shown" >&2\necho VIGIE_SPIKE_READY\nwhile :; do sleep 0.1; done\n' >"$tmp/target/debug/vigie-shell"
config_case missing 2>"$tmp/err" || fail "config_case counted the interface shown line: $(cat "$tmp/err")"
printf '#!/usr/bin/env bash\nexit 4\n' >"$tmp/target/debug/vigie-shell"

# The other cases fail fast and clean on a shell that exits before the marker (stub still exits 4), with no display.
# Each case must name itself and the code, finish in time, and leave no listener, local server or temp file.
unset DISPLAY
export TMPDIR=$tmp/tmpdir; mkdir "$TMPDIR"
no_leftovers() {
  [ -z "$(ls -A "$TMPDIR")" ] || fail "$1 left temp files: $(ls "$TMPDIR")"
  [ -z "${SRV_PID:-}" ] || poll 3 gone "$SRV_PID" || fail "$1 left its local server running"
  SRV_PID=""
  # The listener (its hello file) and the local server (its --directory) both live under $TMPDIR.
  if pgrep -f -- "$TMPDIR" >/dev/null; then fail "$1 left a listener or server running"; fi
  return 0
}
# "function and arguments|case name|seconds allowed when the shell ignores TERM" (history waits ~11 s for its window title).
cases=("typed_case|typed address scenario|15" "history_case on|history scenario (on)|20" "history_case off|history scenario (off)|20")
for entry in "${cases[@]}"; do
  IFS='|' read -r c n _ <<<"$entry"
  SRV_PID=""
  start=$SECONDS
  if $c 2>"$tmp/err"; then fail "$c passed a shell that crashes at start"; fi
  elapsed_under 2
  grep -qF "$n: exited before ready marker (code 4)" "$tmp/err" || fail "$c message: $(cat "$tmp/err")"
  no_leftovers "$c"
done
# run: no display, so it fails fast and starts no shell.
printf '#!/usr/bin/env bash\ntouch "%s/started"\nexit 4\n' "$tmp" >"$tmp/target/debug/vigie-shell"
start=$SECONDS; SRV_PID=""
if run 2>"$tmp/err"; then fail "run passed with no display"; fi
elapsed_under 2
[ ! -e "$tmp/started" ] || fail "run started the shell without a display"
no_leftovers "run"

# A TERM-ignoring shell that printed the marker fails the cases, naming them.
printf '#!/usr/bin/env bash\ntrap "" TERM INT HUP\necho VIGIE_SPIKE_READY\nwhile :; do sleep 0.1; done\n' >"$tmp/target/debug/vigie-shell"
for entry in "${cases[@]:0:2}"; do
  IFS='|' read -r c n limit <<<"$entry"
  SRV_PID=""
  start=$SECONDS
  if $c 2>"$tmp/err"; then fail "$c passed a shell that ignores TERM"; fi
  elapsed_under "$limit"
  grep -qF "$n" "$tmp/err" || fail "$c did not name its case: $(cat "$tmp/err")"
  no_leftovers "$c"
done
# close_case: no display is a setup failure (close_window.py exit 2); the shell is still stopped.
start=$SECONDS
if close_case 2>"$tmp/err"; then fail "close_case passed with no display"; fi
elapsed_under 10
grep -q "close scenario: setup failure (close_window.py exit 2" "$tmp/err" || fail "close_case message: $(cat "$tmp/err")"
grep -q "close scenario: shell still running" "$tmp/err" || fail "close_case did not stop the stub: $(cat "$tmp/err")"
no_leftovers "close_case"
unset TMPDIR

# highest_pid picks the interface process (highest pid); dead sees gone processes, not live or stopped ones (zombie branch not covered here).
[ "$(printf '90\n1200\n300\n' | highest_pid)" = 1200 ] || fail "highest_pid is not numeric"
[ -z "$(highest_pid </dev/null)" ] || fail "highest_pid of nothing"
sleep 30 &
pid=$!
dead "$pid" && fail "dead: live process"
kill -STOP "$pid"; dead "$pid" && fail "dead: stopped process"
kill -KILL "$pid"; poll 2 dead "$pid" || true
kill -CONT "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
dead "$pid" || fail "dead: reaped process"
pid=""
# The case is wired after the others in the --inner chain.
grep -q 'history_case off && hung_interface_case recover && hung_interface_case again$' "$self" || fail "hung_interface_case not wired"

# scenario_profile gives every case an empty XDG profile and no session bus: nothing reaches the caller's HOME.
home=$(mktemp -d)
(
  export HOME="$home" XDG_DATA_HOME="$home/.local/share" XDG_CONFIG_HOME="$home/.config" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
  scenario_profile
  for v in XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME XDG_STATE_HOME; do
    case "${!v}" in "$home"/*|"") fail "$v not isolated: ${!v:-unset}" ;; esac
  done
  [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] || fail "session bus still set"
  case "${XDG_RUNTIME_DIR:-}" in "$SCENARIO_PROFILE"/*) ;; *) fail "XDG_RUNTIME_DIR not under the profile: ${XDG_RUNTIME_DIR:-unset}" ;; esac
  mkdir -p "$XDG_DATA_HOME/vigie"
  rm -rf "$SCENARIO_PROFILE"
) || exit 1
[ -z "$(ls -A "$home")" ] || fail "caller HOME was written to"
# Wiring: the --inner branch isolates before its first case.
sed -n '/^elif \[ "\${1:-}" = --inner \]/,/^else/p' "$self" | sed -n '2p' | grep -q '^  scenario_profile$' || fail "--inner must call scenario_profile before any case"
rm -rf "$home"
echo "shell_scenario_test: ok"
