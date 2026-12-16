"""Pointer and window helpers for compact.sh (libX11/libXtst through tools/engine/xlib.py).

  xdrive.py move X Y          moves the pointer to (X, Y) of the root, no click
  xdrive.py origin TITLE      prints "X Y": root coordinates of the client area of the largest window titled TITLE
Exit 0 done, 1 window not found, 2 usage.
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "engine"))  # python3 -I
import xlib

x11, xtst = xlib.x11, xlib.xtst
xlib.ignore_x_errors()  # a window can vanish during the walk (BadWindow)
x11.XGetGeometry.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_void_p] * 7
x11.XTranslateCoordinates.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
]


def area(display, window):
    root, x, y = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_int()
    w, h, border, depth = (ctypes.c_uint() for _ in range(4))
    if not x11.XGetGeometry(display, window, ctypes.byref(root), ctypes.byref(x), ctypes.byref(y),
                     ctypes.byref(w), ctypes.byref(h), ctypes.byref(border), ctypes.byref(depth)):
        return 0
    return w.value * h.value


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
        found = [w for w in xlib.descendants(display, root) if xlib.title_of(display, w) == args[1]]
        if not found:
            return 1
        x, y, child = ctypes.c_int(), ctypes.c_int(), ctypes.c_ulong()
        x11.XTranslateCoordinates(display, max(found, key=lambda w: area(display, w)), root, 0, 0,
                                  ctypes.byref(x), ctypes.byref(y), ctypes.byref(child))
        print(x.value, y.value)
        return 0
    print(__doc__, file=sys.stderr)
    return 2


sys.exit(main())
