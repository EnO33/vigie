"""Liste les fenêtres X11 mappées sous la racine (libX11) : `window_tree.py`, une ligne par fenêtre.

Format : `profondeur x y largeur hauteur titre`, coordonnées relatives au parent. Sert aux scénarios
du shell à relever les bornes de la barre et de la vue active ; sans x11-utils.
"""

import ctypes
import sys

x11 = ctypes.CDLL("libX11.so.6")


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
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XGetWindowAttributes.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(Attributes)]
x11.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
x11.XQueryTree.argtypes = [
    ctypes.c_void_p,
    ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)),
    ctypes.POINTER(ctypes.c_uint),
]
x11.XFree.argtypes = [ctypes.c_void_p]


def walk(display, window, depth):
    attrs = Attributes()
    if not x11.XGetWindowAttributes(display, window, ctypes.byref(attrs)) or attrs.map_state != IS_VIEWABLE:
        return
    name = ctypes.c_char_p()
    title = ""
    if x11.XFetchName(display, window, ctypes.byref(name)) and name.value is not None:
        title = name.value.decode("utf-8", "replace")
        x11.XFree(name)
    print(depth, attrs.x, attrs.y, attrs.width, attrs.height, title)
    root, parent = ctypes.c_ulong(), ctypes.c_ulong()
    children = ctypes.POINTER(ctypes.c_ulong)()
    count = ctypes.c_uint()
    if not x11.XQueryTree(
        display, window, ctypes.byref(root), ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count)
    ):
        return
    kids = [children[i] for i in range(count.value)]
    if children:
        x11.XFree(children)
    for kid in kids:
        walk(display, kid, depth + 1)


display = x11.XOpenDisplay(None)
if not display:
    sys.exit(1)
walk(display, x11.XDefaultRootWindow(display), 0)
