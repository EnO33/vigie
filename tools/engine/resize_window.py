"""Resizes the largest top-level X11 window with a title: `resize_window.py TITLE WIDTH HEIGHT`.

GTK also creates a 10x10 leader window with the same title, hence the largest match.
Exit 0 if a window was resized, 1 otherwise. Without a window manager (Xvfb) the request applies as is.
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib

x11 = xlib.x11
xlib.ignore_x_errors()  # a window can vanish during the walk (BadWindow)
x11.XResizeWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_uint, ctypes.c_uint]


def main():
    title, width, height = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    display = xlib.open_display()
    matches = [w for w in xlib.children(display, x11.XDefaultRootWindow(display)) if xlib.title_of(display, w) == title]
    if not matches:
        return 1
    x11.XResizeWindow(display, max(matches, key=lambda w: xlib.area(display, w)), width, height)
    x11.XSync(display, 0)
    return 0


sys.exit(main())
