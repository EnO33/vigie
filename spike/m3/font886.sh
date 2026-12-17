#!/usr/bin/env bash
# #889 throwaway: data: font under the product CSP. font886.sh <prototype> <work-dir with run1/ subsets and full fonts> <out-dir>
# Uses font.sh helpers and fixtures from the main checkout (sourced).
set -uo pipefail
D=/workspace/repo/tools/design-spike
. "$D/font.sh"
PROTO="$(realpath "$1")"; FD="$(realpath "$2")"; OUT="$(realpath -m "$3")"; mkdir -p "$OUT"
if [ "${F886_INNER:-}" != 1 ]; then F886_INNER=1 exec xvfb-run -a -s "-screen 0 1280x800x24" "$0" "$PROTO" "$FD" "$OUT"; fi
TMP="$(mktemp -d)"; PID=""
stop() { [ -z "$PID" ] || { pkill -TERM -P "$PID" 2>/dev/null || true; kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }; }
trap 'stop; rm -rf "$TMP"' EXIT
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" GDK_BACKEND=x11; unset WAYLAND_DISPLAY
fc-list : family | grep -qiE '^(inter|vigiebundled)' && { echo "system Inter installed: void"; exit 2; }
AREA=300x50+0+100
digest() { import -window root -crop "$AREA" rgb:- | sha256sum | cut -d' ' -f1; }
colours() { import -window root -crop "$AREA" -format %k info:; }
# Probe script text, byte for byte as font_html emits it (Rust string continuation strips the newlines).
PROBE="const send=m=>window.ipc.postMessage(m);document.fonts.load(\"28px 'VigieBundled'\").then(()=>{const st=[...document.fonts].map(f=>f.family+':'+f.status).join(',');send('font check='+document.fonts.check(\"28px 'VigieBundled'\")+' faces='+st);}).catch(e=>send('font load-error '+e));"
H="$(printf %s "$PROBE" | openssl dgst -sha256 -binary | base64 -w0)"
# Product CSP, chrome.html line 5, with the probe's hash in place of the product script's.
CSP_NO="default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-$H'"
CSP_FS="$CSP_NO; font-src data:"
echo "info probe sha256-$H"; echo "info CSP_NO: $CSP_NO"; echo "info CSP_FS: $CSP_FS"
PRE=""
run() { # label csp mime font [family]
  local label=$1 csp=$2 mime=$3 font=$4 fam=${5:-VigieBundled}; stop; : >"$TMP/out.$label"
  SPIKE_CSP="$csp" SPIKE_FONT_MIME="$mime" $PRE "$PROTO" --page "$D/fixtures/white.html" --effects font --font-mechanism data --font-file "$font" --font-family "$fam" >"$TMP/out.$label" 2>"$TMP/err.$label" &
  PID=$!
  for i in $(seq 150); do
    grep -qxF VIGIE_SPIKE_READY "$TMP/out.$label" && [ -n "$(font_report "$TMP/out.$label")" ] && { sleep 1; return 0; }
    kill -0 $PID 2>/dev/null || { echo "$label: exited early"; cat "$TMP/err.$label"; return 1; }
    sleep 0.2
  done; echo "$label: no report after 30 s (probe script blocked or no marker)"; return 1
}
report() { echo "RESULT $1: report='$(font_report "$TMP/out.$1")' digest=$(digest) colours=$(colours)"; import -window root "$OUT/$1.png"; }
SUBR="$FD/run1/sub-Regular"; FULLR="$FD/run1/full-Regular"
echo "== default (no usable font), reference"
run default "$CSP_FS" font/woff2 "$TMP/missing.woff2" && report default
mkdir "$TMP/fonts"; cp "$FULLR.ttf" "$TMP/fonts/"
cat >"$TMP/fonts.conf" <<XML
<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd"><fontconfig><include ignore_missing="yes">/etc/fonts/fonts.conf</include><dir>$TMP/fonts</dir><cachedir>$TMP/fccache</cachedir></fontconfig>
XML
FAMILY="$(fc-scan --format '%{family}' "$FULLR.ttf" | cut -d, -f1)"; echo "info reference family '$FAMILY' file full-Regular.ttf"
FONTCONFIG_FILE="$TMP/fonts.conf" run reference "$CSP_FS" font/woff2 "$TMP/missing.woff2" "$FAMILY" && report reference
echo "== matrix"
for csp in NO FS; do eval C=\$CSP_$csp
  for v in "sub-Regular woff2 font/woff2" "sub-Regular ttf font/ttf" "sub-Bold woff2 font/woff2" "full-Regular woff2 font/woff2" "full-Regular ttf font/ttf"; do
    set -- $v; l="$csp-$1-$2"
    run "$l" "$C" "$3" "$FD/run1/$1.$2" && report "$l"
  done
done
echo "== truncated / corrupt under CSP_FS"
for v in woff2 ttf; do mime=font/$v
  head -c 10000 "$SUBR.$v" >"$TMP/trunc.$v"; head -c 4096 /dev/urandom >"$TMP/corrupt.$v"
  for k in trunc corrupt; do run "bad-$k-$v" "$CSP_FS" "$mime" "$TMP/$k.$v" && { report "bad-$k-$v"; kill -0 $PID 2>/dev/null && echo "alive bad-$k-$v"; }; done
done
echo "== network, 30 s, CSP_FS + woff2"
mkdir "$TMP/srv"; echo control >"$TMP/srv/a.txt"
python3 -I -m http.server 18765 --bind 127.0.0.1 --directory "$TMP/srv" >"$TMP/srv.log" 2>&1 & SRV=$!; sleep 1
strace -f -qq -e trace=connect,sendto,sendmsg,sendmmsg -o "$TMP/strace.control" "$PROTO" --page "$D/fixtures/net-control.html" --effects "" >/dev/null 2>&1 & PID=$!
sleep 6; stop; kill $SRV 2>/dev/null
echo "RESULT control: AF_INET connects=$(inet_connects "$TMP/strace.control") (server log: $(grep -c GET "$TMP/srv.log") GET)"
SPIKE_CSP="$CSP_FS" SPIKE_FONT_MIME=font/woff2 strace -f -qq -e trace=connect,sendto,sendmsg,sendmmsg -o "$TMP/strace.font" "$PROTO" --page "$D/fixtures/white.html" --effects font --font-mechanism data --font-file "$SUBR.woff2" >"$TMP/out.net" 2>"$TMP/err.net" & PID=$!
sleep 30; kill -0 $PID 2>/dev/null && echo "alive after 30 s"; echo "report: $(font_report "$TMP/out.net")"; stop
echo "RESULT net: $(wc -l <"$TMP/strace.font") traced calls; $(grep -oE 'sa_family=AF_[A-Z0-9]+' "$TMP/strace.font" | sort | uniq -c | tr '\n' ' '); AF_INET/AF_INET6 connects=$(inet_connects "$TMP/strace.font")"
