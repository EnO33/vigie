#!/usr/bin/env bash
# Test de la logique pure de measure-shell.sh (pas des mesures).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-shell.sh || fail "bash -n"
source ./measure-shell.sh

lock="$(mktemp)"; trap 'rm -f "$lock"' EXIT
printf '[[package]]\nname = "tao"\nversion = "0.37.3"\n\n[[package]]\nname = "wry"\nversion = "0.57.3"\n' >"$lock"
[ "$(lock_version wry "$lock")" = 0.57.3 ] || fail "wry"
[ "$(lock_version tao "$lock")" = 0.37.3 ] || fail "tao"
[ -z "$(lock_version absent "$lock")" ] || fail "crate absent"

out="$(provenance "$lock" measure.sh startup --runs 3 -- x)"
for k in env_machine env_os env_webkit2gtk env_wry=0.57.3 env_tao=0.37.3 env_commit env_command='measure.sh startup --runs 3 -- x'; do
  grep -q "^$k" <<<"$out" || fail "clé absente : $k"
done
echo OK
