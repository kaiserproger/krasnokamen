from __future__ import annotations

from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

from . import battle_shutdown_order as order, wal_frame
from .battle_shutdown_witness import TICK, Witness


class FsyncBarrierTest(unittest.TestCase):
    def test_only_armed_world_wal_waits_and_its_original_bytes_are_retained(self):
        with TemporaryDirectory() as directory, ExitStack() as stack:
            root = Path(directory)
            journal = root / 'journal'
            journal.mkdir()
            sibling = root / 'journal-other'
            sibling.mkdir()
            name = wal_frame.batch_name(1, 1)
            other = wal_frame.batch_name(2, 2)
            library = root / 'fsync.so'
            order.compile_barrier(library)
            barrier = order.ShutdownOrder(stack, library)
            barrier.channel.settimeout(5)
            barrier.channel.sendall(b'A')
            program = '''
import ctypes, errno, os, sys
libc = ctypes.CDLL(None, use_errno=True)
assert libc.fsync(-1) == -1 and ctypes.get_errno() == errno.EBADF
for path in sys.argv[1:]:
    if os.path.isdir(path):
        fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    else:
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        os.write(fd, bytes(range(256)))
    os.fsync(fd)
    os.close(fd)
print('all real fsyncs completed', flush=True)
'''
            held = journal / (name + '.tmp')
            following = journal / (other + '.tmp')
            child = stack.enter_context(subprocess.Popen(
                [sys.executable, '-c', program, str(journal), str(sibling / held.name),
                 str(journal / name), str(held), str(following)],
                env={**os.environ, **order.barrier_env(library, journal, barrier.child)},
                pass_fds=(barrier.child.fileno(),), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            ))
            # Release the held call on failure before Popen's context joins the child.
            stack.callback(barrier.channel.close)
            barrier.child.close()
            self.assertEqual(order.receive(barrier.channel), (b'H', name, None))
            self.assertFalse(following.exists())
            barrier.channel.sendall(b'R')
            original = bytes(range(256))
            self.assertEqual(order.receive(barrier.channel), (b'S', name, original))
            self.assertEqual(order.receive(barrier.channel), (b'S', other, original))
            self.assertIsNone(order.receive(barrier.channel))
            stdout, stderr = child.communicate(timeout=5)
            self.assertEqual(child.returncode, 0, stderr)
            self.assertEqual(stdout, b'all real fsyncs completed\n')
            self.assertEqual(held.read_bytes(), original)


class DrainVerdictTest(unittest.TestCase):
    @staticmethod
    def frame(lo, hi, *, idle=True, entry_count=None, dimensions=('minecraft:overworld',), fluid=False):
        entries = '[]' if idle else '[{"Climate":{}}]'
        lines = [('{"Dimension":{"dimension":"' + dimension + '","entries":' + entries + '}}\n').encode()
                 for dimension in dimensions]
        if fluid:
            delta = dict(tick=hi, next_sequence=1, added=[], removed=[], covered=[], retired=[])
            lines.insert(0, (json.dumps({'FluidTicks': {'delta': delta}}) + '\n').encode())
        if entry_count is not None:
            lines = lines[:entry_count]
        return wal_frame.decode(wal_frame.encode(lo, hi, b''.join(lines), (bytes(16), bytes(8), bytes(8))))

    def test_partial_or_non_idle_capture_cannot_impersonate_a_regression(self):
        frame = self.frame
        with self.assertRaisesRegex(ValueError, 'non-contiguous'):
            order.drain_evidence([frame(5, 5), frame(7, 21)], 5, 21)
        with self.assertRaisesRegex(ValueError, 'empty journal payload'):
            order.drain_evidence([frame(5, 5), frame(6, 21, entry_count=0)], 5, 21)
        with self.assertRaisesRegex(ValueError, 'incomplete dimension payload'):
            order.drain_evidence([frame(5, 5, dimensions=('minecraft:overworld', 'minecraft:the_nether')),
                                  frame(6, 21)], 5, 21)
        with self.assertRaisesRegex(ValueError, 'incomplete idle drain'):
            order.drain_evidence([frame(5, 5), frame(6, 21, idle=False)], 5, 21)
        fluid = order.drain_evidence([frame(5, 5), frame(6, 20), frame(21, 21, fluid=True)], 5, 21)
        self.assertTrue(fluid['grouped'])
        self.assertEqual(fluid['idle_ticks'], 15)
        self.assertFalse(order.drain_evidence([frame(t, t) for t in range(5, 22)], 5, 21)['grouped'])
        self.assertTrue(order.drain_evidence([frame(5, 5), frame(6, 21)], 5, 21)['grouped'])


class TickWitnessTest(unittest.TestCase):
    def test_admitted_tick_does_not_release_completion_wait(self):
        with TemporaryDirectory() as directory, ExitStack() as stack:
            witness = Witness(Path(directory), capture_wal=False)
            stack.callback(witness.close)
            writer = stack.enter_context(witness.fifo.open('wb', buffering=0))
            writer.write(TICK.pack(40, 0))
            with witness.condition:
                self.assertTrue(witness.condition.wait_for(lambda: witness.ticks, timeout=5))
            with self.assertRaises(TimeoutError):
                witness.await_completed(40, timeout=0)
            writer.write(TICK.pack(40, 1))
            self.assertEqual(witness.await_completed(40, timeout=5), 40)


class FrozenSaveFenceTest(unittest.TestCase):
    def test_frozen_ticks_can_complete_after_the_save_snapshot(self):
        class Armed(Exception):
            pass

        for frontier, held in ((2450, None), (2452, 2452), (2452, None)):
            with self.subTest(frontier=frontier, held=held), TemporaryDirectory() as directory, ExitStack() as stack:
                world = Path(directory)
                barrier = order.ShutdownOrder(stack, None)
                barrier.child.settimeout(2)
                witness = barrier.witness = Witness(world, capture_wal=False)
                stack.callback(witness.close)
                writer = stack.enter_context(witness.fifo.open('wb', buffering=0))
                writer.write(TICK.pack(2451, 1))
                witness.await_completed(2451, timeout=5)

                def send(text):
                    if text != 'save-all flush':
                        raise AssertionError(text)
                    payload = b'KCMARK\x02\x00' + bytes(24) + frontier.to_bytes(8, 'big')
                    (world / 'checkpoint.marker').write_bytes(payload + hashlib.sha256(payload).digest())
                    writer.write(TICK.pack(2458, 1))
                    witness.await_completed(2458, timeout=5)

                def cmd(text, *_args):
                    if text == 'save-all flush':
                        send(text)
                    elif text == 'tick unfreeze':
                        self.assertEqual(barrier.child.recv(1), b'A')
                        if held is None:
                            raise Armed
                        barrier.child.sendall(b'H' + wal_frame.batch_name(held, held).encode())
                    elif text != 'tick freeze':
                        raise AssertionError(text)

                transcript = f'Battle player offline: CamSpec\ncheckpoint committed tick={frontier}\nSaved the game\n'
                leg = SimpleNamespace(
                    result={'clients': {'horizon': {'stop': {'graceful': True}}}},
                    world=world, cmd=cmd, wait=lambda pattern, *_args: re.search(pattern, transcript),
                    console=SimpleNamespace(mark=lambda: 0, send=send),
                    run=SimpleNamespace(remaining=lambda seconds: seconds),
                )
                if frontier < 2451:
                    with self.assertRaisesRegex(ValueError, 'checkpoint frontier 2450 does not cover save fence 2451'):
                        barrier._stop(leg)
                elif held is not None:
                    with self.assertRaisesRegex(ValueError, 'held WAL tick 2452 is at or before checkpoint 2452'):
                        barrier._stop(leg)
                else:
                    with self.assertRaises(Armed):
                        try:
                            barrier._stop(leg)
                        except ValueError as error:
                            self.fail(f"valid frozen checkpoint never armed the WAL hold: {error}")


class StopLogTest(unittest.TestCase):
    def test_checkpoint_tick_is_read_from_tracing_fields_even_with_ansi(self):
        pattern = rf'checkpoint committed{order.TICK_FIELD}(\d+)\b'
        line = 'checkpoint committed \x1b[3mtick\x1b[0m\x1b[2m=\x1b[0m2567 total_ms=446'
        self.assertEqual(re.search(pattern, line)[1], '2567')


if __name__ == '__main__':
    unittest.main()
