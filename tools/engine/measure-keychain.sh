#!/usr/bin/env bash
# Keychain measurements of vigie-shell (release) under Xvfb + a private D-Bus session + gnome-keyring:
# see docs/knowledge/moteur/vigie-shell-mesures.md §10 (epic #199, story #210).
#   measure-keychain.sh env       Step 0: which daemon serves org.freedesktop.secrets, which collection, how each mode behaves
#   measure-keychain.sh witness   witness key set / replace / remove through the UI: readback and leak search
#   measure-keychain.sh network   60 s navigation alone vs 60 s of set/replace/remove, both with 3 keys at startup: AF_INET/AF_INET6
#   measure-keychain.sh startup   median of 10 startups, keychain with 3 keys and keychain absent
#   measure-keychain.sh nopanic   absent, locked (D-Bus Lock), no unlock (daemon without --unlock), invalid entries
# Requirements: cargo build --release -p vigie-shell -p vigie-adapter-keyring --example store_raw; xvfb-run, dbus-run-session, gnome-keyring-daemon, secret-tool,
# busctl, strace, python3. Run from anywhere.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/measure-keychain.sh"
BIN="$ROOT/target/release/vigie-shell"
D="python3 -I $ROOT/tools/engine/ui_drive.py"
M=tools/engine/measure-shell.sh
source tools/engine/measure-calc.sh
source tools/engine/measure-shell.sh
SECRETS=org.freedesktop.secrets
LOGIN=/org/freedesktop/secrets/collection/login
PASSWORD=throwaway-password

usage() { echo "usage: $0 env|witness|network|startup|nopanic" >&2; exit 2; }

# ---- inside a D-Bus session (re-entered with --case <mode> <function> [args…]) ----------------------------------
# lookup <provider> : prints the secret, then « rc=N » (secret-tool exits 1 when nothing is stored).
lookup() { local out rc=0; out=$(secret-tool lookup service vigie username "$1" 2>/dev/null) || rc=$?; echo "lookup[$1]=${out:-<empty>} rc=$rc"; }
# store3 : the three providers hold a valid key, as stored by the shell (service vigie, username <provider>).
store3() { local p; for p in anthropic openai mistral; do printf 'sk-vigie-seed-%s' "$p" | secret-tool store --label="vigie $p" service vigie username "$p"; done; }
spawn_shell() { # <name> : the shell on an empty page, at the most verbose level the stack offers (G_MESSAGES_DEBUG=all)
  G_MESSAGES_DEBUG=all "$BIN" --ready-marker >"$CASE/$1.out" 2>"$CASE/$1.err" &
  SHELL_PID=$!
  local i; for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$CASE/$1.out" && return 0; sleep 0.1; done
  echo "shell did not start" >&2; cat "$CASE/$1.err" >&2; return 1
}
# stop_shell <name> : SIGTERM (the shell exits 0 on it since #252; a WM_DELETE_WINDOW sent to the "Vigie" window works too, see §10), exit status and panics.
stop_shell() {
  local code=0
  kill -0 "$SHELL_PID" 2>/dev/null || echo "$1: shell DEAD before the end"
  kill "$SHELL_PID" 2>/dev/null || true; wait "$SHELL_PID" 2>/dev/null || code=$?
  echo "$1: exit=$code panics=$(grep -c panicked "$CASE/$1.err" || true)"
}
hits() { { grep -rach -- "$2" "$1" 2>/dev/null || true; } | awk '{ s += $1 } END { print s + 0 }'; }

# start_daemon : unlocks with the throwaway password, then waits until this daemon owns the bus name and its login
# collection is unlocked. Without the wait, a first `secret-tool` call races the daemon and D-Bus activates a second
# instance that has no password (seen: « Activating service name='org.freedesktop.secrets' » in the bus log).
start_daemon() {
  printf '%s' "$PASSWORD" | gnome-keyring-daemon --unlock --components=secrets >/dev/null
  local i
  for i in $(seq 50); do
    # NameHasOwner first: it is false for an activatable-only name and never activates, unlike get-property (see above).
    [ "$(busctl --user --timeout=2 call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus NameHasOwner s $SECRETS 2>/dev/null)" = "b true" ] && [ "$(busctl --user --timeout=2 get-property $SECRETS $LOGIN org.freedesktop.Secret.Collection Locked 2>/dev/null)" = "b false" ] && break
    sleep 0.1
  done
  [ "$(busctl --user --timeout=2 get-property $SECRETS $LOGIN org.freedesktop.Secret.Collection Locked 2>/dev/null)" = "b false" ] \
    || { echo "setup failed: login collection still locked" >&2; return 1; }
  echo "setup: processes=[$(pgrep -a gnome-keyring | tr '\n' ';')] bus_owner_pid=$(busctl --user list | awk -v n=$SECRETS '$1 == n { print $2 }'), login $(busctl --user get-property $SECRETS $LOGIN org.freedesktop.Secret.Collection Locked 2>&1)"
}
case_setup() { # <mode>
  CASE="$KC_TMP/$1-$2"; mkdir -p "$CASE"/{home,data,config,run}; chmod 700 "$CASE/run"
  export HOME="$CASE/home" XDG_DATA_HOME="$CASE/data" XDG_CONFIG_HOME="$CASE/config" XDG_RUNTIME_DIR="$CASE/run"
  case "$1" in
    keyring|invalid) start_daemon ;;
    locked)
      start_daemon
      busctl --user call $SECRETS /org/freedesktop/secrets org.freedesktop.Secret.Service Lock ao 1 $LOGIN >/dev/null
      echo "setup: login collection locked through D-Bus (Service.Lock), $(busctl --user get-property $SECRETS $LOGIN org.freedesktop.Secret.Collection Locked)" ;;
    nounlock) gnome-keyring-daemon --start --components=secrets >/dev/null 2>&1; echo "setup: daemon started without --unlock and without password" ;;
    absent) echo "setup: no daemon, D-Bus session without activatable services" ;;
    *) echo "unknown mode $1" >&2; return 2 ;;
  esac
}

c_env() {
  echo "mode=$MODE gnome-keyring-daemon processes: $(pgrep -c gnome-keyring || true)"
  busctl --user list 2>/dev/null | grep -E "^($SECRETS|org.gnome.keyring) " | awk '{ print "bus_name=" $1 " pid=" $2 " " $3 }' || echo "bus_name=$SECRETS absent"
  busctl --user call $SECRETS /org/freedesktop/secrets org.freedesktop.DBus.Properties Get ss org.freedesktop.Secret.Service Collections 2>&1 | sed 's/^/collections: /' || true
  busctl --user call $SECRETS /org/freedesktop/secrets org.freedesktop.Secret.Service ReadAlias s default 2>&1 | sed 's/^/alias_default: /' || true
  busctl --user get-property $SECRETS $LOGIN org.freedesktop.Secret.Collection Locked 2>&1 | sed 's/^/login_locked: /' || true
  local out rc=0
  out=$(printf 'probe-secret' | timeout 20 secret-tool store --label=probe service vigie-probe username probe 2>&1) || rc=$?
  echo "store_rc=$rc ${out:+output=$out}"
  rc=0; out=$(timeout 20 secret-tool lookup service vigie-probe username probe 2>&1) || rc=$?
  echo "lookup_rc=$rc output=${out:-<empty>}"
  echo "daemons_after=$(pgrep -c gnome-keyring || true)"
  timeout 20 secret-tool clear service vigie-probe username probe >/dev/null 2>&1 || true
}

c_witness() {
  local w1="sk-vigie-witness-$RANDOM$RANDOM" w2="sk-vigie-witness-$RANDOM$RANDOM"
  echo "witness_1=$w1 witness_2=$w2"
  spawn_shell run
  $D keys-open
  $D keys-set 1 "$w1"; lookup openai
  $D keys-set 1 "$w2"; lookup openai
  $D shot "$CASE/after-replace.png"
  $D keys-remove 1; lookup openai
  $D shot "$CASE/after-remove.png"
  stop_shell run
  local w
  for w in "$w1" "$w2"; do
    echo "hits[$w]: \$XDG_DATA_HOME/vigie=$(hits "$XDG_DATA_HOME/vigie" "$w") \$XDG_CONFIG_HOME/vigie=$(hits "$XDG_CONFIG_HOME/vigie" "$w") stdout=$(hits "$CASE/run.out" "$w") stderr=$(hits "$CASE/run.err" "$w") whole_XDG_DATA_HOME=$(hits "$XDG_DATA_HOME" "$w") whole_HOME=$(hits "$HOME" "$w")"
  done
  echo "files_under_vigie_dirs: $(find "$XDG_DATA_HOME/vigie" "$XDG_CONFIG_HOME/vigie" -type f 2>/dev/null | wc -l)"
  echo "stderr_lines=$(wc -l <"$CASE/run.err") (G_MESSAGES_DEBUG=all)"
  [ -z "${KC_KEEP:-}" ] || cp "$CASE"/*.png "$KC_KEEP"/ # KC_KEEP=<dir>: keep the screenshots
}

c_network() {
  provenance Cargo.lock "$M network --duration 60 -- …"
  local base with
  store3
  echo "env_command[navigation]=$M network --duration 60 -- $BIN --ready-marker   (3 keys stored)"
  base=$("$M" network --duration 60 -- "$BIN" --ready-marker)
  echo "--- navigation alone"; echo "$base"
  store3
  echo "env_command[keys]=VIGIE_DRIVE_OK=… $M network --duration 60 -- tools/engine/shell_drive.sh keys-cycle 58   (3 keys stored)"
  with=$(VIGIE_DRIVE_OK="$CASE/driven" "$M" network --duration 60 -- tools/engine/shell_drive.sh keys-cycle 58)
  [ -e "$CASE/driven" ] || { echo "driver failed" >&2; return 1; }
  echo "--- set/replace/remove cycles"; echo "$with"
  history_net_verdict "$base" "$with" | sed 's/appels_navigation/appels_navigation_seule/; s/appels_historique/appels_cles/'
}

c_startup() {
  [ "$MODE" != keyring ] || store3
  echo "keys_at_startup=$([ "$MODE" = keyring ] && echo 3 || echo 0) mode=$MODE"
  echo "env_command=tools/engine/measure-scenarios.sh startup"
  tools/engine/measure-scenarios.sh startup
}

c_nopanic() {
  [ "$MODE" != invalid ] || {
    printf 'sk a' | secret-tool store --label=invalid-space service vigie username openai
    # secret-tool refuses non-UTF-8 (« password not valid UTF-8 »): plant the bytes 0xff 0xfe 0xfd with the keyring-core example.
    "$ROOT/target/release/examples/store_raw" anthropic fffefd && echo "non-UTF-8 entry stored for anthropic (store_raw example)"
    lookup openai
  }
  spawn_shell run
  sleep 1
  $D keys-open
  sleep 3
  $D shot "$CASE/view.png"
  $D keys-set 2 "sk-vigie-nopanic-attempt"
  sleep 1
  $D shot "$CASE/after-set.png"
  if [ "$MODE" = locked ]; then
    # The Secret Service opened gcr-prompter's « Authentication required » window (570x150, top left): refuse it with « Cancel ».
    echo "unlock prompt window: $(python3 -I tools/engine/window_tree.py | awk '$4 == 570 && $5 == 150 { n++ } END { print n + 0 }') (570x150)"
    $D click 435 130; sleep 1
    $D shot "$CASE/after-refused.png"
  fi
  stop_shell run
  echo "stderr:"; grep -av 'dbind-WARNING\|webkit_settings_set_enable' "$CASE/run.err" | sed 's/^/  /' | head -20
  [ -z "${KC_KEEP:-}" ] || for f in "$CASE"/*.png; do cp "$f" "$KC_KEEP/$MODE-$(basename "$f")"; done
}

if [ "${1:-}" = --case ]; then
  MODE=$2 FUNC=$3
  case_setup "$MODE" "$FUNC"
  # The daemons outlive their bus: stop the ones this case started.
  # Only the processes started after this point: on a desktop the user's own keyring must survive.
  PRE_PIDS=" $(pgrep -u "$(id -u)" -x 'gnome-keyring-d|gcr-prompter' | tr '\n' ' ') "
  trap 'for p in $(pgrep -u "$(id -u)" -x "gnome-keyring-d|gcr-prompter"); do case "$PRE_PIDS" in *" $p "*) ;; *) kill "$p" || true ;; esac; done' EXIT
  "$FUNC"
  exit
fi

# ---- outside: Xvfb, then one D-Bus session per mode ---------------------------------------------------------------
[ $# -ge 1 ] || usage
if [ "$1" != --inner ]; then exec xvfb-run -a "$SELF" --inner "$@"; fi
shift
KC_TMP=$(mktemp -d); export KC_TMP
trap 'rm -rf "$KC_TMP"' EXIT
# A bus without activatable services: nothing can start gnome-keyring behind our back (« keychain absent »).
cat >"$KC_TMP/nosvc.conf" <<'XML'
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
XML
# session <mode> <function> : runs the function in a fresh D-Bus session set up for the mode.
session() {
  local config=()
  [ "$1" != absent ] || config=(--config-file="$KC_TMP/nosvc.conf")
  echo "=== mode=$1 case=$2"
  dbus-run-session "${config[@]}" -- "$SELF" --case "$1" "$2"
}
case "$1" in
  env) for m in keyring locked nounlock absent; do session "$m" c_env; done ;;
  witness) session keyring c_witness ;;
  network) session keyring c_network ;;
  startup) session keyring c_startup; session absent c_startup ;;
  nopanic) for m in absent locked nounlock invalid; do session "$m" c_nopanic; done ;;
  *) usage ;;
esac
