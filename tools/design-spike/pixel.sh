#!/usr/bin/env bash
# Prints "X,Y #RRGGBB": the pixel at X,Y read from the X server (never from a GTK buffer).
#   pixel.sh X Y        (DISPLAY must point at the server)
# Exit codes: 0 done, 2 usage or environment error.

die() { echo "pixel.sh: $*" >&2; exit 2; }

# parse_txt <x> <y>: reads `import … txt:-` on stdin, prints "X,Y #RRGGBB" (8-bit per channel).
# The header's 4th field is the channel maximum (65535 on a Q16 build, 255 on Q8).
parse_txt() {
  awk -v x="$1" -v y="$2" '
    # import ignores a crop that starts on the screen edge and dumps the whole root: accept 1x1 only.
    NR == 1 { n = split($0, h, ","); max = h[4] + 0; if ($0 !~ /enumeration: 1,1,/) exit 1; next }
    /^[0-9]+,[0-9]+: *\(/ {
      s = $0; sub(/^[^(]*\(/, "", s); sub(/\).*$/, "", s)
      n = split(s, c, ",")
      # A 4th value of 0 is transparent: import found no pixel there (point off screen).
      if (n < 3 || max <= 0 || (n >= 4 && c[4] + 0 == 0)) exit 1
      printf "%s,%s #%02X%02X%02X\n", x, y,
        int(c[1] * 255 / max + 0.5), int(c[2] * 255 / max + 0.5), int(c[3] * 255 / max + 0.5)
      found = 1; exit 0
    }
    END { exit found ? 0 : 1 }'
}

# Lets pixel_test.sh load the functions without reading a pixel.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

set -euo pipefail
usage() { echo "usage: pixel.sh X Y   (non-negative integers)" >&2; exit 2; }
[ $# -eq 2 ] && [[ $1 =~ ^[0-9]+$ ]] && [[ $2 =~ ^[0-9]+$ ]] || usage
command -v import >/dev/null || die "import (ImageMagick) not found"
[ -n "${DISPLAY:-}" ] || die "DISPLAY not set"
raw="$(import -window root -crop "1x1+$1+$2" txt:-)" || die "cannot read the X server at $DISPLAY"
parse_txt "$1" "$2" <<<"$raw" || die "unreadable import output: $(head -n1 <<<"$raw")"
