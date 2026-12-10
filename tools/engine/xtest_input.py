"""Clics et frappes XTest vers l'affichage courant (libX11/libXtst via ctypes), pour les sondes de focus.

  xtest_input.py click X Y            déplace le pointeur à (X, Y) de la racine et clique (bouton 1)
  xtest_input.py type TEXTE           tape TEXTE (seulement [a-z0-9 ./:] ; Maj n'est appuyée que pour « : »), une touche toutes les 20 ms
  xtest_input.py enter                appuie sur Entrée
  xtest_input.py type-for SECONDES    tape « a » toutes les 100 ms pendant SECONDES, sans jamais appuyer sur Entrée
"""

import ctypes
import sys
import time

x11 = ctypes.CDLL("libX11.so.6")
xtst = ctypes.CDLL("libXtst.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XKeysymToKeycode.restype = ctypes.c_ubyte
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XFlush.argtypes = [ctypes.c_void_p]
xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]

display = x11.XOpenDisplay(None)
if not display:
    sys.exit("pas d'affichage X")


def click(x, y):
    xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
    xtst.XTestFakeButtonEvent(display, 1, 1, 0)
    xtst.XTestFakeButtonEvent(display, 1, 0, 0)
    x11.XFlush(display)


def press_keysym(keysym, name):
    code = x11.XKeysymToKeycode(display, keysym)
    if code == 0:
        sys.exit(f"pas de touche pour {name!r}")
    xtst.XTestFakeKeyEvent(display, code, 1, 0)
    xtst.XTestFakeKeyEvent(display, code, 0, 0)
    x11.XFlush(display)


def check(char):
    if not (char.isascii() and (char.islower() or char.isdigit() or char in " ./:")):
        sys.exit(f"caractère non géré {char!r} : seulement [a-z0-9 ./:]")


def press(char):
    if char == ":":
        shift = x11.XKeysymToKeycode(display, 0xFFE1)  # Shift_L
        xtst.XTestFakeKeyEvent(display, shift, 1, 0)
        press_keysym(ord(";"), ";")
        xtst.XTestFakeKeyEvent(display, shift, 0, 0)
        x11.XFlush(display)
        return
    press_keysym(ord(char), char)  # keysym ASCII latin-1 = code du caractère


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "click" and len(sys.argv) == 4:
        click(int(sys.argv[2]), int(sys.argv[3]))
    elif cmd == "type" and len(sys.argv) == 3:
        for char in sys.argv[2]:
            check(char)  # whole text validated before the first key event; press() does not re-check
        for char in sys.argv[2]:
            press(char)
            time.sleep(0.02)
    elif cmd == "enter" and len(sys.argv) == 2:
        press_keysym(0xFF0D, "Return")
    elif cmd == "type-for" and len(sys.argv) == 3:
        end = time.monotonic() + float(sys.argv[2])
        while time.monotonic() < end:
            press("a")
            time.sleep(0.1)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
