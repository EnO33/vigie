"""A dock window with a left strut and a maximize request, for the compact-mode dock check (#1117, #1162 point 5).

  dock_window.py dock WIDTH    maps a WIDTH-px wide, full-height dock window at x = 0 (_NET_WM_WINDOW_TYPE_DOCK, left strut
                               of WIDTH px) and holds it until killed. Exit 1: the window manager did not take the strut.
  dock_window.py maximize      asks the window manager to maximize the Vigie window (title starting with "in=").
                               Exit 1: no Vigie window.
"""

import ctypes
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib
from xlib import x11

display = xlib.open_display()
root = x11.XDefaultRootWindow(display)
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XChangeProperty.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
                                ctypes.c_void_p, ctypes.c_int]
x11.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.c_void_p]
x11.XDefaultScreen.argtypes = [ctypes.c_void_p]
x11.XDisplayHeight.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XMapWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
XA_ATOM, XA_CARDINAL = 4, 6
CLIENT_MESSAGE, SUBSTRUCTURE_MASK = 33, (1 << 19) | (1 << 20)  # SubstructureNotify | SubstructureRedirect


class ClientMessage(ctypes.Structure):
    _fields_ = [("type", ctypes.c_int), ("serial", ctypes.c_ulong), ("send_event", ctypes.c_int),
                ("display", ctypes.c_void_p), ("window", ctypes.c_ulong), ("message_type", ctypes.c_ulong),
                ("format", ctypes.c_int), ("data", ctypes.c_long * 5)]


def atom(name):
    return x11.XInternAtom(display, name, 0)


def dock(width):
    height = x11.XDisplayHeight(display, x11.XDefaultScreen(display))
    window = xlib.create_window(display, root, 0, 0, width, height, 0x808080)
    kind = (ctypes.c_ulong * 1)(atom(b"_NET_WM_WINDOW_TYPE_DOCK"))
    x11.XChangeProperty(display, window, atom(b"_NET_WM_WINDOW_TYPE"), XA_ATOM, 32, 0, kind, 1)
    strut = (ctypes.c_ulong * 12)(width, 0, 0, 0, 0, height, 0, 0, 0, 0, 0, 0)  # left, right, top, bottom, left_start_y, left_end_y, ...
    x11.XChangeProperty(display, window, atom(b"_NET_WM_STRUT_PARTIAL"), XA_CARDINAL, 32, 0, strut, 12)
    x11.XMapWindow(display, window)
    x11.XFlush(display)
    while True:
        time.sleep(1)


def maximize():
    found = xlib.find_window(display, lambda title: title.startswith("in="))
    if not found:
        sys.exit(1)
    event = ClientMessage(CLIENT_MESSAGE, 0, 1, None, found[0], atom(b"_NET_WM_STATE"), 32,
                          (ctypes.c_long * 5)(1, atom(b"_NET_WM_STATE_MAXIMIZED_HORZ"), atom(b"_NET_WM_STATE_MAXIMIZED_VERT"), 1, 0))
    x11.XSendEvent(display, root, 0, SUBSTRUCTURE_MASK, ctypes.byref(event))
    x11.XSync(display, 0)


if len(sys.argv) == 3 and sys.argv[1] == "dock":
    dock(int(sys.argv[2]))
elif len(sys.argv) == 2 and sys.argv[1] == "maximize":
    maximize()
else:
    sys.exit(__doc__)
