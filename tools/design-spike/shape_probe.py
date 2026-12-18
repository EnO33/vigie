"""Prints the X11 Shape bounding rectangles of the native page window: `shape_probe.py TITLE`.

Finds the toplevel titled TITLE (largest viewable), takes its largest child, and prints
"WxH at X,Y: N rects; first rows: ..." from XShapeGetRectangles (libXext through ctypes).
"""
import ctypes
import ctypes.util
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "engine"))  # python3 -I
import xlib

x11 = xlib.x11
xext = ctypes.CDLL(ctypes.util.find_library("Xext"))
xlib.ignore_x_errors()


class Rect(ctypes.Structure):
    _fields_ = [("x", ctypes.c_short), ("y", ctypes.c_short), ("width", ctypes.c_ushort), ("height", ctypes.c_ushort)]


class Attr(ctypes.Structure):
    _fields_ = [("x", ctypes.c_int), ("y", ctypes.c_int), ("width", ctypes.c_int), ("height", ctypes.c_int)] + [("pad", ctypes.c_byte * 96)]


xext.XShapeGetRectangles.restype = ctypes.POINTER(Rect)
xext.XShapeGetRectangles.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int)]
x11.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
                           ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)), ctypes.POINTER(ctypes.c_uint)]
x11.XGetWindowAttributes.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_void_p]


def main():
    display = xlib.open_display()
    found = xlib.toplevel_window(display, lambda t: t == sys.argv[1])
    if found is None:
        print("no window")
        return 1
    top = found[0]
    root, parent, kids, n = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
    x11.XQueryTree(display, top, ctypes.byref(root), ctypes.byref(parent), ctypes.byref(kids), ctypes.byref(n))
    for i in range(n.value):
        a = Attr()
        x11.XGetWindowAttributes(display, kids[i], ctypes.byref(a))
        if a.width < 50:
            continue
        count, order = ctypes.c_int(), ctypes.c_int()
        rects = xext.XShapeGetRectangles(display, kids[i], 0, ctypes.byref(count), ctypes.byref(order))
        rows = [(r.x, r.y, r.width, r.height) for r in rects[: min(count.value, 3)]] if rects else []
        last = [(r.x, r.y, r.width, r.height) for r in rects[max(count.value - 2, 0): count.value]] if rects else []
        print(f"child {kids[i]:#x} {a.width}x{a.height} at {a.x},{a.y}: {count.value} rects; first {rows}; last {last}")
    # Which X window owns the top-left corner pixel? (XTranslateCoordinates to the root's child under that point.)
    if len(sys.argv) == 4:
        root_win = x11.XDefaultRootWindow(display)
        x, y = int(sys.argv[2]), int(sys.argv[3])
        cx, cy, child = ctypes.c_int(), ctypes.c_int(), ctypes.c_ulong()
        w = root_win
        x11.XTranslateCoordinates.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
                                              ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong)]
        chain = []
        while True:
            x11.XTranslateCoordinates(display, w, w, x, y, ctypes.byref(cx), ctypes.byref(cy), ctypes.byref(child))
            if not child.value:
                break
            chain.append(hex(child.value))
            x11.XTranslateCoordinates(display, w, child.value, x, y, ctypes.byref(cx), ctypes.byref(cy), ctypes.byref(child))
            w, x, y = child.value if child.value else w, cx.value, cy.value
            w = int(chain[-1], 16)
            child = ctypes.c_ulong()
        print(f"window chain under ({sys.argv[2]},{sys.argv[3]}): {chain}")
    return 0


sys.exit(main())
