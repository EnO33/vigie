#!/usr/bin/env bash
# Combined measurement of epic #856: the design-spike prototype with every feasible effect on, against the #858 baseline.
#   all.sh <prototype-binary> <vigie-shell-binary> <font-file> [output-dir]   (screenshots go to output-dir, default: a new temporary directory)
# 1. startup (median/min/max of 10) of: the combined prototype, the prototype with no effect, vigie-shell (release); the difference to vigie-shell.
# 2. RSS (prototype and descendants), effects on vs off, and the difference.
# 3. one screenshot per effect combination (tools/screenshots/capture.sh).
# 4. the C1/C2 pixel checks (card.sh) and the C3 checks, hostile page included (compact.sh), run on the combined binary:
#    a shim adds the font (compact.sh: with and without motion) to every `--effects` the scripts pass.
# Exit codes: 0 done, 1 a startup median is >= 1 s or a check failed, 2 usage or environment error.
# Combined = card + tint + compact + motion + font. A gradient replaces the tint (one background), so it is a separate combination.
COMBINED=card,tint,compact,motion,font
WIDTH=1280 HEIGHT=800   # the prototype's window

die() { echo "all.sh: $*" >&2; exit 2; }

# value_of <key> <text>: the value of the first `key=value` line of <text>, empty if absent.
value_of() { sed -n "s/^$1=//p" <<<"$2" | head -n 1; }

# signed <a> <b>: "+N" or "-N" for a - b (integers).
signed() {
  [[ $1 =~ ^[0-9]+$ && $2 =~ ^[0-9]+$ ]] || return 2
  local d=$(( $1 - $2 )); [ "$d" -lt 0 ] && echo "$d" || echo "+$d"
}

# make_shim <real-binary> <extra-effects> <font-file> <out>: an executable that runs the real binary with <extra-effects> added to
# the value of `--effects` (or alone when it is empty) and `--font-file <font-file>` appended.
make_shim() {
  cat >"$4" <<SHIM
#!/usr/bin/env bash
args=(); prev=""
for a in "\$@"; do
  if [ "\$prev" = --effects ]; then a="\${a:+\$a,}$2"; fi
  args+=("\$a"); prev="\$a"
done
exec "$1" "\${args[@]}" --font-file "$3"
SHIM
  chmod +x "$4"
}

# Lets all_test.sh load the functions without measuring.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
D="$ROOT/tools/design-spike"
M="$ROOT/tools/spike-moteur/measure.sh"

[ $# -ge 3 ] && [ $# -le 4 ] || die "usage: all.sh <prototype-binary> <vigie-shell-binary> <font-file> [output-dir]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
SHELL_BIN="$(realpath -- "$2" 2>/dev/null)" && [ -x "$SHELL_BIN" ] || die "vigie-shell binary not executable: $2"
FONT="$(realpath -- "$3" 2>/dev/null)" && [ -f "$FONT" ] || die "font file not found: $3"
OUT="${4:-$(mktemp -d)}"; mkdir -p "$OUT"; OUT="$(realpath "$OUT")"

if [ "${ALL_INNER:-}" != 1 ]; then
  for t in xvfb-run dbus-run-session import openbox python3; do command -v "$t" >/dev/null || die "$t is required"; done
  status=0
  # Part A: baseline.sh measures the prototype with no effect and vigie-shell (it opens its own Xvfb); then this script, under Xvfb.
  echo "== baseline.sh: no effect and vigie-shell"
  BASE="$("$D/baseline.sh" "$PROTO" "$SHELL_BIN")" || status=$?
  [ "$status" -le 1 ] || die "baseline.sh failed (exit $status)"
  echo "$BASE"
  CONF="$(mktemp)"; trap 'rm -f "$CONF"' EXIT
  cat >"$CONF" <<'XML'
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
XML
  ALL_INNER=1 BASE_OUT="$BASE" xvfb-run -a -s "-screen 0 1600x1000x24" dbus-run-session --config-file="$CONF" -- \
    "$0" "$PROTO" "$SHELL_BIN" "$FONT" "$OUT" || status=$?
  # Part B: the scripts of #860 and #861 on the combined binary (each opens its own Xvfb).
  SHIM="$(mktemp -d)"; trap 'rm -f "$CONF"; rm -rf "$SHIM"' EXIT

  make_shim "$PROTO" font "$FONT" "$SHIM/card-shim"
  make_shim "$PROTO" font,motion "$FONT" "$SHIM/compact-motion-shim"
  make_shim "$PROTO" font "$FONT" "$SHIM/compact-shim"
  echo "== card.sh (C1, C2) on the prototype with the font added"
  "$D/card.sh" "$SHIM/card-shim" "$OUT/card" || { echo "card.sh failed" >&2; status=1; }
  # compact.sh also runs the variants #861 rejected (overlay pass_through=false, overlay-box): their FAIL lines are expected, so only
  # the other FAIL lines count (the list is in docs/knowledge/design-spike/c3-compact.md).
  for v in compact compact-motion; do
    echo "== compact.sh (C3, hostile page) on the prototype with the font added, variant: $v"
    "$D/compact.sh" "$SHIM/$v-shim" "$OUT/$v" >"$OUT/$v.log" 2>&1 || true
    cat "$OUT/$v.log"
    unexpected="$(grep '^FAIL' "$OUT/$v.log" | grep -Ev '^FAIL (page click count|round [0-9]|page right of the chrome)' || true)"
    [ -z "$unexpected" ] || { echo "$v: unexpected failures:" >&2; echo "$unexpected" >&2; status=1; }
  done
  exit "$status"
fi

# --- under Xvfb, with an empty XDG profile ---
TMP="$(mktemp -d)"; PID=""
stop() { [ -z "$PID" ] || { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }; }
trap 'stop; rm -rf "$TMP"' EXIT
mkdir "$TMP/data" "$TMP/config" "$TMP/cache" "$TMP/state"
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" XDG_STATE_HOME="$TMP/state" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
PAGE="$D/fixtures/white.html"
status=0

echo "== combined prototype: --effects $COMBINED"
S="$("$M" startup --runs 10 -- "$PROTO" --page "$PAGE" --effects "$COMBINED" --font-file "$FONT" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "combined startup failed"; }
R="$("$M" memory --settle 3 -- "$PROTO" --page "$PAGE" --effects "$COMBINED" --font-file "$FONT" 2>"$TMP/err")" || { cat "$TMP/err" >&2; die "combined memory failed"; }
sed 's/^/combined /' <<<"$S"$'\n'"$R" | grep -v ' env_'

BASE="${BASE_OUT:-}"
med_on="$(value_of startup_median_ms "$S")"
med_off="$(sed -n 's/^prototype startup_median_ms=//p' <<<"$BASE")"
med_shell="$(sed -n 's/^vigie-shell startup_median_ms=//p' <<<"$BASE")"
rss_on="$(value_of memory_rss_mb "$R")"
rss_off="$(sed -n 's/^prototype memory_rss_mb=//p' <<<"$BASE")"
[[ $med_on =~ ^[0-9]+$ && $med_off =~ ^[0-9]+$ && $med_shell =~ ^[0-9]+$ ]] || die "missing startup median (on=$med_on off=$med_off shell=$med_shell)"
echo "startup median ms: combined $med_on, no effect $med_off, vigie-shell $med_shell"
echo "startup difference: combined - vigie-shell = $(signed "$med_on" "$med_shell") ms; combined - no effect = $(signed "$med_on" "$med_off") ms"
echo "rss MB: effects on $rss_on, effects off $rss_off, difference $(signed "$rss_on" "$rss_off") MB"
[ "$med_on" -lt 1000 ] || { echo "combined startup median ${med_on} ms >= 1000 ms" >&2; status=1; }

echo "== screenshots (capture.sh, window 'spike-m3')"
shot() { # <name> <effects>
  stop; : >"$TMP/out"
  "$PROTO" --page "$PAGE" --effects "$2" --font-file "$FONT" >"$TMP/out" 2>"$TMP/err" &
  PID=$!
  local i
  for i in $(seq 150); do
    grep -qxF VIGIE_SPIKE_READY "$TMP/out" && break
    kill -0 "$PID" 2>/dev/null || { cat "$TMP/err" >&2; die "$1: prototype exited before VIGIE_SPIKE_READY"; }
    sleep 0.2
  done
  sleep 1
  local f="$OUT/$1.png" via=capture.sh w=0 x y
  "$ROOT/tools/screenshots/capture.sh" spike-m3 "$f" 2>/dev/null && w="$(identify -format '%w' "$f" 2>/dev/null || echo 0)"
  # capture.sh can pick a tiny helper window with the same title (#874): then crop the real window out of the root instead.
  if [ "$w" -lt "$WIDTH" ]; then
    via="root crop (capture.sh gave ${w}px wide, #874)"
    read -r x y < <(python3 -I "$D/xdrive.py" origin spike-m3) || die "$1: no window titled spike-m3"
    import -window root -crop "${WIDTH}x${HEIGHT}+${x}+${y}" +repage "PNG:$f" || die "$1: crop failed"
  fi
  echo "screenshot $f ($(identify -format '%wx%h' "$f"), effects '$2', via $via)"
}
shot none ""
shot card-tint card,tint
shot card-gradient card,gradient
shot font font
shot combined "$COMBINED"
shot combined-gradient card,gradient,compact,motion,font
exit "$status"
