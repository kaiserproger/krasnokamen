"""Bind graphical receipt pairs to an external plugin manifest's real Git pre-image."""
from __future__ import annotations

import datetime
import hashlib
import json
import re
from pathlib import Path

from . import ledger, plugin_evidence, regressions, runtime


def _blob(repo: Path, revision: str, path: str) -> str:
    code, text = ledger._git(repo, 'show', f'{revision}:{path}', check=False)
    if code:
        raise ledger.Refused(f'plugin manifest {revision}:{path} is missing')
    return hashlib.sha256(text.encode(errors='surrogateescape')).hexdigest()

def manifest_delta(repo: Path, fix: str, control: dict, candidate: dict) -> list[str]:
    """Require identical staged packs except the actual manifest changes in fix."""
    code, full = ledger._git(repo, 'rev-parse', '--verify', '--quiet', f'{fix}^{{commit}}', check=False)
    if code or not re.fullmatch(r'[0-9a-f]{7,40}', fix):
        raise ledger.Refused(f'unknown plugin fix commit {fix}')
    full = full.strip()
    if ledger._git(repo, 'merge-base', '--is-ancestor', full, 'HEAD', check=False)[0]:
        raise ledger.Refused(f'plugin fix {fix} is not in the selected plugins checkout')
    code, changed = ledger._git(repo, 'diff', '--name-only', '--no-renames', f'{full}^1', full, check=False)
    if code:
        raise ledger.Refused(f'cannot read plugin fix pre-image {fix}^1')
    production = [p for p in changed.splitlines() if not (p == 'README.md' or p.startswith('docs/'))]
    if not production or any(not p.endswith('/plugin.toml') for p in production):
        raise ledger.Refused('plugin manifest promotion requires a manifest-only production fix')
    if not isinstance(control, dict) or not isinstance(candidate, dict):
        raise ledger.Refused('receipt does not record the staged plugin pack file hashes')
    differences = sorted(k for k in set(control) | set(candidate) if control.get(k) != candidate.get(k))
    if differences != sorted(production):
        raise ledger.Refused(f'plugin pack delta {differences} differs from fix files {sorted(production)}')
    for path in production:
        if path not in control or path not in candidate:
            raise ledger.Refused(f'plugin manifest {path} is missing from a staged pack')
        if control[path] != _blob(repo, f'{full}^1', path):
            raise ledger.Refused(f'control {path} differs from the real Git pre-image')
        expected = _blob(repo, full, path)
        if candidate[path] != expected or _blob(repo, 'HEAD', path) != expected:
            raise ledger.Refused(f'candidate {path} differs from the fix or selected plugins checkout')
    return production


def promote(ident, *, row, fix, root, tree, dry_run, ctx, control_path, candidate_path, runner):
    dirty = set(ledger._dirty_test_paths(root)) | set(ledger._dirty_test_paths(root, cached=True))
    if dirty:
        raise ledger.Refused(f'{ident}: commit test and build inputs before promotion: {", ".join(sorted(dirty))}')
    if not control_path or not candidate_path:
        raise ledger.Refused(f'{ident}: plugin manifest fix needs red and green real-client receipts')
    refs = row['regression']
    graphical = [ref for ref in refs if regressions.is_graphical_ref(ref)]
    if not graphical:
        raise ledger.Refused(f'{ident}: plugin manifest fix needs a graphical ref')
    control, control_file, server, _ = ledger._receipt_identity(root, control_path, tree)
    candidate, candidate_file, candidate_server, _ = ledger._receipt_identity(root, candidate_path, tree)
    if control.get('status') != 'failed' or candidate.get('status') != 'passed':
        raise ledger.Refused(f'{ident}: expected a failed control and passed candidate')
    red = ledger._client_ref_states(control, graphical, row.get('proving_assertions', {}))
    green = ledger._client_ref_states(candidate, graphical)
    proving = ledger._check_proving_choice(
        ident, row, {ref: {'state': state} for ref, state in red.items() if state}, control_refs=graphical)
    if not proving or any(ref not in graphical for ref in proving):
        raise ledger.Refused(f'{ident}: every proving ref must be graphical')
    if any(ref.split(':', 2)[1] != control.get('profile') or
           ref.split(':', 2)[1] != candidate.get('profile') for ref in proving):
        raise ledger.Refused(f'{ident}: receipt profiles do not match proving refs')
    if any(red.get(ref) != ledger.RED or green.get(ref) != ledger.GREEN for ref in proving):
        raise ledger.Refused(f'{ident}: every proving graphical ref must flip red to green')
    if server != candidate_server:
        raise ledger.Refused(f'{ident}: server pins differ')
    control_client = ledger._client_pin_of_receipt(root, control, control_file)
    candidate_client = ledger._client_pin_of_receipt(root, candidate, candidate_file)
    if (control_client != candidate_client or control['client_binary']['sha256'] != candidate['client_binary']['sha256']):
        raise ledger.Refused(f'{ident}: client pins differ')
    def files(receipt, receipt_file):
        pack = (receipt.get('details') or {}).get('plugin_pack')
        if not isinstance(pack, dict) or not isinstance(pack.get('files'), dict) or not pack.get('path'):
            raise ledger.Refused(f'{ident}: receipt has no staged plugin pack identity')
        path = Path(pack['path']).resolve()
        if not path.is_relative_to(receipt_file.parent) or not path.is_dir():
            raise ledger.Refused(f'{ident}: staged plugin pack is not retained under its receipt')
        current = plugin_evidence.snapshot(path)
        if current != pack['files']:
            raise ledger.Refused(f'{ident}: staged plugin pack changed after receipt')
        return pack['files']
    repo = runtime.sibling_root('plugins', root)
    paths = manifest_delta(repo, fix, files(control, control_file), files(candidate, candidate_file))
    remaining = [ref for ref in refs if green.get(ref) != ledger.GREEN]
    checked = runner(ctx, remaining, root, True) if remaining else {}
    if any(checked.get(ref, {}).get('state') != ledger.GREEN for ref in remaining):
        raise ledger.Refused(f'{ident}: other candidate checks are not green')
    ledger._require_candidate_frozen(ident, root, tree)
    full = ledger._git(repo, 'rev-parse', f'{fix}^{{commit}}')[1].strip()
    receipt = {'id': ident, 'verdict': 'promoted', 'fix_commit': fix, 'fix_commit_full': full,
               'promoted_at': datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='seconds'),
               'tree_head': tree['head'], 'tree_dirty': tree['dirty'], 'tree_sha256': tree['sha256'],
               'control': 'plugin_manifest_receipt_pair', 'reversed_files': paths,
               'negative_control': {'path': str(control_file), 'states': red},
               'restored': {'path': str(candidate_file), 'states': green},
               'server_binary_sha256': server, 'client_head': control_client,
               'candidate_refs': checked, 'artifact_dir': str(ctx.artifact_dir)}
    (ctx.artifact_dir / 'promote.json').write_text(json.dumps(receipt, indent=2) + '\n')
    if not dry_run:
        ledger._record_promotion(root, ident, receipt)
    return receipt
