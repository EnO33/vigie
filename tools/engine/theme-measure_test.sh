#!/usr/bin/env bash
# Test of the pure helpers of theme-measure.sh (not of the scenarios, which need Xvfb and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n theme-measure.sh || fail "bash -n"
source ./theme-measure.sh
source ./measure-calc.sh # descendants
[ "$(percentile 50 5 1 3 2 4)" = 3 ] || fail "median of 5"
[ "$(percentile 50 4 1 2 3)" = 2 ] || fail "median of an even set is the lower rank (nearest rank)"
[ -z "$(percentile 95)" ] || fail "percentile of no value prints nothing"
v=$(percentile 95 $(seq 1 20)); [ "$v" = 19 ] || fail "p95 of 20 values is rank 19: $v"
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
printf 'switch 1 to=dark chrome_ms=10.5 margin_ms=20.0\nswitch 2 to=light chrome_ms=30.0 margin_ms=none\nswitch 3 to=dark chrome_ms=12.0 margin_ms=15.0\n' >"$t/o"
[ "$(switch_values "$t/o")" = "20.0 none 15.0" ] || fail "switch_values takes the slower of the two paints, none when one is missing: $(switch_values "$t/o")"
[ "$(switch_verdict 150 20 20)" = PASS ] && [ "$(switch_verdict 250 20 20)" = FAIL ] || fail "switch_verdict threshold"
[ "$(switch_verdict 100 19 20)" = NOT-VERIFIED ] || fail "a missed paint is NOT-VERIFIED"
[ "$(restart_verdict "a b" "a b")" = PASS ] && [ "$(restart_verdict "a b" "a c")" = FAIL ] && [ "$(restart_verdict "" "")" = NOT-VERIFIED ] || fail "restart_verdict"
{ for n in 1 2 3 4 5; do echo "shot a-accent-$n.png ring=yes reached=yes"; done; for n in 1 2; do echo "shot a-backdrop-$n.png ring=yes reached=yes"; done; echo 'shot a-card-1.png ring=yes reached=yes'; echo card_toggled=yes; } >"$t/w"
[ "$(walk_verdict "$t/w" PASS)" = PASS ] || fail "walk_verdict PASS"
[ "$(walk_verdict "$t/w" FAIL)" = FAIL ] || fail "walk_verdict keeps a base FAIL"
sed -i 's/^card_toggled=yes/card_toggled=no/' "$t/w"
[ "$(walk_verdict "$t/w" PASS)" = NOT-VERIFIED ] || fail "a card never seen toggled is NOT-VERIFIED"
printf 'shot a-backdrop-2.png ring=no reached=no\ncard_toggled=yes\n' >"$t/w2"
[ "$(walk_verdict "$t/w2" PASS)" = NOT-VERIFIED ] || fail "an unreached control is NOT-VERIFIED"
printf 'card_toggled=yes\n' >"$t/w3"
[ "$(walk_verdict "$t/w3" PASS)" = NOT-VERIFIED ] || fail "a walk with no shot line is NOT-VERIFIED"
[ "$(count_seen "")" = 0 ] && [ "$(count_seen "none")" = 0 ] && [ "$(count_seen "1 none 2")" = 2 ] || fail "count_seen: seen=0 with no value"
# errexit is ignored inside an `&&` list: run the all-none case on its own to see the exit code
( set -euo pipefail; x=$(seen_list "none none"); [ -z "$x" ] ); rc=$?
[ "$rc" = 0 ] && [ "$(seen_list "1 none 2" | wc -l)" = 2 ] || fail "seen_list: all-none list must be empty and not fail"
mkdir -p "$t/proc/4242"
echo '4242 (my proc x) S 1 4242 4242 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 987654 1000 100 18446744073709551615' >"$t/proc/4242/stat"
[ "$(PROC_ROOT="$t/proc" procs 4242)" = "4242 987654" ] || fail "procs with a space in comm: $(PROC_ROOT="$t/proc" procs 4242)"
echo ok
