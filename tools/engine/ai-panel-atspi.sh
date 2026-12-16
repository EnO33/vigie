#!/usr/bin/env bash
# AI panel seen by assistive technology, real WebKitGTK under Xvfb (story #721), read over AT-SPI with atspi_ai_panel.py:
#   S1 a fake provider streams 200 chunks              -> events of the status line <= 2 for the send; raw counts of the streaming container
#   S2 every control of the panel (provider, conversation, field, Send, Stop, New conversation, Open AI keys) has a role and a name
#   S3 a send is stopped after 1 s (Stop clicked)       -> events of the status line <= 2 for the send
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, python3-pyatspi, at-spi2-core (the accessibility bus).
# Every row prints the raw counts and PASS, FAIL or NOT-VERIFIED (a row whose precondition did not hold is never PASS).
# Sourced by ai-panel-atspi_test.sh: only the helpers below run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

# events_of <listener output> <where> [<type prefix>] : number of events counted at <where> (status|stream|other), whose type starts with the prefix.
events_of() { awk -v w="$2" -v p="${3:-}" '$1 == "EVENTS" && $2 == w && (p == "" || index($3, p) == 1) { n += $4 } END { print n + 0 }' <<<"$1"; }
# row <name> <ok 0|1> <reached 0|1> <detail> : prints the verdict; a violated check is FAIL whatever `reached` says.
row() {
  local v=PASS
  if [ "$2" != 1 ]; then v=FAIL; elif [ "$3" != 1 ]; then v=NOT-VERIFIED; fi
  echo "$1 $4 verdict=$v"
  [ "$v" = PASS ] || FAILED=1
}
# listened <listener output> : the listener ran to its end (it prints TOTAL last) and saw something.
listened() { awk '$1 == "TOTAL" && $2 > 0 { ok = 1 } END { exit !ok }' <<<"$1"; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/ai-panel-atspi.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
if [ "${1:-}" != --inner ]; then
  [ -x "$BIN" ] || { echo "missing $BIN: cargo build --release -p vigie-shell" >&2; exit 1; }
  # 24-bit screen: the driver reads BGRX pixels; the positions of ui_drive.py are measured on an 800x600 window
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- "$SELF" --inner
fi
T=$(mktemp -d)
cleanup() {
  local p
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  rm -rf "$T"
}
trap cleanup EXIT
mkdir -p "$T"/{home,data,config,run}; chmod 700 "$T/run"
export HOME="$T/home" XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" XDG_RUNTIME_DIR="$T/run"
mkdir -p "$XDG_CONFIG_HOME/vigie"
cat >"$XDG_CONFIG_HOME/vigie/config.toml" <<'TOML'
[ai.ollama]
model = "llama-atspi"
endpoint = "http://127.0.0.1:11434"
TOML
FAILED=0
LABEL=
drive() { VIGIE_SHELL_ERR="$T/$LABEL.err" python3 -I "$ROOT/tools/engine/ui_drive.py" "$@"; }
atspi() { python3 -I "$ROOT/tools/engine/atspi_ai_panel.py" "$@"; }
start() {
  LABEL=$1
  RUST_BACKTRACE=1 timeout -k 5 120 "$BIN" --ready-marker >"$T/$LABEL.out" 2>"$T/$LABEL.err" &
  SPID=$!
  poll 30 is_ready "$LABEL" || { echo "shell not ready within 30 s: $LABEL" >&2; return 1; }
}
stop() { pkill -KILL -P "$SPID" 2>/dev/null || true; wait "$SPID" 2>/dev/null || true; }
# listen_during <seconds> <cmd...> : starts the listener, runs the command once it is registered, prints the listener output then `DRIVEN <0|1>`.
listen_during() {
  local secs=$1; shift
  atspi listen "$secs" >"$T/listen.out" 2>"$T/listen.err" &
  local lp=$! driven
  poll 10 grep -q LISTENING "$T/listen.out" || { echo "listener not ready: $(cat "$T/listen.err")" >&2; return 1; }
  # DRIVEN tells the caller whether the command itself worked (this runs in a subshell: a variable would be lost)
  if "$@"; then driven=1; else driven=0; fi
  wait "$lp" || true
  [ -z "${ATSPI_DEBUG:-}" ] || cat "$T/listen.err" >&2
  cat "$T/listen.out"
  echo "DRIVEN $driven"
}
python3 -I "$ROOT/tools/engine/fake_llm_server.py" chunks200 11434 >"$T/fake.out" 2>"$T/fake.err" &
poll 10 grep -q READY "$T/fake.out" || { echo "fake provider not ready: $(cat "$T/fake.err")" >&2; exit 1; }
python3 -I "$ROOT/tools/engine/fake_llm_server.py" bad 11435 slow >"$T/slow.out" 2>"$T/slow.err" &
poll 10 grep -q READY "$T/slow.out" || { echo "slow fake provider not ready: $(cat "$T/slow.err")" >&2; exit 1; }
ended() { grep -aq "^vigie-shell : ai send 1 (Ollama) ended: Done" "$T/$LABEL.err"; }

echo "=== S1: 200 chunks streamed, events of the status line"
start s1
ok=1
drive ai-open && drive ai-select 4 && drive ai-type hello || ok=0
before=$(atspi status) || before="STATUS "
out=$(listen_during 6 drive ai-send) || ok=0
[ "$(awk '$1 == "DRIVEN" { print $2 }' <<<"$out")" = 1 ] || ok=0
poll 5 ended && done_=1 || done_=0
text=$(atspi status) || text="STATUS "
status=$(events_of "$out" status); stream=$(events_of "$out" stream); stream_text=$(events_of "$out" stream text-changed)
busy=$(awk '$1 == "BUSY" { print $2 }' <<<"$out")
echo "$out" | sed 's/^/  /'
row S1 "$([ "$status" -le 2 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$done_" = 1 ] && [ "$text" != "$before" ] && [ "$status" -gt 0 ] && listened "$out" && echo 1 || echo 0)" "driven=$ok send_ended=$done_ status_line_events=$status (want <= 2, and > 0: else the listener does not see the line) stream_events=$stream stream_text_changed=$stream_text chunks=200 status_text_before=\"${before#STATUS }\" status_text_after=\"${text#STATUS }\" busy_state_seen=${busy:-unknown} per_chunk_announcements=$([ "$stream_text" -ge 100 ] && echo yes || echo unknown) (0 text-changed while the text grew is a blind listener, never \"no\")"
stop

echo "=== S2: every control has a role and a name"
start s2
ok=1
drive ai-open || ok=0
tree=$(atspi tree) || ok=0
# Open AI keys shows once a provider without a key is selected: OpenAI is the second one.
drive ai-select 2 || ok=0
sleep 1
tree_keys=$(atspi tree) || ok=0
echo "$tree_keys" | sed 's/^/  /'
missing=$(grep -c '^MISSING' <<<"$tree_keys" || true)
found=$(grep -c '^CONTROL' <<<"$tree_keys" || true)
row S2 "$([ "$missing" = 0 ] && echo 1 || echo 0)" "$ok" "driven=$ok controls_found=$found (want 7) missing=$missing (want 0) controls_before_keys_button=$(grep -c '^CONTROL' <<<"$tree" || true)"
stop

echo "=== S3: send stopped after 1 s, events of the status line"
sed -i 's/11434/11435/' "$XDG_CONFIG_HOME/vigie/config.toml"
start s3
ok=1
drive ai-open && drive ai-select 4 && drive ai-type hello || ok=0
before=$(atspi status) || before="STATUS "
stop_after() { drive ai-send && sleep 1 && drive ai-stop-ms >/dev/null; }
out=$(listen_during 6 stop_after) || ok=0
[ "$(awk '$1 == "DRIVEN" { print $2 }' <<<"$out")" = 1 ] || ok=0
text=$(atspi status) || text="STATUS "
status=$(events_of "$out" status); stream=$(events_of "$out" stream)
echo "$out" | sed 's/^/  /'
row S3 "$([ "$status" -le 2 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$text" = "STATUS Answer stopped" ] && [ "$text" != "$before" ] && [ "$status" -gt 0 ] && listened "$out" && echo 1 || echo 0)" "driven=$ok status_line_events=$status (want <= 2, and > 0: else the listener does not see the line) stream_events=$stream status_text_before=\"${before#STATUS }\" status_text_after=\"${text#STATUS }\" (want \"Answer stopped\")"
stop

exit "$FAILED"
