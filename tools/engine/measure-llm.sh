#!/usr/bin/env bash
# Network measurements of the AI send path (epic #230, story #243): docs/knowledge/moteur/vigie-shell-mesures.md §11.
#   measure-llm.sh network   M1 startup + 60 s with 3 keys stored, M2 one --ai-send per provider, M4 HTTPS_PROXY, M9 no key
# Requirements: cargo build --release -p vigie-shell; xvfb-run, dbus-run-session, gnome-keyring-daemon, secret-tool, busctl,
# strace, python3, getent. Run from anywhere. Every row prints its command, raw values and a verdict.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
SELF="$ROOT/tools/engine/measure-llm.sh"
BIN="$ROOT/target/release/vigie-shell"
FAKE="python3 -I $ROOT/tools/engine/fake_llm_server.py"
HOSTS="api.anthropic.com api.openai.com api.mistral.ai"
PASSWORD=throwaway-password
source tools/engine/measure-shell.sh

usage() { echo "usage: $0 network" >&2; exit 2; }

if [ "${1:-}" != --inner ]; then
  [ "${1:-}" = network ] || usage
  exec xvfb-run -a dbus-run-session -- "$SELF" --inner "$@"
fi
shift
T=$(mktemp -d)
cleanup() {
  [ -z "${KEEP:-}" ] || cp -r "$T" "$KEEP"
  for p in $(jobs -p); do kill "$p" 2>/dev/null || true; done
  pkill -u "$(id -u)" -x 'gnome-keyring-d|gcr-prompter' 2>/dev/null || true
  rm -rf "$T"
}
trap cleanup EXIT
mkdir -p "$T"/{home,data,config,run}; chmod 700 "$T/run"
export HOME="$T/home" XDG_DATA_HOME="$T/data" XDG_CONFIG_HOME="$T/config" XDG_RUNTIME_DIR="$T/run"

printf '%s' "$PASSWORD" | gnome-keyring-daemon --unlock --components=secrets >/dev/null
for _ in $(seq 50); do
  [ "$(busctl --user get-property org.freedesktop.secrets /org/freedesktop/secrets/collection/login org.freedesktop.Secret.Collection Locked 2>/dev/null)" = "b false" ] && break
  sleep 0.1
done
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

IPS=$(for h in $HOSTS; do getent ahosts "$h" | awk '{ print $1 }'; done | sort -u | tr '\n' ' ')
echo "provider_ips=$IPS"
# provider_hits <strace file> : connects to a provider IP, and DNS payloads naming a provider host.
provider_hits() {
  local n=0 ip
  for ip in $IPS; do n=$((n + $(grep -c "connect(.*\"$ip\"" "$1" || true))); done
  echo "$n"
}
host_ips() { getent ahosts "$1" | awk '{ print $1 }' | sort -u | tr '\n' ' '; }
# foreign_connects <strace> <allowed ips…> : AF_INET connects to anything but the resolver (port 53), the loopback and the allowed IPs.
foreign_connects() {
  local f=$1 ip; shift
  local lines; lines=$(grep 'connect(' "$f" | grep AF_INET | grep -v 'htons(53)\|htons(0)' | grep -v 'inet_addr("127\.' || true) # port 0: getaddrinfo route probes
  for ip in "$@"; do lines=$(printf '%s\n' "$lines" | grep -v "\"$ip\"" || true); done
  printf '%s\n' "$lines" | grep -c . || true
}
non443() { grep 'connect(' "$1" | grep AF_INET | grep -v 'htons(53)\|htons(0)' | grep -v 'inet_addr("127\.' | grep -vc 'htons(443)' || true; }
dns_hits() { grep -cE 'openai|anthropic|mistral' <(grep -E 'sendto|sendmsg|sendmmsg' "$1") || true; }
inet_connects() { grep 'connect(' "$1" | grep -E 'AF_INET6?' | sed -E 's/.*sin6?_port=htons\(([0-9]+)\).*inet_(pton|addr)\(AF_INET6?, "([^"]+)".*/\3:\1/' | sort | uniq -c || true; }
STRACE=(strace -f -qq -s 256 -e trace=connect,sendto,sendmsg,sendmmsg)

echo "=== M1 startup + 60 s, 3 keys stored, [ai.*] filled in"
store3
echo "command=${STRACE[*]} -o m1.strace $BIN --ready-marker (60 s)"
"${STRACE[@]}" -o "$T/m1.strace" timeout 60 "$BIN" --ready-marker >/dev/null 2>&1 || true
echo "inet_connects:"; inet_connects "$T/m1.strace"
echo "M1 provider_ip_connects=$(provider_hits "$T/m1.strace") dns_lookups_naming_a_provider=$(dns_hits "$T/m1.strace") verdict=$([ "$(provider_hits "$T/m1.strace")$(dns_hits "$T/m1.strace")" = 00 ] && echo PASS || echo FAIL)"

$FAKE ollama 11434 >"$T/fake.out" 2>"$T/fake.err" & 
for _ in $(seq 50); do grep -q READY "$T/fake.out" && break; sleep 0.1; done
echo "=== M2 one --ai-send per provider (stdin: hello), under timeout 30"
for p in anthropic openai mistral ollama; do
  rc=0
  echo hello | "${STRACE[@]}" -o "$T/m2-$p.strace" timeout 30 "$BIN" --ai-send "$p" >"$T/m2-$p.out" 2>"$T/m2-$p.err" || rc=$?
  echo "--- $p rc=$rc category=$(grep -a 'ai-send:' "$T/m2-$p.err" | tail -1 || true) stdout_bytes=$(wc -c <"$T/m2-$p.out")"
  inet_connects "$T/m2-$p.strace"
  echo "dns_lookups_naming_a_provider=$(dns_hits "$T/m2-$p.strace")"
  case $p in
    ollama) allowed=() ;;
    *) h=api.$p.$([ "$p" = mistral ] && echo ai || echo com); allowed=($(host_ips "$h") $(host_ips "$h")) ;;
  esac
  # shellcheck disable=SC2068
  f=$(foreign_connects "$T/m2-$p.strace" ${allowed[@]+"${allowed[@]}"})
  echo "M2[$p] connects_outside_{its host, loopback, DNS}=$f verdict=$([ "$f" = 0 ] && echo PASS || echo FAIL)"
done

echo "=== M4 HTTPS_PROXY=http://127.0.0.1:18080 (proxy logs the first line of what it receives)"
$FAKE proxy 18080 "$T/proxy.log" >"$T/proxy.out" 2>&1 &
for _ in $(seq 50); do grep -q READY "$T/proxy.out" && break; sleep 0.1; done
: >"$T/proxy.log"
for p in anthropic openai mistral; do
  rc=0
  echo hello | HTTPS_PROXY=http://127.0.0.1:18080 "${STRACE[@]}" -o "$T/m4-$p.strace" timeout 30 "$BIN" --ai-send "$p" >/dev/null 2>"$T/m4-$p.err" || rc=$?
  echo "--- $p rc=$rc category=$(grep -a 'ai-send:' "$T/m4-$p.err" | tail -1 || true)"
  inet_connects "$T/m4-$p.strace"
done
echo "proxy_saw:"; sort "$T/proxy.log" | uniq -c
proxied=$(wc -l <"$T/proxy.log")
off443=$(for p in anthropic openai mistral; do non443 "$T/m4-$p.strace"; done | awk '{ s += $1 } END { print s + 0 }')
echo "M4 proxy_connections=$proxied remote_connects_not_on_port_443=$off443 verdict=$([ "$proxied$off443" = 00 ] && echo PASS || echo FAIL) (the adapter ignores HTTPS_PROXY by design, http.rs)"

echo "=== M9 --ai-send openai, no key stored"
clear3
echo hello | "${STRACE[@]}" -o "$T/m9.strace" timeout 30 "$BIN" --ai-send openai >/dev/null 2>"$T/m9.err" || true
echo "category=$(grep -a 'ai-send:' "$T/m9.err" | tail -1 || true)"
echo "inet_connects:"; inet_connects "$T/m9.strace"
n=$(grep 'connect(' "$T/m9.strace" | grep -cE 'AF_INET6?' || true)
echo "M9 inet_connects=$n verdict=$([ "$n" = 0 ] && echo PASS || echo FAIL)"
