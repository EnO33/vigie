#!/usr/bin/env bash
# Test of the helpers of appearance-shots.sh (not of the scenario, which needs a display and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n appearance-shots.sh || fail "bash -n"
source ./appearance-shots.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
[ "$(shot_name dark accent 3)" = dark-accent-3.png ] || fail "shot_name"
printf 'opener_tabs=7\nshot a ring=yes reached=yes\nshot b ring=no reached=yes\nshot c ring=yes reached=yes\nshot d ring=unknown reached=no\ntheme_observed=dark\nreopened=yes\n' >"$t/walk"
[ "$(shot_count "$t/walk" ring yes)" = 2 ] && [ "$(shot_count "$t/walk" ring no)" = 1 ] && [ "$(shot_count "$t/walk" ring unknown)" = 1 ] || fail "shot_count ring"
[ "$(shot_count "$t/walk" reached yes)" = 3 ] && [ "$(shot_count "$t/walk" reached no)" = 1 ] || fail "shot_count reached"
[ "$(shot_count "$t/none" ring yes)" = 0 ] || fail "shot_count: missing file is 0"
[ "$(value "$t/walk" theme_observed)" = dark ] && [ "$(value "$t/walk" opener_tabs)" = 7 ] || fail "value"
[ -z "$(value "$t/walk" closed_focus_on_opener)" ] || fail "value: absent key is empty"
# Verdict attribution: each row blames its own cause (stories #999 points 1-3).
FAILED=0
verdict() { echo "$1" | grep -a "^$2 " | sed 's/.*verdict=//'; }
shots() { local i; echo "expected_shots=$1"; for ((i = 0; i < $1; i++)); do echo "shot f$i ring=yes reached=yes"; done; }
{ shots 16; echo "opener_tabs=7"; echo "theme_observed=light"; echo "close_reached=no"; } >"$t/w1"
out=$(walk_rows light 0 "$t/w1")
[ "$(verdict "$out" light-reach)" = PASS ] || fail "reach row blamed for a Close failure: $out"
[ "$(verdict "$out" light-close)" = FAIL ] || fail "close not reached must be FAIL: $out"
{ shots 16; echo "theme_observed=light"; } >"$t/w2" # the walk died before the Close search printed anything
[ "$(verdict "$(walk_rows light 0 "$t/w2")" light-close)" = NOT-VERIFIED ] || fail "walk dead before Close must be NOT-VERIFIED"
{ shots 16; echo "theme_observed=light"; echo "close_reached=yes"; echo "closed_focus_on_opener=yes"; echo "reopened=yes"; } >"$t/w3"
[ "$(verdict "$(walk_rows light 1 "$t/w3")" light-close)" = PASS ] || fail "close PASS"
{ shots 16 | grep -v expected_shots; echo "close_reached=yes"; } >"$t/w4" # a walk that never printed its count proves nothing
[ "$(verdict "$(walk_rows light 1 "$t/w4")" light-reach)" != PASS ] || fail "no expected_shots must not PASS"
out=$(keys_row 0 "" "$t"); [ "$(verdict "$out" keys)" = NOT-VERIFIED ] || fail "keys not driven must be NOT-VERIFIED: $out"
out=$(keys_row 0 "configured=no field_text=no" "$t"); [ "$(verdict "$out" keys)" = NOT-VERIFIED ] || fail "keys not driven, view printed: $out"
out=$(keys_row 1 "configured=yes field_text=no" "$t"); [ "$(verdict "$out" keys)" = PASS ] || fail "keys PASS: $out"
out=$(keys_row 1 "configured=no field_text=no" "$t"); [ "$(verdict "$out" keys)" = FAIL ] || fail "keys wrong view must be FAIL: $out"
echo ok
