#!/usr/bin/env bash
# AI panel seen by assistive technology, real WebKitGTK under Xvfb (story #721), read over AT-SPI with atspi_ai_panel.py:
#   S1 a fake provider streams 200 chunks              -> events of the status line <= 2 for the send; raw counts of the streaming container
#   S2 every control of the panel (provider, conversation, field, Send, Stop, New conversation, Open AI keys) has a role and a name
#   S3 a send is stopped after 1 s (Stop clicked)       -> events of the status line <= 2 for the send
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, python3-pyatspi, at-spi2-core (the accessibility bus).
# Every row prints the raw counts and PASS, FAIL, NOT-VERIFIED (a row whose precondition did not hold is never PASS)
# or NO-EVENT (measured absence: the text changed, the listener ran, 0 events; exit 0).
# Sourced by ai-panel-atspi_test.sh: only the helpers below run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

# events_of <listener output> <where> [<type prefix>] : number of events counted at <where> (status|stream|other), whose type starts with the prefix.
events_of() { awk -v w="$2" -v p="${3:-}" '$1 == "EVENTS" && $2 == w && (p == "" || index($3, p) == 1) { n += $4 } END { print n + 0 }' <<<"$1"; }
# listened <listener output> : the listener ran to its end (it prints TOTAL last) and saw something.
listened() { awk '$1 == "TOTAL" && $2 > 0 { ok = 1 } END { exit !ok }' <<<"$1"; }

# announced <chunk text-changed events> <listener output> <driven 0|1> : yes (>= 100 events), no-event (measured: 0 events, listener ran, drive ok), else unknown.
announced() { if [ "$1" -ge 100 ]; then echo yes; elif [ "$1" = 0 ] && [ "$3" = 1 ] && listened "$2"; then echo no-event; else echo unknown; fi; }
# reach <text before> <text after> <events> <listener output> <precondition 0|1> : 1 events seen, 2 the text changed and the listener ran but saw 0 events (NO-EVENT), 0 otherwise.
reach() {
  if [ "$5" != 1 ] || ! listened "$4" || [ "$1" = "$2" ]; then echo 0
  elif [ "$3" -gt 0 ]; then echo 1
  else echo 2; fi
}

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
temp_home
mkdir -p "$XDG_CONFIG_HOME/vigie"
cat >"$XDG_CONFIG_HOME/vigie/config.toml" <<'TOML'
[ai.ollama]
model = "llama-atspi"
endpoint = "http://127.0.0.1:11434"
TOML
FAILED=0
LABEL=
atspi() { python3 -I "$ROOT/tools/engine/atspi_ai_panel.py" "$@"; }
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
python3 -I "$ROOT/tools/engine/fake_llm_server.py" stream-fast 11434 200 0.01 "abcdefgh " >"$T/fake.out" 2>"$T/fake.err" &
poll 10 grep -q READY "$T/fake.out" || { echo "fake provider not ready: $(cat "$T/fake.err")" >&2; exit 1; }
python3 -I "$ROOT/tools/engine/fake_llm_server.py" bad 11435 slow >"$T/slow.out" 2>"$T/slow.err" &
poll 10 grep -q READY "$T/slow.out" || { echo "slow fake provider not ready: $(cat "$T/slow.err")" >&2; exit 1; }

echo "=== S1: 200 chunks streamed, events of the status line"
start s1
ok=1
drive ai-open && drive ai-select 4 && drive ai-type hello || ok=0
before=$(atspi status) || before="STATUS "
out=$(listen_during 6 drive ai-send) || ok=0
[ "$(awk '$1 == "DRIVEN" { print $2 }' <<<"$out")" = 1 ] || ok=0
wait_ended "$T/$LABEL.err" 5 && category_is "$(ended_line "$T/$LABEL.err")" Done && done_=1 || done_=0
text=$(atspi status) || text="STATUS "
status=$(events_of "$out" status); stream=$(events_of "$out" stream); stream_text=$(events_of "$out" stream text-changed)
busy=$(awk '$1 == "BUSY" { print $2 }' <<<"$out")
echo "$out" | sed 's/^/  /'
row S1 "$([ "$status" -le 2 ] && echo 1 || echo 0)" "$(reach "$before" "$text" "$status" "$out" "$([ "$ok" = 1 ] && [ "$done_" = 1 ] && echo 1 || echo 0)")" "driven=$ok send_ended=$done_ status_line_events=$status status_children_added=$(events_of "$out" status children-changed:add) (want <= 2; 0 with a changed text is NO-EVENT: the engine sends none) stream_events=$stream stream_text_changed=$stream_text chunks=200 status_text_before=\"${before#STATUS }\" status_text_after=\"${text#STATUS }\" busy_state_seen=${busy:-unknown} per_chunk_announcements=$(announced "$stream_text" "$out" "$([ "$ok" = 1 ] && [ "$done_" = 1 ] && echo 1 || echo 0)")"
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
row S3 "$([ "$status" -le 2 ] && echo 1 || echo 0)" "$(reach "$before" "$text" "$status" "$out" "$([ "$ok" = 1 ] && [ "$text" = "STATUS Answer stopped" ] && echo 1 || echo 0)")" "driven=$ok status_line_events=$status status_children_added=$(events_of "$out" status children-changed:add) (want <= 2; 0 with a changed text is NO-EVENT: the engine sends none) stream_events=$stream status_text_before=\"${before#STATUS }\" status_text_after=\"${text#STATUS }\" (want \"Answer stopped\")"
stop

exit "$FAILED"
