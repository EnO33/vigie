#!/usr/bin/env bash
# Test of the parsing helpers of measure-llm.sh on real strace 6.13 lines (not of the measurements).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-llm.sh || fail "bash -n"
source ./measure-llm.sh
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT

cat >"$t/trace" <<'TRACE'
1 connect(5, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.2.3.4")}, 16) = 0
1 connect(6, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.2.3.4")}, 16) = 0
1 connect(7, {sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2001:db8::1", &sin6_addr), sin6_scope_id=0}, 28) = 0
1 connect(8, {sa_family=AF_INET6, sin6_port=htons(0), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2001:db8::1", &sin6_addr), sin6_scope_id=0}, 28) = 0
1 connect(9, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.11")}, 16) = 0
1 connect(10, {sa_family=AF_INET, sin_port=htons(11434), sin_addr=inet_addr("127.0.0.1")}, 16) = 0
1 connect(11, {sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "::1", &sin6_addr), sin6_scope_id=0}, 28) = 0
1 connect(12, {sa_family=AF_INET, sin_port=htons(8080), sin_addr=inet_addr("5.6.7.8")}, 16) = 0
1 connect(13, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("101.2.3.4")}, 16) = 0
1 connect(14, {sa_family=AF_UNIX, sun_path="/run/user/1000/bus"}, 20) = 0
1 sendto(5, "\1\0\1\0\0\1\0\0\0\0\0\0\3api\6openai\3com\0\0\1\0\1", 31, MSG_NOSIGNAL, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.11")}, 16) = 31
1 sendto(3, "\\1\\0\\1\\0\\0\\1\\0\\0\\0\\0\\0\\0\\3api\\6openai\\3com\\0\\0\\1\\0\\1", 32, MSG_NOSIGNAL, NULL, 0) = 32
1 sendmsg(6, {msg_name=NULL, msg_iov=[{iov_base="l\1\0\1username\0openai\0", iov_len=24}], msg_iovlen=1}, MSG_NOSIGNAL) = 24
TRACE

[ "$(inet_connects "$t/trace" | sed -E 's/^ +//' | grep -x '2 1.2.3.4:443')" ] || fail "IPv4 not grouped to 'ip:port' with a count"
inet_connects "$t/trace" | grep -qx ' *1 2001:db8::1:443' || fail "IPv6"
inet_connects "$t/trace" | grep -q 'inet_addr\|sa_family' && fail "raw strace line leaked"
[ "$(remote_connects "$t/trace" | count_lines)" = 5 ] || fail "remote_connects: want 1.2.3.4 x2, 5.6.7.8, 101.2.3.4, but not port 0, 53, loopback, ::1, AF_UNIX"
[ "$(non443 "$t/trace")" = 1 ] || fail "non443"
[ "$(provider_hits "$t/trace" 1.2.3.4)" = 2 ] || fail "provider_hits"
[ "$(provider_hits "$t/trace" 1.2.3.4 5.6.7.8)" = 3 ] || fail "provider_hits two ips"
[ "$(provider_hits "$t/trace" 1.2.3.)" = 0 ] || fail "ip must be matched literally, as a whole"
[ "$(foreign_connects "$t/trace" 1.2.3.4)" = 3 ] || fail "foreign_connects one allowed"
[ "$(foreign_connects "$t/trace" 1.2.3.4 5.6.7.8 101.2.3.4 2001:db8::1)" = 0 ] || fail "foreign_connects all allowed"
[ "$(foreign_connects "$t/trace")" = 5 ] || fail "foreign_connects none allowed"
[ "$(dns_hits "$t/trace")" = 2 ] || fail "dns_hits: the D-Bus sendmsg naming openai must not count"
: >"$t/empty"
[ "$(provider_hits "$t/empty" 1.2.3.4)" = 0 ] && [ "$(foreign_connects "$t/empty")" = 0 ] && [ "$(dns_hits "$t/empty")" = 0 ] || fail "empty trace"
printf 'x\nai-send: Provider(InvalidKey)\nai-send: KeyMissing\n' >"$t/err"
[ "$(category "$t/err")" = 'ai-send: KeyMissing' ] || fail "category"
provider_answered 'ai-send: Send(Provider(InvalidKey))' || fail "provider_answered: a provider answer"
provider_answered 'ai-send: Send(Provider(Interrupted))' && fail "provider_answered: a cut stream is not an answer"
provider_answered 'ai-send: Send(Interrupted)' && fail "provider_answered: a thread panic is not an answer"
provider_answered 'ai-send: Send(Provider(Unreachable))' && fail "provider_answered: unreachable"
[ "$(verdict 0 0)" = FAIL ] && [ "$(verdict 0 1)" = FAIL ] || fail "verdict: a violation is FAIL even when not reached"
[ "$(verdict 1 0)" = NOT-VERIFIED ] && [ "$(verdict 1 1)" = PASS ] || fail "verdict: NOT-VERIFIED / PASS"
echo OK
