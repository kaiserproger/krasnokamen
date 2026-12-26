"""Bug-ledger tools: ``ledger probe`` classifies rows on the current tree and
``ledger promote`` is the only way a row becomes ``fixed``.

The ledger is one file per row, ``docs/bugs/rows/<ID>.toml`` (a row edit touches one
small file instead of a 7000-line table). ``ledger show``/``list``/``edit`` read and
write a row, ``ledger split`` converts a single-file ledger and verifies every row.

Both reuse the check construction of ``regressions`` (one source of truth for what
a registered ref runs and what its receipt must show).
"""
from __future__ import annotations

import argparse
import ast
from collections import Counter, defaultdict
import contextlib
import functools
import datetime
import errno
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import tomllib

from . import client_build, control_diff, regressions
from .quirk_parity import guard as oracle_guard
from .runtime import REPO_ROOT, main_checkout, sibling_root

GREEN, RED, UNRUNNABLE, NEEDS_CLIENT = 'green', 'red', 'unrunnable', 'needs-real-client'
ARTIFACT_ROOT = REPO_ROOT / '.analysis' / 'validation'


class Refused(Exception):
    """A promotion precondition failed; the message is the stated reason."""


# A client-repository fix whose guard a client unit test observes: no scene assertion can flip on it,
# so its pair is the test red with the fix's production hunks reversed and green on the fix
# (OWNER-DECISIONS-NEEDED CL-7 option (a)).
CLIENT_TEST_PREFIX = 'client-test:'
CLIENT_GATE_PREFIX = 'client-gate:'
LOADER_FIX_PREFIX = 'loader:'


# ----------------------------------------------------------------- ledger rows

ROW_DIR = 'docs/bugs/rows'
_BLOCK_HEAD = re.compile(r'(?m)^(?=\[\[bug\]\][ \t]*$)')
# Fields `ledger edit` refuses: they have exactly one writer each (`ledger promote`, the file name).
IMMUTABLE = {
    'id': 'the id is the row file name',
    'status': 'only `python3 -m tools.harness ledger promote` sets a status',
    'promotion': 'only `python3 -m tools.harness ledger promote` records a promotion',
}


def rows_dir(root=REPO_ROOT):
    """The per-row ledger directory: one `[[bug]]` table per file, named `<ID>.toml`."""
    return root / ROW_DIR


def row_path(root, ident):
    """The file holding row `ident`; rows never move, so ids and paths cannot drift apart."""
    return rows_dir(root) / f'{ident}.toml'


def _relative(root, path):
    try:
        return path.relative_to(root).as_posix()
    except ValueError:
        return str(path)


def _row_blocks(text):
    """(preamble, [(id, block text)]) of a ledger document; the preamble may only hold comments.

    A block keeps the exact text of its `[[bug]]` table, comments and multi-line strings
    included, so a file split round-trips byte for byte.
    """
    parts = _BLOCK_HEAD.split(text)
    preamble, blocks = parts[0], parts[1:]
    for line in preamble.splitlines():
        if line.strip() and not line.lstrip().startswith('#'):
            raise ValueError(f'ledger: text before the first [[bug]] row must be comments only, not {line.strip()[:60]!r}')
    rows = []
    for block in blocks:
        table = tomllib.loads(block)
        if set(table) != {'bug'} or not isinstance(table['bug'], list) or len(table['bug']) != 1:
            raise ValueError('ledger: every [[bug]] block must hold exactly one row and nothing else')
        ident = table['bug'][0].get('id')
        if not isinstance(ident, str) or not ident:
            raise ValueError('ledger: a row has no string id')
        rows.append((ident, block.rstrip('\n') + '\n'))
    return preamble, rows


def load_rows(root=REPO_ROOT):
    """Every ledger row in file-name order; ValueError names the offending file.

    One row per `<ID>.toml`, the file name is the row id, and nothing else may live in
    the file: ids stay unique across the directory without reading a 6000-line table.
    """
    directory = rows_dir(root)
    files = sorted(directory.glob('*.toml')) if directory.is_dir() else []
    if not files:
        raise ValueError(f'{ROW_DIR}: no ledger rows (expected one <ID>.toml per bug)')
    rows, seen = [], {}
    for path in files:
        name = _relative(root, path)
        try:
            parsed = tomllib.loads(path.read_text(encoding='utf-8'))
        except tomllib.TOMLDecodeError as error:
            raise ValueError(f'{name}: {error}') from None
        if set(parsed) != {'bug'} or not isinstance(parsed['bug'], list) or len(parsed['bug']) != 1:
            raise ValueError(f'{name}: must hold exactly one [[bug]] row and nothing else')
        row = parsed['bug'][0]
        ident = row.get('id')
        if not isinstance(ident, str) or not ident:
            raise ValueError(f'{name}: no string id')
        if path.stem != ident:
            raise ValueError(f'{name}: the file name must be {ident}.toml, not {path.name}')
        if ident in seen:
            raise ValueError(f'{name}: duplicate id {ident}, also in {seen[ident]}')
        seen[ident] = name
        rows.append(row)
    return rows


def document(root=REPO_ROOT):
    """Every row assembled into one TOML document (what `ledger show` with no id prints)."""
    return '\n'.join(row_path(root, row['id']).read_text(encoding='utf-8').rstrip('\n')
                     for row in load_rows(root)) + '\n'


def write_rows(root, text):
    """Write a ledger document as one row file per row; row files absent from `text` are removed."""
    _, rows = _row_blocks(text)
    idents = {ident for ident, _ in rows}
    if len(idents) != len(rows):
        raise ValueError('ledger: the document holds a duplicate id')
    directory = rows_dir(root)
    directory.mkdir(parents=True, exist_ok=True)
    for ident, block in rows:
        row_path(root, ident).write_text(block, encoding='utf-8')
    for stale in sorted(directory.glob('*.toml')):
        if stale.stem not in idents:
            stale.unlink()
    return idents


def split(root=REPO_ROOT, source=None):
    """Convert the single-file ledger into row files; verified row for row, then the source is removed.

    Re-runnable: the single file is authoritative, so running it again on a newer
    `docs/bugs/ledger.toml` rewrites the rows and reports a mismatch instead of a half-move.
    """
    source = Path(source) if source is not None else root / 'docs/bugs/ledger.toml'
    if not source.is_file():
        raise Refused(f'{source}: no single-file ledger to split')
    text = source.read_text(encoding='utf-8')
    parsed = tomllib.loads(text)
    if set(parsed) != {'bug'} or not isinstance(parsed['bug'], list) or not parsed['bug']:
        raise Refused(f'{source}: must hold a nonempty [[bug]] array and no other tables')
    _, blocks = _row_blocks(text)
    write_rows(root, text)
    before = {row['id']: row for row in parsed['bug']}
    after = {row['id']: row for row in load_rows(root)}
    if after != before:
        differ = sorted(set(before) ^ set(after)) or sorted(i for i in before if before[i] != after[i])
        raise Refused(f'{ROW_DIR}: rows differ from {source} after the split ({", ".join(differ[:5])}); '
                      'the single file is kept')
    for ident, block in blocks:
        if row_path(root, ident).read_text(encoding='utf-8') != block:
            raise Refused(f'{ROW_DIR}/{ident}.toml: text differs from its block in {source}; '
                          'the single file is kept')
    source.unlink()
    return len(blocks)


def show(root, ident, field=None):
    """The text of one row file, or one field of it (`--field`); Refused when the row is absent."""
    path = row_path(root, ident)
    if not path.is_file():
        raise Refused(f'{ident}: no row file {_relative(root, path)}; `ledger list` shows the ids')
    text = path.read_text(encoding='utf-8')
    if field is None:
        return text
    row = tomllib.loads(text)['bug'][0]
    if field not in row:
        raise Refused(f'{ident}: no field {field}')
    value = row[field]
    return value if isinstance(value, str) else json.dumps(value)


def _key_line(text, key):
    """Index of the row's own `key = ...` line, outside any multi-line string, or None."""
    inside = ''
    for index, line in enumerate(text.splitlines(keepends=True)):
        if inside:
            inside = '' if line.count(inside) % 2 else inside
            continue
        if re.match(rf'^{re.escape(key)}[ \t]*=', line):
            return index
        for quote in ('"""', "'''"):
            if line.count(quote) % 2:
                inside = quote
                break
    return None


def edit(root, ident, assignments, *, dry_run=False):
    """Set fields of one row (`--set key=value`), validated by re-parsing the row.

    `id`, `status` and `promotion` are refused: they have exactly one writer each
    (the file name, `ledger promote`), so a hand edit cannot fake a promotion.
    """
    path = row_path(root, ident)
    if not path.is_file():
        raise Refused(f'{ident}: no row file {_relative(root, path)}; `ledger list` shows the ids')
    text = path.read_text(encoding='utf-8')
    known = regressions.REQUIRED | regressions.OPTIONAL
    for assignment in assignments:
        key, separator, value = assignment.partition('=')
        key, value = key.strip(), value.strip()
        if not separator or not key or not value:
            raise Refused(f'{ident}: --set {assignment!r} is not `key = value`')
        if key in IMMUTABLE:
            raise Refused(f'{ident}: {key} is not editable here: {IMMUTABLE[key]}')
        if key not in known:
            raise Refused(f'{ident}: unknown field {key} ({", ".join(sorted(known))})')
        replacement = f'{key} = {value}\n'
        index = _key_line(text, key)
        if index is None:
            text = text.rstrip('\n') + '\n' + replacement
        else:
            lines = text.splitlines(keepends=True)
            lines[index] = replacement
            text = ''.join(lines)
        try:
            row = tomllib.loads(text)['bug'][0]
        except (tomllib.TOMLDecodeError, KeyError, IndexError) as error:
            raise Refused(f'{ident}: {key} = {value} is not a valid row value ({error})') from None
        if row.get('id') != ident:
            raise Refused(f'{ident}: the edit would change the row id')
    if not dry_run:
        path.write_text(text, encoding='utf-8')
    return text


def _git(root, *args, stdin=None, check=True):
    done = subprocess.run(['git', '-C', str(root), *args], input=stdin, capture_output=True, check=False)
    if check and done.returncode:
        raise Refused(f"git {' '.join(args[:3])} failed: {done.stderr.decode(errors='replace').strip()}")
    return done.returncode, done.stdout.decode(errors='surrogateescape')


def _artifact_ctx(kind):
    from .profiles import ProfileContext

    ARTIFACT_ROOT.mkdir(parents=True, exist_ok=True)
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime('%Y%m%dT%H%M%S')
    return ProfileContext(Path(tempfile.mkdtemp(prefix=f'{stamp}-ledger-{kind}-', dir=ARTIFACT_ROOT)))


# ------------------------------------------------------------------ running refs


def _exec(ctx, argv, tag, tree, env):
    """Run one command in `tree`; return (exited_zero, log_text)."""
    from . import profiles

    name = f'ledger-{len(ctx.logs)}-{tag}.log'
    try:
        profiles._run_command(argv, ctx, name, cwd=tree, env=env)
        ok = True
    except RuntimeError:
        ok = False
    log = ctx.artifact_dir / name
    return ok, log.read_text(errors='replace') if log.exists() else ''


_RESULT_LINE = re.compile(r'^\s+([A-Z][A-Z ]*?)\s+\[\s*[\d.]+s\]\s+(?:\(\s*\d+/\d+\)\s+)?(\S+)\s+(\S+)\s*$', re.MULTILINE)
_PANIC_LINE = re.compile(r"panicked at ([^\s:]+):(\d+)")
# A test body's `.unwrap()` panics through #[track_caller] at the test's own line, but it is a setup
# failure, not an assertion: no control kind may accept it as evidence.
_SETUP_PANIC = re.compile(r'^called `(?:Option|Result)::(unwrap|expect|unwrap_err|expect_err)')
# Confirmed fixture-setup failures the harness's own tests produced: a shared registry or world
# builder panics before the registered test body runs (ReviewD123Harness, Mechanics rows: the control
# was red, but at `Registry("invalid map color registry")` from a fixture, not at an assertion).
_FIXTURE_PANICS = (
    re.compile(r'registry loads', re.IGNORECASE),
    re.compile(r'invalid map color registry', re.IGNORECASE),
    re.compile(r'\btest_registry\('),
    re.compile(r'\bfixture_store\('),
)
_RUST_ASSERT = r'(?:assert(?:_eq|_ne)?|debug_assert(?:_eq|_ne)?)\s*!\s*[\(\[\{]'
_ASSERT_MACRO = re.compile(rf'\b{_RUST_ASSERT}')
_ASSERT_OPERATOR = re.compile(
    r'(?<![A-Za-z0-9_#])(?:::)?(?:(?:r#)?[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*'
    r'(?:assert(?:_[A-Za-z0-9_]+)?|debug_assert(?:_[A-Za-z0-9_]+)?|panic)\s*!\s*[\(\[\{]')
_ASSERT_LINE = re.compile(rf'\b(?:{_RUST_ASSERT}|panic\s*!\s*[\(\[\{{])')
# A source line that *begins* with an assert macro is the assertion itself whatever message it
# carries: `assert!(cond, "custom text")` panics with that text, not with "assertion failed"
# (REVIEW-wave2-10 minor 4). `panic!` is deliberately not line-start evidence: a setup
# `panic!("world fixture missing")` on its own line must keep the message rule below, or a fixture
# death would pass as a proving red (REVIEW-wave2-11 minor-6). The message-based rule also stays
# for an assert nested inside an `expect(...)`, where the line belongs to the unwrap.
_ASSERT_LINE_START = re.compile(rf'^\s*{_RUST_ASSERT}')
_ASSERT_MESSAGE = re.compile(r'^(assertion|assert\b|explicit panic|panicked at)', re.IGNORECASE)
_UNWRAP_LINE = re.compile(r'\.(?:unwrap|expect)\s*\(')

FIXTURE_FAILURE = 'fixture-failure'
UNPROVEN_PANIC = 'unproven-panic'


def _panic_locations(text):
    """{(crate, test name): (file, line, message, column)} of captured panics."""
    locations = {}
    current = None
    ambiguous = set()
    lines = text.splitlines()
    for index, line in enumerate(lines):
        result = _RESULT_LINE.match(line)
        if result:
            current = ((result.group(2).split('::', 1)[0], result.group(3))
                       if result.group(1) == 'FAIL' else None)
            continue
        match = _PANIC_LINE.search(line)
        if match is None or current is None or current in ambiguous:
            continue
        message = lines[index + 1].strip() if index + 1 < len(lines) else ''
        column_match = re.match(r':([1-9][0-9]*)(?=[:\s]|$)', line[match.end():])
        column = int(column_match.group(1)) if column_match else None
        location = (match.group(1), int(match.group(2)), message, column)
        if current in locations and locations[current] != location:
            del locations[current]
            ambiguous.add(current)
        else:
            locations[current] = location
    return locations


def _panic_class(tree, location, message):
    """'assertion' | 'fixture' for a panic a cargo test emitted, from its message and source line.

    (a) a confirmed fixture/setup panic (registry or world builder, a `#[track_caller]`
    unwrap/expect) is `fixture`: the registered test body never ran its assertion.
    (b) a panic whose source line is an assert macro (or an explicit `panic!`) is `assertion`; a
    shared helper inside a `*_tests.rs` file counts, so a helper assert is not rejected, and so does
    an inline `#[cfg(test)] mod` inside a production file, read at the control tree's line. The macro is
    recognised from the source line alone: a Rust `assert!(cond, "msg")` panics with exactly `msg`, so
    a custom message never needs a special prefix.
    (c) anything else is `unknown` and the promotion must name its file:line as the proving
    assertion (ReviewD123Harness, fixture-panic rule)."""
    file, line = location
    if any(pattern.search(message or '') for pattern in _FIXTURE_PANICS) or _SETUP_PANIC.match(message or ''):
        return 'fixture'
    try:
        source_text = (Path(tree) / file).read_text(errors='surrogateescape')
    except OSError:
        return 'unknown'
    lines = source_text.splitlines()
    if not 1 <= line <= len(lines):
        return 'unknown'
    if not _TEST_PATH.search(file):
        # An inline `#[cfg(test)] mod` is the oracle even in a production file (settlements/ui_text.rs:
        # the reversed tree's `assert_ne!` there); an assert in the production code beside it, or in a
        # shared test-support module, is not (ReviewD123Harness3 N3b). The reverse hunks shift these
        # line numbers, so the range is read from the same tree the panic came from.
        try:
            in_test_module = any(first <= line <= last for first, last in _rust_test_ranges(source_text))
        except Refused:
            in_test_module = False
        if not in_test_module:
            # An assert macro in production code (even in a test-support module outside _TEST_PATH) is not
            # evidence about the oracle: class (c) (ReviewD123Harness3 N3b).
            return 'unknown'
    source = lines[line - 1]
    # A line that opens with an assert macro is the assertion itself; its custom message is not
    # "assertion failed" but it is still the macro's own panic (REVIEW-wave2-10 minor 4).
    if _ASSERT_LINE_START.search(source):
        return 'assertion'
    # A line that is an unwrap/expect (with #[track_caller] the test's own line) is only an assertion
    # when the panic message says so (an `assert_eq!` inside `expect(...)`); otherwise it is class (c).
    if _UNWRAP_LINE.search(source) and not _ASSERT_MESSAGE.match(message or ''):
        return 'unknown'
    if _ASSERT_MACRO.search(source):
        # An assert macro at the panicking line is the assertion itself, whatever its custom
        # message says: `assert!(cond, "msg")` panics with exactly "msg" (wave-2 review N2).
        return 'assertion'
    if _ASSERT_LINE.search(source) and _ASSERT_MESSAGE.search(message or ''):
        # An explicit `panic!` is evidence only when its message says it is an assertion: a setup
        # `panic!("world fixture missing")` must stay class (c) (REVIEW-wave2-11 minor-6).
        return 'assertion'
    return 'unknown'


def _python_assertion(text):
    """The innermost traceback frame of a failing unittest, when its own exception is AssertionError."""
    blocks = text.split('Traceback (most recent call last):')
    if len(blocks) < 2:
        return None
    block = blocks[-1]
    # The exception line closes the block: `AssertionError: ...` (or `module.Error: ...`). A text that
    # mentions AssertionError elsewhere (a captured log, another test's output) is not this failure.
    exception = re.search(r'^([A-Za-z_][\w.]*(?:Error|Exception|Failure))(: .*)?$', block, re.MULTILINE)
    if exception is None or exception.group(1).rsplit('.', 1)[-1] != 'AssertionError':
        return None
    frames = re.findall(r'^\s*File "([^"]+)", line (\d+)', block, re.MULTILINE)
    if not frames:
        return None
    file, line = frames[-1]
    return {'file': file, 'line': int(line), 'error': 'AssertionError'}


def _test_listing(ctx, tree, packages):
    """Runnable test identities per nextest profile on the tree promotion measures."""
    package_args = ['--workspace'] if packages is None else [arg for name in packages for arg in ('-p', name)]
    config = tree / '.config/nextest.toml'
    profiles = ['default']
    # A workspace without a CI profile has no CI test identities. Removing the profile
    # therefore loses the baseline's CI identities, instead of silently falling back.
    if config.is_file() and 'ci' in tomllib.loads(config.read_text()).get('profile', {}):
        profiles.append('ci')
    tests = {}
    for profile in profiles:
        argv, env = regressions.tree_build_command(
            tree, ['cargo', 'nextest', 'list', '--profile', profile, *package_args, '--all-targets',
                   '--message-format', 'json'])
        ok, text = _exec(ctx, argv, 'guard-list', tree, env)
        target = 'the workspace' if packages is None else ', '.join(packages)
        if not ok:
            raise oracle_guard.GuardRefused(f"cannot list the {profile} tests of {target} in {tree} "
                                            f"(nextest list failed); see {ctx.artifact_dir}")
        try:
            listing = regressions._nextest_listing(text)
        except ValueError:
            raise oracle_guard.GuardRefused(f"cannot list the {profile} tests of {target} in {tree} "
                                            f"(no listing); see {ctx.artifact_dir}") from None
        prefix = '' if profile == 'default' else f'{profile}/'
        tests.update({f"{prefix}{suite['binary-id']}::{name}": bool(case.get('ignored', False))
                      or case.get('filter-match', {}).get('status') != 'matches'
                      for suite in listing['rust-suites'].values() for name, case in suite.get('testcases', {}).items()})
    return tests


def _run_cargo(ctx, tests, tree):
    """Run exact cargo tests {(crate, name)} in one nextest invocation -> {(crate, name): (state, detail)}."""
    expression = ' | '.join(f'(package({crate}) & test(={name}))' for crate, name in sorted(tests))
    package_args = [arg for crate in sorted({crate for crate, _ in tests}) for arg in ('-p', crate)]
    argv, env = regressions.tree_build_command(tree, ['cargo', 'nextest', 'list', *package_args, '-E', expression, '--message-format', 'json'])
    ok, text = _exec(ctx, argv, 'list', tree, env)
    try:
        listing = regressions._nextest_listing(text)
    except ValueError:
        reason = 'nextest list produced no listing (build error?); see log' if not ok else 'nextest list produced no listing'
        return {test: (UNRUNNABLE, reason, None) for test in tests}
    counts = Counter((suite['package-name'], name) for suite in listing['rust-suites'].values()
                     for name, result in suite.get('testcases', {}).items()
                     if result.get('filter-match', {}).get('status') == 'matches' and not result.get('ignored', False))
    results = {}
    runnable = set()
    for test in tests:
        if counts[test] == 0:
            results[test] = (UNRUNNABLE, 'unknown or ignored test', None)
        elif counts[test] > 1:
            results[test] = (UNRUNNABLE, 'ambiguous test name matches multiple targets', None)
        else:
            runnable.add(test)
    if not runnable:
        return results
    expression = ' | '.join(f'(package({crate}) & test(={name}))' for crate, name in sorted(runnable))
    argv, env = regressions.tree_build_command(tree, ['cargo', 'nextest', 'run', *package_args, '-E', expression, '--ignore-default-filter',
                                                      '--no-fail-fast', '--no-tests=fail', '--status-level', 'pass'])
    ok, text = _exec(ctx, argv, 'run', tree, env)
    seen = {}
    for status, binary, name in _RESULT_LINE.findall(text):
        if status == 'SLOW':
            continue  # nextest's slow summary follows the terminal PASS/FAIL
        seen[(binary.split('::', 1)[0], name)] = status
    panics = _panic_locations(text)
    for test in runnable:
        status = seen.get(test)
        if status is None:
            results[test] = (UNRUNNABLE, 'no result line (build error or run aborted); see log' if not ok else 'no result line', None)
        elif status in ('PASS', 'LEAK PASS'):
            results[test] = (GREEN, '', None)
        elif status == 'FAIL':
            location = panics.get(test)
            assertion = None
            if location:
                assertion = {'file': location[0], 'line': location[1], 'error': 'panic',
                             'class': _panic_class(tree, location[:2], location[2])}
                if location[3] is not None:
                    assertion['column'] = location[3]
            results[test] = (RED, status, assertion)
        else:
            results[test] = (UNRUNNABLE, f'{status}; see log', None)
    return results


def _client_test_target(packages, crate):
    """One unambiguous Cargo unit-test target for a registered client package."""
    matches = [package for package in packages if package.get('name') == crate]
    if len(matches) != 1:
        raise ValueError(f'client package {crate}: unknown or ambiguous package in cargo metadata')
    targets = [target for target in matches[0]['targets'] if target.get('test', True)]
    libraries = [target for target in targets if set(target['kind']) & {
        'lib', 'rlib', 'dylib', 'cdylib', 'staticlib', 'proc-macro'}]
    if len(libraries) == 1:
        return ['--lib']
    binaries = [target for target in targets if target['kind'] == ['bin']]
    if not libraries and len(binaries) == 1:
        return ['--bin', binaries[0]['name']]
    raise ValueError(f'client package {crate}: no unambiguous lib or bin unit-test target in cargo metadata')


def _client_failure(text):
    """(file, line, message) of the first panic cargo test printed, or None.

    Cargo prints `thread '<name>' panicked at <path>:<line>:` and the message on the next line; a test
    that asserts on a child process' output carries the child's own text in that message, so the first
    occurrence is the test's own assert (order of printing, the child's text is inside the message)."""
    match = _PANIC_LINE.search(text)
    if match is None:
        return None
    rest = text[match.end():].splitlines()
    message = rest[0].strip() if rest else ''
    return match.group(1), int(match.group(2)), message


def _client_control_env(env, scratch):
    """`env` redirected so nothing a client test writes reaches the operator's host (REVIEW-wave2-1 B3).

    A `client-test` control reverses the test-build guard, which re-enables exactly the side effect
    the guard suppresses: CLIENT-SETTINGS wrote `hotbar_2` into the operator's real
    `~/.local/share/krasnokamen-client/client-settings.json`. Every writable root goes to `scratch`,
    and the checkout override is dropped so nothing falls back to the operator's repository."""
    env = dict(env)
    env.pop('KRASNOKAMEN_CLIENT_ROOT', None)
    scratch = Path(scratch)
    for key, sub in (('HOME', 'home'), ('XDG_DATA_HOME', 'data'), ('XDG_CONFIG_HOME', 'config'),
                     ('XDG_CACHE_HOME', 'cache'), ('APPDATA', 'appdata'), ('LOCALAPPDATA', 'localappdata')):
        path = scratch / sub
        path.mkdir(parents=True, exist_ok=True)
        env[key] = str(path)
    env.pop('SOLARIS_CLIENT_SETTINGS', None)
    env['SOLARIS_CLIENT_SETTINGS'] = str(scratch / 'client-settings.json')
    return env


def _run_client(ctx, tests, root, repo=None):
    """Run exact client-crate tests {(crate, name)} in the client checkout -> {(crate, name): (state, detail, assertion)}.

    A `client:<crate>:<test>` ref is a fix in the client repository: it never builds here, so the
    checkout is `runtime.sibling_root('client')` (KRASNOKAMEN_CLIENT_ROOT or the sibling repo).
    `repo` selects another tree of that repository (the reversed client-test control copy); a copy
    runs in a scratch environment (`_client_control_env`) so its reversed guard cannot touch the host."""
    # Cargo metadata is one JSON line; mem-run can prepend its scope diagnostic.
    repo = Path(repo) if repo is not None else client_repo(root)
    if not repo.is_dir():
        return {test: (UNRUNNABLE, f'no client checkout at {repo} (set KRASNOKAMEN_CLIENT_ROOT)', None) for test in tests}
    sandbox = None
    if repo.resolve() != client_repo(root).resolve():
        sandbox = root / '.analysis/client-sandbox' / time.strftime('%Y%m%dT%H%M%S')
    argv, env = regressions.tree_build_command(
        repo, ['cargo', 'metadata', '--no-deps', '--format-version', '1'])
    if sandbox is not None:
        env = _client_control_env(env, sandbox)
    ok, text = _exec(ctx, argv, 'client-metadata', repo, env)
    try:
        metadata = next(json.loads(line) for line in text.splitlines() if line.startswith('{'))
        if not ok or not isinstance(metadata.get('packages'), list):
            raise ValueError('cargo metadata failed or omitted packages')
        targets = {}
        errors = {}
        for crate in sorted({crate for crate, _ in tests}):
            try:
                targets[crate] = _client_test_target(metadata['packages'], crate)
            except ValueError as error:
                errors[crate] = str(error)
    except (ValueError, StopIteration, KeyError, TypeError, AttributeError):
        return {test: (UNRUNNABLE, f'client package {test[0]}: cargo metadata failed or was invalid; see log', None)
                for test in tests}
    results = {}
    for crate, name in sorted(tests):
        if crate in errors:
            results[(crate, name)] = (UNRUNNABLE, errors[crate], None)
            continue
        # A ref may name one test or a whole module (`ui::toasts::tests`): cargo's filter selects it
        # either way, and `--exact` would find nothing for the module form. Green needs at least one
        # selected test and no failure, so a ref can never pass by selecting nothing.
        argv, env = regressions.tree_build_command(
            repo, ['cargo', 'test', '-p', crate, *targets[crate], '--', name])
        if sandbox is not None:
            env = _client_control_env(env, sandbox)
        ok, text = _exec(ctx, argv, f'client-{name.rsplit("::", 1)[-1][:24]}', repo, env)
        summary = re.search(r'test result: (\w+)\. (\d+) passed; (\d+) failed', text)
        if summary is None:
            results[(crate, name)] = (UNRUNNABLE, 'no test summary (build error?)', None)
            continue
        passed, failed = int(summary.group(2)), int(summary.group(3))
        if passed + failed == 0:
            results[(crate, name)] = (UNRUNNABLE, 'ran no matching test', None)
        elif failed or not ok:
            failure = _client_failure(text)
            assertion = None
            if failure is not None:
                assertion = {'file': failure[0], 'line': failure[1], 'error': 'panic'}
            results[(crate, name)] = (RED, f'{failed} failed of {passed + failed}', assertion)
        else:
            results[(crate, name)] = (GREEN, '', None)
    return results


_GATE_DIAGNOSTIC = re.compile(
    r'(?m)^(error(?:\[[A-Z]+\d+\])?|warning): (?P<message>[^\n]+)\n'
    r'\s*-->\s+(?P<file>[^\s:]+):(?P<line>\d+):(?P<column>\d+)')
_FORMAT_DIAGNOSTIC = re.compile(
    r'(?ms)^Diff in (?P<file>[^\n]+):(?P<line>[1-9]\d*):\r?\n'
    r'(?P<diff>.*?)(?=^Diff in |\Z)')


def _gate_diagnostic(text, repo, *, errors_only=False, formatter=False):
    """The first workspace-source diagnostic (message and location) a gate log carries, else None.

    Only a lint in the checkout's own source counts: clippy/rustc print `error: <lint> ...` (or
    `error[E...]`) with a `--> path:line:column` location. A vendored dependency keeps its own lint
    settings and prints warnings even when the workspace denies them (`vendor/winit` under `--workspace`),
    and a cargo-level failure (`error: could not compile`, a download error) has no location block, so
    neither is evidence about this row. A formatter gate instead requires rustfmt's located diff
    with changed lines; syntax errors and a missing formatter are not formatting evidence."""
    if formatter and re.search(r'(?m)^error(?:\[[A-Z]+\d+\])?:', text):
        return None
    pattern = _FORMAT_DIAGNOSTIC if formatter else _GATE_DIAGNOSTIC
    for match in pattern.finditer(text):
        if errors_only and not match[1].startswith('error'):
            continue
        if formatter and not re.search(r'(?m)^[+-]', match.group('diff')):
            continue
        path = Path(match.group('file'))
        if not path.is_absolute():
            path = Path(repo) / path
        try:
            relative = path.resolve().relative_to(Path(repo).resolve()).as_posix()
        except ValueError:
            continue
        if relative.split('/', 1)[0] in ('vendor', 'target'):
            continue
        return {'message': 'formatting differs' if formatter else match.group('message').strip()[:200],
                'file': relative, 'line': int(match.group('line')),
                'column': None if formatter else int(match.group('column')),
                'level': 'diff' if formatter else match.group(1).split('[', 1)[0]}
    return None


def _run_client_gates(ctx, gates, root, repo=None, pinned=True):
    """Run `client-gate:<id>` refs {id} in the client checkout -> {id: (state, detail, assertion)}.

    A gate is a registered whole-repository command (tools/harness/client_gates.py): green on exit 0,
    red when it exits non-zero over its own workspace diagnostic, unrunnable for an unregistered id,
    a missing or dirty checkout, or a command that never reached its compiler or formatter.
    `pinned=False` is the reversal control copy: it carries the reversed hunks by construction and has
    no checkout revision of its own, so only the command decides there."""
    from . import client_gates

    repo = Path(repo) if repo is not None else client_repo(root)
    results = {}
    for gate in sorted(gates):
        spec = client_gates.command(gate)
        if spec is None:
            results[gate] = (UNRUNNABLE, f'{gate} is not registered in tools/harness/client_gates.py '
                                         f'(registered: {", ".join(client_gates.ids()) or "none"})', None)
            continue
        description, argv = spec
        if not repo.is_dir():
            results[gate] = (UNRUNNABLE, f'no client checkout at {repo} (set KRASNOKAMEN_CLIENT_ROOT)', None)
            continue
        if pinned:
            # Only source-relevant dirt refuses (the same rule as `_client_source_state`): a checkout
            # with edited docs is still the source tree the gate is run against.
            dirty = [line.strip() for line in _git(repo, 'status', '--porcelain', check=False)[1].splitlines()
                     if line.strip() and (line[3:].strip('"').endswith(('.rs', '.toml', '.lock'))
                                          or line[3:].strip('"') == 'build.rs')]
            if dirty:
                results[gate] = (UNRUNNABLE, f'client checkout {repo} is dirty ({dirty[0]}): {description} runs '
                                             'on the committed tree it names', None)
                continue
            code, head = _git(repo, 'rev-parse', 'HEAD', check=False)
            if code or not re.fullmatch(r'[0-9a-f]{40}', head.strip()):
                results[gate] = (UNRUNNABLE, f'client checkout {repo} has no HEAD to pin', None)
                continue
        build_argv, env = regressions.tree_build_command(repo, list(argv))
        if Path(repo).resolve() != client_repo(root).resolve():
            env = _client_control_env(env, root / '.analysis/client-sandbox' / time.strftime('%Y%m%dT%H%M%S'))
        ok, text = _exec(ctx, build_argv, f'gate-{gate[:24]}', repo, env)
        diagnostic = None if ok else _gate_diagnostic(text, repo, formatter=argv[1] == 'fmt')
        if ok:
            results[gate] = (GREEN, '', None)
        elif diagnostic is not None:
            location = f"{diagnostic['file']}:{diagnostic['line']}"
            if diagnostic['column'] is not None:
                location += f":{diagnostic['column']}"
            results[gate] = (RED, f"{description}: {diagnostic['level']}: {diagnostic['message']} ({location})",
                             {'error': 'gate-diagnostic', 'class': 'assertion',
                              'file': diagnostic['file'], 'line': diagnostic['line'],
                              'detail': diagnostic['message']})
        else:
            results[gate] = (UNRUNNABLE, f'{description} did not reach the compiler or formatter with a '
                                         'workspace diagnostic (see log)', None)
    return results


def _run_client_builds(ctx, refs, root):
    """Run registered Cargo checks without requiring a server or a graphical client."""
    repo = client_repo(root)
    results = {}
    for ref in sorted(refs):
        if not (repo / 'Cargo.toml').is_file():
            results[ref] = (UNRUNNABLE, f'no client Cargo checkout at {repo} (set KRASNOKAMEN_CLIENT_ROOT)', None)
            continue
        argv = client_build.check_command(*client_build.check_spec(ref))
        build_argv, env = regressions.tree_build_command(repo, argv)
        env['CARGO_TERM_COLOR'] = 'never'
        ok, text = _exec(ctx, build_argv, 'client-build', repo, env)
        if ok:
            results[ref] = (GREEN, '', None)
            continue
        diagnostic = _gate_diagnostic(text, repo, errors_only=True)
        if diagnostic:
            results[ref] = (RED, f"{diagnostic['message']} ({diagnostic['file']}:{diagnostic['line']})", diagnostic)
        else:
            results[ref] = (UNRUNNABLE, f'{shlex.join(argv)} failed without a workspace compiler error (see log)', None)
    return results


def _run_python(ctx, tests, tree):
    """Run exact unittest targets {(module, dotted test)} in `tree` -> {(module, test): (state, detail)}.

    A tools/** fix has no cargo check and no windowed profile; its own unittest is the guard. The
    module is imported from `tree` so the run is about that candidate, not the invoking checkout."""
    results = {}
    for module, test in sorted(tests):
        argv = [sys.executable, '-m', 'unittest', f'{module}.{test}']
        env = {**os.environ, 'PYTHONDONTWRITEBYTECODE': '1'}
        env.pop('PYTHONPATH', None)
        ok, text = _exec(ctx, argv, f'python-{test.rsplit(".", 1)[-1][:24]}', tree, env)
        summary = re.search(r'(?m)^Ran (\d+) tests? in ', text)
        skipped = re.search(r'\bskipped=(\d+)', text)
        count = int(summary.group(1)) if summary else 0
        skipped_count = int(skipped.group(1)) if skipped else 0
        if not summary or count <= skipped_count or re.search(r'(?m)^ERROR:', text):
            results[(module, test)] = (UNRUNNABLE, 'no executed test or unittest error; see log', None)
        elif ok and re.search(r'(?m)^OK(?: \(|$)', text):
            results[(module, test)] = (GREEN, '', None)
        elif not ok and re.search(r'(?m)^FAIL:', text):
            results[(module, test)] = (RED, 'test assertion failed', _python_assertion(text))
        else:
            results[(module, test)] = (UNRUNNABLE, 'no conclusive unittest result; see log', None)
    return results


def _failing_verdict(receipt, profile, verdict):
    """A failed profile run is red for `verdict` when the receipt reports it unmet, or, for a
    verdict the profile cannot report on failure, when its own assertion failed:

    - `all` of a profile without a verdict map (autocraft-qa, village-autonomy-qa);
    - a buildings-qa `<blueprint>.L<n>_<behaviour>` never recorded because a
      same-kind, same-level assertion in the behavioural allowlist failed.
      Setup failures, observation races, unknown steps and other levels are unrunnable."""
    try:
        regressions._profile_verdict(receipt, profile, verdict)
    except regressions.VerdictNotMet as error:
        if error.value is not None:
            if profile != 'native-matrix':
                return True
            details = receipt.get('details') if isinstance(receipt.get('details'), dict) else {}
            if details.get('matrix_full_run') is True:
                return True
            return _native_matrix_assertion(receipt, verdict) is not None
        if profile != 'buildings-qa':
            return False
        from .backends.buildings_qa import NEGATIVE_CONTROL_STEPS

        blueprint, _, behaviour = verdict.partition('.')
        if profile == 'buildings-qa' and verdict == 'house.L1_broken_cell_repaired':
            return _assertion_failure(receipt) == 'buildings_house_L1_broken_cell_repaired'
        level = re.match(r'L\d+_', behaviour)
        if level is None:
            return False
        prefix = f'buildings_{blueprint}_{level.group(0)}'
        assertion = _assertion_failure(receipt) or ''
        return assertion.startswith(prefix) and assertion[len(prefix):] in NEGATIVE_CONTROL_STEPS
    return verdict == 'all' and _assertion_failure(receipt) is not None


# Assertion names that report a lost or late connection, not the scenario's own check.
_CONNECTION_ASSERTION = re.compile(r'(^|_)(in_play|entered_play|join(ed)?)(_|$)')
_PRE_SCENARIO_PHASES = frozenset({'preflight', 'server_start', 'client_start', 'join'})


def _assertion_failure(receipt):
    """The name of the scenario assertion a failed receipt tripped, or None. Read from the
    receipt's `error` only, never from the command line that ran it. A connection assertion
    (`in_play`, `*_entered_play`, join) or a failure tagged before the scenario body is a flake."""
    if not isinstance(receipt, dict):
        return None
    details = receipt.get('details') if isinstance(receipt.get('details'), dict) else {}
    failure = details.get('failure') if isinstance(details.get('failure'), dict) else {}
    if failure.get('phase') in _PRE_SCENARIO_PHASES:
        return None
    match = re.search(r'\bassertion failed: ([^\s]+?)(?=:\s|\s|$)', str(receipt.get('error') or ''))
    if match is None or _CONNECTION_ASSERTION.search(match.group(1).partition(':')[0]):
        return None
    return match.group(1)


_NATIVE_MATRIX_INFRA_ASSERTIONS = frozenset({'grounded', 'server_alive', 'client_alive'})


def _native_matrix_assertion(receipt, verdict):
    """The selected partial matrix cell's structured failing assertion, or None for an infra failure."""
    details = receipt.get('details') if isinstance(receipt.get('details'), dict) else {}
    if details.get('matrix_full_run') is True or verdict == 'all':
        return None
    verdicts = details.get('verdicts')
    if not isinstance(verdicts, dict) or verdicts.get(verdict) is not False:
        return None
    row_id = verdict.removeprefix('26.3.')
    rows = details.get('matrix', {}).get('rows')
    selected = (next((row for row in rows if isinstance(row, dict)
                      and row.get('id') == row_id and row.get('status') == 'fail'
                      and bool(row.get('run_dir'))), None)
                if isinstance(rows, list) else None)
    report = details.get('scenario')
    if selected is None or not isinstance(report, dict) or report.get('id') != row_id \
            or report.get('passed') is not False:
        return None
    error = str(report.get('error') or '')
    if re.search(r'\bTimeoutError:', error):
        return None
    name = _assertion_failure({'error': error, 'details': details})
    if name is None or name in _NATIVE_MATRIX_INFRA_ASSERTIONS \
            or re.match(r'(?:server|client|tick)_mspt_', name) \
            or re.search(r'(^|_)(?:timeout|timed_out)(_|$)', name):
        return None
    assertions = report.get('assertions')
    if not isinstance(assertions, dict) or assertions.get(name) is not False:
        return None
    if f'{row_id} assertion failed: {name}' not in error:
        return None
    return name


def _scenario_assertion_failed(receipt, check, artifact=None):
    """The assertion a named-scenario ref failed, or None when it is not this scenario's own red."""
    if not isinstance(receipt, dict):
        return None
    details = receipt.get('details') if isinstance(receipt.get('details'), dict) else {}
    named = details.get('named_scenario')
    if not (isinstance(named, dict) and named.get('id') == check):
        return None
    if check != 'loader-fabric-mixed-version-build' or artifact is None:
        return _assertion_failure(receipt)
    # This scenario writes the class overlap verdict to its own report, not to the
    # generic assertion error. Require both, so an error during capture cannot count as red.
    failure = details.get('failure') if isinstance(details.get('failure'), dict) else {}
    if failure.get('phase') in _PRE_SCENARIO_PHASES:
        return None
    try:
        report = json.loads((artifact / 'mixed-version.json').read_text())
    except (OSError, ValueError):
        return None
    proving = 'first_classes_preserved'
    if (isinstance(report, dict) and report.get('passed') is False
            and receipt.get('error') == f'mixed-version Loader build overlap failed: {[proving]}'):
        return _failed_assertion(report, proving)
    return None


def _loader_mc_version(loader_root: Path) -> str | None:
    """The Minecraft version the Loader checkout builds its client against."""
    properties = loader_root / 'gradle.properties'
    if not properties.is_file():
        return None
    match = re.search(r'^minecraftVersion=(\S+)$', properties.read_text(), re.M)
    return match.group(1) if match else None


def _loader_live_setup(ctx, env, tree) -> str | None:
    """Prepare env/placeholders for loader-live refs; return a fail-closed reason or None.

    loader-live launches the real Loader client through Gradle under a private audio
    graph, so it needs the loader checkout, the Gradle home with the cached client jar,
    an empty plugins dir and the vanilla translation data in `tree` (26.1.2 client)."""
    loader_root = sibling_root('loader')
    if not (loader_root / 'gradlew').is_file():
        return f'loader-live requires a Loader checkout at {loader_root} (set KRASNOKAMEN_LOADER_ROOT)'
    env['KRASNOKAMEN_LOADER_ROOT'] = str(loader_root)
    gradle_home = Path(env.get('GRADLE_USER_HOME') or (main_checkout().parent / 'loader-gradle-home'))
    if not gradle_home.is_dir():
        return f'loader-live requires a Gradle home at {gradle_home} (set GRADLE_USER_HOME)'
    env['GRADLE_USER_HOME'] = str(gradle_home)
    version = _loader_mc_version(loader_root)
    if not env.get('KRASNOKAMEN_CLIENT_JAR'):
        jar = gradle_home / 'caches' / 'fabric-loom' / (version or '') / 'minecraft-client.jar'
        if not jar.is_file():
            return f'loader-live requires the cached {version} client jar at {jar} (set KRASNOKAMEN_CLIENT_JAR)'
        env['KRASNOKAMEN_CLIENT_JAR'] = str(jar)
    wrapper = REPO_ROOT / 'tools' / 'harness' / 'screen_audio_graph.sh'
    if not wrapper.is_file():
        return f'loader-live requires the private audio wrapper {wrapper}'
    env['KRASNOKAMEN_AUDIO_RECEIPT_DIR'] = str(ctx.artifact_dir)
    plugins_dir = ctx.artifact_dir / 'loader-live-plugins'
    plugins_dir.mkdir(parents=True, exist_ok=True)
    data_source = Path(os.environ.get('KRASNOKAMEN_VANILLA_DATA_ROOT') or (main_checkout() / 'data'))
    # The canonical release lives in data/vanilla, not data/vanilla-<version>.
    canonical = Path(tree) / 'data' / 'vanilla' / 'version.json'
    content = f'vanilla-{version or ""}'
    if canonical.is_file():
        try:
            metadata = json.loads(canonical.read_text())
        except (OSError, ValueError) as error:
            return f'loader-live cannot read canonical vanilla version from {canonical}: {error}'
        if version and isinstance(metadata, dict) and metadata.get('id') == version:
            content = 'vanilla'
    for name in ('vanilla-steps', content):
        source = data_source / name
        target = Path(tree) / 'data' / name
        if target.exists():
            continue
        if not source.is_dir():
            return f'loader-live requires {source} (vanilla translation data for the Loader client)'
        subprocess.run(['cp', '-a', '--', str(source), str(target)], check=True)
    return None


def _run_harness(ctx, refs, tree):
    """Run real-client refs in `tree` -> {ref: (state, detail, receipt path or None)}."""
    from . import profiles

    try:
        binary = regressions._release_server(ctx, profiles, tree)
    except Exception as error:
        return {ref: (UNRUNNABLE, f'release server: {error}', None, None) for ref in refs}
    _register_server(ctx.client_evidence['regressions_server']['sha256'], tree_fingerprint(tree))
    env = regressions._client_env(binary)
    if regressions.is_other_tree(tree):
        env.pop('CARGO_TARGET_DIR', None)  # nothing started for another tree may land in the caller's slot
    grouped = defaultdict(list)
    for ref in refs:
        _, profile, check = ref.split(':', 2)
        command, is_profile = regressions._check_command(profile, check)
        grouped[tuple(command)].append((ref, profile, check, is_profile))
    loader_refs = {ref for group in grouped.values() for ref, profile, _, _ in group if profile == 'loader-live'}
    loader_reason = None
    if loader_refs:
        loader_reason = _loader_live_setup(ctx, env, tree)
        if loader_reason is None:
            env.setdefault('KRASNOKAMEN_AUDIO_RECEIPT_DIR', str(ctx.artifact_dir))
    results = {}
    for command, group in grouped.items():
        _, profile, check, is_profile = group[0]
        command = list(command)
        if profile == 'native-matrix':
            command += ['--server-bin', str(binary),
                        '--plugins-dir', str(sibling_root('plugins'))]
        if profile == 'loader-live':
            if loader_reason is not None:
                results.update({ref: (UNRUNNABLE, loader_reason, None, None) for ref, *_ in group})
                continue
            wrapper = REPO_ROOT / 'tools' / 'harness' / 'screen_audio_graph.sh'
            plugins_dir = ctx.artifact_dir / 'loader-live-plugins'
            command = [str(wrapper)] + [
                str(binary) if part == '{server_bin}' else str(plugins_dir) if part == '{plugins_dir}' else part
                for part in command
            ]
        try:
            receipt, path = regressions._client_receipt(ctx, profiles, command, env, profile, check, is_profile, cwd=tree)
        except regressions.ReceiptNotPassed as error:
            for ref, profile, check, is_profile in group:
                failed = None
                red = False
                if error.status == 'failed':
                    if is_profile:
                        details = error.receipt.get('details', {})
                        if profile == 'native-matrix' and details.get('matrix_full_run') is not True:
                            failed = _native_matrix_assertion(error.receipt, check)
                            red = failed is not None
                        else:
                            red = _failing_verdict(error.receipt, profile, check)
                    else:
                        failed = _scenario_assertion_failed(error.receipt, check, error.path.parent if error.path else None)
                        red = failed is not None
                results[ref] = (RED if red else UNRUNNABLE, str(error),
                                str(error.path) if error.path else None, failed)
            continue
        except Exception as error:
            results.update({ref: (UNRUNNABLE, str(error), None, None) for ref, *_ in group})
            continue
        for ref, profile, check, is_profile in group:
            try:
                if is_profile:
                    regressions._profile_verdict(receipt, profile, check)
                results[ref] = (GREEN, '', str(path), None)
            except RuntimeError as error:
                results[ref] = (UNRUNNABLE, str(error), str(path), None)
    return results


def run_refs(ctx, refs, tree, client):
    """Run every ref of a row in `tree` -> {ref: {state, detail, receipt?}}.

    A failed client run is red only when its receipt carries an explicitly failing verdict for the
    referenced profile check. A timeout, a client that never reached play or any other failure
    without a negative verdict is unrunnable: it is not evidence about the check."""
    out, cargo, harness, python, client_tests, client_gate_ids = {}, set(), [], set(), set(), set()
    loader_python, loader_gradle = set(), set()
    client_builds = set()
    for ref in refs:
        try:
            kind, first, second = regressions._parse_ref(ref)
        except ValueError as error:
            out[ref] = {'state': UNRUNNABLE, 'detail': str(error)}
            continue
        if kind == 'cargo':
            cargo.add((first, second))
        elif kind == 'python':
            python.add((first, second))
        elif kind == 'client':
            client_tests.add((first, second))
        elif kind == 'client-gate':
            client_gate_ids.add(first)
        elif kind == 'client-build':
            if client:
                client_builds.add(ref)
            else:
                out[ref] = {'state': NEEDS_CLIENT, 'detail': 'client build check; pass --client to run it'}
        elif kind == 'loader':
            (loader_python if first == 'python' else loader_gradle).add(ref)
        elif client:
            harness.append(ref)
        else:
            out[ref] = {'state': NEEDS_CLIENT, 'detail': 'graphical ref; pass --client to run it'}
    with _one_off_build_env(tree):
        if cargo:
            for (crate, name), (state, detail, assertion) in _run_cargo(ctx, cargo, tree).items():
                out[f'cargo:{crate}:{name}'] = {'state': state, 'detail': detail,
                                               **({'assertion': assertion} if assertion else {})}
        if harness:
            for ref, (state, detail, receipt, failed) in _run_harness(ctx, harness, tree).items():
                out[ref] = {'state': state, 'detail': detail, **({'receipt': receipt} if receipt else {}),
                            **({'assertion': {'name': failed}} if failed else {})}
        if python:
            for (module, test), (state, detail, assertion) in _run_python(ctx, python, tree).items():
                out[f'python:{module}:{test}'] = {'state': state, 'detail': detail,
                                                  **({'assertion': assertion} if assertion else {})}
        if loader_python:
            for (directory, test), entry in _run_loader(
                    ctx, {(r.split(':', 2)[2].partition(':')[0], r.split(':', 2)[2].partition(':')[2])
                          for r in loader_python}).items():
                assertion = entry[2] if len(entry) > 2 else None
                out[f'loader:python:{directory}:{test}'] = {'state': entry[0], 'detail': entry[1],
                                                            **({'assertion': assertion} if assertion else {})}
        if loader_gradle:
            for (module, selector), entry in _run_loader_gradle(
                    ctx, {(r.split(':', 2)[2].partition(':')[0], r.split(':', 2)[2].partition(':')[2])
                          for r in loader_gradle}).items():
                assertion = entry[2] if len(entry) > 2 else None
                out[f'loader:gradle:{module}:{selector}'] = {'state': entry[0], 'detail': entry[1],
                                                             **({'assertion': assertion} if assertion else {})}
        if client_tests:
            for (crate, name), entry in _run_client(ctx, client_tests, tree).items():
                assertion = entry[2] if len(entry) > 2 else None
                out[f'client:{crate}:{name}'] = {'state': entry[0], 'detail': entry[1],
                                                 **({'assertion': assertion} if assertion else {})}
        if client_gate_ids:
            for gate, entry in _run_client_gates(ctx, client_gate_ids, tree).items():
                assertion = entry[2] if len(entry) > 2 else None
                out[f'{CLIENT_GATE_PREFIX}{gate}'] = {'state': entry[0], 'detail': entry[1],
                                                      **({'assertion': assertion} if assertion else {})}
        if client_builds:
            for ref, (state, detail, diagnostic) in _run_client_builds(ctx, client_builds, tree).items():
                out[ref] = {'state': state, 'detail': detail,
                            **({'assertion': diagnostic} if diagnostic else {})}
    return out



def row_verdict(states):
    """One verdict for a row from its refs' states: red > green-only > needs-real-client > unrunnable."""
    if not states:
        return UNRUNNABLE, 'no registered check'
    if RED in states:
        return RED, ''
    if all(state == GREEN for state in states):
        return GREEN, ''
    if NEEDS_CLIENT in states:
        return NEEDS_CLIENT, ''
    return UNRUNNABLE, ''


# ------------------------------------------------------------------------ probe


def probe(bugs, ids, *, client, ctx, runner=run_refs, tree=REPO_ROOT):
    """Classify the rows `ids` (all given ids must exist) -> {id: {...}}; refs run once, shared by rows."""
    by_id = {bug['id']: bug for bug in bugs}
    unknown = [ident for ident in ids if ident not in by_id]
    if unknown:
        raise Refused(f"unknown ledger id: {', '.join(unknown)}")
    wanted = sorted({ref for ident in ids for ref in by_id[ident]['regression']})
    results = runner(ctx, wanted, tree, client) if wanted else {}
    rows = {}
    for ident in ids:
        bug = by_id[ident]
        refs = {ref: results[ref] for ref in bug['regression']}
        verdict, reason = row_verdict([entry['state'] for entry in refs.values()])
        if verdict == UNRUNNABLE and not reason:
            reason = '; '.join(f"{ref}: {entry['detail']}" for ref, entry in refs.items() if entry['state'] == UNRUNNABLE)
        if verdict == RED:
            reason = '; '.join(f"{ref}: {entry['detail'] or 'failed'}" for ref, entry in refs.items() if entry['state'] == RED)
        if verdict == NEEDS_CLIENT:
            reason = ', '.join(f"{ref} {entry['state']}" for ref, entry in refs.items() if entry['state'] != NEEDS_CLIENT)
        rows[ident] = {'verdict': verdict, 'reason': reason, 'status': bug['status'], 'refs': refs}
    return rows


def format_row(ident, row):
    suffix = f"({row['reason']})" if row['verdict'] == UNRUNNABLE else (f" [{row['reason']}]" if row['reason'] else '')
    return f"{ident}: {row['verdict']}{suffix}"


# ---------------------------------------------------------------------- promote

_TEST_PATH = re.compile(r'(^|/)(tests?|testdata|fixtures?)/|(^|/)[^/]*_tests?(\.rs|\.py|/)|(^|/)tests?\.rs$|(^|/)test_[^/]*\.py$')
# A control reverses code. Row metadata and prose are skipped; any other docs/ path is a harness
# input (docs/playable/real-client-playable-loop.json, docs/real-client-regression/manifests/*.json
# and their kin) and must never be silently left out of a patch or reversed inside a control.
def _skipped_doc(path):
    if path.startswith('docs/bugs/') or path.endswith('.md'):
        return True
    if path.startswith('docs/'):
        raise Refused(f'{path} is a harness input under docs/; a promotion control cannot skip or reverse it')
    return False


_CFG_TEST_MOD = re.compile(r'^[ \t]*#\[cfg\(test\)\][ \t]*\n(?:[ \t]*#\[[^\n]*\][ \t]*\n)*[ \t]*(?:pub(?:\([^)]*\))? )?mod \w+\s*\{', re.MULTILINE)
# A plain cfg(not(test)) item belongs only to production.
_RUST_TEST_ITEM = re.compile(
    r'^[ \t]*(?:#\[[^\n]*\][ \t]*\n[ \t]*)*'
    r'#\[\s*(?:cfg\s*\((?!\s*not\s*\(\s*test\s*\)\s*\))[^\]]*\btest\b[^\]]*\)|test)\s*\]\s*'
    r'(?:#\[[^\n]*\][ \t]*\n[ \t]*)*[^;{]*[;{]', re.MULTILINE)
_HUNK = re.compile(r'^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@')
_RUST_RAW_STRING = re.compile(r'(?:br|rb|r)(#*)"')
_RUST_CHAR = re.compile(r"(?:b)?'(?:\\.|[^'\\\n])'")


def _mask_rust(source):
    """Mask Rust literals and comments while preserving line and column offsets."""
    masked = list(source)
    pos = 0
    while pos < len(source):
        start = pos
        if source.startswith('//', pos):
            end = source.find('\n', pos)
            pos = len(source) if end < 0 else end
        elif source.startswith('/*', pos):
            pos += 2
            depth = 1
            while pos < len(source) and depth:
                if source.startswith('/*', pos):
                    depth += 1
                    pos += 2
                elif source.startswith('*/', pos):
                    depth -= 1
                    pos += 2
                else:
                    pos += 1
            if depth:
                raise Refused('unterminated Rust block comment while splitting test hunks')
        else:
            raw = _RUST_RAW_STRING.match(source, pos)
            char = _RUST_CHAR.match(source, pos)
            if raw:
                end = source.find('"' + raw.group(1), raw.end())
                if end < 0:
                    raise Refused('unterminated Rust raw string while splitting test hunks')
                pos = end + 1 + len(raw.group(1))
            elif char:
                pos = char.end()
            elif source[pos] == '"':
                pos += 1
                while pos < len(source) and source[pos] != '"':
                    pos += 2 if source[pos] == '\\' else 1
                if pos >= len(source):
                    raise Refused('unterminated Rust string while splitting test hunks')
                pos += 1
            else:
                pos += 1
                continue
        for index in range(start, pos):
            if source[index] != '\n':
                masked[index] = ' '
    return ''.join(masked)


def _rust_test_ranges(source, *, all_items=False):
    """Line ranges of cfg(test) modules (or all test items), masking Rust literals and comments."""
    code = _mask_rust(source)
    ranges = []
    for match in (_RUST_TEST_ITEM if all_items else _CFG_TEST_MOD).finditer(code):
        depth = int(code[match.end() - 1] == '{')
        pos = match.end()
        while pos < len(code) and depth:
            if code[pos] == '{':
                depth += 1
            elif code[pos] == '}':
                depth -= 1
            pos += 1
        if depth:
            raise Refused('unterminated Rust test module while splitting test hunks')
        ranges.append((source.count('\n', 0, match.start()) + 1,
                       source.count('\n', 0, pos - 1) + 1))
    return ranges


def _hunk_changed_lines(hunk):
    """New-side positions and whether each changed line is a deletion."""
    line = int(_HUNK.match(hunk[0]).group(3))
    changed = []
    for text in hunk[1:]:
        if text.startswith('+'):
            changed.append((line, False))
            line += 1
        elif text.startswith('-'):
            changed.append((line, True))
        elif text.startswith(' '):
            line += 1
    return changed


def non_test_patch(root, commit):
    """The fix commit's non-test hunks: (patch text, reversed files, kept test files)."""
    _, diff = _git(root, 'diff', *control_diff.DIFF_OPTIONS, f'{commit}^1', commit)
    return _split_non_test(diff, lambda path: _git(root, 'show', f'{commit}:{path}')[1])


def _split_test_hunks(diff, only=None):
    """The fix commit's test-file hunks: (patch text, test files). Refused otherwise.

    `only` narrows *what control A reverses* to the listed test files (a row field `control_a_files`):
    one commit often corrects several oracles, and a row's control must reverse its own file, not
    another row's. It never narrows the refusal: every non-doc path of the commit is still judged.

    `test_only_fix` accepts a fix whose guard IS a corrected test oracle, so the control reverses the
    test hunks instead of production hunks. It refuses any non-doc path that is not a test file: a fix
    that also edits production code keeps the ordinary `non_test_patch` control."""
    patch, files = [], []
    for chunk in re.split(r'(?m)^(?=diff --git )', diff):
        if not chunk:
            continue
        lines = chunk.splitlines(keepends=True)
        match = re.match(r'diff --git a/(.+) b/(.+)$', lines[0].rstrip('\n'))
        if match is None:
            raise Refused(f'fix patch has an unparseable diff header: {lines[0].rstrip()!r}')
        path = match.group(2)
        if _skipped_doc(path):
            continue
        # Every non-doc path is judged, whether or not `only` reverses it: `control_a_files` chooses
        # what control A undoes, it never licenses a production file in the fix commit.
        if not _TEST_PATH.search(path):
            raise Refused(f'{path} is production code: a test_only_fix fix commit may change only test files '
                          '(use the ordinary non-test control for a real code fix)')
        if only is not None and path not in only:
            continue
        if any(text.startswith('+++ /dev/null') or text.startswith('--- /dev/null') for text in lines):
            raise Refused(f'{path} is deleted or renamed by the fix commit: a test_only_fix control restores the '
                          'corrected test in place, so a removed test file has no control A')
        if not any(text.startswith('@@ ') for text in lines):
            raise Refused(f'{path} changes without text hunks (binary or mode-only); cannot be a control')
        patch.extend(lines)
        files.append(path)
    if only is not None:
        missing = sorted(set(only) - set(files))
        if missing:
            raise Refused(f"control_a_files names {', '.join(missing)}, which the fix commit does not change "
                          'as a test file')
        if not files:
            raise Refused(f"control_a_files {sorted(only)} names no file of the fix commit's test hunks")
    return ''.join(patch), files


_MOD_DECL = re.compile(
    r'(?m)(?:^|(?<=\]))[ \t]*(?P<decl>(?:pub(?:\([^)]*\))?\s+)?mod\s+(?P<name>[A-Za-z0-9_]+)\s*;)')
_PATH_ATTR = re.compile(r'#\s*\[\s*path\s*=\s*"([^"\\]+)"\s*\]')


def _outer_module_attributes(code, start):
    """Yield spans of adjacent outer attributes, nearest first, in masked Rust."""
    while start:
        while start and code[start - 1].isspace():
            start -= 1
        end = start
        if not end or code[end - 1] != ']':
            return
        depth = 1
        start -= 1
        while start and depth:
            start -= 1
            depth += (code[start] == ']') - (code[start] == '[')
        if depth:
            return
        while start and code[start - 1].isspace():
            start -= 1
        if not start or code[start - 1] != '#':
            return
        start -= 1
        yield start, end


def _declared_module_file(source: Path, name: str):
    """Resolve one external module; refuse conditional or ambiguous ownership."""
    try:
        text = source.read_text(errors='surrogateescape')
        code = _mask_rust(text)
    except (OSError, Refused):
        return None
    declarations = []
    depth = 0
    cursor = 0
    for match in _MOD_DECL.finditer(code):
        preceding = code[cursor:match.start('decl')]
        depth += sum(preceding.count(left) - preceding.count(right)
                     for left, right in (('{', '}'), ('(', ')'), ('[', ']')))
        cursor = match.start('decl')
        if depth == 0 and match['name'] == name:
            declarations.append(match)
    declarations = iter(declarations)
    match = next(declarations, None)
    if match is None or next(declarations, None) is not None:
        return None
    start = match.start('decl')
    override = None
    for start, end in _outer_module_attributes(code, start):
        attr = code[code.index('[', start, end) + 1:end - 1].lstrip()
        if re.match(r'cfg_attr\b', attr) and re.search(r'\bpath\s*=', attr):
            return None  # Cannot establish which file rustc loads under this configuration.
        if re.match(r'path\b', attr):
            path_attr = _PATH_ATTR.fullmatch(text, start, end)
            if override is not None or path_attr is None:
                return None
            override = path_attr[1]
    if code[code.rfind('\n', 0, start) + 1:start].strip():
        return None  # Neither the declaration nor its outer attributes start a line.
    if override is not None:
        return source.parent / override
    # A module declared in a non-mod.rs file lives under <stem>/<name>.rs, never beside it
    # (ReviewD123Harness1 9d: the sibling lookup could bind to an unrelated x.rs).
    if source.name not in ('mod.rs', 'lib.rs', 'main.rs'):
        candidate = source.parent / source.stem / f'{name}.rs'
        if candidate.is_file():
            return candidate
    candidate = source.parent / f'{name}.rs'
    if candidate.is_file():
        return candidate
    candidate = source.parent / name / 'mod.rs'
    if candidate.is_file():
        return candidate
    return None


def _cargo_module_file(root: Path, crate: str, module: list[str]):
    """The crate source file a module path (`a::b`) names, or None.

    The test file of a `cargo:<crate>:<module::path::test>` ref is not its name spelled with
    slashes: `falling::tests` is `falling_tests.rs` through `#[path = "..."] mod tests;`, and
    `fluids_tests::parity` is `fluid_parity_tests.rs`. Following the mod declarations is the only
    exact mapping, and it must pin the file, never a bare test-function name."""
    base = Path('crates') / crate / 'src'
    source = None
    for entry in ('lib.rs', 'main.rs'):
        if (root / base / entry).is_file():
            source = base / entry
            break
    if source is None:
        return None
    for name in module:
        source = _declared_module_file(root / source, name)
        if source is None:
            return None
        source = source.relative_to(root)
    return source.as_posix()


def _ref_test_file(root: Path, ref: str, test_files):
    """The changed test file a registered ref's test body is defined in, or None."""
    try:
        kind, first, second = regressions._parse_ref(ref)
    except ValueError:
        return None
    if kind == 'python':
        expected = first.replace('.', '/') + '.py'
        return expected if expected in test_files else None
    if kind == 'cargo':
        resolved = _cargo_module_file(Path(root), first, second.split('::')[:-1])
        return resolved if resolved in test_files else None
    return None


def _uncovered_test_files(candidate, test_files, refs):
    """Changed test files that hold no test one of the row's refs runs.

    Exact, not by bare name: the flag must not attach unrelated refs, and a ref whose module path
    names another file (or no file) leaves its own changed test uncovered."""
    covered = {path for ref in refs if (path := _ref_test_file(candidate, ref, test_files))}
    missing = []
    for path in test_files:
        if path in covered:
            continue
        if not (candidate / path).is_file():
            raise Refused(f'{path} is not a file on the tree being promoted; the fix commit deletes or renames it')
        missing.append(path)
    return missing


def _split_non_test(diff, source_of):
    """Split a diff into (patch text of its non-test hunks, reversed files, kept test files).

    Test hunks are those in test files or inside Rust inline `#[cfg(test)]` modules.
    A hunk straddling a module boundary refuses: it cannot be split.
    `source_of(path)` is the post-change text of a file.
    """
    patch, reversed_files, test_files = [], [], []
    for chunk in re.split(r'(?m)^(?=diff --git )', diff):
        if not chunk:
            continue
        lines = chunk.splitlines(keepends=True)
        match = re.match(r'diff --git a/(.+) b/(.+)$', lines[0].rstrip('\n'))
        if match is None:
            raise Refused(f'fix patch has an unparseable diff header (expected `diff --git a/<path> b/<path>`): {lines[0].rstrip()!r}')
        path = match.group(2)
        if _skipped_doc(path):
            continue
        starts = [i for i, text in enumerate(lines) if text.startswith('@@ ')]
        if not starts:
            raise Refused(f'fix commit changes {path} without text hunks (binary or mode-only); cannot split test hunks')
        header = lines[:starts[0]]
        hunks = [lines[a:b] for a, b in zip(starts, starts[1:] + [len(lines)])]
        if _TEST_PATH.search(path):
            test_files.append(path)
            continue
        ranges = []
        if (path.endswith('.rs') and not any(text.startswith(('+++ /dev/null', 'new file mode')) for text in header)):
            ranges = _rust_test_ranges(source_of(path))
        kept = []
        for hunk in hunks:
            changed = _hunk_changed_lines(hunk)
            if any(deleted and any(line in (start, end + 1) for start, end in ranges)
                   for line, deleted in changed):
                raise Refused(f'a deletion in {path} touches a #[cfg(test)] module boundary; split the fix commit')
            in_test = [any(start <= line <= end for start, end in ranges) for line, _ in changed]
            if in_test and all(in_test):
                continue
            if any(in_test):
                raise Refused(f'a hunk of {path} straddles its #[cfg(test)] module; split the fix commit')
            kept.append(hunk)
        if kept:
            patch.extend(header)
            for hunk in kept:
                patch.extend(hunk)
            reversed_files.append(path)
        elif path.endswith('.rs'):
            test_files.append(path)
    return ''.join(patch), list(dict.fromkeys(reversed_files)), test_files


_HUNK_HEADER = re.compile(r'^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@')


def _changed_old_lines(diff):
    """{path: {line}} of the pre-image lines the diff actually adds or removes (context excluded)."""
    changed, path, line = {}, None, 0
    for text in diff.splitlines():
        if text.startswith('diff --git '):
            match = re.match(r'diff --git a/(.+) b/(.+)$', text)
            path = match.group(2) if match else None
            continue
        header = _HUNK_HEADER.match(text)
        if header is not None:
            line = int(header.group(1))
            continue
        if path is None or text.startswith('+++') or text.startswith('---'):
            continue
        if text.startswith('-'):
            changed.setdefault(path, set()).add(line)
            line += 1
        elif text.startswith('+'):
            continue
        elif text.startswith(' ') or text == '':
            line += 1
    return changed


def _operator_span(tree, file, line):
    """(first, last) lines covered by the call/operator starting at `line`, from the source text."""
    try:
        lines = (Path(tree) / file).read_text(errors='surrogateescape').splitlines()
    except OSError:
        return None
    if not 1 <= line <= len(lines):
        return None
    depth = 0
    started = False
    for index in range(line - 1, min(len(lines), line + 200)):
        for char in lines[index]:
            if char in '([{':
                depth += 1
                started = True
            elif char in ')]}':
                depth -= 1
        if started and depth <= 0:
            return (line, index + 1)
    # Unstarted (no bracket) or unclosed within the window: no span, so no acceptance (review N-c).
    return None


def _assertion_in_ranges(entry, ranges, control_dir):
    """True when the red assertion's line lies inside a hunk the control reversed."""
    assertion = entry.get('assertion') or {}
    path, line = assertion.get('file'), assertion.get('line')
    if not isinstance(path, str) or not isinstance(line, int):
        return False
    if os.path.isabs(path):
        try:
            path = Path(path).resolve().relative_to(Path(control_dir).resolve()).as_posix()
        except ValueError:
            return False
    return any(first <= line <= last for first, last in ranges.get(path, []))


def proving_refs(row):
    """The refs whose red has to prove the fix: `proving_refs` when the row names them, else every ref.

    A row that carries a second check which passes with and without the fix (a metadata fence, an
    elided client unit test) names its proving refs and says in its map why the others cannot flip;
    every other row must go red on all of its refs (LEDGER-CONTROL-COVERS-ONE-REF)."""
    refs = list(row.get('regression') or [])
    named = row.get('proving_refs')
    if named is None:
        return refs
    ident = row.get('id', '?')
    if not isinstance(named, list) or not named or not all(isinstance(ref, str) for ref in named):
        raise Refused(f'{ident}: proving_refs must be a non-empty list of registered refs')
    unknown = [ref for ref in named if ref not in refs]
    if unknown:
        raise Refused(f"{ident}: proving_refs names {', '.join(unknown)}, which is not in regression")
    return list(named)



def _check_proving_choice(ident, row, control, control_refs=None):
    """Refuse a `proving_refs` that shrinks the proof dishonestly.

    Every excluded ref must be GREEN on the control — a check that does not flip with the fix and
    without it is structurally non-proving, and anything else (unrunnable, fixture failure, unproven
    panic, needs-real-client, or red) means the row is dropping a check that the control says flips.
    A real-client row keeps at least one graphical ref proving, and may exclude a graphical one only
    when it is green (REVIEW-wave2-13 R2/R3). A proving harness ref of a named scenario must name the
    assertion it fails (M4)."""
    from . import regressions, scenarios

    proving = set(proving_refs(row))
    excluded = [ref for ref in row.get('regression') or [] if ref not in proving]
    if excluded:
        if regressions.needs_real_client(row):
            graphical = [ref for ref in proving if regressions.is_graphical_ref(ref)]
            if not graphical:
                raise Refused(f"{ident}: proving_refs keeps no real-client ref; the scene carries the "
                              'symptom, so at least one graphical ref stays proving')
        observed = set(control_refs) if control_refs is not None else set(row.get('regression') or [])
        bad = {ref: (control.get(ref) or {}).get('state') for ref in excluded if ref in observed}
        bad = {ref: state for ref, state in bad.items() if state != GREEN}
        if bad:
            raise Refused(f"{ident}: proving_refs excludes " + ', '.join(
                f"{ref}={state or 'no result'}" for ref, state in bad.items())
                + ': an excluded ref must be green on the control (proving refs red, non-proving green)')
    named = row.get('proving_assertions') if isinstance(row.get('proving_assertions'), dict) else {}
    for ref in sorted(proving):
        _, profile, check = ref.split(':', 2) if ref.count(':') >= 2 else ('', '', '')
        if profile == 'scene-shot' and check in scenarios.SCENARIOS and not named.get(ref):
            raise Refused(f"{ident}: proving ref {ref} is a named scenario: name the assertion it must fail "
                          'in proving_assertions')
    return proving


def _require_control_red(ident, control, proving):
    """Refuse unless every proving ref is RED in the control.

    A crashed, aborted, timed-out or unrunnable run never counts as red: only an explicit failing
    verdict for that ref's own check does (LEDGER-CONTROL-COVERS-ONE-REF)."""
    short = {ref: control.get(ref) or {'state': UNRUNNABLE, 'detail': 'no result for this ref'}
             for ref in proving}
    short = {ref: entry for ref, entry in short.items() if entry.get('state') != RED}
    if short:
        detail = '; '.join(f"{ref}={entry['state']}" + (f" ({entry['detail']})" if entry.get('detail') else '')
                           for ref, entry in short.items())
        raise Refused(f"{ident}: the control is not red on every proving ref: {detail} "
                      '(a row that carries a non-flipping check names `proving_refs`; a crashed, aborted or '
                      'unrunnable run never counts as red)')


def _client_identity(entry):
    """(client kind, native binary hash) recorded by a harness ref's receipt."""
    path = entry.get('receipt') if isinstance(entry, dict) else None
    if not path:
        return None, None
    try:
        receipt = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return None, None
    binary = receipt.get('client_binary')
    kind = receipt.get('client')
    if kind is None and isinstance(binary, dict) and binary:
        kind = 'native'  # legacy native receipts predate the explicit top-level client field
    digest = binary.get('sha256') if isinstance(binary, dict) else None
    return kind, digest


def _require_same_client_binary(ident, control, restored):
    """A reversed-fix control and its restore must run the SAME client binary.

    Otherwise a red can come from the client rather than the reversed hunks (REVIEW-wave2-14 B1: the
    client gained an observation field between the two, so the control was red for a missing field).
    Java receipts intentionally have no native hash; a native side must always identify its binary."""
    bad = []
    for ref in sorted(set(control) & set(restored)):
        if not ref.startswith('harness:'):
            continue
        before_kind, before = _client_identity(control[ref])
        after_kind, after = _client_identity(restored[ref])
        if before_kind != 'native' and after_kind != 'native':
            continue
        if before_kind != 'native' or after_kind != 'native':
            bad.append(f'{ref}: client kinds {before_kind!r} and {after_kind!r}')
        elif not before or not after:
            bad.append(f'{ref}: missing native client_binary.sha256 '
                       f'(control={before or "missing"}, restore={after or "missing"})')
        elif before != after:
            bad.append(f'{ref}: control {before[:12]}, restore {after[:12]}')
    if bad:
        raise Refused(f'{ident}: the control and the restore ran different client binaries ('
                      + '; '.join(bad) + '): the red would not be attributable to the reversed fix')


def _classify_control(ident, control, row, tree, *, expected=None, mapped=None):
    """Rewrite a control's entries so a fixture panic or an unnamed panic cannot pass as red.

    (a) `fixture-failure`: a confirmed fixture/setup panic — the registered test's body never ran.
    (c) `unproven-panic`: a panic at a line that is not an assert macro; the row must name that exact
    `file:line` in `proving_assertions` for it to count. Python AssertionErrors are unaffected."""
    named = (row.get('proving_assertions') if isinstance(row.get('proving_assertions'), dict) else {}) \
        if expected is None else expected
    out = {}
    for ref, entry in control.items():
        if entry.get('state') != RED:
            out[ref] = entry
            continue
        assertion = entry.get('assertion') or {}
        if ref.startswith('harness:') and assertion.get('name') is not None:
            # A named scenario records the assertion it failed: a row that names its own assertion is
            # red only on that one (REVIEW-wave2-12 M4), so an unrelated flake cannot carry a control.
            expected = named.get(ref)
            if expected and assertion['name'] != expected:
                out[ref] = {**entry, 'state': UNRUNNABLE,
                            'detail': entry.get('detail', '') + f" | red at {assertion['name']!r}, not the row's {expected!r}"}
                continue
            out[ref] = entry
            continue
        file, line = _relative_assertion(tree, assertion)
        candidate_line = control_diff.candidate_line(mapped, file, line) if mapped is not None else line
        location = f'{file}:{candidate_line}'
        named_location = ref in named and (ref.startswith('cargo:')
                          or (ref.startswith('python:') and isinstance(named[ref], str)
                              and re.search(r':[1-9][0-9]*$', named[ref])))
        is_assertion = ((ref.startswith('cargo:') and assertion.get('class') == 'assertion')
                        or (ref.startswith('python:') and assertion.get('error') == 'AssertionError'))
        if named_location and is_assertion:
            if candidate_line is None or named[ref] != location:
                out[ref] = {**entry, 'state': UNPROVEN_PANIC,
                            'detail': entry.get('detail', '') + f' | observed assertion does not match {named[ref]!r}'}
                continue
        if assertion.get('error') == 'AssertionError' or assertion.get('class') == 'assertion':
            out[ref] = entry
            continue
        location = f'{file}:{candidate_line}'
        if not assertion:
            # Naming a location cannot prove that an unlocated Cargo failure reached it.
            if ref.startswith('cargo:'):
                out[ref] = {**entry, 'state': UNPROVEN_PANIC,
                            'detail': entry.get('detail', '') + ' | cargo FAIL without an observed panic location'}
            else:
                out[ref] = entry
        elif assertion.get('class') == 'fixture':
            out[ref] = {**entry, 'state': FIXTURE_FAILURE,
                        'detail': entry.get('detail', '') + f' | fixture panic at {location}'}
        elif candidate_line is not None and named.get(ref) == location:
            out[ref] = entry
        else:
            out[ref] = {**entry, 'state': UNPROVEN_PANIC,
                        'detail': entry.get('detail', '') + f' | panic at {location} is not an assert macro; name it in proving_assertions'}
    return out


def _assertion_in_files(entry, control_dir, test_files):
    """A red control entry only counts when it failed at an assertion inside a changed test file.

    Cargo panics carry the workspace-relative `panicked at <path>:<line>`; a python traceback frame
    is absolute inside the control worktree. A panic in production code (or a plain build failure)
    is not evidence that the corrected oracle guards anything."""
    assertion = entry.get('assertion')
    if not isinstance(assertion, dict):
        return False
    path, error = assertion.get('file'), assertion.get('error')
    if not isinstance(path, str) or error not in ('panic', 'AssertionError'):
        return False
    if not os.path.isabs(path):
        return path in test_files
    try:
        relative = Path(path).resolve().relative_to(Path(control_dir).resolve()).as_posix()
    except ValueError:
        return False
    return relative in test_files and error == 'AssertionError'


def _relative_assertion(tree, assertion):
    """Normalize an observed source location without allowing it outside the control tree."""
    file, line = assertion.get('file'), assertion.get('line')
    if not isinstance(file, str) or not isinstance(line, int) or line < 1:
        return None, None
    root = Path(tree).resolve()
    try:
        path = Path(file)
        relative = (path if path.is_absolute() else root / path).resolve().relative_to(root)
    except (OSError, ValueError):
        return None, None
    return relative.as_posix(), line


def _source_has_one_assertion(tree, file, line, column=None):
    """Require one source assertion and, for Rust, its observed macro-start column."""
    try:
        source = (Path(tree) / file).read_text(errors='surrogateescape')
        if file.endswith('.rs'):
            code = _mask_rust(source)
            lines = code.splitlines(keepends=True)
            if not 1 <= line <= len(lines):
                return False
            start = sum(len(lines[index]) for index in range(line - 1))
            end = start + len(lines[line - 1])
            match_on_line = None
            for match in _ASSERT_OPERATOR.finditer(code, start):
                if match.start() >= end:
                    break
                if match_on_line is not None:
                    return False
                match_on_line = match
            if match_on_line is None or not isinstance(column, int) or column < 1:
                return False
            prefix = source[start:match_on_line.start()]
            if not prefix.isascii():
                return False  # rustc uses Unicode display width, not character or byte offsets.
            return column == 1 + len(prefix) + 3 * prefix.count('\t')
        if file.endswith('.py'):
            parsed = ast.parse(source)
            def is_assertion(node):
                if isinstance(node, ast.Assert):
                    return True
                if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute):
                    return node.func.attr.startswith('assert') or node.func.attr == 'fail'
                if isinstance(node, ast.Raise):
                    exc = node.exc.func if isinstance(node.exc, ast.Call) else node.exc
                    return isinstance(exc, ast.Name) and exc.id == 'AssertionError'
                return False
            return sum(1 for node in ast.walk(parsed)
                       if getattr(node, 'lineno', None) == line and is_assertion(node)) == 1
    except (OSError, SyntaxError, UnicodeError, Refused):
        return False
    return False


def _strict_control_a(control, row, tree):
    """Require the observed old oracle, not another assertion in the same test or file."""
    expected = row['control_a_assertions']
    out = dict(control)
    for ref in proving_refs(row):
        entry = out.get(ref) or {'state': UNRUNNABLE, 'detail': 'no result'}
        if entry.get('state') != RED:
            continue
        assertion = entry.get('assertion') or {}
        file, line = _relative_assertion(tree, assertion)
        valid_class = (assertion.get('class') == 'assertion' if ref.startswith('cargo:')
                       else assertion.get('error') == 'AssertionError')
        if (not valid_class or file is None or f'{file}:{line}' != expected[ref]
                or not _source_has_one_assertion(tree, file, line, assertion.get('column'))):
            out[ref] = {**entry, 'state': UNPROVEN_PANIC,
                        'detail': entry.get('detail', '') + ' | control A did not observe its unique named assertion'}
    return out


def _strict_control_b(control, row, tree):
    """Control B must observe its own unique assertion, not an operand panic or neighbour."""
    out = dict(control)
    for ref in proving_refs(row):
        entry = out.get(ref) or {'state': UNRUNNABLE, 'detail': 'no result'}
        if entry.get('state') != RED:
            continue
        assertion = entry.get('assertion') or {}
        file, line = _relative_assertion(tree, assertion)
        valid_class = (assertion.get('class') == 'assertion' if ref.startswith('cargo:')
                       else assertion.get('error') == 'AssertionError')
        if (not valid_class or file is None
                or not _source_has_one_assertion(tree, file, line, assertion.get('column'))):
            out[ref] = {**entry, 'state': UNPROVEN_PANIC,
                        'detail': entry.get('detail', '') + ' | control B did not observe its unique assertion'}
    return out


def _check_defect_patch(ident, defect, candidate, patch_path):
    """B1: a defect injection mutates production behaviour only.

    The patch is split exactly like a fix patch: a hunk in a test file, a hunks set that leaves part
    of the patch out (docs/ or a .md), a build-configuration path, or a hunk inside an inline
    `#[cfg(test)]` module refuses. Otherwise replaying it could rewrite the very test it must turn red."""
    text = defect.decode(errors='surrogateescape')
    parsed, files, test_files = _split_non_test(
        text, lambda path: (candidate / path).read_text(errors='surrogateescape'))
    if test_files:
        raise Refused(f'{ident}: control_b_patch {patch_path} changes test files ({", ".join(sorted(test_files))}); '
                      'a defect injection mutates production behaviour, never the test it proves')
    if parsed != text:
        raise Refused(f'{ident}: control_b_patch {patch_path} leaves part of itself out (a skipped docs/ or .md '
                      'hunk); only production hunks are allowed')
    for path in files:
        if (path in ('Cargo.toml', 'build.rs') or path.endswith(('/Cargo.toml', '/build.rs'))
                or path.startswith(('.cargo/', '.config/'))
                or '/.cargo/' in path or '/.config/' in path):
            raise Refused(f'{ident}: control_b_patch {patch_path} changes build configuration ({path}); refused: '
                          'a defect injection must not change how the code is built')
    if not files:
        raise Refused(f'{ident}: control_b_patch {patch_path} changes no production file')
    return files


def _provision_data(root, tree):
    """Give the worktree its own copy of every vanilla cache of `root` (data/vanilla, 461 MB, and the
    older-release caches a Java 26.1.2 client joins through: data/vanilla-26.1.2 and the protocol steps
    data/vanilla-steps, a relative link into data/vanilla): a check that fails only because one is
    missing would be a false red control, or, for a Java client the server then refuses at the
    handshake, a run that waits out its deadline (ISSUE-1-25 probe, 2026-11-12: unrunnable after 1 h).
    A real copy, not hard links or a symlink to `root`: a check that writes in place must not change
    the source tree's data."""
    for source in sorted((root / 'data').glob('vanilla*')):
        target = tree / 'data' / source.name
        if target.exists() or target.is_symlink():
            continue
        (tree / 'data').mkdir(exist_ok=True)
        link = os.readlink(source) if source.is_symlink() else None
        if link is not None and not os.path.isabs(link):
            os.symlink(link, target)
        elif source.is_dir():
            subprocess.run(['cp', '-a', '--', str(source), str(target)], check=True)


def _worktree_parent(root):
    """Control worktrees live beside the other worktrees (`<work>/wt/`) on the work disk, not in /tmp."""
    return root.parent if root.parent.name == 'wt' else None


# A promotion owns one control set for its whole run: a lock plus fixed per-set control worktree
# paths (so cargo reuses each set's build artifacts instead of growing the target dir by a new path
# per run). The old single `wt/ledger-control.lock` is gone: it serialized every promote on the host
# and rows across the lanes could not close (owner D124/D127, 2026-11-27).
CONTROL_POOL = 3


def _control_tree(parent, index, slot):
    """Fixed path of control worktree `slot` in pool set `index`. The `p<index>` name keeps a set's
    trees, and their cargo slots, to itself; it also never matches the pre-pool `ledger-control-<slot>`
    paths, so a lane still running the old ledger.py cannot delete a new-version control tree."""
    return parent / f'ledger-control-p{index}-{slot}'


def _open_set_lock(parent, index):
    return os.open(str(parent / f'ledger-control-pool-{index}.lock'), os.O_CREAT | os.O_RDWR, 0o644)


def _free_set(parent, hold):
    """Take the first set whose lock is free right now, appending `(index, fd)` to `hold` and
    returning True, or returning False when every set is busy or unopenable. Non-blocking, in index
    order: a lone promote always lands on set 1 and keeps its fixed paths, so its cargo slot stays
    warm across runs. The fd goes into `hold` before the flock, so an interruption anywhere in here
    leaves the caller's `finally` able to release it."""
    for index in range(1, CONTROL_POOL + 1):
        try:
            fd = _open_set_lock(parent, index)
        except OSError:  # an unusable lock file is an unavailable set; _waiting_set reports it
            continue
        hold.append((index, fd))
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            hold.pop()
            os.close(fd)
            if error.errno not in (errno.EAGAIN, errno.EACCES, errno.EWOULDBLOCK):
                raise
            continue
        return True
    return False


def _waiting_set(parent, hold):
    """Block until any set frees, then append its `(index, fd)` to `hold`.

    A waiter must take whichever set frees first, and the only primitive that wakes exactly when a
    given lock is released is a blocking `flock` on that lock. One blocking call cannot watch three
    files, and a queue lock around the choice would leave a set idle while the waiter sleeps behind
    the one set it queued on. So the waiter starts one helper thread per set, each blocking in its own
    `flock(LOCK_EX)`; the first to acquire appends the set to `hold` and signals an `Event`, and the
    others stay blocked until their set frees, find a set already taken (or the wait abandoned),
    release at once and exit. No polling and no sleep; at most `CONTROL_POOL - 1` idle daemon threads
    per waiting promote. Each thread's `flock` sits on its own open file description, so the holds
    really exclude each other inside one process as well (the tests rely on that).

    Ownership of the winning fd is always the caller's `hold`, so the caller's `finally` releases it
    even when the wait is interrupted or abandoned: this function sets `abandoned` (which stops any
    helper from becoming a second owner) and re-raises. A helper that fails to open or lock its set
    closes its fd and is recorded; an error aborts the wait only when all `CONTROL_POOL` helpers
    failed, because one broken set must not cost the waiter the other two."""
    failures = []
    ready = threading.Event()
    guard = threading.Lock()
    state = {'abandoned': False}

    def failed(index, error):
        with guard:
            failures.append((index, error))
            all_failed = len(failures) == CONTROL_POOL
        if all_failed:
            ready.set()

    def take(index):
        try:
            fd = _open_set_lock(parent, index)
        except OSError as error:
            failed(index, error)
            return
        try:
            fcntl.flock(fd, fcntl.LOCK_EX)
        except OSError as error:
            os.close(fd)
            failed(index, error)
            return
        with guard:
            first = not hold and not state['abandoned']
            if first:
                hold.append((index, fd))
        if first:
            ready.set()
            return
        fcntl.flock(fd, fcntl.LOCK_UN)  # a later set: hand it straight to the next waiter
        os.close(fd)

    for index in range(1, CONTROL_POOL + 1):
        threading.Thread(target=take, args=(index,), daemon=True,
                         name=f'ledger-control-pool-{index}').start()
    try:
        ready.wait()
        if not hold:
            index, error = failures[0]
            raise Refused(f'cannot reserve a control set in {parent}: '
                          f'ledger-control-pool-{index}.lock: {error}')
    except BaseException:
        with guard:
            state['abandoned'] = True
        raise


@contextlib.contextmanager
def _control_lock(root):
    """Yield the index of one of `CONTROL_POOL` independent promotion sets; that set's lock is held
    until the context exits and `_worktree` builds its paths under it.

    Three, not one: the fixed control paths mean each set's cargo builds have their own target slot
    and its own copy of `data/vanilla` (461 MB) plus the older caches, so a set costs disk and target
    space but no new path per run; three keeps three promotes running at once (~1 h each under host
    load) while the queue over the 15 lanes drains, and sizing it further would multiply those copies
    for no queue gain. The promote still runs under mem-run (the owner host's memory cap and the
    boss's one-scope policy); mem-run exports KRASNOKAMEN_HARNESS_CPU_SCOPE=1 for every command, and
    each build stage's own mem-run reuses that scope. Build tokens were removed by owner D127
    (2026-11-27), so no token orders this lock; the sets only keep promotions off each other's trees.
    The winning fd lives in `hold` from the moment it is taken, so this function's `finally` releases
    it even when the wait for a set is interrupted."""
    parent = _worktree_parent(root)
    if parent is None:
        yield 1
        return
    if not os.environ.get('KRASNOKAMEN_HARNESS_CPU_SCOPE'):
        raise Refused('ledger promote must run under mem-run (KRASNOKAMEN_HARNESS_CPU_SCOPE is not set): '
                      'it takes one of wt/ledger-control-pool-<k>.lock and its build stages reuse that '
                      'scope; run <work>/solaris/tools/dev/mem-run.sh -m 12G python3 -m tools.harness '
                      'ledger promote ...')
    hold = []
    try:
        if not _free_set(parent, hold):
            _waiting_set(parent, hold)
        yield hold[0][0]
    finally:
        for _, fd in hold:
            fcntl.flock(fd, fcntl.LOCK_UN)
            os.close(fd)


@contextlib.contextmanager
def _worktree(root, commit, slot, control):
    """A disposable detached worktree of `commit` at fixed path `slot` of promotion set `control`."""
    wt = _worktree_parent(root)
    parent = wt if wt else Path(tempfile.mkdtemp(prefix='ledger-control-'))
    tree = _control_tree(parent, control, slot) if wt else parent / 'tree'
    if tree.exists():  # left by an interrupted run (the lock is held)
        _git(root, 'worktree', 'remove', '--force', str(tree), check=False)
        shutil.rmtree(tree, ignore_errors=True)
        _git(root, 'worktree', 'prune', check=False)
    try:
        _git(root, 'worktree', 'add', '--detach', str(tree), commit)
        _provision_data(root, tree)
        yield tree
    finally:
        _git(root, 'worktree', 'remove', '--force', str(tree), check=False)
        shutil.rmtree(tree, ignore_errors=True)
        if not wt:
            shutil.rmtree(parent, ignore_errors=True)


@contextlib.contextmanager
def _one_off_build_env(tree):
    """Builds in a control worktree are disposable: no incremental cache (it was 27 GB for ~70 paths)."""
    if Path(tree) == Path(REPO_ROOT):
        yield
        return
    previous = os.environ.get('CARGO_INCREMENTAL')
    os.environ['CARGO_INCREMENTAL'] = '0'
    try:
        yield
    finally:
        if previous is None:
            os.environ.pop('CARGO_INCREMENTAL', None)
        else:
            os.environ['CARGO_INCREMENTAL'] = previous


def _dirty_parts(root, *, include_ledger=False):
    """Binary diff of tracked changes and untracked file names; never include .analysis."""
    paths = ('--', '.', ':!.analysis') + (() if include_ledger else (':!docs/bugs',))
    _, diff = _git(root, 'diff', 'HEAD', '--binary', *control_diff.DIFF_OPTIONS, *paths)
    _, others = _git(root, 'ls-files', '--others', '--exclude-standard', *paths)
    return diff, sorted(others.splitlines())


def _dirty_test_paths(tree, *, cached=False):
    """Test and build inputs changed from HEAD in the index or the worktree."""
    paths = ('--', '.', ':!docs/bugs', ':!.analysis')
    base = ('--cached', 'HEAD') if cached else ('HEAD',)
    _, names = _git(tree, 'diff', *base, '--name-only', *control_diff.DIFF_OPTIONS, '-z', *paths)
    untracked = '' if cached else _git(tree, 'ls-files', '--others', '--exclude-standard', '-z', *paths)[1]

    def test_items(text):
        lines = text.splitlines(keepends=True)
        return [lines[start - 1:end] for start, end in _rust_test_ranges(text, all_items=True)]

    dirty = []
    for name in sorted(set(names.split('\0') + untracked.split('\0')) - {''}):
        path = Path(name)
        build_input = (path.name in {'Cargo.toml', 'Cargo.lock', 'build.rs', 'rust-toolchain', 'rust-toolchain.toml'}
                       or '.cargo' in path.parts or name == '.config/nextest.toml')
        if _TEST_PATH.search(name) or build_input:
            dirty.append(name)
        elif path.suffix == '.rs':
            _, before = _git(tree, 'show', f'HEAD:{name}', check=False)
            source = tree / path
            after = (_git(tree, 'show', f':{name}', check=False)[1] if cached
                     else source.read_text(errors='surrogateescape') if source.is_file() else '')
            if test_items(before) != test_items(after):
                dirty.append(name)
    return dirty


def tree_fingerprint(root, *, include_ledger=False):
    """Exact HEAD and working-state hash; promotions exclude their own ledger outputs."""
    _, head = _git(root, 'rev-parse', 'HEAD')
    diff, others = _dirty_parts(root, include_ledger=include_ledger)
    digest = hashlib.sha256(diff.encode(errors='surrogateescape'))
    for name in others:
        digest.update(name.encode(errors='surrogateescape'))
        digest.update((root / name).read_bytes() if (root / name).is_file() else b'')
    return {'head': head.strip(), 'dirty': bool(diff or others), 'sha256': digest.hexdigest()}


def _forget_bytecode(tree):
    """Drop the ignored `__pycache__` dirs a python ref left in `tree`.

    `git clean -fdq` keeps ignored files, and CPython validates a .pyc by the source mtime in
    whole seconds plus its size: a fix reversed for control B and the restore that follows often
    share both (the reversed ordinals `(1,)`/`(2,)` and the fixed `(2,)`/`(3,)` are the same
    length), so a restored tree would import the control's code and a valid promotion refused
    (SCENARIO-RANDOM-BREAK-NO-PROGRESS, 2026-11-25)."""
    for cache in (Path(tree) / 'tools').rglob('__pycache__'):
        shutil.rmtree(cache, ignore_errors=True)


def _materialize(root, tree, expected):
    """Make `tree` (a worktree) exactly the candidate `expected`: its HEAD plus the uncommitted diff and
    untracked files of `root`; Refused when the result does not reproduce the fingerprint."""
    _git(tree, 'reset', '--hard', '--quiet', expected['head'])
    _git(tree, 'clean', '-fdq')
    _forget_bytecode(tree)
    _provision_data(root, tree)
    diff, others = _dirty_parts(root)
    if diff:
        _git(tree, 'apply', '--binary', '--whitespace=nowarn', '-', stdin=diff.encode(errors='surrogateescape'))
    for name in others:
        if (root / name).is_file():
            (tree / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(root / name, tree / name)
    got = tree_fingerprint(tree)
    if (got['head'], got['sha256']) != (expected['head'], expected['sha256']):
        raise Refused('the candidate worktree does not reproduce the tree being promoted (HEAD plus uncommitted state)')


def _require_candidate_frozen(ident, root, expected):
    """Refuse a receipt for a tree that moved after the candidate was captured.

    A promote proves one tree: its HEAD plus its uncommitted state. Until this check a commit landing
    in the promoted checkout while the control ran was invisible — the control worktree was reset to
    the captured head and the row was stamped with a receipt describing a tree the repository's HEAD
    no longer was (LEDGER-PROMOTE-STAMPS-A-ROW-WHILE-MAIN-MOVES). Read immediately before the receipt
    is written; a moved HEAD or a changed uncommitted state refuses and names both fingerprints, so a
    reader can never bind a `fixed` to a tree that no longer exists at this path."""
    current = tree_fingerprint(root)
    if current['head'] != expected['head'] or current['sha256'] != expected['sha256']:
        raise Refused(f'{ident}: the tree being promoted changed while its control ran (captured '
                      f'{expected["head"][:12]}/{expected["sha256"][:12]}, now '
                      f'{current["head"][:12]}/{current["sha256"][:12]}): the receipt would describe a '
                      'stale tree, so nothing was stamped; rerun `ledger promote` on the settled tree')


def _register_server(sha256, tree):
    """Record which tree (fingerprint) a release server binary was built from by this tooling.

    One file per (binary, tree): a harness-only fix leaves the release server byte-identical on the
    candidate and on its reverted control tree, so both fingerprints must be citable at once
    (FINDINGS-20261124 F1). The name carries the head as well as the diff hash: two clean trees only
    differ by their head, and a diff-hash-only name made them overwrite each other (REVIEW-wave2-12
    m3). The legacy `<sha256>.json` name is still read, never written."""
    registry = REPO_ROOT / '.analysis/ledger-builds'
    registry.mkdir(parents=True, exist_ok=True)
    name = f'{sha256}-{tree["head"]}-{tree["sha256"]}.json'
    (registry / name).write_text(json.dumps({'sha256': sha256, 'tree': {'head': tree['head'], 'sha256': tree['sha256']}}) + '\n')


def _registration(registry, sha256, tree):
    """The registry entry for this binary and tree fingerprint, or None (legacy names included)."""
    for entry in sorted(registry.glob('*.json')) if registry.is_dir() else []:
        try:
            build = json.loads(entry.read_text())
        except (OSError, ValueError):
            continue
        if build.get('sha256') == sha256 and build.get('tree') == {'head': tree['head'], 'sha256': tree['sha256']}:
            return build
    return None


def _server_built_from(root, receipt_text, tree):
    """sha256 of the server binary a receipt names, when the tooling built it from exactly `tree`.

    The scenarios run whatever KRASNOKAMEN_SERVER_BINARY names (a pinned old build, a sibling's): the
    source fingerprint of the run says nothing about that binary, so its hash must be one that
    `_run_harness` registered for this candidate."""
    registry = root / '.analysis/ledger-builds'
    named = []
    for entry in sorted(registry.glob('*.json')) if registry.is_dir() else []:
        try:
            build = json.loads(entry.read_text())
        except (OSError, ValueError):
            continue
        if build.get('sha256') in receipt_text:
            named.append(build)
    if not named:
        raise Refused('client receipt names no server binary built from the candidate by the ledger tooling '
                      '(a pinned or foreign KRASNOKAMEN_SERVER_BINARY proves nothing about this source): '
                      'run `ledger probe --client` on the candidate and use its receipt')
    for build in named:
        if (build['tree']['head'], build['tree']['sha256']) == (tree['head'], tree['sha256']):
            return build['sha256']
    raise Refused(f"client receipt's server binary {named[0]['sha256'][:12]} was built from a different tree "
                  f"({named[0]['tree']['head'][:12]}), not the candidate")


def client_repo(root=REPO_ROOT):
    """The client checkout a `client:<sha>`/`client-test:<sha>` fix_commit is resolved in (sibling repo or env)."""
    from . import runtime

    return runtime.sibling_root('client', root)


def client_fix_kind(fix):
    """'client' | 'client-test' | None for a fix_commit text; Refused on a malformed client prefix."""
    for kind in (CLIENT_TEST_PREFIX.rstrip(':'), 'client'):
        if fix.startswith(kind + ':'):
            return kind
    return None


def client_fix_commit(fix, root=REPO_ROOT):
    """Full sha of a `client:<sha>`/`client-test:<sha>` fix_commit in the client repository.

    Refused when the sha is not a commit there."""
    kind = client_fix_kind(fix)
    if kind is None:
        raise Refused(f'fix_commit {fix}: expected client:<sha> or {CLIENT_TEST_PREFIX}<sha>')
    sha = fix[len(kind) + 1:]
    if not re.fullmatch(r'[0-9a-f]{7,40}', sha):
        raise Refused(f'fix_commit {fix}: expected {kind}:<sha>')
    repo = client_repo(root)
    if not repo.is_dir():
        raise Refused(f'fix_commit {fix}: no client checkout at {repo} (set KRASNOKAMEN_CLIENT_ROOT)')
    code, full = _git(repo, 'rev-parse', '--verify', '--quiet', f'{sha}^{{commit}}', check=False)
    if code:
        raise Refused(f'fix_commit {fix}: {sha} is not a commit of the client repository {repo}')
    return full.strip()


def client_pin(binary_path):
    """`{path, sha256, manifest_path, head, dirty}` of the client binary a run launches.

    The binary is hashed here, now, and bound to its source only through the pin-release manifest
    beside it: a checkout HEAD beside the binary says nothing about what that binary was built from.
    Missing pieces stay missing (`head`/`dirty` None, `error` says why) so promotion can refuse."""
    from . import runtime

    info = {'path': str(binary_path) if binary_path else None, 'sha256': None,
            'manifest_path': None, 'head': None, 'dirty': None}
    if not binary_path:
        info['error'] = 'KRASNOKAMEN_CLIENT_BINARY is not set: no client ran under this receipt'
        return info
    path = Path(binary_path).expanduser()
    if not path.is_absolute():
        path = runtime.sibling_root('client') / path
    info['path'] = str(path)
    try:
        with path.open('rb') as binary:
            info['sha256'] = hashlib.file_digest(binary, 'sha256').hexdigest()
    except OSError as error:
        info['error'] = f'client binary {path} unreadable: {error}'
        return info
    manifest = path.parent / 'manifest.json'
    info['manifest_path'] = str(manifest)
    try:
        pin = json.loads(manifest.read_text())
    except (OSError, ValueError) as error:
        info['error'] = f'no client pin manifest beside {path}: {error}'
        return info
    if pin.get('kind') != 'client' or pin.get('repo') != 'client':
        info['error'] = f'{manifest} is not a client pin (kind {pin.get("kind")!r}, repo {pin.get("repo")!r})'
        return info
    info['head'] = pin.get('head')
    info['dirty'] = pin.get('dirty')
    if pin.get('binary_sha256') != info['sha256']:
        info['error'] = (f'{manifest} pins a different binary ({str(pin.get("binary_sha256"))[:12]}) than the '
                         f'one that ran ({str(info["sha256"])[:12]})')
    return info


def _client_pin_of_receipt(root, receipt, path):
    """The pin head a receipt's client ran, Refused unless the receipt's pin is complete and clean."""
    recorded = receipt.get('client_binary')
    if not isinstance(recorded, dict):
        raise Refused(f'client receipt {path} records no client binary (the harness writes client_binary at '
                      'run start): rerun the gate on a pinned client')
    if recorded.get('error'):
        raise Refused(f'client receipt {path}: {recorded["error"]}')
    if not re.fullmatch(r'[0-9a-f]{64}', str(recorded.get('sha256', ''))):
        raise Refused(f'client receipt {path} records no sha256 of the client binary that ran')
    manifest_path = recorded.get('manifest_path')
    if not manifest_path:
        raise Refused(f'client receipt {path} records no client pin manifest: a binary without its source '
                      'pin proves nothing about the fix')
    try:
        pin = json.loads(Path(manifest_path).read_text())
    except (OSError, ValueError) as error:
        raise Refused(f'client receipt {path}: client pin manifest {manifest_path} unreadable: {error}')
    if pin.get('kind') != 'client' or pin.get('repo') != 'client':
        raise Refused(f'client receipt {path}: {manifest_path} is not a client pin')
    if pin.get('binary_sha256') != recorded['sha256']:
        raise Refused(f"client receipt {path}: the manifest pins binary {str(pin.get('binary_sha256'))[:12]}, "
                      f"the receipt ran {recorded['sha256'][:12]}: the pin does not describe the client that ran")
    if pin.get('dirty') is not False:
        raise Refused(f"client receipt {path}: client pin {manifest_path} is dirty ({pin.get('dirty')!r}); a "
                      'dirty client tree has no reliable source revision')
    head = pin.get('head')
    if not re.fullmatch(r'[0-9a-f]{40}', str(head or '')):
        raise Refused(f'client receipt {path}: client pin {manifest_path} records no head')
    if recorded.get('head') is not None and recorded['head'] != head:
        raise Refused(f'client receipt {path}: records client head {str(recorded["head"])[:12]} but its pin '
                      f'says {head[:12]}')
    code, _ = _git(client_repo(root), 'cat-file', '-e', f'{head}^{{commit}}', check=False)
    if code:
        raise Refused(f'client receipt {path} ran a client revision {head[:12]} that the client repository '
                      f'{client_repo(root)} does not have')
    return head


def client_contains(root, client_head, fix_full):
    """True when the client revision contains the fix commit."""
    code, _ = _git(client_repo(root), 'merge-base', '--is-ancestor', fix_full, client_head, check=False)
    return code == 0


def _assertion_maps(details):
    """Every `assertions` map a scenario report holds (its own and its scenario/named_scenario)."""
    def walk(node, depth=0):
        if depth > 3 or not isinstance(node, dict):
            return
        assertions = node.get('assertions')
        if isinstance(assertions, dict):
            yield assertions
        for key in ('scenario', 'named_scenario'):
            if key in node:
                yield from walk(node[key], depth + 1)

    return walk(details)


def _failed_assertion(details, proving):
    """Name of the assertion `proving` when a scenario report records it false, else None."""
    for assertions in _assertion_maps(details):
        for name, passed in assertions.items():
            if name == proving and passed is False:
                return name
    return None


def _first_false_assertion(details):
    """Name of the first assertion a report records false, whichever it is, or None."""
    for assertions in _assertion_maps(details):
        for name, passed in assertions.items():
            if passed is False:
                return name
    return None


def _detail_assertion(detail):
    """The assertion name a failure message carries (`… assertion failed: <name>`), or None."""
    match = re.search(r'assertion failed: (\S+)', detail or '')
    return match.group(1) if match else None


def _run_assertion(entry):
    """First assertion a graphical run's receipt records false, from its details or its own error line.

    A run's `detail` in a control can be generic ("client receipt is 'failed', not passed"), so the name
    has to come from the run itself (`entry['receipt']`), which is what the receipt branch of
    `graphical_control` already reads."""
    path = entry.get('receipt')
    if not path:
        return None
    try:
        data = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return None
    if not isinstance(data, dict):
        return None
    return _first_false_assertion(data.get('details') or {}) or _detail_assertion(data.get('error'))


def _client_ref_states(receipt, graphical_refs, proving_assertions=None):
    """{ref: GREEN|RED|None} for the row's real-client refs in one receipt; None means it never reported it."""
    from . import regressions, scenarios

    details = receipt.get('details', {})
    states = {}
    for ref in graphical_refs:
        _, profile, check = ref.split(':', 2)
        if check in scenarios.SCENARIOS:
            named = details.get('named_scenario', {})
            if receipt.get('profile') != profile or named.get('id') != check:
                states[ref] = None
            elif receipt.get('status') == 'passed':
                states[ref] = GREEN
            else:
                # RED is "the scenario ran and an assertion of it failed". A timeout, a launch error or
                # a crashed client never observed the bug, so it cannot stand as the negative control.
                states[ref] = RED if (receipt.get('status') == 'failed'
                                      and _failed_assertion(details, (proving_assertions or {}).get(ref)) is not None) else None
            continue
        try:
            if receipt.get('profile') != profile:
                states[ref] = None
                continue
            regressions._profile_verdict(receipt, profile, check)
            if receipt.get('status') == 'passed':
                states[ref] = GREEN
            else:
                states[ref] = RED if receipt.get('status') == 'failed' and _failing_verdict(
                    receipt, profile, check) else None
        except regressions.VerdictNotMet as missing:
            # A verdict that was never reported is not a red observation of the bug.
            if profile == 'native-matrix' and details.get('matrix_full_run') is not True:
                assertion = _native_matrix_assertion(receipt, check)
                expected = (proving_assertions or {}).get(ref)
                states[ref] = RED if receipt.get('status') == 'failed' and assertion is not None \
                    and (expected is None or assertion == expected) else None
            else:
                states[ref] = RED if receipt.get('status') == 'failed' and missing.value is False else None
    return states


def _receipt_identity(root, receipt_path, tree):
    """(receipt, path, server binary sha256) of a real-client result.json run on exactly `tree`."""
    path = Path(receipt_path).resolve()
    try:
        receipt = json.loads(path.read_text())
    except (OSError, ValueError) as error:
        raise Refused(f'client receipt {receipt_path} unreadable: {error}')
    if path.name != 'result.json':
        raise Refused(f'client receipt {receipt_path} is not a result.json')
    recorded = receipt.get('tree')
    if not isinstance(recorded, dict) or not re.fullmatch(r'[0-9a-f]{40}', str(recorded.get('head', ''))) or not re.fullmatch(r'[0-9a-f]{64}', str(recorded.get('sha256', ''))):
        raise Refused(f'client receipt {receipt_path} records no tree fingerprint (the harness writes it at run start): rerun the gate on the candidate')
    if recorded['head'] != tree['head']:
        raise Refused(f"client receipt ran at {recorded['head'][:12]}, not at the tree being promoted {tree['head'][:12]}: rerun the gate there")
    if recorded['sha256'] != tree['sha256']:
        raise Refused('client receipt ran with different uncommitted changes than the tree being promoted: rerun the gate on the candidate')
    server = _server_built_from(root, json.dumps(receipt), tree)
    return receipt, path, server, recorded


def check_loader_client_receipt(ident, root, receipt_path, row, tree, loader_head):
    """Validate the real-client receipt a client-surface `loader:<sha>` row carries -> info dict.

    The loader reversal proves the fix's own hunks; this receipt proves the graphical symptom on a real
    client. Both halves are one proof of one fix, so the receipt must name the Loader revision the run
    saw and that revision must be the checkout that contains the fix: a receipt from a run against
    another Loader build says nothing about this fix."""
    from . import scenarios

    graphical_refs = [ref for ref in row['regression'] if regressions.is_graphical_ref(ref)]
    if not graphical_refs:
        raise Refused(f'{ident}: a client-surface {LOADER_FIX_PREFIX}<sha> row needs a graphical harness ref '
                      '(harness:<profile>:<scenario|verdict>) naming the real-client assertion its receipt passes')
    info = check_client_receipt(root, receipt_path, graphical_refs, tree)
    try:
        data = json.loads(Path(receipt_path).read_text())
    except (OSError, ValueError) as error:
        raise Refused(f'{ident}: client receipt {receipt_path} unreadable: {error}')
    details = data.get('details') or {}
    named = details.get('named_scenario')
    revisions = named.get('repo_revisions') if isinstance(named, dict) else None
    if not isinstance(revisions, dict):
        raise Refused(f'{ident}: client receipt {receipt_path} names no Loader revision '
                      '(details.named_scenario.repo_revisions): a run that does not say which Loader it saw '
                      f'cannot prove a {LOADER_FIX_PREFIX}<sha> fix')
    recorded = revisions.get('krasnokamen-loader') or revisions.get('solaris-loader')
    if not re.fullmatch(r'[0-9a-f]{40}', str(recorded or '')):
        raise Refused(f'{ident}: client receipt {receipt_path} records Loader revision {recorded!r}, not a head: '
                      'the graphical restore has to run the Loader checkout that contains the fix')
    if recorded != loader_head:
        raise Refused(f'{ident}: client receipt {receipt_path} ran against Loader {recorded[:12]}, not the '
                      f'checkout {loader_head[:12]} that contains the fix: rerun the gate on the fixed Loader')
    passing = sorted({name for maps in _assertion_maps(details) for name, value in maps.items() if value is True})
    proving = row.get('proving_assertions') if isinstance(row.get('proving_assertions'), dict) else {}
    assertions = {}
    for ref in info['covers']:
        _, _, check = ref.split(':', 2)
        if check in scenarios.SCENARIOS:
            names = list(passing)
            if not names:
                raise Refused(f'{ident}: client receipt {receipt_path} records no passing assertion for {ref}: a '
                              'passed status without its scenario assertion is not graphical evidence')
        else:
            names = [check]
        wanted = proving.get(ref)
        if wanted:
            if wanted not in names:
                raise Refused(f'{ident}: client receipt {receipt_path} does not pass the assertion the row '
                              f'names for {ref} ({wanted!r}): ' + (', '.join(names) or 'no assertion recorded'))
            names = [wanted]
        assertions[ref] = names
    info['loader_head'] = recorded
    info['graphical_assertions'] = assertions
    return info


def check_client_control_receipt(root, receipt_path, graphical_refs, fix_full, tree, proving_assertions,
                                 require_red=True):
    """Validate the negative control of a `client:<sha>` row -> info dict.

    The control is a pinned client on the same server tree with the row's proving ref red.
    Its exact difference from the restored client is checked after both receipts are read. Multi-receipt
    aggregation uses require_red=False for supplemental green-only evidence of non-proving refs; the
    promotion still requires every proving ref to be red across the complete control set."""
    receipt, path, server, recorded = _receipt_identity(root, receipt_path, tree)
    if not graphical_refs:
        raise Refused('a client:<sha> fix_commit needs a real-client ref to carry the control')
    states = _client_ref_states(receipt, graphical_refs, proving_assertions)
    red = [ref for ref, state in states.items() if state == RED]
    if not red and require_red:
        raise Refused(f"client receipt {path} is not red on any of the row's real-client refs ("
                      + ', '.join(f'{ref}={states[ref] or "unreported"}' for ref in graphical_refs)
                      + '): a control that stays green does not test the fix')
    client_head = _client_pin_of_receipt(root, receipt, path)
    return {'path': str(path), 'client_head': client_head, 'server_binary_sha256': server,
            'red': red, 'states': states}


def check_client_receipt(root, receipt_path, graphical_refs, tree):
    """Validate the supplied real-client receipt -> info dict.

    Refused unless the harness recorded, at run start, a clean tree revision equal to `tree` (the
    candidate being promoted, which contains the fix_commit)."""
    from . import scenarios

    path = Path(receipt_path).resolve()
    try:
        receipt = json.loads(path.read_text())
    except (OSError, ValueError) as error:
        raise Refused(f'client receipt {receipt_path} unreadable: {error}')
    if path.name != 'result.json' or receipt.get('status') != 'passed':
        raise Refused(f"client receipt {receipt_path} is not a passed result.json (status {receipt.get('status')!r})")
    details = receipt.get('details', {})
    covered = []
    for ref in graphical_refs:
        _, profile, check = ref.split(':', 2)
        if check in scenarios.SCENARIOS:
            if receipt.get('profile') == profile and details.get('named_scenario', {}).get('id') == check:
                covered.append(ref)
        elif receipt.get('profile') == profile:
            try:
                regressions._profile_verdict(receipt, profile, check)
                covered.append(ref)
            except RuntimeError:
                pass
    if not covered:
        raise Refused(f"client receipt {receipt_path} does not pass any of the row's real-client refs: {', '.join(graphical_refs)}")
    _, _, server, recorded = _receipt_identity(root, path, tree)
    return {'path': str(path), 'tree_head': recorded['head'], 'tree_dirty': bool(recorded.get('dirty')), 'tree_sha256': recorded['sha256'],
            'server_binary_sha256': server, 'covers': covered, 'profile': receipt.get('profile')}


def check_client_receipts(root, receipt_paths, graphical_refs, tree):
    """Validate one or more exact-tree candidate receipts and union the refs they prove.

    Each receipt is independently bound to this candidate and its registered server binary. A receipt
    that covers no requested ref is rejected by `check_client_receipt`, rather than being used to make
    an unrelated run look like evidence."""
    paths = list(receipt_paths) if isinstance(receipt_paths, (list, tuple)) else [receipt_paths]
    infos = [check_client_receipt(root, path, graphical_refs, tree) for path in paths]
    if len(infos) == 1:
        return infos[0]
    return {'receipts': infos, 'covers': sorted({ref for info in infos for ref in info['covers']})}


def check_client_restore_receipt(root, receipt_path, graphical_refs, fix_full, tree):
    """Validate the restore of a `client:<sha>` row -> info dict.

    A passed receipt of the candidate whose client contains the fix and whose ref is green: the pair
    with its control proves the ref follows the client fix, on this server tree."""
    receipt, path, server, recorded = _receipt_identity(root, receipt_path, tree)
    if receipt.get('status') != 'passed':
        raise Refused(f"client receipt {path} is not a passed result.json (status {receipt.get('status')!r})")
    states = _client_ref_states(receipt, graphical_refs)
    green = [ref for ref, state in states.items() if state == GREEN]
    if not green:
        raise Refused(f"client receipt {path} does not pass any of the row's real-client refs ("
                      + ', '.join(f'{ref}={states[ref] or "unreported"}' for ref in graphical_refs) + ')')
    client_head = _client_pin_of_receipt(root, receipt, path)
    if not client_contains(root, client_head, fix_full):
        raise Refused(f'client receipt {path} ran the client at {client_head[:12]}, which does not contain the fix '
                      f'{fix_full[:12]}: the restore has to run the fixed client')
    return {'path': str(path), 'client_head': client_head, 'server_binary_sha256': server,
            'green': green, 'states': states, 'tree_head': recorded['head'],
            'tree_dirty': bool(recorded.get('dirty')), 'tree_sha256': recorded['sha256']}


def _aggregate_client_pair_receipts(ident, infos, state_key, head_description):
    heads = {info['client_head'] for info in infos}
    if len(heads) != 1:
        raise Refused(f'{ident}: all {head_description} receipts must run one client head, got '
                      + ', '.join(sorted(head[:12] for head in heads)))
    states = {}
    for info in infos:
        for ref, state in info['states'].items():
            if state is None:
                continue
            if ref in states and states[ref] != state:
                raise Refused(f'{ident}: conflicting {head_description} states for {ref}: '
                              f'{states[ref]} versus {state}')
            states[ref] = state
    return {'receipts': infos, 'client_head': next(iter(heads)),
            state_key: sorted({ref for info in infos for ref in info[state_key]}), 'states': states}


def check_client_control_receipts(ident, root, receipt_paths, graphical_refs, fix_full, tree, proving_assertions):
    paths = list(receipt_paths) if isinstance(receipt_paths, (list, tuple)) else [receipt_paths]
    if len(paths) == 1:
        return check_client_control_receipt(root, paths[0], graphical_refs, fix_full, tree, proving_assertions)
    infos = [check_client_control_receipt(root, path, graphical_refs, fix_full, tree, proving_assertions,
                                          require_red=False)
             for path in paths]
    return _aggregate_client_pair_receipts(ident, infos, 'red', 'pre-fix control')


def check_client_restore_receipts(ident, root, receipt_paths, graphical_refs, fix_full, tree):
    paths = list(receipt_paths) if isinstance(receipt_paths, (list, tuple)) else [receipt_paths]
    infos = [check_client_restore_receipt(root, path, graphical_refs, fix_full, tree) for path in paths]
    return infos[0] if len(infos) == 1 else _aggregate_client_pair_receipts(ident, infos, 'green', 'fixed restore')


def _verbatim_patch_id(repo, patch):
    if not patch:
        return None
    code, output = _git(repo, 'patch-id', '--verbatim', stdin=patch.encode(errors='surrogateescape'), check=False)
    return output.split()[0] if code == 0 and output.split() else None


def _check_client_control_delta(root, control_head, restore_head, fix_full):
    """Require the control-to-restore production patch to be exactly the fix's production patch."""
    repo = client_repo(root)
    fix_patch, fix_paths, _ = non_test_patch(repo, fix_full)
    _, delta = _git(repo, 'diff', *control_diff.DIFF_OPTIONS, control_head, restore_head)
    actual, actual_paths, _ = _split_non_test(delta, lambda path: _git(repo, 'show', f'{restore_head}:{path}')[1])
    expected_id, actual_id = (_verbatim_patch_id(repo, patch) for patch in (fix_patch, actual))
    if expected_id is None or expected_id != actual_id:
        extra = sorted(set(actual_paths) - set(fix_paths))
        changed = sorted(set(actual_paths) | set(fix_paths))
        raise Refused('client control differs from the restore by more than the fix non-test hunks; '
                      f'extra paths: {", ".join(extra) or "(none; changed hunks in " + ", ".join(changed) + ")"}')
    return {'fix_patch_id': expected_id, 'paths': fix_paths}


def _mark_fixed(text, ident, promotion):
    """One row file's text with its status flipped and the promotion receipt recorded."""
    if not re.search(rf'(?m)^id = "{re.escape(ident)}"[ \t]*$', text):
        raise Refused(f'{ident}: the row file does not hold that id')
    index = _key_line(text, 'status')
    lines = text.splitlines(keepends=True)
    if index is None or not re.fullmatch(r'status = "open"[ \t]*\n?', lines[index]):
        raise Refused(f'{ident}: no `status = "open"` line to flip')
    lines[index] = 'status = "fixed"\n'
    return f'{"".join(lines).rstrip(chr(10))}\npromotion = "{promotion}"\n'


def _record_promotion(root, ident, receipt):
    """Write the promotion receipt and flip the row's own file; restore the row if it does not reload."""
    promotion = f'{regressions.PROMOTION_DIR}/{ident}.json'
    path = row_path(root, ident)
    if not path.is_file():
        raise Refused(f'{ident}: no row file {_relative(root, path)}')
    original = path.read_text(encoding='utf-8')
    (root / promotion).parent.mkdir(parents=True, exist_ok=True)
    (root / promotion).write_text(json.dumps(receipt, indent=2) + '\n')
    path.write_text(_mark_fixed(original, ident, promotion), encoding='utf-8')
    try:
        written = next(bug for bug in load_rows(root) if bug['id'] == ident)
        assert written['status'] == 'fixed' and written['promotion'] == promotion
    except Exception:
        path.write_text(original, encoding='utf-8')
        raise


def _promote_client_build(ident, *, row, fix, root, tree_now, dry_run, ctx, client_receipt):
    ref, = row['regression']
    regressions._parse_ref(ref)
    if not client_receipt:
        raise Refused(f'{ident}: client-build needs --client-receipt with a retained compile and runtime result')
    fix_full = client_fix_commit(fix, root)
    control, restored, runtime = client_build.verify(root, tree_now, row, fix_full, Path(client_receipt).resolve())
    _require_candidate_frozen(ident, root, tree_now)
    receipt = {
        'id': ident, 'verdict': 'promoted', 'fix_commit': fix, 'fix_commit_full': fix_full,
        'promoted_at': datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
        'tree_head': tree_now['head'], 'tree_dirty': tree_now['dirty'], 'tree_sha256': tree_now['sha256'],
        'client_fix': True, 'control_tree': 'client', 'control': client_build.CONTROL,
        'negative_control': {ref: control}, 'restored': {ref: restored}, 'client_receipt': runtime,
        'artifact_dir': str(ctx.artifact_dir),
    }
    (ctx.artifact_dir / 'promote.json').write_text(json.dumps(receipt, indent=2) + '\n')
    if not dry_run:
        _record_promotion(root, ident, receipt)
    return receipt


def _promote_client_fix(ident, *, row, fix, root, tree_now, dry_run, ctx, client_receipt, client_control_receipt, runner):
    """A client fix needs a real-client red/green pair and all candidate refs green."""
    fix_full = client_fix_commit(fix, root)
    refs = row['regression']
    if not refs:
        raise Refused(f'{ident}: no registered check (regression is empty)')
    for ref in refs:
        try:
            regressions._parse_ref(ref)
        except ValueError as error:
            raise Refused(f'{ident}: {error}')
    graphical = [ref for ref in refs if regressions.is_graphical_ref(ref)]
    if not graphical:
        raise Refused(f'{ident}: a client:<sha> fix_commit needs a real-client harness ref (a graphical check) '
                      'to carry the red control')
    if not client_control_receipt:
        raise Refused(f'{ident}: fix_commit {fix} needs the negative control (--client-control-receipt '
                      '<result.json>): a real-client receipt of the pre-fix client with the ref red')
    if not client_receipt:
        raise Refused(f'{ident}: fix_commit {fix} needs the restore (--client-receipt <result.json>): a passed '
                      'receipt of the client that contains the fix with the same ref green')
    control = check_client_control_receipts(ident, root, client_control_receipt, graphical, fix_full, tree_now,
                                            row.get('proving_assertions', {}))
    restored_info = check_client_restore_receipts(ident, root, client_receipt, graphical, fix_full, tree_now)
    delta = _check_client_control_delta(root, control['client_head'], restored_info['client_head'], fix_full)
    pair_control = {ref: {'state': state} for ref, state in (control.get('states') or {}).items() if state}
    chosen = _check_proving_choice(ident, row, pair_control, control_refs=graphical)
    stray = [ref for ref in chosen if ref not in graphical]
    if stray:
        raise Refused(f"{ident}: proving_refs names {', '.join(stray)}, which the client receipt cannot "
                      'observe: on a client fix only the real-client refs are the proving set')
    graphical_proving = [ref for ref in chosen if ref in graphical]
    if not graphical_proving:
        raise Refused(f'{ident}: proving_refs names no real-client ref, but a client:<sha> fix is proved by a '
                      'real-client receipt')
    lacking = [ref for ref in graphical_proving if ref not in control['red']]
    if lacking:
        raise Refused(f"{ident}: the control receipt is not red on every proving real-client ref "
                      f"({', '.join(lacking)}); a row that carries a non-flipping check names `proving_refs`")
    lacking_green = [ref for ref in graphical_proving if ref not in restored_info['green']]
    if lacking_green:
        raise Refused(f"{ident}: the fixed-client restore is not green on every proving real-client ref "
                      f"({', '.join(lacking_green)}); each proving ref needs its own red/green pair")
    remaining = [ref for ref in refs if ref not in restored_info['green']]
    checked = runner(ctx, remaining, root, True) if remaining else {}
    bad = {ref: checked.get(ref, {'state': UNRUNNABLE, 'detail': 'no result'})
           for ref in remaining if checked.get(ref, {}).get('state') != GREEN}
    if bad:
        raise Refused(f'{ident}: candidate refs not green: ' + '; '.join(
            f"{ref}={entry['state']} ({entry['detail']})" for ref, entry in bad.items()))
    _require_candidate_frozen(ident, root, tree_now)
    receipt = {
        'id': ident, 'verdict': 'promoted', 'fix_commit': fix, 'fix_commit_full': fix_full,
        'promoted_at': datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
        'tree_head': tree_now['head'], 'tree_dirty': tree_now['dirty'], 'tree_sha256': tree_now['sha256'],
        'client_fix': True, 'control_tree': 'client', 'control': 'client_receipt_pair',
        'negative_control': control, 'restored': restored_info, 'client_receipt': restored_info,
        'client_control_delta': delta,
        'candidate_refs': checked,
        'artifact_dir': str(ctx.artifact_dir),
    }
    (ctx.artifact_dir / 'promote.json').write_text(json.dumps(receipt, indent=2) + '\n')
    if dry_run:
        return receipt
    _record_promotion(root, ident, receipt)
    return receipt


_CLIENT_COPY_IGNORE = shutil.ignore_patterns('.git', 'target', 'dist', 'logs', '.analysis', 'model-audit',
                                              'node_modules', '*.log')


def _client_source_state(root):
    """(repo, head, untracked source files) of the client checkout, Refused when its source is dirty.

    The pair has to run on one client revision: a tracked edit under `src/` or a manifest would mean the
    control copy and the checkout are not the same source, so the reversal could prove the local edit."""
    repo = client_repo(root)
    if not repo.is_dir():
        raise Refused(f'no client checkout at {repo} (set KRASNOKAMEN_CLIENT_ROOT)')
    _, head = _git(repo, 'rev-parse', 'HEAD')
    _, status = _git(repo, 'status', '--porcelain')
    dirty, untracked = [], []
    for line in status.splitlines():
        state, path = line[:2], line[3:].strip('"')
        if not (path.endswith(('.rs', '.toml', '.lock')) or path == 'build.rs'):
            continue
        (untracked if state == '??' else dirty).append(path)
    if dirty:
        raise Refused(f'the client checkout {repo} has modified source files ({", ".join(dirty[:5])}): '
                      'commit or revert them first; a client-test pair must run on one client revision')
    return repo, head.strip(), sorted(untracked)


# The Loader's `.gradle/loom-cache` holds the remapped Minecraft dependency: without it a copy cannot
# compile offline (a reversed Java control would be unrunnable, not red). `build/` is excluded.
_LOADER_COPY_IGNORE = shutil.ignore_patterns('.git', 'build', 'node_modules', '*.log', 'run',
                                             'logs', '.idea', '.kotlin')


def _client_control_copy(repo, root, slot, ignore=None):
    """A disposable copy of a sibling checkout the fix's production hunks are reversed in.

    The checkout itself is never edited: a promotion reverses the real pre-image in a copy that
    carries the same source (every file except build output, `.git` and logs). `slot` is required and
    carries the promotion set (`...-p<k>`): two concurrent promotes sharing a copy path would delete
    each other's tree."""
    ignore = ignore or _CLIENT_COPY_IGNORE
    parent = _worktree_parent(root) or Path(tempfile.mkdtemp(prefix='ledger-client-control-'))
    tree = parent / slot
    if tree.exists():
        shutil.rmtree(tree, ignore_errors=True)
    try:
        shutil.copytree(repo, tree, ignore=ignore, symlinks=True)
    except OSError as error:
        raise Refused(f'cannot copy the checkout {repo} for the control: {error}')
    return tree


def _client_test_assertion(tree, entry, changed_files):
    """Classify one client control red: an assertion inside test code of a file the fix changed.

    A client unit test lives either in a test file or in an inline `#[cfg(test)]` module of a production
    file, and `_panic_class` treats the latter as class (c) because the path is not a test path. Here the
    inline range is read from the control tree's own source, and the assert macro has to be on the line
    the panic names. A fixture/setup panic or an assertion elsewhere in the same file never counts."""
    assertion = entry.get('assertion') or {}
    file, line = assertion.get('file'), assertion.get('line')
    if not isinstance(file, str) or not isinstance(line, int):
        return 'unproven'
    if not os.path.isabs(file):
        file = str((Path(tree) / file).resolve())
    try:
        relative = Path(file).resolve().relative_to(Path(tree).resolve()).as_posix()
    except ValueError:
        return 'unproven'
    if relative not in changed_files:
        return 'unproven'
    try:
        source = Path(file).read_text(errors='surrogateescape')
    except OSError:
        return 'unproven'
    lines = source.splitlines()
    if not 1 <= line <= len(lines):
        return 'unproven'
    in_test = bool(_TEST_PATH.search(relative))
    if not in_test and relative.endswith('.rs'):
        in_test = any(first <= line <= last for first, last in _rust_test_ranges(source))
    if not in_test or not _ASSERT_LINE.search(lines[line - 1]):
        return 'unproven'
    return 'assertion'


def _promote_client_test_fix(ident, *, row, fix, root, tree_now, dry_run, ctx, client_runner=None):
    """A `client-test:<sha>` fix: the client unit ref is red with the fix's real production hunks
    reversed, and green on the client that contains the fix.

    The reversal is `git apply -R` of the fix commit's own non-test hunks in a copy of the client
    checkout: the a/- side is the commit's pre-image, never a hand-written re-break, and a hunk that no
    longer reverses refuses instead of falling back to another tree."""
    fix_full = client_fix_commit(fix, root)
    refs = row['regression']
    if not refs:
        raise Refused(f'{ident}: no registered check (regression is empty)')
    for ref in refs:
        try:
            regressions._parse_ref(ref)
        except ValueError as error:
            raise Refused(f'{ident}: {error}')
    client_refs = [ref for ref in refs if ref.startswith('client:')]
    gate_refs = [ref for ref in refs if ref.startswith(CLIENT_GATE_PREFIX)]
    if not client_refs and not gate_refs:
        raise Refused(f'{ident}: a {CLIENT_TEST_PREFIX}<sha> fix needs a client:<crate>:<test> or '
                      f'{CLIENT_GATE_PREFIX}<id> ref to carry the pair (a harness ref would need a '
                      'real-client control)')
    repo, head, untracked = _client_source_state(root)
    if not client_contains(root, head, fix_full):
        raise Refused(f'{ident}: the client checkout {repo} at {head[:12]} does not contain the fix '
                      f'{fix_full[:12]}: check out the client revision the row was fixed on')
    patch, reversed_files, kept_test_files = non_test_patch(repo, fix_full)
    if not patch:
        raise Refused(f'{ident}: fix commit {fix} changes no production hunk, so there is no pre-image to '
                      f'reverse: a {CLIENT_TEST_PREFIX} row proves a guard a client test observes')
    repair = f'client-test control of {ident}: the fix does not reverse on {repo} at {head[:12]}; commit the ' \
             'client revision that carries its pre-image (a hand-ported re-break is not a control)'
    control = restored = None
    with contextlib.ExitStack() as stack:
        index = stack.enter_context(_control_lock(root))
        tree = _client_control_copy(repo, root, f'ledger-client-control-p{index}')
        stack.callback(shutil.rmtree, tree, True)
        check = _git(tree, 'apply', '-R', '--check', '--whitespace=nowarn', '-',
                     stdin=patch.encode(errors='surrogateescape'), check=False)
        if check[0]:
            raise Refused(repair)
        _git(tree, 'apply', '-R', '--whitespace=nowarn', '-', stdin=patch.encode(errors='surrogateescape'))
        def run_here(selected, where):
            """Run client unit refs and client-gate refs of `selected` in the checkout `where`."""
            states = {}
            tests = {_client_test(ref) for ref in selected if ref.startswith('client:')}
            gates = {ref.split(':', 1)[1] for ref in selected if ref.startswith(CLIENT_GATE_PREFIX)}
            if tests:
                states.update(_client_ref_states_of(_run_client(ctx, tests, root, where)))
            if gates:
                reversed_copy = where.resolve() != client_repo(root).resolve()
                for gate, entry in _run_client_gates(ctx, gates, root, where, pinned=not reversed_copy).items():
                    assertion = entry[2] if len(entry) > 2 else None
                    states[f'{CLIENT_GATE_PREFIX}{gate}'] = {'state': entry[0], 'detail': entry[1],
                                                            **({'assertion': assertion} if assertion else {})}
            return states

        runner = client_runner or run_here
        control = runner(client_refs + gate_refs, tree)
        changed = set(reversed_files) | set(kept_test_files)
        for ref, entry in control.items():
            if entry.get('state') != RED:
                continue
            if ref.startswith(CLIENT_GATE_PREFIX):
                # A gate's red is its own workspace diagnostic (class assertion), never an assert
                # macro in reversed test code: the command itself is the oracle the row names.
                if (entry.get('assertion') or {}).get('class') != 'assertion':
                    entry['detail'] = (entry.get('detail', '') + ' | the gate failed without its workspace '
                                       'diagnostic').strip(' |')
                    entry['state'] = UNPROVEN_PANIC
                continue
            if _client_test_assertion(tree, entry, changed) != 'assertion':
                entry['detail'] = (entry.get('detail', '') + ' | the red is not an assertion inside test code '
                                   'of a file the fix changed').strip(' |')
                entry['state'] = UNPROVEN_PANIC
        red = {ref for ref, entry in control.items() if entry['state'] == RED}
        if not red:
            raise Refused(f'{ident}: the client refs stayed green with the fix reversed: '
                          + '; '.join(f"{ref}={entry['state']} ({entry['detail']})" for ref, entry in control.items())
                          + ' (a control that stays green does not test the fix)')
        restored = runner(refs, repo) if client_runner else run_here(refs, repo)
        if not client_runner:
            others = [ref for ref in refs if not ref.startswith(('client:', CLIENT_GATE_PREFIX))]
            if others:
                restored.update(run_refs(ctx, others, root, True))
        bad = {ref: entry for ref, entry in restored.items() if entry.get('state') != GREEN}
        if bad:
            raise Refused(f'{ident}: refs not green on the client that contains the fix: '
                          + '; '.join(f"{ref}={entry['state']} ({entry['detail']})" for ref, entry in bad.items()))
    _require_candidate_frozen(ident, root, tree_now)
    receipt = {
        'id': ident, 'verdict': 'promoted', 'fix_commit': fix, 'fix_commit_full': fix_full,
        'promoted_at': datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
        'tree_head': tree_now['head'], 'tree_dirty': tree_now['dirty'], 'tree_sha256': tree_now['sha256'],
        'client_fix': True, 'control': 'client_test_reversal', 'control_tree': 'client_head',
        'fix_patch_sha256': hashlib.sha256(patch.encode(errors='surrogateescape')).hexdigest(),
        'reversed_files': reversed_files, 'kept_test_files': kept_test_files,
        'client_checkout': {'path': str(repo), 'head': head, 'untracked': untracked},
        'negative_control': control, 'restored': restored, 'client_receipt': None,
        'artifact_dir': str(ctx.artifact_dir),
    }
    (ctx.artifact_dir / 'promote.json').write_text(json.dumps(receipt, indent=2) + '\n')
    if dry_run:
        return receipt
    _record_promotion(root, ident, receipt)
    return receipt


def _client_test(ref):
    """(crate, test) of a `client:` ref."""
    _, crate, test = ref.split(':', 2)
    return crate, test


def _client_ref_states_of(results):
    """{ref: {state, detail, assertion?}} from `_run_client` results keyed by (crate, test)."""
    out = {}
    for (crate, test), entry in results.items():
        assertion = entry[2] if len(entry) > 2 else None
        out[f'client:{crate}:{test}'] = {'state': entry[0], 'detail': entry[1],
                                         **({'assertion': assertion} if assertion else {})}
    return out


# ---------------------------------------------------------------- Loader fixes
# The Loader keeps its source in `../solaris-loader`; a fix there has no core ref kind. A loader fix is
# proved by reversing its own production hunks in a copy of that checkout for a loader python test ref
# (docs/bugs/README.md). The row names the files the control reverses (`control_files`) because one
# Loader commit often carries a Gradle/Java change this row's guard does not depend on.


def loader_repo(root=REPO_ROOT):
    """The Loader checkout a `loader:<sha>` fix_commit is resolved in (sibling repo or env override)."""
    from . import runtime

    return runtime.sibling_root('loader', root)


def loader_fix_commit(fix, root=REPO_ROOT):
    """Full sha of a `loader:<sha>` fix_commit in the Loader repository; Refused when it is unknown."""
    sha = fix[len(LOADER_FIX_PREFIX):]
    if not re.fullmatch(r'[0-9a-f]{7,40}', sha):
        raise Refused(f'fix_commit {fix}: expected {LOADER_FIX_PREFIX}<sha>')
    repo = loader_repo(root)
    if not repo.is_dir():
        raise Refused(f'fix_commit {fix}: no Loader checkout at {repo} (set KRASNOKAMEN_LOADER_ROOT)')
    code, full = _git(repo, 'rev-parse', '--verify', '--quiet', f'{sha}^{{commit}}', check=False)
    if code:
        raise Refused(f'fix_commit {fix}: {sha} is not a commit of the Loader repository {repo}')
    return full.strip()


def _run_loader(ctx, tests, root, repo=None):
    """Run loader python refs {(directory, 'module.test')} with cwd `<loader>/<directory>` -> results.

    The Loader's python tests import their siblings from the directory they live in
    (`from battle_scenario import ...`), so the ref names that directory; the module path is
    resolved there, never from this checkout."""
    repo = Path(repo) if repo is not None else loader_repo(root)
    if not repo.is_dir():
        return {test: (UNRUNNABLE, f'no Loader checkout at {repo} (set KRASNOKAMEN_LOADER_ROOT)', None)
                for test in tests}
    results = {}
    for directory, test in sorted(tests):
        cwd = repo / directory
        if not cwd.is_dir():
            results[(directory, test)] = (UNRUNNABLE, f'{directory} is not in the Loader checkout', None)
            continue
        argv = [sys.executable, '-m', 'unittest', test]
        ok, text = _exec(ctx, argv, f'loader-{test.rsplit(".", 1)[-1][:24]}', cwd, None)
        summary = re.search(r'(?m)^Ran (\d+) tests? in ', text)
        skipped = re.search(r'\bskipped=(\d+)', text)
        count = int(summary.group(1)) if summary else 0
        skipped_count = int(skipped.group(1)) if skipped else 0
        if not summary or count <= skipped_count or re.search(r'(?m)^ERROR:', text):
            results[(directory, test)] = (UNRUNNABLE, 'no executed test or unittest error; see log', None)
        elif ok and re.search(r'(?m)^OK(?: \(|$)', text):
            results[(directory, test)] = (GREEN, '', None)
        elif not ok and re.search(r'(?m)^FAIL:', text):
            results[(directory, test)] = (RED, 'test assertion failed', _python_assertion(text))
        else:
            results[(directory, test)] = (UNRUNNABLE, 'no conclusive unittest result; see log', None)
    return results


# Mockito's verification failures extend `MockitoAssertionError`, which extends `AssertionError`:
# a JUnit report names the concrete subclass, so the classifier must know them by name
# (NoInteractionsWanted from a guard that must not touch the game mode, 2026-11-25).
_JUNIT_ASSERTIONS = (
    'AssertionError',
    # JUnit 5's assertions throw opentest4j's AssertionFailedError, which does not contain the
    # substring `AssertionError`, so every Jupiter assertion read as "not an assertion"
    # (spear packet control, 2026-11-28).
    'org.opentest4j.AssertionFailedError',
    'org.mockito.exceptions.verification.NoInteractionsWanted',
    'org.mockito.exceptions.verification.WantedButNotInvoked',
    'org.mockito.exceptions.verification.NeverWantedButInvoked',
    'org.mockito.exceptions.verification.TooManyActualInvocations',
    'org.mockito.exceptions.verification.TooFewActualInvocations',
    'org.mockito.exceptions.verification.ArgumentsAreDifferent',
    'org.mockito.exceptions.verification.SmartNullPointerException',
    'org.mockito.exceptions.verification.VerificationInOrderFailure',
    'org.mockito.exceptions.verification.MockitoAssertionError',
)


def _junit_assertion_failure(kind, text):
    """Whether a JUnit failure type is an assertion (JUnit's own or a Mockito verification)."""
    return any(name in kind or name in text for name in _JUNIT_ASSERTIONS)


def _gradle_junit(module_dir, selector):
    """(state, detail, assertion) of one Gradle test selector from its JUnit XML.

    Gradle writes `<module>/build/test-results/test/TEST-*.xml`; a failure counts as red only when the
    report says `AssertionError` and names the source line, so a compile error, a missing report or a
    timeout cannot stand as a control."""
    import xml.etree.ElementTree as ET

    # A Loader that sets its build directory per Minecraft version writes
    # `<module>/build/<version>/test-results/test/TEST-*.xml`; the plain path is the default layout.
    class_name = selector.rsplit('.', 1)[-1]
    results = module_dir / 'build' / 'test-results' / 'test'
    found = sorted(results.glob('TEST-*.xml')) if results.is_dir() else []
    for versioned in sorted((module_dir / 'build').glob('*/test-results/test')):
        found.extend(versioned.glob('TEST-*.xml'))
    if not found:
        return UNRUNNABLE, 'no Gradle test report (build or launch error)', None
    suites = [path for path in found if class_name in path.name]
    if not suites:
        return UNRUNNABLE, f'no JUnit report for {class_name}', None
    passed = failed = 0
    for path in suites:
        try:
            root = ET.parse(path).getroot()
        except (OSError, ET.ParseError) as error:
            return UNRUNNABLE, f'JUnit report {path.name} unreadable: {error}', None
        for case in root.iter('testcase'):
            failure = case.find('failure')
            if failure is None:
                if case.find('skipped') is None:
                    passed += 1
                continue
            failed += 1
            kind = failure.get('type') or ''
            text = failure.text or ''
            if not _junit_assertion_failure(kind, text):
                return UNRUNNABLE, f'{case.get("name")} failed with {kind or "an error"}, not an assertion', None
            # The first stack frames belong to the assertion library (AssertionFailureBuilder,
            # AssertionUtils); the control's location is the first frame whose source is in this
            # module (JUnit 5 stack shape, spear packet control 2026-11-28).
            for position in re.finditer(r'([\w.$]+)\.java:(\d+)', text):
                simple = position.group(1).rsplit('.', 1)[-1]
                sources = sorted(module_dir.glob(f'**/{simple}.java'))
                if not sources:
                    continue
                return RED, f'{case.get("name")} AssertionError', {
                    'file': str(sources[0]), 'line': int(position.group(2)), 'error': 'AssertionError'}
            continue
    if failed:
        return UNRUNNABLE, 'a failure carried no assertion location', None
    if passed:
        return GREEN, '', None
    return UNRUNNABLE, 'no executed test in the report', None


def _run_loader_gradle(ctx, tests, root, repo=None, client_jar=False):
    """Run loader Gradle refs {(module, selector)} -> {(module, selector): (state, detail, assertion)}.

    The guard of a Loader Java fix is a JUnit test, so the control has to run Gradle in the tree it
    reverses. One invocation per selector keeps the failure attribution exact."""
    repo = Path(repo) if repo is not None else loader_repo(root)
    if not repo.is_dir():
        return {test: (UNRUNNABLE, f'no Loader checkout at {repo} (set KRASNOKAMEN_LOADER_ROOT)', None)
                for test in tests}
    gradlew = repo / 'gradlew'
    if not gradlew.is_file():
        return {test: (UNRUNNABLE, f'no Gradle wrapper at {gradlew}', None) for test in tests}
    results = {}
    if client_jar is False:
        client_jar = _loader_client_jar(repo)
    for module, selector in sorted(tests):
        module_dir = repo / module
        if not module_dir.is_dir():
            results[(module, selector)] = (UNRUNNABLE, f'{module} is not in the Loader checkout', None)
            continue
        if module == 'java-agent' and client_jar is None:
            version = _loader_mc_version(repo)
            home = Path(os.environ.get('GRADLE_USER_HOME') or (main_checkout().parent / 'loader-gradle-home'))
            expected = home / 'caches' / 'fabric-loom' / (version or '') / 'minecraft-client.jar'
            results[(module, selector)] = (UNRUNNABLE, f'no clean Minecraft {version} client jar at {expected} '
                                           '(or set KRASNOKAMEN_CLIENT_JAR)', None)
            continue
        argv = [str(gradlew), f':{module}:test', '--tests', selector, '--console=plain', '--no-daemon']
        if client_jar is not None:
            # `java-agent` defaults the Minecraft jar to `<loader>/../solaris/...`, which is wrong in a
            # reversal copy; the property is the build's own override.
            argv.append(f'-Pkrasnokamen.clientJar={client_jar}')
        _exec(ctx, argv, f'loader-gradle-{selector.rsplit(".", 1)[-1][:20]}', repo, None)
        results[(module, selector)] = _gradle_junit(module_dir, selector)
    return results


def _loader_client_jar(repo):
    """Resolve a clean Minecraft jar for java-agent on the host, not a remapped merged jar."""
    given = os.environ.get('KRASNOKAMEN_CLIENT_JAR')
    if given and Path(given).is_file():
        return str(Path(given).resolve())
    repo = Path(repo).resolve()
    properties = repo / 'gradle.properties'
    try:
        text = properties.read_text()
    except OSError:
        return None
    match = re.search(r'^minecraftVersion=(\S+)$', text, re.M)
    if not match:
        return None
    version = match.group(1)
    gradle_home = Path(os.environ.get('GRADLE_USER_HOME') or (main_checkout().parent / 'loader-gradle-home'))
    for candidate in (gradle_home / 'caches' / 'fabric-loom' / version / 'minecraft-client.jar',
                      repo.parent / 'solaris/.analysis/client-automation/versions' / version / 'client.jar'):
        if candidate.is_file():
            return str(candidate.resolve())
    return None


def _loader_source_state(root):
    """(repo, head, untracked source files) of the Loader checkout; Refused when its source is dirty."""
    repo = loader_repo(root)
    if not repo.is_dir():
        raise Refused(f'no Loader checkout at {repo} (set KRASNOKAMEN_LOADER_ROOT)')
    _, head = _git(repo, 'rev-parse', 'HEAD')
    _, status = _git(repo, 'status', '--porcelain')
    dirty, untracked = [], []
    for line in status.splitlines():
        state, path = line[:2], line[3:].strip('"')
        if not path.endswith(('.py', '.java', '.kts', '.gradle', '.properties', '.toml')):
            continue
        (untracked if state == '??' else dirty).append(path)
    if dirty:
        raise Refused(f'the Loader checkout {repo} has modified source files ({", ".join(dirty[:5])}): '
                      'commit or revert them first; a loader control must run on one Loader revision')
    return repo, head.strip(), sorted(untracked)


def _loader_control_patch(repo, fix_full, control_files):
    """The fix commit's hunks for `control_files` only; Refused on anything else.

    `control_files` exists because one Loader commit often bundles a Gradle dependency or a Java
    production change this row's python guard does not depend on (reversing those breaks the run or
    proves another row). Each listed path must be a non-test file the commit changes; the patch is
    exactly those chunks, so the a/- side is still the commit's own pre-image."""
    _, diff = _git(repo, 'diff', *control_diff.DIFF_OPTIONS, f'{fix_full}^1', fix_full)
    chunks, changed = {}, set()
    for chunk in re.split(r'(?m)^(?=diff --git )', diff):
        if not chunk:
            continue
        match = re.match(r'diff --git a/(.+) b/(.+)$', chunk.splitlines()[0])
        if match is None:
            raise Refused(f'fix commit {fix_full[:12]} has an unparseable diff header')
        changed.add(match.group(2))
        chunks[match.group(2)] = chunk
    for path in control_files:
        if _skipped_doc(path) or _TEST_PATH.search(path):
            raise Refused(f'control_files names {path}, a test or docs path: a control reverses production hunks')
        if path not in changed:
            raise Refused(f'control_files names {path}, which the fix commit does not change')
        if any(line.startswith(('+++ /dev/null', '--- /dev/null', 'new file mode', 'deleted file mode'))
               for line in chunks[path].splitlines()[:4]):
            raise Refused(f'control_files names {path}, which the fix commit creates or deletes: a reversal '
                          'of it is not a pre-image')
    return ''.join(chunks[path] for path in control_files), list(control_files)


def _loader_assertion(entry, tree, ref=''):
    """A loader control red only when the failing frame is a test file inside the ref's own module.

    The test may predate the fix (a guard older than the finding), so it is not required to be one of the
    fix commit's own files: what proves the control is an AssertionError raised in test code of the module
    the ref names, never a production import error, an unrelated test or a unittest setup error."""
    assertion = entry.get('assertion')
    if not isinstance(assertion, dict) or assertion.get('error') != 'AssertionError':
        return False
    path = assertion.get('file')
    if not isinstance(path, str) or not os.path.isabs(path):
        return False
    try:
        relative = Path(path).resolve().relative_to(Path(tree).resolve()).as_posix()
    except ValueError:
        return False
    parts = ref.split(':')
    module = parts[2] if len(parts) > 2 and parts[0] == 'loader' else ''
    if module and not relative.startswith(module.rstrip('/') + '/'):
        return False
    return bool(_TEST_PATH.search(relative))


def _promote_loader_fix(ident, *, row, fix, root, tree_now, dry_run, ctx, loader_runner=None,
                        client_receipt=None):
    """A `loader:<sha>` fix: the loader python ref is red with the row's production hunks reversed.

    A client-surface row also carries a passed real-client receipt of a graphical assertion whose run
    names the same fixed Loader revision; the receipt is its restore, never a substitute for the reversal."""
    fix_full = loader_fix_commit(fix, root)
    refs = row['regression']
    if not refs:
        raise Refused(f'{ident}: no registered check (regression is empty)')
    for ref in refs:
        try:
            regressions._parse_ref(ref)
        except ValueError as error:
            raise Refused(f'{ident}: {error}')
    loader_refs = [ref for ref in refs if ref.startswith('loader:')]
    loader_python = [ref for ref in loader_refs if ref.split(':', 2)[1] == 'python']
    loader_gradle = [ref for ref in loader_refs if ref.split(':', 2)[1] == 'gradle']
    if not loader_refs:
        raise Refused(f'{ident}: a {LOADER_FIX_PREFIX}<sha> fix needs a loader ref to carry the pair — '
                      'loader:python:<dir>:<module>.<test> or loader:gradle:<module>:<class>')
    repo, head, untracked = _loader_source_state(root)
    if _git(repo, 'merge-base', '--is-ancestor', fix_full, head, check=False)[0]:
        raise Refused(f'{ident}: the Loader checkout {repo} at {head[:12]} does not contain the fix '
                      f'{fix_full[:12]}')
    client_info = None
    if client_receipt:
        client_info = check_loader_client_receipt(ident, root, client_receipt, row, tree_now, head)
    control_files = row.get('control_files')
    if not isinstance(control_files, list) or not control_files:
        raise Refused(f'{ident}: a {LOADER_FIX_PREFIX} row records control_files (the non-test files whose '
                      'hunks the control reverses); one Loader commit usually bundles changes this guard '
                      'does not depend on')
    patch, reversed_files = _loader_control_patch(repo, fix_full, control_files)
    _, _, kept_tests = non_test_patch(repo, fix_full)
    control = restored = None
    client_jar = _loader_client_jar(repo) if loader_gradle else None
    with contextlib.ExitStack() as stack:
        index = stack.enter_context(_control_lock(root))
        tree = _client_control_copy(repo, root, f'ledger-loader-control-p{index}', _LOADER_COPY_IGNORE)
        stack.callback(shutil.rmtree, tree, True)
        if _git(tree, 'apply', '-R', '--check', '--whitespace=nowarn', '-',
                stdin=patch.encode(errors='surrogateescape'), check=False)[0]:
            raise Refused(f'loader control of {ident}: the fix hunks do not reverse on {repo} at {head[:12]}; '
                          'commit the Loader revision that carries their pre-image (a hand-ported re-break is '
                          'not a control)')
        _git(tree, 'apply', '-R', '--whitespace=nowarn', '-', stdin=patch.encode(errors='surrogateescape'))
        def run_refs_here(refs, tree):
            states = {}
            if loader_python:
                states.update(_loader_ref_states(_run_loader(
                    ctx, {_loader_test(ref) for ref in refs if ref in loader_python}, root, tree), 'python'))
            if loader_gradle:
                states.update(_loader_ref_states(_run_loader_gradle(
                    ctx, {_loader_test(ref) for ref in refs if ref in loader_gradle}, root, tree, client_jar), 'gradle'))
            return states

        runner = loader_runner or run_refs_here
        control = runner(loader_refs, tree)
        for ref, entry in control.items():
            if entry.get('state') == RED and not _loader_assertion(entry, tree, ref):
                entry['state'] = UNPROVEN_PANIC
                entry['detail'] = (entry.get('detail', '') + ' | the red is not an AssertionError inside a '
                                   "test file of the ref's own module").strip(' |')
        red = {ref for ref, entry in control.items() if entry['state'] == RED}
        if not red:
            raise Refused(f'{ident}: the loader refs stayed green with the fix reversed: '
                          + '; '.join(f"{ref}={entry['state']} ({entry['detail']})" for ref, entry in control.items()))
        restored = runner(refs, repo)
        if client_info:
            for ref, names in client_info['graphical_assertions'].items():
                restored[ref] = {'state': GREEN, 'detail': 'passed real-client receipt',
                                 'receipt': client_info['path'], 'assertion': names}
        if not loader_runner:
            covered = set(client_info['covers']) if client_info else set()
            others = [ref for ref in refs if not ref.startswith('loader:') and ref not in covered]
            if others:
                restored.update(run_refs(ctx, others, root, True))
        bad = {ref: entry for ref, entry in restored.items() if entry.get('state') != GREEN}
        if bad:
            raise Refused(f'{ident}: refs not green on the Loader that contains the fix: '
                          + '; '.join(f"{ref}={entry['state']} ({entry['detail']})" for ref, entry in bad.items()))
    _require_candidate_frozen(ident, root, tree_now)
    receipt = {
        'id': ident, 'verdict': 'promoted', 'fix_commit': fix, 'fix_commit_full': fix_full,
        'promoted_at': datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
        'tree_head': tree_now['head'], 'tree_dirty': tree_now['dirty'], 'tree_sha256': tree_now['sha256'],
        'loader_fix': True, 'control': 'loader_reversal', 'control_tree': 'loader_head',
        'fix_patch_sha256': hashlib.sha256(patch.encode(errors='surrogateescape')).hexdigest(),
        'reversed_files': reversed_files, 'kept_test_files': kept_tests,
        'loader_checkout': {'path': str(repo), 'head': head, 'untracked': untracked},
        'negative_control': control, 'restored': restored, 'client_receipt': client_info,
        'graphical_assertions': client_info['graphical_assertions'] if client_info else None,
        'artifact_dir': str(ctx.artifact_dir),
    }
    (ctx.artifact_dir / 'promote.json').write_text(json.dumps(receipt, indent=2) + '\n')
    if dry_run:
        return receipt
    _record_promotion(root, ident, receipt)
    return receipt


def _loader_test(ref):
    """(directory, 'module.test') of a `loader:python:<dir>:<module>.<test>` ref."""
    _, _, rest = ref.split(':', 2)
    directory, _, test = rest.partition(':')
    return directory, test


def _loader_ref_states(results, runner='python'):
    """{ref: {state, detail, assertion?}} from `_run_loader`/`_run_loader_gradle` results."""
    out = {}
    for (location, selector), entry in results.items():
        assertion = entry[2] if len(entry) > 2 else None
        out[f'loader:{runner}:{location}:{selector}'] = {'state': entry[0], 'detail': entry[1],
                                                         **({'assertion': assertion} if assertion else {})}
    return out


def promote(ident, *, root=REPO_ROOT, client_receipt=None, client_control_receipt=None, fix_patch=None,
            dry_run=False, ctx, runner=run_refs, client_runner=None, loader_runner=None, test_lister=None):
    """Run every promotion check for `ident`; on success (and not dry_run) flip it to fixed. Refused on any failure.

    The candidate is the exact tree: HEAD plus uncommitted diff and untracked files (docs/bugs aside).
    A `client:<sha>` fix_commit is a client-repository fix: its control is a red real-client receipt of
    the pre-fix client and its restore a green one of the client that contains the fix (docs/bugs/README.md)."""
    row = next((bug for bug in load_rows(root) if bug['id'] == ident), None)
    if row is None:
        raise Refused(f'unknown ledger id {ident}')
    script_error = regressions._script_proof_error(row, require_checks=True)
    if script_error:
        raise Refused(f'{ident}: {script_error}')
    repro_error = regressions._repro_check_error(row)
    if repro_error:
        raise Refused(f'{ident}: {repro_error}')
    a_error = regressions._control_a_assertions_error(row, required=row.get('test_only_fix') is True)
    if a_error:
        raise Refused(f'{ident}: {a_error}')
    if row['status'] == 'fixed' and not dry_run:
        raise Refused(f'{ident} is already fixed (only --dry-run may re-audit a fixed row)')
    tree_now = tree_fingerprint(root)
    head = tree_now['head']
    fix = row.get('fix_commit')
    if not fix:
        raise Refused(f'{ident}: no fix_commit recorded')
    receipt_paths = list(client_receipt) if isinstance(client_receipt, (list, tuple)) \
        else ([client_receipt] if client_receipt else [])
    if len(receipt_paths) > 1 and (client_build.has_ref(row) or row.get('fix_repo') == 'plugins'
                                   or fix.startswith((CLIENT_TEST_PREFIX, LOADER_FIX_PREFIX))):
        raise Refused(f'{ident}: repeated --client-receipt is only for core commit, patch, and client pair promotions')
    client_receipt = receipt_paths[0] if len(receipt_paths) == 1 else client_receipt
    control_paths = list(client_control_receipt) if isinstance(client_control_receipt, (list, tuple)) \
        else ([client_control_receipt] if client_control_receipt else [])
    if len(control_paths) > 1 and not fix.startswith('client:'):
        raise Refused(f'{ident}: repeated --client-control-receipt is only for a client:<sha> promotion')
    client_control_receipt = control_paths[0] if len(control_paths) == 1 else client_control_receipt
    if fix.startswith('client:') and row.get('test_only_fix') is True:
        raise Refused(f'{ident}: test_only_fix is for a committed core test fix; a client:<sha> fix is proved '
                      'by real-client receipts, never by a reversed test oracle')
    build_error = client_build.row_error(row)
    if build_error:
        raise Refused(f'{ident}: {build_error}')
    if client_build.has_ref(row):
        if client_control_receipt or fix_patch:
            raise Refused(f'{ident}: the client-build control is carried in --client-receipt')
        return _promote_client_build(ident, row=row, fix=fix, root=root, tree_now=tree_now, dry_run=dry_run,
                                     ctx=ctx, client_receipt=client_receipt)
    if row.get('fix_repo') == 'plugins':
        if fix_patch or row.get('test_only_fix'):
            raise Refused(f'{ident}: a plugin manifest fix must name its Git commit')
        from . import plugin_promotion
        return plugin_promotion.promote(ident, row=row, fix=fix, root=root, tree=tree_now,
                                        dry_run=dry_run, ctx=ctx, control_path=client_control_receipt,
                                        candidate_path=client_receipt, runner=runner)
    if fix.startswith(LOADER_FIX_PREFIX):
        if row.get('test_only_fix') is True:
            raise Refused(f'{ident}: test_only_fix is for a committed core test oracle, not a loader fix')
        if client_control_receipt:
            raise Refused(f'{ident}: a {LOADER_FIX_PREFIX}<sha> fix is proved by reversing its own hunks for a '
                          'loader ref, not by a real-client control receipt')
        client_surface = regressions.needs_real_client(row)
        if client_receipt and not client_surface:
            raise Refused(f'{ident}: a {LOADER_FIX_PREFIX}<sha> fix on a row that is not client-surface is proved '
                          'by reversing its own hunks for a loader ref, not by real-client receipts')
        if client_surface and not client_receipt:
            raise Refused(f'{ident}: a {LOADER_FIX_PREFIX}<sha> fix proves only its loader ref; a client-surface row '
                          '(area client, or repro manual/client) needs a graphical real-client ref and receipt, '
                          'which this promotion cannot supply')
        return _promote_loader_fix(ident, row=row, fix=fix, root=root, tree_now=tree_now, dry_run=dry_run,
                                   ctx=ctx, loader_runner=loader_runner,
                                   client_receipt=client_receipt if client_surface else None)
    if fix.startswith(CLIENT_TEST_PREFIX):
        if row.get('test_only_fix') is True:
            raise Refused(f'{ident}: test_only_fix (a core test oracle plus its defect patch) is not the '
                           f'{CLIENT_TEST_PREFIX} kind; drop the flag and let the reversal prove the client fix')
        if client_receipt or client_control_receipt:
            raise Refused(f'{ident}: a {CLIENT_TEST_PREFIX}<sha> fix is proved by reversing its own production '
                          'hunks for the registered client unit ref, not by real-client receipts')
        return _promote_client_test_fix(ident, row=row, fix=fix, root=root, tree_now=tree_now, dry_run=dry_run,
                                        ctx=ctx, client_runner=client_runner)
    if fix.startswith('client:'):
        return _promote_client_fix(ident, row=row, fix=fix, root=root, tree_now=tree_now, dry_run=dry_run,
                                   ctx=ctx, client_receipt=client_receipt,
                                   client_control_receipt=client_control_receipt, runner=runner)
    if client_control_receipt:
        raise Refused(f'{ident}: --client-control-receipt is only for a fix_commit of the form client:<sha>')
    patch_mode = fix.startswith('patch:')
    if patch_mode:
        full = fix
    else:
        code, full = _git(root, 'rev-parse', '--verify', '--quiet', f'{fix}^{{commit}}', check=False)
        if code:
            raise Refused(f'{ident}: fix_commit {fix} is not a commit of this repository')
        full = full.strip()
        code, _ = _git(root, 'merge-base', '--is-ancestor', full, 'HEAD', check=False)
        if code:
            raise Refused(f'{ident}: fix_commit {fix} is not contained in this tree (HEAD)')
    refs = row['regression']
    if not refs:
        raise Refused(f'{ident}: no registered check (regression is empty)')
    for ref in refs:
        try:
            regressions._parse_ref(ref)
        except ValueError as error:
            raise Refused(f'{ident}: {error}')
    graphical = [ref for ref in refs if regressions.is_graphical_ref(ref)]
    receipt_info = None
    if regressions.needs_real_client(row) and not graphical:
        raise Refused(f'{ident}: client-surface row has no real-client harness ref')
    if regressions.needs_real_client(row) and not client_receipt:
        raise Refused(f'{ident}: client-surface row needs a passed real-client receipt (--client-receipt <result.json>)')
    if client_receipt:
        receipt_info = check_client_receipts(root, client_receipt, graphical, tree_now)
    test_only = row.get('test_only_fix') is True
    if test_only and patch_mode:
        raise Refused(f'{ident}: test_only_fix is only for a committed fix_commit, not {fix}')
    patch, fix_patch_text = None, None
    if patch_mode:
        if not fix_patch:
            raise Refused(f'{ident}: fix_commit is {fix}: supply the patch with --fix-patch <file>')
        fix_patch_text = Path(fix_patch).read_text(errors='surrogateescape')
    elif fix_patch:
        raise Refused(f'{ident}: --fix-patch is only for a fix_commit of the form patch:<sha256>')
    if not patch_mode:
        if test_only:
            _, diff = _git(root, 'diff', *control_diff.DIFF_OPTIONS, f'{full}^1', full)
            patch, reversed_files = _split_test_hunks(diff, row.get('control_a_files'))
            test_files = []
            if not patch:
                raise Refused(f'{ident}: fix commit {fix} changes no test file: test_only_fix needs a fix in test files')
        else:
            patch, reversed_files, test_files = non_test_patch(root, full)
            if not patch:
                raise Refused(f'{ident}: fix commit {fix} has no non-test hunks to reverse')
    reverse = ['apply', '-R', '--whitespace=nowarn', '-']
    defect_control, defect, defect_sha, defect_rel, proving = None, None, None, None, []
    if test_only:
        # M2: the defect patch that proves the corrected test is the committed one. The worktree is
        # not the source (it can change between the audit and the promotion), so the bytes applied
        # are `git show HEAD:<path>`, hashed and cross-checked against the row's control_b_sha256.
        defect_rel = row.get('control_b_patch')
        if not isinstance(defect_rel, str) or not defect_rel:
            raise Refused(f'{ident}: test_only_fix needs control_b_patch (a committed defect-injection patch)')
        if defect_rel.startswith('/') or '..' in defect_rel.split('/'):
            raise Refused(f'{ident}: control_b_patch must be a repo-relative path, got {defect_rel!r}')
        code, committed = _git(root, 'show', f'HEAD:{defect_rel}', check=False)
        if code:
            raise Refused(f'{ident}: control_b_patch {defect_rel} is not committed at HEAD '
                          '(an untracked defect patch can change between audit and promotion)')
        defect = committed.encode(errors='surrogateescape')
        defect_sha = hashlib.sha256(defect).hexdigest()
        if row.get('control_b_sha256') != defect_sha:
            raise Refused(f'{ident}: control_b_sha256 is {row.get("control_b_sha256")!r}, but the committed '
                          f'{defect_rel} hashes to {defect_sha}; record the committed patch hash on the row')
        try:
            worktree_bytes = (root / defect_rel).read_bytes()
        except OSError:
            raise Refused(f'{ident}: control_b_patch {defect_rel} is not in the worktree') from None
        if worktree_bytes != defect:
            raise Refused(f'{ident}: the worktree copy of {defect_rel} differs from HEAD; commit it first '
                          '(the applied bytes are the committed ones)')
    with contextlib.ExitStack() as stack:
        control_set = stack.enter_context(_control_lock(root))
        # Restore always runs on the exact tree being promoted: its HEAD plus any uncommitted diff and
        # untracked files (verified against the fingerprint), never on fix_commit.
        candidate = stack.enter_context(_worktree(root, head, 'candidate', control_set))
        _materialize(root, candidate, tree_now)
        dirty_tests = set(_dirty_test_paths(root, cached=True))
        if tree_now['dirty']:
            dirty_tests.update(_dirty_test_paths(candidate))
        if dirty_tests:
            raise Refused(f"{ident}: commit or remove uncommitted test changes before promotion "
                          f"(including build inputs): {', '.join(sorted(dirty_tests))}")
        if test_only:
            missing = _uncovered_test_files(candidate, reversed_files, refs)
            if missing:
                raise Refused(f"{ident}: test_only_fix has no ref whose test is defined in {', '.join(missing)} "
                              '(every changed test file must hold the exact test the row registers)')
            defect_files = _check_defect_patch(ident, defect, candidate, defect_rel)
        if patch_mode:
            # An uncommitted fix: the supplied patch, split like a commit; its identity is the hash of
            # its non-test hunks, and it must still apply in reverse on the exact candidate.
            patch, reversed_files, test_files = _split_non_test(
                fix_patch_text, lambda path: (candidate / path).read_text(errors='surrogateescape'))
            digest = 'patch:' + hashlib.sha256(patch.encode(errors='surrogateescape')).hexdigest()
            if not patch:
                raise Refused(f'{ident}: the fix patch has no non-test hunks to reverse')
            if digest != fix:
                raise Refused(f"{ident}: the fix patch's non-test hunks are {digest}, not the recorded {fix}")
            if _git(candidate, 'apply', '-R', '--check', '--whitespace=nowarn', '-', stdin=patch.encode(errors='surrogateescape'), check=False)[0]:
                raise Refused(f'{ident}: the fix patch does not apply in reverse on the candidate (edited or re-broken since it was recorded)')
        # Control: reverse the fix's non-test hunks onto the candidate; a committed fix whose hunks no
        # longer apply there is re-recorded as a `patch:` of the candidate, never measured at its
        # historical commit (D131 P1-1).
        elif _git(candidate, 'apply', '-R', '--check', '--whitespace=nowarn', '-', stdin=patch.encode(errors='surrogateescape'), check=False)[0]:
            if test_only:
                # M3: control A restores the old oracle on current code.
                raise Refused(f"{ident}: the fix's test hunks do not reverse onto the tree being promoted, so "
                              'control A cannot run against current code (control_tree must be head)')
            raise Refused(f'{ident}: fix no longer reverses on the candidate; use patch: mode')
        control_tree, control_dir = 'head', candidate
        # D128 guard, on the tree being promoted: its compiled tests and corpus lock against the same
        # tree with the whole fix reversed (test hunks included). The candidate is restored afterwards.
        if patch_mode:
            fix_diff = fix_patch_text
        else:
            parent = f'{full}^1' if _git(root, 'rev-parse', '--verify', '--quiet', f'{full}^1', check=False)[0] == 0 \
                else oracle_guard.EMPTY_TREE
            _, fix_diff = _git(root, 'diff', '--binary', *control_diff.DIFF_OPTIONS, parent, full,
                               '--', '.', ':!docs/bugs', ':!.analysis')
        try:
            test_guard = oracle_guard.promotion_guard(
                candidate, fix_diff, test_lister or functools.partial(_test_listing, ctx), patch=patch_mode)
        except oracle_guard.GuardRefused as error:
            raise Refused(f'{ident}: {error}')
        _materialize(root, candidate, tree_now)
        # Stage the candidate content first: a dirty tree's unstaged diff would otherwise mix with
        # the reversal, and control B's changed-line ranges are read from that diff (review N-b).
        _git(control_dir, 'add', '-A')
        _git(control_dir, *reverse, stdin=patch.encode(errors='surrogateescape'))
        # The identity of the tree the control runs on: `graphical-control` binds a later run or receipt
        # to exactly this fingerprint, so a reverse-applied-looking tree with other edits cannot pass
        # (review B1). Read before control B resets the tree.
        control_fingerprint = tree_fingerprint(control_dir)
        try:
            applied, control_mapping = control_diff.capture(control_dir, reversed_files)
        except control_diff.DiffError as error:
            raise Refused(f'{ident}: control A: {error}') from error
        expected_a = row['control_a_assertions'] if test_only else None
        control = _classify_control(ident, runner(ctx, refs, control_dir, True), row, control_dir,
                                    expected=expected_a, mapped=None if test_only else control_mapping)
        if test_only:
            control = _strict_control_a(control, row, control_dir)
        valid_red = {ref for ref, entry in control.items()
                     if entry['state'] == RED and _assertion_in_files(entry, control_dir, reversed_files)} \
            if test_only else {ref for ref, entry in control.items() if entry['state'] == RED}
        if not valid_red:
            raise Refused(f"{ident}: negative control ({control_tree}) did not go red at an assertion with the fix reversed: "
                          + '; '.join(f"{ref}={entry['state']}" + (f" ({entry['detail']})" if entry['detail'] else '') for ref, entry in control.items())
                          + (f" (a red outside {', '.join(reversed_files)} is not evidence: a production panic or a build "
                             'failure is not control A)' if test_only else
                             ' (a check that stays green does not test the fix; one that cannot build or run without it cannot show an assertion failing)'))
        proving = sorted(_check_proving_choice(ident, row, control))
        if test_only:
            # A test-only red outside the reversed files is not control A at all, so the precise
            # control-A message wins; the proving set still has to be covered by it.
            uncovered = [ref for ref in proving if ref not in valid_red]
        else:
            _require_control_red(ident, control, proving)
            uncovered = [ref for ref in proving if ref not in valid_red]
        if uncovered:
            raise Refused(f"{ident}: negative control ({control_tree}) did not go red at an assertion with the fix reversed: "
                          + '; '.join(f"{ref}={entry['state']}" + (f" ({entry['detail']})" if entry['detail'] else '') for ref, entry in control.items())
                          + (f" (a red outside {', '.join(reversed_files)} is not evidence: a production panic or a build "
                             'failure is not control A)' if test_only else
                             ' (a check that stays green does not test the fix; one that cannot build or run without it cannot show an assertion failing)')
                          + (f" [not red on {', '.join(uncovered)}]" if uncovered and not test_only else ''))
        if test_only:
            # Control B: restoring the old oracle only shows the old assertion was red, which a wrongly
            # deleted assertion also gives. Re-introduce the defect the test claims to catch and require
            # the corrected test to go red, so the guard's own direction is proven too.
            # The reversed hunks' line numbers in the candidate come from the reversal just applied,
            # read before the tree is reset for control B (git applies at an offset once a file grows).
            # Context lines do not count: the red must sit on a changed line, or on an operator that
            # starts at the red line and spans one (a multi-line assert), or be named by the row.
            # `applied` was captured before running control A.
            changed = _changed_old_lines(applied)
            _materialize(root, candidate, tree_now)
            _git(candidate, 'add', '-A')
            if _git(candidate, 'apply', '--check', '--whitespace=nowarn', '-', stdin=defect, check=False)[0]:
                raise Refused(f"{ident}: control_b_patch {row['control_b_patch']} does not apply on the tree being promoted")
            _git(candidate, 'apply', '--whitespace=nowarn', '-', stdin=defect)
            try:
                _, defect_mapping = control_diff.capture(candidate, defect_files)
            except control_diff.DiffError as error:
                raise Refused(f'{ident}: control B: {error}') from error
            defect_control = _classify_control(ident, runner(ctx, refs, candidate, True), row, candidate,
                                               mapped=defect_mapping)
            defect_control = _strict_control_b(defect_control, row, candidate)
            def in_changed(entry, ref):
                assertion = entry.get('assertion') or {}
                file, line = assertion.get('file'), assertion.get('line')
                if not isinstance(file, str) or not isinstance(line, int):
                    return False
                if os.path.isabs(file):
                    try:
                        file = Path(file).resolve().relative_to(Path(candidate).resolve()).as_posix()
                    except ValueError:
                        return False
                candidate_line = control_diff.candidate_line(defect_mapping, file, line)
                if candidate_line is None:
                    return False
                lines = changed.get(file, set())
                if candidate_line in lines:
                    return True
                span = _operator_span(candidate, file, line)
                candidate_end = control_diff.candidate_line(defect_mapping, file, span[1]) if span else None
                if candidate_end is not None and any(candidate_line <= changed_line <= candidate_end
                                                     for changed_line in lines):
                    return True
                return row_named.get(ref) == f'{file}:{candidate_line}'

            row_named = row.get('proving_assertions') if isinstance(row.get('proving_assertions'), dict) else {}
            valid_b = {ref for ref, entry in defect_control.items()
                       if entry['state'] == RED and _assertion_in_files(entry, candidate, reversed_files)
                       and in_changed(entry, ref)}
            if not valid_b:
                raise Refused(f"{ident}: defect-injection control ({defect_rel}) did not go red at an assertion "
                              f"inside a hunk the fix reversed in {', '.join(reversed_files)}: "
                              + '; '.join(f"{ref}={entry['state']}" + (f" ({entry['detail']})" if entry['detail'] else '') for ref, entry in defect_control.items())
                              + ' (the corrected test does not catch the behaviour it claims to guard)')
            proving = sorted(valid_red & valid_b)
            if not proving:
                raise Refused(f'{ident}: control A red {sorted(valid_red)} and control B red {sorted(valid_b)} do '
                              'not overlap: the same test has to flip both ways, so the corrected oracle is '
                              'proven in its own direction and not merely the old assertion')
            for ref in proving:
                if _ref_test_file(candidate, ref, reversed_files) is None:
                    raise Refused(f'{ident}: proving ref {ref} is not defined in '
                                  f"{', '.join(reversed_files)}: a bare name from another file proves nothing")
            lacking = [ref for ref in proving_refs(row) if ref not in proving]
            if lacking:
                raise Refused(f"{ident}: the declared proving refs {', '.join(lacking)} are not red on both "
                              'controls: a test-only row proves the refs that flip in each direction')
        _materialize(root, candidate, tree_now)
        # The negative control above proves the reversal goes red. A supplied receipt already proves the
        # same ref green on this exact candidate fingerprint and registered candidate server, including
        # after a red control; rerunning that restore adds no identity or behavioural evidence.
        covered = set(receipt_info['covers']) if receipt_info else set()
        restored = runner(ctx, [ref for ref in refs if ref not in covered], candidate, True) if len(covered) < len(refs) else {}
        receipt_infos = receipt_info.get('receipts', [receipt_info]) if receipt_info else []
        receipt_restored = {ref: {'receipt': info['path']} for info in receipt_infos for ref in info['covers']}
        _require_same_client_binary(ident, control, {**receipt_restored, **restored})
        bad = {ref: entry for ref, entry in restored.items() if entry['state'] != GREEN}
        if bad:
            raise Refused(f"{ident}: check not green on the tree being promoted ({head[:12]}): "
                          + '; '.join(f"{ref}={entry['state']} ({entry['detail']})" for ref, entry in bad.items()))
    _require_candidate_frozen(ident, root, tree_now)
    receipt = {
        'id': ident, 'verdict': 'promoted', 'fix_commit': fix, 'fix_commit_full': full,
        'promoted_at': datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
        'tree_head': head, 'tree_dirty': tree_now['dirty'], 'tree_sha256': tree_now['sha256'], 'control_tree': control_tree,
        'control_tree_sha256': control_fingerprint['sha256'], 'control_tree_head': control_fingerprint['head'],
        'control': 'test_hunks' if test_only else 'reversed_fix_hunks',
        'control_b': ({'patch': defect_rel, 'sha256': defect_sha, 'proving': proving,
                       'negative_control': defect_control} if test_only else None),
        'fix_patch_sha256': fix[len('patch:'):] if patch_mode else None,
        'reversed_files': reversed_files, 'kept_test_files': test_files,
        'negative_control': control, 'restored': restored, 'client_receipt': receipt_info,
        'test_guard': test_guard, 'artifact_dir': str(ctx.artifact_dir),
    }
    if test_only:
        receipt['control_a_assertions'] = {ref: row['control_a_assertions'][ref] for ref in proving_refs(row)}
    (ctx.artifact_dir / 'promote.json').write_text(json.dumps(receipt, indent=2) + '\n')
    if dry_run:
        return receipt
    _record_promotion(root, ident, receipt)
    return receipt


# ------------------------------------------------- graphical control (backfill)


def _reversed_patch(root, row, promotion):
    """The patch a promoted row's control reversed: its committed patch, or the fix commit's production hunks."""
    fix = row['fix_commit']
    if fix.startswith('patch:'):
        path = regressions._patch_file(row['id'], fix[len('patch:'):])
        if path is None:
            raise Refused(f"{row['id']}: no committed patch for {fix}; nothing to reverse for the control")
        return path.read_text(errors='surrogateescape')
    fix_full = client_fix_commit(fix, root) if client_fix_kind(fix) else None
    if fix_full is not None:
        raise Refused(f"{row['id']}: a client fix carries its own receipt pair; nothing to backfill")
    code, full = _git(root, 'rev-parse', '--verify', '--quiet', f'{fix}^{{commit}}', check=False)
    if code:
        raise Refused(f"{row['id']}: fix_commit {fix} is not a commit of this repository")
    patch, _, _ = non_test_patch(root, full.strip())
    if not patch:
        raise Refused(f"{row['id']}: fix commit {fix} has no production hunk to reverse")
    return patch


def _graphical_backfill(ident, promotion, entries, recorded):
    """The promotion receipt's backfill record with `recorded` appended (old dict shape normalised)."""
    base = promotion.get('graphical_control_backfill')
    history = list(base) if isinstance(base, list) else ([base] if isinstance(base, dict) else [])
    history.append(recorded)
    new = dict(promotion)
    new['negative_control'] = entries
    new['graphical_control_backfill'] = history
    return new


def _cited_by_other_rows(root, ref, ident):
    """True when another row registers `ref`: a shared scene's failing assertion may be another symptom."""
    return any(bug['id'] != ident and ref in (bug.get('regression') or []) for bug in load_rows(root))


def graphical_control(ident, *, root=REPO_ROOT, receipt=None, control_tree=None, dry_run=False, ctx, runner=run_refs):
    """Record the graphical negative control of an already promoted row (backfill).

    Promotion of a client-visible row records its graphical control `unrunnable` when no reverted-pin
    run was available at promotion time (`docs/bugs/README.md`). This re-runs only those graphical refs against
    the reversed tree, or validates a receipt of such a run, and writes the red into the row's
    promotion receipt. It never changes a row's status and never accepts a green or a non-assertion."""
    row = next((bug for bug in load_rows(root) if bug['id'] == ident), None)
    if row is None:
        raise Refused(f'unknown ledger id {ident}')
    if row['status'] != 'fixed':
        raise Refused(f'{ident} is {row["status"]}, not fixed: backfill records the control of a promotion, '
                      'it never promotes')
    promotion_rel = row.get('promotion')
    promotion_path = root / str(promotion_rel)
    try:
        promotion = json.loads(promotion_path.read_text())
    except (OSError, ValueError) as error:
        raise Refused(f'{ident}: promotion receipt {promotion_rel} unreadable: {error}')
    if promotion.get('id') != ident or promotion.get('fix_commit') != row.get('fix_commit'):
        raise Refused(f'{ident}: {promotion_rel} does not describe this row and fix_commit')
    if promotion.get('client_fix'):
        raise Refused(f'{ident}: a client fix already records its receipt pair; there is no unrunnable '
                      'graphical control to backfill')
    if bool(receipt) == bool(control_tree):
        raise Refused(f'{ident}: give exactly one of --receipt <result.json> (record a run) or '
                      '--control-tree <dir> (run the graphical refs there)')
    graphical = [ref for ref in row['regression'] if regressions.is_graphical_ref(ref)]
    if not graphical:
        raise Refused(f'{ident}: the row registers no graphical ref, so it has no graphical control')
    recorded_control = promotion.get('control_tree_sha256')
    if not isinstance(recorded_control, str) or len(recorded_control) != 64:
        raise Refused(f'{ident}: {promotion_rel} records no control_tree_sha256, so no tree can be bound to '
                      'the promotion\'s reversed control (promoted before the fingerprint was recorded): '
                      're-promote the row from a candidate whose promotion records it')
    entries = dict(promotion.get('negative_control') or {})
    pending = [ref for ref in graphical if (entries.get(ref) or {}).get('state') != RED]
    if not pending:
        raise Refused(f'{ident}: every graphical ref already records a red control; nothing to backfill')
    proving = row.get('proving_assertions') if isinstance(row.get('proving_assertions'), dict) else {}
    shared = [ref for ref in pending if _cited_by_other_rows(root, ref, ident)]
    unnamed = [ref for ref in shared if not isinstance(proving.get(ref), str) or not proving.get(ref)]
    if unnamed:
        raise Refused(f'{ident}: {", ".join(unnamed)} is cited by another row too, so a failing scene alone '
                      'does not name this row\'s symptom: record '
                      'proving_assertions = { "<ref>" = "<assertion>" } on the row')
    record = {'at': datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
              'refs': pending, 'tree_head': promotion.get('tree_head')}
    if receipt:
        path = Path(receipt).resolve()
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError) as error:
            raise Refused(f'{ident}: receipt {receipt} unreadable: {error}')
        if data.get('status') != 'failed':
            raise Refused(f"{ident}: receipt {receipt} is {data.get('status')!r}, not a failed control run")
        recorded_tree = data.get('tree')
        if not isinstance(recorded_tree, dict) or recorded_tree.get('head') != promotion.get('tree_head'):
            raise Refused(f"{ident}: receipt {receipt} ran at "
                          f"{(recorded_tree or {}).get('head')!r}, not the promoted tree {promotion.get('tree_head')!r}")
        if recorded_tree.get('sha256') == promotion.get('tree_sha256'):
            raise Refused(f'{ident}: receipt {receipt} ran the candidate tree itself, not the reversed control '
                          '(the reversal changes the tree fingerprint)')
        if recorded_tree.get('sha256') != recorded_control:
            raise Refused(f"{ident}: receipt {receipt} ran tree {recorded_tree.get('sha256')!r}, not the "
                          f"promotion's reversed control {recorded_control!r}: only the candidate minus the fix "
                          'patch is that control, and only a run on it proves the reversal')
        regressions._attach_failed_scenario(data, path.parent)
        server_binary = _server_built_from(root, path.read_text(), recorded_tree)
        client_head = _client_pin_of_receipt(root, data, path)
        states = _client_ref_states(data, pending, proving)
        red = [ref for ref in pending if states.get(ref) == RED]
        if not red:
            raise Refused(f'{ident}: receipt {receipt} is not red on any pending graphical ref ('
                          + ', '.join(f'{ref}={states.get(ref) or "unreported"}' for ref in pending)
                          + '); a missing mapping, timeout or launch error cannot carry the control')
        for ref in red:
            assertion = _failed_assertion(data.get('details', {}), proving.get(ref))
            entries[ref] = {'state': 'red', 'detail': f'backfilled from {path}', 'receipt': str(path),
                            **({'assertion': assertion} if assertion else {})}
        record.update({'receipt': str(path), 'refs': red, 'server_binary_sha256': server_binary,
                       'control_tree': {'head': recorded_tree.get('head'), 'sha256': recorded_tree.get('sha256')},
                       'client_head': client_head})
    else:
        tree = Path(control_tree).resolve()
        if not (tree / '.git').exists():
            raise Refused(f'{ident}: --control-tree {tree} is not a git worktree of this repository')
        fingerprint = tree_fingerprint(tree)
        if fingerprint['head'] != promotion.get('tree_head'):
            raise Refused(f"{ident}: control tree {tree} is at {fingerprint['head'][:12]}, not the promoted "
                          f"{str(promotion.get('tree_head'))[:12]}")
        if fingerprint['sha256'] == promotion.get('tree_sha256'):
            raise Refused(f'{ident}: control tree {tree} is the candidate itself; the fix has to be reversed in it')
        if fingerprint['sha256'] != recorded_control:
            raise Refused(f"{ident}: control tree {tree} fingerprints to {fingerprint['sha256']}, not the "
                          f"promotion's reversed control {recorded_control}: only that tree carries this control")
        patch = _reversed_patch(root, row, promotion)
        if _git(tree, 'apply', '--check', '--whitespace=nowarn', '-', stdin=patch.encode(errors='surrogateescape'),
                check=False)[0]:
            raise Refused(f'{ident}: the fix does not apply to {tree}, so that tree is not the reversed control '
                          '(reverse the fix hunks in it, not a hand-written re-break)')
        ran = _classify_control(ident, runner(ctx, pending, tree, True), row, tree)
        red = [ref for ref in pending if ran.get(ref, {}).get('state') == RED]
        if not red:
            raise Refused(f'{ident}: the graphical refs are not red on the reversed tree '
                          + '; '.join(f'{ref}={ran.get(ref, {}).get("state")} '
                                      f'({ran.get(ref, {}).get("detail")})' for ref in pending))
        for ref in red:
            detail = str(ran[ref].get('detail', ''))
            recorded = _run_assertion(ran[ref]) or _detail_assertion(detail)
            assertion = proving.get(ref) if isinstance(proving.get(ref), str) and proving.get(ref) else None
            if assertion is not None and recorded != assertion:
                raise Refused(f'{ident}: the reversed tree failed {ref} on '
                              f'{recorded or "no recorded assertion"}, not the row\'s {assertion!r}: another '
                              'assertion of the shared scene is not this row\'s control')
            named = assertion or recorded
            entries[ref] = {'state': 'red', 'detail': detail, 'receipt': ran[ref].get('receipt'),
                            **({'assertion': named} if named else {})}
        record.update({'control_tree': {'head': fingerprint['head'], 'sha256': fingerprint['sha256']},
                       'refs': red, 'artifact_dir': str(ctx.artifact_dir)})
    updated = _graphical_backfill(ident, promotion, entries, record)
    (ctx.artifact_dir / 'graphical-control.json').write_text(json.dumps(updated, indent=2) + '\n')
    if dry_run:
        return updated
    promotion_path.write_text(json.dumps(updated, indent=2) + '\n')
    return updated


# -------------------------------------------------------------------------- CLI


def main(argv):
    parser = argparse.ArgumentParser(prog='python3 -m tools.harness ledger')
    sub = parser.add_subparsers(dest='action', required=True)
    probe_parser = sub.add_parser('probe', help='run rows\' registered checks on this tree; print one line per row')
    probe_parser.add_argument('ids', nargs='*')
    probe_parser.add_argument('--open', action='store_true', help='every open row')
    probe_parser.add_argument('--client', action='store_true', help='also run graphical and client-build refs')
    probe_parser.add_argument('--out', type=Path, default=None, help='write the full result as JSON (valid YAML) here')
    promote_parser = sub.add_parser('promote', help='the only way a row becomes fixed')
    promote_parser.add_argument('id')
    promote_parser.add_argument('--client-receipt', type=Path, action='append', default=None,
                                help='passed graphical result.json; repeat to combine exact-tree refs, or retained compile and runtime result for client-build')
    promote_parser.add_argument('--client-control-receipt', type=Path, action='append', default=None,
                                help='negative control for fix_commit client:<sha>: a real-client result.json of the pre-fix client with the row\'s ref red; repeat for separate profiles')
    promote_parser.add_argument('--fix-patch', type=Path, default=None,
                                help="git diff of an uncommitted fix, for a fix_commit of the form patch:<sha256> of its non-test hunks")
    promote_parser.add_argument('--dry-run', action='store_true', help='run every check, write nothing to the ledger')
    control_parser = sub.add_parser('graphical-control',
                                    help='backfill the graphical control of an already promoted row (never promotes)')
    control_parser.add_argument('id')
    control_parser.add_argument('--receipt', type=Path, default=None,
                                help='failed real-client result.json of the reversed-tree control to record')
    control_parser.add_argument('--control-tree', type=Path, default=None,
                                help='a worktree at the promoted head with the fix reversed: run only its graphical refs')
    control_parser.add_argument('--dry-run', action='store_true', help='validate, write nothing')
    show_parser = sub.add_parser('show', help='print one row (no id: every row as one document)')
    show_parser.add_argument('id', nargs='?', default=None)
    show_parser.add_argument('--field', default=None, help='print only this field of the row')
    show_parser.add_argument('--out', type=Path, default=None, help='write the text here instead of stdout')
    list_parser = sub.add_parser('list', help='one line per row: id area status severity')
    list_parser.add_argument('--area', choices=('gameplay', 'client', 'harness'), default=None)
    list_parser.add_argument('--status', choices=('open', 'fixed'), default=None)
    edit_parser = sub.add_parser('edit', help='set fields of one row file (`status`/`promotion` stay with promote)')
    edit_parser.add_argument('id')
    edit_parser.add_argument('--set', action='append', default=[], metavar='KEY=VALUE', help='TOML value text, e.g. --set \'title = "new title"\'')
    edit_parser.add_argument('--dry-run', action='store_true', help='print the result, write nothing')
    split_parser = sub.add_parser('split', help='convert the single-file ledger into docs/bugs/rows/<ID>.toml')
    split_parser.add_argument('--source', type=Path, default=None, help='the single-file ledger (default docs/bugs/ledger.toml)')
    args = parser.parse_args(argv)
    # Worktrees must share the invoking tree's build cache, not build their own target.
    os.environ.setdefault('CARGO_TARGET_DIR', str(REPO_ROOT / 'target'))
    if args.action in ('show', 'list', 'edit', 'split'):
        try:
            if args.action == 'show':
                if args.field and not args.id:
                    parser.error('--field needs a row id')
                text = show(REPO_ROOT, args.id, field=args.field) if args.id else document(REPO_ROOT)
                if args.out:
                    args.out.parent.mkdir(parents=True, exist_ok=True)
                    args.out.write_text(text, encoding='utf-8')
                else:
                    print(text, end='' if text.endswith('\n') else '\n')
            elif args.action == 'list':
                for row in load_rows(REPO_ROOT):
                    if args.area and row.get('area') != args.area:
                        continue
                    if args.status and row.get('status') != args.status:
                        continue
                    print(f"{row['id']}\t{row.get('area', '')}\t{row.get('status', '')}\t{row.get('severity', '')}")
            elif args.action == 'edit':
                if not args.set:
                    parser.error('edit needs at least one --set key=value')
                text = edit(REPO_ROOT, args.id, args.set, dry_run=args.dry_run)
                print(f"[ledger] {'unchanged (dry run): ' + args.id if args.dry_run else 'edited ' + args.id} "
                      f"{_relative(REPO_ROOT, row_path(REPO_ROOT, args.id))}")
                if args.dry_run:
                    print(text, end='' if text.endswith('\n') else '\n')
            else:
                count = split(REPO_ROOT, args.source)
                print(f'[ledger] split {count} rows into {ROW_DIR}')
        except (Refused, ValueError) as error:
            print(f'ledger {args.action}: {error}', file=sys.stderr)
            return 2
        return 0
    if args.action == 'probe':
        if bool(args.ids) == args.open:
            parser.error('give row ids or --open')
        bugs = load_rows(REPO_ROOT)
        ids = args.ids or [bug['id'] for bug in bugs if bug['status'] == 'open']
        tree_before = tree_fingerprint(REPO_ROOT)
        ctx = _artifact_ctx('probe')
        try:
            rows = probe(bugs, ids, client=args.client, ctx=ctx)
        except Refused as error:
            print(f'ledger probe: {error}', file=sys.stderr)
            return 2
        tree_after = tree_fingerprint(REPO_ROOT)
        stable = tree_before == tree_after
        if not stable:
            for row in rows.values():
                row['verdict'] = UNRUNNABLE
                row['reason'] = 'tree changed during probe'
        for ident, row in rows.items():
            print(format_row(ident, row))
        counts = defaultdict(int)
        for row in rows.values():
            counts[row['verdict']] += 1
        result = {'tree_head': tree_before['head'], 'tree_start': tree_before, 'tree_end': tree_after,
                  'tree_stable': stable, 'client_run': args.client, 'artifact_dir': str(ctx.artifact_dir),
                  'counts': dict(counts), 'rows': rows}
        (ctx.artifact_dir / 'probe.json').write_text(json.dumps(result, indent=2) + '\n')
        if args.out:
            args.out.parent.mkdir(parents=True, exist_ok=True)
            args.out.write_text(json.dumps(result, indent=2) + '\n')
        print(f"[ledger] {dict(counts)} receipt={ctx.artifact_dir / 'probe.json'}")
        if not stable:
            print('[ledger] probe tree changed during execution; results are not attributable to one tree',
                  file=sys.stderr)
            return 2
        return 0
    if args.action == 'graphical-control':
        ctx = _artifact_ctx('graphical-control')
        try:
            updated = graphical_control(args.id, receipt=args.receipt, control_tree=args.control_tree,
                                        dry_run=args.dry_run, ctx=ctx)
        except (Refused, ValueError) as error:
            print(f'[ledger] refused: {error}')
            print(f'[ledger] artifact={ctx.artifact_dir}')
            return 1
        red = [ref for ref, entry in updated['negative_control'].items() if entry.get('state') == 'red']
        print(f"[ledger] {'dry-run: ' if args.dry_run else ''}graphical control of {args.id} recorded for "
              f"{', '.join(red)} artifact={ctx.artifact_dir}")
        return 0
    ctx = _artifact_ctx('promote')
    try:
        receipt = promote(args.id, client_receipt=args.client_receipt,
                          client_control_receipt=args.client_control_receipt,
                          fix_patch=args.fix_patch, dry_run=args.dry_run, ctx=ctx)
    except (Refused, ValueError) as error:
        print(f'[ledger] refused: {error}')
        print(f'[ledger] artifact={ctx.artifact_dir}')
        return 1
    print(f"[ledger] {'dry-run ok (nothing written)' if args.dry_run else 'promoted ' + args.id} artifact={ctx.artifact_dir}")
    return 0
