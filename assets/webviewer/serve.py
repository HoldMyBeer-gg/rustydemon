#!/usr/bin/env python3
"""Serve this folder's model viewer on loopback and open it in a browser.

A browser will not let a page opened from a file:// path fetch the .glb
beside it, so the viewer needs a server. This one binds to 127.0.0.1 on a
free port, serves only the files in this folder, and opens the page. Stop
it with Ctrl-C.

It serves the folder it sits in, whatever the working directory, and it
refuses any request path that resolves outside that folder.
"""
import http.server
import os
import sys
import webbrowser
from functools import partial

ROOT = os.path.dirname(os.path.abspath(__file__))


class Handler(http.server.SimpleHTTPRequestHandler):
    def translate_path(self, path):
        # SimpleHTTPRequestHandler already strips "..", but prove the
        # resolved file is inside ROOT before serving it, so a symlink or
        # an odd path can never hand out a file from elsewhere.
        full = super().translate_path(path)
        root = os.path.realpath(ROOT)
        real = os.path.realpath(full)
        if real != root and not real.startswith(root + os.sep):
            return os.path.join(root, "index.html")
        return full

    def log_message(self, *args):
        pass


def main():
    handler = partial(Handler, directory=ROOT)
    httpd = http.server.HTTPServer(("127.0.0.1", 0), handler)
    port = httpd.server_address[1]
    url = f"http://127.0.0.1:{port}/index.html"
    print(f"Serving the viewer at {url}")
    print("Leave this running while you look. Press Ctrl-C to stop.")
    try:
        webbrowser.open(url)
    except Exception:
        print("Open that URL in a browser yourself.")
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        print("\nStopped.")
        httpd.server_close()


if __name__ == "__main__":
    sys.exit(main())
