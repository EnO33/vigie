#!/usr/bin/env bash
# Commande mesurée par `measure.sh network` : lance le shell puis le pilote XTest, dans la même session.
#   shell_drive.sh typing SECONDES      frappe continue sans Entrée
#   shell_drive.sh search TEXTE         saisie + Entrée (XDG_CONFIG_HOME vient de l'appelant)
# Le marqueur de démarrage du shell sort sur la sortie de ce script ; la session est tuée par measure.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
"$(pwd)/target/release/vigie-shell" --ready-marker &
sleep 1.5
python3 -I tools/engine/ui_drive.py "$@"
wait
