#!/usr/bin/env bash
# Static test of compact-evidence.sh, compact-shots.sh, compact_drive.sh and the helpers they add: syntax, and every
# criterion of #1117 has its named case. The cases themselves need Xvfb, openbox and a release build.
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
for f in compact-evidence.sh compact-shots.sh compact_drive.sh; do bash -n "$f" || fail "bash -n $f"; done
python3 -I -B -m py_compile compact_probe.py dock_window.py || fail "py_compile"
for c in chord-latency hover-latency hover-latency-reduced-motion c3-keystrokes view-allocation hostile popup-keeps-chrome dock-left-strut; do
  grep -qE "^    run_(ev|reduced) +$c " compact-evidence.sh || fail "$c: not run by run_all"
done
grep -q -- '--units' compact-evidence.sh || fail "--units mode missing"
# Every latency sample must be under the limit: a verdict on the median alone would hide a slow first reveal.
out=$(bash -c 'source ./compact-evidence.sh; fail() { echo "FAIL $*"; }; latency_verdict demo 100 4 4 221' 2>&1) || true
grep -q 'FAIL demo: max 221 ms is not under 100 ms' <<<"$out" || fail "a slow sample did not fail the verdict: $out"
out=$(bash -c 'source ./compact-evidence.sh; fail() { echo "FAIL $*"; }; latency_verdict demo 100 4 5 6' 2>&1) || true
grep -q 'EVIDENCE demo runs=3 first_ms=4 median_ms=5 max_ms=6' <<<"$out" && ! grep -q FAIL <<<"$out" || fail "a fast run did not pass: $out"
echo OK
