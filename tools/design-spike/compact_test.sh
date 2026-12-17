#!/usr/bin/env bash
# Tests of compact.sh: argument handling and the parsers on recorded prototype output (no X server needed).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n compact.sh && bash -n compact_test.sh || fail "bash -n"
# shellcheck source=compact.sh
source ./compact.sh

[ "$(hex_rgb '#336699')" = "51 102 153" ] || fail "hex_rgb"
hex_rgb 12345 && fail "hex_rgb accepted a short colour"
near 336699 346699 1 || fail "within tolerance"
near 336699 22AA44 8 && fail "different colours"
near ZZZZZZ 336699 8; [ $? -eq 2 ] || fail "bad colour must be an error (2)"

rec="$(mktemp)"; trap 'rm -f "$rec"' EXIT
printf '%s\n' VIGIE_SPIKE_READY 'VIGIE_SPIKE_CHROME shown' 'CHROME click' 'CHROME in=a' 'CHROME in=abc' 'PAGE in=x' \
  'VIGIE_SPIKE_CHROME hidden' 'CHROME click' 'VIGIE_SPIKE_CHROME shown' 'PAGE in=xyz' >"$rec"
[ "$(last_input CHROME "$rec")" = abc ] || fail "last chrome input: $(last_input CHROME "$rec")"
[ "$(last_input PAGE "$rec")" = xyz ] || fail "last page input"
[ -z "$(last_input NOPE "$rec")" ] || fail "unknown source must give nothing"
[ "$(count_lines 'VIGIE_SPIKE_CHROME shown' "$rec")" -eq 2 ] || fail "count shown"
[ "$(count_lines 'CHROME click' "$rec")" -eq 2 ] || fail "count clicks"
[ "$(count_lines 'VIGIE_SPIKE' "$rec")" -eq 0 ] || fail "count is for whole lines"

err="$(./compact.sh 2>&1)"; [ $? -eq 2 ] && grep -q '^compact.sh: usage' <<<"$err" || fail "no argument: $err"
err="$(./compact.sh /nonexistent 2>&1)"; [ $? -eq 2 ] || fail "missing binary: exit"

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
echo "compact_test.sh: ok"
