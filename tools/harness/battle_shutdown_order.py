"""Registered owner-battle shutdown ordering proof using one held real WAL fsync."""
from __future__ import annotations

import array
import hashlib
import os
from pathlib import Path
import socket
import subprocess
import time

from . import battle_owner_acceptance as owner, runtime, wal_frame
from .battle_shutdown_witness import Witness

ASSERTION = 'shutdown_groups_queued_idle_wal'
QUEUED_TICKS = 16
MIN_IDLE_TICKS = 10
SOURCE = Path(__file__).with_name('battle_shutdown_fsync.c')
# The tracing formatter can decorate each field token even on a pipe.
SGR = r'(?:\x1b\[[0-9;]*m)*'
TICK_FIELD = rf' {SGR}tick{SGR}={SGR}'


def compile_barrier(library):
    subprocess.run(['cc', '-shared', '-fPIC', '-O2', '-Wall', '-Wextra', '-Werror',
                    '-o', str(library), str(SOURCE), '-ldl'], check=True, timeout=15)


def barrier_env(library, journal, channel):
    return {'LD_PRELOAD': str(library), 'BATTLE_WAL_JOURNAL': str(journal),
            'BATTLE_WAL_CHANNEL': str(channel.fileno())}


def receive(channel):
    """Receive an event and (on successful sync only) its unchanged WAL bytes."""
    fd_size = array.array('i').itemsize
    packet, controls, flags, _ = channel.recvmsg(56, socket.CMSG_SPACE(fd_size), socket.MSG_CMSG_CLOEXEC)
    files = array.array('i')
    for level, kind, value in controls:
        if level == socket.SOL_SOCKET and kind == socket.SCM_RIGHTS:
            files.frombytes(value)
    try:
        if not packet and not controls:
            return None
        name = packet[1:].decode('ascii').removesuffix('.tmp')
        event = packet[:1]
        owner.require(not flags & (socket.MSG_TRUNC | socket.MSG_CTRUNC) and wal_frame.span(name)
                      and ((event == b'H' and not files) or (event == b'S' and len(files) == 1)),
                      f'invalid WAL barrier event: {packet!r}')
        if event == b'H':
            return event, name, None
        with os.fdopen(files.pop(), 'rb') as stream:
            return event, name, stream.read()
    finally:
        for fd in files:
            os.close(fd)


def drain_evidence(frames, first, last):
    """Check witness continuity before classifying a legitimate one-tick drain as RED."""
    expected = first
    idle_ticks = 0
    grouped = False
    identity = frames[0].identity if frames else None
    expected_dimensions = None
    for frame in frames:
        owner.require(frame.lo == expected and frame.hi >= frame.lo and frame.identity == identity,
                      f'mixed or non-contiguous WAL witness at {expected}: {frame.lo}..{frame.hi}')
        expected = frame.hi + 1
        entries = frame.entries()
        owner.require(entries, f'empty journal payload at {frame.lo}..{frame.hi}')
        dimension_entries = [entry['Dimension'] for entry in entries if 'Dimension' in entry]
        dimensions = frozenset(entry['dimension'] for entry in dimension_entries)
        owner.require(len(dimensions) == len(dimension_entries),
                      f'duplicate dimension payload at {frame.lo}..{frame.hi}')
        if expected_dimensions is None:
            expected_dimensions = dimensions
        else:
            owner.require(dimensions == expected_dimensions,
                          f'incomplete dimension payload at {frame.lo}..{frame.hi}: {sorted(dimensions)}')
        if frame.lo == first:
            owner.require(frame.hi == first, f'held WAL was already grouped: {first}..{frame.hi}')
            continue
        idle = all('Dimension' in entry and entry['Dimension']['entries'] == []
                   for entry in entries)
        if idle:
            idle_ticks += frame.hi - frame.lo + 1
            grouped |= frame.hi > frame.lo
    owner.require(expected == last + 1 and idle_ticks >= MIN_IDLE_TICKS,
                  f'incomplete idle drain: WAL through {expected - 1}, stopped at {last}, idle ticks={idle_ticks}')
    return {'idle_ticks': idle_ticks, 'grouped': grouped,
            'spans': [[frame.lo, frame.hi] for frame in frames]}


def checkpoint_tick(world):
    marker = (world / 'checkpoint.marker').read_bytes()
    owner.require((len(marker), marker[:8]) in ((64, b'KCMARK\x01\x00'), (72, b'KCMARK\x02\x00'))
                  and hashlib.sha256(marker[:-32]).digest() == marker[-32:],
                  f'invalid durable checkpoint marker in {world}')
    return int.from_bytes(marker[-40:-32], 'big')


class ShutdownOrder:
    def __init__(self, stack, library):
        self.stack = stack
        self.library = library
        self.channel, self.child = socket.socketpair(type=socket.SOCK_SEQPACKET)
        stack.enter_context(self.channel)
        stack.enter_context(self.child)

    def start_server(self, argv, *, cwd, env, **kwargs):
        env.update(barrier_env(self.library, cwd / 'world/journal', self.child))
        self.witness = Witness(cwd, capture_wal=False)
        self.stack.callback(self.witness.close)
        env['KRASNOKAMEN_TICK_HEALTH_FIFO'] = str(self.witness.fifo)
        try:
            return runtime.start_server(argv, cwd=cwd, env=env, pass_fds=(self.child.fileno(),), **kwargs)
        finally:
            self.child.close()

    def stop(self, leg):
        try:
            self._stop(leg)
        except BaseException:
            self.channel.close()  # EOF releases the write before forced cleanup.
            runtime.stop_process(leg.process)
            raise
        finally:
            leg.console.close()

    def _stop(self, leg):
        stop = leg.result['clients']['horizon']['stop']
        owner.require(stop['graceful'], f'Horizon did not quit from Play: {stop}')
        leg.wait(r'Battle player offline: CamSpec\b', 0, 10)
        evidence = leg.result['wal_order'] = {'events': []}

        def record(kind, **values):
            evidence['events'].append({'event': kind, 'monotonic_ns': time.monotonic_ns(), **values})

        leg.cmd('tick freeze', r'[Gg]ame is frozen')
        # Freeze stops simulation, not the producer. A save captures a tick
        # before it acknowledges the durable write; the FIFO can advance meanwhile.
        save_fence = self.witness.await_completed(1, timeout=0)
        leg.cmd('save-all flush', 'Saved the game', 30)
        frontier = checkpoint_tick(leg.world)
        owner.require(frontier >= save_fence,
                      f'frozen checkpoint frontier {frontier} does not cover save fence {save_fence}')
        record('frozen_checkpoint_committed', tick=frontier, save_fence=save_fence)
        self.channel.settimeout(leg.run.remaining(10))
        self.channel.sendall(b'A')
        leg.cmd('tick unfreeze', r'[Gg]ame is running')
        held = receive(self.channel)
        owner.require(held is not None and held[0] == b'H', f'expected held WAL fsync, got {held!r}')
        _, name, _ = held
        first, hi = wal_frame.span(name)
        owner.require(hi == first, f'expected a single live append, got {name}')
        owner.require(first > frontier, f'held WAL tick {first} is at or before checkpoint {frontier}')
        temp = leg.world / 'journal' / f'{name}.tmp'
        unsynced = temp.read_bytes()
        wal_frame.decode(unsynced, (first, first))
        owner.require(not temp.with_suffix('').exists(), f'{name} published while held')
        record('fsync_enter_held', batch=name, sha256=hashlib.sha256(unsynced).hexdigest())
        fence = self.witness.await_completed(0, timeout=0)
        record('post_hold_producer_fence', tick=fence)
        queued = max(first, fence) + QUEUED_TICKS
        completed = self.witness.await_completed(queued, leg.run.remaining(10))
        record('backlog_completed', tick=completed)
        mark = leg.console.mark()
        record('console_stop_requested')
        leg.console.send('stop')
        last = int(leg.wait(rf'core tick owner stopping{TICK_FIELD}(\d+)\b', mark, 15)[1])
        leg.wait('core tick broadcast closed after shutdown request', mark, 15)
        owner.require(last >= queued and temp.is_file() and not temp.with_suffix('').exists(),
                      f'tick owner stopped at {last} without a held unpublished backlog through {queued}')
        record('tick_stream_closed', tick=last)
        self.channel.sendall(b'R')
        record('fsync_released')

        frames, archive = [], leg.root / 'synced-wal'
        archive.mkdir()
        deadline = time.monotonic() + leg.run.remaining(60)
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError('server did not finish the held WAL drain')
            self.channel.settimeout(remaining)
            synced = receive(self.channel)
            if synced is None:
                break
            kind, synced_name, data = synced
            owner.require(kind == b'S', f'unexpected post-release barrier event: {synced_name}')
            owner.require(frames or (synced_name == name and data == unsynced),
                          'released WAL did not sync its original bytes')
            frame = wal_frame.decode(data, wal_frame.span(synced_name))
            with (archive / synced_name).open('xb') as out:
                out.write(data)
            frames.append(frame)
        rc = leg.process.wait(timeout=leg.run.remaining(10))
        leg.result['server']['stop'] = {'pid': leg.process.pid, 'exit': rc, 'graceful': rc == 0}
        owner.require(rc == 0, f'server exited {rc} after controlled fsync release')
        leg.wait(rf'checkpoint committed{TICK_FIELD}{last}\b', mark, 10)
        owner.require(checkpoint_tick(leg.world) == last, f'final durable checkpoint does not cover tick {last}')
        record('server_exited_cleanly', checkpoint_tick=last)
        evidence.update(drain_evidence(frames, first, last))


def execute(run, stack):
    """Drive the prepared owner-battle Run through one controlled shutdown."""
    library = run.out / 'battle_shutdown_fsync.so'
    compile_barrier(library)
    run.result['barrier'] = {'source_sha256': owner.digest(SOURCE), 'library_sha256': owner.digest(library),
                             'driver_sha256': owner.digest(Path(__file__))}
    shutdown = ShutdownOrder(stack, library)
    with run.leg('shutdown', shutdown=shutdown) as leg:
        leg.terrain()
        client = leg.launch_client('horizon', 'CamSpec', run.client)
        client.ctl('wait-for', 'screen', 'title', '--timeout', 15, timeout=20)
        client.finish_admission(client.begin_admission())
        screen = client.ctl('state')['screen']
        owner.require(screen == 'playing', f'Horizon did not enter Play: {screen}')
        leg.result['admission'] = {**client.evidence['pack'], 'client_screen': screen,
                                   'screenshot': client.shot(leg.root / 'play.png')}
    return run.result['phases']['shutdown']['wal_order']
