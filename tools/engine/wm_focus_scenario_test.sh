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
  # once the focus is on a window it must pass. The focus None case cannot be set from here without a real WM: not covered.
  python3 -I -B - "$PWD" <<'PY' || fail "'wm' must wait for the WM's startup input focus (#342)"
import ctypes, subprocess, sys
sys.path.insert(0, sys.argv[1])
import xlib
x = xlib.x11
d = xlib.open_display()
U, V, I = ctypes.c_ulong, ctypes.c_void_p, ctypes.c_int
x.XCreateSimpleWindow.restype = U
x.XCreateSimpleWindow.argtypes = [V, U, I, I, ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, U, U]
x.XChangeProperty.argtypes = [V, U, U, U, I, I, ctypes.c_char_p, I]
x.XMapWindow.argtypes = [V, U]
x.XSetInputFocus.argtypes = [V, U, I, U]
root = x.XDefaultRootWindow(d)
w = x.XCreateSimpleWindow(d, root, 0, 0, 10, 10, 0, 0, 0)
atom = lambda n: x.XInternAtom(d, n, 0)
x.XChangeProperty(d, root, atom(b"_NET_SUPPORTING_WM_CHECK"), 33, 32, 0, ctypes.string_at(ctypes.byref(U(w)), 8), 1)
x.XChangeProperty(d, w, atom(b"_NET_WM_NAME"), atom(b"UTF8_STRING"), 8, 0, b"Openbox", 7)
x.XSync(d, 0)
run = lambda: subprocess.run([sys.executable, "-I", "./wm_probe.py", "wm"]).returncode
assert run() == 1, "wm passed with focus PointerRoot"
x.XMapWindow(d, w)
x.XSetInputFocus(d, w, 1, 0)
x.XSync(d, 0)
assert run() == 0, "wm refused with the focus on a window"
PY
  # A Vigie-titled window mapped with no window manager: 'active' must reach its comparison and answer exactly 1.
  python3 -I -B - "$PWD" <<'PY' &
import ctypes, sys, time
sys.path.insert(0, sys.argv[1])
import xlib
x = xlib.x11
d = xlib.open_display()
x.XCreateSimpleWindow.restype = ctypes.c_ulong
x.XCreateSimpleWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_int] * 2 + [ctypes.c_uint] * 3 + [ctypes.c_ulong] * 2
x.XStoreName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_char_p]
x.XMapWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
w = x.XCreateSimpleWindow(d, x.XDefaultRootWindow(d), 10, 10, 50, 50, 0, 0, 0)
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
case $out in *"openbox did not take over the display"*) ;; *) fail "unclear message with a stub window manager: $out" ;; esac

xvfb-run -a bash "$self" --static || exit 1

# The scenario itself: it checks that openbox manages the Vigie window (_NET_ACTIVE_WINDOW) before any case.
./wm_focus_scenario.sh || fail "wm_focus_scenario.sh failed"
echo "wm_focus_scenario_test: ok"
