#!/usr/bin/env bash
# Test of wm_focus_scenario.sh: it passes under openbox, and refuses to run (never skips) without it.
set -uo pipefail
self=$(readlink -f "$0"); cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }

# wm_probe.py hash --samples: one process, distinct digests; bad arguments refused with exit 2, a message and no stdout.
# One Xvfb for all the cases: the test re-runs itself under xvfb-run with --static.
static_cases() {
  probe_static() { python3 -I ./wm_probe.py hash 0 0 50 50 "$@"; }
  local out rc err bad errf; errf=$(mktemp) || fail "mktemp failed"; trap 'rm -f "$errf"' RETURN
  # Guards without a window manager (bare Xvfb, no Vigie window): both must refuse, never pass.
  python3 -I ./wm_probe.py wm && fail "'wm' passed without a window manager"
  python3 -I ./wm_probe.py active && fail "'active' passed without a Vigie window"
  # A fake Openbox (name on the check window) while the input focus is still PointerRoot: 'wm' must refuse (#342);
  # focus on a stray client window must refuse too; only the focus on the check window passes. The focus None case
  # cannot be set from here without a real WM: not covered. The root property is removed on exit, pass or fail:
  # the Xvfb is shared with the later cases.
  python3 -I -B - "$PWD" <<'PY' || fail "'wm' must wait for the focus on the WM's check window (#342)"
import ctypes, subprocess, sys
sys.path.insert(0, sys.argv[1])
import xlib
x = xlib.x11
d = xlib.open_display()
U = ctypes.c_ulong
root = x.XDefaultRootWindow(d)
atom = lambda n: x.XInternAtom(d, n, 0)
check, stray = xlib.create_window(d, root, 0, 0, 10, 10), xlib.create_window(d, root, 20, 0, 10, 10)
run = lambda: subprocess.run([sys.executable, "-I", "./wm_probe.py", "wm"]).returncode
try:
    x.XChangeProperty(d, root, atom(b"_NET_SUPPORTING_WM_CHECK"), 33, 32, 0, ctypes.string_at(ctypes.byref(U(check)), ctypes.sizeof(U)), 1)
    x.XChangeProperty(d, check, atom(b"_NET_WM_NAME"), atom(b"UTF8_STRING"), 8, 0, b"Openbox", 7)
    x.XSync(d, 0)
    assert run() == 1, "wm passed with focus PointerRoot"
    x.XMapWindow(d, stray)
    x.XSetInputFocus(d, stray, 1, 0)
    x.XSync(d, 0)
    assert run() == 1, "wm passed with the focus on a stray client window"
    x.XMapWindow(d, check)
    x.XSetInputFocus(d, check, 1, 0)
    x.XSync(d, 0)
    assert run() == 0, "wm refused with the focus on the check window"
finally:
    x.XDeleteProperty(d, root, atom(b"_NET_SUPPORTING_WM_CHECK"))
    x.XSync(d, 0)
    # Asked of the root directly: 'wm' on a dead check window ID dies on BadWindow and would prove nothing. Same
    # connection: this server drops the root property when the client exits, so only here does the delete show.
    kind, fmt, items, after, data = U(), ctypes.c_int(), U(), U(), ctypes.c_void_p()
    x.XGetWindowProperty(ctypes.c_void_p(d), U(root), U(atom(b"_NET_SUPPORTING_WM_CHECK")), 0, 1, 0, U(0), ctypes.byref(kind),
                         ctypes.byref(fmt), ctypes.byref(items), ctypes.byref(after), ctypes.byref(data))
    assert kind.value == 0, "the fake Openbox left _NET_SUPPORTING_WM_CHECK on the root window"
PY
  # 'state' (#832): no window gives vigie=none and exit 0; a Vigie-titled window gives its own fields.
  out=$(python3 -I ./wm_probe.py state); rc=$?
  [ "$rc" -eq 0 ] && grep -q ' vigie=none ' <<<"$out" && grep -qE '^focus=[0-9]+ ' <<<"$out" || fail "'state' without a window: rc=$rc, '$out'"
  python3 -I -B - "$PWD" <<'PY' || fail "'state' must describe the Vigie window"
import re, subprocess, sys, ctypes
sys.path.insert(0, sys.argv[1])
import xlib
x = xlib.x11
x.XDestroyWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
d = xlib.open_display()
w = xlib.create_window(d, x.XDefaultRootWindow(d), 10, 20, 50, 50)
try:
    x.XStoreName(d, w, b"in=x|f=false")
    x.XMapWindow(d, w); x.XSync(d, 0)
    r = subprocess.run([sys.executable, "-I", "./wm_probe.py", "state"], capture_output=True, text=True)
    assert r.returncode == 0, r
    assert f"vigie={w} origin=10,20 " in r.stdout and r.stdout.strip().endswith("title=in=x|f=false"), r.stdout
    assert re.search(r"^focus=\d+ .* pointer=\d+,\d+ ", r.stdout), r.stdout
finally:
    x.XDestroyWindow(d, w); x.XSync(d, 0)
PY
  # AC 4: a Vigie window that vanished between lookup and read gives origin=? and exit 0, not origin=0,0.
  out=$(python3 -I -B - "$PWD" <<'PY'
import runpy, sys
sys.path.insert(0, sys.argv[1])
import xlib
xlib.find_window = lambda display, matches: (0x3fffff0, "in=x|f=false")
sys.argv = ["wm_probe.py", "state"]
runpy.run_path("./wm_probe.py", run_name="__main__")
PY
  ); rc=$?
  [ "$rc" -eq 0 ] && grep -q ' origin=? ' <<<"$out" || fail "'state' with a dead window id should give origin=? and exit 0 (rc=$rc, '$out')"
  # The fake Openbox left nothing behind: a later case must see a bare display.
  # A Vigie-titled window mapped with no window manager: 'active' must reach its comparison and answer exactly 1.
  python3 -I -B - "$PWD" <<'PY' &
import ctypes, sys, time
sys.path.insert(0, sys.argv[1])
import xlib
x = xlib.x11
d = xlib.open_display()
w = xlib.create_window(d, x.XDefaultRootWindow(d), 10, 10, 50, 50)
x.XStoreName(d, w, b"in=|f=false")
x.XMapWindow(d, w); x.XSync(d, 0)
time.sleep(30)
PY
  local win=$!
  for _ in $(seq 50); do python3 -I ./wm_probe.py title >/dev/null 2>&1 && break; sleep 0.1; done
  python3 -I ./wm_probe.py title >/dev/null 2>&1 || { kill "$win"; fail "test window never appeared"; }
  python3 -I ./wm_probe.py active 2>"$errf"; rc=$?
  kill "$win"; wait "$win" 2>/dev/null
  [ "$rc" -eq 1 ] && [ ! -s "$errf" ] || fail "'active' with an unmanaged Vigie window should exit 1 silently (rc=$rc, err=$(cat "$errf"))"
  out=$(probe_static --samples 3 --interval 0) || fail "hash --samples 3 failed"
  [ -n "$out" ] && [ "$(wc -l <<<"$out")" -eq 1 ] || fail "static screen should give one digest, got: '$out'"
  for bad in "--samples 0" "--samples 51" "--samples 3 --interval -1" "--samples 3 --interval 2" \
             "--samples" "--samples 3 --interval" "--bogus 1" "--samples x"; do
    out=$(probe_static $bad 2>"$errf"); rc=$?
    err=$(cat "$errf")
    [ "$rc" -eq 2 ] && [ -z "$out" ] && [ -n "$err" ] || fail "'$bad' should exit 2 with a message and no output (rc=$rc, out=$out, err=$err)"
  done
}
if [ "${1:-}" = --static ]; then static_cases; exit 0; fi
# No openbox on PATH: failure with a clear message.
out=$(PATH=/nonexistent /bin/bash ./wm_focus_scenario.sh 2>&1) && fail "scenario passed without openbox"
case $out in *"openbox not found"*) ;; *) fail "unclear message without openbox: $out" ;; esac

# The scenario stops with a clear message when openbox runs but does not manage the display (a stub that only sleeps).
stub=$(mktemp -d) || fail "mktemp failed"; trap 'rm -rf "$stub"' EXIT
printf '#!/bin/sh\nexec sleep 60\n' >"$stub/openbox"; chmod +x "$stub/openbox"
out=$(PATH="$stub:$PATH" xvfb-run -a dbus-run-session -- ./wm_focus_scenario.sh --inner 2>&1) && fail "scenario passed with a window manager stub"
case $out in *"openbox did not take over the display"*"input focus is not on that check window yet"*) ;; *) fail "unclear message with a stub window manager: $out" ;; esac

xvfb-run -a bash "$self" --static || exit 1

# The scenario itself: it checks that openbox manages the Vigie window (_NET_ACTIVE_WINDOW) before any case.
./wm_focus_scenario.sh || fail "wm_focus_scenario.sh failed"
echo "wm_focus_scenario_test: ok"
