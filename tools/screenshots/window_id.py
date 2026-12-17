"""Prints the id (hex) of the largest X11 window whose title contains a substring: `window_id.py SUBSTRING`.

shortcut: on a real desktop a larger, unrelated window whose title contains SUBSTRING can win; the factory
captures under Xvfb only, so the substring contract stays as is.

Exit codes: 0 found, 1 no such window, 2 no usable display.
"""

import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "engine"))  # python3 -I leaves the script directory off sys.path
import xlib


def main():
    display = xlib.open_display(exit_code=2)
    xlib.ignore_x_errors()
    found = xlib.toplevel_window(display, lambda title: sys.argv[1] in title)
    if found is None:
        return 1
    print(hex(found[0]))
    return 0


sys.exit(main())
