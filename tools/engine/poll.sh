#!/usr/bin/env bash
# poll: shared wait helper of shell_scenario.sh and measure-ai-panel.sh (sourced, defines only).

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
