"""Registered client compile checks and evidence for a pinned red/green promotion."""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import tomllib

from . import client_runtime_receipt

PREFIX = 'client-build:'
CONTROL = 'client_build_reversal'
_REF = re.compile(r'client-build:([A-Za-z0-9_]+(?:-[A-Za-z0-9_]+)+):'
                  r'([A-Za-z0-9_-]+):(lib|bin=([A-Za-z0-9_-]+))')


def check_spec(ref):
    match = _REF.fullmatch(ref)
    if not match:
        raise ValueError(f'invalid client build check {ref!r}; expected client-build:<target>:<package>:lib|bin=<name>')
    return match[1], match[2], match[4]


def check_command(target, package, binary):
    return ['cargo', 'check', '--locked', '--target', target, '-p', package,
            *(['--bin', binary] if binary else ['--lib'])]


def has_ref(row):
    refs = row.get('regression')
    return isinstance(refs, list) and any(isinstance(ref, str) and ref.startswith(PREFIX) for ref in refs)


def row_error(row):
    if not has_ref(row):
        return None
    refs = row['regression']
    if (len(refs) != 1 or row.get('area') != 'client' or row.get('repro') != 'source'
            or not str(row.get('fix_commit', '')).startswith('client:') or 'proving_refs' in row):
        return 'a client-build check must be the only ref on a client source-build row with a client:<sha> fix'
    assertions = row.get('proving_assertions')
    if not isinstance(assertions, dict) or not re.fullmatch(
            r'error(?:\[E\d+\])?: .+ \([^\s:]+:[1-9]\d*\)', str(assertions.get(refs[0], ''))):
        return 'client-build proving_assertions must name the exact compiler error and (file:line)'
    return None


def _sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def _pin(kind, repo, head, sha):
    binary = Path(os.environ[f'KRASNOKAMEN_{kind.upper()}_BINARY']).resolve()
    manifest = binary.parent / 'manifest.json'
    pin = json.loads(manifest.read_text())
    expected = {'kind': kind, 'repo': repo, 'head': head, 'binary_sha256': sha}
    if (not re.fullmatch(r'[0-9a-f]{40}', head) or not re.fullmatch(r'[0-9a-f]{64}', sha)
            or any(pin.get(key) != value for key, value in expected.items())
            or pin['dirty'] is not False or Path(pin['binary']).resolve() != binary or _sha(binary) != sha):
        raise ValueError(f'{kind} pin does not match the clean revision and binary hash recorded by the runtime')
    return binary, manifest, pin


def _artifact(base, value):
    path = (base / value).resolve()
    if not path.is_file() or not path.stat().st_size:
        raise ValueError(f'missing runtime/build artifact {path}')
    return path


def _control(ledger, repo, base, receipt, *, head, fix, spec, assertion):
    patch = _artifact(base, receipt['patch'])
    log = _artifact(base, receipt['log'])
    status = _artifact(base, receipt['exit'])
    if status.read_text().strip() != 'cargo_exit=101':
        raise ValueError('compile control did not record Cargo exit 101')
    metadata = json.loads((patch.parent / 'wt.json').read_text())
    control = Path(metadata['worktree']).resolve()
    common = ('rev-parse', '--path-format=absolute', '--git-common-dir')
    if (metadata['repo'] != 'client' or metadata['base'] != head
            or ledger._git(control, *common)[1] != ledger._git(repo, *common)[1]
            or ledger._git(control, 'rev-parse', 'HEAD')[1].strip() != head
            or ledger._git(control, 'ls-files', '--others', '--exclude-standard')[1]):
        raise ValueError('compile control is not a selective reversal checkout of the pinned client')
    diff = ('diff', '--binary', '--no-ext-diff', '--no-renames', '--no-color')
    reverse = ledger._git(control, *diff, 'HEAD')[1].encode(errors='surrogateescape')
    patch_sha = hashlib.sha256(reverse).hexdigest()
    if reverse != patch.read_bytes() or patch_sha != receipt['patch_sha256']:
        raise ValueError('compile control checkout does not match the recorded reverse patch')
    expected, paths, _ = ledger.non_test_patch(repo, fix)
    # Git -R swaps the display prefixes as well as the sides.
    restored = ledger._git(control, *diff, '--src-prefix=b/', '--dst-prefix=a/', '-R', 'HEAD')[1]
    patch_id = ledger._verbatim_patch_id(repo, expected)
    if not patch_id or patch_id != ledger._verbatim_patch_id(repo, restored):
        raise ValueError('compile control differs by more than the fix production patch')
    _, package, _ = spec
    command = shlex.join(check_command(*spec))
    text = log.read_bytes()
    output = text.decode(errors='replace')
    matched = re.findall(rf'(?m)^ *(?:Compiling|Checking) {re.escape(package)} v\S+ \((.+)\)$', output)
    if not f" key='{command}'" in output or not any(_package_inside(control, path, package) for path in matched):
        raise ValueError('compile log does not identify the registered Cargo command and a package in the reversal checkout')
    changed = ledger._changed_old_lines(restored)
    for match in ledger._GATE_DIAGNOSTIC.finditer(output):
        path = (control / match['file']).resolve()
        if not path.is_relative_to(control):
            continue
        path = path.relative_to(control).as_posix()
        if not match[1].startswith('error') or int(match['line']) not in changed.get(path, ()):
            continue
        observed = f'{match[1]}: {match["message"]} ({path}:{match["line"]})'
        if observed == assertion:
            return {'state': ledger.RED, 'diagnostic': observed, 'command': command,
                    'log': str(log), 'log_sha256': hashlib.sha256(text).hexdigest(), 'exit': 101,
                    'patch': str(patch), 'patch_sha256': patch_sha, 'fix_patch_id': patch_id,
                    'reversed_files': paths, 'client_head': head}
    raise ValueError(f'compile log did not report proving diagnostic {assertion!r} on a reversed line')


def _package_inside(control, reported, package):
    path = Path(reported).resolve()
    if not path.is_relative_to(control):
        return False
    manifest = path / 'Cargo.toml'
    return (manifest.is_file() and manifest.resolve().is_relative_to(control)
            and tomllib.loads(manifest.read_text()).get('package', {}).get('name') == package)


def verify(root, tree, row, fix, receipt_path):
    """Bind a retained build/runtime receipt to Git, both clean pins, and its compiler log."""
    import yaml

    from . import ledger

    try:
        raw = receipt_path.read_bytes()
        receipt = yaml.safe_load(raw)
        if receipt['row'] != row['id']:
            raise ValueError('runtime receipt names a different row')
        base = receipt_path.parent
        candidate = receipt['candidate']
        ref, = row['regression']
        spec = check_spec(ref)
        target, package, checked_binary = spec
        head = candidate['client_head']
        if candidate['client_fix'] != row['fix_commit'] or not ledger.client_contains(root, head, fix):
            raise ValueError('runtime client revision does not contain the recorded fix')
        binary, client_manifest, pin = _pin('client', 'client', head, candidate['client_exe_sha256'])
        if pin.get('target') != target:
            raise ValueError('runtime client pin is for a different target than the registered build check')
        command = shlex.split(pin['command'])
        build = ['cargo', 'build', '--release', '--locked', '--target', target, '-p', package, '--bin',
                 checked_binary or binary.stem, '--message-format=json-render-diagnostics']
        if command[-len(build):] != build or (checked_binary and binary.stem != checked_binary):
            raise ValueError('client release pin did not build the registered target and package')
        log = _artifact(base, receipt['build']['client_log'])
        output = log.read_bytes()
        if (f'KRASNOKAMEN_CLIENT_BINARY={binary}'.encode() not in output.splitlines()
                or not re.search(rb'(?m)^ +Finished `release` profile .*target\(s\)', output)):
            raise ValueError('green build log does not show a completed release build of the pinned client')
        server_head = candidate['core_head']
        _, server_manifest, _ = _pin('server', 'core', server_head, candidate['server_sha256'])
        # For a source build fix the server is the runtime fixture, not the tree under test.
        if ledger._git(root, 'merge-base', '--is-ancestor', server_head, tree['head'], check=False)[0]:
            raise ValueError('runtime server pin is not from the promoted core history')
        control = _control(ledger, ledger.client_repo(root), base, receipt['negative_control'],
                           head=head, fix=fix, spec=spec, assertion=row['proving_assertions'][ref])
        runtime = client_runtime_receipt.verify(base, receipt, binary)
    except (OSError, ValueError, KeyError, TypeError, AttributeError, yaml.YAMLError) as error:
        raise ledger.Refused(f'{row["id"]}: invalid client build/runtime evidence: {error}') from error
    restored = {'state': ledger.GREEN, 'target': target, 'package': package, 'client_head': head,
                'binary_sha256': candidate['client_exe_sha256'], 'manifest': str(client_manifest),
                'log': str(log), 'log_sha256': hashlib.sha256(output).hexdigest()}
    runtime.update(path=str(receipt_path), sha256=hashlib.sha256(raw).hexdigest(),
                   server_head=server_head, server_manifest=str(server_manifest),
                   server_binary_sha256=candidate['server_sha256'])
    return control, restored, runtime
