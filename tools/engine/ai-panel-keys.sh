#!/usr/bin/env bash
# Keyboard scenarios of the AI panel in real WebKit under Xvfb (story #765, AC5), driven with XTest keys as a keyboard user does:
#   K1 Enter pressed twice in the field            -> exactly one `ai command received: send` line
#   K2 chord (Ctrl+Shift+A) while the page loads   -> once loaded, typed keys land in the message field
#   K3 rebuild (web process killed) with panel open -> the replayed panel does not take the focus (keys do not reach the field)
#   K4 Enter held on Close (server auto-repeat)    -> the panel closes once and does not reopen (without the repeat guard: open_lines=2)
#   K5 Send clicked, then Escape (send in flight)   -> exactly one `ai command received: stop` line
#   K6 panel closed with the keyboard (Close + Enter) -> the focus is on `#ai-open`: one more Enter reopens the panel
# Limit: XTest cannot drive an IME composition, so the composition guard stays covered by the source guards only.
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, gnome-keyring-daemon, secret-tool, python3.
# Every row prints the raw values and PASS, FAIL or NOT-VERIFIED (a row whose precondition did not hold is never PASS).
# Sourced by ai-panel-keys_test.sh: only the helpers below run then.

# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/poll.sh"

# lines <file> <token> : number of `ai command received: <token>` lines of the shell stderr.
lines() { local n; n=$(grep -ac "^vigie-shell : ai command received: $2\$" "$1" 2>/dev/null || true); echo "${n:-0}"; }
# row <name> <ok 0|1> <reached 0|1> <detail> : prints the verdict; a violated check is FAIL whatever `reached` says.
row() {
  local v=PASS
  if [ "$2" != 1 ]; then v=FAIL; elif [ "$3" != 1 ]; then v=NOT-VERIFIED; fi
  echo "$1 $4 verdict=$v"
  [ "$v" = PASS ] || FAILED=1
}

# replaced_pid <old pids> <new pids> : prints the highest new pid when it was not in the old list; nothing otherwise.
# Known limit: a page-view process that starts in the window also has a fresh highest pid and counts as a replacement
# (accepted: K3 loads no page, so none starts).
replaced_pid() {
  local top
  top=$(sort -n <<<"$2" | tail -n1)
  [ -n "$top" ] || return 0
  grep -qxF "$top" <<<"$1" || echo "$top"
}

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/ai-panel-keys.sh"
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
PASSWORD=throwaway-password
if [ "${1:-}" != --inner ]; then
  [ -x "$BIN" ] || { echo "missing $BIN: cargo build --release -p vigie-shell" >&2; exit 1; }
  # 24-bit screen: the driver reads BGRX pixels; the positions of ui_drive.py are measured on an 800x600 window
  exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- "$SELF" --inner
fi
source tools/engine/measure-shell.sh
T=$(mktemp -d)
PRE_PIDS=$(keyring_snapshot)
cleanup() {
  local p
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  keyring_kill_since "$PRE_PIDS"
  rm -rf "$T"
}
trap cleanup EXIT
mkdir -p "$T"/{home,data,config,run}; chmod 700 "$T/run"
export HOME="$T/home" XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" XDG_RUNTIME_DIR="$T/run"
mkdir -p "$XDG_CONFIG_HOME/vigie"
cat >"$XDG_CONFIG_HOME/vigie/config.toml" <<'TOML'
[ai.ollama]
model = "llama-keys"
endpoint = "http://127.0.0.1:11434"
TOML
keyring_start_unlocked "$PASSWORD" || exit 1
FAILED=0
LABEL=
drive() { VIGIE_SHELL_ERR="$T/$LABEL.err" python3 -I "$ROOT/tools/engine/ui_drive.py" "$@"; }
is_ready() { grep -qxF VIGIE_SPIKE_READY "$T/$LABEL.out"; }
# start <label> : a fresh shell; returns when it printed the ready marker (the view exists, the interface page may still be loading).
start() {
  LABEL=$1
  RUST_BACKTRACE=1 timeout -k 5 120 "$BIN" --ready-marker >"$T/$LABEL.out" 2>"$T/$LABEL.err" &
  SPID=$!
  poll 30 is_ready || { echo "shell not ready within 30 s: $LABEL" >&2; return 1; }
}
stop() { pkill -KILL -P "$SPID" 2>/dev/null || true; wait "$SPID" 2>/dev/null || true; }
python3 -I "$ROOT/tools/engine/fake_llm_server.py" ollama 11434 >"$T/fake.out" 2>"$T/fake.err" &
poll 10 grep -q READY "$T/fake.out" || { echo "fake Ollama not ready: $(cat "$T/fake.err")" >&2; exit 1; }

echo "=== K1: Enter twice in the field: one send"
start k1
ok=1; sends=
drive ai-open && drive ai-select 4 && drive ai-type hello && drive ai-key enter2 || ok=0
sleep 2
sends=$(lines "$T/k1.err" send)
row K1 "$([ "$sends" -le 1 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$sends" -ge 1 ] && echo 1 || echo 0)" "driven=$ok send_lines=$sends (want 1)"
stop

echo "=== K2: chord while the interface page loads, then typing reaches the field"
start k2
ready_before=$(grep -c . "$T/k2.err" || true)
drive ai-chord && chord=1 || chord=0
poll 20 drive ai-wait-panel && drawn=1 || drawn=0
drive ai-keys-text hello && landed=1 || landed=0
row K2 "$landed" "$([ "$chord" = 1 ] && [ "$drawn" = 1 ] && echo 1 || echo 0)" "chord=$chord toggle_lines=$(lines "$T/k2.err" toggle) panel_drawn=$drawn typed_text_in_field=$landed stderr_lines_before=$ready_before"
stop

echo "=== K3: rebuild with the panel open does not take the focus"
start k3
ok=1
drive ai-open || ok=0
drive address || ok=0
# The interface view is built after the page view, so its web process is the highest pid under the shell (same as measure-scenarios.sh).
shell=$(pgrep -P "$SPID" | head -n1 || true)
webs=$([ -n "$shell" ] && pgrep -P "$shell" -f WebKitWebProcess | sort -n || true)
web=$(tail -n1 <<<"$webs")
# No page is loaded, so the page view may have no web process yet: one process is the interface's (the panel is drawn), two: the highest.
[ -n "$web" ] || ok=0
[ "$ok" = 1 ] && { kill -9 "$web" || ok=0; }
sleep 1
rebuilt=0
# Replaced = the highest pid is new (an empty list or a surviving process is not a replacement; a page-view process starting in the window would count, K3 loads no page).
fresh=$(replaced_pid "$webs" "$(pgrep -P "$shell" -f WebKitWebProcess || true)") || ok=0
[ "$ok" = 1 ] && [ -n "$fresh" ] && rebuilt=1
poll 30 drive ai-wait-panel && drawn=1 || drawn=0
landed=0; rc=0
drive ai-keys-text hello || rc=$?
[ "$rc" = 0 ] && landed=1
row K3 "$([ "$rc" = 3 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$rebuilt" = 1 ] && [ "$drawn" = 1 ] && echo 1 || echo 0)" "driven=$ok interface_web_replaced=$rebuilt panel_redrawn=$drawn ai_keys_text_exit=$rc (want 3 = field stays empty)"
stop

echo "=== K4: Enter held on Close: closes once, does not reopen"
start k4
ok=1
drive ai-open || ok=0
drive ai-key shift-tab && drive ai-key shift-tab || ok=0 # field -> conversation -> Close
drive ai-key enter-repeat || ok=0
sleep 1
opens=$(lines "$T/k4.err" open); closes=$(lines "$T/k4.err" close)
row K4 "$([ "$closes" -le 1 ] && [ "$opens" -le 1 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$closes" -ge 1 ] && echo 1 || echo 0)" "driven=$ok open_lines=$opens (1 from ai-open) close_lines=$closes (want 1)"
stop

echo "=== K5: Send clicked, then Escape: the send stops once"
# A fake that streams one chunk every 100 ms forever keeps the send in flight until Escape.
python3 -I "$ROOT/tools/engine/fake_llm_server.py" bad 11435 slow >"$T/slow.out" 2>"$T/slow.err" &
poll 10 grep -q READY "$T/slow.out" || { echo "slow fake Ollama not ready: $(cat "$T/slow.err")" >&2; exit 1; }
sed -i 's/11434/11435/' "$XDG_CONFIG_HOME/vigie/config.toml"
start k5
ok=1
drive ai-open && drive ai-select 4 && drive ai-type hello && drive ai-send || ok=0
sends=$(lines "$T/k5.err" send)
drive ai-key escape || ok=0
sleep 1
stops=$(lines "$T/k5.err" stop)
row K5 "$([ "$stops" = 1 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$sends" = 1 ] && echo 1 || echo 0)" "driven=$ok send_lines=$sends (want 1) stop_lines=$stops (want 1)"
stop

echo "=== K6: closed with the keyboard: the focus is on the AI button"
start k6
ok=1
drive ai-open || ok=0
drive ai-key shift-tab && drive ai-key shift-tab || ok=0 # field -> conversation -> Close
drive ai-key enter || ok=0 # closes the panel
sleep 1
closes=$(lines "$T/k6.err" close)
drive ai-key enter || ok=0 # a focused AI button opens the panel again
sleep 1
opens=$(lines "$T/k6.err" open)
row K6 "$([ "$opens" = 2 ] && echo 1 || echo 0)" "$([ "$ok" = 1 ] && [ "$closes" = 1 ] && echo 1 || echo 0)" "driven=$ok close_lines=$closes (want 1) open_lines=$opens (1 from ai-open + 1 from Enter on the AI button, want 2)"
stop

exit "$FAILED"
