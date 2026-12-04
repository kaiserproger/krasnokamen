"""Disk exhaustion guard in mem-run.sh: python3 tools/dev/test_disk_guard.py

Owner D127 replaced a launch budget with a 20 GiB exhaustion floor. Ordinary
admission below the reclaim threshold (default 300 GiB) still runs the collector
and rechecks free space.

Each runner has a private target pool, lock directory, slice and watchdog.
The nested cases script their two df readings and drive the real collector on
small, expendable fixture files; they never depend on the host being nearly full.
"""

from __future__ import annotations

import fcntl
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
# Everything mem-run.sh sources or executes beside itself; copies of optional ones are skipped.
SIBLINGS = ('slot-select.sh', 'release-build-policy.sh', 'slot-gc', 'slot-lock.py', 'mem-run-guard.py',
            'heavy-watchdog.py', 'measurement-window.py', 'measurement-windows', 'reserved_cpus.py', 'sccache.sh')


class DiskGuard(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = self.root = Path(tmp.name)
        slice_name = f'memdisk{os.getpid()}.slice'
        subprocess.run(['systemctl', '--user', 'start', slice_name], check=True)
        self.addCleanup(subprocess.run, ['systemctl', '--user', 'stop', slice_name], check=False)
        watchdog = f'memdisk{os.getpid()}-watchdog'
        self.addCleanup(subprocess.run, ['systemctl', '--user', 'stop', watchdog + '.service'], check=False)
        source = (HERE / 'mem-run.sh').read_text()
        self.assertIn('dir=/tmp/solaris-mem-slots', source)
        self.assertIn('slice=solaris-heavy.slice', source)
        source = source.replace('dir=/tmp/solaris-mem-slots', f'dir={root}/state', 1)
        source = source.replace('slice=solaris-heavy.slice', f'slice={slice_name}', 1)
        source = source.replace('solaris-heavy-watchdog', watchdog)
        self.runner = root / 'mem-run.sh'
        self.runner.write_text(source)
        self.runner.chmod(0o755)
        for name in SIBLINGS:
            if (HERE / name).exists():
                shutil.copy(HERE / name, root)
        (root / 'wtlib.py').symlink_to(HERE / 'wtlib.py')
        (root / 'targets' / 'slot-a').mkdir(parents=True)
        self.env = os.environ.copy()
        self.env.update(CARGO_TARGET_DIR=str(root / 'targets' / 'slot-a'),
                        KRASNOKAMEN_SLOT_TARGETS=str(root / 'targets'),
                        # Off by default; the cases below opt in.
                        KRASNOKAMEN_DISK_GC_BELOW_GB='0', KRASNOKAMEN_DISK_REFUSE_BELOW_GB='0')

    def run_true(self, *flags: str, **env: str):
        return subprocess.run([str(self.runner), *flags, '-m', '1G', 'true'], env=self.env | env,
                              capture_output=True, text=True, timeout=120)

    def test_refuses_below_the_hard_floor_before_starting_anything(self) -> None:
        done = self.run_true(KRASNOKAMEN_DISK_REFUSE_BELOW_GB='100000')
        self.assertEqual(done.returncode, 75, done.stderr)
        self.assertIn('exhaustion guard', done.stderr)
        self.assertIn('refusing to start', done.stderr)
        self.assertNotIn('mem-run: scope', done.stderr, 'the refusal must precede slot selection and the scope')

    def test_a_measurement_lane_is_also_refused_below_the_floor(self) -> None:
        done = self.run_true('-x', KRASNOKAMEN_DISK_REFUSE_BELOW_GB='100000', KRASNOKAMEN_WINDOW_OVERRIDE='1')
        self.assertEqual(done.returncode, 75, done.stderr)
        self.assertIn('exhaustion guard', done.stderr)

    def test_runs_slot_gc_below_the_gc_threshold_and_starts_anyway(self) -> None:
        done = self.run_true(KRASNOKAMEN_DISK_GC_BELOW_GB='100000')
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn('running slot-gc --delete on idle slots', done.stderr)
        self.assertIn('mem-run: scope', done.stderr)

    def test_allows_a_command_above_both_thresholds(self) -> None:
        done = self.run_true()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertNotIn('slot-gc', done.stderr)
        self.assertNotIn('exhaustion guard', done.stderr)
        self.assertIn('mem-run: scope', done.stderr)

    def test_the_first_pooled_slot_is_created_below_the_reclaim_threshold(self) -> None:
        # Advisor/D127: free space must never refuse a launch. An empty pool with the reclaim
        # threshold far above this host's free space still gets slot-a.
        empty = self.root / 'targets-empty'
        empty.mkdir()
        done = self.run_true(KRASNOKAMEN_SLOT_TARGETS=str(empty), CARGO_TARGET_DIR='',
                             KRASNOKAMEN_DISK_GC_BELOW_GB='100000')
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue((empty / 'slot-a' / '.krasnokamen-tree').is_file(), done.stderr)
        self.assertIn(f'target={empty}/slot-a', done.stderr)

    def test_a_non_integer_threshold_is_refused_not_evaluated(self) -> None:
        done = self.run_true(KRASNOKAMEN_DISK_GC_BELOW_GB='lots')
        self.assertEqual(done.returncode, 75, done.stderr)
        self.assertIn('must be whole GiB', done.stderr)
        self.assertNotIn('mem-run: scope', done.stderr)

    def run_nested(self, before: int, after: int, *,
                   warm: bool = True, explicit: bool = False) -> subprocess.CompletedProcess[str]:
        root = self.root
        targets = root / 'targets'
        tree = root / 'control'
        tree.mkdir()
        cache_tree = tree if warm else root / 'previous'
        cache_tree.mkdir(exist_ok=True)
        for letter in ('abcd' if warm else 'abd'):
            slot = targets / f'slot-{letter}'
            slot.mkdir(exist_ok=True)
            (slot / 'artifact').write_text(letter)
        (targets / 'slot-b' / '.krasnokamen-tree').write_text(f'{cache_tree}\n')

        bin_dir = root / 'bin'
        bin_dir.mkdir()
        df = bin_dir / 'df'
        df.write_text('''#!/bin/bash
if [ -f "$GC_TRACE" ]; then free=$FREE_AFTER; else free=$FREE_BEFORE; fi
printf 'Avail\\n%sG\\n' "$free"
''')
        df.chmod(0o755)
        gc = root / 'slot-gc'
        gc.rename(root / 'slot-gc-real')
        gc.write_text('''#!/bin/bash
set -eu
if [ -e "/proc/$$/fd/7" ] || [ -e "/proc/$$/fd/8" ]; then
  echo 'collector inherited target locks' >&2
  exit 1
fi
printf '%s\\n' "$@" > "$GC_TRACE"
exec "${0%/*}/slot-gc-real" --work "${0%/*}" "$@"
''')
        gc.chmod(0o755)

        # A separate runner owns D throughout reclamation. The real parent
        # runner independently holds A; the nested runner must choose B for
        # the distinct checkout after dropping the inherited Cargo target.
        state = root / 'state'
        state.mkdir()
        env = self.env | {
            'PATH': f'{bin_dir}:{self.env["PATH"]}',
            'FREE_BEFORE': str(before), 'FREE_AFTER': str(after),
            'GC_TRACE': str(root / 'gc-trace'), 'COMMAND_TRACE': str(root / 'command-trace'),
            'NESTED_TARGET': str(targets / 'slot-b') if explicit else '',
        }
        with (state / 'd').open('a') as foreign:
            fcntl.flock(foreign, fcntl.LOCK_EX)
            return subprocess.run(
                [str(self.runner), '-m', '1G', 'bash', '-ec', '''
cd "$1"
target=()
[ -z "$NESTED_TARGET" ] || target+=("CARGO_TARGET_DIR=$NESTED_TARGET")
exec env -u CARGO_TARGET_DIR KRASNOKAMEN_DISK_GC_BELOW_GB=100000 \\
  KRASNOKAMEN_DISK_REFUSE_BELOW_GB=20 "$2" -m 1G env "${target[@]}" bash -ec '
    test ! -e "/proc/$$/fd/7"
    test ! -e "/proc/$$/fd/8"
    printf "%s\\n" "$CARGO_TARGET_DIR" > "$COMMAND_TRACE"
  '
''', '_', str(tree), str(self.runner)],
                env=env, capture_output=True, text=True, timeout=30)

    def assert_slot_artifact(self, letter: str) -> None:
        artifact = self.root / 'targets' / f'slot-{letter}' / 'artifact'
        self.assertTrue(artifact.is_file(), f'slot-{letter} artifact was reclaimed')
        self.assertEqual(artifact.read_text(), letter)

    def assert_target_locks_released(self) -> None:
        for name in ('a', 'a.use', 'b', 'b.use', 'c', 'c.use', 'd'):
            subprocess.run(['flock', '-w', '5', str(self.root / 'state' / name), 'true'],
                           check=True, timeout=6)

    def test_nested_guard_preserves_warm_slot_and_reclaims_other_idle_slots(self) -> None:
        done = self.run_nested(before=21, after=21)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual((self.root / 'command-trace').read_text().strip(),
                         str(self.root / 'targets' / 'slot-b'))
        self.assertIn('heavy_slot=nested', done.stderr)
        for letter in 'abd':
            self.assert_slot_artifact(letter)
            self.assertIn(f'slot-{letter}: busy (pool lock held)', done.stderr)
        self.assertIn('rotation: evicted slot-c everything except tmp/', done.stderr)
        self.assertFalse((self.root / 'targets' / 'slot-c' / 'artifact').exists())
        self.assert_target_locks_released()

    def test_cold_nested_guard_reclaims_the_only_idle_slot_before_selecting_it(self) -> None:
        done = self.run_nested(before=21, after=21, warm=False)
        self.assertEqual(done.returncode, 0, done.stderr)
        slot = self.root / 'targets' / 'slot-b'
        self.assertFalse((slot / 'artifact').exists(), f'cold cache survived reclamation:\n{done.stderr}')
        self.assertIn('rotation: evicted slot-b everything except tmp/', done.stderr)
        self.assertEqual((self.root / 'command-trace').read_text().strip(), str(slot))
        self.assertEqual((slot / '.krasnokamen-tree').read_text().strip(), str(self.root / 'control'))
        for letter in 'ad':
            self.assert_slot_artifact(letter)
        self.assert_target_locks_released()

    def test_explicit_warm_target_is_leased_before_gc(self) -> None:
        done = self.run_nested(before=21, after=21, explicit=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assert_slot_artifact('b')
        self.assertIn('rotation: evicted slot-c everything except tmp/', done.stderr)

    def test_explicit_foreign_target_is_selected_after_gc(self) -> None:
        done = self.run_nested(before=21, after=21, warm=False, explicit=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn('rotation: evicted slot-b everything except tmp/', done.stderr)
        self.assertEqual((self.root / 'command-trace').read_text().strip(),
                         str(self.root / 'targets' / 'slot-b'))

    def test_nested_guard_refuses_below_floor_before_reclamation(self) -> None:
        done = self.run_nested(before=19, after=21)
        self.assertEqual(done.returncode, 75, done.stderr)
        self.assertIn('below the 20G exhaustion guard (owner D127)', done.stderr)
        self.assertEqual(done.stderr.count('mem-run: scope '), 1, done.stderr)
        for name in ('command-trace', 'gc-trace'):
            self.assertFalse((self.root / name).exists())
        for letter in 'abcd':
            self.assert_slot_artifact(letter)
        self.assert_target_locks_released()

    def test_nested_guard_rechecks_floor_after_reclaiming_other_slots(self) -> None:
        done = self.run_nested(before=21, after=19)
        self.assertEqual(done.returncode, 75, done.stderr)
        self.assertIn('after slot-gc, below the 20G exhaustion guard', done.stderr)
        self.assertEqual(done.stderr.count('mem-run: scope '), 1, done.stderr)
        self.assertTrue((self.root / 'gc-trace').is_file())
        self.assertFalse((self.root / 'command-trace').exists())
        self.assertFalse((self.root / 'targets' / 'slot-c' / 'artifact').exists())
        for letter in 'abd':
            self.assert_slot_artifact(letter)
        self.assert_target_locks_released()


if __name__ == '__main__':
    unittest.main()
