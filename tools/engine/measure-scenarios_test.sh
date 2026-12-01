#!/usr/bin/env bash
# Test statique de measure-scenarios.sh : syntaxe, et chaque scénario de l'usage a sa branche (pas de mesure).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-scenarios.sh || fail "bash -n"
for s in startup-history history-net history-clear history-perms history-robust history-search history-record; do
  grep -q "^#   measure-scenarios.sh $s " measure-scenarios.sh || fail "$s absent de l'en-tête"
  grep -q "^  $s)" measure-scenarios.sh || fail "$s : pas de branche"
  grep -q "|$s|" measure-scenarios.sh || fail "$s absent du message d'usage"
done
echo OK
