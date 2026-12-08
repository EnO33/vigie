"""Reads what a window manager and the X server show about the Vigie window (libX11 via ctypes).

  wm_probe.py wm                 exit 0 if the root window names a running Openbox (_NET_SUPPORTING_WM_CHECK)
  wm_probe.py active             exit 0 if _NET_ACTIVE_WINDOW on the root is the Vigie window
  wm_probe.py title              prints the title of the Vigie window (its page's title)
  wm_probe.py origin             prints "X Y": root coordinates of the Vigie window's client area
  wm_probe.py hash X Y W H [--samples N --interval S]
                                 prints a digest of the root pixels in that rectangle (a value is never read back).
                                 With --samples: N samples (1..50) S seconds apart (0..1), the distinct digests, one per line.

The Vigie window is the one whose title starts with "in=" (the probe pages set it). Exit 1: not found.
"""

import ctypes
import hashlib
import sys
import time

x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
x11.XFree.argtypes = [ctypes.c_void_p]
x11.XQueryTree.argtypes = [
    ctypes.c_void_p,
    ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)),
    ctypes.POINTER(ctypes.c_uint),
]
x11.XGetWindowProperty.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long, ctypes.c_int, ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.POINTER(ctypes.c_ubyte)),
]
x11.XTranslateCoordinates.argtypes = [
    ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
    ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
]
x11.XGetImage.restype = ctypes.c_void_p
x11.XGetImage.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint,
                          ctypes.c_ulong, ctypes.c_int]
x11.XDestroyImage.argtypes = [ctypes.c_void_p]


class XImage(ctypes.Structure):
    _fields_ = [("width", ctypes.c_int), ("height", ctypes.c_int), ("xoffset", ctypes.c_int),
                ("format", ctypes.c_int), ("data", ctypes.POINTER(ctypes.c_ubyte)),
                ("byte_order", ctypes.c_int), ("bitmap_unit", ctypes.c_int), ("bitmap_bit_order", ctypes.c_int),
                ("bitmap_pad", ctypes.c_int), ("depth", ctypes.c_int), ("bytes_per_line", ctypes.c_int),
                ("bits_per_pixel", ctypes.c_int)]


display = x11.XOpenDisplay(None)
if not display:
    sys.exit(1)
root = x11.XDefaultRootWindow(display)


def prop(window, name):
    """Raw bytes of a property (32-bit items come back as 8-byte longs), or None."""
    kind, fmt = ctypes.c_ulong(), ctypes.c_int()
    items, after = ctypes.c_ulong(), ctypes.c_ulong()
    data = ctypes.POINTER(ctypes.c_ubyte)()
    atom = x11.XInternAtom(display, name, 0)
    if x11.XGetWindowProperty(display, window, atom, 0, 1024, 0, 0, ctypes.byref(kind), ctypes.byref(fmt),
                              ctypes.byref(items), ctypes.byref(after), ctypes.byref(data)) != 0 or not data:
        return None
    size = items.value * (8 if fmt.value == 32 else fmt.value // 8)
    raw = bytes(data[:size])
    x11.XFree(data)
    return raw or None


def first_window(name):
    raw = prop(root, name)
    return int.from_bytes(raw[:8], sys.byteorder) if raw else None


def find_vigie(window=None):
    window = root if window is None else window
    name = ctypes.c_char_p()
    if x11.XFetchName(display, window, ctypes.byref(name)) and name.value is not None:
        title = name.value.decode("utf-8", "replace")
        x11.XFree(name)
        if title.startswith("in="):
            return window, title
    parent, top = ctypes.c_ulong(), ctypes.c_ulong()
    children = ctypes.POINTER(ctypes.c_ulong)()
    count = ctypes.c_uint()
    if not x11.XQueryTree(display, window, ctypes.byref(top), ctypes.byref(parent), ctypes.byref(children),
                          ctypes.byref(count)):
        return None
    kids = [children[i] for i in range(count.value)]
    if children:
        x11.XFree(children)
    for kid in kids:
        found = find_vigie(kid)
        if found:
            return found
    return None


def main():
    cmd = sys.argv[1]
    if cmd == "wm":
        check = first_window(b"_NET_SUPPORTING_WM_CHECK")
        name = prop(check, b"_NET_WM_NAME") if check else None
        sys.exit(0 if name and name.startswith(b"Openbox") else 1)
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
            image = x11.XGetImage(display, root, x, y, w, h, 0xFFFFFFFF, 2)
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
        x, y, child = ctypes.c_int(), ctypes.c_int(), ctypes.c_ulong()
        x11.XTranslateCoordinates(display, window, root, 0, 0, ctypes.byref(x), ctypes.byref(y), ctypes.byref(child))
        print(x.value, y.value)
    else:
        sys.exit(f"unknown command: {cmd}")


main()
