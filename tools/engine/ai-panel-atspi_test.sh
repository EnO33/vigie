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
[ "$(reach a b 0 "$out" 1)" = 2 ] || fail "reach: changed text, 0 events is NO-EVENT"
[ "$(reach a b 3 "$out" 1)" = 1 ] && [ "$(reach a a 0 "$out" 1)" = 0 ] && [ "$(reach a b 0 LISTENING 1)" = 0 ] && [ "$(reach a b 0 "$out" 0)" = 0 ] || fail "reach: other cases"
[ "$(announced 100 "$out" 1)" = yes ] && [ "$(announced 0 "$out" 1)" = no-event ] || fail "announced: yes and no-event"
[ "$(announced 5 "$out" 1)" = unknown ] && [ "$(announced 0 "$out" 0)" = unknown ] && [ "$(announced 0 "" 1)" = unknown ] || fail "announced: partial, undriven or empty output is unknown"
echo ok
