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

# capture_png: stub capture.sh and identify on PATH.
mkdir "$T/bin"; export PATH="$T/bin:$PATH"
printf '#!/usr/bin/env bash\n[ -e "${!#}" ] || { echo "identify: no such file" >&2; exit 1; }\ncat "$IDENT_OUT"\n' >"$T/bin/identify"; chmod +x "$T/bin/identify"
printf '#!/usr/bin/env bash\n[ -z "$CAP_FAIL" ] || exit "$CAP_FAIL"\n[ -n "$CAP_NOWRITE" ] || : >"$2"\n' >"$T/bin/cap"; chmod +x "$T/bin/cap"
export CAP_FAIL="" CAP_NOWRITE="" ALL_CAPTURE="$T/bin/cap" IDENT_OUT="$T/ident"
echo 1280x800 >"$T/ident"; touch "$T/old.png"
( export CAP_FAIL=3; capture_png none "$T/old.png" ) 2>"$T/err"; [ $? = 2 ] || fail "capture failure must die"
grep -q 'capture.sh failed (exit 3)' "$T/err" || fail "capture failure message: $(cat "$T/err")"
[ ! -e "$T/old.png" ] || fail "old png must be deleted"
echo 40x30 >"$T/ident"
( capture_png none "$T/new.png" ) 2>"$T/err"; [ $? = 2 ] || fail "wrong size must die"
grep -q 'screenshot is 40x30' "$T/err" || fail "size message: $(cat "$T/err")"
echo 1280x800 >"$T/ident"
( capture_png none "$T/new.png" ) || fail "right size passes"
( export CAP_NOWRITE=1; capture_png none "$T/none.png" ) 2>"$T/err"; [ $? = 2 ] || fail "capture writing nothing must die"
grep -q 'screenshot is unreadable image: identify: no such file' "$T/err" || fail "unreadable message: $(cat "$T/err")"

for c in 124 130 139; do
  ( card_verdict $c ) 2>"$T/err"; [ $? = 2 ] || fail "card exit $c must die"
  grep -q "could not run (exit $c)" "$T/err" || fail "card message $c"
done
card_verdict 0 || fail "card 0"
card_verdict 1 2>/dev/null && fail "card 1 must flag failure"

check_median x 999 2>/dev/null || fail "median 999 passes"
check_median no-effect 1000 2>"$T/err" && fail "median 1000 must fail"
grep -q 'no-effect startup median 1000 ms' "$T/err" || fail "median message"

# Inner run with stubs: no row may be labelled `prototype` (AC5 of #876: it is `no-effect`), and a capture.sh error reaches stderr.
printf '#!/usr/bin/env bash\necho VIGIE_SPIKE_READY\nexec sleep 30\n' >"$T/proto"; chmod +x "$T/proto"
printf '#!/usr/bin/env bash\ncase "$1" in startup) echo startup_median_ms=5;; *) echo memory_rss_mb=10;; esac\n' >"$T/measure"; chmod +x "$T/measure"
printf x >"$T/font"
inner() { ALL_INNER=1 BASE_OUT='vigie-shell startup_median_ms=7' ALL_MEASURE="$T/measure" ./all.sh "$T/proto" "$T/proto" "$T/font" "$T/shots" >"$T/out" 2>"$T/err"; }
# One inner run: the first shot fails (capture stub exit 2, message on stderr), so it stops after one `sleep 1`.
# CAPTURE in the environment must not replace ALL_CAPTURE.
printf '#!/usr/bin/env bash\necho no window >&2; exit 2\n' >"$T/bin/cap2"; chmod +x "$T/bin/cap2"
CAPTURE=/bin/false ALL_CAPTURE="$T/bin/cap2" inner; [ $? = 2 ] || fail "inner run with failing capture must exit 2: $(cat "$T/err")"
grep -q 'no window' "$T/err" || fail "capture stderr hidden or ALL_CAPTURE ignored: $(cat "$T/err")"
grep -q '^no-effect startup_median_ms=5' "$T/out" || fail "no-effect row: $(cat "$T/out")"
! grep -q '^prototype' "$T/out" || fail "a prototype row came back"

# Outer run, Xvfb fails to start: exit 2 naming Xvfb and the exit code of xvfb-run, Part B does not run, nothing is left in TMPDIR.
# baseline.sh is stubbed: this test must not depend on the real one.
printf '#!/usr/bin/env bash\necho "vigie-shell startup_median_ms=7"\n' >"$T/baseline"; chmod +x "$T/baseline"
printf '#!/usr/bin/env bash\nexit 3\n' >"$T/bin/xvfb-run"
for t in dbus-run-session import openbox; do cp "$T/bin/xvfb-run" "$T/bin/$t"; done; chmod +x "$T/bin/"*
mkdir "$T/tmp1"
TMPDIR="$T/tmp1" ALL_BASELINE="$T/baseline" ./all.sh "$T/proto" "$T/proto" "$T/font" "$T/shots2" >"$T/out" 2>"$T/err"; [ $? = 2 ] || fail "xvfb failure must exit 2"
grep -q 'Xvfb never started (xvfb-run exit 3)' "$T/err" || fail "xvfb failure message: $(cat "$T/err")"
! grep -q 'card.sh' "$T/out" || fail "part B ran after an xvfb failure"
[ -z "$(ls -A "$T/tmp1")" ] || fail "outer run left files: $(ls -A "$T/tmp1")"

# Outer run where xvfb-run does run the command (the inner run fails on its first shot): the marker exists, still nothing is left.
printf '#!/usr/bin/env bash\nwhile [ "$1" != -s ]; do shift; done; shift 2; exec "$@"\n' >"$T/bin/xvfb-run"
printf '#!/usr/bin/env bash\nwhile [ "$1" != -- ]; do shift; done; shift; exec "$@"\n' >"$T/bin/dbus-run-session"
mkdir "$T/tmp2"
TMPDIR="$T/tmp2" ALL_BASELINE="$T/baseline" ALL_MEASURE="$T/measure" ALL_CAPTURE="$T/bin/cap2" ALL_SHOT_DELAY=0 \
  ./all.sh "$T/proto" "$T/proto" "$T/font" "$T/shots3" >"$T/out" 2>"$T/err"; [ $? = 2 ] || fail "failing inner run must exit 2: $(cat "$T/err")"
grep -q 'measurement run failed (exit 2)' "$T/err" || fail "inner failure message: $(cat "$T/err")"
[ -z "$(ls -A "$T/tmp2")" ] || fail "outer run left files: $(ls -A "$T/tmp2")"

# Full inner run, short delay: 6 shots, marker written, exit 0.
printf '#!/usr/bin/env bash\n: >"${!#}"\n' >"$T/bin/cap3"; chmod +x "$T/bin/cap3"
echo 1280x800 >"$T/ident"
ALL_MARK="$T/mark" ALL_CAPTURE="$T/bin/cap3" ALL_SHOT_DELAY=0 inner; [ $? = 0 ] || fail "full inner run must exit 0: $(cat "$T/err")"
[ -e "$T/mark" ] || fail "inner run must write the marker"
[ "$(grep -c '^screenshot ' "$T/out")" = 6 ] || fail "inner run must take 6 shots: $(cat "$T/out")"

code() { ./all.sh "$@" >"$T/out" 2>"$T/err"; echo $?; }
: >"$T/plain"; printf 'x' >"$T/font"
[ "$(code)" = 2 ] || fail "0 args"
[ "$(code a b c d e)" = 2 ] || fail "5 args"
[ "$(code "$T/plain" "$T/echo-args" "$T/font")" = 2 ] || fail "non-executable prototype"
[ "$(code "$T/echo-args" "$T/plain" "$T/font")" = 2 ] || fail "non-executable shell"
[ "$(code "$T/echo-args" "$T/echo-args" "$T/nofont")" = 2 ] || fail "missing font"
grep -q 'font file not found' "$T/err" || fail "no explanation: $(cat "$T/err")"
echo "all_test.sh: ok"
