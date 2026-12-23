#!/usr/bin/env bash
# Tests of baseline.sh: argument checks, then the 1 s threshold with fake binaries (needs xvfb-run, about 25 s).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n baseline.sh && bash -n baseline_test.sh || fail "bash -n"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT

mk() { printf '#!/usr/bin/env bash\n%s\n' "$2" >"$T/$1"; chmod +x "$T/$1"; }
mk fast 'echo VIGIE_SPIKE_READY; exec sleep 60'
mk slow 'sleep 1.1; echo VIGIE_SPIKE_READY; exec sleep 60'
: >"$T/plain"

code() { ./baseline.sh "$@" >"$T/out" 2>"$T/err"; echo $?; }
[ "$(code)" = 2 ] || fail "0 args"
[ "$(code a b c)" = 2 ] || fail "3 args"
[ "$(code "$T/plain" "$T/fast")" = 2 ] || fail "non-executable prototype"
[ "$(code "$T/fast" "$T/plain")" = 2 ] || fail "non-executable shell"
grep -q 'not executable' "$T/err" || fail "no explanation: $(cat "$T/err")"

[ "$(code "$T/fast" "$T/fast")" = 0 ] || fail "fast/fast: $(cat "$T/err")"
grep -q '^prototype startup_median_ms=' "$T/out" || fail "no prototype median: $(cat "$T/out")"
[ "$(code "$T/slow" "$T/fast")" = 1 ] || fail "slow prototype must exit 1: $(cat "$T/err")"
grep -q '^prototype: startup median' "$T/err" || fail "no gap line: $(cat "$T/err")"

# Xvfb never starts (xvfb-run stub runs nothing): exit 2 naming Xvfb and its exit code.
mkdir "$T/bin"; printf '#!/usr/bin/env bash\nexit 3\n' >"$T/bin/xvfb-run"; chmod +x "$T/bin/xvfb-run"
PATH="$T/bin:$PATH" TMPDIR="$T" ./baseline.sh "$T/fast" "$T/fast" >"$T/out" 2>"$T/err"; [ $? = 2 ] || fail "xvfb failure must exit 2"
grep -q 'Xvfb never started (xvfb-run exit 3)' "$T/err" || fail "xvfb message: $(cat "$T/err")"
echo "baseline_test.sh: ok"
