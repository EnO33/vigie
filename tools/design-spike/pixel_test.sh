#!/usr/bin/env bash
# Tests of pixel.sh: parsing of recorded `import … txt:-` output, and argument checks (no X server needed).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n pixel.sh && bash -n pixel_test.sh || fail "bash -n"
# shellcheck source=pixel.sh
source ./pixel.sh

# Recorded on Xvfb with ImageMagick Q16 (spike-m3, red fixture page, then chrome background).
red=$'# ImageMagick pixel enumeration: 1,1,0,65535,srgb\n0,0: (65535,0,0)  #FFFF00000000  red'
blue=$'# ImageMagick pixel enumeration: 1,1,0,65535,srgb\n0,0: (13107,26214,39321)  #333366669999  srgb(51,102,153)'
q8=$'# ImageMagick pixel enumeration: 1,1,0,255,srgb\n0,0: (51,102,153)  #336699  srgb(51,102,153)'
[ "$(parse_txt 640 400 <<<"$red")" = "640,400 #FF0000" ] || fail "red"
[ "$(parse_txt 150 400 <<<"$blue")" = "150,400 #336699" ] || fail "chrome background"
[ "$(parse_txt 1 2 <<<"$q8")" = "1,2 #336699" ] || fail "Q8"
# Recorded: `pixel.sh 5000 5000` on a 1280x800 Xvfb (import only warns, no pixel is read).
off=$'# ImageMagick pixel enumeration: 1,1,0,65535,srgba\n0,0: (65535,65535,65535,0)  #FFFFFFFFFFFF0000  srgba(255,255,255,0)'
parse_txt 5000 5000 <<<"$off" 2>/dev/null && fail "off-screen pixel accepted"
# Rounding: 32896/65535*255 = 127.9981..., must give 80 (128).
mid=$'# ImageMagick pixel enumeration: 1,1,0,65535,srgb\n0,0: (32896,32896,32896)  #808080  gray'
[ "$(parse_txt 1 2 <<<"$mid")" = "1,2 #808080" ] || fail "rounding"
# Recorded: `pixel.sh 320 5` on a 320x200 Xvfb: import ignores the crop and dumps the whole root.
edge=$'# ImageMagick pixel enumeration: 320,200,0,65535,srgb\n0,0: (0,0,0)  #000000  black\n1,0: (0,0,0)  #000000  black'
parse_txt 320 5 <<<"$edge" 2>/dev/null && fail "full-screen dump accepted"
parse_txt 1 2 <<<"garbage" 2>/dev/null && fail "garbage accepted"

for args in "" "1" "1 2 3" "a 2" "1 -2" "1 2.5"; do
  # shellcheck disable=SC2086
  err="$(DISPLAY=:0 ./pixel.sh $args 2>&1 >/dev/null)"; code=$?
  [ "$code" -eq 2 ] || fail "args '$args': exit $code, expected 2"
  grep -q '^usage:' <<<"$err" || fail "args '$args': no usage line: $err"
done
echo "pixel_test.sh: ok"
