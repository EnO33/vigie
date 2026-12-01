#!/usr/bin/env bash
# Mesures de scénario de vigie-shell (release) sous Xvfb : voir docs/knowledge/moteur/vigie-shell-mesures.md.
#   measure-scenarios.sh startup            médiane/min/max sur 10 démarrages
#   measure-scenarios.sh nonet              60 s sans URL : connexions AF_INET/AF_INET6
#   measure-scenarios.sh typing            60 s de frappe dans la barre d'URL, sans Entrée : connexions AF_INET/AF_INET6
#   measure-scenarios.sh search-unconfigured  sans config.toml : « recette pâtes » + Entrée, connexions pendant 10 s
#   measure-scenarios.sh real <url>         60 s de trafic d'une vraie page, destinations rattachées à un nom
#   measure-scenarios.sh crash              kill -9 du WebKitWebProcess
#   measure-scenarios.sh disk               fichiers écrits, cookie/localStorage en clair ?
#   measure-scenarios.sh switch            20 bascules entre l'onglet 1 (page rouge) et l'onglet 10 (vide), clics XTest
#   measure-scenarios.sh memory --tabs N    RSS du shell et de ses descendants avec N onglets, après stabilisation
#   measure-scenarios.sh iframes            iframes file: et data: dans une page locale
# Prérequis : cargo build --release -p vigie-shell ; xvfb-run, strace, python3. Lancé depuis la racine du dépôt.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
source tools/engine/measure-calc.sh
BIN="$ROOT/target/release/vigie-shell"
TMP=""

if [ "${1:-}" != --inner ]; then
  [ $# -ge 1 ] || { echo "usage: $0 startup|nonet|typing|search-unconfigured|real <url>|crash|disk|iframes|switch|memory --tabs N" >&2; exit 2; }
  exec xvfb-run -a "$ROOT/tools/engine/measure-scenarios.sh" --inner "$@"
fi
shift

SERVER=""
cleanup() {
  [ -z "$SERVER" ] || kill "$SERVER" 2>/dev/null || true
  [ -z "$TMP" ] || rm -rf "$TMP"
}
trap cleanup EXIT
TMP=$(mktemp -d)
mkdir "$TMP/site"

# serve : sert $TMP/site sur 127.0.0.1 ; PORT reçoit le port.
serve() {
  PORT=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$PORT" --bind 127.0.0.1 --directory "$TMP/site" >/dev/null 2>&1 &
  SERVER=$!
  local i
  for i in $(seq 50); do
    python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' "http://127.0.0.1:$PORT/" 2>/dev/null && return 0
    sleep 0.1
  done
  echo "serveur local injoignable" >&2; return 1
}

# wait_ready <fichier> : attend le marqueur de démarrage (10 s).
wait_ready() { local i; for i in $(seq 100); do grep -qxF VIGIE_SPIKE_READY "$1" && return 0; sleep 0.1; done; return 1; }

# has_title <titre> : la fenêtre porte ce titre, après 5 s d'attente au plus.
has_title() { local i; for i in $(seq 50); do python3 -I tools/engine/find_window_title.py "$1" && return 0; sleep 0.1; done; return 1; }

M=tools/engine/measure-shell.sh

# start_ui : sert une page de fond rouge, lance le shell dessus (SHELL_PID) et attend le marqueur.
start_ui() {
  printf '<title>Vigie rouge</title><body style="margin:0;background:#f00">' >"$TMP/site/red.html"; serve
  "$BIN" --ready-marker "http://127.0.0.1:$PORT/red.html" >"$TMP/out" 2>"$TMP/err" &
  SHELL_PID=$!
  wait_ready "$TMP/out" || { echo "démarrage en échec" >&2; cat "$TMP/err" >&2; exit 1; }
  sleep 1
}
case "$1" in
  startup)
    printf '<title>Vigie mesure</title><p>ok</p>' >"$TMP/site/index.html"; serve
    "$M" startup --runs 10 -- "$BIN" --ready-marker "http://127.0.0.1:$PORT/" ;;
  nonet)
    "$M" network --duration 60 -- "$BIN" --ready-marker ;;
  typing)
    # Frappe 62 s : couvre les 60 s de mesure qui suivent le marqueur.
    state="$TMP/driven"
    out=$(VIGIE_DRIVE_OK="$state" "$M" network --duration 60 -- tools/engine/shell_drive.sh typing 62)
    echo "$out"; drive_verdict "$state" "$out" ;;
  search-unconfigured)
    # XDG_CONFIG_HOME absolu et vide : config_path ignore un chemin relatif et lirait alors $HOME/.config.
    mkdir "$TMP/config"
    state="$TMP/driven"
    out=$(VIGIE_DRIVE_OK="$state" XDG_CONFIG_HOME="$TMP/config" "$M" network --duration 10 -- tools/engine/shell_drive.sh search "recette pâtes")
    echo "$out"; drive_verdict "$state" "$out" ;;
  real)
    [ $# -eq 2 ] || { echo "usage: real <url>" >&2; exit 2; }
    source tools/engine/measure-shell.sh
    provenance Cargo.lock strace -f -e trace=network -s 512 -o TRACE timeout -s INT 60 "$BIN" --ready-marker "$2"
    strace -f -e trace=network -s 512 -o "$TMP/trace" timeout -s INT 60 "$BIN" --ready-marker "$2" >"$TMP/out" 2>/dev/null || true
    grep -qxF VIGIE_SPIKE_READY "$TMP/out" || { echo "page non chargée (pas de marqueur)" >&2; exit 1; }
    python3 -I tools/engine/net_attribution.py "$TMP/trace" ;;
  crash)
    printf '<title>Vigie crash</title><p>ok</p>' >"$TMP/site/index.html"; serve
    "$BIN" --ready-marker "http://127.0.0.1:$PORT/" >"$TMP/out" 2>"$TMP/err" &
    shell=$!
    wait_ready "$TMP/out" && has_title "Vigie crash" || { echo "démarrage en échec" >&2; exit 1; }
    web=$(pgrep -P "$shell" -f WebKitWebProcess | head -n1 || true)
    [ -n "$web" ] || { echo "WebKitWebProcess introuvable sous le pid $shell" >&2; exit 1; }
    echo "web_process_pid=$web"; kill -9 "$web"; sleep 3
    echo "web_process_vivant=$([ -d "/proc/$web" ] && echo oui || echo non)"
    echo "shell_state=$(awk '/^State:/ { print $2, $3 }' "/proc/$shell/status" 2>/dev/null || echo absent)"
    echo "titre_lisible=$(python3 -I tools/engine/find_window_title.py "Vigie crash" && echo oui || echo non)"
    kill "$shell" 2>/dev/null || true ;;
  disk)
    home="$TMP/home"; mkdir "$home"
    cookie="COOKIE-$RANDOM$RANDOM"; ls_value="LOCALSTORAGE-$RANDOM$RANDOM"
    printf '<title>avant</title><script>document.cookie="k=%s; max-age=3600"; localStorage.setItem("k","%s"); document.title="Vigie stocke";</script>' \
      "$cookie" "$ls_value" >"$TMP/site/index.html"; serve
    env HOME="$home" XDG_CONFIG_HOME="$home/c" XDG_DATA_HOME="$home/d" XDG_CACHE_HOME="$home/ca" XDG_STATE_HOME="$home/s" \
      "$BIN" --ready-marker "http://127.0.0.1:$PORT/" >"$TMP/out" 2>/dev/null &
    shell=$!
    wait_ready "$TMP/out" && has_title "Vigie stocke" || { echo "page non exécutée" >&2; exit 1; }
    sleep 3; kill "$shell"; wait "$shell" 2>/dev/null || true; sleep 1
    echo "env_command=HOME=\$tmp XDG_{CONFIG,DATA,CACHE,STATE}_HOME=\$tmp/… $BIN --ready-marker http://127.0.0.1:PORT/ puis kill (SIGTERM)"
    echo "fichiers_crees=$(find "$home" -type f | wc -l)"
    find "$home" -type f | sed "s|^$home|\$HOME|; s/^/fichier=/"
    echo "cookie_en_clair=$(grep -rlF "$cookie" "$home" | wc -l)"
    echo "localstorage_en_clair=$(grep -rlF "$ls_value" "$home" | wc -l)" ;;
  switch)
    start_ui
    source tools/engine/measure-shell.sh
    provenance Cargo.lock python3 -I tools/engine/ui_drive.py switch 10 20
    python3 -I tools/engine/ui_drive.py switch 10 20 >"$TMP/switch" || { echo "pilotage XTest en échec" >&2; exit 1; }
    kill "$SHELL_PID" 2>/dev/null || true
    for d in page vide; do
      echo "switch_$d $(stats $(awk -v d="$d" '$1 == d { print $2 }' "$TMP/switch"))"
    done
    echo "switch_tout $(stats $(awk '{ print $2 }' "$TMP/switch"))"
    median=$(stats $(awk '$1 == "page" { print $2 }' "$TMP/switch") | sed 's/^median=\([^ ]*\).*/\1/')
    echo "switch_seuil_100ms_depasse=$(awk -v m="$median" 'BEGIN { print (m >= 100) ? "oui" : "non" }')" ;;
  memory)
    [ "${2:-}" = --tabs ] && [[ ${3:-} =~ ^[1-9][0-9]*$ ]] || { echo "usage: memory --tabs N" >&2; exit 2; }
    start_ui
    source tools/engine/measure-shell.sh
    provenance Cargo.lock python3 -I tools/engine/ui_drive.py open "$3"
    python3 -I tools/engine/ui_drive.py open "$3" >/dev/null || { echo "pilotage XTest en échec" >&2; exit 1; }
    echo "onglets=$3"
    echo "memory $(rss_settled "$SHELL_PID")"
    echo "processus_total=$(descendants "$SHELL_PID" | wc -l)"
    echo "webkitwebprocess=$(for p in $(descendants "$SHELL_PID"); do cat /proc/$p/comm 2>/dev/null; done | grep -c '^WebKitWebProces')"
    kill "$SHELL_PID" 2>/dev/null || true ;;
  iframes)
    probe="$TMP/probe.txt"; echo FILE-PROBE >"$probe"
    printf '<script>parent.postMessage("http","*")</script>' >"$TMP/site/child.html"
    cat >"$TMP/site/index.html" <<HTML
<title>iframes:</title><script>
var seen = [];
addEventListener("message", function (e) { seen.push(e.data); seen.sort(); document.title = "iframes:" + seen.join(","); });
</script>
<iframe src="http://127.0.0.1:PORT/child.html"></iframe>
<iframe src="data:text/html,%3Cscript%3Eparent.postMessage('data','*')%3C/script%3E"></iframe>
<iframe src="file:///etc/passwd"></iframe>
<iframe src="file://$probe"></iframe>
HTML
    serve; sed -i "s/PORT/$PORT/" "$TMP/site/index.html"
    echo "env_command=strace -f -e trace=openat -o TRACE $BIN --ready-marker http://127.0.0.1:$PORT/ (page avec 4 iframes : http témoin, data:, file:///etc/passwd, file://sonde)"
    strace -f -e trace=openat -o "$TMP/trace" "$BIN" --ready-marker "http://127.0.0.1:$PORT/" >"$TMP/out" 2>/dev/null &
    shell=$!
    wait_ready "$TMP/out" || { echo "démarrage en échec" >&2; exit 1; }
    sleep 5
    for t in "iframes:http" "iframes:data,http"; do
      echo "titre_$t=$(python3 -I tools/engine/find_window_title.py "$t" && echo present || echo absent)"
    done
    kill "$shell" 2>/dev/null || true; sleep 1
    echo "sonde_file_ouverte=$(grep -c "$probe" "$TMP/trace" || true)" ;;
  *) echo "scénario inconnu : $1" >&2; exit 2 ;;
esac
