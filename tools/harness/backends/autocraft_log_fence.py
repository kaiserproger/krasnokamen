"""Linux inotify fence for a server log event, without sampling the clock."""
from __future__ import annotations

import ctypes
import os
import select
import time
from pathlib import Path


class LogFence:
    def __init__(self, path: Path) -> None:
        libc = ctypes.CDLL(None, use_errno=True)
        self.fd = libc.inotify_init1(os.O_CLOEXEC | os.O_NONBLOCK)
        if self.fd < 0:
            raise OSError(ctypes.get_errno(), "inotify_init1")
        if libc.inotify_add_watch(self.fd, os.fsencode(path), 2) < 0:  # IN_MODIFY
            error = ctypes.get_errno()
            os.close(self.fd)
            raise OSError(error, f"inotify_add_watch {path}")
        self.stream = path.open(errors="replace")
        self.stream.seek(0, os.SEEK_END)

    def wait(self, needle: str, timeout: float, failure: str | None = None) -> str:
        deadline = time.monotonic() + timeout
        partial = ""
        while True:
            partial += self.stream.read()
            lines = partial.split("\n")
            partial = lines.pop()
            for line in lines:
                if failure is not None and failure in line:
                    raise RuntimeError(line)
                if needle in line:
                    return line
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([self.fd], [], [], remaining)[0]:
                raise TimeoutError(f"server log event {needle!r} not received")
            os.read(self.fd, 65536)

    def close(self) -> None:
        self.stream.close()
        os.close(self.fd)

    def __enter__(self) -> LogFence:
        return self

    def __exit__(self, *args: object) -> None:
        self.close()
