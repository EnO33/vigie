"""Cherche une fenêtre X11 par son titre (XFetchName, libX11) : `find_window_title.py TITRE`.

Code 0 si une fenêtre porte exactement ce titre, 1 sinon. Évite la dépendance à x11-utils.
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib


def main():
    display = xlib.open_display()
    wanted = sys.argv[1]
    return 0 if xlib.find_window(display, lambda title: title == wanted) else 1


sys.exit(main())
