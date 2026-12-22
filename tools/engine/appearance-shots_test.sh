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
printf 'opener_tabs=7\nshot a ring=yes\nshot b ring=no\nshot c ring=yes\nshot d ring=unknown\ntheme_observed=dark\nreopened=yes\n' >"$t/walk"
[ "$(ring_count "$t/walk" yes)" = 2 ] && [ "$(ring_count "$t/walk" no)" = 1 ] && [ "$(ring_count "$t/walk" unknown)" = 1 ] || fail "ring_count"
[ "$(ring_count "$t/none" yes)" = 0 ] || fail "ring_count: missing file is 0"
[ "$(value "$t/walk" theme_observed)" = dark ] && [ "$(value "$t/walk" opener_tabs)" = 7 ] || fail "value"
[ -z "$(value "$t/walk" closed_focus_on_opener)" ] || fail "value: absent key is empty"
touch "$t/dark-theme-1.png" "$t/dark-card-1.png" "$t/sage-card-1.png"
[ "$(png_count "$t" dark)" = 2 ] && [ "$(png_count "$t" light)" = 0 ] || fail "png_count"
echo ok
