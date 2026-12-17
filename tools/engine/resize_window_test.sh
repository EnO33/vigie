#!/usr/bin/env bash
# Test of resize_window.py under Xvfb: the largest same-title window is resized, not the 10x10 leader.
set -uo pipefail
self=$(readlink -f "$0"); cd "$(dirname "$0")"; here=$PWD
fail() { echo "FAIL: $*" >&2; exit 1; }

cases() {
  python3 -I -B - <<PY || fail "resize_window"
import subprocess, sys
sys.path.insert(0, "$here")
import xlib
x = xlib.x11
d = xlib.open_display()
root = x.XDefaultRootWindow(d)

def make(title, w, h):
    win = xlib.create_window(d, root, 0, 0, w, h, 0)
    x.XStoreName(d, win, title.encode())
    x.XMapWindow(d, win)
    x.XSync(d, 0)
    return win

def size(win):
    return xlib.area(d, win)

def run(title, w, h):
    return subprocess.run([sys.executable, "-I", "$here/resize_window.py", title, str(w), str(h)]).returncode

small = make("dup", 10, 10)  # created first: the old first-match code picks it
large = make("dup", 300, 200)
assert run("dup", 640, 480) == 0
assert size(large) == 640 * 480, size(large)
assert size(small) == 100, size(small)

big = make("rev", 300, 200)  # created first: an implementation taking the last match picks the leader
tiny = make("rev", 10, 10)
assert run("rev", 400, 300) == 0
assert size(big) == 400 * 300, size(big)
assert size(tiny) == 100, size(tiny)

only = make("solo", 50, 50)
assert run("solo", 120, 80) == 0
assert size(only) == 120 * 80
assert run("absent", 10, 10) == 1
assert run("solo", 0, 80) == 2
assert run("solo", "x", 80) == 2
assert run("solo", 70000, 80) == 2
assert size(only) == 120 * 80
PY
}
if [ "${1:-}" = --cases ]; then cases; exit 0; fi
command -v xvfb-run >/dev/null || fail "xvfb-run not found"
xvfb-run -a -s "-noreset -screen 0 1024x768x24" bash "$self" --cases || exit 1
echo "resize_window_test: ok"
