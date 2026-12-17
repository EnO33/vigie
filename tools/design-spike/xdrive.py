"""Pointer and window helpers for compact.sh (libX11/libXtst through tools/engine/xlib.py).

  xdrive.py move X Y          moves the pointer to (X, Y) of the root, no click
  xdrive.py origin TITLE      prints "X Y": root coordinates of the client area of the largest window titled TITLE
Exit 0 done, 1 window not found or gone, 2 usage.
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "engine"))  # python3 -I
import xlib

x11, xtst = xlib.x11, xlib.xtst
xlib.ignore_x_errors()  # a window can vanish during the walk (BadWindow)
x11.XTranslateCoordinates.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
]


def main():
    args = sys.argv[1:]
    if len(args) == 3 and args[0] == "move" and args[1].isdigit() and args[2].isdigit():
        display = xlib.open_display()
        xtst.XTestFakeMotionEvent(display, -1, int(args[1]), int(args[2]), 0)
        x11.XFlush(display)
        return 0
    if len(args) == 2 and args[0] == "origin":
        display = xlib.open_display()
        root = x11.XDefaultRootWindow(display)
        found = xlib.toplevel_window(display, lambda title: title == args[1])
        if found is None:
            return 1
        x, y, child = ctypes.c_int(), ctypes.c_int(), ctypes.c_ulong()
        errors = xlib.x_error_count
        translated = x11.XTranslateCoordinates(display, found[0], root, 0, 0,
                                               ctypes.byref(x), ctypes.byref(y), ctypes.byref(child))
        x11.XSync(display, 0)
        if not translated or xlib.x_error_count != errors:
            print(f"xdrive: window {args[1]!r} is gone", file=sys.stderr)
            return 1
        print(x.value, y.value)
        return 0
    print(__doc__, file=sys.stderr)
    return 2


sys.exit(main())
