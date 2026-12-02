#!/usr/bin/env bash
# Scénario vigie-shell sous Xvfb : marqueur de démarrage puis titre de fenêtre issu de la page.
# Le titre de la page diffère du titre par défaut « Vigie » pour prouver qu'il vient bien de la
# page. Il est lu par `find_window_title.py` (libX11), sans x11-utils : un titre introuvable est
# un échec.
set -euo pipefail
cd "$(dirname "$0")/../.."
here=$(pwd)/tools/engine

# has_layout W H : sous la fenêtre de titre « Vigie page locale », la barre occupe 300 px à gauche
# et la vue de page le reste (largeur W - 300), sur toute la hauteur H. Les vues ne sont plus des
# fenêtres X (ADR-0011) : la mise en page se lit sur les pixels (`ui_drive.py layout`).
has_layout() {
  local i
  for i in $(seq 50); do
    python3 -I "$here/ui_drive.py" layout "$1" "$2" && return 0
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
    # Barre et page affichées, puis redimensionnements (mise en page relevée sur les pixels).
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
        # The window itself is 200 px wide now, so pixels cannot show the views: widen it again.
        python3 -I "$here/resize_window.py" "Vigie page locale" 800 600 || rc=1
        has_layout 800 600 || rc=1
        kill -0 "$shell_pid" || rc=1
      fi
    fi
  fi
  if [ "$rc" -ne 0 ]; then
    echo "scénario vigie-shell en échec (marqueur, titre, barre, bornes ou fenêtre étroite)" >&2
    cat "$err" >&2
  fi
  kill "$shell_pid" "$srv" 2>/dev/null || true
  wait "$shell_pid" 2>/dev/null || true
  rm -rf "$site" "$out" "$err"
  return "$rc"
}

# Configuration : lancée avec XDG_CONFIG_HOME=$1 (config.toml éventuel), le shell démarre (le
# marqueur sort), ne journalise rien de « vigie-shell : » si $1 = missing, et sinon une ligne « vigie-shell : » sans le
# secret SECRET-TOKEN. Seule la non-fatalité est vérifiée (processus vivant), pas le code de sortie.
config_case() {
  local cfg out err pid i rc=1 mode=$1
  cfg=$(mktemp -d) out=$(mktemp) err=$(mktemp)
  mkdir -p "$cfg/vigie"
  [ "$mode" = invalid ] && printf 'search_engine = "SECRET-TOKEN\n' >"$cfg/vigie/config.toml"
  XDG_CONFIG_HOME=$cfg "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>"$err" &
  pid=$!
  for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$out" && break; sleep 0.1; done
  if grep -qxF VIGIE_SPIKE_READY "$out"; then
    kill -0 "$pid" && rc=0
    if [ "$mode" = invalid ]; then
      grep -q '^vigie-shell : ' "$err" || rc=1
      ! grep -q SECRET-TOKEN "$err" || rc=1
    else
      ! grep -q '^vigie-shell : ' "$err" || rc=1
    fi
  fi
  [ "$rc" -eq 0 ] || { echo "scénario configuration ($mode) en échec" >&2; cat "$err" >&2; }
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  rm -rf "$cfg" "$out" "$err"
  return "$rc"
}

# Saisie « 127.0.0.1:PORT/b » + Entrée dans la barre : le schéma par défaut est https (décision 3
# de #116) et le serveur local ne parle pas TLS ; on vérifie donc la tentative, pas la page : un
# écouteur TCP brut reçoit un ClientHello TLS (premier octet 0x16) pour une connexion « https ».
typed_case() {
  local port out hello pid lis i rc=1
  out=$(mktemp) hello=$(mktemp)
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -c '
import socket, sys
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen(1); s.settimeout(20)
c, _ = s.accept(); c.settimeout(5)
open(sys.argv[2], "wb").write(c.recv(1))' "$port" "$hello" &
  lis=$!
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$out" && break; sleep 0.1; done
  sleep 1
  python3 -I "$here/xtest_input.py" click 150 24
  sleep 0.5
  python3 -I "$here/xtest_input.py" type "127.0.0.1:$port/b"
  python3 -I "$here/xtest_input.py" enter
  wait "$lis" 2>/dev/null || true
  [ "$(od -An -tx1 "$hello" | tr -d ' \n')" = 16 ] && rc=0
  [ "$rc" -eq 0 ] || echo "scénario saisie d'adresse : pas de ClientHello https reçu" >&2
  kill "$pid" "$lis" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  rm -f "$out" "$hello"
  return "$rc"
}

# Historique : navigation vers une page locale ; après fermeture, la base contient l'adresse
# (mode "on"), ou aucune base n'existe (mode "off", [history] enabled = false).
history_case() {
  local mode=$1 data cfg site out pid srv port i rc=1 db
  data=$(mktemp -d) cfg=$(mktemp -d) site=$(mktemp -d) out=$(mktemp)
  db=$data/vigie/history.sqlite
  mkdir -p "$cfg/vigie"
  [ "$mode" = off ] && printf '[history]\nenabled = false\n' >"$cfg/vigie/config.toml"
  printf '<title>Historique</title><p>ok</p>' >"$site/index.html"
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$site" >/dev/null 2>&1 &
  srv=$!
  for i in $(seq 50); do
    python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' \
      "http://127.0.0.1:$port/" 2>/dev/null && break
    sleep 0.1
  done
  XDG_DATA_HOME=$data XDG_CONFIG_HOME=$cfg "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" \
    --ready-marker "http://127.0.0.1:$port/" >"$out" 2>/dev/null &
  pid=$!
  for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$out" && break; sleep 0.1; done
  python3 -I "$here/find_window_title.py" Historique || true
  sleep 0.5
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  if [ "$mode" = on ]; then
    [ -f "$db" ] && grep -aqF "127.0.0.1:$port" "$db" && rc=0
  else
    [ ! -e "$data/vigie" ] && rc=0
  fi
  [ "$rc" -eq 0 ] || echo "scénario historique ($mode) en échec" >&2
  kill "$srv" 2>/dev/null || true
  rm -rf "$data" "$cfg" "$site" "$out"
  return "$rc"
}

# Termination signals: the shell exits 0 (not 128 + signal) on SIGTERM, SIGINT and SIGHUP.
signal_case() {
  local sig=$1 out pid i rc=1 code=0
  out=$(mktemp)
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$out" && break; sleep 0.1; done
  if grep -qxF VIGIE_SPIKE_READY "$out"; then
    kill "-$sig" "$pid"
    wait "$pid" || code=$?
    [ "$code" -eq 0 ] && rc=0
  else
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  [ "$rc" -eq 0 ] || echo "scénario signal $sig : code de sortie $code, attendu 0" >&2
  rm -f "$out"
  return "$rc"
}

# Close request: WM_DELETE_WINDOW (a window manager's close button) ends the shell with 0, with no window manager.
close_case() {
  local out pid i r rc=1 code=0
  out=$(mktemp)
  "${CARGO_TARGET_DIR:-target}/debug/vigie-shell" --ready-marker >"$out" 2>/dev/null &
  pid=$!
  for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$out" && break; sleep 0.1; done
  if grep -qxF VIGIE_SPIKE_READY "$out"; then
    local sent=1
    # The top-level may not be mapped right after the marker: retry the send.
    for i in $(seq 30); do r=0; python3 -I "$here/close_window.py" || r=$?; [ "$r" -eq 0 ] && { sent=0; break; }; [ "$r" -eq 2 ] && break; sleep 0.1; done
    if [ "$sent" -ne 0 ]; then
      echo "close scenario: no Vigie window to send WM_DELETE_WINDOW to" >&2
      kill -KILL "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    else
      for i in $(seq 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
      if kill -0 "$pid" 2>/dev/null; then
        # Close request ignored: fail, and do not trust the exit code of our own kill.
        echo "close scenario: shell still alive after WM_DELETE_WINDOW" >&2
        kill -KILL "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
      else
        wait "$pid" || code=$?
        if [ "$code" -eq 0 ]; then rc=0; else echo "close scenario: exit code $code, expected 0" >&2; fi
      fi
    fi
  else
    echo "close scenario: shell never became ready" >&2
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -f "$out"
  return "$rc"
}

if [ "${1:-}" = --inner ]; then
  run && signal_case TERM && signal_case INT && signal_case HUP && close_case && config_case missing && config_case invalid && typed_case && history_case on && history_case off
else
  cargo build -p vigie-shell --locked
  xvfb-run -a "$0" --inner
fi
