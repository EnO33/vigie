#!/usr/bin/env bash
# Privacy measurements of the AI panel driven as the user does (epic #704, story #718; method of #243):
#   I  idle: panel open, provider selected, pages browsed for 60 s, no send  -> 0 provider connects, 0 Ollama connects, 0 DNS names
#   S  one send per provider: only that provider's host (Ollama: loopback only)
#   R  robustness (story #719): one send per failure category -> 0 panics, that category's end line, the window answers a tab switch
#      within 1 s; closing the window during a stream exits within 2 s; SIGTERM during a failing send exits within 2 s (#762)
#   W  witness key: 0 occurrences in stdout/stderr (RUST_LOG=trace) and in the data, config and HOME files, on a successful
#      send, an invalid key (the real host answers 401) and a network failure
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, gnome-keyring-daemon, secret-tool, busctl,
# strace, python3, getent, gcc (fail_dns.c). Every row prints its command, raw values and PASS, FAIL or NOT-VERIFIED (a row whose send never
# reached the point it is about is never PASS; a precondition that did not hold, such as an interface never drawn, is NOT-VERIFIED, never FAIL: it is the drive's failure, not Vigie's; two tab-switch clicks that moved nothing is a FAIL, #818). Sourced by measure-ai-panel_test.sh: only the helpers below run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/measure-llm.sh"
source "$(dirname "${BASH_SOURCE[0]}")/poll.sh"

# port_hits <strace> <port> : connects to that port (any address).
port_hits() { { grep 'connect(' "$1" | grep -c "htons($2)"; } || true; }
# fake_hits <fake stderr> : requests the fake Ollama received.
fake_hits() { { grep -ac 'fake-ollama request' "$1"; } || true; }
# ended_line <shell stderr> : the last end-of-send line of the panel worker (`vigie-shell : ai send <id> (<Provider>) ended: <category>`).
ended_line() { { grep -a 'ai send .* ended: ' "$1" | tail -1; } || true; }
# wait_ended <shell stderr> <seconds> : waits for an end-of-send line; fails when none shows (click lost, send never started).
wait_ended() { poll "$2" ended_seen "$1"; }
ended_seen() { [ -n "$(ended_line "$1")" ]; }
# try_twice <label> [strace options…] -- <attempt…> : runs the attempt; when it fails, says so, runs `restart_shell <label> [strace options…]` (a fresh
# shell: the panel state of a failed drive is unknown) and runs the attempt once more. Fails when the second attempt fails: the caller says NOT-VERIFIED.
try_twice() {
  local label=$1; shift
  local opts=()
  while [ $# -gt 0 ] && [ "$1" != -- ]; do opts+=("$1"); shift; done
  [ "${1-}" = -- ] || return 2
  shift
  "$@" && return 0
  echo "retry: drive failed once for $label, restarting the shell and driving again" >&2
  restart_shell "$label" "${opts[@]}" || { echo "restart failed for $label: the second drive never ran" >&2; return 2; }
  "$@" || { echo "second drive failed for $label" >&2; return 1; }
}
# keep_try1 <dir> <label> : sets the files of a failed first attempt aside (<label>-try1.*) before the retry truncates them:
# their connects and output still count (the W glob `*.out *.err` sees them), a retry never erases evidence.
keep_try1() { local e; for e in strace out err; do [ ! -e "$1/$2.$e" ] || mv "$1/$2.$e" "$1/$2-try1.$e"; done; }
# merged <dir> <label> : prints the path of a strace holding both attempts of the label (first attempt first).
merged() { cat "$1/$2-try1.strace" "$1/$2.strace" 2>/dev/null >"$1/$2.merged" || true; echo "$1/$2.merged"; }
# try1_ips <first-attempt stderr> : the IPs of the remote provider the first attempt's end line names (nothing for Ollama or no line).
try1_ips() {
  local n line; line=$(ended_line "$1")
  for n in Anthropic OpenAi Mistral; do ! has "$line" "($n)" || { host_ips "$(host_of "${n,,}")"; return; }; done
}
# attempts_foreign <dir> <label> <allowed ips…> : connects outside the allowed IPs over both attempts of the label. The first attempt
# may also have really sent to the provider its end line names (the list was left on it): those connects are allowed in that trace only.
attempts_foreign() {
  local dir=$1 label=$2 n=0 extra; shift 2
  if [ -e "$dir/$label-try1.strace" ]; then
    # shellcheck disable=SC2207
    extra=($(try1_ips "$dir/$label-try1.err"))
    n=$(foreign_connects "$dir/$label-try1.strace" "$@" ${extra[@]+"${extra[@]}"})
  fi
  [ ! -e "$dir/$label.strace" ] || n=$((n + $(foreign_connects "$dir/$label.strace" "$@")))
  echo "$n"
}
# attempts_ollama <dir> <label> : connects to port 11434 over both attempts of the label. The first attempt may have really sent to Ollama
# (the list was left on it, end line naming it): its connects are allowed in that trace only.
attempts_ollama() {
  local dir=$1 label=$2 n=0
  if [ -e "$dir/$label-try1.strace" ] && ! has "$(ended_line "$dir/$label-try1.err")" "(Ollama)"; then n=$(port_hits "$dir/$label-try1.strace" 11434); fi
  [ ! -e "$dir/$label.strace" ] || n=$((n + $(port_hits "$dir/$label.strace" 11434)))
  echo "$n"
}
# ended_for <shell stderr> <provider name> : the last end-of-send line names that provider (a list left on another one fails).
ended_for() { has "$(ended_line "$1")" "($2)"; }
# changed <a> <b> : both hashes were read and they differ (an unread or equal pair proves nothing).
changed() { [ -n "$1" ] && [ -n "$2" ] && [ "$1" != "$2" ]; }
# has <text> <needle> : the text contains the needle (literal).
has() { [[ $1 == *"$2"* ]]; }
# b <command…> : 1 when the command succeeds, else 0.
b() { "$@" && echo 1 || echo 0; }
# all_one <values…> : 1 when every value is 1 and there is at least one.
all_one() { local v; [ $# -gt 0 ] || { echo 0; return; }; for v in "$@"; do [ "$v" = 1 ] || { echo 0; return; }; done; echo 1; }

# have_grep_p : grep supports -P (the UTF-16LE pass of marker_hits needs it; without it a row that counts markers is NOT-VERIFIED).
have_grep_p() { printf x | LC_ALL=C grep -qP 'x' 2>/dev/null; }
# marker_hits <marker> <paths…> : occurrences (not lines) of the literal marker, as ASCII and as UTF-16LE, in every file under the paths
# (a missing path counts 0). A marker is lower case and digits: the UTF-16LE pattern is the same text with a NUL after each character.
marker_hits() {
  local m=$1 wide; shift; wide=$(sed 's/./&\\x00/g' <<<"$m")
  { { grep -raoF -D skip -- "$m" "$@" 2>/dev/null || true; LC_ALL=C grep -raoP -D skip -- "$wide" "$@" 2>/dev/null || true; } | wc -l; }
}
# disk_hits <marker> : the marker in every place the conversation could land: data, config, HOME and the runtime directory.
disk_hits() { marker_hits "$1" "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$HOME" "$XDG_RUNTIME_DIR"; }
# d_clean <before exit> <after exit> <after restart> <log leak> <hash after restart> <hash of the first open> : 1 when the D row's checks hold.
d_clean() { [ "$1$2$3$4" = 0000 ] && ! changed "$5" "$6" && echo 1 || echo 0; }
# ollama_reached <ollama connects> <fake requests before the send> <fake requests after it> <end line> : the S[ollama] send itself went
# through to the fake (a request made earlier does not count) and finished.
ollama_reached() { all_one "$(b [ "$1" -gt 0 ])" "$(b [ "$3" -gt "$2" ])" "$(b has "$4" "$FINISHED")"; }
# a_clean <invalid hits> <canary hits> <foreign connects> <connects before> <connects after> <title ok> <address before> <address after> :
# 1 when the A row's checks hold.
a_clean() { all_one "$(b [ "$1" = 0 ])" "$(b [ "$2" = 0 ])" "$(b [ "$3" = 0 ])" "$(b [ "$4" = "$5" ])" "$6" "$(b [ "$7" = "$8" ])"; }
# canary_hits <canary stderr> : requests the loopback canary listener received (the adversarial answer holds an <img> to it).
canary_hits() { { grep -ac 'fake-canary request' "$1"; } || true; }
# connect_count <strace> : network connects in the trace (AF_INET, AF_INET6: not AF_UNIX nor netlink).
connect_count() { { grep 'connect(' "$1" | grep -cE 'AF_INET6?'; } || true; }
# invalid_hits <strace> : connects and sends naming example.invalid, as text or as a DNS query (`\7example\7invalid`). sendmsg counts only
# on the DNS socket: one named port 53 or an fd connected to port 53 (the resolver sends with sendmsg on a connected socket); the shell's
# own IPC to its page also uses sendmsg and carries the answer text itself.
# The fd map is keyed on process and fd: `strace -f` covers several processes, whose fd numbers overlap, and the first field is a thread id;
# threads share their fds, so a `clone` with CLONE_THREAD puts the new tid in its parent's group (STRACE traces clone and clone3).
# shortcut: a (process, fd) is never forgotten once connected to port 53; a reused fd could over-count (a FAIL, never a PASS).
invalid_hits() {
  awk '
    function grp(t) { return (t in g) ? g[t] : t }
    /^[0-9]+ +clone3?\(/ && /CLONE_THREAD/ && match($0, /= [0-9]+$/) { g[substr($0, RSTART + 2)] = grp($1); next }
    / connect\(/ && /htons\(53\)/ { match($0, /connect\([0-9]+/); dns[grp($1) SUBSEP substr($0, RSTART + 8, RLENGTH - 8)] = 1 }
    $0 !~ /example(\.|\\[0-9]+)invalid/ { next }
    /^[0-9]+ +(connect|sendto|sendmmsg)\(/ { n++; next }
    /^[0-9]+ +sendmsg\(/ { match($0, /sendmsg\([0-9]+/); if (/htons\(53\)/ || ((grp($1) SUBSEP substr($0, RSTART + 8, RLENGTH - 8)) in dns)) n++ }
    END { print n + 0 }' "$1"
}

# panic_count <stderr>... : lines announcing a panic over all the files (a missing file counts 0).
panic_count() { local f n=0 c; for f in "$@"; do [ ! -e "$f" ] || { c=$(grep -ac 'panicked' "$f" || true); n=$((n + c)); }; done; echo "$n"; }
# end_category <end line> : the category after `ended: ` (empty without one).
end_category() { [[ $1 == *"ended: "* ]] && echo "${1##*ended: }" || true; }
# category_is <end line> <category> : the line ended on that category (a prefix: `Settings(` matches any settings error) (an empty one never matches).
category_is() { local c; c=$(end_category "$1"); [ -n "$c" ] && [[ $c == "$2"* ]]; }
now_ms() { echo $((${EPOCHREALTIME//[.,]/} / 1000)); } # the separator follows the locale
# exit_ms <pid> <limit ms> : prints the milliseconds until the process is gone; fails when it still runs at the limit.
exit_ms() {
  local t0 n; t0=$(now_ms)
  while kill -0 "$1" 2>/dev/null; do
    n=$(($(now_ms) - t0))
    [ "$n" -lt "$2" ] || { echo "$n"; return 1; }
    sleep 0.02
  done
  echo $(($(now_ms) - t0))
}

# Performance helpers (story #772). Values are milliseconds, one per argument.
# median <values…> : the middle value (measure-calc.sh stats, two decimals); nothing for no value.
median() { [ $# -gt 0 ] || return 0; stats "$@" | sed -E 's/^median=([^ ]+) .*/\1/'; }
# percentile <p> <values…> : nearest rank (the smallest value with at least p % of the values at or below it); nothing for no value.
percentile() { local p=$1; shift; [ $# -gt 0 ] || return 0; printf '%s\n' "$@" | sort -n | awk -v p="$p" '{ v[NR] = $1 } END { r = int(p * NR / 100); if (r < p * NR / 100) r++; if (r < 1) r = 1; print v[r] }'; }
# max_of <values…> : the largest value; nothing for no value.
max_of() { percentile 100 "$@"; }
# max_gap <times…> : the largest difference between two consecutive times in the order given. The caller brackets the capture with its start
# and end times, so a freeze at either end shows as a gap. Nothing for fewer than two times.
max_gap() { [ $# -ge 2 ] || return 0; printf '%s\n' "$@" | awk 'NR > 1 && $1 - p > m { m = $1 - p } { p = $1 } END { print m + 0 }'; }
# cmp <op> <a> <b> : numeric comparison; false when either side is empty or not a number.
cmp() { awk -v a="$2" -v b="$3" -v op="$1" 'BEGIN { exit !(a ~ /^[0-9.]+$/ && b ~ /^[0-9.]+$/ && (op == "le" ? a + 0 <= b + 0 : a + 0 < b + 0)) }'; }
le() { cmp le "$@"; }
lt() { cmp lt "$@"; }
# ok_le / ok_lt <value> <limit> : 1 unless the value is over the limit; an empty value is no violation (the row is then NOT-VERIFIED, see verdict).
ok_le() { if [ -z "$1" ] || le "$1" "$2"; then echo 1; else echo 0; fi; }
ok_cov() { if [ -z "$1" ] || le 80 "$1"; then echo 1; else echo 0; fi; }
ok_lt() { if [ -z "$1" ] || lt "$1" "$2"; then echo 1; else echo 0; fi; }
# startup_row_verdict <measure-scenarios.sh startup output> : PASS when it states the median is under its threshold, FAIL when over, NOT-VERIFIED without a median line.
startup_row_verdict() {
  if grep -qE '^startup_median_ms=[0-9]+ threshold [0-9]+ ms: met$' <<<"$1"; then echo PASS
  elif grep -qE '^startup_median_ms=[0-9]+ threshold [0-9]+ ms: exceeded$' <<<"$1"; then echo FAIL
  else echo NOT-VERIFIED; fi
}
# cov_percent <cargo llvm-cov --json --summary-only output> <file path> : line coverage percent of that file; nothing when the file is not in the report.
cov_percent() { jq -r --arg f "$2" '.data[0].files[] | select(.filename == $f) | .summary.lines.percent' <<<"$1" 2>/dev/null || true; }

is_ready() { grep -qxF VIGIE_SPIKE_READY "$T/$1.out"; }
# shell_child <pid> : the first child of the pid (nothing, status 1, when it has none).
shell_child() { pgrep -P "$1" | head -1 | grep .; }
# shell_pid <pid> : the shell under `timeout`, whether <pid> is `timeout` itself or its parent (strace); nothing, status 1, when not found.
# Never a fallback to <pid>: a KILL sent to the wrong process proves nothing.
shell_pid() {
  local tm=$1
  [ "$(cat "/proc/$1/comm" 2>/dev/null)" = timeout ] || tm=$(pgrep -P "$1" -x timeout | head -1)
  [ -n "$tm" ] && shell_child "$tm"
}
# start_shell <label> [strace options…] : the shell under strace and `timeout` (the safety net), RUST_LOG=trace. With NO_STRACE set
# (rows that read no trace: strace slows the shell down; set by start_ready_plain, or as a plain assignment for send_once) the arguments are
# VAR=value pairs for the shell instead, placed after `timeout` so that only the shell sees them. SHELL_PID is the shell,
# empty when it was not found (no fallback to the `timeout` pid: a row built on it is NOT-VERIFIED).
start_shell() {
  local label=$1; shift; LABEL=$label # drive() reads the stderr file of $LABEL
  local pre=("${STRACE[@]}" "$@" -o "$T/$label.strace") post=()
  [ -z "${NO_STRACE:-}" ] || { pre=(); post=(env "$@"); }
  RUST_LOG=trace RUST_BACKTRACE=1 "${pre[@]}" timeout -k 5 150 "${post[@]}" "$BIN" --ready-marker >"$T/$label.out" 2>"$T/$label.err" &
  SPID=$!
  SHELL_PID=; poll 5 shell_pid "$SPID" >/dev/null && SHELL_PID=$(shell_pid "$SPID")
}
# start_ready <label> [args…] : start_shell, then waits for the ready marker.
start_ready() { start_shell "$@"; wait_ready "$1" || echo "shell not ready within 30 s: $1" >&2; }
# start_ready_plain <label> [VAR=value…] : start_ready without strace; `local`, not a prefix assignment: nothing is exported to the children.
start_ready_plain() { local NO_STRACE=1; start_ready "$@"; }
# stop_shell : SIGKILL to the shell (child of `timeout`, itself child of strace), then wait for the process started; STOP_RC is its status
# (`timeout` passes on the shell's). Without a shell pid, TERM to $SPID. Not SIGTERM: under the
# injected DNS failure of W(c) the shell was measured still running 8 minutes after a SIGTERM (#762: not reproduced without strace, see row T).
stop_shell() {
  local pid=${SHELL_PID:-$(shell_pid "$SPID" 2>/dev/null || true)} # the 5 s poll of start_shell may have missed it: look again now
  if [ -n "$pid" ]; then kill -KILL "$pid" 2>/dev/null || true; else kill -TERM "$SPID" 2>/dev/null || true; fi
  STOP_RC=0; wait "$SPID" || STOP_RC=$?
}
# measure_exit <limit ms> : sets ms and exit_ok for $SHELL_PID (exit_ok 0 without a shell pid or past the limit; ms is empty only without a pid).
measure_exit() { ms=; exit_ok=0; [ -z "$SHELL_PID" ] || ! ms=$(exit_ms "$SHELL_PID" "$1") || exit_ok=1; }
# exit_checks <exit_ok> <exit status> <panics> : 1 when the shell left in time, with status 0 and no panic (rows E and T). Without a
# shell pid nothing was measured: 1 (never a FAIL), the row's reached term turns it into NOT-VERIFIED.
exit_checks() { [ -n "$SHELL_PID" ] || { echo 1; return; }; all_one "$1" "$(b [ "$2" = 0 ])" "$(b [ "$3" = 0 ])"; }
# gated_out <end line> <gate> : the row needs a provider answer (gate set) and the send got none: it proves nothing.
gated_out() { [ -n "$2" ] && ! provider_answered "$1"; }

# robust_verdict <end line> <panics> <tab switch ms, none, retried or frozen> <expected category prefix> <needs-answer gate> <ready> <driven> : the verdict of an R row.
# none (the interface was never drawn), retried (a click moved nothing, the retry moved the row: lost or late, unknowable) or empty (unmeasured) is the drive's failure, not Vigie's: NOT-VERIFIED, never FAIL. frozen (two tab-switch
# clicks in a row moved nothing, see `ui_drive.py alive`) is a FAIL (VISION.md principle 4; PO decision of #818).
robust_verdict() {
  local end=$1 panics=$2 alive=$3 want=$4 gate=$5 unanswered ok reached
  alive=${alive/none/}; alive=${alive/retried/}
  unanswered=$(b gated_out "$end" "$gate")
  # a send ending on another category is a wrong message (FAIL); no end line at all is not reached
  ok=$(all_one "$(b [ "$panics" = 0 ])" "$(b eval '[ -z "$end" ] || [ "$unanswered" = 1 ] || category_is "$end" "$want"')" "$(ok_le "$alive" 1000)")
  reached=$(all_one "$6" "$7" "$(b [ -n "$end" ])" "$(b [ -n "$alive" ])" "$(b [ "$unanswered" = 0 ])")
  verdict "$ok" "$reached"
}

FINISHED="(Ollama) ended: Done" # the `Debug` of the outcome, as `end_line` of ai.rs prints it
OPENAI_UNREACHABLE="(OpenAi) ended: Provider(Unreachable)"
NAMES=(Anthropic OpenAi Mistral Ollama)

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/measure-ai-panel.sh"
BIN="$ROOT/target/release/vigie-shell"
FAKE="python3 -I $ROOT/tools/engine/fake_llm_server.py"
PASSWORD=throwaway-password
if [ "${1:-}" != --inner ]; then
  [ -x "$BIN" ] || { echo "missing $BIN: cargo build --release -p vigie-shell" >&2; exit 1; }
  # 24-bit screen: the driver reads BGRX pixels; the panel positions of ui_drive.py are measured on an 800x600 window
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- "$SELF" --inner
fi
source tools/engine/measure-shell.sh
T=$(mktemp -d)
PRE_PIDS=$(keyring_snapshot)
cleanup() {
  local p
  [ -z "${KEEP:-}" ] || cp -r "$T" "$KEEP"
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  keyring_kill_since "$PRE_PIDS"
  rm -rf "$T"
}
trap cleanup EXIT
mkdir -p "$T"/{home,data,config,run,www}; chmod 700 "$T/run"
REAL_HOME=$HOME # cargo and rustup live under it
export HOME="$T/home" XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" XDG_RUNTIME_DIR="$T/run"
mkdir -p "$XDG_CONFIG_HOME/vigie"
write_config
keyring_start_unlocked "$PASSWORD" || exit 1
PROVIDERS=(anthropic openai mistral ollama) # the order of the panel's list: `ai-select N` is the Nth
drive() { VIGIE_SHELL_ERR="$T/$LABEL.err" python3 -I "$ROOT/tools/engine/ui_drive.py" "$@"; }
drive_idle() { drive ai-open && drive ai-select 1; }
drive_send() { drive ai-open && drive ai-select "$1" && drive ai-type hello && drive ai-send; }
# restart_shell <label> [strace options…] : a fresh shell for the label, the files of the failed first attempt set aside.
restart_shell() { stop_shell; keep_try1 "$T" "$1"; start_shell "$@"; wait_ready "$1"; }
# send_attempt <provider index> : one full drive; fails when no send ends or when it ends on another provider than the one picked.
send_attempt() { drive_send "$1" && wait_ended "$T/$LABEL.err" 30 && ended_for "$T/$LABEL.err" "${NAMES[$(($1 - 1))]}"; }
# finish_send : the end state of the panel (kept with KEEP=<dir>), then with CHECK_ALIVE set ALIVE_MS = ms of the tab switch after the send,
# none (interface never drawn) or frozen (two clicks, no answer; see `ui_drive.py alive`), then stops the shell.
finish_send() {
  drive shot "$T/$LABEL.png" || true # before `alive`, which opens a tab
  ALIVE_MS=; [ -z "${CHECK_ALIVE:-}" ] || ALIVE_MS=$(drive alive 5 2>/dev/null) || ALIVE_MS=none # R rows
  stop_shell
}
# send_once <label> <provider index> [strace options…] : opens the panel, picks the provider, types, sends, waits for the end.
# DRIVEN=1 when the drive succeeded (after at most one retry), else 0.
send_once() {
  local label=$1 idx=$2; shift 2
  start_ready "$label" "$@"
  DRIVEN=1; try_twice "$label" "$@" -- send_attempt "$idx" || DRIVEN=0
  finish_send
}
ready_of() { b is_ready "$1"; }
wait_ready() { poll 30 is_ready "$1"; }

provenance Cargo.lock "$0"
ALL_IPS=$(for p in anthropic openai mistral; do host_ips "$(host_of "$p")"; done)
echo "provider_ips=$ALL_IPS"

# I: idle. The panel is opened by its button, a provider is selected, local pages are browsed; nothing is sent.
store3
python3 -I -m http.server 18090 --bind 127.0.0.1 --directory "$T/www" >/dev/null 2>&1 &
echo ok >"$T/www/a.html"
echo "=== I: ${STRACE[*]} -o idle.strace $BIN --ready-marker; ai-open, ai-select 1 (Anthropic), then search 127.0.0.1:18090/a.html every 5 s for 60 s"
start_ready idle
opened=0; try_twice idle -- drive_idle && opened=1 # exit 0 = the shell logged the open and select commands
end=$((SECONDS + 60))
while [ "$SECONDS" -lt "$end" ]; do drive search 127.0.0.1:18090/a.html || true; sleep 5; done
stop_shell
idle_trace=$(merged "$T" idle) # both attempts when the drive was retried
pages=$(port_hits "$idle_trace" 18090) # the shell's own connects to the local page server
echo "inet_connects:"; inet_connects "$idle_trace"
h=$(provider_hits "$idle_trace" $ALL_IPS); d=$(dns_hits "$idle_trace"); o=$(port_hits "$idle_trace" 11434)
f=$(foreign_connects "$idle_trace")
echo "I ready=$(ready_of idle) panel_opened_and_provider_selected=$opened local_page_connects=$pages provider_ip_connects=$h ollama_connects=$o dns_lookups_naming_a_provider=$d connects_outside_{loopback, DNS}=$f verdict=$(verdict "$(b [ "$h$o$d$f" = 0000 ])" "$(all_one "$(ready_of idle)" "$opened" "$(b [ "$pages" -gt 0 ])")")"

# S: one send per provider, the witness stored as the key (remote hosts answer 401).
W="sk-vigie-witness-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')"
echo "witness_length=${#W} (value not printed)"
clear3
for p in anthropic openai mistral; do printf '%s' "$W" | secret-tool store --label="vigie $p" service vigie username "$p"; done
start_fake ollama ollama 11434
REACHED=()
for i in 0 1 2 3; do
  p=${PROVIDERS[$i]}
  echo "=== S[$p]: ${STRACE[*]} -o send-$p.strace $BIN; ai-open, ai-select $((i + 1)), ai-type hello, ai-send, then wait for the ai-send-ended line of the shell stderr"
  fake_before=$(fake_hits "$T/ollama.err")
  send_once "send-$p" $((i + 1))
  trace=$(merged "$T" "send-$p")
  inet_connects "$trace"
  end=$(ended_line "$T/send-$p.err"); ollama=$(port_hits "$trace" 11434)
  if [ "$p" = ollama ]; then
    allowed=(); fake=$(fake_hits "$T/ollama.err")
    reached=$(ollama_reached "$ollama" "$fake_before" "$fake" "$end")
    clean=1; extra=" fake_ollama_requests_during_the_send=$((fake - fake_before))"
  else
    # shellcheck disable=SC2207
    allowed=($(host_ips "$(host_of "$p")"))
    # only a provider answer (the real 401) proves the key was sent: a connect alone may be cut mid-handshake
    reached=$(b provider_answered "$end") # the end line naming this provider is checked by send_attempt (DRIVEN)
    clean=$(b [ "$(attempts_ollama "$T" "send-$p")" = 0 ]); extra=""
  fi
  reached=$(all_one "$reached" "$(ready_of "send-$p")" "$DRIVEN")
  REACHED+=("$reached")
  f=$(attempts_foreign "$T" "send-$p" ${allowed[@]+"${allowed[@]}"})
  echo "S[$p] ended=\"$end\" ollama_connects=$ollama$extra connects_outside_{its host, loopback, DNS}=$f verdict=$(verdict "$(all_one "$(b [ "$f" = 0 ])" "$clean")" "$reached")"
done

# R: robustness. One send per failure category; the Ollama ones against the fake on the loopback, the rest by their own setup.
# Method: no strace (it slows the shell down); the end of a send is the shell's own `ended: <category>` line (the panel is pixels only to this driver, so its text
# is NOT-VERIFIED, see W); the tab switch is `ui_drive.py alive` (a "New tab" click moves the active row; limit 1000 ms; each click waits up to 5 s, a move after a retry = retried = NOT-VERIFIED, two ignored clicks = frozen = FAIL).
kill "$FAKE_PID" 2>/dev/null || true; wait "$FAKE_PID" 2>/dev/null || true
CHECK_ALIVE=1 NO_STRACE=1
# robust_row <name> <expected category prefix> [needs-answer] : the verdict of the send_once that just ran.
# With a third argument the row is about the provider's answer: no answer (host unreachable) is NOT-VERIFIED, not FAIL.
robust_row() {
  local end panics
  end=$(ended_line "$T/$LABEL.err"); panics=$(panic_count "$T/$LABEL.err" "$T/$LABEL-try1.err")
  echo "R[$1] ended=\"$end\" expected_category=$2 panics=$panics tab_switch_ms=${ALIVE_MS:-unmeasured} (limit 1000) verdict=$(robust_verdict "$end" "$panics" "$ALIVE_MS" "$2" "${3:-}" "$(ready_of "$LABEL")" "$DRIVEN")"
}
for c in "ollama-auth:status401:Provider(Rejected)" "rate-limit:status429:Provider(QuotaOrRateLimit)" "unknown-model:status404:Provider(ModelUnknown)" "rejected:status400:Provider(Rejected)" \
  "provider-failure:status500:Provider(ProviderFailure)" "interrupted:cutstream:Provider(Interrupted)" "malformed:malformed:Provider(MalformedAnswer)" "answer-too-long:toolong:AnswerTooLong"; do
  IFS=: read -r name mode want <<<"$c"
  start_fake "fake-r-$name" bad 11434 "$mode"
  echo "=== R[$name]: fake Ollama in mode $mode; ai-open, ai-select 4, ai-type hello, ai-send, wait for the end line, ai alive"
  send_once "r-$name" 4
  kill "$FAKE_PID" 2>/dev/null || true; wait "$FAKE_PID" 2>/dev/null || true
  robust_row "$name" "$want"
done
echo "=== R[invalid-key]: OpenAI send with the witness key, the real host answers 401 (Ollama maps 401 to Rejected: a misconfiguration, not a key: row ollama-auth)"
send_once r-invalid-key 2
robust_row invalid-key "Provider(InvalidKey)" answer
echo "=== R[unreachable]: nothing listens on 127.0.0.1:11434"
send_once r-unreachable 4
robust_row unreachable "Provider(Unreachable)"
echo "=== R[invalid-settings]: [ai.ollama] endpoint = \"http://example.com:11434\" (not a loopback address)"
sed -i 's|http://127.0.0.1:11434|http://example.com:11434|' "$XDG_CONFIG_HOME/vigie/config.toml"
send_once r-invalid-settings 4
write_config
robust_row invalid-settings "Settings("
echo "=== R[keychain-locked]: ai-open, ai-select 2 (OpenAI), then the login collection is locked through D-Bus (Service.Lock; locked before the selection the unlock prompt takes the keyboard), ai-type hello, ai-send, the unlock prompt shows: Cancel it"
# the attempt for this row: the lock happens between the selection and the typing; click 435 130: Cancel of the unlock prompt
keychain_attempt() {
  drive ai-open && drive ai-select "$1" \
    && busctl --user --timeout=2 call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service Lock ao 1 /org/freedesktop/secrets/collection/login >/dev/null \
    && drive ai-type hello && drive ai-send && sleep 2 && drive click 435 130 && wait_ended "$T/$LABEL.err" 30 \
    && ended_for "$T/$LABEL.err" "${NAMES[$(($1 - 1))]}"
}
# no retry for this row: a restart would leave the collection locked and the old prompt open, so the second drive would be the locked-before-select
# flow that the comment above says is different (#818 point 2)
start_ready r-keychain-locked
DRIVEN=1; keychain_attempt 2 || DRIVEN=0
finish_send
robust_row keychain-locked "Keychain("
CHECK_ALIVE= NO_STRACE=
keyring_kill_since "$PRE_PIDS"; keyring_start_unlocked "$PASSWORD" || exit 1 # an unlocked keyring again for the rows below
clear3; for p in anthropic openai mistral; do printf '%s' "$W" | secret-tool store --label="vigie $p" service vigie username "$p"; done

# E: the window is closed while the stream goes on.
echo "=== E: fake Ollama slow (a chunk every 100 ms); ai-open, ai-select 4, ai-type hello, ai-send, 1 s, close_window.py (WM_DELETE_WINDOW), time until the process is gone (limit 2000 ms)"
start_fake r-endless bad 11434 slow
start_ready_plain r-exit
driven=$(b drive_send 4); sleep 1
streaming=$(b [ -z "$(ended_line "$T/r-exit.err")" ]); fake_reqs=$(fake_hits "$T/r-endless.err")
python3 -I "$ROOT/tools/engine/close_window.py" || echo "close_window failed" >&2
measure_exit 2000
stop_shell; kill "$FAKE_PID" 2>/dev/null || true; wait "$FAKE_PID" 2>/dev/null || true
panics=$(panic_count "$T/r-exit.err")
echo "E exit_ms=${ms:-unmeasured} (limit 2000) exit_status=$STOP_RC (expected 0: ControlFlow::Exit) panics=$panics ended_before_close=$((1 - streaming)) fake_requests=$fake_reqs"
echo "E verdict=$(verdict "$(exit_checks "$exit_ok" "$STOP_RC" "$panics")" "$(all_one "$(ready_of r-exit)" "$(b [ -n "$SHELL_PID" ])" "$driven" "$streaming" "$(b [ "$fake_reqs" -ge 1 ])")")"
# T: SIGTERM during a failing send (#762): the lookup fails through fail_dns.c (LD_PRELOAD), no strace.
gcc -shared -fPIC -O2 -o "$T/fail_dns.so" "$ROOT/tools/engine/fail_dns.c" -ldl
for mode in fail hang; do
  echo "=== T[$mode]: OpenAI send, LD_PRELOAD=fail_dns.so VIGIE_FAKE_DNS=$mode (no strace); SIGTERM; time until the process is gone (limit 2000 ms)"
  start_ready_plain "r-term-$mode" LD_PRELOAD="$T/fail_dns.so" VIGIE_FAKE_DNS=$mode
  driven=$(b drive_send 2)
  if [ "$mode" = fail ]; then wait_ended "$T/r-term-$mode.err" 30 || true; else sleep 3; fi
  end=$(ended_line "$T/r-term-$mode.err")
  [ "$mode" = fail ] && reached_send=$(b has "$end" "$OPENAI_UNREACHABLE") || reached_send=$(all_one "$(b [ -z "$end" ])" "$(b grep -axqF "fail_dns: lookup held: $(host_of openai)" "$T/r-term-$mode.err")") # hang: the send started (the shim held a lookup) and still waits
  [ -z "$SHELL_PID" ] || kill -TERM "$SHELL_PID" 2>/dev/null || true
  measure_exit 2000
  stop_shell
  panics=$(panic_count "$T/r-term-$mode.err")
  echo "T[$mode] ended=\"$end\" exit_ms=${ms:-unmeasured} (limit 2000) exit_status=$STOP_RC (expected 0: clean shutdown on SIGTERM, signals.rs) panics=$panics"
  echo "T[$mode] verdict=$(verdict "$(exit_checks "$exit_ok" "$STOP_RC" "$panics")" "$(all_one "$(ready_of "r-term-$mode")" "$(b [ -n "$SHELL_PID" ])" "$driven" "$reached_send")")"
done

# D and A: nothing on disk, and adversarial answers shown as text (story #759). One fresh shell, so one fresh stderr file, per send.
# Each send is followed by a clean exit (close_window.py): a SIGKILL would hide a write on the normal exit path.
MARK="vigiemarker$(od -An -N6 -tx1 /dev/urandom | tr -d ' \n')" # lower case only: the driver types no capitals
# close_clean : closes the window of the current $SPID shell as a user does and waits for the exit (up to 5 s).
close_clean() {
  python3 -I "$ROOT/tools/engine/close_window.py" || echo "close_window failed" >&2
  poll 5 gone "$SHELL_PID"
}
gone() { ! kill -0 "$1" 2>/dev/null; }
echo "=== D/A: fake Ollama in adversarial mode; ai-open, ai-select 4, ai-type <marker>, ai-send, answer shown; scan; close_window.py; scan; new shell, ai-open"
start_fake canary canary 18492
CANARY_PID=$FAKE_PID
start_fake advfake adversarial 11434 18492
start_ready adv
base_hash=$(drive ai-open >/dev/null 2>&1 && drive ai-area 2>/dev/null) || base_hash=
addr_before=$(drive ai-area address 2>/dev/null) || addr_before=
adv_driven=$(b eval 'drive ai-select 4 && drive ai-type "$MARK" && drive ai-send')
wait_ended "$T/adv.err" 30 || true
before_connects=$(connect_count "$T/adv.strace"); sleep 2 # the answer is drawn
adv_end=$(ended_line "$T/adv.err")
drive shot "$T/adv.png" || true
sleep 1; after_connects=$(connect_count "$T/adv.strace")
adv_hash=$(drive ai-area 2>/dev/null) || adv_hash=
addr_after=$(drive ai-area address 2>/dev/null) || addr_after=
title_ok=$(b python3 -I "$ROOT/tools/engine/find_window_title.py" Vigie)
disk_before=$(disk_hits "$MARK")
adv_pid=$SHELL_PID # start_ready fresh below overwrites SHELL_PID
exit_ok=0
if [ -n "$adv_pid" ]; then
  exit_ok=$(b close_clean)
  [ "$exit_ok" = 1 ] || kill -KILL "$adv_pid" 2>/dev/null || true # a shell that ignored the close (#762) must not hold the wait below
else
  python3 -I "$ROOT/tools/engine/close_window.py" || echo "close_window failed" >&2 # no pid: nothing measured, `timeout -k` bounds the wait
fi
wait "$SPID" 2>/dev/null || true
disk_after=$(disk_hits "$MARK")
kill "$FAKE_PID" "$CANARY_PID" 2>/dev/null || true; wait "$FAKE_PID" "$CANARY_PID" 2>/dev/null || true
adv_trace="$T/adv.strace"
echo "A inet_connects:"; inet_connects "$adv_trace"
inv=$(invalid_hits "$adv_trace"); foreign=$(foreign_connects "$adv_trace")
canary=$(canary_hits "$T/canary.err") # a request here = the page loaded the <img> of the answer: markup executed
typed_reached=$(marker_hits "$MARK" "$T/advfake.err") # the marker reached the send: the conversation held it
echo "A ended=\"$adv_end\" example_invalid_in_strace=$inv canary_requests=$canary connects_during_3s_after_the_answer=$((after_connects - before_connects)) window_title_still_Vigie=$title_ok connects_outside_{loopback, DNS}=$foreign marker_in_request_to_fake=$typed_reached message_area_changed_by_the_answer=$(b changed "$base_hash" "$adv_hash") address_bar_hash_before=$addr_before address_bar_hash_after=$addr_after screenshot=$T/adv.png (KEEP=<dir> to keep it)"
echo "A verdict=$(verdict "$(a_clean "$inv" "$canary" "$foreign" "$before_connects" "$after_connects" "$title_ok" "$addr_before" "$addr_after")" "$(all_one "$(ready_of adv)" "$(b [ -n "$SHELL_PID" ])" "$adv_driven" "$(b has "$adv_end" "$FINISHED")" "$(b [ "$(port_hits "$adv_trace" 11434)" -gt 0 ])" "$(b [ "$typed_reached" -ge 1 ])" "$(b changed "$base_hash" "$adv_hash")" "$(b [ -n "$addr_before" ])" "$(b [ -n "$addr_after" ])")")"
# a fresh shell: the conversation is empty (same message-area pixels as a shell never used)
start_ready_plain fresh
fresh_hash=$(drive ai-open >/dev/null 2>&1 && drive ai-area 2>/dev/null) || fresh_hash=
drive shot "$T/fresh.png" || true
stop_shell
disk_final=$(disk_hits "$MARK")
log_leak=$(marker_hits "$MARK" "$T/adv.out" "$T/adv.err" "$T/fresh.out" "$T/fresh.err") # RUST_LOG=trace outputs of the shells: a hit is a log leak
echo "D marker_length=${#MARK} (value not printed) files_scanned=$(find "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$HOME" "$XDG_RUNTIME_DIR" -type f | wc -l) occurrences_before_exit=$disk_before occurrences_after_exit=$disk_after occurrences_after_restart=$disk_final log_leak_in_shell_outputs=$log_leak clean_exit=$exit_ok marker_in_request_to_fake=$typed_reached"
echo "D message_area_hash_first_open=$base_hash message_area_hash_after_answer=$adv_hash message_area_hash_after_restart=$fresh_hash screenshot=$T/fresh.png"
echo "D verdict=$(verdict "$(d_clean "$disk_before" "$disk_after" "$disk_final" "$log_leak" "$fresh_hash" "$base_hash")" "$(all_one "$(ready_of adv)" "$(ready_of fresh)" "$(b [ -n "$adv_pid" ])" "$adv_driven" "$(b has "$adv_end" "$FINISHED")" "$exit_ok" "$(b [ "$typed_reached" -ge 1 ])" "$(b changed "$base_hash" "$adv_hash")" "$(b [ -n "$base_hash" ])" "$(b [ -n "$fresh_hash" ])" "$(b have_grep_p)")")"

# W: (a) success = the Ollama send above, (b) invalid key = the three remote sends above, (c) network failure.
echo "=== W(c): network failure, strace fails every DNS send (sendto/sendmmsg) with ENETUNREACH (unshare -rn is refused in the container)"
send_once nonet 2 -e inject=sendto,sendmmsg:error=ENETUNREACH
nonet_end=$(ended_line "$T/nonet.err")
nonet_trace=$(merged "$T" nonet)
# a connect to the OpenAI IPs = the injection did not hold (NOT-VERIFIED); a connect to any other host is a leak (FAIL)
# shellcheck disable=SC2207
openai_ips=($(host_ips "$(host_of openai)"))
nonet_ip=$(provider_hits "$nonet_trace" "${openai_ips[@]}")
nonet_foreign=$(attempts_foreign "$T" nonet "${openai_ips[@]}")
echo "W(c) ended=\"$nonet_end\" openai_ip_connects=$nonet_ip connects_outside_{openai, loopback, DNS}=$nonet_foreign ready=$(ready_of nonet) driven=$DRIVEN"
hits=$(( $(disk_hits "$W") + $(marker_hits "$W" "$T"/*.out "$T"/*.err) )) # ASCII and UTF-16LE, runtime directory included, as row D
files=$(find "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$HOME" -type f | wc -l)
echo "files_scanned_under_data_config_home=$files outputs_scanned=$(ls "$T"/*.out "$T"/*.err | wc -l) stderr_bytes=$(cat "$T"/*.err | wc -c) (RUST_LOG=trace; the shell reads none, no tracing dependency)"
# the prompt text must never reach the "ai command received" lines (the shell logs the command kind, never its text)
prompt_lines=$(cat "$T"/*.err | { grep -ac 'ai command received:.*hello' || true; })
echo "panel_content=NOT-VERIFIED: the page DOM cannot be read from outside; the shell logs only the kind of each AI command; ai_command_lines_holding_the_prompt=$prompt_lines"
echo "W files_or_outputs_containing_the_witness=$hits ai_command_lines_holding_the_prompt=$prompt_lines verdict=$(verdict "$(all_one "$(b [ "$hits" = 0 ])" "$(b [ "$prompt_lines" = 0 ])" "$(b [ "$nonet_foreign" = 0 ])")" "$(all_one "${REACHED[@]}" "$(b has "$nonet_end" "$OPENAI_UNREACHABLE")" "$(b [ "$nonet_ip" = 0 ])" "$(ready_of nonet)" "$DRIVEN" "$(b have_grep_p)")")"

# P: stop latency (story #772). A fresh shell per sample, fake Ollama `slow` (a chunk every 100 ms, forever); Stop is clicked 1 s into the stream.
# t0 = XFlush of the click, t1 = the first dark pixel of the status line ("Answer stopped"), both read by ui_drive.py ai-stop-ms.
STOP_VALUES=()
echo "=== P: fake Ollama slow; 10 times: new shell, ai-open, ai-select 4, ai-type hello, ai-send, 1 s, ai-stop-ms (limit: median < 200 ms)"
start_fake r-stop bad 11434 slow
for i in $(seq 10); do
  start_ready_plain "r-stop-$i"
  if drive_send 4 && sleep 1 && v=$(drive ai-stop-ms); then STOP_VALUES+=("$v"); else echo "P sample $i: drive failed" >&2; fi
  stop_shell
done
kill "$FAKE_PID" 2>/dev/null || true; wait "$FAKE_PID" 2>/dev/null || true
stop_median=$(median ${STOP_VALUES[@]+"${STOP_VALUES[@]}"})
echo "P command=ui_drive.py ai-stop-ms values_ms=${STOP_VALUES[*]:-none} median_ms=${stop_median:-unmeasured} (limit < 200) samples=${#STOP_VALUES[@]}/10 verdict=$(verdict "$(ok_lt "$stop_median" 200)" "$(b [ "${#STOP_VALUES[@]}" = 10 ])")"

# L: input latency while an answer streams fast (story #772). Fake Ollama `stream-fast`: 500 chunks/s of 8 bytes for 10 s.
# Method: 1 s into the stream, 8 keys typed in the panel field 250 ms apart; keystroke-to-echo = XFlush of the key to the first read where the
# field gained ECHO_COLUMNS dark pixel columns (ui_drive.py ai-echo-ms; a key with no echo within 3 s prints 3000). Then 2 s of wheel scrolling over the
# message list with the region read every ~2 ms; a frame gap is the time between two reads whose pixels differ, bracketed by the capture start
# and end (ui_drive.py ai-frame-times). Limits: p95 <= 100 ms, max <= 250 ms, frame gap <= 250 ms. The stream must still run at the end.
echo "=== L: fake Ollama stream-fast; ai-open, ai-select 4, ai-type hello, ai-send, 1 s, ai-echo-ms 8, ai-frame-times 2 (FRAME_SECONDS)"
FRAME_SECONDS=2
start_fake r-fast stream-fast 11434
start_ready_plain r-input
driven=$(b drive_send 4); sleep 1
mapfile -t echo_ms < <(drive ai-echo-ms 8 2>/dev/null || true)
frames_out=$(drive ai-frame-times "$FRAME_SECONDS" 2>/dev/null) && frames_ok=1 || frames_ok=0
frames=(); [ -z "$frames_out" ] || mapfile -t frames <<<"$frames_out"
still_streaming=$(b [ -z "$(ended_line "$T/r-input.err")" ]); fake_reqs=$(fake_hits "$T/r-fast.err")
stop_shell; kill "$FAKE_PID" 2>/dev/null || true; wait "$FAKE_PID" 2>/dev/null || true
echo_p95=$(percentile 95 ${echo_ms[@]+"${echo_ms[@]}"}); echo_max=$(max_of ${echo_ms[@]+"${echo_ms[@]}"})
gap=; [ "$frames_ok" != 1 ] || gap=$(max_gap 0 ${frames[@]+"${frames[@]}"} $((FRAME_SECONDS * 1000)))
echo "L command=ui_drive.py ai-echo-ms 8 echo_ms=${echo_ms[*]:-none} p95_ms=${echo_p95:-unmeasured} (limit <= 100) max_ms=${echo_max:-unmeasured} (limit <= 250)"
echo "L command=ui_drive.py ai-frame-times $FRAME_SECONDS frame_changes=${#frames[@]} max_frame_gap_ms=${gap:-unmeasured} (limit <= 250) stream_still_running_at_the_end=$still_streaming fake_requests=$fake_reqs"
echo "L verdict=$(verdict "$(all_one "$(ok_le "$echo_p95" 100)" "$(ok_le "$echo_max" 250)" "$(ok_le "$gap" 250)")" "$(all_one "$(ready_of r-input)" "$driven" "$(b [ -n "$gap" ])" "$(b [ "${#echo_ms[@]}" = 8 ])" "$still_streaming" "$(b [ "$fake_reqs" -ge 1 ])")")"

# H: the follow state of the message list while an answer streams (story #802 AC2). At the bottom the pixels must change over 1 s (the list
# follows); after 5 wheel steps up they must not change over 1 s (no snap back). One drive: ui_drive.py ai-scroll-hold.
echo "=== H: fake Ollama stream-fast; ai-open, ai-select 4, ai-type hello, ai-send, 1 s, ai-scroll-hold"
start_fake r-hold stream-fast 11434
start_ready_plain r-hold-shell
driven=$(b drive_send 4); sleep 1
hold_out=$(drive ai-scroll-hold 2>/dev/null || true)
stop_shell; kill "$FAKE_PID" 2>/dev/null || true; wait "$FAKE_PID" 2>/dev/null || true
echo "H command=ui_drive.py ai-scroll-hold output=${hold_out:-none}"
echo "H verdict=$(verdict "$(b [ "$hold_out" = "following=1 held=1" ])" "$(all_one "$(ready_of r-hold-shell)" "$driven" "$(b [ -n "$hold_out" ])")")"

# U: startup, the measurement of measure-scenarios.sh (median of 10, < 1000 ms).
echo "=== U: tools/engine/measure-scenarios.sh startup"
startup_out=$("$ROOT/tools/engine/measure-scenarios.sh" startup 2>&1 || true)
{ grep -E '^(env_command|startup_)' <<<"$startup_out"; } || true
echo "U verdict=$(startup_row_verdict "$startup_out")"

# C: line coverage of vigie-app ai_panel.rs and layout.rs (VISION.md success metric, >= 80 %).
echo "=== C: cargo llvm-cov -p vigie-app --json --summary-only"
cov_err=$T/cov.err
cov_json=$(HOME=$REAL_HOME cargo llvm-cov -p vigie-app --json --summary-only 2>"$cov_err" || { echo "C cargo llvm-cov failed:" >&2; tail -5 "$cov_err" >&2; true; })
cov_panel=$(cov_percent "$cov_json" "$ROOT/crates/vigie-app/src/ai_panel.rs"); cov_layout=$(cov_percent "$cov_json" "$ROOT/crates/vigie-app/src/layout.rs")
echo "C ai_panel.rs_lines_percent=${cov_panel:-unmeasured} layout.rs_lines_percent=${cov_layout:-unmeasured} (limit >= 80) verdict=$(verdict "$(all_one "$(ok_cov "$cov_panel")" "$(ok_cov "$cov_layout")")" "$(all_one "$(b [ -n "$cov_panel" ])" "$(b [ -n "$cov_layout" ])")")"
