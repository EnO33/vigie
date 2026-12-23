#!/usr/bin/env bash
# Test of the verdict and exit-code logic of scheme-e2e.sh (not of the scenarios, which need Xvfb, a bus and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n scheme-e2e.sh || fail "bash -n"
source ./scheme-e2e.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
[ "$(pixel_verdict '#1b1c1f' '#1b1c1f')" = PASS ] || fail "pixel match"
[ "$(pixel_verdict '#1b1c1f' '#f6f5f4')" = FAIL ] || fail "pixel mismatch"
[ "$(pixel_verdict '#1b1c1f' none)" = NOT-VERIFIED ] && [ "$(pixel_verdict '#1b1c1f' '')" = NOT-VERIFIED ] || fail "unreadable pixel"
[ "$(alive_verdict PASS 1)" = PASS ] && [ "$(alive_verdict PASS 0)" = FAIL ] && [ "$(alive_verdict NOT-VERIFIED 0)" = FAIL ] || fail "alive_verdict"
[ "$(alive_verdict FAIL 1)" = FAIL ] || fail "alive_verdict keeps a failed pixel"
printf 'connect(3, {sa_family=AF_UNIX, sun_path="/run/x"}, 110) = 0\nconnect(4, {sa_family=AF_INET, sin_port=htons(80), sin_addr=inet_addr("1.2.3.4")}, 16) = -1\n[pid 9] connect(5, {sa_family=AF_INET6, sin6_port=htons(443)}, 28) = 0\n' >"$t/s"
[ "$(inet_connect_count "$t/s")" = 2 ] || fail "inet_connect_count counts AF_INET and AF_INET6, not AF_UNIX"
[ "$(inet_connect_count "$t/none")" = 0 ] || fail "inet_connect_count: missing file is 0"
[ "$(change_verdict PASS PASS)" = PASS ] && [ "$(change_verdict PASS FAIL)" = FAIL ] || fail "change_verdict after a seen Dark"
[ "$(change_verdict FAIL PASS)" = NOT-VERIFIED ] && [ "$(change_verdict NOT-VERIFIED PASS)" = NOT-VERIFIED ] || fail "change_verdict: Light without a prior Dark is not PASS"
[ "$(net_verdict 0 1)" = PASS ] && [ "$(net_verdict 2 1)" = FAIL ] || fail "net_verdict"
[ "$(net_verdict 0 0)" = NOT-VERIFIED ] && [ "$(net_verdict 2 0)" = NOT-VERIFIED ] || fail "net_verdict: no positive control proves nothing"
[ "$(exit_code PASS PASS)" = 0 ] && [ "$(exit_code PASS FAIL)" = 1 ] && [ "$(exit_code PASS NOT-VERIFIED)" = 1 ] || fail "exit_code"
VERDICTS=(); out=$(report x PASS "d"); [ "$out" = "x d verdict=PASS" ] || fail "report line: $out"
# environment missing: exit 2 before anything starts
out=$(BIN=/nonexistent PATH=/usr/bin:/bin ./scheme-e2e.sh 2>&1); rc=$?
[ "$rc" = 2 ] && case $out in *"environment missing"*) ;; *) false ;; esac || fail "missing environment: rc=$rc $out"
echo ok
