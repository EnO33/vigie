#!/usr/bin/env bash
# Tests of the helpers of poll.sh (no display needed).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n poll.sh || fail "bash -n"
source ./poll.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT

# poll: success at once, and failure only after the full deadline.
poll 1 true || fail "poll: a succeeding command"
t0=$(now_ms); poll 1 false && fail "poll: a failing command must fail"
[ $(($(now_ms) - t0)) -ge 1000 ] || fail "poll gave up before its deadline"

# now_ms: milliseconds, never decreasing.
a=$(now_ms); sleep 0.05; b=$(now_ms)
[[ $a =~ ^[0-9]{13,}$ ]] && [ "$b" -ge $((a + 40)) ] || fail "now_ms ($a, $b)"

# gone: live then reaped.
sleep 30 & pid=$!
gone "$pid" && fail "gone: live process"
kill -KILL "$pid"; wait "$pid" 2>/dev/null
gone "$pid" || fail "gone: reaped process"

# exit_ms: measures a process that ends, fails with the elapsed time past the limit.
sleep 0.3 & pid=$!
ms=$(exit_ms "$pid" 3000) || fail "exit_ms must succeed for a process ending in 0.3 s"
[ "$ms" -ge 200 ] && [ "$ms" -lt 3000 ] || fail "exit_ms measures ($ms)"
sleep 30 & pid=$!
ms=$(exit_ms "$pid" 300) && fail "exit_ms must fail past the limit"
[ "$ms" -ge 300 ] || fail "exit_ms reports the elapsed time ($ms)"
kill -KILL "$pid"; wait "$pid" 2>/dev/null

# is_ready: only the exact marker line of that label.
T=$t
echo VIGIE_SPIKE_READY >"$t/a.out"; echo "not VIGIE_SPIKE_READY" >"$t/b.out"
is_ready a || fail "is_ready: marker present"
is_ready b && fail "is_ready: marker inside a line"
is_ready none && fail "is_ready: no file"

# log_hits: matching lines, fixed pattern, 0 without a file or a match.
printf 'x fake.hit\nfake.hit\nfakeXhit\n' >"$t/log"
[ "$(log_hits 'fake.hit' "$t/log")" = 2 ] || fail "log_hits counts lines, pattern is literal"
[ "$(log_hits nothing "$t/log")" = 0 ] && [ "$(log_hits x "$t/none")" = 0 ] || fail "log_hits is 0 without a match or a file"
echo "poll_test: ok"
