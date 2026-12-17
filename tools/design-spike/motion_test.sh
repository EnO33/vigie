#!/usr/bin/env bash
# Tests of motion.sh: the statistics and the parsers on recorded prototype output (no X server needed).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n motion.sh && bash -n motion_test.sh || fail "bash -n"
# shellcheck source=motion.sh
source ./motion.sh

# 4 frames, intervals 10, 20, 40 ms: median 20, p95 = nearest rank 3 = 40, one > 16.7 ms is not true: 20 and 40 are, one > 33.
got="$(printf '0,10000,30000,70000\n' | frame_stats)" || fail "series: exit"
[ "$got" = "frames=4 intervals=3 median=20.00 p95=40.00 over16.7=2 over33=1" ] || fail "series: $got"
# even count: median is the mean of the two middle intervals; lines are independent (no interval between two lines).
got="$(printf '0,10000,30000\n1000000,1016000\n' | frame_stats)" || fail "two lines: exit"
[ "$got" = "frames=5 intervals=3 median=16.00 p95=20.00 over16.7=1 over33=0" ] || fail "two lines: $got"
# exactly 16.7 ms and 33 ms are not over the thresholds.
got="$(printf '0,16700,49700\n' | frame_stats)" || fail "boundary: exit"
[ "$got" = "frames=3 intervals=2 median=24.85 p95=33.00 over16.7=1 over33=0" ] || fail "boundary: $got"
# a single frame: counted, no interval, no division by zero.
got="$(printf '12345\n' | frame_stats)" || fail "single: exit"
[ "$got" = "frames=1 intervals=0 median=n/a p95=n/a over16.7=0 over33=0" ] || fail "single: $got"
# an animation with no frame (reduced motion): measured, 0 frames.
got="$(printf '\n' | frame_stats)" || fail "no frame: exit"
[ "$got" = "frames=0 intervals=0 median=n/a p95=n/a over16.7=0 over33=0" ] || fail "no frame: $got"
# nothing at all: exit 1, not a division by zero.
printf '' | frame_stats >/dev/null 2>&1; [ $? -eq 1 ] || fail "empty series must exit 1"
printf '1,x\n' | frame_stats >/dev/null 2>&1; [ $? -eq 2 ] || fail "non-numeric timestamp must exit 2"

rec="$(mktemp)"; trap 'rm -f "$rec"' EXIT
printf '%s\n' VIGIE_SPIKE_READY 'CHROME MM reduce=false' 'VIGIE_SPIKE_ANIM G in 1,2,3' 'VIGIE_SPIKE_ANIM G out 4,5' \
  'VIGIE_SPIKE_ANIM W in ' 'VIGIE_SPIKE_ANIM G in 7,8' 'CHROME MM reduce=true' >"$rec"
[ "$(anim_count G in "$rec")" -eq 2 ] || fail "anim_count G in"
[ "$(anim_count W in "$rec")" -eq 1 ] || fail "anim_count W in (empty list)"
[ "$(anim_count G tab-a "$rec")" -eq 0 ] || fail "anim_count none"
[ "$(anim_lines G in "$rec" | paste -sd'|')" = "1,2,3|7,8" ] || fail "anim_lines"
[ "$(media_reduce "$rec")" = true ] || fail "media_reduce"

err="$(./motion.sh 2>&1)"; [ $? -eq 2 ] && grep -q '^motion.sh: usage' <<<"$err" || fail "no argument: $err"
err="$(./motion.sh /nonexistent 2>&1)"; [ $? -eq 2 ] || fail "missing binary: exit"
echo "motion_test.sh: ok"
