"""Redimensionne la fenêtre X11 de premier niveau d'un titre : `resize_window.py TITRE LARGEUR HAUTEUR`.

Code 0 si la fenêtre existe, 1 sinon. Sans gestionnaire de fenêtres (Xvfb), la demande s'applique telle quelle.
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib

x11 = xlib.x11
x11.XResizeWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_uint, ctypes.c_uint]


def main():
    title, width, height = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    display = xlib.open_display()
    for window in xlib.children(display, x11.XDefaultRootWindow(display)):
        if xlib.title_of(display, window) == title:
            x11.XResizeWindow(display, window, width, height)
            x11.XSync(display, 0)
            return 0
    return 1


sys.exit(main())
