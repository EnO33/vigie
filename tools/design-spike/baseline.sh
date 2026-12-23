#!/usr/bin/env bash
# Baseline of epic #856: startup (median/min/max of 10) and RSS of the design-spike prototype with no effect,
# and of vigie-shell (release) on the same machine, under Xvfb.
#   baseline.sh <prototype-binary> [vigie-shell-binary]   (default: target/release/vigie-shell)
# Exit codes: 0 done, 1 a startup median is >= 1 s, 2 usage or environment error (Xvfb never started included).
set -euo pipefail
# Inner run: the marker comes first, so a missing marker means xvfb-run never started the script.
[ -z "${BASELINE_MARK:-}" ] || : >"$BASELINE_MARK"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
M="$ROOT/tools/spike-moteur/measure.sh"
die() { echo "baseline.sh: $*" >&2; exit 2; }

[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: baseline.sh <prototype-binary> [vigie-shell-binary]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
SHELL_BIN="$(realpath -- "${2:-$ROOT/target/release/vigie-shell}" 2>/dev/null)" && [ -x "$SHELL_BIN" ] || die "vigie-shell binary not executable: ${2:-$ROOT/target/release/vigie-shell}"

source "$ROOT/tools/engine/poll.sh"
if [ "${BASELINE_INNER:-}" != 1 ]; then
  command -v xvfb-run >/dev/null && command -v dbus-run-session >/dev/null || die "xvfb-run and dbus-run-session are required"
  WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
  CONF="$(nosvc_conf)"; mv "$CONF" "$WORK/bus.conf"; CONF="$WORK/bus.conf"
  code=0
  # A failing inner run must not skip the cleanup: no `exec`.
  BASELINE_MARK="$WORK/started" BASELINE_INNER=1 xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session --config-file="$CONF" -- \
    "$0" "$PROTO" "$SHELL_BIN" || code=$?
  [ -e "$WORK/started" ] || die "Xvfb never started (xvfb-run exit $code)"
  exit "$code"
fi

# Sourcing this moves to the repo root and sets strict mode; it gives serve_dir (server + wait, with a failure branch).
source "$ROOT/tools/engine/shell_scenario.sh"
TMP="$(mktemp -d)"
SRV_PID=""
trap '[ -z "$SRV_PID" ] || kill "$SRV_PID" 2>/dev/null || true; rm -rf "$TMP"' EXIT
# Empty XDG profile: never the developer's history or config. X11 only: the numbers are read under Xvfb.
mkdir "$TMP/site" "$TMP/data" "$TMP/config" "$TMP/cache" "$TMP/state"
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" XDG_STATE_HOME="$TMP/state" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
printf '<!doctype html><title>red</title><body style="margin:0;background:#ff0000">' >"$TMP/site/index.html"
serve_dir "$TMP/site" "fixture server" || die "fixture server did not start"
PORT="$SRV_PORT"

status=0
measure() { # <label> <cmd…>
  local label="$1"; shift
  local s m
  # The measured programs' own stderr (GTK/WebKit warnings) goes to a file, shown only on failure.
  s="$("$M" startup --runs 10 -- "$@" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "$label: startup measurement failed"; }
  m="$("$M" memory --settle 3 -- "$@" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "$label: memory measurement failed"; }
  sed -n "s/^\(startup_\|memory_\)/$label &/p" <<<"$s"$'\n'"$m"
  ENV_LINES="$(grep '^env_' <<<"$m" || true)"
  local med; med="$(sed -n 's/^startup_median_ms=//p' <<<"$s")"
  [[ $med =~ ^[0-9]+$ ]] || die "$label: no startup median"
  [ "$med" -lt 1000 ] || { echo "$label: startup median ${med} ms >= 1000 ms" >&2; status=1; }
}
measure prototype "$PROTO" --page "$TMP/site/index.html" --effects ""
measure vigie-shell "$SHELL_BIN" --ready-marker "http://127.0.0.1:$PORT/"
echo "$ENV_LINES"
exit "$status"
