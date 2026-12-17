#!/usr/bin/env bash
# Proofs of C5 (a font shipped with Vigie is used by the chrome view, no network request) for the design-spike prototype.
#   font.sh <prototype-binary> <font-file> [output-dir]
# Mechanisms (the prototype's --font-mechanism): data (base64 data: URL in the HTML), proto (custom protocol, with_html),
# proto-origin (custom protocol, the chrome loaded from vigie://chrome/index.html), file (file:// URL).
# Pixels come from the X server: the digest covers the 300x50 area at (0,100) where the chrome draws its test string.
# Exit codes: 0 every check passed, 1 a check failed, 2 usage or environment error.
AREA=300x50+0+100 NET_SECONDS=30

die() { echo "font.sh: $*" >&2; exit 2; }

# digest_of: sha256 of the raw pixels read on stdin (first field only).
digest_of() { sha256sum | cut -d' ' -f1; }

# font_report <file>: the last "CHROME font ..." line of the prototype's stdout, without the prefix (empty if none).
font_report() { sed -n 's/^CHROME font //p' "$1" | tail -n 1; }

# face_status <report>: "loaded" when document.fonts.check is true and the face is loaded, "failed" on a load error, else "unknown".
face_status() {
  case "$1" in
    "check=true faces="*":loaded"*) echo loaded ;;
    "load-error"*|"check=false"*) echo failed ;;
    *) echo unknown ;;
  esac
}

# inet_connects <strace-file>: how many connect() calls to an AF_INET or AF_INET6 address the trace holds.
inet_connects() { grep -cE 'connect\(.*sa_family=AF_INET6?[,)]' "$1" || true; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
[ $# -ge 2 ] && [ $# -le 3 ] || die "usage: font.sh <prototype-binary> <font-file> [output-dir]"
PROTO="$(realpath -- "$1" 2>/dev/null)" && [ -x "$PROTO" ] || die "prototype binary not executable: $1"
FONT="$(realpath -- "$2" 2>/dev/null)" && [ -f "$FONT" ] || die "font file not found: $2"
OUT="$(realpath -m -- "${3:-$(mktemp -d)}")"
mkdir -p "$OUT"

if [ "${FONT_INNER:-}" != 1 ]; then
  for t in xvfb-run import strace fc-list; do command -v "$t" >/dev/null || die "$t is required"; done
  FONT_INNER=1 xvfb-run -a -s "-screen 0 1280x800x24" "$0" "$PROTO" "$FONT" "$OUT"
  exit $?
fi

D="$ROOT/tools/design-spike"
TMP="$(mktemp -d)"
PID=""
# strace ignores SIGTERM: kill the traced child first (pkill -P), then the process itself.
stop() { [ -z "$PID" ] || { pkill -TERM -P "$PID" 2>/dev/null || true; kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }; }
trap 'stop; rm -rf "$TMP"' EXIT
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
status=0
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; status=1; }

# The proof must not come from a system font: the bundled family names are not installed.
fc-list : family | grep -qiE '^(inter|vigiebundled)' && die "a system font named Inter or VigieBundled is installed: the proof would be void"
FAMILY="$(fc-scan --format '%{family}' "$FONT" | cut -d, -f1)"
echo "info font file $FONT, family '$FAMILY', sha256 $(sha256sum "$FONT" | cut -d' ' -f1), $(stat -c %s "$FONT") bytes"

# run <label> <page> <prototype args…> (env PRE=prefix command, e.g. strace): starts the prototype, waits for the marker and for the chrome's
# font report (a missing font still reports), then leaves it running. Output in $TMP/out.$label.
run() {
  local label="$1" page="$2"; shift 2
  stop
  : >"$TMP/out.$label"
  $PRE "$PROTO" --page "$D/fixtures/$page" "$@" >"$TMP/out.$label" 2>"$TMP/err.$label" &
  PID=$!
  local i
  for i in $(seq 150); do
    if grep -qxF VIGIE_SPIKE_READY "$TMP/out.$label" && [ -n "$(font_report "$TMP/out.$label")" ]; then sleep 1; return 0; fi
    kill -0 "$PID" 2>/dev/null || { cat "$TMP/err.$label" >&2; die "$label: prototype exited early"; }
    sleep 0.2
  done
  die "$label: no marker or no font report after 30 s"
}
digest() { import -window root -crop "$AREA" rgb:- | digest_of; }
# colours: number of distinct colours in the area (1 = blank).
colours() { import -window root -crop "$AREA" -format %k info:; }
shot() { import -window root "$OUT/$1.png"; echo "screenshot $OUT/$1.png"; }
PRE=""

# ---- reference renders -------------------------------------------------------------------------------------------
# default font: the family has no usable source (file missing), so the test string falls back to the CSS generic (serif).
run default white.html --effects font --font-mechanism data --font-file "$TMP/does-not-exist.ttf"
DEFAULT="$(digest)"; DEFAULT_COLOURS="$(colours)"; shot default
echo "info default (fallback) render: digest $DEFAULT, $DEFAULT_COLOURS colours, report: $(font_report "$TMP/out.default")"
# reference: the same font reached through fontconfig (a private config, no @font-face source) and asked for by its family name.
mkdir "$TMP/fonts"; cp "$FONT" "$TMP/fonts/"
cat >"$TMP/fonts.conf" <<XML
<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd"><fontconfig><include ignore_missing="yes">/etc/fonts/fonts.conf</include><dir>$TMP/fonts</dir><cachedir>$TMP/fccache</cachedir></fontconfig>
XML
FONTCONFIG_FILE="$TMP/fonts.conf" run reference white.html --effects font --font-mechanism data --font-file "$TMP/does-not-exist.ttf" --font-family "$FAMILY"
REF="$(digest)"; shot reference
echo "info reference render (font installed in a private fontconfig directory, family '$FAMILY'): digest $REF"
[ "$REF" != "$DEFAULT" ] && ok "the reference render differs from the default font" || bad "the reference render equals the default font"

# ---- the three mechanisms ------------------------------------------------------------------------------------------
for m in data proto proto-origin file; do
  echo "== mechanism $m"
  run "$m" white.html --effects font --font-mechanism "$m" --font-file "$FONT"
  got="$(digest)"; rep="$(font_report "$TMP/out.$m")"; shot "$m"
  echo "info report: $rep; digest $got"
  if [ "$m" = file ]; then
    # Expected to fail: with_html content has no file:// access. Recorded, not a criterion.
    echo "info file: face $(face_status "$rep"), same pixels as the reference: $([ "$got" = "$REF" ] && echo yes || echo no), same as the default font: $([ "$got" = "$DEFAULT" ] && echo yes || echo no)"
    continue
  fi
  [ "$(face_status "$rep")" = loaded ] && ok "$m: FontFace loaded, document.fonts.check true" || bad "$m: face not loaded ($rep)"
  [ "$got" != "$DEFAULT" ] && ok "$m: pixels differ from the default font" || bad "$m: pixels equal the default font"
  [ "$got" = "$REF" ] && ok "$m: pixels match the reference render of the font" || bad "$m: pixels differ from the reference render"
done

# ---- missing and corrupt font ---------------------------------------------------------------------------------------
head -c 4096 /dev/urandom >"$TMP/corrupt.ttf"
: >"$TMP/empty.ttf"
head -c 20000 "$FONT" >"$TMP/truncated.ttf"
for m in data proto; do
  for kind in does-not-exist corrupt empty truncated; do
    run "$m-$kind" white.html --effects font --font-mechanism "$m" --font-file "$TMP/$kind.ttf"
    got="$(digest)"; n="$(colours)"; rep="$(font_report "$TMP/out.$m-$kind")"
    echo "info $m, $kind: report '$rep', digest $got, $n colours"
    kill -0 "$PID" 2>/dev/null && ok "$m, $kind: no crash" || bad "$m, $kind: the prototype died"
    [ "$n" -gt 2 ] && ok "$m, $kind: text drawn ($n colours)" || bad "$m, $kind: blank text"
    [ "$got" = "$DEFAULT" ] && ok "$m, $kind: same pixels as the system fallback" || bad "$m, $kind: not the system fallback render"
  done
done

# ---- a page view must not reach the chrome's protocol ---------------------------------------------------------------
for m in proto proto-origin; do
  run "page-$m" font-page.html --effects font --font-mechanism "$m" --font-file "$FONT"
  sleep 1; echo "info page view, $m: $(grep '^PAGE ' "$TMP/out.page-$m" | tr '\n' ';')"
  grep -q '^PAGE fetch=ok' "$TMP/out.page-$m" && bad "$m: a page view fetched the chrome's font" || ok "$m: a page view cannot fetch vigie://font/inter.ttf"
  grep -q '^PAGE fontface=.*:loaded' "$TMP/out.page-$m" && bad "$m: a page view loaded the chrome's font" || ok "$m: a page view cannot load it as a font"
done

# ---- network: strace from the start, NET_SECONDS ------------------------------------------------------------------
# Method of #243 (vigie-shell-mesures.md section 11): strace -f on the whole process tree, connects only.
# Positive control: a page that does reach a local HTTP server must show up as an AF_INET connect, or "0" would prove nothing.
echo "== network: positive control (the page loads an iframe from a local HTTP server)"
mkdir "$TMP/srv"; echo control >"$TMP/srv/a.txt"
python3 -I -m http.server 18765 --bind 127.0.0.1 --directory "$TMP/srv" >"$TMP/srv.log" 2>&1 &
SRV=$!
trap 'stop; kill "$SRV" 2>/dev/null || true; rm -rf "$TMP"' EXIT
sleep 1
strace -f -qq -e trace=connect -o "$TMP/strace.control" "$PROTO" --page "$D/fixtures/net-control.html" --effects "" >/dev/null 2>&1 &
PID=$!
sleep 6; stop; kill "$SRV" 2>/dev/null || true
n="$(inet_connects "$TMP/strace.control")"
[ "$n" -gt 0 ] && ok "control: strace saw $n AF_INET connect to the local server" || bad "control: strace saw no AF_INET connect (the method cannot see network use)"

for m in data proto proto-origin; do
  echo "== network, mechanism $m, $NET_SECONDS s from start"
  stop; : >"$TMP/out.net"
  strace -f -qq -e trace=connect,sendto,sendmsg,sendmmsg -o "$TMP/strace.$m" \
    "$PROTO" --page "$D/fixtures/white.html" --effects font --font-mechanism "$m" --font-file "$FONT" >"$TMP/out.net" 2>"$TMP/err.net" &
  PID=$!
  sleep "$NET_SECONDS"
  kill -0 "$PID" 2>/dev/null || bad "$m: died under strace"
  rep="$(font_report "$TMP/out.net")"
  [ "$(face_status "$rep")" = loaded ] && ok "$m under strace: font loaded" || bad "$m under strace: font not loaded ($rep)"
  stop
  n="$(inet_connects "$TMP/strace.$m")"
  echo "info $m: $(wc -l <"$TMP/strace.$m") traced calls, families: $(grep -oE 'sa_family=AF_[A-Z0-9]+' "$TMP/strace.$m" | sort | uniq -c | tr '\n' ' ')"
  [ "$n" -eq 0 ] && ok "$m: 0 AF_INET/AF_INET6 connect in $NET_SECONDS s" || { bad "$m: $n AF_INET/AF_INET6 connect"; grep -E 'sa_family=AF_INET6?[,)]' "$TMP/strace.$m" | head -5; }
  cp "$TMP/strace.$m" "$OUT/strace.$m.txt"
done
exit "$status"
