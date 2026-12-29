"""Maps an override-redirect window of another X client over a screen rectangle (test fixture).

`cover_window.py X Y W H` (device px, root coordinates): prints `ready` once the window is mapped
on top, then waits for stdin to close and exits. Override-redirect keeps the window manager out,
so the cover is on top whatever the WM. Exit 2 if Xlib or the display is unusable.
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
CW_OVERRIDE_REDIRECT = 1 << 9


class SetWindowAttributes(ctypes.Structure):
    _fields_ = [
        ("background_pixmap", ctypes.c_ulong),
        ("background_pixel", ctypes.c_ulong),
        ("border_pixmap", ctypes.c_ulong),
        ("border_pixel", ctypes.c_ulong),
        ("bit_gravity", ctypes.c_int),
        ("win_gravity", ctypes.c_int),
        ("backing_store", ctypes.c_int),
        ("backing_planes", ctypes.c_ulong),
        ("backing_pixel", ctypes.c_ulong),
        ("save_under", ctypes.c_int),
        ("event_mask", ctypes.c_long),
        ("do_not_propagate_mask", ctypes.c_long),
        ("override_redirect", ctypes.c_int),
        ("colormap", ctypes.c_ulong),
        ("cursor", ctypes.c_ulong),
    ]


x11.XCreateWindow.restype = ctypes.c_ulong
x11.XCreateWindow.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint,
    ctypes.c_uint, ctypes.c_int, ctypes.c_uint, ctypes.c_void_p, ctypes.c_ulong,
    ctypes.POINTER(SetWindowAttributes),
]
x11.XMapRaised.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]

if len(sys.argv) != 5:
    print("usage: cover_window.py X Y W H", file=sys.stderr)
    sys.exit(2)
x, y, w, h = (int(a) for a in sys.argv[1:])
display = xlib.open_display(2)
attrs = SetWindowAttributes(override_redirect=1)
# depth 0, class InputOutput (1), visual CopyFromParent (NULL).
window = x11.XCreateWindow(display, x11.XDefaultRootWindow(display), x, y, w, h, 0, 0, 1, None,
                           CW_OVERRIDE_REDIRECT, ctypes.byref(attrs))
x11.XMapRaised(display, window)
x11.XSync(display, 0)
print("ready", flush=True)
sys.stdin.read()
