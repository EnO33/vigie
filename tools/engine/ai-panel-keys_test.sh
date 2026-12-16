#!/usr/bin/env bash
# Test of the helpers of ai-panel-keys.sh (not of the scenarios, which need a display and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n ai-panel-keys.sh || fail "bash -n"
source ./ai-panel-keys.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
printf 'vigie-shell : ai command received: send\nvigie-shell : ai command received: send\nvigie-shell : ai command received: select Ollama\nother ai command received: send\n' >"$t/err"
[ "$(lines "$t/err" send)" = 2 ] || fail "lines counts exact tokens of the shell lines only"
[ "$(lines "$t/err" open)" = 0 ] && [ "$(lines "$t/none" open)" = 0 ] || fail "lines is 0 without a match or a file"
[ -z "$(replaced_pid "$(printf '9\n10\n11\n')" 10)" ] || fail "replaced_pid: 9 10 11 then 10 has no fresh pid"
[ "$(replaced_pid "$(printf '9\n10\n')" "$(printf '10\n12\n')")" = 12 ] || fail "replaced_pid: fresh highest pid"
[ "$(replaced_pid "$(printf '10\n12\n')" "$(printf '12\n13\n20\n')")" = 20 ] || fail "replaced_pid names the highest pid only"
[ "$(replaced_pid 10 15)" = 15 ] || fail "replaced_pid: known limit, a new highest pid counts whatever its process"
[ -z "$(replaced_pid "" "")" ] || fail "replaced_pid: empty lists"
echo ok
