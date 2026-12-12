#!/usr/bin/env bash
# Test des calculs purs de measure-calc.sh (pas des mesures).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
bash -n measure-calc.sh || fail "bash -n"
source ./measure-calc.sh

[ "$(stats 3 1 2)" = "median=2.00 min=1.00 max=3.00 n=3" ] || fail "médiane impaire"
[ "$(stats 4.5 1 2 10)" = "median=3.25 min=1.00 max=10.00 n=4" ] || fail "médiane paire"
[ "$(stats 7)" = "median=7.00 min=7.00 max=7.00 n=1" ] || fail "un seul"
stats >/dev/null && fail "aucune valeur doit échouer"

probe_has_row "412 430" || fail "probe_has_row: a row"
probe_has_row "None None" && fail "probe_has_row: None is no row"
probe_has_row "" && fail "probe_has_row: empty is no row"

stable 1000 1009 || fail "0,9 % est stable"
stable 1000 991 || fail "-0,9 % est stable"
stable 1000 1010 && fail "1 % n'est pas stable"
stable 0 0 && fail "RSS nulle n'est pas stable"

# network_verdict sur des sorties réelles de measure.sh network (fixtures).
ok=$'network_calls=0\nenv_uname=Linux 6.6 x86_64\nenv_nproc=16'
bad=$'network_calls=3\nnetwork_dest=93.184.216.34:443\nenv_nproc=16'
[ "$(network_verdict "$ok")" = "network_calls=0 seuil_0_requete=tenu" ] || fail "verdict tenu"
network_verdict "$ok" >/dev/null || fail "code 0 si tenu"
[ "$(network_verdict "$bad")" = "network_calls=3 seuil_0_requete=non tenu" ] || fail "verdict non tenu"
network_verdict "$bad" >/dev/null && fail "code 1 si non tenu"
[ "$(network_verdict "rien")" = "network_calls=? seuil_0_requete=illisible" ] || fail "verdict illisible"
network_verdict "rien" >/dev/null && fail "code 1 si illisible"

# drive_verdict : un zéro sans frappe n'est pas « tenu ».
state=$(mktemp -u)
drive_verdict "$state" "$ok" >/dev/null && fail "pilote en échec : pas de verdict"
[ "$(drive_verdict "$state" "$ok")" = "pilote en échec : aucune frappe, seuil_0_requete=illisible" ] || fail "message pilote en échec"
touch "$state"
[ "$(drive_verdict "$state" "$ok")" = "network_calls=0 seuil_0_requete=tenu" ] || fail "pilote ok : tenu"
drive_verdict "$state" "$bad" >/dev/null && fail "pilote ok mais appels : non tenu"
rm -f "$state"

# history_net_verdict : aucun appel ni destination en plus.
base=$'network_calls=4\nnetwork_dest=127.0.0.1:8080'
[ "$(history_net_verdict "$base" "$base")" = "appels_navigation=4 appels_historique=4 destinations_en_plus=0 seuil=tenu" ] || fail "net : égalité"
history_net_verdict "$base" $'network_calls=3\nnetwork_dest=127.0.0.1:8080' >/dev/null || fail "net : moins d'appels"
history_net_verdict "$base" $'network_calls=5\nnetwork_dest=127.0.0.1:8080' >/dev/null && fail "net : appel en plus"
extra=$(history_net_verdict "$base" $'network_calls=4\nnetwork_dest=127.0.0.1:8080\nnetwork_dest=1.2.3.4:443')
[ "$extra" = "appels_navigation=4 appels_historique=4 destinations_en_plus=1 seuil=non tenu" ] || fail "net : destination en plus ($extra)"
[ "$(history_net_verdict rien "$base")" = "appels_navigation=? appels_historique=? seuil=illisible" ] || fail "net : illisible"
history_net_verdict rien "$base" >/dev/null && fail "net : code 1 si illisible"

# mode_verdict
[ "$(mode_verdict 600 600)" = "mode=600 attendu=600 tenu" ] || fail "mode ok"
[ "$(mode_verdict 644 600)" = "mode=644 attendu=600 non tenu" ] || fail "mode ko"
mode_verdict 644 600 >/dev/null && fail "mode : code 1"

# poll <command…> : retry for at most 10 s until the command succeeds (no fixed sleep for fixtures).
poll() { local i; for i in $(seq 100); do "$@" && return 0; sleep 0.1; done; return 1; }
fixtures=()
# Kill every fixture process, even when a check fails first.
trap 'kill "${fixtures[@]}" 2>/dev/null' EXIT
sleep 30 & child=$!; fixtures+=("$child")
bash -c 'sleep 30 & wait' & parent=$!; fixtures+=("$parent")
# Register on every poll attempt, so a failing poll still leaves the inner sleep killed.
two_descendants() { fixtures+=($(descendants "$parent")); [ "$(descendants "$parent" | wc -l)" -eq 2 ]; }
poll two_descendants || fail "descendants fixture not ready"
solo=$(rss_tree_kb "$child")
tree=$(rss_tree_kb "$parent")
[ "$solo" -gt 0 ] || fail "RSS d'un processus"
[ "$tree" -gt "$solo" ] || fail "la somme doit inclure le descendant ($tree <= $solo)"
[ "$(rss_tree_kb 999999999)" -eq 0 ] || fail "pid absent"

# proc_alive is false for a zombie (its /proc/<pid> directory still exists) and for an absent pid.
zfile=$(mktemp)
sleep 30 & live=$!; fixtures+=("$live")
proc_alive "$live" || fail "proc_alive : live process"
bash -c 'sleep 0.1 & echo $! ; exec sleep 5' >"$zfile" & zparent=$!; fixtures+=("$zparent")
zombie_state() { [ -s "$zfile" ] && [ "$(awk '/^State:/ { print $2 }' /proc/"$(cat "$zfile")"/status 2>/dev/null)" = Z ]; }
poll zombie_state || fail "fixture : no zombie"
zombie=$(cat "$zfile"); rm -f "$zfile"
proc_alive "$zombie" && fail "proc_alive : zombie counted alive"
proc_alive 999999999 && fail "proc_alive : absent pid"

# count_text_files: ASCII and UTF-16LE occurrences, one count per file.
d=$(mktemp -d)
printf 'xx LS-1 yy' >"$d/ascii"; printf 'LS-1' | iconv -t UTF-16LE >"$d/utf16"; printf 'nothing' >"$d/none"
[ "$(count_text_files "$d" LS-1)" -eq 2 ] || fail "count_text_files : $(count_text_files "$d" LS-1)"
[ "$(count_text_files "$d" ABSENT)" -eq 0 ] || fail "count_text_files : absent"
rm -rf "$d"

# data_hits: a witness present only in UTF-16LE is counted; ASCII still counts; absent is 0.
d=$(mktemp -d)
printf 'W-9' | iconv -t UTF-16LE >"$d/utf16"
[ "$(data_hits "$d" W-9)" -ne 0 ] || fail "data_hits : UTF-16LE witness not counted"
printf 'xx W-9 yy\n' >"$d/ascii"
[ "$(data_hits "$d" W-9)" -eq 2 ] || fail "data_hits : $(data_hits "$d" W-9)"
[ "$(data_hits "$d" ABSENT)" -eq 0 ] || fail "data_hits : absent"
rm -rf "$d"

# #607: only grep's exit 1 (no match) is tolerated; exit 2 (unreadable path, no PCRE) must fail, never print 0.
n=$(count_text_files /nonexistent-vigie-dir ABC 2>/dev/null) && fail "count_text_files : grep error read as a count ($n)"
n=$(data_hits /nonexistent-vigie-dir ABC 2>/dev/null) && fail "data_hits : grep error read as a count ($n)"

# #115: Vigie thresholds. startup: median < 1000 ms; search positive control: calls >= 1 and first byte 0x16.
startup_verdict $'startup_median_ms=999\nstartup_min_ms=900' >/dev/null || fail "999 ms passes"
v=$(startup_verdict $'startup_median_ms=1000\nstartup_min_ms=900') && fail "1000 ms must fail"
grep -q 'threshold 1000 ms' <<<"$v" || fail "startup message must name the threshold: $v"
startup_verdict "nothing" >/dev/null && fail "unreadable startup output must fail"
t=$(mktemp -d)
printf '\x16' >"$t/b"; printf '\x17' >"$t/c"; : >"$t/e"
tls_verdict "$t/b" >/dev/null || fail "0x16 passes"
tls_verdict "$t/c" >/dev/null && fail "0x17 must fail"
tls_verdict "$t/e" >/dev/null && fail "empty must fail"
tls_verdict "$t/none" >/dev/null && fail "missing file must fail"
search_control_verdict $'network_calls=2' "$t/b" >/dev/null || fail "calls>=1 and 0x16 passes"
search_control_verdict $'network_calls=0' "$t/b" >/dev/null && fail "0 calls must fail"
search_control_verdict $'network_calls=2' "$t/c" >/dev/null && fail "wrong byte must fail"
rm -rf "$t"
echo OK
