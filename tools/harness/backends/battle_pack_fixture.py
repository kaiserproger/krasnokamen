"""Serve the checked-in battle pack to a private scene over loopback HTTP."""
from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass, field
import hashlib
import threading
import time
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


@dataclass
class _DelayedDownload:
    seconds: float
    received_ns: int | None = None
    response_started_ns: int | None = None
    response_finished_ns: int | None = None
    status: int | None = None
    bytes_written: int = 0
    exact_gets: int = 0
    error: str | None = None
    cancel: threading.Event = field(default_factory=threading.Event)
    done: threading.Event = field(default_factory=threading.Event)

    def evidence(self) -> dict:
        start, response = self.received_ns, self.response_started_ns
        return {
            "path": "/battle-pack.zip", "requested_delay_seconds": self.seconds,
            "observed_delay_seconds": (response - start) / 1e9 if start is not None and response is not None else None,
            "request_received_monotonic_ns": start, "response_started_monotonic_ns": response,
            "response_finished_monotonic_ns": self.response_finished_ns, "response_status": self.status,
            "response_bytes_written": self.bytes_written, "exact_gets": self.exact_gets, "error": self.error,
        }

    def wait(self, timeout: float) -> dict:
        if not self.done.wait(timeout):
            raise TimeoutError("delayed battle pack GET did not finish")
        return self.evidence()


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
        self._lock = threading.Lock()
        self._held: _DelayedDownload | None = None
        fixture = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                fixture.requests.append(self.path)
                if self.path != "/battle-pack.zip":
                    self.send_error(404)
                    return
                received = time.monotonic_ns()
                with fixture._lock:
                    held = fixture._held
                    if held is not None:
                        held.exact_gets += 1
                        if held.exact_gets == 1:
                            held.received_ns = received
                    duplicate = held is not None and held.exact_gets != 1
                if duplicate:
                    self.send_error(409)
                elif held is None:
                    self._send_zip()
                else:
                    self._send_delayed(held)

            def _send_zip(self):
                self.send_response(200)
                self.send_header("Content-Type", "application/zip")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def _send_delayed(self, held):
                try:
                    if held.cancel.wait(held.seconds):
                        held.error = "hold cancelled before response"
                        return
                    self.connection.settimeout(3)
                    held.response_started_ns = time.monotonic_ns()
                    held.status = 200
                    self._send_zip()
                    held.bytes_written = len(data)
                except OSError as error:
                    held.error = str(error)
                finally:
                    held.response_finished_ns = time.monotonic_ns()
                    held.done.set()

            def log_message(self, *_args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}/battle-pack.zip"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    @contextmanager
    def delay_next_get(self, seconds: float):
        """Arm a single exact GET; reject a retry until the isolated probe ends."""
        if not 0 < seconds <= 30:
            raise ValueError("battle pack delay must be in (0, 30] seconds")
        held = _DelayedDownload(seconds)
        with self._lock:
            if self._held is not None:
                raise RuntimeError("battle pack delay is already armed")
            self._held = held
        try:
            yield held
        finally:
            with self._lock:
                self._held = None
                held.cancel.set()

    def close(self) -> None:
        self.server.shutdown()
        self.thread.join()
        self.server.server_close()
