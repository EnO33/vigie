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

# resize_spike: each exit code of resize_window.py gets its own message (a stub stands in for the script)
ROOT="$(mktemp -d)"; mkdir -p "$ROOT/tools/engine"
for code in 0 1 2 3 7; do
  printf 'import sys\nsys.exit(%s)\n' "$code" >"$ROOT/tools/engine/resize_window.py"
  out="$(set -e; resize_spike 1500 900 2>&1)"; rc=$?
  case $code in
    0) [ "$rc" -eq 0 ] && [ -z "$out" ] || fail "resize exit 0: rc=$rc '$out'" ;;
    1) [ "$rc" -eq 2 ] && grep -q 'not found' <<<"$out" || fail "resize exit 1: '$out'" ;;
    2) [ "$rc" -eq 2 ] && grep -q 'usage error' <<<"$out" && ! grep -q 'not found' <<<"$out" || fail "resize exit 2: '$out'" ;;
    3) [ "$rc" -eq 2 ] && grep -q 'refused' <<<"$out" && ! grep -q 'not found' <<<"$out" || fail "resize exit 3: '$out'" ;;
    7) [ "$rc" -eq 2 ] && grep -q 'unexpected exit code 7' <<<"$out" || fail "resize exit 7: '$out'" ;;
  esac
done
rm -rf "$ROOT"
echo "card_test.sh: ok"
