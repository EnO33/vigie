"""Resizes the largest X11 window with a title: `resize_window.py TITLE WIDTH HEIGHT`.

GTK also creates a 10x10 leader window with the same title, hence the largest match (xlib.toplevel_window).
Exit 0 resized, 1 no such window, 2 usage or no display, 3 the X server refused the resize.
Without a window manager (Xvfb) the request applies as is.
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
    args = sys.argv[1:]
    if len(args) != 3 or not all(a.isascii() and a.isdigit() for a in args[1:]):
        print(__doc__, file=sys.stderr)
        return 2
    title, width, height = args[0], int(args[1]), int(args[2])
    if not 0 < width < 2**16 or not 0 < height < 2**16:
        print(__doc__, file=sys.stderr)
        return 2
    display = xlib.open_display(exit_code=2)
    found = xlib.toplevel_window(display, lambda t: t == title)
    if found is None:
        return 1
    errors = xlib.x_error_count[0]
    x11.XResizeWindow(display, found[0], width, height)
    x11.XSync(display, 0)
    return 0 if xlib.x_error_count[0] == errors else 3


sys.exit(main())
