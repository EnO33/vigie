#!/usr/bin/env bash
# Test of the helpers of ai-panel-atspi.sh (not of the scenarios, which need a display, an accessibility bus and a release build).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n ai-panel-atspi.sh || fail "bash -n"
python3 -I -c "import ast,sys; ast.parse(open('atspi_ai_panel.py').read())" || fail "atspi_ai_panel.py syntax"
source ./ai-panel-atspi.sh
out=$(printf 'LISTENING\nEVENTS status text-changed:insert 2\nEVENTS status property-change:accessible-name 1\nEVENTS stream text-changed:insert 40\nEVENTS stream children-changed:add 3\nEVENTS other state-changed 9\nBUSY 1\nTOTAL 55\n')
[ "$(events_of "$out" status)" = 3 ] || fail "events_of sums a place"
[ "$(events_of "$out" stream text-changed)" = 40 ] || fail "events_of filters on the type prefix"
[ "$(events_of "$out" other)" = 9 ] && [ "$(events_of "" status)" = 0 ] || fail "events_of: other place and empty output"
listened "$out" || fail "listened sees a finished listener"
listened "LISTENING" && fail "a listener that did not finish is not listened"
listened "$(printf 'TOTAL 0\n')" && fail "a listener that saw nothing is not listened"
FAILED=0
[ "$(row X 1 1 d)" = "X d verdict=PASS" ] || fail "row PASS"
[ "$(row X 1 0 d)" = "X d verdict=NOT-VERIFIED" ] || fail "row NOT-VERIFIED"
[ "$(row X 0 0 d)" = "X d verdict=FAIL" ] || fail "row FAIL whatever reached says"
row X 1 0 d >/dev/null
[ "$FAILED" = 1 ] || fail "a row that is not PASS sets FAILED"
echo ok
