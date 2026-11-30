"""Pilote de l'interface de vigie-shell de l'extérieur (XTest + XGetImage, libX11/libXtst via ctypes).

  ui_drive.py probe                    rangées d'onglets détectées (y du centre), une par ligne
  ui_drive.py open N                   ouvre N-1 onglets vides par clic sur « Nouvel onglet »
  ui_drive.py switch N SWITCHES        N onglets (1 page de couleur + vides), SWITCHES bascules 1<->N ;
                                       affiche « page|vide durée_ms » par bascule (clic -> pixel attendu)

Mesure : t0 juste après XFlush du clic, t1 quand le pixel au centre de la zone des pages prend la
couleur attendue, lu sur le serveur X. Borne haute de la latence perçue (inclut IPC et cœur).
Les positions se déduisent des pixels de la colonne d'interface (x < 300) : ligne active = fond #fff.
"""

import ctypes
import sys
import time

CHROME_WIDTH = 300
ACTIVE = 0xFFFFFF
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


x11.XFlush.argtypes = [ctypes.c_void_p]
x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XFree.argtypes = [ctypes.c_void_p]
xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]

display = x11.XOpenDisplay(None)
if not display:
    sys.exit("pas d'affichage X")
root = x11.XDefaultRootWindow(display)


def pixel(x, y):
    """Couleur 0xRRGGBB du pixel (x, y) de la racine (visuel 24/32 bits, BGRX en mémoire)."""
    image = x11.XGetImage(display, root, x, y, 1, 1, 0xFFFFFFFF, 2)  # ZPixmap
    if not image:
        return -1
    data = ctypes.cast(image, ctypes.POINTER(XImage)).contents.data
    value = data[0] | data[1] << 8 | data[2] << 16
    x11.XFree(image)  # libère aussi data, suffisant pour une image 1x1
    return value


def click(x, y):
    xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
    xtst.XTestFakeButtonEvent(display, 1, 1, 0)
    xtst.XTestFakeButtonEvent(display, 1, 0, 0)
    x11.XFlush(display)


def active_row(height):
    """Centre (y) de la ligne active : plage contiguë de pixels #fff à x = 5 (marge de la ligne)."""
    ys = [y for y in range(height) if pixel(5, y) == ACTIVE]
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
    return False


def window_height():
    import subprocess
    for line in subprocess.run([sys.executable, "-I", __file__.replace("ui_drive.py", "window_tree.py")],
                               capture_output=True, text=True, check=True).stdout.splitlines():
        parts = line.split()
        if parts[0] == "1":
            return int(parts[3]), int(parts[4])
    sys.exit("fenêtre du shell introuvable")


def main():
    width, height = window_height()
    page = (CHROME_WIDTH + (width - CHROME_WIDTH) // 2, height // 2)
    cmd = sys.argv[1]
    if cmd == "probe":
        print(*active_row(height))
    elif cmd == "open":
        print(*open_tabs(int(sys.argv[2]), height))
    elif cmd == "switch":
        count, switches = int(sys.argv[2]), int(sys.argv[3])
        red = pixel(*page)  # onglet 1 affiché : page de couleur franche
        rows = open_tabs(count, height)
        blank = pixel(*page)
        if blank == red:
            sys.exit("page vide et page de couleur indiscernables")
        print(f"couleur_page={red:06x} couleur_vide={blank:06x}", file=sys.stderr)
        click(150, rows[0])  # départ sur l'onglet 1 : la première bascule part d'un état connu
        if not wait_pixel(*page, red):
            sys.exit("retour à l'onglet 1 : page de couleur jamais affichée")
        time.sleep(0.3)
        target = 0
        for _ in range(switches):
            target = count - 1 if target == 0 else 0
            expected = red if target == 0 else blank
            click(150, rows[target])
            t0 = time.monotonic()
            if not wait_pixel(*page, expected):
                sys.exit("pixel attendu jamais atteint")
            # page : le pixel coloré n'apparaît qu'après show(). vide : le noir apparaît dès hide(), borne basse.
            print(f"{'page' if target == 0 else 'vide'} {(time.monotonic() - t0) * 1000:.2f}")
            time.sleep(0.3)
    else:
        sys.exit(f"commande inconnue : {cmd}")


main()
