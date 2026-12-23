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

# percentile <p> <values…> : nearest rank (the smallest value with at least p % of the values at or below it); nothing for no value.
percentile() { local p=$1; shift; [ $# -gt 0 ] || return 0; printf '%s\n' "$@" | sort -g | awk -v p="$p" '{ v[NR] = $1 } END { r = int(p * NR / 100); if (r < p * NR / 100) r++; if (r < 1) r = 1; print v[r] }'; }

# descendants <pid> : pid et tous ses descendants vivants, un par ligne.
descendants() {
  local pid="$1" child
  echo "$pid"
  for child in $(cat "${PROC_ROOT:-/proc}"/"$pid"/task/*/children 2>/dev/null); do descendants "$child"; done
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

# startup_verdict <output of measure.sh startup> : prints the median against the Vigie threshold (VISION principle 5,
# 1000 ms); exit 1 at or over it, or when the median is unreadable.
startup_verdict() {
  local m
  m=$(sed -n 's/^startup_median_ms=\([0-9][0-9]*\)$/\1/p' <<<"$1" | head -n1)
  if [ -z "$m" ]; then echo "startup_median_ms=? threshold 1000 ms: unreadable"; return 1; fi
  if [ "$m" -lt 1000 ]; then echo "startup_median_ms=$m threshold 1000 ms: met"; return 0; fi
  echo "startup_median_ms=$m threshold 1000 ms: exceeded"; return 1
}

# tls_verdict <file> : the loopback listener's first received byte (raw file) is 0x16, a TLS handshake record.
tls_verdict() {
  local b
  b=$(head -c1 "$1" 2>/dev/null | od -An -tx1 | tr -d ' \n')
  echo "listener_first_byte=${b:-none}"
  [ "$b" = 16 ]
}

# search_control_verdict <output of measure.sh network> <first-byte file> : positive control of search-unconfigured.
# The probe must see >= 1 call AND the listener a ClientHello, else its zero proves nothing.
search_control_verdict() {
  local n rc=0
  n=$(sed -n 's/^network_calls=\([0-9][0-9]*\)$/\1/p' <<<"$1" | head -n1)
  echo "network_calls=${n:-?}"
  tls_verdict "$2" || rc=1
  [ -n "$n" ] && [ "$n" -ge 1 ] || rc=1
  echo "search_control=$([ "$rc" = 0 ] && echo seen || echo blind)"
  return "$rc"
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

# probe_has_row <ui_drive.py probe output> : true if the probe found an active row ("<y> <bottom>", not "None None").
probe_has_row() { [[ ${1:-} =~ ^[0-9]+\ [0-9]+$ ]]; }
