#!/usr/bin/env bash
# Test of the helpers of chrome-cue-shots.sh (not of the scenario, which needs a display and a release build).
set -uo pipefail
cd "$(dirname "$0")"
# ui_drive.py opens the X display when imported (accent-colour): one Xvfb for the whole test
if [ -z "${CUE_TEST_XVFB:-}" ]; then
  command -v xvfb-run >/dev/null || { echo "FAIL: xvfb-run not found" >&2; exit 1; }
  CUE_TEST_XVFB=1 exec xvfb-run -a bash "$PWD/$(basename "$0")"
fi
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n chrome-cue-shots.sh || fail "bash -n"
source ./chrome-cue-shots.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
# accent: read from ui_drive.py (one table, gated against design.rs by ui_drive_test.sh); control: copied from design.rs
[ "$(expected_accent light)" = '#0b57d0' ] && [ "$(expected_accent sage)" = '#0b57d0' ] && [ "$(expected_accent dark)" = '#7fb0ff' ] && [ "$(expected_accent high-contrast)" = '#6cb6ff' ] || fail "expected_accent"
[ "$(expected_control light)" = '#ffffff' ] && [ "$(expected_control sage)" = '#ffffff' ] && [ "$(expected_control dark)" = '#2c2d32' ] && [ "$(expected_control high-contrast)" = '#000000' ] || fail "expected_control"
[ "$(python3 -I ui_drive.py accent-colour dark)" = "$(expected_accent dark)" ] || fail "expected_accent does not read ui_drive.py"
for f in expected_accent expected_control shot_names; do "$f" bogus 2>/dev/null && fail "$f accepts an unknown theme"; done
[ "$(shot_names dark | tr '\n' ' ')" = 'dark-option-hover.png dark-button-hover.png dark-select-closed.png ' ] || fail "shot_names"
[ "$(shot_names sage | wc -l)" = 3 ] || fail "3 shots per theme"
printf 'theme_observed=dark\noption_hover_pixel=#7fb0ff\n' >"$t/out"
[ "$(value "$t/out" option_hover_pixel)" = '#7fb0ff' ] && [ -z "$(value "$t/out" absent)" ] || fail "value"
# verdicts, through row: PASS equal, FAIL different, NOT-VERIFIED when the precondition did not hold or a pixel was not read
verdict() { FAILED=0; row cue "$(cue_ok "$1" "$2" "$3")" "$(cue_reached "$1" "$2")" x | sed 's/.*verdict=//'; }
[ "$(verdict yes '#aa' '#aa')" = PASS ] || fail "PASS"
[ "$(verdict yes '#bb' '#aa')" = FAIL ] || fail "FAIL"
[ "$(verdict no '#aa' '#aa')" = NOT-VERIFIED ] || fail "precondition not held, equal: never PASS"
[ "$(verdict no '#bb' '#aa')" = NOT-VERIFIED ] || fail "precondition not held, different"
[ "$(verdict yes none '#aa')" = NOT-VERIFIED ] || fail "unread pixel (none) is NOT-VERIFIED, not FAIL"
[ "$(verdict yes '' '#aa')" = NOT-VERIFIED ] || fail "absent pixel is NOT-VERIFIED, not FAIL"
# hover rows: PASS needs the resting pixel to differ from the hovered one; rest == hover is NOT-VERIFIED, never FAIL
hverdict() { FAILED=0; row cue "$(cue_ok "$1" "$3" "$4")" "$(hover_reached "$1" "$2" "$3")" x | sed 's/.*verdict=//'; }
[ "$(hverdict yes '#00' '#aa' '#aa')" = PASS ] || fail "hover PASS"
[ "$(hverdict yes '#aa' '#aa' '#aa')" = NOT-VERIFIED ] || fail "rest == hover == accent: the hover proved nothing"
[ "$(hverdict yes '#00' '#bb' '#aa')" = FAIL ] || fail "hover FAIL"
[ "$(hverdict yes '' '#aa' '#aa')" = NOT-VERIFIED ] || fail "no resting pixel"
[ "$(hverdict yes '#00' none '#aa')" = NOT-VERIFIED ] || fail "no hovered pixel"
[ "$(hverdict no '#00' '#aa' '#aa')" = NOT-VERIFIED ] || fail "hover precondition not held"
# the start theme is never the one under test, and is one the driver can read before the first switch
for th in $THEMES; do [ "$(start_theme $th)" != "$th" ] || fail "start_theme $th is the theme under test"; done
[ "$(start_theme light)" = sage ] || fail "light starts from sage"
start_theme bogus 2>/dev/null && fail "start_theme accepts an unknown theme"
# usage exit code of the script itself
./chrome-cue-shots.sh 2>/dev/null; [ $? = 2 ] || fail "no argument must exit 2"
echo ok
