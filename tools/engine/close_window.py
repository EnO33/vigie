"""Sends WM_DELETE_WINDOW (what a window manager's close button sends) to the window titled `Vigie`.

`close_window.py`: exit 0 if the message was sent, 1 if no such window or the send failed, 2 if the display
cannot be opened.

Several windows advertise the protocol: GDK keeps a tiny unmapped "leader" window (10x10, titled with the
program name, `vigie-shell`) next to the real top-level, titled `Vigie`. Sending to the leader is ignored,
which is what made #229 look like "the close request is not honoured under Xvfb".
"""

import ctypes
import sys

x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_void_p] * 4
x11.XGetWMProtocols.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_void_p, ctypes.c_void_p]
x11.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
x11.XSetErrorHandler.restype = ctypes.c_void_p
x11.XSendEvent.restype = ctypes.c_int
x11.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.c_void_p]
x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XFree.argtypes = [ctypes.c_void_p]

TITLE = b"Vigie"
# A window destroyed mid-walk raises BadWindow; the default handler would exit the process.
ERROR_HANDLER = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(lambda _display, _event: 0)


class ClientMessage(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("window", ctypes.c_ulong),
        ("message_type", ctypes.c_ulong),
        ("format", ctypes.c_int),
        ("data", ctypes.c_long * 5),
    ]


class Event(ctypes.Union):
    _fields_ = [("client", ClientMessage), ("pad", ctypes.c_long * 24)]


CLIENT_MESSAGE = 33


def descendants(display, window):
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
        yield kid
        yield from descendants(display, kid)


def has_title(display, window):
    name = ctypes.c_char_p()
    if not x11.XFetchName(display, window, ctypes.byref(name)) or name.value is None:
        return False
    found = name.value == TITLE
    x11.XFree(name)
    return found


def accepts_delete(display, window, delete):
    protocols = ctypes.POINTER(ctypes.c_ulong)()
    count = ctypes.c_int()
    if not x11.XGetWMProtocols(display, window, ctypes.byref(protocols), ctypes.byref(count)):
        return False
    found = any(protocols[i] == delete for i in range(count.value))
    x11.XFree(protocols)
    return found


def main():
    display = x11.XOpenDisplay(None)
    if not display:
        return 2
    x11.XSetErrorHandler(ERROR_HANDLER)
    protocols = x11.XInternAtom(display, b"WM_PROTOCOLS", 0)
    delete = x11.XInternAtom(display, b"WM_DELETE_WINDOW", 0)
    target = next(
        (w for w in descendants(display, x11.XDefaultRootWindow(display)) if has_title(display, w) and accepts_delete(display, w, delete)),
        None,
    )
    if target is None:
        return 1
    event = Event()
    event.client.type = CLIENT_MESSAGE
    event.client.window = target
    event.client.message_type = protocols
    event.client.format = 32
    event.client.data[0] = delete
    sent = x11.XSendEvent(display, target, 0, 0, ctypes.byref(event))
    x11.XSync(display, 0)
    return 0 if sent else 1


sys.exit(main())
