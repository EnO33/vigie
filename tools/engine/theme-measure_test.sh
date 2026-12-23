#!/usr/bin/env bash
# Test of the pure helpers of theme-measure.sh (not of the scenarios, which need Xvfb and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n theme-measure.sh || fail "bash -n"
source ./theme-measure.sh
[ "$(percentile 50 5 1 3 2 4)" = 3 ] || fail "median of 5"
[ "$(percentile 50 4 1 2 3)" = 2 ] || fail "median of an even set is the lower rank (nearest rank)"
v=$(seq 1 20 | xargs bash -c 'source ./theme-measure.sh; percentile 95 "$@"' _); [ "$v" = 19 ] || fail "p95 of 20 values is rank 19: $v"
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
printf 'switch 1 to=dark chrome_ms=10.5 margin_ms=20.0\nswitch 2 to=light chrome_ms=30.0 margin_ms=none\nswitch 3 to=dark chrome_ms=12.0 margin_ms=15.0\n' >"$t/o"
[ "$(switch_values "$t/o")" = "20.0 none 15.0" ] || fail "switch_values takes the slower of the two paints, none when one is missing: $(switch_values "$t/o")"
[ "$(switch_verdict 150 20 20)" = PASS ] && [ "$(switch_verdict 250 20 20)" = FAIL ] || fail "switch_verdict threshold"
[ "$(switch_verdict 100 19 20)" = NOT-VERIFIED ] || fail "a missed paint is NOT-VERIFIED"
[ "$(restart_verdict "a b" "a b")" = PASS ] && [ "$(restart_verdict "a b" "a c")" = FAIL ] && [ "$(restart_verdict "" "")" = NOT-VERIFIED ] || fail "restart_verdict"
echo ok
