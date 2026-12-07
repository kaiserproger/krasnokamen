"""Canonical candidate-to-control diffs and conservative source-line mapping."""
from __future__ import annotations

import re
import subprocess


DIFF_OPTIONS = ('--no-ext-diff', '--no-textconv', '--no-renames', '--no-color',
                '--src-prefix=a/', '--dst-prefix=b/')
_HUNK = re.compile(r'^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(?: .*)?$')
_HEADER = re.compile(r'^diff --git a/(?P<path>.+) b/(?P=path)$')
_INDEX = re.compile(r'^index [0-9a-f]+\.\.[0-9a-f]+(?: [0-7]{6})?$')
_MODE = re.compile(r'^(?:old mode|new mode|new file mode|deleted file mode) [0-7]{6}$')


class DiffError(ValueError):
    """A control diff cannot be used as evidence."""


def parse(text):
    """Validate a complete zero-context Git diff; map paths to hunks or None if unmappable."""
    lines = text.splitlines()
    if not lines:
        raise DiffError('empty control diff')
    files, i = {}, 0
    while i < len(lines):
        header = _HEADER.fullmatch(lines[i])
        if header is None:
            raise DiffError(f'unrecognized control diff header: {lines[i]!r}')
        path = header.group('path')
        if (path in files or path.startswith('/') or '\\' in path
                or any(part in ('', '.', '..') for part in path.split('/'))):
            raise DiffError(f'unsupported control diff path: {path!r}')
        i += 1
        modes, index_count = [], 0
        while i < len(lines) and (_INDEX.fullmatch(lines[i]) or _MODE.fullmatch(lines[i])):
            if _MODE.fullmatch(lines[i]):
                modes.append(lines[i])
            else:
                index_count += 1
            i += 1
        mode_kinds = tuple(mode.rsplit(' ', 1)[0] for mode in modes)
        if index_count > 1 or mode_kinds not in ((), ('new file mode',), ('deleted file mode',),
                                                   ('old mode', 'new mode')):
            raise DiffError(f'invalid control diff metadata for {path}')
        if i < len(lines) and lines[i].startswith('Binary files '):
            before = '/dev/null' if mode_kinds == ('new file mode',) else f'a/{path}'
            after = '/dev/null' if mode_kinds == ('deleted file mode',) else f'b/{path}'
            if lines[i] != f'Binary files {before} and {after} differ':
                raise DiffError(f'invalid binary control diff for {path}')
            files[path] = None
            i += 1
            continue
        if i >= len(lines) or not lines[i].startswith('--- '):
            if len(modes) == 2 and modes[0].startswith('old mode ') and modes[1].startswith('new mode '):
                files[path] = None
                continue
            raise DiffError(f'missing control diff file header for {path}')
        before = lines[i][4:].rstrip('\t')
        i += 1
        if i >= len(lines) or not lines[i].startswith('+++ '):
            raise DiffError(f'missing control diff destination for {path}')
        after = lines[i][4:].rstrip('\t')
        i += 1
        if before not in (f'a/{path}', '/dev/null') or after not in (f'b/{path}', '/dev/null'):
            raise DiffError(f'unsupported control diff paths for {path}')
        if before == after == '/dev/null':
            raise DiffError(f'invalid control diff paths for {path}')
        if ((before == '/dev/null') != (mode_kinds == ('new file mode',))
                or (after == '/dev/null') != (mode_kinds == ('deleted file mode',))):
            raise DiffError(f'inconsistent control diff file mode for {path}')
        hunks, old_end, new_end = [], 1, 1
        while i < len(lines) and lines[i].startswith('@@'):
            header = _HUNK.fullmatch(lines[i])
            if header is None:
                raise DiffError(f'invalid control diff hunk for {path}: {lines[i]!r}')
            old_start = int(header.group(1))
            old_count = int(header.group(2)) if header.group(2) is not None else 1
            new_start = int(header.group(3))
            new_count = int(header.group(4)) if header.group(4) is not None else 1
            old_pos = old_start + (old_count == 0)
            new_pos = new_start + (new_count == 0)
            if ((not old_count and not new_count) or old_pos < old_end or new_pos < new_end
                    or old_pos - old_end != new_pos - new_end):
                raise DiffError(f'inconsistent or overlapping control diff hunk for {path}')
            i += 1
            removed = added = 0
            previous_change = False
            while i < len(lines):
                line = lines[i]
                if line == r'\ No newline at end of file' and previous_change:
                    previous_change = False
                    i += 1
                    continue
                if removed == old_count and added == new_count:
                    break
                if line.startswith('-'):
                    removed += 1
                elif line.startswith('+'):
                    added += 1
                else:
                    raise DiffError(f'unsupported context or truncated hunk for {path}')
                if removed > old_count or added > new_count:
                    raise DiffError(f'wrong control diff hunk counts for {path}')
                previous_change = True
                i += 1
            if removed != old_count or added != new_count:
                raise DiffError(f'truncated control diff hunk for {path}')
            hunks.append((new_pos, old_count, new_count))
            old_end, new_end = old_pos + old_count, new_pos + new_count
        if not hunks:
            raise DiffError(f'control diff has no hunks for {path}')
        files[path] = None if '/dev/null' in (before, after) else hunks
    return files


def candidate_line(files, path, line):
    """Map an unchanged line in the control back to candidate coordinates, or return None."""
    if not isinstance(path, str) or not isinstance(line, int) or line < 1:
        return None
    hunks = files.get(path, ())
    if hunks is None:
        return None
    offset = 0
    for new_pos, old_count, new_count in hunks:
        if line < new_pos:
            break
        if line < new_pos + new_count:
            return None
        offset += old_count - new_count
    return line + offset


def capture(tree, touched):
    """Capture a nonempty, fully validated diff after an operation on a staged candidate."""
    if not touched:
        raise DiffError('control operation names no touched paths')
    untracked = subprocess.run(['git', '-C', str(tree), 'ls-files', '--others', '-z',
                                '--', *touched], capture_output=True, check=False)
    if untracked.returncode:
        raise DiffError(f'cannot inspect untracked control paths in {tree}: {untracked.stderr.decode(errors="replace").strip()}')
    if untracked.stdout:
        raise DiffError(f'control operation created untracked paths in {tree}')
    command = ['git', '-C', str(tree), 'diff', '--exit-code', *DIFF_OPTIONS,
               '--unified=0', '--inter-hunk-context=0', '--']
    result = subprocess.run(command, capture_output=True, check=False)
    if result.returncode != 1 or not result.stdout:
        detail = result.stderr.decode(errors='replace').strip()
        raise DiffError(f'control diff in {tree} is empty or failed (exit {result.returncode}): {detail}')
    text = result.stdout.decode(errors='surrogateescape')
    files = parse(text)
    missing = sorted(set(touched) - files.keys())
    if missing:
        raise DiffError(f'control diff in {tree} omits touched paths: {", ".join(missing)}')
    return text, files
