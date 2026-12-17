#!/usr/bin/env bash
# Test of xlib.py (shared libX11 bindings) under Xvfb: walk, find by title, children freed, pixel grab, key press.
set -uo pipefail
self=$(readlink -f "$0"); cd "$(dirname "$0")"; here=$PWD
fail() { echo "FAIL: $*" >&2; exit 1; }

cases() {
  python3 -I -B - <<PY || fail "xlib helpers"
import ctypes, sys
sys.path.insert(0, "$here")
import xlib
x = xlib.x11
d = xlib.open_display()
root = x.XDefaultRootWindow(d)
top = xlib.create_window(d, root, 10, 10, 50, 50, 0xFF0000)
child = xlib.create_window(d, top, 0, 0, 5, 5, 0x00FF00)
x.XStoreName(d, top, b"helper test")
x.XMapWindow(d, child); x.XMapWindow(d, top); x.XSync(d, 0)

assert child in list(xlib.descendants(d, root)), "descendants misses the child"
assert xlib.children(d, child) == []
assert xlib.find_window(d, lambda t: t == "helper test") == (top, "helper test")
assert xlib.find_window(d, lambda t: t == "absent") is None

for first, second in ((10, 300), (300, 10)):  # either creation order: the large window wins
    a = xlib.create_window(d, root, 0, 0, first, first, 0)
    b = xlib.create_window(d, root, 0, 0, second, second, 0)
    for w in (a, b):
        x.XStoreName(d, w, b"leader")
        x.XMapWindow(d, w)
    x.XSync(d, 0)
    assert xlib.toplevel_window(d, lambda t: t == "leader")[0] == (a if first > second else b)
    x.XDestroyWindow(d, a); x.XDestroyWindow(d, b)
assert xlib.toplevel_window(d, lambda t: t == "leader") is None
assert xlib.toplevel_window(d, lambda t: t == "absent") is None

# an unmapped window never wins, whatever its size or creation order; only unmapped matches: None
for first_unmapped in (True, False):
    ghost = mapped = None
    for unmapped in (first_unmapped, not first_unmapped):
        w = xlib.create_window(d, root, 0, 0, 10 if not unmapped else 400, 10 if not unmapped else 400, 0)
        x.XStoreName(d, w, b"ghost")
        if unmapped:
            ghost = w
        else:
            mapped = w
            x.XMapWindow(d, w)
    x.XSync(d, 0)
    assert xlib.toplevel_window(d, lambda t: t == "ghost") == (mapped, "ghost")
    x.XDestroyWindow(d, mapped); x.XSync(d, 0)
    assert xlib.toplevel_window(d, lambda t: t == "ghost") is None
    x.XDestroyWindow(d, ghost); x.XSync(d, 0)

# a match of area 0 (window gone between the walk and the geometry read) is no match
real_area = xlib.area
xlib.area = lambda display, window: 0
assert xlib.toplevel_window(d, lambda t: t == "helper test") is None
xlib.area = real_area
assert xlib.toplevel_window(d, lambda t: t == "helper test") == (top, "helper test")

# xdrive.py origin acts on the large window, the leader being created first; exit 1 when absent
lead = xlib.create_window(d, root, 5, 5, 10, 10, 0)
big = xlib.create_window(d, root, 200, 100, 300, 300, 0)
for w in (lead, big):
    x.XStoreName(d, w, b"origin")
    x.XMapWindow(d, w)
x.XSync(d, 0)
import subprocess
xdrive = "$here/../design-spike/xdrive.py"
r = subprocess.run([sys.executable, "-I", xdrive, "origin", "origin"], capture_output=True, text=True)
assert (r.returncode, r.stdout.strip()) == (0, "200 100"), (r.returncode, r.stdout, r.stderr)
assert subprocess.run([sys.executable, "-I", xdrive, "origin", "absent"]).returncode == 1
x.XDestroyWindow(d, lead); x.XDestroyWindow(d, big); x.XSync(d, 0)

# xdrive.py origin on a window destroyed between the lookup and the translation: exit 1, nothing on stdout
import contextlib, io, runpy
gone = xlib.create_window(d, root, 0, 0, 20, 20, 0)
x.XDestroyWindow(d, gone); x.XSync(d, 0)
saved = (sys.argv, xlib.toplevel_window)
sys.argv, xlib.toplevel_window = ["xdrive.py", "origin", "gone"], lambda display, m: (gone, "gone")
out, err = io.StringIO(), io.StringIO()
try:
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        runpy.run_path(xdrive, run_name="__main__")
    code = None
except SystemExit as e:
    code = e.code
finally:
    sys.argv, xlib.toplevel_window = saved
assert (code, out.getvalue()) == (1, ""), (code, out.getvalue(), err.getvalue())
assert "gone" in err.getvalue()

# every children array from XQueryTree is freed
frees = []
real = x.XFree
x.XFree = lambda p: (frees.append(p), real(p))[1]
xlib.children(d, root)
x.XFree = real
assert frees, "children array not freed"

img = xlib.get_image(d, 12, 12, 1, 1)
assert img
raw = ctypes.cast(img, ctypes.POINTER(xlib.XImage)).contents
assert bytes(raw.data[0:3]) == b"\x00\xff\x00", bytes(raw.data[0:4])  # BGRX green
x.XDestroyImage(img)

before = x.XGetKeyboardMapping(d, 255, 1, ctypes.byref(ctypes.c_int()))[0]
xlib.press_remapped(d, ord("a"))
xlib.restore_keycode()
assert x.XGetKeyboardMapping(d, 255, 1, ctypes.byref(ctypes.c_int()))[0] == before, "keymap not restored"
PY
  # no usable display: one clear line, non-zero
  out=$(DISPLAY=:9999 python3 -I "$here/find_window_title.py" x 2>&1); rc=$?
  [ "$rc" -ne 0 ] && [ "$(printf '%s\n' "$out" | wc -l)" -eq 1 ] || fail "bad display handling (rc=$rc): $out"
  DISPLAY=:9999 python3 -I "$here/close_window.py" >/dev/null 2>&1; [ $? -eq 2 ] || fail "close_window should exit 2"
  # xlib that cannot load (missing libX11): a setup failure, exit 2, not "no such window" (1)
  stub=$(mktemp -d)
  cp "$here/close_window.py" "$stub/"
  echo 'raise OSError("libX11.so.6: cannot open shared object file")' >"$stub/xlib.py"
  python3 -I "$stub/close_window.py" >/dev/null 2>&1; rc=$?
  rm -rf "$stub"
  [ "$rc" -eq 2 ] || fail "close_window with unloadable xlib should exit 2, got $rc"
}
if [ "${1:-}" = --cases ]; then cases; exit 0; fi
command -v xvfb-run >/dev/null || fail "xvfb-run not found"
xvfb-run -a -s "-noreset -screen 0 1024x768x24" bash "$self" --cases || exit 1
echo "x11_helpers_test: ok"
