"""Liste les fenêtres X11 mappées sous la racine (libX11) : `window_tree.py`, une ligne par fenêtre.

Format : `profondeur x y largeur hauteur titre`, coordonnées relatives au parent. Sert aux scénarios
du shell à relever les bornes de la barre et de la vue active ; sans x11-utils.
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib

x11 = xlib.x11


def walk(display, window, depth):
    attrs = xlib.Attributes()
    if not x11.XGetWindowAttributes(display, window, ctypes.byref(attrs)) or attrs.map_state != xlib.IS_VIEWABLE:
        return
    print(depth, attrs.x, attrs.y, attrs.width, attrs.height, xlib.title_of(display, window) or "")
    for kid in xlib.children(display, window):
        walk(display, kid, depth + 1)


display = xlib.open_display()
walk(display, x11.XDefaultRootWindow(display), 0)
