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

sleep 30 & child=$!
bash -c 'sleep 30 & wait' & parent=$!
trap 'kill $child $parent 2>/dev/null' EXIT
sleep 0.3
d=$(descendants "$parent")
[ "$(wc -l <<<"$d")" -eq 2 ] || fail "descendants : $d"
solo=$(rss_tree_kb "$child")
tree=$(rss_tree_kb "$parent")
[ "$solo" -gt 0 ] || fail "RSS d'un processus"
[ "$tree" -gt "$solo" ] || fail "la somme doit inclure le descendant ($tree <= $solo)"
[ "$(rss_tree_kb 999999999)" -eq 0 ] || fail "pid absent"

# proc_alive is false for a zombie (its /proc/<pid> directory still exists) and for an absent pid.
zfile=$(mktemp)
sleep 30 & live=$!
proc_alive "$live" || fail "proc_alive : live process"
bash -c 'sleep 0.1 & echo $! ; exec sleep 5' >"$zfile" & zparent=$!
sleep 0.6
zombie=$(cat "$zfile"); rm -f "$zfile"
[ "$(awk '/^State:/ { print $2 }' /proc/"$zombie"/status)" = Z ] || fail "fixture : no zombie"
proc_alive "$zombie" && fail "proc_alive : zombie counted alive"
proc_alive 999999999 && fail "proc_alive : absent pid"
kill "$live" "$zparent" 2>/dev/null

# count_text_files: ASCII and UTF-16LE occurrences, one count per file.
d=$(mktemp -d)
printf 'xx LS-1 yy' >"$d/ascii"; printf 'LS-1' | iconv -t UTF-16LE >"$d/utf16"; printf 'nothing' >"$d/none"
[ "$(count_text_files "$d" LS-1)" -eq 2 ] || fail "count_text_files : $(count_text_files "$d" LS-1)"
[ "$(count_text_files "$d" ABSENT)" -eq 0 ] || fail "count_text_files : absent"
rm -rf "$d"
echo OK
