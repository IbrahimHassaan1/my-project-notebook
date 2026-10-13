"""Dev server for the Inkfinity web demo.

`python -m http.server` sends no `Cache-Control`, so browsers apply heuristic
caching: after a rebuild (`demo.js`, `styles.css`, `demo.wasm`) a reload can
still show the previous UI — or even run the previous wasm. This server sends
`Cache-Control: no-store` on every response, so each reload serves exactly
what is on disk.

Usage (serves this directory on all interfaces for tablet testing):

    python apps/web/serve.py 8090
"""

import sys
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class NoStoreHandler(SimpleHTTPRequestHandler):
    """Static file handler that forbids browser caching."""

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8090
    root = Path(__file__).resolve().parent
    handler = partial(NoStoreHandler, directory=str(root))
    with ThreadingHTTPServer(("0.0.0.0", port), handler) as httpd:
        print(f"serving {root} on http://0.0.0.0:{port}/ (no-store)")
        httpd.serve_forever()


if __name__ == "__main__":
    main()
