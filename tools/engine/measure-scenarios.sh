#!/usr/bin/env bash
# Mesures de scénario de vigie-shell (release) sous Xvfb : voir docs/knowledge/moteur/vigie-shell-mesures.md.
#   measure-scenarios.sh startup            médiane/min/max sur 10 démarrages
#   measure-scenarios.sh nonet              60 s sans URL : connexions AF_INET/AF_INET6
#   measure-scenarios.sh typing            60 s de frappe dans la barre d'URL, sans Entrée : connexions AF_INET/AF_INET6
#   measure-scenarios.sh search-unconfigured  sans config.toml : « recette pâtes » + Entrée, connexions pendant 10 s
#   measure-scenarios.sh search-configured  positive control: search template on a loopback listener, calls >= 1 and first byte 0x16
#   measure-scenarios.sh real <url>         60 s de trafic d'une vraie page, destinations rattachées à un nom
#   measure-scenarios.sh crash [page|interface]  kill -9 of the WebKitWebProcess of the page view (default) or of the interface view
#   measure-scenarios.sh reload-time       first load and reload after a kill -9 of the interface web process: median/min/max over 10 runs (release)
#   measure-scenarios.sh disk               fichiers écrits, cookie/localStorage en clair ?
#   measure-scenarios.sh switch            20 bascules entre l'onglet 1 (page rouge) et l'onglet 10 (vide), clics XTest
#   measure-scenarios.sh memory --tabs N    RSS du shell et de ses descendants avec N onglets, après stabilisation
#   measure-scenarios.sh startup-history  démarrage avec une base de 10 000 entrées, médiane sur 10
#   measure-scenarios.sh history-net       60 s de navigation seule puis navigation + parcours du panneau : AF_INET/AF_INET6
#   measure-scenarios.sh history-clear     URL témoin visitée, « Tout effacer » par le panneau, fermeture : occurrences restantes
#   measure-scenarios.sh history-perms     modes du fichier et du répertoire créés par le shell
#   measure-scenarios.sh history-robust    base absente, corrompue, verrouillée (verrou externe, deux instances), en lecture seule
#   measure-scenarios.sh history-search    recherche dans 10 000 entrées, médiane sur 10 (release)
#   measure-scenarios.sh history-record    100 enregistrements de visite, p95 (release)
#   measure-scenarios.sh compact-net       30 s of compact, density, hover and chord toggling: AF_INET/AF_INET6 connections (#1117)
#   measure-scenarios.sh iframes            iframes file: et data: dans une page locale
# Prérequis : cargo build --release -p vigie-shell ; xvfb-run, dbus-run-session, strace, python3. Lancé depuis la racine du dépôt.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
source tools/engine/measure-calc.sh
source tools/engine/measure-shell.sh # provenance (returns before running anything)
source tools/engine/shell_scenario.sh # poll, wait_ready PID OUT CASE, stop_case, ... (returns before running anything)
BIN="${BIN:-$ROOT/target/release/vigie-shell}"
TMP=""

if [ "${1:-}" != --inner ]; then
  [ $# -ge 1 ] || { echo "usage: $0 startup|nonet|typing|search-unconfigured|search-configured|real <url>|crash [page|interface]|reload-time|disk|startup-history|history-net|history-clear|history-perms|history-robust|history-search|history-record|compact-net|iframes|switch|memory --tabs N" >&2; exit 2; }
  # A bus without activatable services: nothing can auto-start gnome-keyring on the developer's real keyring
  # (same config as measure-keychain.sh "absent"). The inner run removes the file.
  NOSVC_CONF=$(nosvc_conf)
  export NOSVC_CONF
  exec xvfb-run -a dbus-run-session --config-file="$NOSVC_CONF" -- "$ROOT/tools/engine/measure-scenarios.sh" --inner "$@"
fi
shift

cleanup() {
  # No background job (shell, strace, server, helper) nor its descendants (WebKit, tracees) may outlive the script,
  # whatever the exit path: TERM, a bounded wait, then kill -9. The exit status is the caller's.
  local tree p i alive
  tree_of_jobs() { for p in $(jobs -p); do descendants "$p"; done; }
  # shellcheck disable=SC2046
  kill $(tree_of_jobs) 2>/dev/null || true
  for i in $(seq 50); do
    alive=0
    for p in $(tree_of_jobs); do ! proc_alive "$p" || alive=1; done
    [ "$alive" = 0 ] && break
    sleep 0.1
  done
  # Recomputed: children forked after the TERM are covered; only live pids are killed (no reuse risk).
  for p in $(tree_of_jobs); do ! proc_alive "$p" || kill -9 "$p" 2>/dev/null || true; done
  [ -z "${NOSVC_CONF:-}" ] || rm -f "$NOSVC_CONF"
  wait 2>/dev/null || true # a killed shell may still write to $TMP/data: let it end before rm
  [ -z "$TMP" ] || rm -rf "$TMP"
}
trap cleanup EXIT
TMP=$(mktemp -d)
mkdir "$TMP/site" "$TMP/data" "$TMP/config" "$TMP/cache" "$TMP/state"
# Every scenario runs on an empty XDG profile (data, config, cache, state): never the developer's history or
# config.toml. Scenarios run under their own dbus-run-session with a service-less bus (see the exec above): no
# activatable Secret Service, so the shell cannot start the developer's keyring (measure-keychain.sh covers that path).
export ORIG_XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-}" # provenance() runs git with the caller's value
export XDG_DATA_HOME="$TMP/data" XDG_CONFIG_HOME="$TMP/config" XDG_CACHE_HOME="$TMP/cache" XDG_STATE_HOME="$TMP/state"
# SEED_GRADIENT=1: start with the card on and the gradient backdrop (story #945). A pre-epic binary ignores the file.
if [ "${SEED_GRADIENT:-}" = 1 ]; then
  store_appearance light blue gradient true "$TMP/config"
fi

# SEED_COMPACT=1: start with compact mode and the card on (story #1117, epic #1100).
if [ "${SEED_COMPACT:-}" = 1 ]; then
  store_appearance light blue tint true "$TMP/config" true
fi

# serve : sert $TMP/site sur 127.0.0.1 ; PORT reçoit le port.
serve() {
  PORT=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I -m http.server "$PORT" --bind 127.0.0.1 --directory "$TMP/site" >/dev/null 2>&1 &
  local i
  for i in $(seq 50); do
    python3 -I -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1)' "http://127.0.0.1:$PORT/" 2>/dev/null && return 0
    sleep 0.1
  done
  echo "serveur local injoignable" >&2; return 1
}

M=tools/engine/measure-shell.sh

# start_ui : sert une page de fond rouge, lance le shell dessus (SHELL_PID) et attend le marqueur.
start_ui() {
  printf '<title>Vigie rouge</title><body style="margin:0;background:#f00">' >"$TMP/site/red.html"; serve
  provenance Cargo.lock "$BIN" --ready-marker "http://127.0.0.1:$PORT/red.html"
  "$BIN" --ready-marker "http://127.0.0.1:$PORT/red.html" >"$TMP/out" 2>"$TMP/err" &
  SHELL_PID=$!
  wait_ready "$SHELL_PID" "$TMP/out" start_ui || { echo "démarrage en échec" >&2; cat "$TMP/err" >&2; exit 1; }
  sleep 1
}
EX="$ROOT/target/release/examples/measure_history"
# gen_db <XDG_DATA_HOME> [n] : base de n entrées (10 000 par défaut) dans <XDG_DATA_HOME>/vigie/history.sqlite.
gen_db() { "$EX" gen "$1/vigie/history.sqlite" "${2:-10000}"; }
# history_page : page témoin à l'adresse HIST_URL (serveur local).
history_page() { printf '<title>Vigie historique</title><p>ok</p>' >"$TMP/site/index.html"; serve; HIST_URL="http://127.0.0.1:$PORT/"; }
# run_case <nom> <XDG_DATA_HOME> [page] [titre] : lance le shell sur la page (témoin par défaut), vérifie le démarrage
# et que la fenêtre porte le titre de cette page, l'arrête (TERM).
run_case() {
  local pid code=0 page="${3:-}" title="${4:-Vigie historique}"
  XDG_DATA_HOME="$2" "$BIN" --ready-marker "$HIST_URL$page" >"$TMP/out" 2>"$TMP/err" &
  pid=$!
  if wait_ready "$pid" "$TMP/out" run_case && poll 5 python3 -I tools/engine/find_window_title.py "$title"; then started=oui; else started=non; fi
  sleep 2; kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || code=$?
  echo "cas=$1 demarre_et_navigue=$started panics=$(grep -c panicked "$TMP/err" || true) sortie=$code journal_lignes=$(wc -l <"$TMP/err")"
  sed 's/^/  journal: /' "$TMP/err"
  : >"$TMP/out"
}

case "$1" in
  startup-history)
    gen_db "$TMP/data"
    printf '<title>Vigie mesure</title><p>ok</p>' >"$TMP/site/index.html"; serve
    echo "env_base=10000 entrées, XDG_DATA_HOME=\$tmp/data"
    "$M" startup --runs 10 -- "$BIN" --ready-marker "http://127.0.0.1:$PORT/" ;;
  history-net)
    history_page
    for mode in idle history; do
      mkdir "$TMP/data-$mode"; gen_db "$TMP/data-$mode"
      echo "env_command[$mode]=XDG_DATA_HOME=\$tmp VIGIE_DRIVE_URL=$HIST_URL $M network --duration 60 -- tools/engine/shell_drive.sh $mode"
      out=$(VIGIE_DRIVE_OK="$TMP/driven-$mode" XDG_DATA_HOME="$TMP/data-$mode" VIGIE_DRIVE_URL="$HIST_URL" "$M" network --duration 60 -- tools/engine/shell_drive.sh "$mode")
      [ -e "$TMP/driven-$mode" ] || { echo "pilote en échec ($mode)" >&2; exit 1; }
      echo "--- $mode"; echo "$out"
      filler=$(data_hits "$TMP/data-$mode" filler)
      echo "filler_apres[$mode]=$filler"
      # Le panneau a vraiment tout effacé : sans cela, des clics manqués équivaudraient au repos.
      [ "$mode" != history ] || [ "$filler" = 0 ] || { echo "panneau sans effet (filler restant)" >&2; exit 1; }
      eval "out_$mode=\$out"
    done
    history_net_verdict "$out_idle" "$out_history" ;;
  history-clear)
    witness="witness-$RANDOM$RANDOM"
    gen_db "$TMP/data"
    printf '<title>Vigie historique</title><p>ok</p>' >"$TMP/site/$witness.html"; serve
    "$BIN" --ready-marker "http://127.0.0.1:$PORT/$witness.html" >"$TMP/out" 2>"$TMP/err" &
    shell=$!
    wait_ready "$shell" "$TMP/out" "$1" || { echo "démarrage en échec" >&2; exit 1; }
    sleep 2
    # Plain assignments, so a grep error fails the scenario (inside echo "$(...)" it would be masked).
    before=$(data_hits "$TMP/data" "$witness"); filler_before=$(data_hits "$TMP/data" filler)
    echo "temoin=$witness avant_effacement=$before entrees_filler_avant=$filler_before"
    python3 -I tools/engine/ui_drive.py history || { echo "pilote en échec" >&2; exit 1; }
    kill "$shell" 2>/dev/null || true; wait "$shell" 2>/dev/null || true
    echo "commande=grep -raFhc $witness \$XDG_DATA_HOME plus LC_ALL=C grep -raPhc <UTF-16LE bytes of $witness> \$XDG_DATA_HOME (sum of both), after \"Tout effacer\" and close"
    after=$(data_hits "$TMP/data" "$witness"); filler_after=$(data_hits "$TMP/data" filler)
    echo "occurrences_apres=$after filler_apres=$filler_after" ;;
  history-perms)
    history_page
    umask 022 # un umask restrictif masquerait un `.mode(0o600)` oublié
    "$BIN" --ready-marker "$HIST_URL" >"$TMP/out" 2>/dev/null &
    shell=$!
    wait_ready "$shell" "$TMP/out" "$1" || { echo "démarrage en échec" >&2; exit 1; }
    sleep 2
    ok=0
    echo "commande=stat -c %a \$XDG_DATA_HOME/vigie \$XDG_DATA_HOME/vigie/history.sqlite"
    v=$(mode_verdict "$(stat -c %a "$TMP/data/vigie")" 700) || ok=1; echo "repertoire $v"
    v=$(mode_verdict "$(stat -c %a "$TMP/data/vigie/history.sqlite")" 600) || ok=1; echo "fichier $v"
    find "$TMP/data" -type f | sed "s|^$TMP/data|\$XDG_DATA_HOME|; s/^/fichier_present=/"
    for f in "$TMP/data/vigie"/*; do echo "mode_$(basename "$f")=$(stat -c %a "$f")"; done
    kill "$shell" 2>/dev/null || true; exit "$ok" ;;
  history-robust)
    history_page
    echo "disque_plein=non mesure (non reproductible sans privilèges : tmpfs/loop)"
    mkdir "$TMP/absent"; run_case absente "$TMP/absent"
    mkdir -p "$TMP/corrupt/vigie"; head -c 4096 /dev/urandom >"$TMP/corrupt/vigie/history.sqlite"; run_case corrompue "$TMP/corrupt"
    mkdir "$TMP/locked"; gen_db "$TMP/locked" 10
    python3 -I -c 'import sqlite3, sys, time; c = sqlite3.connect(sys.argv[1], isolation_level=None); c.execute("BEGIN EXCLUSIVE"); time.sleep(20)' "$TMP/locked/vigie/history.sqlite" &
    locker=$!; sleep 1
    run_case verrouillee_externe "$TMP/locked"
    kill "$locker" 2>/dev/null || true
    mkdir "$TMP/two"; gen_db "$TMP/two" 10
    XDG_DATA_HOME="$TMP/two" "$BIN" --ready-marker "$HIST_URL" >"$TMP/out-a" 2>"$TMP/err-a" &
    first=$!; wait_ready "$first" "$TMP/out-a" first-instance || { echo "première instance en échec" >&2; exit 1; }
    # Titre propre à la seconde page : la première instance affiche déjà « Vigie historique ».
    printf '<title>Vigie seconde</title><p>ok</p>' >"$TMP/site/two.html"
    run_case deuxieme_instance "$TMP/two" two.html "Vigie seconde"
    echo "premiere_instance_vivante=$(proc_alive "$first" && echo oui || echo non) panics_premiere=$(grep -c panicked "$TMP/err-a" || true)"
    kill "$first" 2>/dev/null || true
    if [ "$(id -u)" = 0 ]; then echo "lecture_seule=non mesuré (root ignore 0400/0500)"; else
      mkdir "$TMP/ro"; gen_db "$TMP/ro" 10; chmod 0400 "$TMP/ro/vigie/history.sqlite"; chmod 0500 "$TMP/ro/vigie"
      run_case lecture_seule "$TMP/ro"; chmod 0700 "$TMP/ro/vigie"
    fi ;;
  history-search)
    cargo test --release --locked -p vigie-adapter-sqlite --test history -- --ignored --nocapture search_timing 2>&1 | grep -E 'search over|test result' ;;
  history-record)
    gen_db "$TMP/data"
    echo "commande=$EX record \$XDG_DATA_HOME/vigie/history.sqlite 100 (base de 10 000 entrées)"
    "$EX" record "$TMP/data/vigie/history.sqlite" 100 ;;
  startup)
    printf '<title>Vigie mesure</title><p>ok</p>' >"$TMP/site/index.html"; serve
    out=$("$M" startup --runs 10 -- "$BIN" --ready-marker "http://127.0.0.1:$PORT/")
    echo "$out"; startup_verdict "$out" ;;
  nonet)
    out=$("$M" network --duration 60 -- "$BIN" --ready-marker)
    echo "$out"; network_verdict "$out" ;;
  compact-net)
    # Same method as `typing`; the toggles are proven by the stored appearance (written on each choice), not assumed.
    state="$TMP/driven"
    out=$(VIGIE_DRIVE_OK="$state" "$M" network --duration 30 -- tools/engine/compact_drive.sh 32)
    echo "$out"
    appearance=$(cat "$TMP/config/vigie/appearance.toml" 2>/dev/null || true)
    case $appearance in *'compact = true'*'density = "dense"'*|*'density = "dense"'*'compact = true'*) echo "toggles_stored=yes" ;; *) echo "toggles_stored=no"; exit 1 ;; esac
    network_verdict "$out" ;;
  typing)
    # Frappe 62 s : couvre les 60 s de mesure qui suivent le marqueur.
    state="$TMP/driven"
    out=$(VIGIE_DRIVE_OK="$state" "$M" network --duration 60 -- tools/engine/shell_drive.sh typing 62)
    echo "$out"; drive_verdict "$state" "$out" ;;
  search-unconfigured)
    # XDG_CONFIG_HOME is absolute and empty (exported above): config_path ignores a relative path and would read $HOME/.config.
    state="$TMP/driven"
    out=$(VIGIE_DRIVE_OK="$state" "$M" network --duration 10 -- tools/engine/shell_drive.sh search "recette pâtes")
    echo "$out"; drive_verdict "$state" "$out" ;;
  search-configured)
    # Positive control: same drive as search-unconfigured, but the search template points at a loopback listener. The probe
    # must count >= 1 call and the listener must receive a TLS ClientHello (0x16): otherwise a zero above proves nothing.
    PORT=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
    mkdir "$TMP/config/vigie"
    printf '[search]\ntemplate = "https://127.0.0.1:%s/?q={query}"\n' "$PORT" >"$TMP/config/vigie/config.toml"
    python3 -I tools/engine/tls_listener.py "$PORT" "$TMP/first_byte" >"$TMP/listener.out" &
    poll 5 grep -q LISTENING "$TMP/listener.out" || { echo "listener not started" >&2; exit 1; }
    state="$TMP/driven"
    out=$(VIGIE_DRIVE_OK="$state" "$M" network --duration 10 -- tools/engine/shell_drive.sh search "recette pâtes")
    echo "$out"
    [ -e "$state" ] || { echo "driver failed: no typing" >&2; exit 1; }
    search_control_verdict "$out" "$TMP/first_byte" ;;
  real)
    [ $# -eq 2 ] || { echo "usage: real <url>" >&2; exit 2; }
    provenance Cargo.lock strace -f -e trace=network -s 512 -o TRACE timeout -s INT 60 "$BIN" --ready-marker "$2"
    strace -f -e trace=network -s 512 -o "$TMP/trace" timeout -s INT 60 "$BIN" --ready-marker "$2" >"$TMP/out" 2>/dev/null || true
    grep -qxF VIGIE_SPIKE_READY "$TMP/out" || { echo "page non chargée (pas de marqueur)" >&2; exit 1; }
    python3 -I tools/engine/net_attribution.py "$TMP/trace" ;;
  crash)
    role=${2:-page}
    case "$role" in page|interface) ;; *) echo "usage: crash [page|interface]" >&2; exit 2 ;; esac
    # The page alternates its title, so a frozen title after the kill means the page's web process died.
    printf '<title>Vigie crash</title><script>var t = 0; setInterval(function () { document.title = (t = !t) ? "Vigie crash" : "Vigie crash +"; }, 200);</script>' >"$TMP/site/index.html"; serve
    provenance Cargo.lock "$BIN" --ready-marker "http://127.0.0.1:$PORT/"
    "$BIN" --ready-marker "http://127.0.0.1:$PORT/" >"$TMP/out" 2>"$TMP/err" &
    shell=$!
    wait_ready "$shell" "$TMP/out" crash && { poll 5 python3 -I tools/engine/find_window_title.py "Vigie crash" || poll 5 python3 -I tools/engine/find_window_title.py "Vigie crash +"; } || { echo "démarrage en échec" >&2; exit 1; }
    # The page view is built before the interface view (main.rs: WryPageEngine::new, then WryChrome::new), so the page's
    # web process is the lowest pid and the interface's the highest: the role is known before the kill, not guessed after.
    webs=$(pgrep -P "$shell" -f WebKitWebProcess | sort -n || true)
    web_count=$(grep -c . <<<"$webs" || true)
    [ "$web_count" = 2 ] || { echo "expected 2 web processes under pid $shell, found $web_count" >&2; exit 1; }
    case "$role" in
      page) web=$(head -n1 <<<"$webs") ;;
      interface) web=$(tail -n1 <<<"$webs") ;;
    esac
    echo "web_process_pid=$web web_process_count=$web_count web_process_role=$role"
    kill -9 "$web"; sleep 3
    # Window title after the kill: the last page title or the shell's own title (page_label: tab title, else host, else "Vigie").
    # A failed probe (X window torn down mid-walk) counts as an unreadable sample, it does not stop the scenario.
    expected=("Vigie crash" "Vigie crash +" "127.0.0.1" "Vigie")
    seen=(); title=""
    for _ in $(seq 12); do
      title=""
      for t in "${expected[@]}"; do
        python3 -I tools/engine/find_window_title.py "$t" && { title=$t; break; } || true
      done
      seen+=("$title")
      sleep 0.15
    done
    # shortcut: a running page flips its title every 200 ms, so a live page shows two titles in ~2 s; a dead one shows one.
    # Readable = one of the last 3 samples matched (a single empty sample is tolerated).
    last_title=$(printf '%s\n' "${seen[@]: -3}" | grep . | tail -n1 || true)
    echo "web_process_vivant=$(proc_alive "$web" && echo oui || echo non)"
    echo "shell_state=$(awk '/^State:/ { print $2, $3 }' "/proc/$shell/status" 2>/dev/null || echo absent)"
    echo "web_process_count_after=$(pgrep -P "$shell" -f WebKitWebProcess | grep -c . || true)"
    echo "distinct_titles_after=$(printf '%s\n' "${seen[@]}" | grep . | sort -u | grep -c . || true)"
    echo "title_after=$last_title"
    echo "titre_lisible=$([ -n "$last_title" ] && echo oui || echo non)" ;;
  reload-time)
    printf '<title>Vigie rouge</title><body style="margin:0;background:#f00">' >"$TMP/site/red.html"; serve
    URL="http://127.0.0.1:$PORT/red.html"
    provenance Cargo.lock "$BIN" --ready-marker "$URL"
    # fresh_row <stale>: the interface shows an active row other than <stale>. A probe failure (timeout, X error) is not a row.
    # Each probe spawns python (tens of ms): the figures are upper bounds on purpose, the deadline must cover that latency.
    # A row counts once two reads agree: the first one can be a frame that is still painting (#1034). Both reads happen in one
    # process (probe-stable, 50 ms apart): one python start per sample instead of two.
    fresh_row() { local o; o=$(timeout 3 python3 -I "$here/ui_drive.py" probe-stable 2>/dev/null) && probe_has_row "$o" && [ "$o" != "$1" ] && ROW=$o; }
    two_webs() { [ "$(web_pids "$shell" | grep -c .)" = 2 ]; }
    first=(); reload=()
    for run in $(seq 10); do
      # A fresh profile per run: no data or cache left by the previous run.
      export XDG_DATA_HOME="$TMP/p$run/d" XDG_CACHE_HOME="$TMP/p$run/c"
      t0=$(now_ms)
      "$BIN" --ready-marker "$URL" >"$TMP/out" 2>"$TMP/err" &
      shell=$!
      poll 30 fresh_row "" || { echo "run $run: interface not painted within 30 s (first load)" >&2; exit 1; }
      first+=("$(($(now_ms) - t0))")
      fresh=$ROW
      poll 10 two_webs || { echo "run $run: expected 2 web processes" >&2; exit 1; }
      # The interface is the highest pid (see crash). A killed view leaves its last frame on screen, so the old frame must
      # differ from the new document: the "Clés IA" view is open before the kill (a reload shows the tab list again).
      python3 -I tools/engine/ui_drive.py keys-open >/dev/null || { echo "run $run: keys-open failed" >&2; exit 1; }
      stale=$(timeout 3 python3 -I tools/engine/ui_drive.py probe) || { echo "run $run: probe failed before the kill" >&2; exit 1; }
      [ "$stale" != "$fresh" ] || { echo "run $run: keys view and tab list look the same ($fresh): the reload cannot be told from a stale frame" >&2; exit 1; }
      old=$(web_pids "$shell" | highest_pid)
      t0=$(now_ms)
      kill -9 "$old"
      poll 30 fresh_row "$stale" || { echo "run $run: no new interface within 30 s of the kill (reload)" >&2; exit 1; }
      reload+=("$(($(now_ms) - t0))")
      [ "$ROW" = "$fresh" ] || { echo "run $run: after the reload the row is $ROW, expected the first-load row $fresh" >&2; exit 1; }
      # One kill per shell: MAX_REBUILDS bounds a shell's rebuilds, so runs stay independent.
      stop_case "$shell" "run $run" || { echo "run $run: shell did not end on TERM" >&2; exit 1; }
    done
    for kind in first reload; do
      eval "vals=(\"\${${kind}[@]}\")"
      st=$(stats "${vals[@]}")
      for k in median min max; do
        v=$(sed -n "s/.*$k=\([^ ]*\).*/\1/p" <<<"$st")
        echo "${kind/first/first_load}_ms_$k=$v"
      done
    done
    echo "runs=10" ;;
  disk)
    home="$TMP/home"; mkdir "$home"
    cookie="COOKIE-$RANDOM$RANDOM"; ls_value="LOCALSTORAGE-$RANDOM$RANDOM"
    printf '<title>avant</title><script>document.cookie="k=%s; max-age=3600"; localStorage.setItem("k","%s"); document.title="Vigie stocke";</script>' \
      "$cookie" "$ls_value" >"$TMP/site/index.html"; serve
    env HOME="$home" XDG_CONFIG_HOME="$home/c" XDG_DATA_HOME="$home/d" XDG_CACHE_HOME="$home/ca" XDG_STATE_HOME="$home/s" \
      "$BIN" --ready-marker "http://127.0.0.1:$PORT/" >"$TMP/out" 2>/dev/null &
    shell=$!
    wait_ready "$shell" "$TMP/out" storage && poll 5 python3 -I tools/engine/find_window_title.py "Vigie stocke" || { echo "page non exécutée" >&2; exit 1; }
    sleep 3; kill "$shell"; wait "$shell" 2>/dev/null || true; sleep 1
    echo "env_command=HOME=\$tmp XDG_{CONFIG,DATA,CACHE,STATE}_HOME=\$tmp/… $BIN --ready-marker http://127.0.0.1:PORT/ puis kill (SIGTERM)"
    echo "fichiers_crees=$(find "$home" -type f | wc -l)"
    find "$home" -type f | sed "s|^$home|\$HOME|; s/^/fichier=/"
    # Plain assignments: a grep error must fail the scenario (inside echo "$(...)" it would be masked).
    cookie_hits=$(count_text_files "$home" "$cookie"); ls_hits=$(count_text_files "$home" "$ls_value")
    echo "cookie_en_clair=$cookie_hits"
    echo "localstorage_en_clair=$ls_hits" ;;
  switch)
    start_ui
    echo "driver_command=python3 -I tools/engine/ui_drive.py switch 10 20"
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
    if [ "${SEED_COMPACT:-}" = 1 ]; then
      # The driver clicks the chrome, which starts concealed in compact mode: one tab only, nothing to open.
      [ "$3" = 1 ] || { echo "SEED_COMPACT=1 supports --tabs 1 only" >&2; exit 2; }
    else
      echo "driver_command=python3 -I tools/engine/ui_drive.py open $3"
      python3 -I tools/engine/ui_drive.py open "$3" >/dev/null || { echo "pilotage XTest en échec" >&2; exit 1; }
    fi
    echo "onglets=$3"
    echo "memory $(rss_settled "$SHELL_PID")"
    echo "processus_total=$(descendants "$SHELL_PID" | wc -l)"
    echo "webkitwebprocess=$(for p in $(descendants "$SHELL_PID"); do cat /proc/$p/comm 2>/dev/null; done | grep -c '^WebKitWebProces')"
    kill "$SHELL_PID" 2>/dev/null || true ;;
  iframes)
    probe="$TMP/probe.txt"; echo FILE-PROBE >"$probe"
    printf '<script>parent.postMessage("http","*")</script>' >"$TMP/site/child.html"
    serve
    cat >"$TMP/site/index.html" <<HTML
<title>iframes:</title><script>
var seen = [];
addEventListener("message", function (e) { seen.push(e.data); seen.sort(); document.title = "iframes:" + seen.join(","); });
</script>
<iframe src="http://127.0.0.1:$PORT/child.html"></iframe>
<iframe src="data:text/html,%3Cscript%3Eparent.postMessage('data','*')%3C/script%3E"></iframe>
<iframe src="file:///etc/passwd"></iframe>
<iframe src="file://$probe"></iframe>
HTML
    echo "env_command=strace -f -e trace=openat -o TRACE $BIN --ready-marker http://127.0.0.1:$PORT/ (page avec 4 iframes : http témoin, data:, file:///etc/passwd, file://sonde)"
    strace -I1 --kill-on-exit -f -e trace=openat -o "$TMP/trace" "$BIN" --ready-marker "http://127.0.0.1:$PORT/" >"$TMP/out" 2>/dev/null &
    shell=$!
    wait_ready "$shell" "$TMP/out" "$1" || { echo "démarrage en échec" >&2; exit 1; }
    sleep 5
    for t in "iframes:http" "iframes:data,http"; do
      echo "titre_$t=$(python3 -I tools/engine/find_window_title.py "$t" && echo present || echo absent)"
    done
    kill "$shell" 2>/dev/null || true; sleep 1
    echo "sonde_file_ouverte=$(grep -c "$probe" "$TMP/trace" || true)" ;;
  *) echo "scénario inconnu : $1" >&2; exit 2 ;;
esac
