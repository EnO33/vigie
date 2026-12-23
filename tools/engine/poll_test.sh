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
# row: a violated check is FAIL whatever `reached` says; an unreached check is NOT-VERIFIED; reached=2 is NO-EVENT (a measured absence, exit 0);
# any other verdict but PASS sets FAILED.
FAILED=0
[ "$(row X 1 1 d)" = "X d verdict=PASS" ] || fail "row PASS"
row X 1 1 d >/dev/null
[ "$FAILED" = 0 ] || fail "a PASS row must not set FAILED"
[ "$(row X 1 0 d)" = "X d verdict=NOT-VERIFIED" ] || fail "row NOT-VERIFIED: an unreached row is never PASS"
[ "$(row X 0 1 d)" = "X d verdict=FAIL" ] && [ "$(row X 0 0 d)" = "X d verdict=FAIL" ] || fail "row FAIL whatever reached says"
row X 1 0 d >/dev/null
[ "$FAILED" = 1 ] || fail "a row that is not PASS sets FAILED"
FAILED=0
[[ $(row X 1 2 d) == "X d verdict=NO-EVENT"* ]] || fail "row NO-EVENT: reached=2 with the check holding"
row X 1 2 d >/dev/null
[ "$FAILED" = 0 ] || fail "a NO-EVENT row must not set FAILED"
[[ $(row X 0 2 d) == "X d verdict=FAIL" ]] || fail "row FAIL: a violated check is never NO-EVENT"
row X 0 2 d >/dev/null
[ "$FAILED" = 1 ] || fail "a FAIL row sets FAILED even with reached=2"

# ended_line / wait_ended: the last end-of-send line of the shell stderr.
printf 'x\nvigie-shell : ai send 1 (Ollama) ended: Done\nvigie-shell : ai send 2 (OpenAi) ended: Stopped\n' >"$t/err"
[ "$(ended_line "$t/err")" = "vigie-shell : ai send 2 (OpenAi) ended: Stopped" ] || fail "ended_line is the last one"
[ -z "$(ended_line "$t/none")" ] || fail "ended_line: no file"
wait_ended "$t/err" 1 || fail "wait_ended sees the line"
wait_ended "$t/none" 1 && fail "wait_ended must fail when no send ended"
# category_is: only the named category counts; another one or no end line never matches.
category_is "$(ended_line "$t/err")" Stopped || fail "category_is Stopped"
category_is "$(ended_line "$t/err")" Done && fail "category_is: Stopped is not Done"
category_is "" Done && fail "category_is: no end line never matches"
# store_appearance writes the four keys; nosvc_conf takes an optional listen address and service dir.
store_appearance sage blue tint false "$t/cfg"
[ "$(cat "$t/cfg/vigie/appearance.toml")" = 'theme = "sage"
accent = "blue"
backdrop = "tint"
card = false' ] || fail "store_appearance"
c=$(nosvc_conf unix:path=/x/bus /x/s); grep -q '<listen>unix:path=/x/bus</listen>.*<servicedir>/x/s</servicedir>' "$c" || fail "nosvc_conf args"; rm -f "$c"
c=$(nosvc_conf); grep -q '<listen>unix:tmpdir=/tmp</listen>' "$c" && ! grep -q servicedir "$c" || fail "nosvc_conf default"; rm -f "$c"
echo "poll_test: ok"
