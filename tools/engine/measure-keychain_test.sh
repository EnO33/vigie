#!/usr/bin/env bash
# Static test of measure-keychain.sh: syntax, and every scenario of the usage has a header line and a branch (no measurement).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-keychain.sh || fail "bash -n"
python3 -I -m py_compile ui_drive.py || fail "ui_drive.py does not compile"
rm -rf __pycache__
for s in env witness network startup nopanic; do
  grep -q "^#   measure-keychain.sh $s " measure-keychain.sh || fail "$s missing from the header"
  grep -q "^  $s)" measure-keychain.sh || fail "$s: no branch"
  grep -q "|$s\"" measure-keychain.sh || grep -q "$s|" measure-keychain.sh || fail "$s missing from the usage message"
done
for c in keys-open keys-set keys-remove keys-cycle shot click; do
  grep -q "cmd == \"$c\"" ui_drive.py || fail "ui_drive.py: no command $c"
done
echo OK
