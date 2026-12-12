"""Loopback listener for the search-configured control: tls_listener.py PORT OUT.

Writes the first byte received on the first connection that sends one to OUT (raw, once), then keeps serving until killed.
"""
import socket
import sys


def main():
    port, out = int(sys.argv[1]), sys.argv[2]
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", port))
    srv.listen(8)
    print("LISTENING", flush=True)
    recorded = False
    while True:
        conn, _ = srv.accept()
        conn.settimeout(5)
        try:
            b = conn.recv(1)
        except OSError:
            b = b""
        if b and not recorded:
            with open(out, "wb") as f:
                f.write(b)
            recorded = True
        conn.close()


main()
