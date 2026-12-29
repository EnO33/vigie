"""Maps an override-redirect window of another X client over a screen rectangle (test fixture).

`cover_window.py X Y W H` (device px, root coordinates): prints `ready` once the window is mapped
on top, then waits for stdin to close and exits. Override-redirect keeps the window manager out,
so the cover is on top whatever the WM. Exit 2 if the arguments, Xlib, the display or an X request are unusable.
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
try:
    import xlib
except (ImportError, OSError) as error:
    print(f"cover_window: cannot load Xlib: {error}", file=sys.stderr)
    sys.exit(2)

x11 = xlib.x11

if len(sys.argv) != 5:
    print("usage: cover_window.py X Y W H", file=sys.stderr)
    sys.exit(2)
try:
    x, y, w, h = (int(a) for a in sys.argv[1:])
except ValueError:
    print("usage: cover_window.py X Y W H (integers)", file=sys.stderr)
    sys.exit(2)
display = xlib.open_display(2)
xlib.ignore_x_errors()
errors_before = xlib.x_error_count
attrs = xlib.SetWindowAttributes(override_redirect=1)
# depth 0, class InputOutput (1), visual CopyFromParent (NULL).
window = x11.XCreateWindow(display, x11.XDefaultRootWindow(display), x, y, w, h, 0, 0, 1, None,
                           xlib.CW_OVERRIDE_REDIRECT, ctypes.byref(attrs))
x11.XMapRaised(display, window)
x11.XSync(display, 0)
if xlib.x_error_count != errors_before:
    print("cover_window: the X server refused the cover window (bad geometry?)", file=sys.stderr)
    sys.exit(2)
print("ready", flush=True)
sys.stdin.read()
