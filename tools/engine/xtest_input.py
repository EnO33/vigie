"""Clics et frappes XTest vers l'affichage courant (libX11/libXtst via ctypes), pour les sondes de focus.

  xtest_input.py click X Y            déplace le pointeur à (X, Y) de la racine et clique (bouton 1)
  xtest_input.py click X Y N          same, N times (1-3) from this one process, 50 ms apart: a multi-click (3 = select all text)
  xtest_input.py move X Y             moves the pointer to root (X, Y) without clicking
  xtest_input.py rclick X Y           moves the pointer to root (X, Y) and clicks button 3 (context menu)
  xtest_input.py down | up            presses | releases button 1 at the current pointer position
  xtest_input.py type TEXTE           tape TEXTE (seulement [a-z0-9 ./:] ; Maj n'est appuyée que pour « : »), une touche toutes les 20 ms
  xtest_input.py chord MODS KEY       presses KEY (a letter a-z) with MODS held (ctrl, shift, super, comma-separated; "-" for none)
  xtest_input.py modifier MOD         presses MOD alone (ctrl, shift, super)
  xtest_input.py enter                appuie sur Entrée
  xtest_input.py escape               presses Escape
  xtest_input.py hold-escape          holds Escape for 1.5 s: one press, the server's auto-repeat, one release
  xtest_input.py key NAME             presses one of tab, space, down, up
  xtest_input.py type-for SECONDES    tape « a » toutes les 100 ms pendant SECONDES, sans jamais appuyer sur Entrée
"""

import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib
from xlib import x11, xtst

display = xlib.open_display()


def click(x, y, count=1):
    move(x, y)
    for i in range(count):
        if i:
            time.sleep(0.05)  # well under any double-click time, fixed whatever the host load
        button(1)
        button(0)


def move(x, y):
    xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
    x11.XFlush(display)


def button(is_press, number=1):
    xtst.XTestFakeButtonEvent(display, number, is_press, 0)
    x11.XFlush(display)


def press_keysym(keysym, name):
    xlib.press_keysym(display, keysym, name)


def hold_keysym(keysym, name):
    xlib.hold_keysym(display, keysym, name)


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
    press_keysym(ord(char), char)  # ASCII latin-1 keysym = the character's code


MODIFIERS = {"ctrl": 0xFFE3, "shift": 0xFFE1, "super": 0xFFEB}  # Control_L, Shift_L, Super_L


NAMED_KEYS = {"tab": 0xFF09, "space": 0x20, "down": 0xFF54, "up": 0xFF52}  # Tab, space, Down, Up


def chord(mods, char):
    names = [] if mods == "-" else mods.split(",")
    if not all(n in MODIFIERS for n in names) or not (len(char) == 1 and char.isascii() and char.islower()):
        sys.exit(f"unsupported chord {mods!r} {char!r}")
    codes = [x11.XKeysymToKeycode(display, MODIFIERS[n]) for n in names]
    if 0 in codes:
        sys.exit(f"no keycode for a modifier of {mods!r}")
    for code in codes:
        xtst.XTestFakeKeyEvent(display, code, 1, 0)
    # Shift gives the upper-case keysym on the wire, as a real keyboard does.
    press_keysym(ord(char.upper()) if "shift" in names else ord(char), char)
    for code in reversed(codes):
        xtst.XTestFakeKeyEvent(display, code, 0, 0)
    x11.XFlush(display)


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "click" and len(sys.argv) in (4, 5):
        count = int(sys.argv[4]) if len(sys.argv) == 5 else 1
        if not 1 <= count <= 3:
            sys.exit(f"click count must be 1-3, got {count}")
        click(int(sys.argv[2]), int(sys.argv[3]), count)
    elif cmd == "move" and len(sys.argv) == 4:
        move(int(sys.argv[2]), int(sys.argv[3]))
    elif cmd == "rclick" and len(sys.argv) == 4:
        move(int(sys.argv[2]), int(sys.argv[3]))
        button(1, 3)
        button(0, 3)
    elif cmd in ("down", "up") and len(sys.argv) == 2:
        button(cmd == "down")
    elif cmd == "type" and len(sys.argv) == 3:
        for char in sys.argv[2]:
            check(char)  # whole text validated before the first key event; press() does not re-check
        for char in sys.argv[2]:
            press(char)
            time.sleep(0.02)
    elif cmd == "chord" and len(sys.argv) == 4:
        chord(sys.argv[2], sys.argv[3])
    elif cmd == "modifier" and len(sys.argv) == 3 and sys.argv[2] in MODIFIERS:
        press_keysym(MODIFIERS[sys.argv[2]], sys.argv[2])
    elif cmd == "enter" and len(sys.argv) == 2:
        press_keysym(0xFF0D, "Return")
    elif cmd == "escape" and len(sys.argv) == 2:
        press_keysym(0xFF1B, "Escape")
    elif cmd == "hold-escape" and len(sys.argv) == 2:
        hold_keysym(0xFF1B, "Escape")
    elif cmd == "key" and len(sys.argv) == 3 and sys.argv[2] in NAMED_KEYS:
        press_keysym(NAMED_KEYS[sys.argv[2]], sys.argv[2])
    elif cmd == "type-for" and len(sys.argv) == 3:
        end = time.monotonic() + float(sys.argv[2])
        while time.monotonic() < end:
            press("a")
            time.sleep(0.1)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
