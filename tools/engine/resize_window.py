"""Redimensionne la fenêtre X11 de premier niveau d'un titre : `resize_window.py TITRE LARGEUR HAUTEUR`.

Code 0 si la fenêtre existe, 1 sinon. Sans gestionnaire de fenêtres (Xvfb), la demande s'applique telle quelle.
"""

import ctypes
import sys

x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
x11.XQueryTree.argtypes = [
    ctypes.c_void_p,
    ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)),
    ctypes.POINTER(ctypes.c_uint),
]
x11.XResizeWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_uint, ctypes.c_uint]
x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XFree.argtypes = [ctypes.c_void_p]


def main():
    title, width, height = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    display = x11.XOpenDisplay(None)
    if not display:
        return 1
    root, parent = ctypes.c_ulong(), ctypes.c_ulong()
    children = ctypes.POINTER(ctypes.c_ulong)()
    count = ctypes.c_uint()
    if not x11.XQueryTree(
        display, x11.XDefaultRootWindow(display), ctypes.byref(root), ctypes.byref(parent),
        ctypes.byref(children), ctypes.byref(count),
    ):
        return 1
    for window in [children[i] for i in range(count.value)]:
        name = ctypes.c_char_p()
        if x11.XFetchName(display, window, ctypes.byref(name)) and name.value is not None:
            found = name.value.decode("utf-8", "replace") == title
            x11.XFree(name)
            if found:
                x11.XResizeWindow(display, window, width, height)
                x11.XSync(display, 0)
                return 0
    return 1


sys.exit(main())
