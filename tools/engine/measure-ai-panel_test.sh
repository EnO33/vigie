#!/usr/bin/env bash
# Test of the helpers of measure-ai-panel.sh on real strace 6.13 lines (not of the measurements).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-ai-panel.sh || fail "bash -n"
source ./measure-ai-panel.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
cat >"$t/trace" <<'TRACE'
1 connect(5, {sa_family=AF_INET, sin_port=htons(11434), sin_addr=inet_addr("127.0.0.1")}, 16) = 0
1 connect(6, {sa_family=AF_INET6, sin6_port=htons(11434), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "::1", &sin6_addr), sin6_scope_id=0}, 28) = -1 ECONNREFUSED
1 connect(7, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.2.3.4")}, 16) = 0
1 sendto(3, "x", 1, MSG_NOSIGNAL, NULL, 0) = -1 ENETUNREACH (Network is unreachable) (INJECTED)
TRACE
[ "$(ollama_hits "$t/trace")" = 2 ] || fail "ollama_hits counts the loopback port 11434 over IPv4 and IPv6, not 443"
[ "$(injected "$t/trace")" = 1 ] || fail "injected"
: >"$t/empty"
[ "$(ollama_hits "$t/empty")" = 0 ] && [ "$(injected "$t/empty")" = 0 ] && [ "$(fake_hits "$t/empty")" = 0 ] || fail "empty files count 0"
printf 'fake-ollama request\nfake-ollama request\n' >"$t/fake"
[ "$(fake_hits "$t/fake")" = 2 ] || fail "fake_hits"
touch "$t/driven"
[ "$(driven "$t/driven")" = 1 ] && [ "$(driven "$t/none")" = 0 ] || fail "driven"
[ "$(all_one 1 1 1)" = 1 ] && [ "$(all_one 1 0 1)" = 0 ] && [ "$(all_one)" = 0 ] || fail "all_one: nothing measured must not pass"
echo OK
