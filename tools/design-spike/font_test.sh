#!/usr/bin/env bash
# Tests of font.sh: argument handling and the parsers on fixed inputs (no X server needed).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n font.sh && bash -n font_test.sh || fail "bash -n"
# shellcheck source=font.sh
source ./font.sh

[ "$(printf 'abc' | digest_of)" = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad ] || fail "digest_of"
[ "$(printf 'abd' | digest_of)" != "$(printf 'abc' | digest_of)" ] || fail "digest_of must depend on the input"

rec="$(mktemp)"; trap 'rm -f "$rec"' EXIT
printf '%s\n' 'CHROME font load-error NetworkError' VIGIE_SPIKE_READY 'CHROME font check=true faces=VigieBundled:loaded' 'PAGE fetch=error x' >"$rec"
[ "$(font_report "$rec")" = 'check=true faces=VigieBundled:loaded' ] || fail "font_report takes the last line"
printf 'VIGIE_SPIKE_READY\n' >"$rec"; [ -z "$(font_report "$rec")" ] || fail "no report must give nothing"

[ "$(face_status 'check=true faces=VigieBundled:loaded')" = loaded ] || fail "loaded"
[ "$(face_status 'check=true faces=VigieBundled:error')" = unknown ] || fail "check true but face in error is not loaded"
[ "$(face_status 'load-error NetworkError: x')" = failed ] || fail "load-error"
[ "$(face_status 'check=false faces=VigieBundled:error')" = failed ] || fail "check false"
[ "$(face_status '')" = unknown ] || fail "empty report"

printf '%s\n' \
  '1234 connect(3, {sa_family=AF_UNIX, sun_path="/run/dbus/system_bus_socket"}, 29) = 0' \
  '1235 connect(7, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("93.184.216.34")}, 16) = -1' \
  '1235 connect(8, {sa_family=AF_INET6, sin6_port=htons(443), sin6_addr=::1}, 28) = -1' \
  '1236 connect(9, {sa_family=AF_INET, sin_port=htons(0), sin_addr=inet_addr("127.0.0.1")}, 16) = 0' >"$rec"
[ "$(inet_connects "$rec")" -eq 3 ] || fail "inet_connects counts INET and INET6, not UNIX: $(inet_connects "$rec")"
printf '%s\n' '1 connect(3, {sa_family=AF_UNIX, sun_path="/x"}, 5) = 0' >"$rec"
[ "$(inet_connects "$rec")" -eq 0 ] || fail "only AF_UNIX"

err="$(./font.sh 2>&1)"; [ $? -eq 2 ] && grep -q '^font.sh: usage' <<<"$err" || fail "no argument: $err"
err="$(./font.sh /nonexistent /nonexistent 2>&1)"; [ $? -eq 2 ] || fail "missing binary: exit"
echo "font_test.sh: ok"
