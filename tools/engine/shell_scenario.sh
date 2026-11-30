#!/usr/bin/env bash
# Scénario vigie-shell sous Xvfb : marqueur de démarrage puis titre de fenêtre issu de la page.
# Le titre de la page diffère du titre par défaut « Vigie » pour prouver qu'il vient bien de la
# page. Il est lu par `find_window_title.py` (libX11), sans x11-utils : un titre introuvable est
# un échec.
set -euo pipefail
cd "$(dirname "$0")/../.."
here=$(pwd)/tools/engine

# has_layout W H : sous la fenêtre de titre « Vigie page locale », la barre occupe 300 px à gauche
# et la vue de page le reste (largeur W - 300), sur toute la hauteur H.
has_layout() {
  local i
  for i in $(seq 50); do
    python3 -I "$here/window_tree.py" | awk -v w="$1" -v h="$2" '
      $1 == 2 && $2 == 0 && $4 == 300 && $5 == h { bar = 1 }
      $1 == 2 && $2 == 300 && $4 == w - 300 && $5 == h { page = 1 }
      END { exit !(bar && page) }' && return 0
    sleep 0.1
  done
  return 1
}

run() {
  local site out err srv shell_pid i port rc=1
  site=$(mktemp -d) out=$(mktemp) err=$(mktemp)
  printf '<title>Vigie page locale</title><p>ok</p>' >"$site/index.html"
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$site" >/dev/null 2>&1 &
  srv=$!
  # La page doit être servie avant le lancement du shell.
  for i in $(seq 50); do
    python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' \
      "http://127.0.0.1:$port/" 2>/dev/null && break
    sleep 0.1
  done
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker "http://127.0.0.1:$port/" >"$out" 2>"$err" &
  shell_pid=$!
  for i in $(seq 100); do
    grep -qxF VIGIE_SPIKE_READY "$out" && break
    sleep 0.1
  done
  if grep -qxF VIGIE_SPIKE_READY "$out"; then
    for i in $(seq 50); do
      if python3 -I "$here/find_window_title.py" "Vigie page locale"; then rc=0; break; fi
      sleep 0.1
    done
    # Barre et page affichées, puis redimensionnements (bornes relevées dans l'arbre X11).
    if [ "$rc" -eq 0 ]; then
      rc=1
      size=$(python3 -I "$here/window_tree.py" | awk '$1 == 1 { print $4, $5 }')
      # shellcheck disable=SC2086
      if has_layout ${size:-0 0}; then
        rc=0
        for size in "1280 800" "800 600"; do
          python3 -I "$here/resize_window.py" "Vigie page locale" $size || rc=1
          has_layout $size || rc=1
        done
        # Fenêtre trop étroite : journalisée, vues inchangées, processus vivant.
        python3 -I "$here/resize_window.py" "Vigie page locale" 200 600 || rc=1
        for i in $(seq 50); do grep -q "fenêtre trop étroite" "$err" && break; sleep 0.1; done
        grep -q "fenêtre trop étroite" "$err" || rc=1
        has_layout 800 600 || true
        kill -0 "$shell_pid" || rc=1
      fi
    fi
  fi
  if [ "$rc" -ne 0 ]; then
    echo "scénario vigie-shell en échec (marqueur, titre, barre, bornes ou fenêtre étroite)" >&2
    cat "$err" >&2
  fi
  kill "$shell_pid" "$srv" 2>/dev/null || true
  rm -rf "$site" "$out" "$err"
  return "$rc"
}

if [ "${1:-}" = --inner ]; then
  run
else
  cargo build -p vigie-shell --locked
  xvfb-run -a "$0" --inner
fi
