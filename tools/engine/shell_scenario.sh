#!/usr/bin/env bash
# Scénario vigie-shell sous Xvfb : marqueur de démarrage puis titre de fenêtre issu de la page.
# `xwininfo` (paquet x11-utils) lit l'arbre des fenêtres. Le titre de la page diffère du titre
# par défaut « Vigie » pour prouver qu'il vient bien de la page. Sans `xwininfo`, seul le
# marqueur est vérifié, et le script le dit.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build -p vigie-shell --locked

run() {
  local site out srv shell_pid i rc=1 port=18650
  site=$(mktemp -d) out=$(mktemp)
  printf '<title>Vigie page locale</title><p>ok</p>' >"$site/index.html"
  python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$site" >/dev/null 2>&1 &
  srv=$!
  target/debug/vigie-shell --ready-marker "http://127.0.0.1:$port/" >"$out" 2>/dev/null &
  shell_pid=$!
  for i in $(seq 100); do
    grep -qxF VIGIE_SPIKE_READY "$out" && break
    sleep 0.1
  done
  if grep -qxF VIGIE_SPIKE_READY "$out"; then
    if command -v xwininfo >/dev/null; then
      for i in $(seq 50); do
        if xwininfo -root -tree | grep -q '"Vigie page locale"'; then rc=0; break; fi
        sleep 0.1
      done
    else
      echo "xwininfo absent : titre de fenêtre NON vérifié, marqueur seul" >&2
      rc=0
    fi
  fi
  [ "$rc" -eq 0 ] || echo "scénario vigie-shell en échec (marqueur ou titre absent)" >&2
  kill "$shell_pid" "$srv" 2>/dev/null || true
  rm -rf "$site" "$out"
  return "$rc"
}

if [ "${1:-}" = --inner ]; then run; else xvfb-run -a "$0" --inner; fi
