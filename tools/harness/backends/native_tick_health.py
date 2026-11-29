"""Drain the tick owner's kernel-buffered evidence through process exit."""
from __future__ import annotations

import os
import struct
from pathlib import Path
from threading import Thread
from typing import BinaryIO

from ..matrix_api import MissingCapability

_RECORD = struct.Struct('<QQ')
# Two records per tick, including setup. Refuse overflow instead of dropping a suffix.
_MAX_BYTES = 65_536 * 2 * _RECORD.size


class TickHealthCapture:
    def __init__(self, path: Path) -> None:
        self.path = path
        self.fifo = path.with_suffix('.fifo')
        self.error: OSError | None = None
        os.mkfifo(self.fifo, 0o600)
        try:
            # Linux permits O_RDWR on a FIFO. Hold a writer until process exit so
            # early EOF cannot race startup, or stand in for a dead server.
            self._keepalive = os.open(self.fifo, os.O_RDWR | os.O_NONBLOCK)
            try:
                source = self.fifo.open('rb')
                try:
                    self._thread = Thread(target=self._collect, args=(source,), name='native-tick-health')
                    self._thread.start()
                except BaseException:
                    source.close()
                    raise
            except BaseException:
                os.close(self._keepalive)
                raise
        except BaseException:
            self.fifo.unlink()
            raise

    def _collect(self, source: BinaryIO) -> None:
        try:
            with source:
                data = source.read(_MAX_BYTES + 1)
            self.path.write_bytes(data)
        except OSError as error:
            self.error = error

    def close(self) -> None:
        """Call only after the writer process has exited (or failed to spawn)."""
        os.close(self._keepalive)
        self._thread.join()
        self.fifo.unlink()

    def tail(self, anchor_tick: int, anchor_us: int) -> list[dict[str, int]]:
        """Cross-check the HTTP anchor and validate every later admitted tick."""
        if self.error is not None:
            raise MissingCapability(f'always_oracle:tick_health_capture_failed:{self.path}:{self.error}')
        data = self.path.read_bytes()
        if len(data) > _MAX_BYTES or len(data) % _RECORD.size:
            raise MissingCapability(f'always_oracle:invalid_tick_health_capture:{self.path}')
        records = _RECORD.iter_unpack(data)
        start = next((record for record in records if record[0] >= anchor_tick), None)
        if start != (anchor_tick, 0) or next(records, None) != (anchor_tick, anchor_us + 1):
            raise MissingCapability(f'always_oracle:tick_health_anchor_missing:{anchor_tick}:{self.path}')
        samples = []
        for tick, start in records:
            expected = anchor_tick + len(samples) + 1
            if (tick, start) != (expected, 0):
                raise MissingCapability(f'always_oracle:gapped_tick_health:{expected}:{self.path}')
            end = next(records, None)
            if end is None or end[0] != tick or not end[1]:
                raise MissingCapability(f'always_oracle:missing_terminal_tick_sample:{tick}:{self.path}')
            samples.append({'tick': tick, 'wall_us': end[1] - 1})
        return samples
