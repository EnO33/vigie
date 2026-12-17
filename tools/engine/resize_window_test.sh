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

# in-process runs of the script with xlib patched, for the paths a live server cannot reach
import runpy
def run_patched(window_of, area=None):
    saved = (sys.argv, xlib.toplevel_window, xlib.area)
    sys.argv = ["resize_window.py", "solo", "60", "60"]
    xlib.toplevel_window = window_of
    if area:
        xlib.area = area
    try:
        runpy.run_path("$here/resize_window.py", run_name="__main__")
    except SystemExit as e:
        return e.code
    finally:
        sys.argv, xlib.toplevel_window, xlib.area = saved

gone = make("gone", 20, 20)
x.XDestroyWindow(d, gone); x.XSync(d, 0)
assert run_patched(lambda display, m: (gone, "gone")) == 3  # the server refuses: BadWindow, not a success
real_toplevel = xlib.toplevel_window
assert run_patched(real_toplevel, area=lambda display, window: 0) == 1  # only area-0 matches: no window
assert size(only) == 120 * 80
PY
  # xlib that cannot load (missing libX11): a setup failure, exit 2, not "no such window" (1)
  stub=$(mktemp -d)
  cp "$here/resize_window.py" "$stub/"
  echo 'raise OSError("libX11.so.6: cannot open shared object file")' >"$stub/xlib.py"
  python3 -I "$stub/resize_window.py" dup 10 10 >/dev/null 2>&1; rc=$?
  rm -rf "$stub"
  [ "$rc" -eq 2 ] || fail "resize_window with unloadable xlib should exit 2, got $rc"
}
if [ "${1:-}" = --cases ]; then cases; exit 0; fi
command -v xvfb-run >/dev/null || fail "xvfb-run not found"
xvfb-run -a -s "-noreset -screen 0 1024x768x24" bash "$self" --cases || exit 1
echo "resize_window_test: ok"
