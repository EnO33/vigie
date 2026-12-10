#!/usr/bin/env bash
# Tests of the bounded-wait helpers of shell_scenario.sh, against stubs (no display needed).
set -euo pipefail
# shellcheck source=shell_scenario.sh
source "$(dirname "$0")/shell_scenario.sh"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() { echo "shell_scenario_test: $*" >&2; exit 1; }

# A process that ignores TERM must fail the bounded wait in time, be killed, and be named.
bash -c 'trap "" TERM INT HUP; while :; do sleep 0.1; done' &
pid=$!; sleep 0.3
start=$SECONDS
if wait_exit "$pid" "stub case" 1 2>"$tmp/err"; then fail "wait_exit accepted a process that ignores signals"; fi
[ $((SECONDS - start)) -le 5 ] || fail "wait_exit took too long"
grep -q "stub case" "$tmp/err" || fail "wait_exit did not name the case"
if kill -0 "$pid" 2>/dev/null; then fail "wait_exit left the process alive"; fi

# A process that ends keeps its exit code.
bash -c 'exit 7' &
wait_exit "$!" "exit case" 5 || fail "wait_exit failed on a finished process"
[ "$WAIT_CODE" -eq 7 ] || fail "wait_exit lost the exit code: $WAIT_CODE"

# A shell that never prints the marker fails with "no ready marker", naming the case.
: >"$tmp/out"
if wait_ready "$tmp/out" "marker case" 1 2>"$tmp/err"; then fail "wait_ready accepted a missing marker"; fi
grep -q "marker case: no ready marker" "$tmp/err" || fail "wait_ready message: $(cat "$tmp/err")"
echo VIGIE_SPIKE_READY >"$tmp/out"
wait_ready "$tmp/out" "marker case" 1 || fail "wait_ready missed the marker"

# A local server that never answers fails naming the server.
port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
if wait_server "http://127.0.0.1:$port/" "stub server" 1 2>"$tmp/err"; then fail "wait_server accepted a dead server"; fi
grep -q "stub server: local server never answered" "$tmp/err" || fail "wait_server message: $(cat "$tmp/err")"
