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


class Attributes(ctypes.Structure):
    _fields_ = [(n, ctypes.c_int) for n in ("x", "y", "width", "height", "border_width", "depth")] + [
        ("visual", ctypes.c_void_p),
        ("root", ctypes.c_ulong),
        ("klass", ctypes.c_int),
        ("bit_gravity", ctypes.c_int),
        ("win_gravity", ctypes.c_int),
        ("backing_store", ctypes.c_int),
        ("backing_planes", ctypes.c_ulong),
        ("backing_pixel", ctypes.c_ulong),
        ("save_under", ctypes.c_int),
        ("colormap", ctypes.c_ulong),
        ("map_installed", ctypes.c_int),
        ("map_state", ctypes.c_int),
        ("all_event_masks", ctypes.c_long),
        ("your_event_mask", ctypes.c_long),
        ("do_not_propagate_mask", ctypes.c_long),
        ("override_redirect", ctypes.c_int),
        ("screen", ctypes.c_void_p),
    ]


IS_VIEWABLE = 2
x11.XGetWindowAttributes.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(Attributes)]


def walk(display, window, depth):
    attrs = Attributes()
    if not x11.XGetWindowAttributes(display, window, ctypes.byref(attrs)) or attrs.map_state != IS_VIEWABLE:
        return
    print(depth, attrs.x, attrs.y, attrs.width, attrs.height, xlib.title_of(display, window) or "")
    for kid in xlib.children(display, window):
        walk(display, kid, depth + 1)


display = xlib.open_display()
walk(display, x11.XDefaultRootWindow(display), 0)
