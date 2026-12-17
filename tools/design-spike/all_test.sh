#!/usr/bin/env bash
# Tests of all.sh: argument handling, the formatters and the effects shim on fixed inputs (no X server needed).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n all.sh && bash -n all_test.sh || fail "bash -n"
# shellcheck source=all.sh
source ./all.sh

[ "$(value_of startup_median_ms $'startup_median_ms=293\nstartup_min_ms=281')" = 293 ] || fail "value_of"
[ -z "$(value_of nothing 'a=1')" ] || fail "value_of absent key"
[ "$(signed 300 288)" = +12 ] || fail "signed positive"
[ "$(signed 288 300)" = -12 ] || fail "signed negative"
[ "$(signed 5 5)" = +0 ] || fail "signed zero"
signed x 1 2>/dev/null; [ $? = 2 ] || fail "signed rejects non-numbers"

T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$@"\n' >"$T/echo-args"; chmod +x "$T/echo-args"
make_shim "$T/echo-args" font,motion /f.ttf "$T/shim"
[ "$("$T/shim" --page p --effects card,tint | paste -sd' ')" = "--page p --effects card,tint,font,motion --font-file /f.ttf" ] || fail "shim adds to effects"
[ "$("$T/shim" --effects '' | paste -sd' ')" = "--effects font,motion --font-file /f.ttf" ] || fail "shim with empty effects"

mkdir "$T/we ird\$d\"q"; cp "$T/echo-args" "$T/we ird\$d\"q/bin"
make_shim "$T/we ird\$d\"q/bin" font "/f \$x.ttf" "$T/shim2"
[ "$("$T/shim2" --effects a | paste -sd' ')" = "--effects a,font --font-file /f \$x.ttf" ] || fail "shim with special characters in paths"

cat >"$T/log" <<'LOG'
== [fixed pt=0] hostile page, chrome shown
FAIL page click count: 0
== [overlay pt=0] focus under openbox
FAIL round 1: page field should hold 'xyz'
== [overlay pt=1] hostile page, chrome shown
FAIL page click count: 1
== [overlay-box pt=0] window grows
FAIL page right of the chrome
== [fixed] hostile page under openbox
FAIL chrome still on top
LOG
[ "$(unexpected_fails "$T/log" | paste -sd'|')" = "FAIL page click count: 0|FAIL page click count: 1|FAIL chrome still on top" ] || fail "unexpected_fails: $(unexpected_fails "$T/log")"
printf 'FAIL before any header\n' >"$T/log2"
[ -n "$(unexpected_fails "$T/log2")" ] || fail "unexpected_fails: FAIL before a header"

code() { ./all.sh "$@" >"$T/out" 2>"$T/err"; echo $?; }
: >"$T/plain"; printf 'x' >"$T/font"
[ "$(code)" = 2 ] || fail "0 args"
[ "$(code a b c d e)" = 2 ] || fail "5 args"
[ "$(code "$T/plain" "$T/echo-args" "$T/font")" = 2 ] || fail "non-executable prototype"
[ "$(code "$T/echo-args" "$T/plain" "$T/font")" = 2 ] || fail "non-executable shell"
[ "$(code "$T/echo-args" "$T/echo-args" "$T/nofont")" = 2 ] || fail "missing font"
grep -q 'font file not found' "$T/err" || fail "no explanation: $(cat "$T/err")"
echo "all_test.sh: ok"
