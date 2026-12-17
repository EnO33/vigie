#!/usr/bin/env bash
# Pixel proofs of C1 (page as a rounded card) and C2 (tint, gradient) for the design-spike prototype, under Xvfb.
#   card.sh <prototype-binary> [output-dir]   (screenshots go to output-dir, default: a new temporary directory)
# Exit codes: 0 every check passed, 1 a check failed, 2 usage or environment error.
# Layout of the prototype (1280x800): chrome strip 0..300, card at x=312 y=12, 12 px margin and radius.
TINT=CCD6EB GRAD_TOP=FFB347 GRAD_BOTTOM=4776E6 TOL=8

die() { echo "card.sh: $*" >&2; exit 2; }

# resize_spike <width> <height>: resizes the spike-m3 window; each exit code of resize_window.py has its own message.
resize_spike() {
  local rc=0
  python3 -I "$ROOT/tools/engine/resize_window.py" spike-m3 "$1" "$2" || rc=$?
  case $rc in
    0) ;;
    1) die "window spike-m3 not found" ;;
    2) die "resize_window.py: usage error, no X display or libX11 missing" ;;
    3) die "resize_window.py: the X server refused the resize" ;;
    *) die "resize_window.py: unexpected exit code $rc" ;;
  esac
}

# hex_rgb <RRGGBB|#RRGGBB>: prints "R G B" in decimal, exit 1 if the argument is not a colour.
hex_rgb() {
  local h="${1#\#}"
  [[ $h =~ ^[0-9A-Fa-f]{6}$ ]] || return 1
  echo $((16#${h:0:2})) $((16#${h:2:2})) $((16#${h:4:2}))
}

# near <hexA> <hexB> <tolerance>: exit 0 if every channel differs by at most the tolerance.
near() {
  local a b i
  a=($(hex_rgb "$1")) && b=($(hex_rgb "$2")) && [[ $3 =~ ^[0-9]+$ ]] || return 2
  for i in 0 1 2; do
    local d=$(( a[i] - b[i] )); [ "${d#-}" -le "$3" ] || return 1
  done
}

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: card.sh <prototype-binary> [output-dir]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
OUT="$(realpath -m -- "${2:-$(mktemp -d)}")"
mkdir -p "$OUT"

if [ "${CARD_INNER:-}" != 1 ]; then
  command -v xvfb-run >/dev/null && command -v import >/dev/null || die "xvfb-run and import (ImageMagick) are required"
  CARD_INNER=1 xvfb-run -a -s "-screen 0 1600x1000x24" "$0" "$PROTO" "$OUT"
  exit $?
fi

TMP="$(mktemp -d)"
PID=""
stop() { [ -z "$PID" ] || { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }; }
trap 'stop; rm -rf "$TMP"' EXIT
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
status=0

# launch <fixture> <effects>: starts the prototype, waits for VIGIE_SPIKE_READY, lets the first frames settle.
launch() {
  stop
  : >"$TMP/out"
  "$PROTO" --page "$ROOT/tools/design-spike/fixtures/$1.html" --effects "$2" >"$TMP/out" 2>"$TMP/err" &
  PID=$!
  local i
  for i in $(seq 150); do
    grep -qxF VIGIE_SPIKE_READY "$TMP/out" && { sleep 1; return 0; }
    kill -0 "$PID" 2>/dev/null || { cat "$TMP/err" >&2; die "prototype exited before VIGIE_SPIKE_READY"; }
    sleep 0.2
  done
  die "VIGIE_SPIKE_READY absent after 30 s"
}

pix() { "$ROOT/tools/design-spike/pixel.sh" "$1" "$2" | cut -d' ' -f2 | tr -d '#'; }

# check <label> <x> <y> <expected-hex> [tolerance]
check() {
  local got; got="$(pix "$2" "$3")"
  if near "$got" "$4" "${5:-0}"; then echo "ok   $1: $2,$3 #$got (want #$4, tol ${5:-0})"
  else echo "FAIL $1: $2,$3 #$got (want #$4, tol ${5:-0})"; status=1; fi
}
# differ <label> <x1> <y1> <x2> <y2>
differ() {
  local a b; a="$(pix "$2" "$3")"; b="$(pix "$4" "$5")"
  if [ "$a" != "$b" ]; then echo "ok   $1: #$a != #$b"; else echo "FAIL $1: both #$a"; status=1; fi
}
shot() { import -window root "$OUT/$1.png"; echo "screenshot $OUT/$1.png"; }

echo "== card,tint on a white page"
launch white card,tint
check "outer corner = tint" 312 12 "$TINT"
check "1 px inside the straight edge = white" 313 400 FFFFFF
check "card centre = white" 790 400 FFFFFF
check "margin pixel = tint" 306 400 "$TINT"
shot card-tint

echo "== card,gradient on a white page"
launch white card,gradient
check "top margin pixel = gradient start" 306 2 "$GRAD_TOP" "$TOL"
check "bottom margin pixel = gradient end" 306 797 "$GRAD_BOTTOM" "$TOL"
differ "top and bottom margin pixels differ" 306 2 306 797
check "outer corner = gradient" 312 12 "$GRAD_TOP" "$TOL"
check "card centre = white" 790 400 FFFFFF
shot card-gradient

echo "== card,tint on a hostile page (transparent html, red fixed layer to the corner)"
launch hostile card,tint
check "page cannot fill its corner" 312 12 "$TINT"
check "card centre = page red" 790 400 FF0000
shot hostile-card-tint

echo "== grow to 1500x900 (card follows)"
launch white card,tint
resize_spike 1500 900
sleep 1.5
check "top-right outer corner = tint" 1487 12 "$TINT"
check "bottom-right outer corner = tint" 1487 887 "$TINT"
check "last card pixel on the right edge = white" 1487 450 FFFFFF
check "right margin = tint" 1493 450 "$TINT"
check "bottom margin = tint" 800 894 "$TINT"
shot resized
stop
exit "$status"
