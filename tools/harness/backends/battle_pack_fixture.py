"""Serve the checked-in battle pack to a private scene over loopback HTTP."""
from __future__ import annotations

import hashlib
import threading
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class BattlePackServer:
    def __init__(self, root: Path, artifact: Path) -> None:
        if not (root / "pack.mcmeta").is_file() or not (root / "assets").is_dir():
            raise ValueError(f"battle pack not found: {root}")
        archive = artifact / "battle-pack.zip"
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as output:
            for path in sorted([root / "pack.mcmeta", *(root / "assets").rglob("*")]):
                if path.is_file():
                    output.write(path, path.relative_to(root).as_posix())
        data = archive.read_bytes()
        self.sha1 = hashlib.sha1(data).hexdigest()
        self.requests: list[str] = []
        requests = self.requests

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                if self.path != "/battle-pack.zip":
                    self.send_error(404)
                    return
                self.send_response(200)
                self.send_header("Content-Type", "application/zip")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *_args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}/battle-pack.zip"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def close(self) -> None:
        self.server.shutdown()
        self.thread.join()
        self.server.server_close()
