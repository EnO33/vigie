#!/usr/bin/env bash
# Tests of capture.sh: argument and DISPLAY errors (no X needed), then one real capture under xvfb-run.
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n capture.sh && bash -n capture_test.sh || fail "bash -n"

./capture.sh 2>/dev/null; [ $? -eq 2 ] || fail "no arguments"
./capture.sh only-one 2>/dev/null; [ $? -eq 2 ] || fail "one argument"
err="$(env -u DISPLAY ./capture.sh Vigie /tmp/x.png 2>&1)"; [ $? -eq 2 ] || fail "no DISPLAY: exit code"
grep -q DISPLAY <<<"$err" || fail "no DISPLAY: message unclear: $err"

command -v xvfb-run >/dev/null || fail "xvfb-run not found"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
# Fixture window: a plain X window titled "Vigie fixture", 300x200, via the engine's xlib helpers.
cat >"$T/win.py" <<PY
import sys, time
sys.path.insert(0, "$PWD/../engine")
import xlib
d = xlib.open_display()
leader = xlib.create_window(d, xlib.x11.XDefaultRootWindow(d), 0, 0, 10, 10, 0)  # GTK-like 10x10 leader, created first
xlib.x11.XStoreName(d, leader, b"Vigie fixture")
w = xlib.create_window(d, xlib.x11.XDefaultRootWindow(d), 10, 10, 300, 200, 0xFF0000)
xlib.x11.XStoreName(d, w, b"Vigie fixture")
xlib.x11.XMapWindow(d, w)
xlib.x11.XFlush(d)
time.sleep(30)
PY
cat >"$T/run.sh" <<SH
python3 -I "$T/win.py" & pid=\$!
for _ in \$(seq 50); do python3 -I "$PWD/window_id.py" "Vigie fix" >/dev/null 2>&1 && break; sleep 0.1; done
./capture.sh "Vigie fix" "$T/out.png"; code=\$?
./capture.sh "no such title" "$T/none.png" 2>/dev/null; none=\$?
kill \$pid
[ \$code -eq 0 ] && [ \$none -eq 2 ] || exit 1
[ "\$(identify -format '%wx%h' "$T/out.png")" = 300x200 ] || exit 1
SH
xvfb-run -a -s "-screen 0 800x600x24" bash "$T/run.sh" || fail "real capture"
[ ! -e "$T/none.png" ] || fail "file written for a missing window"
echo "capture_test: ok"
