#!/usr/bin/env bash
# Test of ui_drive.py and xtest_input.py: window lookup retry, keycode restore, text validation before typing.
# One Xvfb for the cases: the test re-runs itself under xvfb-run (24-bit screen: the drivers read BGRX).
set -uo pipefail
self=$(readlink -f "$0"); cd "$(dirname "$0")"; here=$PWD
fail() { echo "FAIL: $*" >&2; exit 1; }

# Mapping of the spare keycode 255, read from the server.
mapping() {
  python3 -I -B - <<'PY'
import ctypes
x = ctypes.CDLL("libX11.so.6")
x.XOpenDisplay.restype = ctypes.c_void_p
x.XGetKeyboardMapping.restype = ctypes.POINTER(ctypes.c_ulong)
x.XGetKeyboardMapping.argtypes = [ctypes.c_void_p, ctypes.c_ubyte, ctypes.c_int, ctypes.POINTER(ctypes.c_int)]
n = ctypes.c_int()
m = x.XGetKeyboardMapping(x.XOpenDisplay(None), 255, 1, ctypes.byref(n))
print(list(m[: n.value]))
PY
}

tmp=
cases() {
  local out rc before after pid
  tmp=$(mktemp -d) || fail "mktemp failed"; trap 'rm -rf "$tmp"' EXIT
  cp ui_drive.py "$tmp/"
  # Fake window_tree.py: fails for the first two calls, then reports a window at (0, 0).
  cat >"$tmp/window_tree.py" <<PY
import os, sys
path = "$tmp/calls"
n = int(open(path).read()) if os.path.exists(path) else 0
open(path, "w").write(str(n + 1))
if n < 2:
    sys.exit(1)
print("1 0 0 800 600 vigie")
PY
  python3 -I "$tmp/ui_drive.py" shot "$tmp/out.png" || fail "window_geometry should retry past failing window_tree.py"
  [ "$(cat "$tmp/calls")" -ge 3 ] || fail "window_tree.py was not retried"
  [ -s "$tmp/out.png" ] || fail "no screenshot"

  # Keycode 255 restored after typing, and capitals refused.
  before=$(mapping)
  python3 -I "$tmp/ui_drive.py" keys-set 0 abc || fail "keys-set failed"
  after=$(mapping)
  [ "$before" = "$after" ] || fail "keycode 255 not restored: $before -> $after"
  out=$(python3 -I "$tmp/ui_drive.py" keys-set 0 aBc 2>&1); rc=$?
  [ "$rc" -ne 0 ] && case $out in *"capital"*) ;; *) false ;; esac || fail "capital not refused (rc=$rc): $out"
  [ "$(mapping)" = "$before" ] || fail "keycode 255 changed by a refused text"

  # SIGTERM (how measure.sh stops a driver) restores keycode 255 too.
  python3 -I "$tmp/ui_drive.py" keys-cycle 30 & pid=$!
  for _ in $(seq 100); do [ "$(mapping)" != "$before" ] && break; sleep 0.1; done
  [ "$(mapping)" != "$before" ] || { kill "$pid"; fail "driver never remapped keycode 255"; }
  kill -TERM "$pid"; wait "$pid"
  [ "$(mapping)" = "$before" ] || fail "keycode 255 not restored after SIGTERM"

  # Window never found: exits with a message after its deadline.
  printf 'import sys\nsys.exit(1)\n' >"$tmp/window_tree.py"
  out=$(python3 -I "$tmp/ui_drive.py" shot "$tmp/x.png" 2>&1); rc=$?
  [ "$rc" -ne 0 ] && case $out in *"window not found"*) ;; *) false ;; esac || fail "expected 'window not found' (rc=$rc): $out"

  # ui_drive.py: window-relative coordinates, XImage freed, one read per active_row, sleep in wait_pixel.
  python3 -I -B - <<PY || fail "ui_drive.py coordinates / image / sleep checks"
import sys
sys.path.insert(0, "$here")
import ui_drive as u
u.ORIGIN = (100, 50)
reads, moves, frees, sleeps = [], [], [], []
real_get, real_free = u.x11.XGetImage, u.x11.XDestroyImage
u.x11.XGetImage = lambda *a: (reads.append(a[2:4]), real_get(*a))[1]
u.x11.XDestroyImage = lambda i: (frees.append(i), real_free(i))[1]
u.xtst.XTestFakeMotionEvent = lambda d, s, x, y, t: moves.append((x, y))
u.pixel(5, 7)
assert len(frees) == 1, frees
assert reads == [(105, 57)], reads
u.click(1, 2)
assert moves == [(101, 52)], moves
reads.clear(); frees.clear()
u.active_row(600)
assert len(reads) == 1 and len(frees) == 1, (reads, frees)
u.time.sleep = sleeps.append
u.pixel = lambda *a: -1
assert not u.wait_pixel(0, 0, 1, timeout=0.05)
assert sleeps, "wait_pixel busy-waits"
PY

  # xtest_input.py type validates the whole text before the first key event.
  python3 -I -B - <<PY || fail "xtest_input.py typed before validating"
import sys
sys.path.insert(0, "$here")
import xtest_input as x
calls = []
x.xtst.XTestFakeKeyEvent = lambda *a: calls.append(a)
sys.argv = ["xtest_input.py", "type", "ab!c"]
try:
    x.main()
except SystemExit as e:
    assert e.code not in (0, None), e.code
else:
    raise AssertionError("no exit")
assert not calls, calls
PY
}
if [ "${1:-}" = --cases ]; then cases; exit 0; fi
command -v xvfb-run >/dev/null || fail "xvfb-run not found"
xvfb-run -a -s "-noreset -screen 0 1024x768x24" bash "$self" --cases || exit 1
echo "ui_drive_test: ok"
