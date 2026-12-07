"""A cancelled scope must end even when a descendant ignores SIGTERM (#G5, CS341).

Real scope, real guardian: a targeted TERM to the wrapper used to leave it in `wait` forever,
holding the scope, because only the direct child got the signal.
"""
import os
import select
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
IGNORING = r'''
import os, signal
signal.signal(signal.SIGTERM, signal.SIG_IGN)
pid = os.fork()
if pid == 0:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    signal.pause()
    os._exit(0)
cg = open('/proc/self/cgroup').read().strip().split('::', 1)[1]
print(f'{pid} {os.getpid()} {os.getppid()} {cg}', flush=True)
os.waitpid(pid, 0)
'''
HONOURING = r'''
import os, signal, sys
signal.signal(signal.SIGTERM, lambda *_: sys.exit(23))
cg = open('/proc/self/cgroup').read().strip().split('::', 1)[1]
print(f'- {os.getpid()} {os.getppid()} {cg}', flush=True)
signal.pause()
'''

COUNTING = r'''
import os, signal
terms = 0
def handler(*_):
    global terms
    terms += 1
    open(os.environ['TEST_TERM_LOG'], 'w').write(str(terms))
signal.signal(signal.SIGTERM, handler)
cg = open('/proc/self/cgroup').read().strip().split('::', 1)[1]
print(f'- {os.getpid()} {os.getppid()} {cg}', flush=True)
while True:
    signal.pause()   # outlive the forwarding pass by staying alive until the guardian kills the scope
'''


def wait_scope_empty(cg: str, timeout: float = 60) -> None:
    """Wait on the scope's cgroup.events until `populated 0` (or the cgroup is gone)."""
    path = Path('/sys/fs/cgroup') / cg.lstrip('/') / 'cgroup.events'
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            fd = os.open(path, os.O_RDONLY)
        except FileNotFoundError:
            return
        try:
            poller = select.poll()
            poller.register(fd, select.POLLPRI | select.POLLERR)
            os.lseek(fd, 0, os.SEEK_SET)
            if b'populated 0\n' in os.read(fd, 4096):
                return
            poller.poll(max(0, int((deadline - time.monotonic()) * 1000)))
        finally:
            os.close(fd)
    raise AssertionError(f'the scope {cg} never emptied (cgroup.events did not report populated 0)')


def wait_pid_exit(pid: int, timeout: float = 10) -> bool:
    """True once `pid` is gone; waits on a pidfd, never on a sleep loop."""
    try:
        fd = os.pidfd_open(pid)
    except ProcessLookupError:
        return True
    try:
        poller = select.poll()
        poller.register(fd, select.POLLIN)
        return bool(poller.poll(int(timeout * 1000)))
    finally:
        os.close(fd)


class CancelledScopeTests(unittest.TestCase):
    def sandbox(self):
        """A private mem-run.sh with its own state dir, slice and watchdog name."""
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        slice_name = f'memtest{os.getpid()}.slice'
        subprocess.run(['systemctl', '--user', 'start', slice_name], check=True)
        self.addCleanup(subprocess.run, ['systemctl', '--user', 'stop', slice_name], check=False)
        watchdog = f'memtest{os.getpid()}-watchdog'
        self.addCleanup(subprocess.run, ['systemctl', '--user', 'stop', watchdog + '.service'], check=False)
        source = (HERE / 'mem-run.sh').read_text()
        source = source.replace('dir=/tmp/solaris-mem-slots', f'dir={root}/state', 1)
        source = source.replace('slice=solaris-heavy.slice', f'slice={slice_name}', 1)
        source = source.replace('solaris-heavy-watchdog', watchdog)
        runner = root / 'mem-run.sh'
        runner.write_text(source)
        runner.chmod(0o755)
        for name in ('slot-select.sh', 'slot-lock.py', 'heavy-watchdog.py', 'release-build-policy.sh',
                     'measurement-window.py', 'measurement-windows', 'mem-run-guard.py', 'reserved_cpus.py'):
            shutil.copy(HERE / name, root)
        (root / 'targets' / 'slot-a').mkdir(parents=True)
        env = {**os.environ, 'CARGO_TARGET_DIR': str(root / 'targets' / 'slot-a'),
               'KRASNOKAMEN_SLOT_TARGETS': str(root / 'targets'),
               'KRASNOKAMEN_DISK_GC_BELOW_GB': '0', 'KRASNOKAMEN_DISK_REFUSE_BELOW_GB': '0',
               'KRASNOKAMEN_MEMRUN_CANCEL_GRACE': '1'}
        return root, runner, env

    def start(self, runner, env, *, child, compile=False):
        """Start one scope and return (process, grandchild, child, wrapper, cgroup) at its first line."""
        if compile:
            binary = runner.parent / 'bin'
            binary.mkdir(exist_ok=True)
            (binary / 'cargo').write_text('#!/usr/bin/env bash\nexec python3 -c "$TEST_CHILD"\n')
            (binary / 'cargo').chmod(0o755)
            env = {**env, 'PATH': f'{binary}:{env["PATH"]}', 'TEST_CHILD': child}
            argv = [str(runner), '-m', '1G', 'cargo', 'test']
        else:
            argv = [str(runner), '-m', '1G', 'python3', '-c', child]
        proc = subprocess.Popen(argv, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True)
        self.addCleanup(self.stop, proc)
        if not select.select([proc.stdout], [], [], 120)[0]:
            _, error = proc.communicate(timeout=30)
            self.fail(f'scope command did not start: {error[-2000:]}')
        line = proc.stdout.readline().strip()
        self.assertTrue(line, 'scope command did not start')
        grandchild, child_pid, wrapper, cg = line.split()
        return proc, grandchild, child_pid, wrapper, cg

    def stop(self, proc):
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=10)
        for stream in (proc.stdin, proc.stdout, proc.stderr):
            if stream:
                stream.close()

    def scope_kill(self, cg):
        subprocess.run(['systemctl', '--user', 'kill', '--kill-whom=all', '--signal=KILL',
                        cg.rsplit('/', 1)[-1]], stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, check=False)

    def test_a_term_ignoring_descendant_does_not_hold_the_scope(self):
        root, runner, env = self.sandbox()
        proc, grandchild, child, wrapper, cg = self.start(runner, env, child=IGNORING)
        # The wrapper is the inner scope bash: a targeted TERM, exactly what an agent
        # cancelling one job by pid does. Only the direct child used to receive it.
        os.kill(int(wrapper), signal.SIGTERM)
        try:
            # The cgroup's own event is the primary signal; the wrapper's exit is awaited after it.
            wait_scope_empty(cg, timeout=45)
            proc.wait(timeout=10)
        except (AssertionError, subprocess.TimeoutExpired):
            self.scope_kill(cg)
            self.fail('the cancelled scope never ended: a TERM-ignoring descendant held the '
                      'wrapper and the scope (pre-fix behaviour)')
        self.assertNotEqual(proc.returncode, 0, 'a cancelled command is not a successful run')
        for pid in (grandchild, child):
            if pid == '-':
                continue
            # The scope is empty; a task an init has not reaped yet is already dead and takes no CPU.
            if not wait_pid_exit(int(pid), timeout=10):
                self.fail(f'process {pid} survived in {cg} after the scope emptied')

    def test_a_term_honouring_child_ends_the_scope_before_the_escalation(self):
        # Companion check: it is green in the control too (the forwarding sweep also TERMs this
        # child), so it proves "the scope ends without escalation", not direct-child-first. That
        # ordering is test_a_cancelled_child_receives_exactly_one_term's claim.
        root, runner, env = self.sandbox()
        env['KRASNOKAMEN_MEMRUN_CANCEL_GRACE'] = '60'
        proc, _, child, wrapper, cg = self.start(runner, env, child=HONOURING)
        os.kill(int(wrapper), signal.SIGTERM)
        try:
            # Well inside the 60 s escalation window: only the forwarded TERM can end this scope.
            proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            self.scope_kill(cg)
            self.fail('a TERM-honouring child did not end its scope without the guardian escalation')
        wait_scope_empty(cg)
        self.assertEqual(proc.returncode, 23,
                         'the wrapper must report the child status the trap could have reaped past')

    def test_a_cancelled_child_receives_exactly_one_term(self):
        # ReviewD123Harness2 item 2: the wrapper TERMed the direct child and then TERMed it again in
        # the cgroup.procs sweep; the harness turns every TERM into KeyboardInterrupt, so the second
        # could cut a result.json write. The sweep must skip the child it already signalled.
        root, runner, env = self.sandbox()
        log = root / 'terms'
        proc, _, _, wrapper, cg = self.start(runner, {**env, 'TEST_TERM_LOG': str(log)}, child=COUNTING)
        os.kill(int(wrapper), signal.SIGTERM)
        try:
            proc.wait(timeout=45)
        except subprocess.TimeoutExpired:
            self.scope_kill(cg)
            self.fail('the cancelled counting child never ended')
        wait_scope_empty(cg)
        self.assertTrue(log.exists(), 'the child never ran its TERM handler')
        self.assertEqual(log.read_text().strip(), '1',
                         'the direct child got the cancellation TERM exactly once')

    def test_a_cancelled_cargo_scope_releases_its_admission_slot(self):
        root, runner, env = self.sandbox()
        proc, grandchild, child, wrapper, cg = self.start(runner, env, child=IGNORING, compile=True)
        probe = [str(root / 'state' / 'heavy-slot-a.lock'), 'sleep', '0']
        held = subprocess.run(['flock', '-n', '-E', '99', *probe], check=False, timeout=10)
        self.assertEqual(held.returncode, 99, 'running cargo scope did not hold an admission slot')
        os.kill(int(wrapper), signal.SIGTERM)
        try:
            proc.wait(timeout=45)
            wait_scope_empty(cg)
        except subprocess.TimeoutExpired:
            self.scope_kill(cg)
            self.fail('the cancelled cargo scope never ended')
        subprocess.run(['flock', '-w', '10', *probe], check=True, timeout=11)

    def test_long_tmpdir_does_not_prevent_guardian_start(self):
        root, runner, env = self.sandbox()
        scratch = root / ('worktree-' * 16)
        scratch.mkdir()
        child = (
            "from pathlib import Path; import tempfile; "
            "Path(tempfile.gettempdir(), 'child-output').write_text('scoped')"
        )
        result = subprocess.run(
            [str(runner), '-m', '1G', 'python3', '-c', child],
            env={**env, 'TMPDIR': str(scratch)}, capture_output=True, text=True, timeout=35,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((scratch / 'child-output').read_text(), 'scoped')


if __name__ == '__main__':
    unittest.main()
