#!/usr/bin/env bash
# Test de net_attribution.py sur des lignes strace 6.13 réelles (strace -f -e trace=network -s 512).
set -uo pipefail
cd "$(dirname "$0")"
fail() { echo "FAIL: $*" >&2; exit 1; }
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT

# Réponse DNS UDP : requête `example.org`, 2 réponses (A 93.184.216.34, AAAA 2001:db8::1) et `other.example`
# sur la même IP A 93.184.216.34 ; adresses en notation strace.
dns() { # <nom octal-échappé> <rdata octal-échappé> <type 1|28> <rdlen>
  printf '12345 recvfrom(5, "\\0\\1\\201\\200\\0\\1\\0\\1\\0\\0\\0\\0%s\\0\\0%s\\0\\1\\300\\f\\0%s\\0\\1\\0\\0\\0<\\0%s%s", 2048, 0, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("192.168.1.1")}, [16]) = 60\n' \
    "$1" "\\$(printf '%o' "$3")" "\\$(printf '%o' "$3")" "\\$(printf '%o' "$4")" "$2"
}
a_ex='\7example\3org'; a_ot='\5other\7example'
{
  dns "$a_ex" '\135\270\330\42' 1 4
  dns "$a_ex" '\40\1\r\270\0\0\0\0\0\0\0\0\0\0\0\1' 28 16
  dns "$a_ot" '\135\270\330\42' 1 4
  # connect IPv4, IPv6 (forme strace 6.13), IPv6 en échec, port 0, boucle locale, résolveur du système
  echo '12346 connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("93.184.216.34")}, 16) = 0'
  echo '12346 connect(4, {sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2001:db8::1", &sin6_addr), sin6_scope_id=0}, 28) = -1 ENETUNREACH (Network is unreachable)'
  echo '12346 connect(6, {sa_family=AF_INET6, sin6_port=htons(0), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2001:db8::1", &sin6_addr), sin6_scope_id=0}, 28) = 0'
  echo '12346 connect(7, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.11")}, 16) = 0'
  echo '12346 connect(8, {sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "::1", &sin6_addr), sin6_scope_id=0}, 28) = 0'
  # UDP sans connect : sendto, sendmsg, sendmmsg
  echo '12347 sendto(9, "\0\0", 2, MSG_NOSIGNAL, {sa_family=AF_INET, sin_port=htons(3478), sin_addr=inet_addr("198.51.100.7")}, 16) = 2'
  echo '12347 sendmsg(9, {msg_name={sa_family=AF_INET6, sin6_port=htons(5353), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "ff02::fb", &sin6_addr), sin6_scope_id=0}, msg_namelen=28, msg_iov=[{iov_base="\0", iov_len=1}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, 0) = 1'
  echo '12347 sendmmsg(9, [{msg_hdr={msg_name={sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("203.0.113.9")}, msg_namelen=16}, msg_len=1}], 1, 0) = 1'
  # strace -f split answer (resumed line), symbolic flags, and the same name answered twice for one IP
  printf '12348 recvfrom(5, <unfinished ...>\n'
  printf '12348 <... recvfrom resumed>"\\0\\1\\201\\200\\0\\1\\0\\1\\0\\0\\0\\0\\7resumed\\3net\\0\\0\\1\\0\\1\\300\\f\\0\\1\\0\\1\\0\\0\\0<\\0\\4\\300\\0\\2\\1", 2048, MSG_DONTWAIT, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("192.168.1.1")}, [16]) = 60\n'
  echo '12348 connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("192.0.2.1")}, 16) = 0'
  dns '\4twin\3org' '\300\0\2\2' 1 4
  dns '\4twin\3org' '\300\0\2\2' 1 4
  echo '12349 connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("192.0.2.2")}, 16) = 0'
  # DNS answer with QDCOUNT=0 (no question, one A record): no name to attach, must not crash the report
  printf '12350 recvfrom(5, "\\0\\1\\201\\200\\0\\0\\0\\1\\0\\0\\0\\0\\0\\0\\1\\0\\1\\0\\0\\0<\\0\\4\\300\\0\\2\\3", 2048, 0, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("192.168.1.1")}, [16]) = 27\n'
  echo '12350 connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("192.0.2.3")}, 16) = 0'
  # QDCOUNT=0 but the answer's owner name is `noq.example`: the destination is attributed to it
  printf '12351 recvfrom(5, "\\0\\1\\201\\200\\0\\0\\0\\1\\0\\0\\0\\0\\3noq\\7example\\0\\0\\1\\0\\1\\0\\0\\0<\\0\\4\\300\\0\\2\\4", 2048, 0, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("192.168.1.1")}, [16]) = 40\n'
  echo '12351 connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("192.0.2.4")}, 16) = 0'
} >"$tmp/trace"

out="$(python3 -I net_attribution.py "$tmp/trace")" || fail "exécution"
want() { grep -qxF "$1" <<<"$out" || { echo "$out" >&2; fail "absent : $1"; }; }
want 'dest=93.184.216.34:443 example.org other.example'
want 'dest=[2001:db8::1]:443 example.org'
want 'dest=198.51.100.7:3478 NON-RATTACHEE'
want 'dest=[ff02::fb]:5353 NON-RATTACHEE'
want 'dest=203.0.113.9:443 NON-RATTACHEE'
want 'dest=192.0.2.1:443 resumed.net'
want 'dest=192.0.2.2:443 twin.org'
want 'dest=192.0.2.3:443 NON-RATTACHEE'
want 'dest=192.0.2.4:443 noq.example'
[ "$(wc -l <<<"$out")" -eq 9 ] || { echo "$out" >&2; fail "expected 9 destinations (port 0 and loopback excluded)"; }
echo OK
