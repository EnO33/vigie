#!/usr/bin/env bash
# Command measured by `measure.sh network` for the compact-mode story (#1117): starts the shell, switches density (Dense)
# and compact mode on live through the Appearance section, then for SECONDS toggles the chrome by hover (pointer to the
# left edge and back) and by Ctrl+Shift+S.
#   compact_drive.sh SECONDS
# The shell's ready marker goes to this script's stdout; the session is killed by measure.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
[ $# -eq 1 ] && [[ $1 =~ ^[0-9]+$ ]] || { echo "usage: compact_drive.sh SECONDS" >&2; exit 2; }
xin() { python3 -I tools/engine/xtest_input.py "$@"; }
err=$(mktemp); trap 'rm -f "$err"' EXIT
export VIGIE_SHELL_ERR=$err   # ui_drive.py waits for the shell's `interface shown` line in it
target/release/vigie-shell --ready-marker 2>"$err" &
python3 -I tools/engine/ui_drive.py appearance-live
end=$((SECONDS + $1))
while [ "$SECONDS" -lt "$end" ]; do
  xin move 1 300; sleep 0.3
  xin move 600 300; sleep 0.3
  xin chord ctrl,shift s; sleep 0.3
  xin chord ctrl,shift s; sleep 0.3
done
wait
