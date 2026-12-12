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

# history_net_verdict <sortie de référence> <sortie avec panneau> : compare deux sorties de `measure.sh network`.
# « tenu » : pas plus d'appels AF_INET/AF_INET6 et aucune destination absente de la référence.
history_net_verdict() {
  local base with extra
  base=$(sed -n 's/^network_calls=\([0-9][0-9]*\)$/\1/p' <<<"$1" | head -n1)
  with=$(sed -n 's/^network_calls=\([0-9][0-9]*\)$/\1/p' <<<"$2" | head -n1)
  if [ -z "$base" ] || [ -z "$with" ]; then echo "appels_navigation=? appels_historique=? seuil=illisible"; return 1; fi
  extra=$(comm -13 <(grep '^network_dest=' <<<"$1" | sort -u) <(grep '^network_dest=' <<<"$2" | sort -u) | wc -l)
  echo "appels_navigation=$base appels_historique=$with destinations_en_plus=$extra seuil=$([ "$with" -le "$base" ] && [ "$extra" -eq 0 ] && echo tenu || echo 'non tenu')"
  [ "$with" -le "$base" ] && [ "$extra" -eq 0 ]
}

# mode_verdict <mode relevé> <mode attendu> : « mode=… attendu=… tenu|non tenu », code 1 si différent.
mode_verdict() {
  echo "mode=$1 attendu=$2 $([ "$1" = "$2" ] && echo tenu || echo 'non tenu')"
  [ "$1" = "$2" ]
}

# proc_alive <pid> : the process exists and is not a zombie (/proc/<pid> stays present for a zombie).
proc_alive() {
  local state
  state=$(awk '/^State:/ { print $2 }' "/proc/$1/status" 2>/dev/null) || return 1
  [ -n "$state" ] && [ "$state" != Z ] && [ "$state" != X ]
}

# utf16le_pcre <text> : PCRE matching <text> encoded as UTF-16LE (\xHH per byte); fails on an empty text.
utf16le_pcre() {
  local hex
  hex=$(printf '%s' "$1" | iconv -t UTF-16LE | od -An -v -tx1 | tr -d ' \n')
  [ -n "$hex" ] || return 1 # an empty pattern would match every file
  sed 's/../\\x&/g' <<<"$hex"
}

# text_grep <-l|-c> <dir> <text> : grep output for <text> in ASCII/UTF-8, then in UTF-16LE. Only grep's exit 1
# ("no match") is tolerated: exit 2 (unreadable path, no PCRE) fails, so an error is never read as "0 occurrences".
text_grep() {
  local mode="$1" pcre rc=0
  pcre=$(utf16le_pcre "$3") || return 1
  grep -raFh "$mode" -- "$3" "$2" || rc=$?
  [ "$rc" -le 1 ] || return "$rc"
  rc=0
  LC_ALL=C grep -raPh "$mode" -- "$pcre" "$2" || rc=$?
  [ "$rc" -le 1 ]
}

# count_text_files <dir> <text> : number of files under <dir> containing <text> in ASCII/UTF-8 or UTF-16LE.
count_text_files() {
  local out
  out=$(text_grep -l "$@") || return 1
  sort -u <<<"$out" | awk 'NF' | wc -l
}

# data_hits <dir> <text> : occurrences (matching lines) of <text> in every file under <dir> (database, journal, WAL),
# in ASCII/UTF-8 and in UTF-16LE.
data_hits() {
  local out
  out=$(text_grep -c "$@") || return 1
  awk '{ s += $1 } END { print s + 0 }' <<<"$out"
}

# elapsed_ms <t0_ns> <t1_ns> : whole milliseconds between two `date +%s%N` readings; fails if t1 < t0 or an argument is not a number.
elapsed_ms() {
  [[ ${1:-} =~ ^[0-9]+$ && ${2:-} =~ ^[0-9]+$ ]] && [ "$2" -ge "$1" ] || return 1
  echo $(( ($2 - $1) / 1000000 ))
}

# probe_has_row <ui_drive.py probe output> : true if the probe found an active row ("<y> <bottom>", not "None None").
probe_has_row() { [[ ${1:-} =~ ^[0-9]+\ [0-9]+$ ]]; }
