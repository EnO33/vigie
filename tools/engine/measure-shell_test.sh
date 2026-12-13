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

# keyring helpers, with a pgrep stub on PATH: PGREP_OUT is what it prints, PGREP_RC its status.
stubs="$(mktemp -d)"; trap 'rm -f "$lock"; rm -rf "$stubs"' EXIT
printf '#!/bin/sh\n[ -z "$PGREP_OUT" ] || echo "$PGREP_OUT"\nexit "${PGREP_RC:-0}"\n' >"$stubs/pgrep"; chmod +x "$stubs/pgrep"
PATH="$stubs:$PATH"
(
  set -e; shopt -s inherit_errexit  # pgrep exits 1 with no output: the snapshot must still succeed (regression of #700)
  export PGREP_RC=1 PGREP_OUT=
  snap=$(keyring_snapshot)
  [ "$snap" = "  " ] || exit 1
)  # a "|| fail" here would disable set -e inside the subshell
[ $? -eq 0 ] || fail "keyring_snapshot under set -e with no process"
[ "$(PGREP_OUT=$'11\n22' keyring_snapshot)" = " 11 22  " ] || fail "keyring_snapshot pids"

killed=
kill() { case "$1" in -0) return 1 ;; *) killed="$killed $1" ;; esac; }
PGREP_OUT=$'11\n22\n33' keyring_kill_since " 11 " || fail "kill_since status"
[ "$killed" = " 22 33" ] || fail "only pids absent from the snapshot are killed: [$killed]"
killed=
PGREP_OUT=$'11' keyring_kill_since "" 2>/dev/null; [ $? -eq 2 ] || fail "empty snapshot must be refused"
[ -z "$killed" ] || fail "empty snapshot killed: [$killed]"
unset -f kill
echo OK
