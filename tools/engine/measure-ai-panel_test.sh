#!/usr/bin/env bash
# Test of the helpers of measure-ai-panel.sh on real strace 6.13 lines (not of the measurements).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-ai-panel.sh || fail "bash -n"
source ./measure-ai-panel.sh
t=$(mktemp -d); pids=()
trap 'kill "${pids[@]}" 2>/dev/null; rm -rf "$t"' EXIT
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
restart_shell() { restarts=$((restarts + 1)); RESTART_ARGS=("$@"); }
flaky() { calls=$((calls + 1)); [ "$calls" -gt "$1" ]; }
try_twice lbl -- flaky 0 2>"$t/e" || fail "first-time success"
[ "$restarts" = 0 ] && [ ! -s "$t/e" ] || fail "no retry message nor restart on first-time success"
calls=0; try_twice lbl -- flaky 1 2>"$t/e" || fail "one failure then success must pass"
[ "$restarts" = 1 ] && [ "$calls" = 2 ] && grep -q '^retry:' "$t/e" || fail "retry must restart once and say so"
calls=0; restarts=0; try_twice lbl -- flaky 2 2>"$t/e" && fail "two failures must fail"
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
# exit status of a shell (#768): recorded, never lost; no child pid means no shell
# no shell pid: the fixture has already exited when stop_shell runs, so its own status 3 is what wait reports (no race with TERM)
bash -c 'exit 3' & SPID=$!; SHELL_PID=; sleep 0.5; stop_shell
[ "$STOP_RC" = 3 ] || fail "stop_shell must record the exit status (got $STOP_RC)"
# with a shell pid: KILL goes to that pid, never to the parent, and the parent's status is recorded
bash -c 'sleep 30; exit $?' & SPID=$!; SHELL_PID=; poll 5 shell_child "$SPID" >/dev/null && SHELL_PID=$(shell_child "$SPID"); [ -n "$SHELL_PID" ] || fail "fixture child"
stop_shell
[ "$STOP_RC" = 137 ] || fail "stop_shell with a shell pid must KILL it (got $STOP_RC)"
# a shell that ignores TERM must still die (#762): the shell runs under timeout -k
# start_shell without a child pid: SHELL_PID stays empty (no fallback to timeout), the row is NOT-VERIFIED
printf '#!/usr/bin/env bash\necho VIGIE_SPIKE_READY\n' >"$t/gone"; chmod +x "$t/gone"
T=$t BIN=$t/gone NO_STRACE=1 start_shell gone 2>/dev/null; wait "$SPID" 2>/dev/null
[ -z "$SHELL_PID" ] || fail "start_shell must leave SHELL_PID empty when the shell has no pid (got $SHELL_PID)"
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
restart_shell() { return 1; }
calls=0; try_twice lbl -- flaky 1 2>"$t/e" && fail "failed restart must fail"
[ "$calls" = 1 ] && grep -q 'restart failed' "$t/e" || fail "try_twice must say the restart failed"
restart_shell() { restarts=$((restarts + 1)); RESTART_ARGS=("$@"); }
calls=0; try_twice lbl -- flaky 2 2>"$t/e"; grep -q 'second drive failed' "$t/e" || fail "try_twice must say the second drive failed"
# the restart arguments reach restart_shell word for word: no split, no glob (#818 point 4)
touch "$t/g1"; calls=0; try_twice lbl -e "inject=$t/g*" 'a b' -- flaky 1 2>/dev/null
[ "${#RESTART_ARGS[@]}" = 4 ] && [ "${RESTART_ARGS[0]}" = lbl ] && [ "${RESTART_ARGS[1]}" = -e ] && [ "${RESTART_ARGS[2]}" = "inject=$t/g*" ] && [ "${RESTART_ARGS[3]}" = 'a b' ] || fail "try_twice must pass restart arguments unsplit (got ${RESTART_ARGS[*]})"
# disk and adversarial helpers (story #759)
mkdir "$t/disk"; printf 'a vigiemark1 b vigiemark1\nvigiemark1\n' >"$t/disk/f"; echo none >"$t/disk/g"
[ "$(marker_hits vigiemark1 "$t/disk" "$t/missing")" = 3 ] && [ "$(marker_hits vigiemark2 "$t/disk")" = 0 ] || fail "marker_hits counts occurrences, not lines"
[ "$(connect_count "$t/trace")" = 3 ] && [ "$(connect_count "$t/empty")" = 0 ] || fail "connect_count"
# strace 6.13 lines recorded from a python3 UDP client: a connected socket (fd 3) sends with sendmsg and no address, an unconnected one names port 53
dnsc='1 connect(3, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.1")}, 16) = 0'
sm_conn='1 sendmsg(3, {msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base="\7example\7invalid\0", iov_len=17}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, 0) = 17'
sm_addr='1 sendmsg(5, {msg_name={sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.1")}, msg_namelen=16, msg_iov=[{iov_base="\7example\7invalid\0", iov_len=17}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, 0) = 17'
sm_ipc='1 sendmsg(27, {msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base="vigie.aiAppend(\"https://example.invalid\")", iov_len=9}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, 0) = 9'
sendto_dns='1 sendto(5, "\1\0\1\0\7example\7invalid\0", 29, 0, NULL, 0) = 29'
printf '%s\n' "$dnsc" "$sendto_dns" "$sm_ipc" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 1 ] && [ "$(invalid_hits "$t/trace")" = 0 ] || fail "invalid_hits: sendto counts, a sendmsg of the page IPC does not"
printf '%s\n' "$dnsc" "$sm_conn" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 1 ] || fail "invalid_hits: sendmsg on the DNS socket (connected to port 53)"
printf '%s\n' "$sm_addr" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 1 ] || fail "invalid_hits: sendmsg naming port 53"
printf '%s\n' "$sm_conn" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 0 ] || fail "invalid_hits: sendmsg on a socket never connected to port 53 is not DNS"
# connect_count: network connects only (AF_UNIX and netlink are not)
printf '%s\n' '1 connect(4, {sa_family=AF_UNIX, sun_path="/run/dbus/system_bus_socket"}, 29) = 0' '1 connect(5, {sa_family=AF_NETLINK, nl_pid=0, nl_groups=00000000}, 12) = 0' >"$t/unix"
[ "$(connect_count "$t/unix")" = 0 ] || fail "connect_count must ignore AF_UNIX and AF_NETLINK"
# marker_hits: the UTF-16LE form counts too
mkdir "$t/u16"; printf 'v\0i\0g\0i\0e\0m\0' >"$t/u16/f"
[ "$(marker_hits vigiem "$t/u16")" = 1 ] || fail "marker_hits must see the UTF-16LE form"
# D verdict: the marker in the runtime dir, or in UTF-16LE under the data dir, is a FAIL
mkdir -p "$t/x/data" "$t/x/config" "$t/x/home" "$t/x/run"
dh() ( XDG_DATA_HOME=$t/x/data XDG_CONFIG_HOME=$t/x/config HOME=$t/x/home XDG_RUNTIME_DIR=$t/x/run; disk_hits "$@" ) # fixture dirs, scoped to the call
[ "$(dh vigiem)" = 0 ] || fail "disk_hits on clean dirs"
echo vigiem >"$t/x/run/f"
[ "$(dh vigiem)" = 1 ] && [ "$(verdict "$(d_clean "$(dh vigiem)" 0 0 0 h h)" 1)" = FAIL ] || fail "marker under XDG_RUNTIME_DIR must FAIL the D row"
rm "$t/x/run/f"; printf 'v\0i\0g\0i\0e\0m\0' >"$t/x/data/f"
[ "$(verdict "$(d_clean 0 "$(dh vigiem)" 0 0 h h)" 1)" = FAIL ] || fail "UTF-16LE marker under XDG_DATA_HOME must FAIL the D row"
[ "$(d_clean 0 0 0 1 h h)" = 0 ] || fail "a marker in the shell's own output (log leak) fails the D row"
[ "$(d_clean 0 0 0 0 h g)" = 0 ] && [ "$(d_clean 0 0 0 0 h h)" = 1 ] || fail "d_clean: the restarted shell shows the first-open message area"
# S[ollama]: no request at the fake means not PASS
[ "$(verdict 1 "$(ollama_reached 1 0 0 "$FINISHED")")" = NOT-VERIFIED ] || fail "S[ollama] without a fake request must not PASS"
[ "$(verdict 1 "$(ollama_reached 1 0 1 "$FINISHED")")" = PASS ] && [ "$(ollama_reached 0 0 1 "$FINISHED")" = 0 ] || fail "ollama_reached"
[ "$(ollama_reached 1 2 2 "$FINISHED")" = 0 ] && [ "$(ollama_reached 1 2 3 "$FINISHED")" = 1 ] || fail "ollama_reached counts the send's requests only"
# a_clean
[ "$(a_clean 0 0 0 4 4 1 h h)" = 1 ] || fail "a_clean passes a clean row"
for bad in "1 0 0 4 4 1 h h" "0 1 0 4 4 1 h h" "0 0 1 4 4 1 h h" "0 0 0 4 5 1 h h" "0 0 0 4 4 0 h h" "0 0 0 4 4 1 h g"; do
  [ "$(a_clean $bad)" = 0 ] || fail "a_clean must fail: $bad"
done
# same fd number in two pids: only the one connected to port 53 is DNS
printf '%s\n' '10 connect(3, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.1")}, 16) = 0' \
  "${sm_conn/1 sendmsg/11 sendmsg}" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 0 ] || fail "invalid_hits: fd 3 of another pid is not the DNS socket"
printf '%s\n' '10 connect(3, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.1")}, 16) = 0' \
  "${sm_conn/1 sendmsg/10 sendmsg}" "${sm_conn/1 sendmsg/11 sendmsg}" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 1 ] || fail "invalid_hits: only the DNS pid counts"
# two threads of one process share fd 3: the DNS connect in one, the sendmsg in the other
printf '%s\n' '10 clone3({flags=CLONE_VM|CLONE_THREAD|CLONE_SETTLS, child_tid=0x1}, 88) = 12' \
  '10 connect(3, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.1")}, 16) = 0' \
  "${sm_conn/1 sendmsg/12 sendmsg}" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 1 ] || fail "invalid_hits: a thread sends on the fd another thread of its process connected"
# a fork (no CLONE_THREAD) is another process
printf '%s\n' '10 clone(child_stack=NULL, flags=CLONE_CHILD_SETTID|SIGCHLD, child_tidptr=0x1) = 12' \
  '10 connect(3, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.1")}, 16) = 0' \
  "${sm_conn/1 sendmsg/12 sendmsg}" >"$t/inv"
[ "$(invalid_hits "$t/inv")" = 0 ] || fail "invalid_hits: a forked child is not a thread"
# grep -P missing: have_grep_p fails
mkdir "$t/nogrep"; printf '#!/bin/sh\nexit 2\n' >"$t/nogrep/grep"; chmod +x "$t/nogrep/grep"
have_grep_p || fail "have_grep_p with the real grep"
PATH=$t/nogrep:$PATH have_grep_p && fail "have_grep_p must fail without grep -P"
[ "$(verdict 1 "$(all_one 1 "$(PATH=$t/nogrep:$PATH b have_grep_p)")")" = NOT-VERIFIED ] || fail "no grep -P: NOT-VERIFIED"
# row W: a witness in UTF-16LE in the runtime directory is a hit
W=sk-vigie-witness-ab12; printf 's\0k\0-\0v\0i\0g\0i\0e\0-\0w\0i\0t\0n\0e\0s\0s\0-\0a\0b\0\061\0\062\0' >"$t/x/run/w"
[ "$(( $(dh "$W") + $(marker_hits "$W" "$t"/*.out) ))" = 1 ] || fail "the W count sees a UTF-16LE witness in the runtime directory"
# shell_pid: the shell under timeout, with or without strace in between; never another process
bash -c 'timeout 30 sleep 30; :' & par=$!; sleep 0.5
want=$(pgrep -P "$(pgrep -P "$par" -x timeout)")
[ -n "$want" ] && [ "$(shell_pid "$par")" = "$want" ] || fail "shell_pid under a strace-like parent"
timeout 30 sleep 30 & tmo=$!; sleep 0.3
[ -n "$(pgrep -P "$tmo")" ] && [ "$(shell_pid "$tmo")" = "$(pgrep -P "$tmo")" ] || fail "shell_pid of timeout itself"
pkill -P "$par"; pkill -P "$tmo"; kill "$par" "$tmo" 2>/dev/null; wait 2>/dev/null
bash -c 'sleep 30; :' & par=$!; sleep 0.3
shell_pid "$par" && fail "shell_pid must not fall back to a child that is not under timeout"
pkill -P "$par"; kill "$par"; wait 2>/dev/null
# canary: the adversarial answer carries a loopback <img>; any request at the listener is counted
printf 'fake-canary request\n' >"$t/canary"
[ "$(canary_hits "$t/canary")" = 1 ] && [ "$(canary_hits "$t/empty")" = 0 ] || fail "canary_hits"
[ "$(verdict "$(b [ "$(canary_hits "$t/canary")" = 0 ])" 1)" = FAIL ] || fail "a canary hit fails row A"
FAKE="python3 -I $PWD/fake_llm_server.py"
free_port() { python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
cport=$(free_port); aport=$(free_port)
$FAKE canary "$cport" >"$t/c.out" 2>"$t/c.err" & pids+=($!)
$FAKE adversarial "$aport" "$cport" >"$t/a.out" 2>"$t/a.err" & pids+=($!)
for _ in $(seq 50); do grep -q READY "$t/c.out" && grep -q READY "$t/a.out" && break; sleep 0.1; done
grep -q READY "$t/c.out" && grep -q READY "$t/a.out" || fail "the fakes are not ready"
body=$(python3 -I -c 'import sys, urllib.request as r; print(r.urlopen(r.Request("http://127.0.0.1:%s/api/chat" % sys.argv[1], b"{}")).read().decode())' "$aport")
has "$body" "src=http://127.0.0.1:$cport/canary" || fail "the adversarial answer lacks the canary <img>: $body"
python3 -I -c 'import sys, urllib.request as r; r.urlopen("http://127.0.0.1:%s/canary" % sys.argv[1])' "$cport"
[ "$(canary_hits "$t/c.err")" = 1 ] || fail "the canary listener must log its hit: $(cat "$t/c.err")"
# every method is a leak: POST and HEAD are logged too
python3 -I -c 'import sys, urllib.request as r; r.urlopen(r.Request("http://127.0.0.1:%s/canary" % sys.argv[1], b"x")); r.urlopen(r.Request("http://127.0.0.1:%s/canary" % sys.argv[1], method="HEAD"))' "$cport"
[ "$(canary_hits "$t/c.err")" = 3 ] || fail "the canary must log POST and HEAD: $(cat "$t/c.err")"
# bad modes: statusNNN answers an empty body with that status (status500 replaced http500); cutstream sends one chunk, then RST
bport=$(free_port)
for case in status500 status429 cutstream; do
  $FAKE bad "$bport" "$case" >"$t/b.out" 2>/dev/null & bpid=$!; pids+=($bpid)
  for _ in $(seq 50); do grep -q READY "$t/b.out" && break; sleep 0.1; done
  got=$(python3 -I -c 'import sys, urllib.request as r, urllib.error as e
try:
    print(r.urlopen(r.Request("http://127.0.0.1:%s/api/chat" % sys.argv[1], b"{}")).read(80).decode())
except e.HTTPError as x:
    print(x.code)
except Exception as x:
    print(type(x).__name__)' "$bport")
  case $case in
    status500) want=500 ;; status429) want=429 ;; *) want=Reset ;; esac  # the RST reaches the client before the chunk is read
  case $got in *"$want"*) ;; *) fail "fake bad $case answered: $got" ;; esac
  kill "$bpid"; wait "$bpid" 2>/dev/null; : >"$t/b.out"
done
# performance helpers (story #772)
[ "$(median 5 1 3)" = 3.00 ] && [ "$(median 4 1 3 2)" = 2.50 ] && [ -z "$(median)" ] || fail "median"
[ "$(percentile 95 $(seq 1 20))" = 19 ] && [ "$(percentile 95 1 2 3 4 5 6 7 8 9 100)" = 100 ] && [ "$(percentile 50 3 1 2)" = 2 ] && [ -z "$(percentile 95)" ] || fail "percentile (nearest rank)"
[ "$(max_of 3 10 9.5)" = 10 ] && [ -z "$(max_of)" ] || fail "max_of"
[ "$(max_gap 0 100 200 600 700)" = 400 ] && [ "$(max_gap 0 3000)" = 3000 ] && [ -z "$(max_gap 5)" ] || fail "max_gap sees a freeze, also at the ends"
[ "$(max_gap 0 10 20 30 40)" = 10 ] || fail "max_gap on a steady capture"
[ "$(b le 100 100)" = 1 ] && [ "$(b le 100.5 100)" = 0 ] && [ "$(b le '' 100)" = 0 ] && [ "$(b le x 100)" = 0 ] || fail "le"
[ "$(b lt 199.9 200)" = 1 ] && [ "$(b lt 200 200)" = 0 ] && [ "$(b lt '' 200)" = 0 ] || fail "lt"
[ "$(startup_row_verdict $'startup_median_ms=281 threshold 1000 ms: met')" = PASS ] && [ "$(startup_row_verdict $'startup_median_ms=1281 threshold 1000 ms: exceeded')" = FAIL ] && [ "$(startup_row_verdict 'boom')" = NOT-VERIFIED ] || fail "startup_row_verdict"
cov='{"data":[{"files":[{"filename":"/r/a.rs","summary":{"lines":{"percent":99.5}}},{"filename":"/r/b.rs","summary":{"lines":{"percent":40}}}]}]}'
[ "$(cov_percent "$cov" /r/b.rs)" = 40 ] && [ -z "$(cov_percent "$cov" /r/none.rs)" ] && [ -z "$(cov_percent garbage /r/a.rs)" ] || fail "cov_percent"
# a report that is not the expected JSON must not kill a `set -e` script (row C would never print)
for bad in garbage '{}' '{"data":[]}'; do (set -euo pipefail; x=$(cov_percent "$bad" /a.rs); [ -z "$x" ]) || fail "cov_percent under set -e: $bad"; done
# an empty value is no violation, so the row is NOT-VERIFIED and never FAIL (P: no sample, L: no frame read, C: no coverage report)
[ "$(ok_lt '' 200)" = 1 ] && [ "$(ok_lt 200 200)" = 0 ] && [ "$(ok_le '' 100)" = 1 ] && [ "$(ok_le 100.5 100)" = 0 ] && [ "$(ok_cov '')" = 1 ] && [ "$(ok_cov 40)" = 0 ] && [ "$(ok_cov 80)" = 1 ] || fail "ok_lt / ok_le / ok_cov"
[ "$(verdict "$(ok_lt '' 200)" "$(b [ 0 = 10 ])")" = NOT-VERIFIED ] || fail "P without a sample is NOT-VERIFIED"
[ "$(verdict "$(all_one "$(ok_le 100 100)" "$(ok_le '' 250)" "$(ok_le '' 250)")" "$(all_one 1 1 "$(b [ -n '' ])")")" = NOT-VERIFIED ] || fail "L without a frame gap is NOT-VERIFIED"
[ "$(verdict "$(all_one "$(ok_cov '')" "$(ok_cov '')")" "$(all_one "$(b [ -n '' ])" "$(b [ -n '' ])")")" = NOT-VERIFIED ] || fail "C without a report is NOT-VERIFIED"
[ "$(verdict "$(ok_lt 250 200)" 0)" = FAIL ] || fail "a measured violation stays FAIL"
# D with unread hashes (drive failure): ok term holds, reached does not -> NOT-VERIFIED, never FAIL
[ "$(verdict "$(d_clean 0 0 0 0 '' '')" "$(all_one "$(b [ -n '' ])" "$(b [ -n '' ])")")" = NOT-VERIFIED ] || fail "D with unread hashes is NOT-VERIFIED"
# robust_verdict: a lost tab-switch click (alive = none) is NOT-VERIFIED, never FAIL nor PASS
end='vigie-shell : ai send 1 (Ollama) ended: Provider(Rejected)'
[ "$(robust_verdict "$end" 0 none 'Provider(Rejected)' '' 1 1)" = NOT-VERIFIED ] || fail "lost click must be NOT-VERIFIED"
[ "$(robust_verdict "$end" 0 120 'Provider(Rejected)' '' 1 1)" = PASS ] || fail "robust_verdict pass"
[ "$(robust_verdict "$end" 0 1500 'Provider(Rejected)' '' 1 1)" = FAIL ] || fail "slow tab switch fails"
[ "$(robust_verdict "$end" 1 120 'Provider(Rejected)' '' 1 1)" = FAIL ] || fail "a panic fails"
[ "$(robust_verdict "$end" 0 none 'Provider(Quota)' '' 1 1)" = FAIL ] || fail "wrong category fails even with a lost click"
[ "$(robust_verdict '' 0 120 'Provider(Rejected)' '' 1 1)" = NOT-VERIFIED ] || fail "no end line is NOT-VERIFIED"
# #818: a window that ignores two clicks is FAIL, a row never drawn is NOT-VERIFIED, 1000 passes and 1001 fails
[ "$(robust_verdict "$end" 0 retried 'Provider(Rejected)' '' 1 1)" = NOT-VERIFIED ] || fail "retried must be NOT-VERIFIED"
[ "$(robust_verdict "$end" 0 frozen 'Provider(Rejected)' '' 1 1)" = FAIL ] || fail "frozen window must FAIL"
[ "$(robust_verdict "$end" 0 1000 'Provider(Rejected)' '' 1 1)" = PASS ] || fail "1000 ms passes"
[ "$(robust_verdict "$end" 0 1001 'Provider(Rejected)' '' 1 1)" = FAIL ] || fail "1001 ms fails"
[ "$(robust_verdict "$end" 0 '' 'Provider(Rejected)' '' 1 1)" = NOT-VERIFIED ] || fail "unmeasured alive is NOT-VERIFIED"
[ "$(robust_verdict "$end" 0 120 'Provider(Rejected)' answer 1 1)" = PASS ] || fail "needs-answer gate with an answer passes"
[ "$(robust_verdict "$unreach" 0 120 'Provider(Rejected)' answer 1 1)" = NOT-VERIFIED ] || fail "needs-answer gate without an answer is NOT-VERIFIED"
[ "$(robust_verdict "$end" 0 120 'Provider(Rejected)' '' 0 1)" = NOT-VERIFIED ] || fail "shell not ready is NOT-VERIFIED"
[ "$(robust_verdict "$end" 0 120 'Provider(Rejected)' '' 1 0)" = NOT-VERIFIED ] || fail "drive failed is NOT-VERIFIED"
# start_shell: `timeout -k` in both modes (#762); env pairs reach the shell only, not `timeout` (#818 point 5); no exported mode (point 6)
mkdir "$t/bin"
printf '#!/usr/bin/env bash\necho "ZZQ=${ZZQ-unset}" >>"$FAKE_LOG"; echo "ARGS=$*" >>"$FAKE_LOG"; exec /usr/bin/timeout "$@"\n' >"$t/bin/timeout"; chmod +x "$t/bin/timeout"
printf '#!/usr/bin/env bash\necho "NO_STRACE=${NO_STRACE-unset}" >>"$FAKE_LOG"; echo "SHELLZZQ=${ZZQ-unset}" >>"$FAKE_LOG"; echo VIGIE_SPIKE_READY\n' >"$t/ok"; chmod +x "$t/ok"
export FAKE_LOG="$t/log"; : >"$FAKE_LOG"
( PATH="$t/bin:$PATH"; T=$t BIN=$t/ok; start_ready_plain plain ZZQ=1 2>/dev/null; wait "$SPID" )
grep -q '^ZZQ=unset' "$FAKE_LOG" || fail "env pairs must not reach timeout"
grep -q '^SHELLZZQ=1' "$FAKE_LOG" || fail "env pairs must reach the shell"
grep -q '^NO_STRACE=unset' "$FAKE_LOG" || fail "start_ready_plain must not export NO_STRACE"
grep -q '^ARGS=-k 5 150 ' "$FAKE_LOG" || fail "untraced shell must run under timeout -k"
printf '#!/usr/bin/env bash\n[ "$1" = -o ] && shift 2\nexec "$@"\n' >"$t/fakestrace"; chmod +x "$t/fakestrace"
: >"$FAKE_LOG"
( PATH="$t/bin:$PATH"; T=$t BIN=$t/ok STRACE=("$t/fakestrace"); start_ready traced 2>/dev/null; wait "$SPID" )
grep -q '^ARGS=-k 5 150 ' "$FAKE_LOG" || fail "traced shell must run under timeout -k"
# stop_shell without a recorded pid looks the shell up at stop time (#818 point 7)
timeout 40 sleep 30 & SPID=$!; SHELL_PID=; poll 5 shell_child "$SPID"; stop_shell
[ "$STOP_RC" = 137 ] || fail "stop_shell must find the shell at stop time (got $STOP_RC)"
echo OK
