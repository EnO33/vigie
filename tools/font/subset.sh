#!/usr/bin/env bash
# Rebuilds crates/vigie-adapter-wry/assets/fonts/ from Inter 4.1 (story #894, ADR-0015 §2).
# Run by hand; neither the build nor the gates call it.
# Needs: curl, sha256sum, python3 with fonttools 4.69.1 and brotli 1.2.1 importable
# (if they are not installed, set FONT_TOOLS_PATH to their directories, colon-separated:
# FONT_TOOLS_PATH=/path/to/fonttools:/path/to/brotli; PYTHONPATH is ignored by python3 -I).
set -euo pipefail

URL="https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip"
ZIP_SHA256="9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e"
# Latin, Latin-1, Latin Extended-A, general punctuation, euro, trade mark, warning sign (lost-tab mark).
UNICODES="U+0000-007F,U+0080-00FF,U+0100-017F,U+2000-206F,U+20AC,U+2122,U+26A0"

out="$(cd "$(dirname "$0")/../../crates/vigie-adapter-wry/assets/fonts" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"

curl --fail --silent --show-error --location --output Inter-4.1.zip "$URL"
actual="$(sha256sum Inter-4.1.zip | cut -d' ' -f1)"
if [ "$actual" != "$ZIP_SHA256" ]; then
  echo "SHA-256 mismatch for Inter-4.1.zip: expected $ZIP_SHA256, got $actual" >&2
  exit 1
fi

mkdir unzipped
python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' Inter-4.1.zip unzipped
cp unzipped/LICENSE.txt "$out/Inter-LICENSE.txt"

subset() { # pyftsubset entry point, isolated mode
  python3 -I -c 'import sys
sys.path[:0] = sys.argv[1].split(":") if sys.argv[1] else []
from fontTools.subset import main
main(sys.argv[2:])' "${FONT_TOOLS_PATH:-}" "$@"
}

for weight in Regular Bold; do
  subset "unzipped/extras/ttf/Inter-$weight.ttf" --unicodes="$UNICODES" --name-IDs=0,1,2,3,4,5,6,13,14 \
    --flavor=woff2 --output-file="$out/Inter-$weight.subset.woff2"
  sha256sum "$out/Inter-$weight.subset.woff2"
done
sha256sum "$out/Inter-LICENSE.txt"
