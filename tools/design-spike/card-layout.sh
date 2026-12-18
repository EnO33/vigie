#!/usr/bin/env bash
# Measurements of #930: the floating card on the product's gtk::Layout (ViewHost), under Xvfb.
#   card-layout.sh <vigie-shell-binary> <scenario> [Xvfb extra args]
# scenarios: shrink | hostile | recovery | tabs | fallback-native | fallback-shape | bg-gradient
# Prints "label: x,y #RRGGBB" lines; the notes quote them. Spike binary: env VIGIE_SPIKE_CARD, _BG, _MIN1, _NONATIVE.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN="$(realpath -- "$1")"; SCEN="$2"; shift 2
if [ "${CL_INNER:-}" != 1 ]; then
  CL_INNER=1 exec xvfb-run -a -s "-screen 0 1600x1000x24 $*" "$0" "$BIN" "$SCEN"
fi
TMP="$(mktemp -d)"; PID=""; HTTP=""
trap '[ -z "$PID" ] || kill "$PID" 2>/dev/null; [ -z "$HTTP" ] || kill "$HTTP" 2>/dev/null; rm -rf "$TMP"' EXIT
export XDG_DATA_HOME="$TMP/d" XDG_CONFIG_HOME="$TMP/c" XDG_CACHE_HOME="$TMP/k" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
PORT=8931
(cd "$ROOT/tools/design-spike/fixtures" && exec python3 -m http.server "$PORT" --bind 127.0.0.1 >/dev/null 2>&1) &
HTTP=$!
sleep 1
URL() { echo "http://127.0.0.1:$PORT/$1.html"; }
OUT="${OUT:-/tmp/cl-shots}"; mkdir -p "$OUT"

launch() { # fixture
  : >"$TMP/out"
  "$BIN" --ready-marker "$(URL "$1")" >"$TMP/out" 2>"$TMP/err" & PID=$!
  local i; for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$TMP/out" && break; kill -0 "$PID" 2>/dev/null || { echo "shell exited"; cat "$TMP/err"; exit 1; }; sleep 0.2; done
  sleep 2
}
px() { "$ROOT/tools/design-spike/pixel.sh" "$1" "$2"; }
at() { echo "$1: $(px "$2" "$3")"; }  # label x y
tree() { python3 -I "$ROOT/tools/engine/window_tree.py"; }
resize() { python3 -I "$ROOT/tools/engine/resize_window.py" "$1" "$2" "$3"; sleep "${CL_WAIT:-1.5}"; }
click() { python3 -I "$ROOT/tools/engine/xtest_input.py" click "$1" "$2"; sleep "${CL_WAIT:-1.5}"; }
probe() { python3 -I "$ROOT/tools/design-spike/shape_probe.py" "$TITLE" ${PROBE_XY:-}; }
shot() { import -window root "$OUT/$1.png"; }
# size of the toplevel (depth 1 line) and of the page view (the 476+ wide view at the card)
win() { tree | awk '$1==1 {print "window " $4 "x" $5}'; }
corners() { # W H : top-left page corner, right/bottom outer corners, margins; chrome strip 300 px, margin 12
  local W=$1 H=$2
  at "  page top-left corner (312,12)" 312 12
  at "  page top-right corner ($((W-13)),12)" $((W-13)) 12
  at "  page bottom-right corner ($((W-13)),$((H-13)))" $((W-13)) $((H-13))
  at "  page bottom-left corner (312,$((H-13)))" 312 $((H-13))
  at "  margin right ($((W-6)),$((H/2)))" $((W-6)) $((H/2))
  at "  margin bottom ($((W/2+150)),$((H-6)))" $((W/2+150)) $((H-6))
  at "  last page pixel right ($((W-13)),$((H/2)))" $((W-13)) $((H/2))
  at "  page centre" $((W/2+150)) $((H/2))
}
TITLE=white
case "$SCEN" in
bg-gradient)
  launch white
  echo "== gradient #FFB347 -> #4776E6 painted by the Layout draw handler, window $(win)"
  at "margin top (306,2)" 306 2; at "margin middle (306,300)" 306 300; at "margin bottom (306,597)" 306 597
  at "corner (312,12)" 312 12; at "chrome strip (150,400)" 150 400; at "centre" 550 300; shot bg-gradient ;;
shrink)
  launch white
  for step in "800 600" "1500 900" "1000 700" "800 600" "600 500"; do
    set -- $step
    [ "$step" = "800 600" ] && [ -z "${first:-}" ] && first=1 || resize "$TITLE" "$1" "$2"
    echo "== window $1x$2 requested; $(win)"; tree | sed 's/^/   /'
    probe; corners "$1" "$2"; shot "$SCEN-$1x$2"
  done ;;
hostile)
  launch white; echo "== white page (reference)"; at "corner" 312 12; at "margin" 306 300; at "chrome" 150 400; at "centre" 550 300; shot ref; kill "$PID"; wait "$PID" 2>/dev/null
  launch hostile-card; TITLE=hostile-card
  echo "== hostile page, after load"; tree | sed 's/^/   /'; at "corner" 312 12; at "margin" 306 300; at "chrome" 150 400; at "centre" 550 300; shot hostile-load
  echo "== after a click on the page (requestFullscreen again)"; click 550 300
  tree | sed 's/^/   /'; at "corner" 312 12; at "margin" 306 300; at "chrome" 150 400; at "centre" 550 300; shot hostile-click
  echo "== click on the chrome button 'Nouvel onglet' (150,113)"; click 150 113
  tree | sed 's/^/   /'; at "chrome row 2 area (150,100)" 150 100; shot hostile-chrome-click ;;
recovery)
  launch hostile-card; TITLE=hostile-card
  echo "== before"; tree | sed 's/^/   /'; at corner 312 12; at margin 306 300; at centre 550 300
  webs=$(pgrep -P "$PID" -f WebKitWebProcess | sort -n); echo "web processes: $(echo $webs)"
  kill -9 "$(echo "$webs" | tail -n1)"; sleep 4
  echo "== after interface web process killed (interface view reloaded)"; tree | sed 's/^/   /'; at corner 312 12; at margin 306 300; at centre 550 300; at chrome 150 400; shot recovery-iface
  resize hostile-card 1000 700; echo "== then window 1000x700"; corners 1000 700; shot recovery-iface-resized
  webs=$(pgrep -P "$PID" -f WebKitWebProcess | sort -n); echo "web processes: $(echo $webs)"
  kill -9 "$(echo "$webs" | head -n1)"; sleep 4
  echo "== after page web process killed"; tree | sed 's/^/   /'; at corner 312 12; at margin 306 300; shot recovery-page; grep -c "shape" "$TMP/err" ;;
tabs)
  launch hostile-card; TITLE=hostile-card
  echo "== tab 1 (hostile, red)"; at corner 312 12; at centre 550 300
  click 150 113   # Nouvel onglet
  echo "== after Nouvel onglet"; tree | sed 's/^/   /'; probe; at corner 312 12; at margin 306 300; at centre 550 300; shot tabs-2
  click 60 77   # first tab row
  echo "== after click on the first tab row (60,77)"; tree | sed 's/^/   /'; probe; at corner 312 12; at margin 306 300; at centre 550 300; shot tabs-back
  resize "" 1000 700 2>/dev/null; python3 -I "$ROOT/tools/engine/resize_window.py" hostile-card 1000 700; sleep 1.5
  echo "== window 1000x700 with the first tab visible"; corners 1000 700; shot tabs-resized ;;
fallback-native|fallback-shape)
  launch white
  echo "== $SCEN"; tree | sed 's/^/   /'; at "corner (312,12)" 312 12; at "margin" 306 300; at centre 550 300; shot "$SCEN"
  resize white 1000 700; corners 1000 700 ;;
esac
echo "-- stderr spike lines:"; grep -E "spike-930|panic|CRITICAL" "$TMP/err" | head -${ERRLINES:-12}
