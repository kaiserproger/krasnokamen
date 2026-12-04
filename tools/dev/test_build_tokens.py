"""Real dummy scopes and machine-wide admission in a private lock dir and slice."""

from __future__ import annotations

import fcntl
import json
import os
import select
import signal
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
BOUND = 10  # seconds; successful runs are driven by pipe and lock events
GATED = 'printf "%s\\n" "$$"; IFS= read -r _; exec sleep 0'


class BuildTokenTests(unittest.TestCase):
    """An isolated runner copy with its own state dir, slice and watchdog."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        slice_name = f'memtok{os.getpid()}.slice'
        watchdog = f'memtok{os.getpid()}-watchdog'
        subprocess.run(['systemctl', '--user', 'start', slice_name], check=True)
        self.addCleanup(subprocess.run, ['systemctl', '--user', 'stop', slice_name], check=False)
        self.addCleanup(subprocess.run, ['systemctl', '--user', 'stop', watchdog + '.service'], check=False)
        source = Path(os.environ.get('MEMRUN_TEST_SCRIPT', str(HERE / 'mem-run.sh'))).read_text()
        self.assertIn('dir=/tmp/solaris-mem-slots', source)
        self.assertIn('slice=solaris-heavy.slice', source)
        source = source.replace('dir=/tmp/solaris-mem-slots', f'dir={self.root / "state"}', 1)
        source = source.replace('slice=solaris-heavy.slice', f'slice={slice_name}', 1)
        source = source.replace('solaris-heavy-watchdog', watchdog)
        self.runner = self.root / 'mem-run.sh'
        self.runner.write_text(source)
        self.runner.chmod(0o755)
        for name in ('slot-select.sh', 'slot-gc', 'heavy-watchdog.py', 'mem-run-guard.py', 'slot-lock.py',
                     'sccache.sh', 'release-build-policy.sh', 'measurement-window.py', 'measurement-windows',
                     'reserved_cpus.py'):
            if (HERE / name).exists():
                shutil.copy(HERE / name, self.root)
        self.tree = self.root / 'wt'
        self.tree.mkdir()
        self.state_dir = self.root / 'state'
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith('KRASNOKAMEN_')}
        self.env.update(CARGO_TARGET_DIR=str(self.root / 'target'),
                        KRASNOKAMEN_SLOT_TARGETS=str(self.root / 'targets'),
                        KRASNOKAMEN_DISK_GC_BELOW_GB='0', KRASNOKAMEN_DISK_REFUSE_BELOW_GB='0',
                        KRASNOKAMEN_WINDOW_OVERRIDE='1', KRASNOKAMEN_RELEASE_BUILD_ALLOW='1')
        self.env['KRASNOKAMEN_SCENE_SLOT_DIR'] = str(self.root)
        (self.root / 'targets').mkdir()

    def start(self, *flags, tail=('sh', '-c', GATED), prefix=(), ready_fd=None, runner=None):
        env = self.env.copy()
        if ready_fd is not None:
            env['MEMRUN_HEAVY_SLOT_READY_FD'] = str(ready_fd)
        proc = subprocess.Popen([*prefix, str(runner or self.runner), *flags, '-m', '1G', *tail],
                                cwd=self.tree, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, bufsize=0,
                                pass_fds=() if ready_fd is None else (ready_fd,))
        self.addCleanup(self.stop, proc)
        return proc

    def stop(self, proc):
        if proc.poll() is None:
            proc.kill()
        proc.wait(timeout=BOUND)
        for stream in (proc.stdin, proc.stdout, proc.stderr):
            stream.close()

    def finish(self, proc):
        proc.stdin.close()
        status = proc.wait(timeout=BOUND)
        self.assertEqual(status, 0, proc.stderr.read().decode())

    def started(self, proc):
        self.assertTrue(select.select([proc.stdout], [], [], BOUND)[0], 'dummy command did not start')
        line = proc.stdout.readline().strip()
        self.assertTrue(line.isdigit(), line or proc.stderr.read().decode())
        return int(line)

    def queued(self, *flags, **kwargs):
        read_fd, write_fd = os.pipe()
        try:
            try:
                proc = self.start(*flags, **kwargs, ready_fd=write_fd)
            finally:
                os.close(write_fd)
            readable, _, _ = select.select([read_fd, proc.stdout], [], [], BOUND)
            self.assertIn(read_fd, readable, 'additional launch did not report a wait')
            self.assertEqual(os.read(read_fd, 1), b'w', 'no heavy-slot wait')
            self.assertNotIn(proc.stdout, readable, 'queued command already started')
            return proc
        finally:
            os.close(read_fd)

    def wait_for_log(self, proc, text):
        deadline = time.monotonic() + BOUND
        log = bytearray()
        while select.select([proc.stderr], [], [], max(0, deadline - time.monotonic()))[0]:
            line = proc.stderr.readline()
            if not line:
                break
            log.extend(line)
            if text in line:
                return
        self.fail(f'missing {text!r} in {log.decode()}')

    def holders(self, count=4, runner=None):
        # One caller already has all low fds open; fd 9 still has to carry its lock.
        prefix = ('bash', '-c', 'exec 3</dev/null 4</dev/null 5</dev/null 6</dev/null 7</dev/null 8</dev/null; '
                  'exec "$@"', '_')
        procs = [self.start(prefix=prefix, runner=runner),
                 *(self.start(runner=runner) for _ in range(count - 1))]
        pids = [self.started(proc) for proc in procs]
        for pid in pids:
            fds = [os.readlink(fd) for fd in Path(f'/proc/{pid}/fd').iterdir()]
            self.assertFalse(any('/heavy-slot-' in fd for fd in fds), f'payload inherited a slot: {fds}')
        return procs, pids

    def assert_slots_free(self):
        for name in 'abcd':
            path = self.state_dir / f'heavy-slot-{name}.lock'
            subprocess.run(['flock', '-w', str(BOUND), str(path), 'sleep', '0'],
                           check=True, timeout=BOUND + 1)

    def assert_no_lock_waiters(self, *paths):
        stats = (path.stat() for path in paths)
        files = {(st.st_dev, st.st_ino) for st in stats}
        for line in Path('/proc/locks').read_text().splitlines():
            fields = line.split()
            if fields[1:3] == ['->', 'FLOCK']:
                major, minor, inode = fields[6].split(':')
                device = os.makedev(int(major, 16), int(minor, 16))
                self.assertNotIn((device, int(inode)), files, f'orphaned lock waiter: {line}')

    def legacy_runner(self):
        source = self.runner.read_text()
        self.assertIn('--slots a,b,c,d', source)
        legacy = self.root / 'mem-run-legacy.sh'
        legacy.write_text(source.replace('--slots a,b,c,d', '--slots a,b,c')
                          .replace('all 4 heavy slots', 'all 3 heavy slots'))
        legacy.chmod(0o755)
        return legacy

    def test_legacy_three_and_new_fourth_share_lock_protocol(self):
        legacy_procs, _ = self.holders(count=3, runner=self.legacy_runner())
        fourth = self.start()
        self.started(fourth)
        self.assertEqual(json.loads((self.state_dir / 'heavy-slot-d.lock').read_text())['pid'],
                         fourth.pid)
        fifth = self.queued()
        self.finish(legacy_procs[0])
        self.started(fifth)
        for proc in (fourth, fifth, *legacy_procs[1:]):
            self.finish(proc)
        self.assert_slots_free()

    def test_new_runner_waits_for_legacy_exclusive_window(self):
        window = self.start('-x', runner=self.legacy_runner())
        self.started(window)
        blocked = self.start()
        self.wait_for_log(blocked, b'/exclusive.lock')
        self.assertFalse(select.select([blocked.stdout], [], [], 0)[0],
                         'new runner bypassed legacy -x through slot d')
        self.finish(window)
        self.started(blocked)
        self.finish(blocked)
        self.assert_slots_free()

    def test_four_run_fifth_waits_for_whichever_slot_frees(self):
        procs, _ = self.holders()
        fifth = self.queued()
        # Discover the fd-9 holder from the slot record, then release c, not a.
        last = json.loads((self.state_dir / 'heavy-slot-c.lock').read_text())['pid']
        released = next(proc for proc in procs if proc.pid == last)
        self.finish(released)
        self.started(fifth)
        for proc in [fifth, *(p for p in procs if p != released)]:
            self.finish(proc)
        self.assert_slots_free()

    def test_cancelled_waiters_and_killed_scope_leave_no_slot_holders(self):
        procs, pids = self.holders()
        for sig in (signal.SIGTERM, signal.SIGKILL):
            waiter = self.queued()
            waiter.send_signal(sig)
            status = waiter.wait(timeout=BOUND)
            self.assertIn(status, (-sig, 128 + sig))
        self.assert_no_lock_waiters(*self.state_dir.glob('heavy-slot-*.lock'))
        # A running payload (still blocked on stdin) must die with its scope
        # before the guardian lets a replacement into that slot.
        with os.fdopen(os.pidfd_open(pids[1]), 'rb') as exited:
            procs[1].kill()
            procs[1].wait(timeout=BOUND)
            replacement = self.start()
            self.started(replacement)
            self.assertTrue(select.select([exited], [], [], 0)[0], 'orphaned payload still running')
        for proc in (replacement, procs[0], procs[2], procs[3]):
            self.finish(proc)
        self.assert_slots_free()

    def test_exclusive_counts_toward_capacity_and_preserves_scene_lock_order(self):
        scene = str(HERE / 'scene-slot.sh')
        procs, _ = self.holders()
        window = self.queued('-x', prefix=(scene,), tail=(scene, 'sh', '-c', GATED))
        self.finish(procs[1])
        self.wait_for_log(window, b'waiting for the others to finish')
        self.assertFalse(select.select([window.stdout], [], [], 0)[0], 'window ran over active scopes')
        self.finish(procs[0])
        self.finish(procs[2])
        self.finish(procs[3])
        self.started(window)
        with open(self.root / 'solaris-scene-slot-a.lock', 'a') as lock:
            with self.assertRaises(BlockingIOError):
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        blocked = self.start()
        self.wait_for_log(blocked, b'/exclusive.lock')
        blocked.kill()
        self.assertEqual(blocked.wait(timeout=BOUND), -signal.SIGKILL)
        self.assert_no_lock_waiters(self.state_dir / 'exclusive.lock')
        successor = self.start()
        self.wait_for_log(successor, b'/exclusive.lock')
        self.assertFalse(select.select([successor.stdout], [], [], 0)[0], 'ordinary scope bypassed -x')
        self.finish(window)
        self.started(successor)
        self.finish(successor)
        self.assert_slots_free()

    def test_nested_run_does_not_wait_for_a_fifth_slot(self):
        outer = self.start(tail=('sh', '-c', 'printf "%s\\n" "$$"; IFS= read -r _; exec "$@"', '_',
                                 str(self.runner), '-m', '1G', 'sh', '-c', GATED))
        self.started(outer)
        others = [self.start(), self.start(), self.start()]
        for proc in others:
            self.started(proc)
        outer.stdin.write(b'go\n')
        self.started(outer)
        for proc in (outer, *others):
            self.finish(proc)
        self.assert_slots_free()


if __name__ == '__main__':
    unittest.main()
