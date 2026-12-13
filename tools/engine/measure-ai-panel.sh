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

# ollama_hits <strace> : connects to the Ollama port (11434) of the loopback.
ollama_hits() { { grep 'connect(' "$1" | grep -c 'htons(11434)'; } || true; }
# fake_hits <fake stderr> : requests the fake Ollama received.
fake_hits() { { grep -ac 'fake-ollama request' "$1"; } || true; }
# injected <strace> : syscalls that failed with the injected ENETUNREACH.
injected() { { grep -c 'ENETUNREACH' "$1"; } || true; }
# driven <marker> : 1 when the driver reached the end of an action (ui_drive.py writes $VIGIE_DRIVE_OK), else 0.
driven() { [ -e "$1" ] && echo 1 || echo 0; }
# all_one <values…> : 1 when every value is 1 and there is at least one.
all_one() { local v; [ $# -gt 0 ] || { echo 0; return; }; for v in "$@"; do [ "$v" = 1 ] || { echo 0; return; }; done; echo 1; }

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
cat >"$XDG_CONFIG_HOME/vigie/config.toml" <<'TOML'
[ai.anthropic]
model = "claude-measure"
[ai.openai]
model = "gpt-measure"
[ai.mistral]
model = "mistral-measure"
[ai.ollama]
model = "llama-measure"
endpoint = "http://127.0.0.1:11434"
TOML
keyring_start_unlocked "$PASSWORD" || exit 1
STRACE=(strace -f -qq -s 256 -e trace=connect,sendto,sendmsg,sendmmsg)
PROVIDERS=(anthropic openai mistral ollama) # the order of the panel's list: `ai-select N` is the Nth
drive() { VIGIE_DRIVE_OK="$T/driven" python3 -I "$ROOT/tools/engine/ui_drive.py" "$@"; }
# start_shell <label> [strace options…] : the shell under strace and `timeout` (the safety net), RUST_LOG=trace.
start_shell() {
  local label=$1; shift
  rm -f "$T/driven"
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
# send_once <label> <provider index> [strace options…] : opens the panel, picks the provider, types, sends, waits for the end.
send_once() {
  local label=$1 idx=$2; shift 2
  start_shell "$label" "$@"
  drive ai-open && drive ai-select "$idx" && drive ai-type hello && drive ai-send && drive ai-wait 30 || echo "driver failed: $label" >&2
  drive shot "$T/$label.png" || true # the end state of the panel, kept with KEEP=<dir>
  stop_shell
}
ready_of() { grep -qxF VIGIE_SPIKE_READY "$T/$1.out" && echo 1 || echo 0; }

provenance Cargo.lock "$0"
ALL_IPS=$(for p in anthropic openai mistral; do host_ips "$(host_of "$p")"; done)
echo "provider_ips=$ALL_IPS"

# I: idle. The panel is opened by its button, a provider is selected, local pages are browsed; nothing is sent.
store3
python3 -I -m http.server 18090 --bind 127.0.0.1 --directory "$T/www" >/dev/null 2>&1 &
echo ok >"$T/www/a.html"
echo "=== I: ${STRACE[*]} -o idle.strace $BIN --ready-marker; ai-open, ai-select 1 (Anthropic), then search 127.0.0.1:18090/a.html every 5 s for 60 s"
start_shell idle
drive ai-open && drive ai-select 1 || echo "driver failed: idle" >&2
end=$((SECONDS + 60))
while [ "$SECONDS" -lt "$end" ]; do drive search 127.0.0.1:18090/a.html || true; sleep 5; done
stop_shell
pages=$({ grep 'connect(' "$T/idle.strace" | grep -c 'htons(18090)'; } || true) # the shell's own connects to the local page server
echo "inet_connects:"; inet_connects "$T/idle.strace"
h=$(provider_hits "$T/idle.strace" $ALL_IPS); d=$(dns_hits "$T/idle.strace"); o=$(ollama_hits "$T/idle.strace")
echo "I ready=$(ready_of idle) driven=$(driven "$T/driven") local_page_connects=$pages provider_ip_connects=$h ollama_connects=$o dns_lookups_naming_a_provider=$d verdict=$(verdict "$([ "$h$o$d" = 000 ] && echo 1 || echo 0)" "$(all_one "$(ready_of idle)" "$(driven "$T/driven")" "$([ "$pages" -gt 0 ] && echo 1 || echo 0)")")"

# S: one send per provider, the witness stored as the key (remote hosts answer 401).
W="sk-vigie-witness-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')"
echo "witness_length=${#W} (value not printed)"
clear3
for p in anthropic openai mistral; do printf '%s' "$W" | secret-tool store --label="vigie $p" service vigie username "$p"; done
start_fake ollama ollama 11434
REACHED=()
for i in 0 1 2 3; do
  p=${PROVIDERS[$i]}
  echo "=== S[$p]: ${STRACE[*]} -o send-$p.strace $BIN; ai-open, ai-select $((i + 1)), ai-type hello, ai-send, ai-wait"
  send_once "send-$p" $((i + 1))
  inet_connects "$T/send-$p.strace"
  if [ "$p" = ollama ]; then
    allowed=(); reached=$([ "$(fake_hits "$T/ollama.err")" -gt 0 ] && [ "$(ollama_hits "$T/send-$p.strace")" -gt 0 ] && echo 1 || echo 0)
  else
    # shellcheck disable=SC2207
    allowed=($(host_ips "$(host_of "$p")"))
    # the request left the machine only if a connect to the provider's own address shows
    reached=$([ "$(provider_hits "$T/send-$p.strace" "${allowed[@]}")" -gt 0 ] && echo 1 || echo 0)
  fi
  REACHED+=("$reached")
  f=$(foreign_connects "$T/send-$p.strace" ${allowed[@]+"${allowed[@]}"})
  echo "S[$p] driven=$(driven "$T/driven") fake_ollama_requests=$(fake_hits "$T/ollama.err") connects_outside_{its host, loopback, DNS}=$f verdict=$(verdict "$([ "$f" = 0 ] && echo 1 || echo 0)" "$reached")"
done

# W: (a) success = the Ollama send above, (b) invalid key = the three remote sends above, (c) network failure.
echo "=== W(c): network failure, strace fails every DNS send (sendto/sendmmsg) with ENETUNREACH (unshare -rn is refused in the container)"
send_once nonet 2 -e inject=sendto,sendmmsg:error=ENETUNREACH
echo "enetunreach_injected=$(injected "$T/nonet.strace") provider_ip_connects=$(provider_hits "$T/nonet.strace" $ALL_IPS)"
hits=$(grep -rlaF "$W" "$T"/*.out "$T"/*.err "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$HOME" 2>/dev/null | grep -vc '^$' || true)
files=$(find "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$HOME" -type f | wc -l)
echo "files_scanned_under_data_config_home=$files outputs_scanned=$(ls "$T"/*.out "$T"/*.err | wc -l) stderr_bytes=$(cat "$T"/*.err | wc -c) (RUST_LOG=trace; the shell reads none, no tracing dependency)"
echo "panel_content=NOT-VERIFIED: the shell logs no IPC message and the page DOM cannot be read from outside; the panel is only ever pixels to this driver"
echo "W files_or_outputs_containing_the_witness=$hits verdict=$(verdict "$([ "$hits" = 0 ] && echo 1 || echo 0)" "$(all_one "${REACHED[@]}" "$([ "$(injected "$T/nonet.strace")" -gt 0 ] && echo 1 || echo 0)")")"
