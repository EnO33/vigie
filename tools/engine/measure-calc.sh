#!/usr/bin/env bash
# Calculs purs des scénarios `switch` et `memory` de measure-scenarios.sh (testés par measure-calc_test.sh).
# Se source : `source measure-calc.sh`.

# stats <valeur décimale…> : « median=… min=… max=… n=… » (médiane : moyenne des deux valeurs du milieu si N pair).
stats() {
  [ $# -gt 0 ] || return 1
  printf '%s\n' "$@" | sort -g | awk '
    { v[NR] = $1 }
    END { if (NR == 0) exit 1
          m = (v[int((NR + 1) / 2)] + v[int(NR / 2) + 1]) / 2
          printf "median=%.2f min=%.2f max=%.2f n=%d\n", m, v[1], v[NR], NR }'
}

# descendants <pid> : pid et tous ses descendants vivants, un par ligne.
descendants() {
  local pid="$1" child
  echo "$pid"
  for child in $(cat /proc/"$pid"/task/*/children 2>/dev/null); do descendants "$child"; done
}

# rss_tree_kb <pid> : somme des VmRSS (ko) du pid et de ses descendants. Une somme de RSS compte
# plusieurs fois les bibliothèques partagées : c'est une borne haute de la mémoire réellement occupée.
rss_tree_kb() {
  local p
  for p in $(descendants "$1"); do awk '/^VmRSS:/ { print $2 }' "/proc/$p/status" 2>/dev/null; done |
    awk '{ s += $1 } END { print s + 0 }'
}

# stable <a> <b> : vrai si les deux relevés (ko) diffèrent de moins de 1 %.
stable() { awk -v a="$1" -v b="$2" 'BEGIN { d = a > b ? a - b : b - a; exit !(a > 0 && d * 100 < a) }'; }

# rss_settled <pid> : relevés toutes les 2 s, au plus 30 s ; affiche « rss_kb=… stabilisee=oui|non ».
rss_settled() {
  local prev cur i
  prev=$(rss_tree_kb "$1")
  for i in $(seq 15); do
    sleep 2
    cur=$(rss_tree_kb "$1")
    if stable "$prev" "$cur"; then echo "rss_kb=$cur stabilisee=oui"; return 0; fi
    prev=$cur
  done
  echo "rss_kb=$cur stabilisee=non"
}

# network_verdict <sortie de measure.sh network> : « network_calls=N seuil_0_requete=tenu|non tenu|illisible ».
network_verdict() {
  local n
  n=$(sed -n 's/^network_calls=\([0-9][0-9]*\)$/\1/p' <<<"$1" | head -n1)
  if [ -z "$n" ]; then echo "network_calls=? seuil_0_requete=illisible"; return 1; fi
  echo "network_calls=$n seuil_0_requete=$([ "$n" -eq 0 ] && echo tenu || echo 'non tenu')"
  [ "$n" -eq 0 ]
}

# drive_verdict <fichier d'état> <sortie de measure.sh network> : comme network_verdict, mais « tenu » exige
# que le pilote ait tapé (fichier d'état présent) ; sinon « pilote en échec », code 1.
drive_verdict() {
  if [ ! -e "$1" ]; then echo "pilote en échec : aucune frappe, seuil_0_requete=illisible"; return 1; fi
  network_verdict "$2"
}
