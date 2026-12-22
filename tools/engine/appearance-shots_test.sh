#!/usr/bin/env bash
# Test of the helpers of appearance-shots.sh (not of the scenario, which needs a display and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n appearance-shots.sh || fail "bash -n"
source ./appearance-shots.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
[ "$(shot_name dark accent 3)" = dark-accent-3.png ] || fail "shot_name"
[ "$(expected_shots light)" = 16 ] && [ "$(expected_shots sage)" = 13 ] || fail "expected_shots: theme group down 5 then up to the theme"
expected_shots bogus 2>/dev/null && fail "expected_shots accepts an unknown theme"
printf 'opener_tabs=7\nshot a ring=yes reached=yes\nshot b ring=no reached=yes\nshot c ring=yes reached=yes\nshot d ring=unknown reached=no\ntheme_observed=dark\nreopened=yes\n' >"$t/walk"
[ "$(shot_count "$t/walk" ring yes)" = 2 ] && [ "$(shot_count "$t/walk" ring no)" = 1 ] && [ "$(shot_count "$t/walk" ring unknown)" = 1 ] || fail "shot_count ring"
[ "$(shot_count "$t/walk" reached yes)" = 3 ] && [ "$(shot_count "$t/walk" reached no)" = 1 ] || fail "shot_count reached"
[ "$(shot_count "$t/none" ring yes)" = 0 ] || fail "shot_count: missing file is 0"
[ "$(value "$t/walk" theme_observed)" = dark ] && [ "$(value "$t/walk" opener_tabs)" = 7 ] || fail "value"
[ -z "$(value "$t/walk" closed_focus_on_opener)" ] || fail "value: absent key is empty"
echo ok
