"""Sends WM_DELETE_WINDOW (what a window manager's close button sends) to the window titled `Vigie`.

`close_window.py`: exit 0 if the message was sent, 1 if no such window or the send failed, 2 if the setup failed
(Xlib cannot be loaded, or the display cannot be opened).

Several windows advertise the protocol: GDK keeps a tiny unmapped "leader" window (10x10, titled with the
program name, `vigie-shell`) next to the real top-level, titled `Vigie`. Sending to the leader is ignored,
which is what made #229 look like "the close request is not honoured under Xvfb".
"""

import ctypes
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
try:
    import xlib
except (ImportError, OSError) as error:  # libX11 or libXtst missing: a setup failure, not "no such window"
    print(f"close_window: cannot load Xlib: {error}", file=sys.stderr)
    sys.exit(2)

x11 = xlib.x11
x11.XGetWMProtocols.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_void_p, ctypes.c_void_p]
x11.XSetErrorHandler.restype = ctypes.c_void_p
x11.XSendEvent.restype = ctypes.c_int
x11.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.c_void_p]

TITLE = "Vigie"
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


def accepts_delete(display, window, delete):
    protocols = ctypes.POINTER(ctypes.c_ulong)()
    count = ctypes.c_int()
    if not x11.XGetWMProtocols(display, window, ctypes.byref(protocols), ctypes.byref(count)):
        return False
    found = any(protocols[i] == delete for i in range(count.value))
    x11.XFree(protocols)
    return found


def main():
    display = xlib.open_display(exit_code=2)
    x11.XSetErrorHandler(ERROR_HANDLER)
    protocols = x11.XInternAtom(display, b"WM_PROTOCOLS", 0)
    delete = x11.XInternAtom(display, b"WM_DELETE_WINDOW", 0)
    target = next(
        (w for w in xlib.descendants(display, x11.XDefaultRootWindow(display)) if xlib.title_of(display, w) == TITLE and accepts_delete(display, w, delete)),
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
