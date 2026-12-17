#!/usr/bin/env bash
# Tests of publish.sh against a local bare repository (never origin).
set -uo pipefail
cd "$(dirname "$0")"
P="$PWD/publish.sh"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n publish.sh && bash -n publish_test.sh || fail "bash -n"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
export GIT_CONFIG_GLOBAL="$T/gitconfig"; git config --global user.name tester; git config --global user.email t@example.invalid
git config --global init.defaultBranch main

git init -q --bare "$T/remote.git"
git init -q "$T/work"; cd "$T/work"
echo hi >f && git add f && git commit -q -m init && git remote add origin "$T/remote.git" && git push -q origin main
before="$(git status --porcelain; git rev-parse HEAD; git branch --list)"
export XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" # the guard needs temp profiles; do not depend on the runner's env
export VIGIE_SCREENSHOTS_RAW_BASE=https://raw.example.invalid/screenshots

convert -size 20x10 xc:red "$T/a.png"; convert -size 20x10 xc:blue "$T/b.png"; convert -size 30x30 xc:green "$T/c.png"
out="$("$P" 9999 "$T/a.png" "$T/b.png")" || fail "first publish"
[ "$out" = $'![a](https://raw.example.invalid/screenshots/pr-9999/a.png)\n![b](https://raw.example.invalid/screenshots/pr-9999/b.png)' ] || fail "markdown lines: $out"
files="$(git --git-dir="$T/remote.git" ls-tree -r --name-only screenshots)"
[ "$files" = $'pr-9999/a.png\npr-9999/b.png' ] || fail "tree: $files"
git --git-dir="$T/remote.git" merge-base screenshots main 2>/dev/null && fail "screenshots shares history with main"

"$P" 10000 "$T/c.png" >/dev/null || fail "second publish"
[ "$(git --git-dir="$T/remote.git" ls-tree -r --name-only screenshots | wc -l)" -eq 3 ] || fail "second publish did not append"
[ "$(git --git-dir="$T/remote.git" rev-list --count screenshots)" -eq 2 ] || fail "history not appended"
"$P" 10000 "$T/c.png" >/dev/null || fail "idempotent republish"
[ "$(git --git-dir="$T/remote.git" rev-list --count screenshots)" -eq 2 ] || fail "empty commit on republish"

tip="$(git --git-dir="$T/remote.git" rev-parse screenshots)"
head -c 3000000 /dev/zero | { cat "$T/a.png"; cat; } >"$T/big.png"
"$P" 1 "$T/big.png" 2>/dev/null; [ $? -eq 1 ] || fail "oversize accepted"
echo notpng >"$T/x.png"
"$P" 1 "$T/x.png" 2>/dev/null; [ $? -eq 1 ] || fail "non-PNG accepted"
"$P" 1 "$T/a.png" "$T/x.png" 2>/dev/null; [ $? -eq 1 ] || fail "mixed batch accepted"
XDG_DATA_HOME="$HOME/.local/share" "$P" 1 "$T/a.png" 2>/dev/null; [ $? -eq 1 ] || fail "real data dir accepted"
XDG_CONFIG_HOME="$HOME/.config" "$P" 1 "$T/a.png" 2>/dev/null; [ $? -eq 1 ] || fail "real config dir accepted"
(unset XDG_DATA_HOME; "$P" 1 "$T/a.png" 2>/dev/null); [ $? -eq 1 ] || fail "unset data dir accepted"
(unset XDG_CONFIG_HOME; "$P" 1 "$T/a.png" 2>/dev/null); [ $? -eq 1 ] || fail "unset config dir accepted"
XDG_DATA_HOME=relative/dir "$P" 1 "$T/a.png" 2>/dev/null; [ $? -eq 1 ] || fail "relative data dir accepted"
XDG_CONFIG_HOME=relative/dir "$P" 1 "$T/a.png" 2>/dev/null; [ $? -eq 1 ] || fail "relative config dir accepted"
cp "$T/a.png" "$T/my shot.png"; "$P" 1 "$T/my shot.png" 2>/dev/null; [ $? -eq 1 ] || fail "unsafe name accepted"
mkdir "$T/sub"; cp "$T/b.png" "$T/sub/a.png"; "$P" 1 "$T/a.png" "$T/sub/a.png" 2>/dev/null; [ $? -eq 1 ] || fail "duplicate name accepted"
"$P" 11 "$T/a.png" >/dev/null || fail "temp profile refused"
"$P" 2>/dev/null; [ $? -eq 2 ] || fail "no args"
"$P" abc "$T/a.png" 2>/dev/null; [ $? -eq 2 ] || fail "bad pr number"
[ "$(git --git-dir="$T/remote.git" ls-tree -r --name-only screenshots | grep -c 'pr-1/')" -eq 0 ] || fail "refused file pushed"
[ "$(git --git-dir="$T/remote.git" rev-parse screenshots~1)" = "$tip" ] || fail "unexpected history after refusals"

[ "$before" = "$(git status --porcelain; git rev-parse HEAD; git branch --list)" ] || fail "caller's checkout changed"
echo "publish_test: ok"
