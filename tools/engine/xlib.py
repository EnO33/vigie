"""Shared libX11/libXtst ctypes bindings for the engine tools (one copy of the signatures and the walks).

The tools run under `python3 -I`, which leaves the script directory off `sys.path`: each one does
`sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))` before `import xlib`.
"""

import atexit
import ctypes
import signal
import sys
import time

x11 = ctypes.CDLL("libX11.so.6")
xtst = ctypes.CDLL("libXtst.so.6")

_ULONG, _VOID = ctypes.c_ulong, ctypes.c_void_p
x11.XOpenDisplay.restype = _VOID
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = _ULONG
x11.XDefaultRootWindow.argtypes = [_VOID]
x11.XInternAtom.restype = _ULONG
x11.XInternAtom.argtypes = [_VOID, ctypes.c_char_p, ctypes.c_int]
x11.XFetchName.argtypes = [_VOID, _ULONG, ctypes.POINTER(ctypes.c_char_p)]
x11.XQueryTree.argtypes = [
    _VOID,
    _ULONG,
    ctypes.POINTER(_ULONG),
    ctypes.POINTER(_ULONG),
    ctypes.POINTER(ctypes.POINTER(_ULONG)),
    ctypes.POINTER(ctypes.c_uint),
]
x11.XFree.argtypes = [_VOID]
x11.XGetGeometry.argtypes = [_VOID, _ULONG] + [_VOID] * 7
x11.XCreateSimpleWindow.restype = _ULONG
x11.XCreateSimpleWindow.argtypes = [_VOID, _ULONG] + [ctypes.c_int] * 2 + [ctypes.c_uint] * 3 + [_ULONG] * 2
x11.XStoreName.argtypes = [_VOID, _ULONG, ctypes.c_char_p]
x11.XMapWindow.argtypes = [_VOID, _ULONG]
x11.XDestroyWindow.argtypes = [_VOID, _ULONG]
x11.XChangeProperty.argtypes = [_VOID, _ULONG, _ULONG, _ULONG, ctypes.c_int, ctypes.c_int, ctypes.c_char_p, ctypes.c_int]
x11.XDeleteProperty.argtypes = [_VOID, _ULONG, _ULONG]
x11.XSetInputFocus.argtypes = [_VOID, _ULONG, ctypes.c_int, _ULONG]
x11.XSync.argtypes = [_VOID, ctypes.c_int]
x11.XCreateWindow.restype = _ULONG
x11.XMapRaised.argtypes = [_VOID, _ULONG]
x11.XFlush.argtypes = [_VOID]
x11.XGetImage.restype = _VOID
x11.XGetImage.argtypes = [_VOID, _ULONG, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint, _ULONG, ctypes.c_int]
x11.XDestroyImage.argtypes = [_VOID]
x11.XKeysymToKeycode.restype = ctypes.c_ubyte
x11.XKeysymToKeycode.argtypes = [_VOID, _ULONG]
x11.XGetKeyboardMapping.restype = ctypes.POINTER(_ULONG)
x11.XGetKeyboardMapping.argtypes = [_VOID, ctypes.c_ubyte, ctypes.c_int, ctypes.POINTER(ctypes.c_int)]
x11.XChangeKeyboardMapping.argtypes = [_VOID, ctypes.c_int, ctypes.c_int, ctypes.POINTER(_ULONG), ctypes.c_int]
xtst.XTestFakeMotionEvent.argtypes = [_VOID, ctypes.c_int, ctypes.c_int, ctypes.c_int, _ULONG]
xtst.XTestFakeButtonEvent.argtypes = [_VOID, ctypes.c_uint, ctypes.c_int, _ULONG]
xtst.XTestFakeKeyEvent.argtypes = [_VOID, ctypes.c_uint, ctypes.c_int, _ULONG]


class Attributes(ctypes.Structure):
    """XWindowAttributes."""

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


CW_OVERRIDE_REDIRECT = 1 << 9


class SetWindowAttributes(ctypes.Structure):
    """XSetWindowAttributes."""

    _fields_ = [
        ("background_pixmap", ctypes.c_ulong),
        ("background_pixel", ctypes.c_ulong),
        ("border_pixmap", ctypes.c_ulong),
        ("border_pixel", ctypes.c_ulong),
        ("bit_gravity", ctypes.c_int),
        ("win_gravity", ctypes.c_int),
        ("backing_store", ctypes.c_int),
        ("backing_planes", ctypes.c_ulong),
        ("backing_pixel", ctypes.c_ulong),
        ("save_under", ctypes.c_int),
        ("event_mask", ctypes.c_long),
        ("do_not_propagate_mask", ctypes.c_long),
        ("override_redirect", ctypes.c_int),
        ("colormap", ctypes.c_ulong),
        ("cursor", ctypes.c_ulong),
    ]


x11.XCreateWindow.argtypes = [
    _VOID, _ULONG, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint,
    ctypes.c_uint, ctypes.c_int, ctypes.c_uint, _VOID, _ULONG, ctypes.POINTER(SetWindowAttributes),
]


IS_VIEWABLE = 2
x11.XGetWindowAttributes.argtypes = [_VOID, _ULONG, ctypes.POINTER(Attributes)]


class XImage(ctypes.Structure):
    _fields_ = [("width", ctypes.c_int), ("height", ctypes.c_int), ("xoffset", ctypes.c_int),
                ("format", ctypes.c_int), ("data", ctypes.POINTER(ctypes.c_ubyte)),
                ("byte_order", ctypes.c_int), ("bitmap_unit", ctypes.c_int), ("bitmap_bit_order", ctypes.c_int),
                ("bitmap_pad", ctypes.c_int), ("depth", ctypes.c_int), ("bytes_per_line", ctypes.c_int),
                ("bits_per_pixel", ctypes.c_int)]


x_error_count = 0  # errors seen by the handler (never reset); callers read `xlib.x_error_count` before and after a request


def _count_error(_display, _event):
    global x_error_count
    x_error_count += 1
    return 0


# Kept at module level: Xlib holds the pointer after `ignore_x_errors` returns.
_ERROR_HANDLER = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(_count_error)
x11.XSetErrorHandler.restype = ctypes.c_void_p


def ignore_x_errors():
    """A window gone mid-read raises an X error; the default handler would exit the process.

    The handler counts the errors in `x_error_count`: compare it before and after a request to see that it failed."""
    x11.XSetErrorHandler(_ERROR_HANDLER)


def open_display(exit_code=1):
    """The default display, or one stderr line and `sys.exit(exit_code)` when DISPLAY is unusable."""
    display = x11.XOpenDisplay(None)
    if not display:
        print("cannot open the X display (is DISPLAY set and the server running?)", file=sys.stderr)
        sys.exit(exit_code)
    return display


def create_window(display, parent, x, y, width, height, background=0):
    """A new, unmapped, borderless child window of `parent` (test fixtures)."""
    return x11.XCreateSimpleWindow(display, parent, x, y, width, height, 0, 0, background)


def area(display, window):
    """Width x height in pixels of the window, 0 when it is gone."""
    root, x, y = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_int()
    w, h, border, depth = (ctypes.c_uint() for _ in range(4))
    if not x11.XGetGeometry(display, window, ctypes.byref(root), ctypes.byref(x), ctypes.byref(y),
                            ctypes.byref(w), ctypes.byref(h), ctypes.byref(border), ctypes.byref(depth)):
        return 0
    return w.value * h.value


def title_of(display, window):
    """Title (XFetchName) of the window, or None."""
    name = ctypes.c_char_p()
    if not x11.XFetchName(display, window, ctypes.byref(name)) or name.value is None:
        return None
    title = name.value.decode("utf-8", "replace")
    x11.XFree(name)
    return title


def children(display, window):
    """Direct children of the window (bottom to top); the XQueryTree array is always freed."""
    root, parent = ctypes.c_ulong(), ctypes.c_ulong()
    kids = ctypes.POINTER(ctypes.c_ulong)()
    count = ctypes.c_uint()
    if not x11.XQueryTree(display, window, ctypes.byref(root), ctypes.byref(parent), ctypes.byref(kids), ctypes.byref(count)):
        return []
    found = [kids[i] for i in range(count.value)]
    if kids:
        x11.XFree(kids)
    return found


def descendants(display, window):
    """Every window under `window`, depth first, parents before their children."""
    for kid in children(display, window):
        yield kid
        yield from descendants(display, kid)


def titled(display):
    """Every titled descendant of the root, as `(window, title)`."""
    for window in descendants(display, x11.XDefaultRootWindow(display)):
        title = title_of(display, window)
        if title is not None:
            yield window, title


def find_window(display, matches):
    """First descendant of the root whose title satisfies `matches(title)`, as `(window, title)`, or None."""
    return next(((w, t) for w, t in titled(display) if matches(t)), None)


def is_viewable(display, window):
    """True when the window and all its ancestors are mapped (False too when it is gone)."""
    attrs = Attributes()
    return bool(x11.XGetWindowAttributes(display, window, ctypes.byref(attrs))) and attrs.map_state == IS_VIEWABLE


def toplevel_window(display, matches):
    """The window whose title satisfies `matches(title)`, as `(window, title)`, or None.

    GTK also creates a 10x10 leader window with the app's title, which stays unmapped: only viewable matches
    count, the largest wins, and a match of area 0 (window gone) never does.
    """
    found = [(area(display, w), w, t) for w, t in titled(display) if matches(t) and is_viewable(display, w)]
    best = max(found, default=None, key=lambda f: f[0])
    return (best[1], best[2]) if best and best[0] > 0 else None


def get_image(display, x, y, width, height):
    """XImage of the root rectangle (ZPixmap), or None; free it with XDestroyImage."""
    return x11.XGetImage(display, x11.XDefaultRootWindow(display), x, y, width, height, 0xFFFFFFFF, 2)


# Remapped keyboard driver (ui_drive.py): one spare keycode is remapped to the wanted keysym for each key, so no Shift or layout
# is involved. The original mapping is put back at exit, also on SIGTERM.
SPARE_KEYCODE = 255  # <I255> (KEY_RFKILL) in xkeyboard-config: unused by the tests, so borrowed, then restored
SETTLE_S = 0.1  # lets the client handle the last key before the mapping goes back (GDK reads the keymap lazily)
_saved_mapping = []
_state = {"display": None}


def control_keycode(display):
    return x11.XKeysymToKeycode(display, 0xFFE3)  # Control_L


def shift_keycode(display):
    return x11.XKeysymToKeycode(display, 0xFFE1)  # Shift_L


def release_keys(display):
    """Releases SPARE_KEYCODE, Control_L and Shift_L: a SIGTERM between press and release must not leave them down."""
    for code in (SPARE_KEYCODE, control_keycode(display), shift_keycode(display)):
        xtst.XTestFakeKeyEvent(display, code, 0, 0)


def restore_keycode():
    """Releases the keys, waits for the client, puts back the original mapping of SPARE_KEYCODE (atexit, also on error)."""
    display = _state["display"]
    if _saved_mapping:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)  # a SIGTERM during the settle must not abort the restore
        release_keys(display)
        x11.XSync(display, 0)
        time.sleep(SETTLE_S)
        syms = (ctypes.c_ulong * len(_saved_mapping))(*_saved_mapping)
        x11.XChangeKeyboardMapping(display, SPARE_KEYCODE, len(syms), syms, 1)
        x11.XSync(display, 0)
        _saved_mapping.clear()


def save_keycode(display):
    """Remembers the original mapping of SPARE_KEYCODE once, on the first key."""
    if _saved_mapping:
        return
    _state["display"] = display
    count = ctypes.c_int()
    original = x11.XGetKeyboardMapping(display, SPARE_KEYCODE, 1, ctypes.byref(count))
    _saved_mapping.extend(original[: count.value])
    x11.XFree(original)
    atexit.register(restore_keycode)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))  # sys.exit runs atexit, a bare SIGTERM does not


def keycode(display, keysym, name):
    """Real keycode of keysym; exits with a message when the keymap has none."""
    code = x11.XKeysymToKeycode(display, keysym)
    if code == 0:
        sys.exit(f"no key for {name!r}")
    return code


def press_keysym(display, keysym, name):
    """Presses and releases the real keycode of keysym; exits with a message when the keymap has none.

    Used by xtest_input.py: its caller (the Rust x11 test) handles the events only after the process has exited,
    by when a remapped spare keycode would already be restored."""
    code = keycode(display, keysym, name)
    xtst.XTestFakeKeyEvent(display, code, 1, 0)
    xtst.XTestFakeKeyEvent(display, code, 0, 0)
    x11.XFlush(display)


HOLD_S = 1.5  # longer than the X server's auto-repeat delay: the server then sends the repeated key presses itself


def hold_keysym(display, keysym, name):
    """Presses keysym once, holds it so the X server auto-repeats it, then releases it (also on SIGTERM)."""
    code = keycode(display, keysym, name)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))  # sys.exit unwinds the finally, a bare SIGTERM does not
    try:
        xtst.XTestFakeKeyEvent(display, code, 1, 0)
        x11.XFlush(display)
        time.sleep(HOLD_S)
    finally:
        xtst.XTestFakeKeyEvent(display, code, 0, 0)
        x11.XFlush(display)


def remap_spare(display, keysym):
    """Maps SPARE_KEYCODE to keysym and gives the client time to see it."""
    save_keycode(display)
    syms = (ctypes.c_ulong * 1)(keysym)
    x11.XChangeKeyboardMapping(display, SPARE_KEYCODE, 1, syms, 1)
    x11.XSync(display, 0)
    time.sleep(0.01)  # lets GTK handle the MappingNotify before the key


def press_remapped(display, keysym):
    """Presses and releases keysym via SPARE_KEYCODE, remapped each time: no Shift or layout to handle (live clients only)."""
    remap_spare(display, keysym)
    xtst.XTestFakeKeyEvent(display, SPARE_KEYCODE, 1, 0)
    xtst.XTestFakeKeyEvent(display, SPARE_KEYCODE, 0, 0)
    x11.XFlush(display)
