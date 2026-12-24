#!/usr/bin/env bash
# Test of the verdict helpers of appearance-restart.sh (not of the scenario, which needs a display and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n appearance-restart.sh || fail "bash -n"
source ./appearance-restart.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
verdict() { FAILED=0; row x "$@" d | sed 's/.*verdict=//'; }
printf 'picked dark sidebar=dark\n' >"$t/seen"; printf 'picked dark sidebar=light\n' >"$t/unseen"; : >"$t/none"
[ "$(picked_seen "$t/seen" dark)" = 1 ] || fail "picked_seen: sidebar=dark is seen"
[ "$(picked_seen "$t/unseen" dark)" = 0 ] || fail "picked_seen: sidebar=light is not seen"
[ "$(picked_seen "$t/none" dark)" = 0 ] || fail "picked_seen: no line is not seen"
[ "$(picked_seen "$t/missing" dark)" = 0 ] || fail "picked_seen: missing file is not seen"
# restart_checks <picked 0|1> <shown after restart> <stored theme> -> "<ok> <reached>"
[ "$(verdict $(restart_checks 1 dark dark))" = PASS ] || fail "kept choice must PASS"
[ "$(verdict $(restart_checks 1 light dark))" = FAIL ] || fail "choice lost on screen must FAIL"
[ "$(verdict $(restart_checks 1 dark light))" = FAIL ] || fail "choice not stored must FAIL"
[ "$(verdict $(restart_checks 1 light light))" = FAIL ] || fail "choice lost everywhere must FAIL"
[ "$(verdict $(restart_checks 0 dark dark))" = NOT-VERIFIED ] || fail "unobserved pick must be NOT-VERIFIED"
[ "$(verdict $(restart_checks 0 light dark))" = FAIL ] || fail "unobserved pick with the choice lost must FAIL"
[ "$(verdict $(restart_checks 0 light light))" = NOT-VERIFIED ] || fail "unobserved pick with nothing saved is a driver problem: NOT-VERIFIED"
[ "$(verdict $(restart_checks 1 '' dark))" = FAIL ] || fail "nothing readable after restart must FAIL"
printf '[x]\ntheme = "dark"\n' >"$t/a"; mkdir -p "$t/h/vigie"; cp "$t/a" "$t/h/vigie/appearance.toml"
[ "$(stored_theme "$t/h")" = dark ] || fail "stored_theme reads the value"
[ -z "$(stored_theme "$t/none")" ] || fail "stored_theme: absent file is empty"
# unreadable_checks <shown> <driven 0|1>
[ "$(verdict $(unreadable_checks light 1))" = PASS ] || fail "defaults shown must PASS"
[ "$(verdict $(unreadable_checks dark 1))" = FAIL ] || fail "a stale dark must FAIL"
[ "$(verdict $(unreadable_checks light 0))" = NOT-VERIFIED ] || fail "section not opened must be NOT-VERIFIED"
# Environment (#1081): own session bus without activatable services, requirements checked before exec, start failures exit 2.
grep -q 'exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session --config-file="\$NOSVC_CONF" -- ' appearance-restart.sh || fail "must run under a session bus without activatable services"
grep -q 'rm -rf "\$T" "\${NOSVC_CONF:-}"' appearance-restart.sh || fail "cleanup must remove NOSVC_CONF"
grep -q 'start restart-1 || exit 2' appearance-restart.sh && grep -q 'start restart-2 || exit 2' appearance-restart.sh && grep -q 'start unreadable || exit 2' appearance-restart.sh || fail "a failed start must exit 2"
grep -q '^colour()' scheme-e2e.sh appearance-restart.sh && fail "colour() lives in poll.sh"
grep -q '^colour()' poll.sh || fail "colour() missing from poll.sh"
mkdir -p "$t/bin"; for c in bash dirname mktemp rm; do ln -s "$(command -v $c)" "$t/bin/$c"; done
printf '#!/bin/sh\n' >"$t/fakebin"; chmod +x "$t/fakebin" # executable BIN: only the tool check can fail
out=$(PATH="$t/bin" BIN="$t/fakebin" ./appearance-restart.sh "$t/out" 2>&1); rc=$?
[ "$rc" = 2 ] || fail "missing tool must exit 2 (got $rc)"
echo "$out" | grep -q 'xvfb-run missing' || fail "missing tool message: $out"
echo ok
