"""Pilote de l'interface de vigie-shell de l'extérieur (XTest + XGetImage, libX11/libXtst via ctypes).

  ui_drive.py probe                    rangées d'onglets détectées (y du centre), une par ligne
  ui_drive.py open N                   ouvre N-1 onglets vides par clic sur « Nouvel onglet »
  ui_drive.py switch N SWITCHES        N onglets (1 page de couleur + vides), SWITCHES bascules 1<->N ;
                                       affiche « page|vide durée_ms » par bascule (clic -> pixel attendu)
  ui_drive.py typing SECONDES          clique dans le champ d'adresse puis tape des textes variés pendant SECONDES, sans Entrée
  ui_drive.py history                  panneau Historique : ouvre, cherche « filler 999 » (11 lignes), supprime la première,
                                       « Tout effacer » (deux clics : confirmation), ferme. Positions mesurées sur capture.
  ui_drive.py layout W H               exit 0 if the bar (#f6f5f4) fills x < 300 and a white page the rest of a W x H window;
                                       views are no longer X windows (ADR-0011), so layout is read from pixels
  ui_drive.py shot FICHIER             PNG screenshot of the shell window (diagnostics)
  ui_drive.py click X Y                XTest click (e.g. the "Cancel" button of the keychain unlock prompt)
  ui_drive.py keys-open|keys-close     opens / closes the "Clés IA" (AI keys) view
  ui_drive.py keys-set ROW TEXT           types and saves (ROW: 0 Anthropic, 1 OpenAI, 2 Mistral); view open
  ui_drive.py keys-remove ROW          "Retirer" (two clicks); view open
  ui_drive.py keys-cycle SECONDS      opens the view, then saves, replaces, removes (OpenAI) in a loop
  ui_drive.py idle                     attend l'interface, ne fait rien (référence des mesures réseau)
  ui_drive.py search TEXTE             clique dans le champ, tape TEXTE (accents compris) puis Entrée
                                       (no capitals: refused before the first key)

Mesure : t0 juste après XFlush du clic, t1 quand le pixel au centre de la zone des pages prend la
couleur attendue, lu sur le serveur X. Borne haute de la latence perçue (inclut IPC et cœur).
Les positions se déduisent des pixels de la colonne d'interface (x < 300) : ligne active = fond #fff.
"""

import atexit
import ctypes
import os
import signal
import sys
import time

CHROME_WIDTH = 300
ACTIVE = 0xFFFFFF
PAGE_COLOR = 0xFF0000  # the test page (#f00) that `switch` expects at the window center
x11 = ctypes.CDLL("libX11.so.6")
xtst = ctypes.CDLL("libXtst.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XGetImage.restype = ctypes.c_void_p
x11.XGetImage.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int, ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_int]


class XImage(ctypes.Structure):
    _fields_ = [("width", ctypes.c_int), ("height", ctypes.c_int), ("xoffset", ctypes.c_int),
                ("format", ctypes.c_int), ("data", ctypes.POINTER(ctypes.c_ubyte)),
                ("byte_order", ctypes.c_int), ("bitmap_unit", ctypes.c_int), ("bitmap_bit_order", ctypes.c_int),
                ("bitmap_pad", ctypes.c_int), ("depth", ctypes.c_int), ("bytes_per_line", ctypes.c_int),
                ("bits_per_pixel", ctypes.c_int)]


x11.XKeysymToKeycode.restype = ctypes.c_ubyte
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XFlush.argtypes = [ctypes.c_void_p]
x11.XDefaultScreen.argtypes = [ctypes.c_void_p]
x11.XDisplayWidth.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XDisplayHeight.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XFree.argtypes = [ctypes.c_void_p]
x11.XDestroyImage.argtypes = [ctypes.c_void_p]
x11.XGetKeyboardMapping.restype = ctypes.POINTER(ctypes.c_ulong)
x11.XGetKeyboardMapping.argtypes = [ctypes.c_void_p, ctypes.c_ubyte, ctypes.c_int, ctypes.POINTER(ctypes.c_int)]
xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
x11.XChangeKeyboardMapping.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.POINTER(ctypes.c_ulong), ctypes.c_int]

display = x11.XOpenDisplay(None)
if not display:
    sys.exit("pas d'affichage X")
root = x11.XDefaultRootWindow(display)
SCREEN = x11.XDefaultScreen(display)
SCREEN_SIZE = (x11.XDisplayWidth(display, SCREEN), x11.XDisplayHeight(display, SCREEN))  # constant: read once


ORIGIN = (0, 0)  # root position of the shell window; set from window_tree.py in main()


def read_image(x, y, width, height):
    """XImage of the root rectangle (root coordinates, ZPixmap) clipped right/bottom to the screen, or None; free it with XDestroyImage.

    A rectangle past the root gives BadMatch, whose default Xlib handler calls exit() and skips atexit.
    A negative origin gives None: clamping it would shift the rows the callers index from y."""
    if x < 0 or y < 0:
        return None
    x1, y1 = min(x + width, SCREEN_SIZE[0]), min(y + height, SCREEN_SIZE[1])
    if x1 <= x or y1 <= y:
        return None
    width, height = x1 - x, y1 - y
    return x11.XGetImage(display, root, x, y, width, height, 0xFFFFFFFF, 2)


def color_at(img, x, row):
    """Color 0xRRGGBB of the pixel (x, row) of an image (24/32-bit visual, BGRX in memory)."""
    o = row * img.bytes_per_line + x * 4
    return img.data[o] | img.data[o + 1] << 8 | img.data[o + 2] << 16


def pixel(x, y):
    """Color 0xRRGGBB of the pixel (x, y) of the shell window, or -1."""
    image = read_image(ORIGIN[0] + x, ORIGIN[1] + y, 1, 1)
    if not image:
        return -1
    try:
        return color_at(ctypes.cast(image, ctypes.POINTER(XImage)).contents, 0, 0)
    finally:
        x11.XDestroyImage(image)


def click_root(x, y):
    xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
    xtst.XTestFakeButtonEvent(display, 1, 1, 0)
    xtst.XTestFakeButtonEvent(display, 1, 0, 0)
    x11.XFlush(display)


def click(x, y):
    """Click at (x, y) of the shell window."""
    click_root(ORIGIN[0] + x, ORIGIN[1] + y)


ADDRESS_FIELD = (150, 24)  # champ d'adresse : en haut de la colonne d'interface (comme shell_scenario.sh)
SPARE_KEYCODE = 255  # <I255> (KEY_RFKILL) in xkeyboard-config: unused by the tests, so borrowed, then restored at exit
TEXTS = ["example.com", "https://example.com/a?b=c", "127.0.0.1:8080/x", "recette pâtes", "vigie navigateur", "a.b.c.d"]


_saved_mapping = []


SETTLE_S = 0.1  # lets the shell handle the last key before the mapping goes back (GDK reads the keymap lazily)
CONTROL = x11.XKeysymToKeycode(display, 0xFFE3)  # Control_L


def release_keys():
    """Releases SPARE_KEYCODE and Control_L: a SIGTERM between press and release must not leave them down."""
    for code in (SPARE_KEYCODE, CONTROL):
        xtst.XTestFakeKeyEvent(display, code, 0, 0)


def restore_keycode():
    """Releases the keys, waits for the shell, puts back the original mapping of SPARE_KEYCODE (atexit, also on error)."""
    if _saved_mapping:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)  # a SIGTERM during the settle must not abort the restore
        release_keys()
        x11.XSync(display, 0)
        time.sleep(SETTLE_S)
        syms = (ctypes.c_ulong * len(_saved_mapping))(*_saved_mapping)
        x11.XChangeKeyboardMapping(display, SPARE_KEYCODE, len(syms), syms, 1)
        x11.XSync(display, 0)
        _saved_mapping.clear()


def save_keycode():
    """Remembers the original mapping of SPARE_KEYCODE once, on the first key; restored at exit, also on SIGTERM (measure.sh stops drivers with it)."""
    if _saved_mapping:
        return
    count = ctypes.c_int()
    original = x11.XGetKeyboardMapping(display, SPARE_KEYCODE, 1, ctypes.byref(count))
    _saved_mapping.extend(original[: count.value])
    x11.XFree(original)
    atexit.register(restore_keycode)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))  # sys.exit runs atexit, a bare SIGTERM does not


def key(keysym):
    """Presses keysym via SPARE_KEYCODE, remapped each time: no Shift or layout to handle."""
    save_keycode()
    syms = (ctypes.c_ulong * 1)(keysym)
    x11.XChangeKeyboardMapping(display, SPARE_KEYCODE, 1, syms, 1)
    x11.XSync(display, 0)
    time.sleep(0.01)  # laisse GTK traiter le MappingNotify avant la touche
    xtst.XTestFakeKeyEvent(display, SPARE_KEYCODE, 1, 0)
    xtst.XTestFakeKeyEvent(display, SPARE_KEYCODE, 0, 0)
    x11.XFlush(display)


def keysym_of(char):
    """Keysym X11 d'un caractère : Latin-1 = code du caractère, au-delà 0x01000000 | point de code."""
    return ord(char) if ord(char) <= 0xFF else 0x01000000 | ord(char)


def type_text(text):
    """Types text one key at a time. No capitals: one keysym per keycode gives the lower case, so refuse them."""
    if any(c.isupper() for c in text):
        sys.exit("capital letters not supported: the driver types lower case only")
    for char in text:
        key(keysym_of(char))
        time.sleep(0.03)


def clear_field():
    """Vide le champ : Ctrl+A puis BackSpace, pour que chaque texte soit saisi seul."""
    save_keycode()  # installs the SIGTERM handler before Control_L goes down
    xtst.XTestFakeKeyEvent(display, CONTROL, 1, 0)
    key(ord("a"))
    xtst.XTestFakeKeyEvent(display, CONTROL, 0, 0)
    key(0xFF08)  # BackSpace


def mark_driven():
    """Preuve que la frappe a eu lieu : measure-scenarios.sh refuse le verdict sans ce fichier."""
    path = os.environ.get("VIGIE_DRIVE_OK")
    if path:
        open(path, "w").close()


def active_row(height):
    """Centre (y) de la ligne active : plage contiguë de pixels #fff à x = 5 (marge de la ligne)."""
    image = read_image(ORIGIN[0] + 5, ORIGIN[1], 1, height)
    if not image:
        return None, None
    try:
        img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
        ys = [y for y in range(img.height) if color_at(img, 0, y) == ACTIVE]
    finally:
        x11.XDestroyImage(image)
    return (ys[0] + ys[-1]) // 2 if ys else None, (ys[-1] if ys else None)


def wait_row(height, previous, timeout=5.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        center, bottom = active_row(height)
        if center is not None and center != previous:
            return center, bottom
        time.sleep(0.02)
    sys.exit("aucune nouvelle ligne active : clic non reçu par la vue d'interface")


def open_tabs(count, height):
    """Ouvre count-1 onglets ; renvoie les y des centres de ligne (un par onglet)."""
    first, bottom = wait_row(height, None)
    rows = [first]
    for _ in range(count - 1):
        click(150, bottom + 20)  # « Nouvel onglet » : sous la dernière ligne (ul 4 + marge 4 + demi-bouton)
        center, bottom = wait_row(height, rows[-1])
        rows.append(center)
    return rows


def wait_pixel(x, y, color, timeout=5.0):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if pixel(x, y) == color:
            return True
        time.sleep(0.001)  # adds ~1 ms per sample: see docs/knowledge/moteur/vigie-shell-mesures.md
    return False


KEYS_OPEN = (125, 140)  # "Clés IA" (one tab), measured on an 800x600 screenshot
KEYS_CLOSE = (262, 74)
KEYS_ROW_STEP = 83  # vertical gap between two providers: 0 Anthropic, 1 OpenAI, 2 Mistral


def keys_set(row, text):
    """Types text in the provider's field, then "Enregistrer"; gives the keychain 1.5 s."""
    dy = row * KEYS_ROW_STEP
    click(150, 167 + dy)
    time.sleep(0.3)
    type_text(text)
    click(51, 196 + dy)
    time.sleep(1.5)


def keys_remove(row):
    """"Retirer" for the provider: two clicks (confirmation)."""
    dy = row * KEYS_ROW_STEP
    click(134, 196 + dy)
    time.sleep(0.3)
    click(134, 196 + dy)
    time.sleep(1.5)


def shot(path, width, height):
    """PNG screenshot of the shell window, clipped to the screen (diagnostics: find button positions)."""
    import struct
    import zlib
    image = read_image(*ORIGIN, width, height)
    if not image:
        sys.exit("screenshot failed")
    img = ctypes.cast(image, ctypes.POINTER(XImage)).contents
    raw = bytearray()
    width, height = img.width, img.height  # clipped by read_image
    for y in range(height):
        raw.append(0)
        for x in range(width):
            c = color_at(img, x, y)
            raw += bytes((c >> 16, c >> 8 & 0xFF, c & 0xFF))
    x11.XDestroyImage(image)

    def chunk(tag, data):
        body = tag + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw))) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


def window_geometry():
    """(x, y, width, height) of the shell window in root coordinates, from window_tree.py; retries for VIGIE_WINDOW_WAIT_S seconds (default 10)."""
    import subprocess
    end = time.monotonic() + float(os.environ.get("VIGIE_WINDOW_WAIT_S", "10"))  # the shell may still be starting
    tool = os.path.join(os.path.dirname(os.path.abspath(__file__)), "window_tree.py")
    while True:
        result = subprocess.run([sys.executable, "-I", tool], capture_output=True, text=True)
        err = result.stderr.strip()
        if result.returncode == 0:
            for line in result.stdout.splitlines():
                parts = line.split()
                if parts and parts[0] == "1":
                    return tuple(int(p) for p in parts[1:5])
        if time.monotonic() > end:
            sys.exit(f"window not found: {err}")
        time.sleep(0.1)


def main():
    global ORIGIN
    x, y, width, height = window_geometry()
    ORIGIN = (x, y)
    page = (CHROME_WIDTH + (width - CHROME_WIDTH) // 2, height // 2)
    cmd = sys.argv[1]
    if cmd == "probe":
        print(*active_row(height))
    elif cmd == "open":
        print(*open_tabs(int(sys.argv[2]), height))
    elif cmd == "switch":
        count, switches = int(sys.argv[2]), int(sys.argv[3])
        if not wait_pixel(*page, PAGE_COLOR):
            sys.exit(f"center pixel {pixel(*page):06x} is not the page color {PAGE_COLOR:06x}")
        rows = open_tabs(count, height)
        blank = pixel(*page)
        if blank == PAGE_COLOR:
            sys.exit("page vide et page de couleur indiscernables")
        print(f"couleur_page={PAGE_COLOR:06x} couleur_vide={blank:06x}", file=sys.stderr)
        click(150, rows[0])  # départ sur l'onglet 1 : la première bascule part d'un état connu
        if not wait_pixel(*page, PAGE_COLOR):
            sys.exit("retour à l'onglet 1 : page de couleur jamais affichée")
        time.sleep(0.3)
        target = 0
        for _ in range(switches):
            target = count - 1 if target == 0 else 0
            expected = PAGE_COLOR if target == 0 else blank
            click(150, rows[target])
            t0 = time.monotonic()
            if not wait_pixel(*page, expected):
                sys.exit("pixel attendu jamais atteint")
            # page : le pixel coloré n'apparaît qu'après show(). vide : le noir apparaît dès hide(), borne basse.
            print(f"{'page' if target == 0 else 'vide'} {(time.monotonic() - t0) * 1000:.2f}")
            time.sleep(0.3)
    elif cmd == "typing":
        wait_row(height, None)  # interface dessinée
        click(*ADDRESS_FIELD)
        time.sleep(0.5)
        end = time.monotonic() + float(sys.argv[2])
        while time.monotonic() < end:
            for text in TEXTS:
                clear_field()
                type_text(text)
                mark_driven()
    elif cmd == "history":
        wait_row(height, None)  # interface dessinée
        click(44, 140)  # « Historique » : sous « Nouvel onglet » (un onglet)
        time.sleep(1)
        type_text("filler 999")
        time.sleep(1)
        click(250, 134)  # « Supprimer » de la première ligne
        time.sleep(1)
        click(150, 549)  # « Tout effacer » (10 lignes restantes) : demande la confirmation
        time.sleep(0.3)
        click(150, 549)  # « Confirmer l'effacement »
        time.sleep(1)
        click(244, 76)  # « Fermer »
        time.sleep(1)
        mark_driven()
    elif cmd == "layout":
        w, h = int(sys.argv[2]), int(sys.argv[3])
        bar = [(2, 2), (CHROME_WIDTH - 3, 2), (2, h - 3), (CHROME_WIDTH - 3, h - 3)]
        body = [(CHROME_WIDTH + 2, h - 3), (w - 3, 2), (w - 3, h - 3)]
        if any(pixel(*p) != 0xF6F5F4 for p in bar) or any(pixel(*p) != 0xFFFFFF for p in body):
            sys.exit(1)
    elif cmd == "shot":
        shot(sys.argv[2], width, height)
    elif cmd == "click":
        click_root(int(sys.argv[2]), int(sys.argv[3]))  # root coordinates: may target another window
        time.sleep(1)
    elif cmd == "keys-open":
        time.sleep(1)  # no wait_row: with no active white tab (keychain absent) it would fail
        click(*KEYS_OPEN)
        time.sleep(1)
        mark_driven()
    elif cmd == "keys-set":
        keys_set(int(sys.argv[2]), sys.argv[3])
        mark_driven()
    elif cmd == "keys-remove":
        keys_remove(int(sys.argv[2]))
        mark_driven()
    elif cmd == "keys-cycle":
        # Opens the view, then runs save, replace, remove cycles (OpenAI row) for SECONDS.
        time.sleep(1)
        click(*KEYS_OPEN)
        time.sleep(1)
        end = time.monotonic() + float(sys.argv[2])
        while time.monotonic() < end:
            for value in ("sk-vigie-cycle-one", "sk-vigie-cycle-two"):
                keys_set(1, value)
            keys_remove(1)
            mark_driven()
    elif cmd == "keys-close":
        click(*KEYS_CLOSE)
        time.sleep(0.5)
    elif cmd == "idle":
        wait_row(height, None)
        mark_driven()
    elif cmd == "search":
        wait_row(height, None)  # interface dessinée
        click(*ADDRESS_FIELD)
        time.sleep(0.5)
        type_text(sys.argv[2])
        key(0xFF0D)  # Return
        mark_driven()
    else:
        sys.exit(f"commande inconnue : {cmd}")


if __name__ == "__main__":
    main()
