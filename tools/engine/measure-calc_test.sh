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
echo OK
