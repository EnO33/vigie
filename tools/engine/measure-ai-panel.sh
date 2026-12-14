#!/usr/bin/env bash
# Privacy measurements of the AI panel driven as the user does (epic #704, story #718; method of #243):
#   I  idle: panel open, provider selected, pages browsed for 60 s, no send  -> 0 provider connects, 0 Ollama connects, 0 DNS names
#   S  one send per provider: only that provider's host (Ollama: loopback only)
#   W  witness key: 0 occurrences in stdout/stderr (RUST_LOG=trace) and in the data, config and HOME files, on a successful
#      send, an invalid key (the real host answers 401) and a network failure
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, gnome-keyring-daemon, secret-tool, busctl,
# strace, python3, getent. Every row prints its command, raw values and PASS, FAIL or NOT-VERIFIED (a row whose send never
# reached the point it is about is never PASS). Sourced by measure-ai-panel_test.sh: only the helpers below run then.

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
# try_twice <label> <restart> <attempt…> : runs the attempt; when it fails, says so, runs <restart> (a fresh shell: the panel state
# of a failed drive is unknown) and runs the attempt once more. Fails when the second attempt fails: the caller says NOT-VERIFIED.
try_twice() {
  local label=$1 restart=$2; shift 2
  "$@" && return 0
  echo "retry: drive failed once for $label, restarting the shell and driving again" >&2
  "$restart" && "$@"
}
# keep_try1 <dir> <label> : sets the files of a failed first attempt aside (<label>-try1.*) before the retry truncates them:
# their connects and output still count (the W glob `*.out *.err` sees them), a retry never erases evidence.
keep_try1() { local e; for e in strace out err; do [ ! -e "$1/$2.$e" ] || mv "$1/$2.$e" "$1/$2-try1.$e"; done; }
# merged <dir> <label> : prints the path of a strace holding both attempts of the label (first attempt first).
merged() { cat "$1/$2-try1.strace" "$1/$2.strace" 2>/dev/null >"$1/$2.merged" || true; echo "$1/$2.merged"; }
# ended_for <shell stderr> <provider name> : the last end-of-send line names that provider (a list left on another one fails).
ended_for() { has "$(ended_line "$1")" "($2)"; }
# has <text> <needle> : the text contains the needle (literal).
has() { [[ $1 == *"$2"* ]]; }
# b <command…> : 1 when the command succeeds, else 0.
b() { "$@" && echo 1 || echo 0; }
# all_one <values…> : 1 when every value is 1 and there is at least one.
all_one() { local v; [ $# -gt 0 ] || { echo 0; return; }; for v in "$@"; do [ "$v" = 1 ] || { echo 0; return; }; done; echo 1; }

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
export HOME="$T/home" XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" XDG_RUNTIME_DIR="$T/run"
mkdir -p "$XDG_CONFIG_HOME/vigie"
write_config
keyring_start_unlocked "$PASSWORD" || exit 1
PROVIDERS=(anthropic openai mistral ollama) # the order of the panel's list: `ai-select N` is the Nth
drive() { python3 -I "$ROOT/tools/engine/ui_drive.py" "$@"; }
# start_shell <label> [strace options…] : the shell under strace and `timeout` (the safety net), RUST_LOG=trace.
start_shell() {
  local label=$1; shift
  RUST_LOG=trace RUST_BACKTRACE=1 "${STRACE[@]}" "$@" -o "$T/$label.strace" timeout 150 "$BIN" --ready-marker >"$T/$label.out" 2>"$T/$label.err" &
  SPID=$!
}
# stop_shell : SIGKILL to the shell (child of `timeout`, itself child of strace), then wait for strace. Not SIGTERM: under the
# injected DNS failure of W(c) the shell was measured still running 8 minutes after a SIGTERM (cause not investigated).
stop_shell() {
  local tm; tm=$(pgrep -P "$SPID" -x timeout || true)
  # shellcheck disable=SC2046
  [ -z "$tm" ] || kill -KILL $(pgrep -P "$tm" || true) 2>/dev/null || true
  wait "$SPID" || true
}
drive_idle() { drive ai-open && drive ai-select 1; }
drive_send() { drive ai-open && drive ai-select "$1" && drive ai-type hello && drive ai-send; }
restart_shell() { stop_shell; keep_try1 "$T" "$LABEL"; start_shell "$LABEL" ${STRACE_ARGS[@]+"${STRACE_ARGS[@]}"}; wait_ready "$LABEL"; }
# send_attempt <provider index> : one full drive; fails when no send ends or when it ends on another provider than the one picked.
send_attempt() { drive_send "$1" && wait_ended "$T/$LABEL.err" 30 && ended_for "$T/$LABEL.err" "${NAMES[$(($1 - 1))]}"; }
# send_once <label> <provider index> [strace options…] : opens the panel, picks the provider, types, sends, waits for the end.
# DRIVEN=1 when the drive succeeded (after at most one retry), else 0.
send_once() {
  LABEL=$1; local idx=$2; shift 2
  STRACE_ARGS=("$@")
  start_shell "$LABEL" "$@"
  wait_ready "$LABEL" || echo "shell not ready within 30 s: $LABEL" >&2
  DRIVEN=1; try_twice "$LABEL" restart_shell send_attempt "$idx" || { DRIVEN=0; echo "driver failed twice: $LABEL" >&2; }
  drive shot "$T/$LABEL.png" || true # the end state of the panel, kept with KEEP=<dir>
  stop_shell
}
is_ready() { grep -qxF VIGIE_SPIKE_READY "$T/$1.out"; }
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
start_shell idle
wait_ready idle || echo "shell not ready within 30 s: idle" >&2
LABEL=idle STRACE_ARGS=()
opened=0; try_twice idle restart_shell drive_idle && opened=1 || echo "driver failed twice: idle" >&2 # exit 0 = the state checks of ui_drive.py passed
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
  send_once "send-$p" $((i + 1))
  trace=$(merged "$T" "send-$p")
  inet_connects "$trace"
  end=$(ended_line "$T/send-$p.err"); ollama=$(port_hits "$trace" 11434)
  if [ "$p" = ollama ]; then
    allowed=(); fake=$(fake_hits "$T/ollama.err")
    reached=$(all_one "$(b [ "$fake" -gt 0 ])" "$(b [ "$ollama" -gt 0 ])" "$(b has "$end" "$FINISHED")")
    clean=1; extra=" fake_ollama_requests=$fake"
  else
    # shellcheck disable=SC2207
    allowed=($(host_ips "$(host_of "$p")"))
    # only a provider answer (the real 401) proves the key was sent: a connect alone may be cut mid-handshake
    reached=$(all_one "$(b provider_answered "$end")" "$(b has "$end" "(${NAMES[$i]})")")
    clean=$(b [ "$ollama" = 0 ]); extra=""
  fi
  reached=$(all_one "$reached" "$(ready_of "send-$p")" "$DRIVEN")
  REACHED+=("$reached")
  f=$(foreign_connects "$trace" ${allowed[@]+"${allowed[@]}"})
  echo "S[$p] ended=\"$end\" ollama_connects=$ollama$extra connects_outside_{its host, loopback, DNS}=$f verdict=$(verdict "$(all_one "$(b [ "$f" = 0 ])" "$clean")" "$reached")"
done

# W: (a) success = the Ollama send above, (b) invalid key = the three remote sends above, (c) network failure.
echo "=== W(c): network failure, strace fails every DNS send (sendto/sendmmsg) with ENETUNREACH (unshare -rn is refused in the container)"
send_once nonet 2 -e inject=sendto,sendmmsg:error=ENETUNREACH
nonet_end=$(ended_line "$T/nonet.err")
nonet_trace=$(merged "$T" nonet)
# a connect to the OpenAI IPs = the injection did not hold (NOT-VERIFIED); a connect to any other host is a leak (FAIL)
# shellcheck disable=SC2207
openai_ips=($(host_ips "$(host_of openai)"))
nonet_ip=$(provider_hits "$nonet_trace" "${openai_ips[@]}")
nonet_foreign=$(foreign_connects "$nonet_trace" "${openai_ips[@]}")
echo "W(c) ended=\"$nonet_end\" openai_ip_connects=$nonet_ip connects_outside_{openai, loopback, DNS}=$nonet_foreign ready=$(ready_of nonet) driven=$DRIVEN"
hits=$(grep -rlaF "$W" "$T"/*.out "$T"/*.err "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$HOME" 2>/dev/null | grep -vc '^$' || true)
files=$(find "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$HOME" -type f | wc -l)
echo "files_scanned_under_data_config_home=$files outputs_scanned=$(ls "$T"/*.out "$T"/*.err | wc -l) stderr_bytes=$(cat "$T"/*.err | wc -c) (RUST_LOG=trace; the shell reads none, no tracing dependency)"
echo "panel_content=NOT-VERIFIED: the shell logs no IPC message and the page DOM cannot be read from outside; the panel is only ever pixels to this driver"
echo "W files_or_outputs_containing_the_witness=$hits verdict=$(verdict "$(all_one "$(b [ "$hits" = 0 ])" "$(b [ "$nonet_foreign" = 0 ])")" "$(all_one "${REACHED[@]}" "$(b has "$nonet_end" "$OPENAI_UNREACHABLE")" "$(b [ "$nonet_ip" = 0 ])" "$(ready_of nonet)" "$DRIVEN")")"
