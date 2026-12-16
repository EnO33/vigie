#!/usr/bin/env bash
# Baseline of epic #856: startup (median/min/max of 10) and RSS of the design-spike prototype with no effect,
# and of vigie-shell (release) on the same machine, under Xvfb.
#   baseline.sh <prototype-binary> [vigie-shell-binary]   (default: target/release/vigie-shell)
# Exit codes: 0 done, 1 a startup median is >= 1 s, 2 usage or environment error.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
M="$ROOT/tools/spike-moteur/measure.sh"
die() { echo "baseline.sh: $*" >&2; exit 2; }

[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: baseline.sh <prototype-binary> [vigie-shell-binary]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
SHELL_BIN="$(realpath -- "${2:-$ROOT/target/release/vigie-shell}" 2>/dev/null)" && [ -x "$SHELL_BIN" ] || die "vigie-shell binary not executable: ${2:-$ROOT/target/release/vigie-shell}"

if [ "${BASELINE_INNER:-}" != 1 ]; then
  command -v xvfb-run >/dev/null && command -v dbus-run-session >/dev/null || die "xvfb-run and dbus-run-session are required"
  # A bus without activatable services: nothing can start the developer's keyring (as measure-scenarios.sh).
  CONF="$(mktemp)"
  trap 'rm -f "$CONF"' EXIT
  cat >"$CONF" <<'XML'
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
XML
  # A failing inner run must not skip the cleanup: no `exec`.
  BASELINE_INNER=1 xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session --config-file="$CONF" -- \
    "$0" "$PROTO" "$SHELL_BIN"
  exit $?
fi

TMP="$(mktemp -d)"
SERVER=""
trap '[ -z "$SERVER" ] || kill "$SERVER" 2>/dev/null || true; rm -rf "$TMP"' EXIT
# Empty XDG profile: never the developer's history or config.
mkdir "$TMP/site" "$TMP/data" "$TMP/config" "$TMP/cache" "$TMP/state"
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" XDG_STATE_HOME="$TMP/state"
printf '<!doctype html><title>red</title><body style="margin:0;background:#ff0000">' >"$TMP/site/index.html"
PORT="$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
python3 -I -m http.server "$PORT" --bind 127.0.0.1 --directory "$TMP/site" >/dev/null 2>&1 &
SERVER=$!
for _ in $(seq 50); do
  python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' "http://127.0.0.1:$PORT/" 2>/dev/null && break
  sleep 0.1
done

status=0
measure() { # <label> <cmd…>
  local label="$1"; shift
  local s m
  # The measured programs' own stderr (GTK/WebKit warnings) goes to a file, shown only on failure.
  s="$("$M" startup --runs 10 -- "$@" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "$label: startup measurement failed"; }
  m="$("$M" memory --settle 3 -- "$@" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "$label: memory measurement failed"; }
  echo "$s" | sed -n 's/^\(startup_[a-z]*_ms\)=/'"$label"' \1=/p'
  echo "$m" | sed -n 's/^memory_rss_mb=/'"$label"' memory_rss_mb=/p'
  local med; med="$(sed -n 's/^startup_median_ms=//p' <<<"$s")"
  [[ $med =~ ^[0-9]+$ ]] || die "$label: no startup median"
  [ "$med" -lt 1000 ] || { echo "$label: startup median ${med} ms >= 1000 ms" >&2; status=1; }
}
measure prototype "$PROTO" --page "$TMP/site/index.html" --effects ""
measure vigie-shell "$SHELL_BIN" --ready-marker "http://127.0.0.1:$PORT/"
echo "env_uname=$(uname -srm)"; echo "env_nproc=$(nproc)"
echo "env_memtotal_kb=$(awk '/^MemTotal:/ { print $2 }' /proc/meminfo)"
exit "$status"
