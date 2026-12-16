#!/usr/bin/env bash
# Tests of card.sh: colour parsing and the tolerance comparison (no X server needed).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n card.sh && bash -n card_test.sh || fail "bash -n"
# shellcheck source=card.sh
source ./card.sh

[ "$(hex_rgb '#FFB347')" = "255 179 71" ] || fail "hex_rgb with #"
[ "$(hex_rgb 4776e6)" = "71 118 230" ] || fail "hex_rgb lower case"
for bad in "" "FFF" "GGGGGG" "#12345" "1234567"; do hex_rgb "$bad" && fail "hex_rgb accepted '$bad'"; done

near FFB347 FFB347 0 || fail "equal colours"
near FEB348 FFB347 1 || fail "within tolerance on every channel"
near FDB347 FFB347 1 && fail "2 off with tolerance 1"
near 4776E6 FFB347 8 && fail "different colours"
near ZZZZZZ FFB347 8; [ $? -eq 2 ] || fail "bad colour must be an error (2)"
near FFB347 FFB347 x; [ $? -eq 2 ] || fail "bad tolerance must be an error (2)"

err="$(./card.sh 2>&1)"; [ $? -eq 2 ] && grep -q '^card.sh: usage' <<<"$err" || fail "no argument: $err"
err="$(./card.sh /nonexistent 2>&1)"; [ $? -eq 2 ] || fail "missing binary: exit"
echo "card_test.sh: ok"
