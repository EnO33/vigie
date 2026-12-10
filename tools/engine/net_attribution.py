"""Rattache chaque destination réseau d'une trace `strace -f -e trace=network -s 512` à un nom d'hôte.

Usage : net_attribution.py TRACE. Méthode : les réponses DNS lues par `recvfrom` (UDP, port 53)
donnent IP → nom demandé ; chaque `connect`/`sendto`/`sendmsg`/`sendmmsg` AF_INET/AF_INET6 vers un port non nul (port 0 = sondage
de route par getaddrinfo, aucun paquet) hors boucle locale est alors rattaché à ce nom.
Sortie : `dest=IP:PORT nom` ou `dest=IP:PORT NON-RATTACHEE`. Limite : -s 512 tronque une réponse
trop longue ; une réponse tronquée donne des destinations non rattachées, à examiner à la main.
"""

import ast
import ipaddress
import re
import sys

# Also the second half of a call split by `strace -f` (`<... recvfrom resumed>"..."`); flags are numeric or symbolic.
RECV = re.compile(r'(?:recvfrom\(\d+, |<\.\.\. recvfrom resumed>)("(?:[^"\\]|\\.)*")(\.\.\.)?, \d+, [\w|]+, \{sa_family=AF_INET6?, sin6?_port=htons\(53\)')
SEND = re.compile(r"^\d+ +(?:connect|sendto|sendmsg|sendmmsg)\(")
# Adresse inet d'une trace strace 6.13 : `sin_addr=inet_addr("IP")` ou `inet_pton(AF_INET6, "IP", &sin6_addr)`.
ADDR = re.compile(
    r'sa_family=AF_INET6?, sin6?_port=htons\((\d+)\)(?:, sin6_flowinfo=htonl\(\d+\))?, '
    r'(?:sin_addr=inet_addr\("([^"]+)"\)|inet_pton\(AF_INET6, "([^"]+)", &sin6_addr\))'
)


def read_name(msg, pos):
    labels = []
    jumped_end = None
    for _ in range(128):
        n = msg[pos]
        if n == 0:
            return ".".join(labels), (jumped_end if jumped_end is not None else pos + 1)
        if n & 0xC0 == 0xC0:
            if jumped_end is None:
                jumped_end = pos + 2
            pos = ((n & 0x3F) << 8) | msg[pos + 1]
            continue
        labels.append(msg[pos + 1 : pos + 1 + n].decode("ascii", "replace"))
        pos += 1 + n
    raise ValueError("nom DNS trop long")


def answers(msg):
    """(nom demandé, [(adresse, nom propriétaire)]) d'une réponse DNS ; lève si le message est tronqué."""
    qd, an = int.from_bytes(msg[4:6], "big"), int.from_bytes(msg[6:8], "big")
    pos, qname = 12, None
    for _ in range(qd):
        name, pos = read_name(msg, pos)
        qname = qname or name
        pos += 4
    ips = []
    for _ in range(an):
        owner, pos = read_name(msg, pos)
        rtype = int.from_bytes(msg[pos : pos + 2], "big")
        rdlen = int.from_bytes(msg[pos + 8 : pos + 10], "big")
        rdata = msg[pos + 10 : pos + 10 + rdlen]
        if rtype in (1, 28) and len(rdata) == rdlen:
            ips.append((str(ipaddress.ip_address(rdata)), owner))
        pos += 10 + rdlen
    return qname, ips


def main(path):
    names, dests = {}, set()
    with open(path, errors="replace") as trace:
        for line in trace:
            m = RECV.search(line)
            if m and not m.group(2):
                try:
                    qname, ips = answers(ast.literal_eval("b" + m.group(1)))
                except (ValueError, IndexError, SyntaxError):
                    continue
                for ip, owner in ips:
                    name = qname or owner  # QDCOUNT=0: fall back to the record's owner name
                    if name:
                        names.setdefault(ip, {})[name] = None
                continue
            if not SEND.match(line):
                continue
            for m in ADDR.finditer(line):
                port, ip = m.group(1), m.group(2) or m.group(3)
                if port != "0" and not ipaddress.ip_address(ip).is_loopback:
                    dests.add((ip, port))
    for ip, port in sorted(dests):
        host = f"[{ip}]" if ":" in ip else ip
        print(f"dest={host}:{port} {' '.join(names.get(ip, ['NON-RATTACHEE']))}")


main(sys.argv[1])
