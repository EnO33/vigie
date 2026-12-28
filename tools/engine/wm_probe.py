"""Reads what a window manager and the X server show about the Vigie window (libX11 via ctypes).

  wm_probe.py wm                 exit 0 if the root window names a running Openbox (_NET_SUPPORTING_WM_CHECK) and
                                 the X input focus is that check window: Openbox has finished starting.
                                 Only meaningful before the first client maps (the focus leaves the check window
                                 once Openbox focuses a client).
  wm_probe.py active             exit 0 if _NET_ACTIVE_WINDOW on the root is the Vigie window
  wm_probe.py state              prints one line of key=value pairs (focus active vigie origin pointer title) for
                                 failure reports; exits 0 once the display opens, a field it cannot read is "?",
                                 no Vigie window or no active window is "none"
  wm_probe.py title              prints the title of the Vigie window (its page's title)
  wm_probe.py origin             prints "X Y": root coordinates of the Vigie window's client area
  wm_probe.py resize W H         resizes the Vigie window's client area to W x H pixels
  wm_probe.py other              maps a small second window far from the Vigie window (the window manager activates it)
                                 and holds it until killed; the Vigie window is then deactivated. Killing it gives
                                 the focus back to the Vigie window.
  wm_probe.py hash X Y W H [--samples N --interval S]
                                 prints a digest of the root pixels in that rectangle (a value is never read back).
                                 With --samples: N samples (1..50) S seconds apart (0..1), the distinct digests, one per line.

The Vigie window is the one whose title starts with "in=" (the probe pages set it). Exit 1: not found.
"""

import ctypes
import hashlib
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib
from xlib import XImage, x11

x11.XGetWindowProperty.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long, ctypes.c_int, ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.POINTER(ctypes.c_ubyte)),
]
x11.XGetInputFocus.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int)]
x11.XResizeWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_uint, ctypes.c_uint]
x11.XTranslateCoordinates.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
]
x11.XQueryPointer.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int),
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_uint),
]


display = xlib.open_display()
root = x11.XDefaultRootWindow(display)


def prop(window, name):
    """Raw bytes of a property (32-bit items come back as C longs, `c_ulong`), or None."""
    kind, fmt = ctypes.c_ulong(), ctypes.c_int()
    items, after = ctypes.c_ulong(), ctypes.c_ulong()
    data = ctypes.POINTER(ctypes.c_ubyte)()
    atom = x11.XInternAtom(display, name, 0)
    if x11.XGetWindowProperty(display, window, atom, 0, 1024, 0, 0, ctypes.byref(kind), ctypes.byref(fmt),
                              ctypes.byref(items), ctypes.byref(after), ctypes.byref(data)) != 0 or not data:
        return None
    size = items.value * (ctypes.sizeof(ctypes.c_ulong) if fmt.value == 32 else fmt.value // 8)
    raw = bytes(data[:size])
    x11.XFree(data)
    return raw or None


def first_window(name):
    raw = prop(root, name)
    return int.from_bytes(raw[:ctypes.sizeof(ctypes.c_ulong)], sys.byteorder) if raw else None


def find_vigie():
    return xlib.find_window(display, lambda title: title.startswith("in="))


def input_focus():
    window, revert = ctypes.c_ulong(), ctypes.c_int()
    x11.XGetInputFocus(display, ctypes.byref(window), ctypes.byref(revert))
    return window.value


def origin_of(window):
    """Root coordinates of the window's client area as (x, y), or None when the window is gone."""
    x, y, child = ctypes.c_int(), ctypes.c_int(), ctypes.c_ulong()
    if not x11.XTranslateCoordinates(display, window, root, 0, 0, ctypes.byref(x), ctypes.byref(y), ctypes.byref(child)):
        return None
    return x.value, y.value


def state_line():
    """One diagnostic line; a field that cannot be read is "?" (it runs on failure paths and must not fail itself)."""
    xlib.ignore_x_errors()

    def field(read):
        try:
            return str(read())
        except Exception:  # a diagnostic never becomes a second failure
            return "?"

    def pointer():
        ignored, rx, ry = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_int()
        wx, wy, mask = ctypes.c_int(), ctypes.c_int(), ctypes.c_uint()
        if not x11.XQueryPointer(display, root, ctypes.byref(ignored), ctypes.byref(ignored), ctypes.byref(rx),
                                 ctypes.byref(ry), ctypes.byref(wx), ctypes.byref(wy), ctypes.byref(mask)):
            return "?"
        return f"{rx.value},{ry.value}"

    def origin(window):
        where = origin_of(window)
        return "?" if where is None else f"{where[0]},{where[1]}"

    def active():
        window = first_window(b"_NET_ACTIVE_WINDOW")
        return "none" if window is None else window

    found = find_vigie()
    if found:
        window, title = found
        vigie, where, name = str(window), field(lambda: origin(window)), title
    else:
        vigie = where = name = "none"
    return (f"focus={field(input_focus)} active={field(active)} vigie={vigie} "
            f"origin={where} pointer={field(pointer)} title={name}")


def main():
    cmd = sys.argv[1]
    if cmd == "state":
        print(state_line())
        return
    if cmd == "wm":
        check = first_window(b"_NET_SUPPORTING_WM_CHECK")
        name = prop(check, b"_NET_WM_NAME") if check else None
        # Openbox moves the focus off PointerRoot late in its startup; a window mapped before that never gets
        # FocusIn, so _NET_ACTIVE_WINDOW stays unset (#342). Openbox then focuses its own check window: a stray client's
        # focus must not pass.
        sys.exit(0 if name and name.startswith(b"Openbox") and input_focus() == check else 1)
    if cmd == "other":
        other = xlib.create_window(display, root, 1250, 1000, 20, 20)
        x11.XStoreName(display, other, b"other")
        x11.XMapWindow(display, other)
        x11.XSync(display, 0)
        time.sleep(120)  # the scenario kills it; the bound only stops a leaked one
        return
    if cmd == "hash":
        samples, interval = 1, 0.0
        rest = sys.argv[6:]
        try:
            x, y, w, h = (int(a) for a in sys.argv[2:6])
            while rest:
                flag, value = rest[0], rest[1]
                rest = rest[2:]
                if flag == "--samples":
                    samples = int(value)
                elif flag == "--interval":
                    interval = float(value)
                else:
                    raise ValueError(flag)
        except (IndexError, ValueError):
            print("wm_probe: usage: hash X Y W H [--samples N] [--interval S] (bad or missing value)", file=sys.stderr)
            sys.exit(2)
        if not 1 <= samples <= 50 or not 0 <= interval <= 1:
            print("wm_probe: --samples must be 1..50 and --interval 0..1", file=sys.stderr)
            sys.exit(2)
        seen = []
        for n in range(samples):
            if n:
                time.sleep(interval)
            image = xlib.get_image(display, x, y, w, h)
            if not image:
                sys.exit(1)
            img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
            digest = hashlib.sha256(ctypes.string_at(img.data, img.bytes_per_line * h)).hexdigest()[:16]
            x11.XDestroyImage(image)
            if digest not in seen:
                seen.append(digest)
        print("\n".join(seen))
        return
    found = find_vigie()
    if not found:
        sys.exit(1)
    window, title = found
    if cmd == "title":
        print(title)
    elif cmd == "active":
        sys.exit(0 if first_window(b"_NET_ACTIVE_WINDOW") == window else 1)
    elif cmd == "origin":
        where = origin_of(window)
        if where is None:
            sys.exit(1)
        print(*where)
    elif cmd == "size":  # the client's own width and height, not the window manager frame's
        attrs = xlib.Attributes()
        if not x11.XGetWindowAttributes(display, window, ctypes.byref(attrs)):
            sys.exit(1)
        print(attrs.width, attrs.height)
    elif cmd == "resize":
        try:
            width, height = int(sys.argv[2]), int(sys.argv[3])
        except (IndexError, ValueError):
            print("wm_probe: usage: resize W H", file=sys.stderr)
            sys.exit(2)
        x11.XResizeWindow(display, window, width, height)
        x11.XSync(display, 0)
    else:
        sys.exit(f"unknown command: {cmd}")


main()
