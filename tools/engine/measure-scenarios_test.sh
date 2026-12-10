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
# Reliability (#598): the scenarios themselves need Xvfb, WebKit and a release build, so these are static checks.
sh=measure-scenarios.sh
grep -q 'kill "\$shell"' <(sed -n '/^cleanup()/,/^}/p' $sh) || fail "cleanup does not stop the shell"
grep -q 'kill "\$SHELL_PID"' <(sed -n '/^cleanup()/,/^}/p' $sh) || fail "cleanup does not stop SHELL_PID"
grep -q 'strace --kill-on-exit' $sh || fail "iframes: strace without --kill-on-exit"
grep -q 'sed -i' $sh && fail "iframes: page rewritten with sed -i"
grep -q 'proc_alive "\$web"' $sh || fail "crash: zombie counted alive"
grep -q 'web_process_role=' $sh || fail "crash: killed process not named"
sed -n '/^  crash)/,/^  disk)/p' $sh | grep -q '^    provenance ' || fail "crash: no provenance"
grep -q 'count_text_files' $sh || fail "disk: ASCII-only search"
sed -n '/^start_ui()/,/^}/p' $sh | grep -q 'provenance Cargo.lock "\$BIN"' || fail "switch/memory: provenance must name the shell launch"
echo OK
