#!/usr/bin/env bash
# poll and the process, readiness and log helpers shared by the engine scripts (sourced, defines only).

# poll SECONDS CMD...: CMD succeeds, waiting at least SECONDS (and under SECONDS + 1) of wall-clock time. CMD runs once more at the deadline.
# SECONDS is a whole-second counter that may be about to tick: the +1 keeps the wait from being cut short.
poll() {
  local end=$((SECONDS + $1 + 1))
  shift
  while :; do
    "$@" && return 0
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.1
  done
}

# now_ms: prints the wall-clock time in milliseconds (the decimal separator follows the locale).
now_ms() { echo $((${EPOCHREALTIME//[.,]/} / 1000)); }

# gone <pid>: the process no longer exists (a zombie still exists: see `dead` in shell_scenario.sh).
gone() { ! kill -0 "$1" 2>/dev/null; }

# exit_ms <pid> <limit ms>: prints the milliseconds until the process is gone; fails when it still runs at the limit.
exit_ms() {
  local t0 n; t0=$(now_ms)
  while ! gone "$1"; do
    n=$(($(now_ms) - t0))
    [ "$n" -lt "$2" ] || { echo "$n"; return 1; }
    sleep 0.02
  done
  echo $(($(now_ms) - t0))
}

# is_ready <label>: the shell started as <label> printed its ready marker (needs $T).
is_ready() { grep -qxF VIGIE_SPIKE_READY "$T/$1.out" 2>/dev/null; }

# log_hits <pattern> <file>: lines of the file matching the fixed pattern (0 for a missing file).
log_hits() { local n; n=$(grep -acF -- "$1" "$2" 2>/dev/null || true); echo "${n:-0}"; }

# row <name> <ok 0|1> <reached 0|1|2> <detail> : prints the verdict; a violated check is FAIL whatever `reached` says. Any verdict but PASS or NO-EVENT sets FAILED.
# reached=2 is a measured absence (NO-EVENT: the text changed, the listener ran, the engine sent nothing); it is not a failure of the script.
row() {
  local v=PASS
  if [ "$2" != 1 ]; then v=FAIL; elif [ "$3" = 2 ]; then v="NO-EVENT (engine: WebKitGTK sends no AT-SPI event for DOM text changes)"; elif [ "$3" != 1 ]; then v=NOT-VERIFIED; fi
  echo "$1 $4 verdict=$v"
  case $v in PASS|NO-EVENT*) ;; *) FAILED=1 ;; esac
}

# ended_line <shell stderr> : the last end-of-send line of the panel worker (`vigie-shell : ai send <id> (<Provider>) ended: <category>`).
ended_line() { { grep -a 'ai send .* ended: ' "$1" 2>/dev/null | tail -1; } || true; }
# wait_ended <shell stderr> <seconds> : waits for an end-of-send line; fails when none shows (click lost, send never started).
wait_ended() { poll "$2" ended_seen "$1"; }
ended_seen() { [ -n "$(ended_line "$1")" ]; }

# card_off <config home> : stores "no card" so the pages fill their area edge to edge; the pixel probes of the
# scenarios read the window corners and assume it (the default card inset is a story of its own).
card_off() {
  store_appearance light blue tint false "$1"
}

# store_appearance <theme> <accent> <backdrop> <card true|false> <config home> [compact true|false] [density] : writes the stored
# appearance of the shell; compact and density are written only when given.
store_appearance() {
  mkdir -p "$5/vigie"
  printf 'theme = "%s"\naccent = "%s"\nbackdrop = "%s"\ncard = %s\n' "$1" "$2" "$3" "$4" >"$5/vigie/appearance.toml"
  [ -z "${6:-}" ] || printf 'compact = %s\n' "$6" >>"$5/vigie/appearance.toml"
  [ -z "${7:-}" ] || printf 'density = "%s"\n' "$7" >>"$5/vigie/appearance.toml"
}

# temp_home : fresh HOME and XDG dirs under $T (the caller owns $T and its cleanup).
temp_home() {
  mkdir -p "$T"/{home,data,config,run}; chmod 700 "$T/run"
  export HOME="$T/home" XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" XDG_RUNTIME_DIR="$T/run"
  card_off "$XDG_CONFIG_HOME"
}

# colour <light|dark> : sidebar colour of the theme, from ui_drive.py. Needs $ROOT.
colour() { python3 -I "$ROOT/tools/engine/ui_drive.py" sidebar-colour "$1"; }

# drive <ui_drive.py args> : needs $ROOT, $T and $LABEL (the shell's stderr file is $T/$LABEL.err).
drive() { VIGIE_SHELL_ERR="$T/$LABEL.err" python3 -I "$ROOT/tools/engine/ui_drive.py" "$@"; }
# start <label> : a fresh shell; returns when it printed the ready marker. Needs $BIN, $T; sets LABEL and SPID.
start() {
  LABEL=$1
  RUST_BACKTRACE=1 timeout -k 5 120 "$BIN" --ready-marker >"$T/$LABEL.out" 2>"$T/$LABEL.err" &
  SPID=$!
  poll 30 is_ready "$LABEL" || { echo "shell not ready within 30 s: $LABEL" >&2; return 1; }
}
stop() { pkill -KILL -P "$SPID" 2>/dev/null || true; wait "$SPID" 2>/dev/null || true; }

# end_category <end line> : the category after `ended: ` (empty without one).
end_category() { [[ $1 == *"ended: "* ]] && echo "${1##*ended: }" || true; }
# category_is <end line> <category> : the line ended on that category (a prefix: `Settings(` matches any settings error) (an empty one never matches).
category_is() { local c; c=$(end_category "$1"); [ -n "$c" ] && [[ $c == "$2"* ]]; }

# nosvc_conf [listen address] [service dir] : prints the path of a session-bus config without activatable services
# (nothing can auto-start the developer's keyring). The listen address defaults to a socket under /tmp; a service dir
# adds the services of a test. The caller removes the file.
nosvc_conf() {
  local f; f=$(mktemp)
  printf '<busconfig><type>session</type><listen>%s</listen><auth>EXTERNAL</auth>%s\n%s</busconfig>\n' "${1:-unix:tmpdir=/tmp}" "${2:+<servicedir>$2</servicedir>}" \
    '<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>' >"$f"
  echo "$f"
}

# value <driver output> <key> : the value of the `key=value` line (empty when absent).
value() { { grep -a "^$2=" "$1" 2>/dev/null | tail -n1; } | cut -d= -f2- || true; }

# The themes the scenarios walk: the non-System THEMES of ui_drive.py (ui_drive_test.sh checks they agree).
THEMES="light dark high-contrast sage"
