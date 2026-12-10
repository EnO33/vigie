#!/usr/bin/env bash
# Enveloppe de tools/spike-moteur/measure.sh pour target/release/vigie-shell : consigne d'abord
# la provenance de la mesure (machine, OS, WebKitGTK, wry/tao, commit, commande exacte), puis
# délègue. Usage : measure-shell.sh <args de measure.sh> -- target/release/vigie-shell …
# Les mesures de scénario (crash, disque, iframes, vraie page) sont dans measure-scenarios.sh.

# lock_version <crate> [Cargo.lock] : version du crate dans Cargo.lock (vide si absent).
lock_version() {
  awk -v c="$1" '$0 == "name = \"" c "\"" { getline; gsub(/[^0-9.]/, "", $3); print $3; exit }' "${2:-Cargo.lock}"
}

# provenance <lock> <commande…> : lignes clé=valeur de contexte.
provenance() {
  local lock="$1"; shift
  echo "env_machine=$(hostname)"
  echo "env_os=$(. /etc/os-release 2>/dev/null && echo "${PRETTY_NAME:-inconnu}")"
  echo "env_webkit2gtk=$(pkg-config --modversion webkit2gtk-4.1 2>/dev/null || echo inconnu)"
  echo "env_wry=$(lock_version wry "$lock")"
  echo "env_tao=$(lock_version tao "$lock")"
  # Scenarios export XDG_CONFIG_HOME for the shell under test: git must still read the caller's config.
  echo "env_commit=$(XDG_CONFIG_HOME="${ORIG_XDG_CONFIG_HOME-${XDG_CONFIG_HOME:-}}" git rev-parse HEAD 2>/dev/null || echo inconnu)"
  echo "env_xdg_data_home=${XDG_DATA_HOME-}"
  echo "env_xdg_config_home=${XDG_CONFIG_HOME-}"
  echo "env_xdg_cache_home=${XDG_CACHE_HOME-}"
  echo "env_xdg_state_home=${XDG_STATE_HOME-}"
  echo "env_command=$*"
}

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
cd "$(dirname "$0")/../.."
provenance Cargo.lock tools/spike-moteur/measure.sh "$@"
exec tools/spike-moteur/measure.sh "$@"
