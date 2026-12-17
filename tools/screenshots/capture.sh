#!/usr/bin/env bash
# Writes a PNG of the largest window whose title contains a substring.
#   capture.sh <window-title-substring> <out.png>   (DISPLAY must point at the server)
# Exit codes: 0 done, 2 usage or environment error (no DISPLAY, no matching window).
set -euo pipefail
die() { echo "capture.sh: $*" >&2; exit 2; }
[ $# -eq 2 ] && [ -n "$1" ] || die "usage: capture.sh <window-title-substring> <out.png>"
[ -n "${DISPLAY:-}" ] || die "DISPLAY not set"
command -v import >/dev/null || die "import (ImageMagick) not found"
here="$(dirname "$0")"
id="$(python3 -I "$here/window_id.py" "$1")" || { [ $? -eq 1 ] && die "no window with a title containing '$1' on $DISPLAY"; die "no usable display: $DISPLAY"; }
import -window "$id" "PNG:$2" || die "import failed for window $id"
