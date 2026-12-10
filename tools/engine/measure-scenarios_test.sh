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
sed -n '/^cleanup()/,/^}/p' $sh | grep -q 'jobs -p' || fail "cleanup does not stop every background job"
grep -q 'strace --kill-on-exit' $sh && fail "strace without -I1 ignores SIGTERM"
grep -q 'strace -I1 --kill-on-exit' $sh || fail "iframes: strace must be run with -I1 --kill-on-exit"
sed -n '/^  iframes)/,/^  \*)/p' $sh | grep -q 'sed -i' && fail "iframes: page rewritten with sed -i"
grep -q '\[ -d "/proc/\$' $sh && fail "zombie counted alive: use proc_alive"
# Profile isolation (#602): exported once, right after the temp dir, never the real ~/.local/share or ~/.config.
grep -q '^export XDG_DATA_HOME="\$TMP/data" XDG_CONFIG_HOME="\$TMP/config"$' $sh || fail "profile not isolated"
sed -n '/^TMP=\$(mktemp -d)/,/^export XDG/p' $sh | grep -q 'mkdir .*\$TMP/data.*\$TMP/config' || fail "isolated profile dirs not created"
sed -n '/^start_ui()/,/^}/p;/^  crash)/,/^  disk)/p;/^  real)/,/^  crash)/p' $sh | grep -c 'provenance .*XDG_DATA_HOME=' | grep -qx 3 || fail "provenance must show the profile override"
grep -q 'SERVER' $sh && fail "SERVER is unused"
grep -q 'inconnu)\|echo inconnu' $sh && fail "new output value must be English"
sed -n '/^  crash)/,/^  disk)/p' $sh | grep -q 'web_process_count=' || fail "crash: process count not reported"
# cleanup: functional. It must wait for a TERM-ignoring job, keep the exit status and remove $TMP.
t=$(mktemp -d)
(
  set -euo pipefail
  TMP="$t/tmp"; mkdir "$TMP"
  eval "$(sed -n '/^cleanup()/,/^}/p' $sh)"
  trap cleanup EXIT
  bash -c 'trap "" TERM; sleep 0.5; touch "$1/done"' _ "$t" &
  sleep 0.1
  exit 3
)
code=$?
[ "$code" -eq 3 ] || fail "cleanup changed the exit status ($code)"
[ ! -e "$t/tmp" ] || fail "cleanup left \$TMP behind"
[ -e "$t/done" ] || fail "cleanup did not wait for the job"
rm -rf "$t"
grep -q 'proc_alive "\$web"' $sh || fail "crash: zombie counted alive"
grep -q 'web_process_role=' $sh || fail "crash: killed process not named"
sed -n '/^  crash)/,/^  disk)/p' $sh | grep -q '^    provenance ' || fail "crash: no provenance"
grep -q 'count_text_files' $sh || fail "disk: ASCII-only search"
sed -n '/^start_ui()/,/^}/p' $sh | grep -q 'provenance Cargo.lock .*"\$BIN"' || fail "switch/memory: provenance must name the shell launch"
echo OK
