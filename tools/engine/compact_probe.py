"""Latency probe for the compact-mode evidence (#1117, ADR-0014 C3 method, upper bound).

  compact_probe.py chord X Y W H [LIMIT_MS]          sends Ctrl+Shift+S, then reads the root rectangle until it differs
  compact_probe.py move PX PY X Y W H [LIMIT_MS]     moves the pointer to (PX, PY), then reads the rectangle until it differs

Prints the milliseconds from the trigger to the first read that differs from the read taken just before it
(the pixel read is included, so the figure is an upper bound). Exit 1: no change within LIMIT_MS (default 2000).
"""

import ctypes
import hashlib
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python3 -I leaves the script directory off sys.path
import xlib
import xtest_input


def digest(x, y, w, h):
    img = xlib.get_image(xtest_input.display, x, y, w, h)
    if not img:
        sys.exit("compact_probe: cannot read the rectangle")
    view = ctypes.cast(img, ctypes.POINTER(xlib.XImage)).contents
    try:
        return hashlib.sha256(ctypes.string_at(view.data, view.bytes_per_line * h)).digest()
    finally:
        xlib.x11.XDestroyImage(img)


def main(argv):
    if len(argv) >= 6 and argv[1] == "chord":
        trigger, rest = (lambda: xtest_input.chord("ctrl,shift", "s")), argv[2:]
    elif len(argv) >= 8 and argv[1] == "move":
        px, py = int(argv[2]), int(argv[3])
        trigger, rest = (lambda: xtest_input.move(px, py)), argv[4:]
    else:
        sys.exit(__doc__)
    x, y, w, h = (int(v) for v in rest[:4])
    limit = int(rest[4]) if len(rest) > 4 else 2000
    before = digest(x, y, w, h)
    start = time.monotonic()
    trigger()
    while (time.monotonic() - start) * 1000 < limit:
        if digest(x, y, w, h) != before:
            print(round((time.monotonic() - start) * 1000))
            return
        time.sleep(0.001)  # single-threaded Xvfb must also draw the frame being timed
    sys.exit(f"compact_probe: no pixel change within {limit} ms")


main(sys.argv)
