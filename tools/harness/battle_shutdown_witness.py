"""Bounded same-device WAL backlog witness for the owner shutdown gate."""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import select
import struct
import threading
import time

from .backends import battle_recovery


battle = battle_recovery._runner_module()
FRAME = re.compile(r'batch-(\d+)-(\d+)\.bin\Z')
TICK = struct.Struct('<QQ')
MIB = 1 << 20
GOAL = 128
WAIT_SECONDS = 18
LOAD_SECONDS = 90
WRITERS = 12


def save(path, value):
    path.write_text(json.dumps(value, indent=2) + '\n')


class Archive(battle.WalArchive):
    def __init__(self, journal, archive, witness):
        self.witness = witness
        super().__init__(journal, archive)

    def _keep(self, name):
        interval = FRAME.fullmatch(name)
        if not interval or (self.archive / name).exists():
            return
        noticed = time.time_ns()
        super()._keep(name)
        if (self.archive / name).exists():
            lo, hi = map(int, interval.groups())
            with self.witness.condition:
                self.witness.renames.append((noticed, lo, hi))
                self.witness.published = max(self.witness.published, hi)
                self.witness.sample()


class Witness:
    def __init__(self, root, *, capture_wal=True):
        self.root = root
        self.condition = threading.Condition()
        self.completed = self.published = 0
        self.ticks, self.renames, self.pressure = [], [], []
        self.under_load = False
        self.errors = []
        self.fifo = root / 'tick-health.fifo'
        os.mkfifo(self.fifo, 0o600)
        self.tick_fd = os.open(self.fifo, os.O_RDWR | os.O_NONBLOCK | os.O_CLOEXEC)
        self.reader_stop, self.writer_stop = os.pipe()
        self.archive = Archive(root / 'world/journal', root / 'wal-archive', self) if capture_wal else None
        self.reader = threading.Thread(target=self.read_ticks, name='tick-health-reader')
        self.reader.start()

    def sample(self):
        if self.under_load and self.published and self.completed:
            self.pressure.append((time.time_ns(), self.completed, self.published))
        self.condition.notify_all()

    def read_ticks(self):
        try:
            while True:
                ready, _, _ = select.select((self.tick_fd, self.reader_stop), (), ())
                if self.tick_fd in ready:
                    data = os.read(self.tick_fd, 65536)
                    with self.condition:
                        for tick, payload in TICK.iter_unpack(data):
                            self.ticks.append((time.time_ns(), tick, payload))
                            if payload:
                                self.completed = max(self.completed, tick)
                        self.sample()
                if self.reader_stop in ready:
                    return
        except Exception as error:
            with self.condition:
                self.errors.append(repr(error))
                self.condition.notify_all()

    def start_pressure(self):
        with self.condition:
            self.under_load = True
            self.sample()

    def await_backlog(self):
        with self.condition:
            self.condition.wait_for(lambda: self.completed - self.published >= GOAL,
                                    timeout=WAIT_SECONDS)
            return {'wall_ns': time.time_ns(), 'completed': self.completed,
                    'published': self.published, 'pending': self.completed - self.published}

    def await_completed(self, tick, timeout):
        with self.condition:
            self.condition.wait_for(lambda: self.completed >= tick or self.errors, timeout=timeout)
            if self.errors:
                raise ValueError(f'tick witness failed: {self.errors}')
            if self.completed < tick:
                raise TimeoutError(f'tick witness reached {self.completed}, expected at least {tick}')
            return self.completed

    def close(self):
        if self.archive is not None:
            self.archive.close()
        os.write(self.writer_stop, b'x')
        self.reader.join()
        for fd in (self.tick_fd, self.reader_stop, self.writer_stop):
            os.close(fd)
        self.fifo.unlink()
        save(self.root / 'tick-witness.json', {'errors': self.errors, 'records': self.ticks})
        if self.archive is not None:
            save(self.root / 'wal-publications.json', {'errors': self.archive.errors, 'records': self.renames})
            save(self.root / 'observed-queue.json', self.pressure)


class Load:
    def __init__(self, root):
        self.scratch = root / 'scratch-io'
        self.scratch.mkdir(mode=0o700)
        self.device = self.scratch.stat().st_dev
        self.stop = threading.Event()
        self.measurements = []
        self.started = time.time_ns()
        self.deadline = time.monotonic() + LOAD_SECONDS
        self.workers = [threading.Thread(target=self.write, args=(i,), name=f'fsync-load-{i}')
                        for i in range(WRITERS)]
        for worker in self.workers:
            worker.start()

    def write(self, index):
        path = self.scratch / f'worker-{index}.dat'
        measured = {'worker': index, 'bytes': 0, 'syncs': 0, 'error': None}
        times = []
        try:
            with path.open('xb', buffering=0) as file:
                payload = os.urandom(8 * MIB)
                fd = file.fileno()
                while not self.stop.is_set() and time.monotonic() < self.deadline:
                    before = time.monotonic_ns()
                    at = (measured['syncs'] % 8) * len(payload)
                    wrote = os.pwrite(fd, payload, at)
                    if wrote != len(payload):
                        raise OSError(f'short write: {wrote}')
                    measured['bytes'] += wrote
                    os.fsync(fd)
                    measured['syncs'] += 1
                    times.append(time.monotonic_ns() - before)
        except Exception as error:
            measured['error'] = repr(error)
        finally:
            path.unlink(missing_ok=True)
            times.sort()
            measured['p95_write_and_fsync_ms'] = times[int((len(times) - 1) * .95)] / 1e6 if times else None
            measured['max_write_and_fsync_ms'] = times[-1] / 1e6 if times else None
            measured['ended_ns'] = time.time_ns()
            self.measurements.append(measured)

    def close(self):
        self.stop.set()
        for worker in self.workers:
            worker.join(timeout=4)
        joined = all(not worker.is_alive() for worker in self.workers)
        if joined:
            self.scratch.rmdir()
        return {'load_started_ns': self.started, 'load_joined_ns': time.time_ns(),
                'device': self.device, 'workers': sorted(self.measurements, key=lambda m: m['worker']),
                'all_workers_joined': joined, 'scratch_removed': not self.scratch.exists(),
                'hard_seconds': LOAD_SECONDS, 'block_bytes': 8 * MIB, 'max_file_bytes': 64 * MIB}


class ShutdownLoad:
    def __init__(self, root):
        self.witness = Witness(root)

    @property
    def fifo(self):
        return self.witness.fifo

    def stop(self, leg):
        self.witness.start_pressure()
        load = Load(leg.root)
        device = leg.world.stat().st_dev
        try:
            try:
                readiness = self.witness.await_backlog()
            finally:
                requested = time.time_ns()
                started = time.monotonic()
                leg.stop_server()
            elapsed = time.monotonic() - started
            returned = time.time_ns()
        finally:
            cleanup = load.close()
            save(leg.root / 'io-pressure.json', {
                **cleanup, 'world_device': device, 'same_device': device == load.device,
                'goal_pending_ticks': GOAL, 'max_pre_stop_seconds': WAIT_SECONDS,
                'before_console_stop': locals().get('readiness'),
                'stop_requested_ns': locals().get('requested'), 'stop_returned_ns': locals().get('returned'),
                'stop_elapsed_seconds': locals().get('elapsed'),
            })

    def close(self):
        self.witness.close()
