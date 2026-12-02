#!/usr/bin/env bash
# Commande mesurée par `measure.sh network` : lance le shell puis le pilote XTest, dans la même session.
#   shell_drive.sh typing SECONDES      frappe continue sans Entrée
#   shell_drive.sh search TEXTE         saisie + Entrée (XDG_CONFIG_HOME vient de l'appelant)
#   shell_drive.sh history              parcours du panneau Historique (XDG_DATA_HOME vient de l'appelant)
#   shell_drive.sh keys-cycle SECONDES  vue « Clés IA » : enregistrer, remplacer, retirer en boucle (D-Bus et trousseau viennent de l'appelant)
#   shell_drive.sh idle                 aucune action (référence)
# VIGIE_DRIVE_URL : page ouverte au démarrage (optionnel).
# VIGIE_DRIVE_OK (chemin) : fichier créé par le pilote dès qu'une frappe a eu lieu, supprimé s'il échoue.
# Le marqueur de démarrage du shell sort sur la sortie de ce script ; la session est tuée par measure.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
[ -z "${VIGIE_DRIVE_OK:-}" ] || rm -f "$VIGIE_DRIVE_OK"
target/release/vigie-shell --ready-marker ${VIGIE_DRIVE_URL:+"$VIGIE_DRIVE_URL"} &
python3 -I tools/engine/ui_drive.py "$@" || { [ -z "${VIGIE_DRIVE_OK:-}" ] || rm -f "$VIGIE_DRIVE_OK"; exit 1; }
wait
