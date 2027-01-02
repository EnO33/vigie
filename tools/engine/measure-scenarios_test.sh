#!/usr/bin/env bash
# Test statique de measure-scenarios.sh : syntaxe, et chaque scénario de l'usage a sa branche (pas de mesure).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-scenarios.sh || fail "bash -n"
for s in startup-history history-net history-clear history-perms history-robust history-search history-record reload-time compact-net; do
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
grep -q 'exec xvfb-run -a dbus-run-session --config-file="\$NOSVC_CONF" -- ' $sh || fail "scenarios must run under their own D-Bus session"
# Profile isolation (#602): exported once, right after the temp dir, never the real ~/.local/share or ~/.config.
grep -q '^export XDG_DATA_HOME="\$TMP/data" XDG_CONFIG_HOME="\$TMP/config" XDG_CACHE_HOME="\$TMP/cache" XDG_STATE_HOME="\$TMP/state"$' $sh || fail "profile not isolated"
sed -n '/^TMP=\$(mktemp -d)/,/^export XDG/p' $sh | grep -q 'mkdir .*\$TMP/data.*\$TMP/config.*\$TMP/cache.*\$TMP/state' || fail "isolated profile dirs not created"
sed -n '/^start_ui()/,/^}/p;/^  crash)/,/^  disk)/p;/^  real)/,/^  crash)/p' $sh | grep -q 'provenance .*XDG_' && fail "XDG literals in provenance calls: provenance() prints them"
grep -q '^  echo "env_xdg_data_home=' measure-shell.sh && grep -q '^  echo "env_xdg_config_home=' measure-shell.sh || fail "provenance() must print the XDG overrides"
grep -q 'ORIG_XDG_CONFIG_HOME' $sh && grep -q 'ORIG_XDG_CONFIG_HOME' measure-shell.sh || fail "git lookups must use the caller's XDG_CONFIG_HOME"
# A grep failure inside echo "$(...)" is masked (echo succeeds): the helpers must be plain assignments.
grep -nE 'echo .*\$\((data_hits|count_text_files)' $sh && fail "data_hits/count_text_files inside echo masks grep errors"
grep -q 'somme, ASCII et UTF-16LE\|XDG_CONFIG_HOME absolu et vide' $sh && fail "French in new lines"
grep -q 'SERVER' $sh && fail "SERVER is unused"
grep -q 'inconnu)\|echo inconnu' $sh && fail "new output value must be English"
sed -n '/^  crash)/,/^  disk)/p' $sh | grep -q 'web_process_count=' || fail "crash: process count not reported"
# Shared waits (#83): no private copy of wait_ready/has_title; the 3-argument wait_ready of shell_scenario.sh is the one in force.
grep -qE '^(wait_ready|has_title)\(\)' $sh && fail "private wait_ready/has_title definition"
grep -q '^source tools/engine/shell_scenario.sh' $sh || fail "shell_scenario.sh not sourced at the top"
grep -qE 'wait_ready "\$TMP' $sh && fail "wait_ready called with the old one-file signature"
out=$(bash -c 'source ./shell_scenario.sh; (exit 3) & p=$!; : >"$0"; wait_ready "$p" "$0" demo' "$(mktemp)" 2>&1) && fail "wait_ready on an early exit must fail"
echo "$out" | grep -q 'demo: exited before ready marker (code 3)' || fail "early-exit message: $out"
# cleanup: functional. It must wait for a short TERM-ignoring job, kill -9 a job that ignores TERM for good (and its
# child), return within its bound, keep the exit status and remove $TMP.
t=$(mktemp -d)
start=$SECONDS
(
  set -euo pipefail
  source measure-calc.sh
  TMP="$t/tmp"; mkdir "$TMP"
  eval "$(sed -n '/^cleanup()/,/^}/p' $sh)"
  trap cleanup EXIT
  bash -c 'trap "" TERM; touch "$1/ready1"; sleep 0.5; touch "$1/done"' _ "$t" &
  bash -c 'trap "" TERM; sleep 300 & echo $! >"$1/child"; echo $$ >"$1/pid"; touch "$1/ready2"; while :; do sleep 1; done' _ "$t" &
  for _ in $(seq 100); do [ -e "$t/ready1" ] && [ -e "$t/ready2" ] && break; sleep 0.1; done
  [ -e "$t/ready2" ] || exit 9
  exit 3
)
code=$?
[ "$code" -eq 3 ] || fail "cleanup changed the exit status ($code)"
[ $((SECONDS - start)) -lt 15 ] || fail "cleanup exceeded its bound"
[ ! -e "$t/tmp" ] || fail "cleanup left \$TMP behind"
[ -e "$t/done" ] || fail "cleanup did not wait for the short job"
source measure-calc.sh
for f in pid child; do
  proc_alive "$(cat "$t/$f")" && fail "cleanup left the $f of the TERM-ignoring job alive"
done
rm -rf "$t"
grep -q 'proc_alive "\$web"' $sh || fail "crash: zombie counted alive"
grep -q 'web_process_role=' $sh || fail "crash: killed process not named"
sed -n '/^  crash)/,/^  disk)/p' $sh | grep -q '^    provenance ' || fail "crash: no provenance"
grep -q 'count_text_files' $sh || fail "disk: ASCII-only search"
sed -n '/^start_ui()/,/^}/p' $sh | grep -q 'provenance Cargo.lock .*"\$BIN"' || fail "switch/memory: provenance must name the shell launch"
# Crash roles (#667): the killed process is chosen and named before the kill (start order), never from the title afterwards.
crash=$(sed -n '/^  crash)/,/^  disk)/p' $sh)
grep -q 'role=unknown' <<<"$crash" && fail "crash: role derived from the title after the kill"
grep -q 'page) web=$(head' <<<"$crash" || fail "crash: no page role"
grep -q 'interface) web=$(tail' <<<"$crash" || fail "crash: no interface role"
grep -q 'title_after=' <<<"$crash" || fail "crash: title after the kill not recorded"
grep -q 'find_window_title.py' <<<"$crash" || fail "crash: title must be read from the window tree"
grep -q 'expected=("Vigie crash" "Vigie crash +" "127.0.0.1" "Vigie")' <<<"$crash" || fail "crash: readable title must be one of the expected titles"
grep -q 'find_window_title.py "$t" && .* || true' <<<"$crash" || fail "crash: a failed probe must not stop the scenario"
[ "$(sed -n '/^  crash)/,/provenance/p' $sh | grep -c 'usage: crash')" = 1 ] || fail "crash: argument not validated before the shell starts"
# #115: thresholds exit non-zero; positive control for search-unconfigured.
sed -n '/^  startup)/,/^  nonet)/p' $sh | grep -q 'startup_verdict' || fail "startup: no threshold check"
sed -n '/^  nonet)/,/^  typing)/p' $sh | grep -q 'network_verdict' || fail "nonet: no threshold check"
grep -q '^  search-configured)' $sh && grep -q '|search-configured|' $sh && grep -q '^#   measure-scenarios.sh search-configured ' $sh || fail "search-configured: branch, usage or header missing"
sed -n '/^  search-configured)/,/^  real)/p' $sh | grep -q 'search_control_verdict' || fail "search-configured: no verdict"
echo OK
