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
[ "$(port_hits "$t/trace" 11434)" = 2 ] && [ "$(port_hits "$t/trace" 443)" = 1 ] || fail "port_hits counts the port over IPv4 and IPv6"
: >"$t/empty"
[ "$(port_hits "$t/empty" 11434)" = 0 ] && [ "$(fake_hits "$t/empty")" = 0 ] && [ -z "$(ended_line "$t/empty")" ] || fail "empty files count 0"
printf 'fake-ollama request\nfake-ollama request\n' >"$t/fake"
[ "$(fake_hits "$t/fake")" = 2 ] || fail "fake_hits"
cat >"$t/err" <<'ERR'
vigie-shell : ai send 1 (OpenAi) ended: Provider(Unreachable)
vigie-shell : ai send 2 (OpenAi) ended: Provider(InvalidKey)
ERR
[ "$(ended_line "$t/err")" = "vigie-shell : ai send 2 (OpenAi) ended: Provider(InvalidKey)" ] || fail "ended_line is the last one"
unreach='vigie-shell : ai send 1 (OpenAi) ended: Provider(Unreachable)'
[ "$(b provider_answered "$(ended_line "$t/err")")" = 1 ] && [ "$(b provider_answered "$unreach")" = 0 ] || fail "provider_answered"
[ "$(b has "$unreach" "$OPENAI_UNREACHABLE")" = 1 ] && [ "$(b has "$(ended_line "$t/err")" "$OPENAI_UNREACHABLE")" = 0 ] || fail "OPENAI_UNREACHABLE matches the real line"
[ "$(b has 'vigie-shell : ai send 1 (Ollama) ended: Done' "$FINISHED")" = 1 ] || fail "FINISHED matches the real line"
[ "$(b provider_answered '')" = 0 ] || fail "no end line is not an answer"
printf 'thread panicked at x\n' >"$t/try1.err"
[ "$(panic_count "$t/empty")" = 0 ] && [ "$(panic_count "$t/err" "$t/missing")" = 0 ] && [ "$(panic_count "$t/err" "$t/try1.err")" -ge 1 ] || fail "panic_count sees a panic in the try1 file"
SECONDS=0; wait_ended "$t/err" 2 || fail "wait_ended sees the line"
wait_ended "$t/empty" 1 && fail "wait_ended must fail when no send ended"
[ "$(all_one 1 1 1)" = 1 ] && [ "$(all_one 1 0 1)" = 0 ] && [ "$(all_one)" = 0 ] || fail "all_one: nothing measured must not pass"
# try_twice: a drive that fails once is retried (and says so); failing twice fails; passing first time never restarts.
calls=0; restarts=0
restart() { restarts=$((restarts + 1)); }
flaky() { calls=$((calls + 1)); [ "$calls" -gt "$1" ]; }
try_twice lbl restart flaky 0 2>"$t/e" || fail "first-time success"
[ "$restarts" = 0 ] && [ ! -s "$t/e" ] || fail "no retry message nor restart on first-time success"
calls=0; try_twice lbl restart flaky 1 2>"$t/e" || fail "one failure then success must pass"
[ "$restarts" = 1 ] && [ "$calls" = 2 ] && grep -q '^retry:' "$t/e" || fail "retry must restart once and say so"
calls=0; restarts=0; try_twice lbl restart flaky 2 2>"$t/e" && fail "two failures must fail"
[ "$restarts" = 1 ] && [ "$calls" = 2 ] || fail "never more than one retry"
# a retry keeps the first attempt's files, and the counts see both attempts
mkdir "$t/d"; echo 'first out' >"$t/d/x.out"; echo 'first err' >"$t/d/x.err"
printf '%s\n' '1 connect(7, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("9.9.9.9")}, 16) = 0' >"$t/d/x.strace"
keep_try1 "$t/d" x
[ ! -e "$t/d/x.out" ] && grep -q 'first out' "$t/d/x-try1.out" && grep -q 'first err' "$t/d/x-try1.err" || fail "keep_try1 moves the files"
echo '1 connect(7, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.2.3.4")}, 16) = 0' >"$t/d/x.strace"
[ "$(foreign_connects "$(merged "$t/d" x)" 1.2.3.4)" = 1 ] || fail "merged keeps the connect of the first attempt"
keep_try1 "$t/d" none || fail "keep_try1 without files"
# a send that ended on another provider is a failed drive
echo 'vigie-shell : ai send 1 (Mistral) ended: Provider(InvalidKey)' >"$t/m"
ended_for "$t/m" Mistral || fail "ended_for the right provider"
ended_for "$t/m" Anthropic && fail "ended_for must refuse another provider"
ended_for "$t/empty" Mistral && fail "ended_for must refuse no end line"
# changed <a> <b> : both hashes read and different (an unread or equal pair proves nothing)
[ "$(b changed a b)" = 1 ] && [ "$(b changed a a)" = 0 ] && [ "$(b changed '' b)" = 0 ] && [ "$(b changed a '')" = 0 ] || fail "changed"
# robustness helpers (story #719)
printf 'thread main panicked at x.rs:1\nnormal\nthread t panicked at y.rs:2\n' >"$t/p"
[ "$(panic_count "$t/p")" = 2 ] && [ "$(panic_count "$t/empty")" = 0 ] || fail "panic_count"
[ "$(end_category "$(ended_line "$t/err")")" = "Provider(InvalidKey)" ] && [ -z "$(end_category "")" ] || fail "end_category"
l=$(ended_line "$t/err")
[ "$(b category_is "$l" "Provider(InvalidKey)")" = 1 ] && [ "$(b category_is "$l" "Provider(Rejected)")" = 0 ] && [ "$(b category_is "" "")" = 0 ] || fail "category_is: an empty category never matches"
sleep 0.3 & gone=$!
ms=$(exit_ms "$gone" 3000) || fail "exit_ms must succeed for a process ending in 0.3 s"
[ "$ms" -ge 200 ] && [ "$ms" -lt 3000 ] || fail "exit_ms measures ($ms)"
sleep 5 & slow=$!
ms=$(exit_ms "$slow" 300) && fail "exit_ms must fail past the limit"
[ "$ms" -ge 300 ] || fail "exit_ms reports the elapsed time ($ms)"
kill "$slow"; wait "$slow" 2>/dev/null
# the DNS shim: fails at once, hangs on demand, is transparent otherwise
gcc -shared -fPIC -o "$t/fail_dns.so" fail_dns.c -ldl || fail "gcc fail_dns.c"
VIGIE_FAKE_DNS=fail LD_PRELOAD="$t/fail_dns.so" getent ahosts localhost >/dev/null && fail "shim fail mode must fail the lookup"
LD_PRELOAD="$t/fail_dns.so" getent ahosts localhost >/dev/null || fail "shim without mode must pass through"
VIGIE_FAKE_DNS=hang LD_PRELOAD="$t/fail_dns.so" timeout 1 getent ahosts localhost >/dev/null 2>"$t/dns.err"; [ $? = 124 ] || fail "shim hang mode must never answer"
grep -qxF "fail_dns: lookup held: localhost" "$t/dns.err" || fail "shim hang mode must name the host: $(cat "$t/dns.err")"
# wrong-provider first attempt (#768): its connects to the provider its end line names are allowed in the try1 trace only
host_of() { echo "$1.test"; }
host_ips() { case $1 in mistral.test) echo "5.5.5.5 " ;; openai.test) echo "4.4.4.4 " ;; esac; }
mkdir "$t/w"
c() { echo "1 connect(7, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr(\"$1\")}, 16) = 0"; }
echo 'vigie-shell : ai send 1 (Mistral) ended: Provider(InvalidKey)' >"$t/w/s-try1.err"
c 5.5.5.5 >"$t/w/s-try1.strace"; c 4.4.4.4 >"$t/w/s.strace"
[ "$(attempts_foreign "$t/w" s 4.4.4.4)" = 0 ] || fail "try1 sent to Mistral, retry to OpenAI: not a leak"
c 9.9.9.9 >>"$t/w/s-try1.strace"
[ "$(attempts_foreign "$t/w" s 4.4.4.4)" = 1 ] || fail "a third host in try1 is still foreign"
c 5.5.5.5 >>"$t/w/s.strace"
[ "$(attempts_foreign "$t/w" s 4.4.4.4)" = 2 ] || fail "the allowance holds for the try1 trace only"
rm "$t/w/s-try1.strace" "$t/w/s-try1.err"
[ "$(attempts_foreign "$t/w" s 4.4.4.4)" = 1 ] || fail "no try1: the retry trace alone"
[ "$(attempts_foreign "$t/w" none)" = 0 ] || fail "no trace at all"
# Ollama connects (#768): allowed in a try1 trace whose end line names Ollama, never in the retry trace
o() { echo "1 connect(8, {sa_family=AF_INET, sin_port=htons(11434), sin_addr=inet_addr(\"127.0.0.1\")}, 16) = 0"; }
echo 'vigie-shell : ai send 1 (Ollama) ended: Done' >"$t/w/s-try1.err"
o >"$t/w/s-try1.strace"; c 4.4.4.4 >"$t/w/s.strace"
[ "$(attempts_ollama "$t/w" s)" = 0 ] || fail "try1 left on Ollama: its 11434 connect is not a leak"
o >>"$t/w/s.strace"
[ "$(attempts_ollama "$t/w" s)" = 1 ] || fail "11434 connect in the retry trace is a leak"
echo 'vigie-shell : ai send 1 (Mistral) ended: Done' >"$t/w/s-try1.err"
[ "$(attempts_ollama "$t/w" s)" = 2 ] || fail "try1 not on Ollama: its 11434 connect counts"
rm "$t/w/s-try1.strace" "$t/w/s-try1.err"
[ "$(attempts_ollama "$t/w" s)" = 1 ] || fail "no try1: the retry trace alone"
# exit status of a plain shell (#768): recorded, never lost; no child pid means no shell
# no shell pid: the fixture has already exited when stop_plain runs, so its own status 3 is what wait reports (no race with TERM)
bash -c 'exit 3' & SPID=$!; SHELL_PID=; sleep 0.5; stop_plain
[ "$PLAIN_RC" = 3 ] || fail "stop_plain must record the exit status (got $PLAIN_RC)"
# with a shell pid: KILL goes to that pid, never to the parent, and the parent's status is recorded
bash -c 'sleep 30; exit $?' & SPID=$!; SHELL_PID=; poll 5 shell_child "$SPID" >/dev/null && SHELL_PID=$(shell_child "$SPID"); [ -n "$SHELL_PID" ] || fail "fixture child"
stop_plain
[ "$PLAIN_RC" = 137 ] || fail "stop_plain with a shell pid must KILL it (got $PLAIN_RC)"
# a shell that ignores TERM must still die (#762): the plain shell runs under timeout -k
grep -q 'timeout -k [0-9]* 150 env' measure-ai-panel.sh || fail "plain_shell must run timeout with -k"
# plain_shell without a child pid: SHELL_PID stays empty (no fallback to timeout), the row is NOT-VERIFIED
printf '#!/usr/bin/env bash\necho VIGIE_SPIKE_READY\n' >"$t/gone"; chmod +x "$t/gone"
T=$t BIN=$t/gone plain_shell gone A=1 2>/dev/null; wait "$SPID" 2>/dev/null
[ -z "$SHELL_PID" ] || fail "plain_shell must leave SHELL_PID empty when the shell has no pid (got $SHELL_PID)"
[ "$(verdict 1 "$(all_one 1 "$(b [ -n "$SHELL_PID" ])")")" = NOT-VERIFIED ] || fail "no shell pid: NOT-VERIFIED"
# E/T verdict: a non-zero exit status is a FAIL even with no panic and a timely exit
SHELL_PID=1; [ "$(exit_checks 1 3 0)" = 0 ] && [ "$(exit_checks 1 0 0)" = 1 ] && [ "$(exit_checks 0 0 0)" = 0 ] && [ "$(exit_checks 1 0 2)" = 0 ] || fail "exit_checks"
[ "$(verdict "$(exit_checks 1 3 0)" 1)" = FAIL ] || fail "status 3 must FAIL the row"
# no shell pid: the real E/T composition is NOT-VERIFIED, not FAIL (measure_exit leaves exit_ok 0)
SHELL_PID=; measure_exit 100
[ "$(verdict "$(exit_checks "$exit_ok" 3 0)" "$(all_one 1 "$(b [ -n "$SHELL_PID" ])")")" = NOT-VERIFIED ] || fail "E/T without a shell pid must be NOT-VERIFIED"
SHELL_PID=; ms=stale; measure_exit 100; [ -z "$ms" ] && [ "$exit_ok" = 0 ] || fail "measure_exit without a shell pid resets ms"
sleep 5 & lone=$!
shell_child "$lone" && fail "shell_child found a child of a process with none"
bash -c 'sleep 5; :' & par=$!; sleep 0.3
[ -n "$(shell_child "$par")" ] || fail "shell_child must find the child"
pkill -P "$par"; kill "$lone"; wait 2>/dev/null
# a row about the provider's answer is gated out on no answer
gated_out "$unreach" answer || fail "unreachable host: gated out"
gated_out "$(ended_line "$t/err")" answer && fail "an answered send is not gated out"
gated_out "$unreach" "" && fail "no gate, never gated out"
# try_twice names the step that failed
restart_bad() { return 1; }
calls=0; try_twice lbl restart_bad flaky 1 2>"$t/e" && fail "failed restart must fail"
[ "$calls" = 1 ] && grep -q 'restart failed' "$t/e" || fail "try_twice must say the restart failed"
calls=0; try_twice lbl restart flaky 2 2>"$t/e"; grep -q 'second drive failed' "$t/e" || fail "try_twice must say the second drive failed"
# disk and adversarial helpers (story #759)
mkdir "$t/disk"; printf 'a vigiemark1 b vigiemark1\nvigiemark1\n' >"$t/disk/f"; echo none >"$t/disk/g"
[ "$(marker_hits vigiemark1 "$t/disk" "$t/missing")" = 3 ] && [ "$(marker_hits vigiemark2 "$t/disk")" = 0 ] || fail "marker_hits counts occurrences, not lines"
[ "$(connect_count "$t/trace")" = 3 ] && [ "$(connect_count "$t/empty")" = 0 ] || fail "connect_count"
printf '%s\n' '1 connect(5, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("10.0.0.1")}, 16) = 0' '1 sendto(5, "\1\0\1\0\7example\7invalid\0", 29, 0, NULL, 0) = 29' >"$t/inv"
printf '%s\n' '1 sendmsg(27, {msg_iov=[{iov_base="vigie.aiAppend(\"https://example.invalid\")", iov_len=9}]}, 0) = 9' >>"$t/inv"
[ "$(invalid_hits "$t/inv")" = 1 ] && [ "$(invalid_hits "$t/trace")" = 0 ] || fail "invalid_hits sees the name in a DNS query, not in the page IPC"
echo OK
