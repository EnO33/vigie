"""Loopback fake for the LLM measurements (epic #230, story #243). Never a real provider.
  fake_llm_server.py ollama <port>   POST /api/chat -> a two-line NDJSON answer ending with done:true
  fake_llm_server.py proxy <port> <log>   accepts, logs the first request line, answers 502 and closes
Prints READY once listening; one line per connection on stderr."""
import socketserver
import sys
from http.server import BaseHTTPRequestHandler

mode, port = sys.argv[1], int(sys.argv[2])


class Chat(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length", 0)))
        self.send_response(200)
        self.send_header("content-type", "application/x-ndjson")
        self.end_headers()
        self.wfile.write(b'{"message":{"content":"fake "},"done":false}\n')
        self.wfile.write(b'{"message":{"content":"answer"},"done":true,"done_reason":"stop"}\n')

    def log_message(self, *args):
        print("fake-ollama request", file=sys.stderr, flush=True)


class Proxy(socketserver.StreamRequestHandler):
    def handle(self):
        first = self.rfile.readline(512).decode("latin-1").rstrip()
        with open(sys.argv[3], "a") as log:
            log.write(first + "\n")
        self.wfile.write(b"HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\n\r\n")


socketserver.TCPServer.allow_reuse_address = True
server = (
    socketserver.TCPServer(("127.0.0.1", port), Proxy)
    if mode == "proxy"
    else socketserver.TCPServer(("127.0.0.1", port), Chat)
)
print("READY", flush=True)
server.serve_forever()
