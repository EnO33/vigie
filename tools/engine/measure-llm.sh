#!/usr/bin/env bash
# Network measurements of the AI send path (epic #230, story #243): docs/knowledge/moteur/vigie-shell-mesures.md §11.
#   measure-llm.sh network   M1 startup + 60 s idle with 3 keys stored, M2 one --ai-send per provider, M4 HTTPS_PROXY, M9 no key
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, gnome-keyring-daemon, secret-tool, busctl,
# strace, python3, getent. Run from anywhere. Every row prints its command, raw values and a verdict
# (PASS, FAIL, or NOT-VERIFIED when the send never reached the point the row is about).
# Sourced by measure-llm_test.sh: only the helpers below run then.

# Parsing helpers (strace 6.13 lines: IPv4 is `sin_addr=inet_addr("IP")`, IPv6 is `inet_pton(AF_INET6, "IP", &sin6_addr)`).
# inet_connects <strace> : `ip:port` of every AF_INET/AF_INET6 connect, counted.
inet_connects() {
  { grep 'connect(' "$1" | grep -E 'AF_INET6?' \
    | sed -E 's/.*sin6?_port=htons\(([0-9]+)\).*(inet_addr\("|inet_pton\(AF_INET6, ")([^"]+)".*/\3:\1/' | sort | uniq -c; } || true
}
# remote_connects <strace> : connect lines to anything but the resolver (port 53), route probes (port 0) and the loopback.
remote_connects() {
  { grep 'connect(' "$1" | grep -E 'AF_INET6?' | grep -v 'htons(53)\|htons(0)' | grep -v 'inet_addr("127\.\|"::1"'; } || true
}
# count_lines : number of non-empty lines on stdin.
count_lines() { grep -c . || true; }
# foreign_connects <strace> <allowed ips…> : remote connects to an IP outside the allowed list.
foreign_connects() {
  local f=$1 ip lines; shift
  lines=$(remote_connects "$f")
  for ip in "$@"; do lines=$(printf '%s\n' "$lines" | grep -vF "\"$ip\"" || true); done
  printf '%s\n' "$lines" | count_lines
}
non443() { remote_connects "$1" | { grep -vc 'htons(443)' || true; }; }
# provider_hits <strace> <ips…> : connects to one of the IPs.
provider_hits() {
  local f=$1 ip n=0; shift
  for ip in "$@"; do n=$((n + $(grep 'connect(' "$f" | grep -cF "\"$ip\"" || true))); done
  echo "$n"
}
# dns_hits <strace> : DNS queries naming a provider. glibc connect()s the UDP socket to the resolver, then sends with no
# address, so match the wire label (length byte, then the name) instead of `htons(53)`. A D-Bus `\0openai\0` has a zero byte
# before the name and does not match; strace prints the length bytes 7 and 9 as `\a` and `\t`.
dns_hits() { { grep -E 'sendto|sendmsg|sendmmsg' "$1" | grep -cE '\\([1-9][0-9]*|a|t)(openai|anthropic|mistral)\\'; } || true; }
# category <stderr file> : last `ai-send:` line.
category() { { grep -a 'ai-send:' "$1" | tail -1; } || true; }

# verdict <ok 0|1> <reached 0|1> : a measured violation is FAIL whatever `reached` says; PASS needs the send to have
# reached what the row is about.
verdict() { if [ "$1" != 1 ]; then echo FAIL; elif [ "$2" != 1 ]; then echo NOT-VERIFIED; else echo PASS; fi; }

[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/measure-llm.sh"
BIN="$ROOT/target/release/vigie-shell"
FAKE="python3 -I $ROOT/tools/engine/fake_llm_server.py"
PASSWORD=throwaway-password
host_of() { case $1 in mistral) echo api.mistral.ai ;; *) echo "api.$1.com" ;; esac; }
host_ips() { { getent ahosts "$1" || true; } | awk '{ print $1 }' | sort -u | tr '\n' ' '; }
usage() { echo "usage: $0 network" >&2; exit 2; }

if [ "${1:-}" != --inner ]; then
  [ "${1:-}" = network ] || usage
  [ -x "$BIN" ] || { echo "missing $BIN: cargo build --release -p vigie-shell" >&2; exit 1; }
  exec xvfb-run -a dbus-run-session -- "$SELF" --inner "$@"
fi
shift
source tools/engine/measure-shell.sh
T=$(mktemp -d)
# Only the daemons started after this point: on a desktop the user's own keyring must survive.
PRE_PIDS=" $({ pgrep -u "$(id -u)" -x 'gnome-keyring-d|gcr-prompter' || true; } | tr '\n' ' ') "
cleanup() {
  [ -z "${KEEP:-}" ] || cp -r "$T" "$KEEP"
  local p
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  for p in $(pgrep -u "$(id -u)" -x 'gnome-keyring-d|gcr-prompter' || true); do
    case "$PRE_PIDS" in *" $p "*) ;; *) kill "$p" 2>/dev/null || true ;; esac
  done
  rm -rf "$T"
}
trap cleanup EXIT
mkdir -p "$T"/{home,data,config,run}; chmod 700 "$T/run"
export HOME="$T/home" XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" XDG_RUNTIME_DIR="$T/run"
LOGIN=/org/freedesktop/secrets/collection/login
locked() { busctl --user get-property org.freedesktop.secrets $LOGIN org.freedesktop.Secret.Collection Locked 2>/dev/null; }

printf '%s' "$PASSWORD" | gnome-keyring-daemon --unlock --components=secrets >/dev/null
for _ in $(seq 50); do [ "$(locked)" = "b false" ] && break; sleep 0.1; done
[ "$(locked)" = "b false" ] || { echo "setup failed: login collection still locked" >&2; exit 1; }
store3() { local p; for p in anthropic openai mistral; do printf 'sk-vigie-seed-%s' "$p" | secret-tool store --label="vigie $p" service vigie username "$p"; done; }
clear3() { local p; for p in anthropic openai mistral; do secret-tool clear service vigie username "$p" || true; done; }
mkdir -p "$XDG_CONFIG_HOME/vigie"
cat >"$XDG_CONFIG_HOME/vigie/config.toml" <<'TOML'
[ai.anthropic]
model = "claude-measure"
[ai.openai]
model = "gpt-measure"
[ai.mistral]
model = "mistral-measure"
[ai.ollama]
model = "llama-measure"
endpoint = "http://127.0.0.1:11434"
TOML
# start_fake <name> <args…> : starts the fake, fails unless it printed READY (a port already taken means a foreign listener).
start_fake() {
  local name=$1 i; shift
  $FAKE "$@" >"$T/$name.out" 2>"$T/$name.err" &
  for i in $(seq 50); do grep -q READY "$T/$name.out" && return 0; sleep 0.1; done
  echo "fake $name not ready (port taken?): $(cat "$T/$name.err")" >&2
  return 1
}
STRACE=(strace -f -qq -s 256 -e trace=connect,sendto,sendmsg,sendmmsg)
provenance Cargo.lock "$0" network
ALL_IPS=$(for p in anthropic openai mistral; do host_ips "$(host_of "$p")"; done)
echo "provider_ips=$ALL_IPS"

echo "=== M1 startup + 60 s idle (no AI action: the GUI has no send path), 3 keys stored, [ai.*] filled in"
store3
echo "command=${STRACE[*]} -o m1.strace $BIN --ready-marker (60 s)"
"${STRACE[@]}" -o "$T/m1.strace" timeout 60 "$BIN" --ready-marker >"$T/m1.out" 2>&1 || true
ready=0; grep -qxF VIGIE_SPIKE_READY "$T/m1.out" && ready=1
echo "inet_connects:"; inet_connects "$T/m1.strace"
h=$(provider_hits "$T/m1.strace" $ALL_IPS); d=$(dns_hits "$T/m1.strace")
echo "M1 ready=$ready provider_ip_connects=$h dns_lookups_naming_a_provider=$d verdict=$(verdict "$([ "$h$d" = 00 ] && echo 1 || echo 0)" "$ready")"

start_fake ollama ollama 11434
echo "=== M2 one --ai-send per provider (stdin: hello), under timeout 30"
for p in anthropic openai mistral ollama; do
  rc=0
  echo hello | "${STRACE[@]}" -o "$T/m2-$p.strace" timeout 30 "$BIN" --ai-send "$p" >"$T/m2-$p.out" 2>"$T/m2-$p.err" || rc=$?
  cat=$(category "$T/m2-$p.err")
  echo "--- $p rc=$rc category=$cat stdout_bytes=$(wc -c <"$T/m2-$p.out")"
  inet_connects "$T/m2-$p.strace"
  echo "dns_lookups_naming_a_provider=$(dns_hits "$T/m2-$p.strace")"
  if [ "$p" = ollama ]; then
    allowed=(); reached=$([ "$rc" = 0 ] && [ -s "$T/m2-$p.out" ] && echo 1 || echo 0)
  else
    allowed=($(host_ips "$(host_of "$p")"))
    # only a provider answer proves the request left the machine (KeyMissing, Keychain, Settings fail before any I/O)
    reached=$({ grep -q 'Provider(' <<<"$cat" && ! grep -q 'Unreachable\|Interrupted' <<<"$cat"; } && echo 1 || echo 0)
  fi
  f=$(foreign_connects "$T/m2-$p.strace" ${allowed[@]+"${allowed[@]}"})
  echo "M2[$p] connects_outside_{its host, loopback, DNS}=$f verdict=$(verdict "$([ "$f" = 0 ] && echo 1 || echo 0)" "$reached")"
done

echo "=== M4 HTTPS_PROXY=http://127.0.0.1:18080 (proxy logs the first line of what it receives)"
: >"$T/proxy.log"
start_fake proxy proxy 18080 "$T/proxy.log"
sent=0
for p in anthropic openai mistral; do
  rc=0
  echo hello | HTTPS_PROXY=http://127.0.0.1:18080 "${STRACE[@]}" -o "$T/m4-$p.strace" timeout 30 "$BIN" --ai-send "$p" >/dev/null 2>"$T/m4-$p.err" || rc=$?
  echo "--- $p rc=$rc category=$(category "$T/m4-$p.err")"
  inet_connects "$T/m4-$p.strace"
  [ "$(remote_connects "$T/m4-$p.strace" | count_lines)" -gt 0 ] && sent=$((sent + 1))
done
echo "proxy_saw:"; sort "$T/proxy.log" | uniq -c
proxied=$(wc -l <"$T/proxy.log")
off443=$(for p in anthropic openai mistral; do non443 "$T/m4-$p.strace"; done | awk '{ s += $1 } END { print s + 0 }')
echo "M4 sends_reaching_the_network=$sent/3 proxy_connections=$proxied remote_connects_not_on_port_443=$off443 verdict=$(verdict "$([ "$proxied$off443" = 00 ] && echo 1 || echo 0)" "$([ "$sent" = 3 ] && echo 1 || echo 0)") (the adapter ignores HTTPS_PROXY by design, http.rs)"

echo "=== M9 --ai-send openai, no key stored"
clear3
echo hello | "${STRACE[@]}" -o "$T/m9.strace" timeout 30 "$BIN" --ai-send openai >/dev/null 2>"$T/m9.err" || true
cat=$(category "$T/m9.err")
echo "category=$cat"
echo "inet_connects:"; inet_connects "$T/m9.strace"
n=$(grep 'connect(' "$T/m9.strace" | grep -cE 'AF_INET6?' || true)
echo "M9 inet_connects=$n verdict=$(verdict "$([ "$n" = 0 ] && echo 1 || echo 0)" "$(grep -q KeyMissing <<<"$cat" && echo 1 || echo 0)")"
