#!/usr/bin/env bash
# Test of the fake provider's parameterised stream-fast mode (loopback only, no display).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
source ./poll.sh
t=$(mktemp -d); trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$t"' EXIT
port=$((20000 + RANDOM % 20000))
python3 -I fake_llm_server.py stream-fast "$port" 20 0.01 "ab " >"$t/out" 2>"$t/err" &
poll 10 grep -q READY "$t/out" || fail "fake server not ready: $(cat "$t/err")"
t0=$(now_ms)
body=$(python3 -I -c 'import sys,urllib.request as u; print(u.urlopen(u.Request(f"http://127.0.0.1:{sys.argv[1]}/api/chat", b"{}")).read().decode())' "$port") || fail "request"
ms=$(($(now_ms) - t0))
[ "$(grep -c '"content":"ab "' <<<"$body")" = 20 ] || fail "want exactly 20 chunks of the given text"
[ "$(grep -c '"done": *true' <<<"$body")" = 1 ] || fail "want one final done:true line"
[ "$ms" -ge 190 ] || fail "20 chunks 10 ms apart took only $ms ms"
python3 -I fake_llm_server.py stream-fast 1 20 >/dev/null 2>&1 && fail "partial args must fail at startup"
echo "fake_llm_server_test: ok"
