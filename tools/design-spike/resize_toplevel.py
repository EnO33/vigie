"""Resizes the largest top-level X11 window with a title: `resize_toplevel.py TITLE WIDTH HEIGHT`.

GTK also creates a 10x10 leader window with the same title; `tools/engine/resize_window.py` takes the
first match, which is that leader. Exit 0 if a window was resized, 1 otherwise. Without a window manager
(Xvfb) the request applies as is.
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "engine"))  # python3 -I
import xlib

x11 = xlib.x11
x11.XResizeWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_uint, ctypes.c_uint]
x11.XGetGeometry.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_void_p] * 7


def area(display, window):
    root, x, y = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_int()
    w, h, border, depth = (ctypes.c_uint() for _ in range(4))
    x11.XGetGeometry(display, window, ctypes.byref(root), ctypes.byref(x), ctypes.byref(y),
                     ctypes.byref(w), ctypes.byref(h), ctypes.byref(border), ctypes.byref(depth))
    return w.value * h.value


def main():
    title, width, height = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    display = xlib.open_display()
    matches = [w for w in xlib.children(display, x11.XDefaultRootWindow(display)) if xlib.title_of(display, w) == title]
    if not matches:
        return 1
    x11.XResizeWindow(display, max(matches, key=lambda w: area(display, w)), width, height)
    x11.XSync(display, 0)
    return 0


sys.exit(main())
