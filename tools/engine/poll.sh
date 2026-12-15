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
