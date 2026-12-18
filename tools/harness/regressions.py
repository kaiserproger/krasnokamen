"""Executable bug-ledger checks using the canonical harness and nextest."""
from __future__ import annotations

from collections import defaultdict
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import shlex
import subprocess
import sys
import xml.etree.ElementTree as ET

from . import client_build
from .ledger_base_fixed import BASE_FIXED
from tools.dev.wtlib import PINS
from .runtime import REPO_ROOT, main_checkout

REQUIRED = {'id', 'title', 'area', 'repro', 'severity', 'status', 'source', 'regression'}
OPTIONAL = {'repro_check', 'failing_first', 'fix_commit', 'promotion', 'ingress_proof', 'proving_assertions',
            # The refs whose red must prove the fix when the row also carries a check that cannot flip
            # (a metadata fence, an elided client test); every ref is proving when the list is absent
            # (LEDGER-CONTROL-COVERS-ONE-REF).
            'proving_refs',
            # A fix whose every hunk is in test files: the corrected oracle IS the guard. The promotion
            # runs two controls (docs/bugs/README.md): the pre-fix test hunks restored must go red on
            # current code, and a committed defect-injection patch must turn the corrected test red.
            'test_only_fix', 'control_b_patch', 'control_b_sha256', 'control_a_files', 'control_a_assertions',
            # A loader:<sha> row names the production files whose hunks its control reverses.
            'control_files',
            # A client-test:<sha> row registers no graphical ref; this field says why no scene can flip.
            'client_test_reason', 'fix_repo'}
PROMOTION_DIR = 'docs/bugs/promotions'


def _non_test_digest(path):
    """sha256 of a committed patch's non-test hunks, the identity `ledger promote` records; None when unparseable."""
    from . import ledger as ledger_tool
    try:
        hunks, _, _ = ledger_tool._split_non_test(
            path.read_text(errors='surrogateescape'),
            lambda rel: (REPO_ROOT / rel).read_text(errors='surrogateescape'))
    except Exception:
        return None
    return hashlib.sha256(hunks.encode(errors='surrogateescape')).hexdigest()


def _patch_file(ident, digest=None):
    """The committed patch a re-audit passes: fix-patches/ and promotions/ may both hold one.

    A row's `fix_commit` names a digest; the file whose non-test hunks hash to it is the row's patch,
    even when the other location keeps an older patch of the same row. With no match (or no digest) the
    first present file is returned, so the caller reports the mismatch."""
    present = [path for rel in (f'docs/bugs/fix-patches/{ident}.patch', f'docs/bugs/promotions/{ident}.patch')
               if (path := REPO_ROOT / rel).is_file()]
    if digest is not None:
        for path in present:
            if _non_test_digest(path) == digest:
                return path
    return present[0] if present else None


def _patch_reverses(path):
    """(reverses on HEAD, first error line) for a patch-mode row's committed patch."""
    import subprocess
    check = subprocess.run(['git', '-C', str(REPO_ROOT), 'apply', '-R', '--check', '--whitespace=nowarn',
                            str(path)], capture_output=True, text=True)
    return check.returncode == 0, (check.stderr.strip().splitlines()[0] if check.stderr.strip() else 'apply --check failed')


def _stale_rows(bugs):
    """[(id, reason)] of patch-mode rows whose committed patch is missing or does not reverse."""
    stale = []
    for bug in bugs:
        fix = bug.get('fix_commit')
        if not isinstance(fix, str) or not fix.startswith('patch:') or bug['id'] in BASE_FIXED:
            continue
        patch = _patch_file(bug['id'], fix[len('patch:'):])
        if patch is None:
            stale.append((bug['id'], 'no committed patch'))
        elif not _patch_reverses(patch)[0]:
            stale.append((bug['id'], 'does not reverse'))
    return sorted(stale)


def _promotion_errors(ident, bug):
    """Why this row's `fixed` status or `promotion` field is not acceptable, if it is not."""
    promotion, fix_commit = bug.get('promotion'), bug.get('fix_commit')
    if 'fix_commit' in bug and (not isinstance(fix_commit, str) or not re.fullmatch(r'(?:client(?:-test)?:|loader:)?[0-9a-f]{7,40}|patch:[0-9a-f]{64}', fix_commit)):
        return [f'{ident}: fix_commit must be a lowercase hex commit id, client:<commit>, client-test:<commit>, '
                'loader:<commit> or patch:<sha256>']
    # A patch-mode row whose committed patch is missing or no longer reverses is a REPORT, never an
    # L2 error: ordinary edits of historical fixes must not turn the gate red (Main B1). Strictness
    # lives at promote/--dry-run, which require and reverse the patch. run() prints the backlog.
    # A patch whose bytes are not the ones fix_commit names is a different inconsistency: fatal.
    if isinstance(fix_commit, str) and fix_commit.startswith('patch:') and ident not in BASE_FIXED:
        # The digest is the one `ledger promote` records: the *non-test* hunks of the committed file
        # (a curated --fix-patch may carry a test hunk too). Hashing the raw file would reject rows
        # promote accepts (Main X1).
        from . import ledger as ledger_tool
        patch = _patch_file(ident, fix_commit[len('patch:'):])
        if patch is not None:
            try:
                hunks, _, _ = ledger_tool._split_non_test(
                    patch.read_text(errors='surrogateescape'),
                    lambda path: (REPO_ROOT / path).read_text(errors='surrogateescape'))
            except Exception:
                return []  # an unparseable patch is reported by the staleness list, not re-judged here
            import hashlib
            if hashlib.sha256(hunks.encode(errors='surrogateescape')).hexdigest() != fix_commit[len('patch:'):]:
                return [f'{ident}: committed patch non-test hunks differ from fix_commit ({patch.name})']
    if promotion is None:
        if bug.get('status') == 'fixed' and ident not in BASE_FIXED:
            return [f'{ident}: fixed without a promotion receipt; only `python3 -m tools.harness ledger promote` may set fixed']
        return []
    if promotion != f'{PROMOTION_DIR}/{ident}.json':
        return [f'{ident}: promotion must be {PROMOTION_DIR}/{ident}.json']
    if bug.get('status') != 'fixed':
        return [f'{ident}: promotion receipt on a row that is not fixed']
    try:
        receipt = json.loads((REPO_ROOT / promotion).read_text())
    except (OSError, ValueError):
        return [f'{ident}: promotion receipt {promotion} is missing or not JSON']
    if not isinstance(receipt, dict) or receipt.get('id') != ident or receipt.get('verdict') != 'promoted' or not fix_commit or receipt.get('fix_commit') != fix_commit:
        return [f'{ident}: promotion receipt does not match the row id and fix_commit']
    # A receipt without `control` is the ordinary reversed-fix-hunk promotion; only a test-only row
    # may carry `test_hunks`, and its control must be the defect patch the row recorded.
    control = receipt.get('control', 'reversed_fix_hunks')
    if client_build.has_ref(bug):
        ref = bug['regression'][0]
        negative, restored, runtime = (receipt.get(key) for key in ('negative_control', 'restored', 'client_receipt'))
        red = negative.get(ref) if isinstance(negative, dict) else None
        green = restored.get(ref) if isinstance(restored, dict) else None
        assertions = bug.get('proving_assertions')
        if (control != client_build.CONTROL
                or not all(isinstance(item, dict) for item in (red, green, runtime, assertions))
                or red.get('state') != 'red' or red.get('diagnostic') != assertions.get(ref)
                or green.get('state') != 'green' or not runtime.get('path') or not runtime.get('gates')
                or not runtime.get('artifacts') or not runtime.get('duration_seconds')
                or 'connection' not in runtime):
            return [f'{ident}: client-build promotion must record the proving diagnostic, green pin and runtime proof']
    elif control == client_build.CONTROL:
        return [f'{ident}: client_build_reversal requires a client-build ref']
    plugin_fix = bug.get('fix_repo') == 'plugins'
    if bug.get('fix_repo') not in (None, 'plugins'):
        return [f'{ident}: unknown fix_repo {bug.get("fix_repo")!r}']
    if plugin_fix != (control == 'plugin_manifest_receipt_pair'):
        return [f'{ident}: plugin manifest fixes require a plugin_manifest_receipt_pair promotion']
    if plugin_fix and not receipt.get('reversed_files'):
        return [f'{ident}: plugin manifest promotion records no manifest files']
    client_test = isinstance(fix_commit, str) and fix_commit.startswith('client-test:')
    if client_test:
        if control != 'client_test_reversal':
            return [f'{ident}: a client-test:<sha> receipt must record control = client_test_reversal, not {control!r}']
        if not receipt.get('reversed_files'):
            return [f'{ident}: a client_test_reversal receipt records no reversed production file']
    elif control == 'client_test_reversal':
        return [f'{ident}: control = client_test_reversal on a row whose fix_commit is not client-test:<sha>']
    loader = isinstance(fix_commit, str) and fix_commit.startswith('loader:')
    if loader:
        if control != 'loader_reversal':
            return [f'{ident}: a loader:<sha> receipt must record control = loader_reversal, not {control!r}']
        if not receipt.get('reversed_files'):
            return [f'{ident}: a loader_reversal receipt records no reversed production file']
    elif control == 'loader_reversal':
        return [f'{ident}: control = loader_reversal on a row whose fix_commit is not loader:<sha>']
    if bug.get('test_only_fix') is True:
        if control != 'test_hunks':
            return [f'{ident}: a test_only_fix receipt must record control = test_hunks, not {control!r}']
        recorded = (receipt.get('control_b') or {}).get('sha256')
        if not recorded or recorded != bug.get('control_b_sha256'):
            return [f'{ident}: promotion receipt control_b.sha256 does not match the row control_b_sha256']
    elif control == 'test_hunks':
        return [f'{ident}: control = test_hunks on a row without test_only_fix']
    # 9e: a narrowed row's receipt must show the narrowing it claims: the files control A reversed
    # are the files the row named, not the whole commit.
    narrowed = bug.get('control_a_files')
    if narrowed is not None:
        reversed_files = receipt.get('reversed_files')
        if not isinstance(reversed_files, list) or sorted(reversed_files) != sorted(narrowed):
            return [f'{ident}: control_a_files {sorted(narrowed)} but the receipt reversed {reversed_files}']
    return []

def _repro_check_error(row):
    if 'repro_check' not in row:
        if row.get('test_only_fix') is True:
            return ('test_only_fix needs repro_check stating what the old oracle asserted '
                    'and the independent evidence (data/spec/arithmetic) that the new one is right')
        return None
    evidence = row['repro_check']
    checks = evidence if isinstance(evidence, list) else [evidence]
    if not checks or any(not isinstance(ref, str) or not ref.strip() for ref in checks):
        return 'invalid repro_check'
    return None


def _control_a_assertions_error(row, *, required=False):
    """Validate optional A locations; promotion additionally requires every proving ref."""
    locations = row.get('control_a_assertions')
    if locations is None and not required and 'control_a_assertions' not in row:
        return None
    if row.get('test_only_fix') is not True:
        return 'control_a_assertions is only for a row with test_only_fix = true'
    if not isinstance(locations, dict) or not locations:
        return 'control_a_assertions must map registered refs to reversed-tree path:line'
    refs = row.get('regression')
    if not isinstance(refs, list):
        return 'control_a_assertions needs registered regression refs'
    for ref, location in locations.items():
        match = re.fullmatch(r'([^:\\\x00-\x1f]+):([1-9][0-9]*)', location) if isinstance(location, str) else None
        if (ref not in refs or match is None or match.group(1).startswith('/')
                or any(part in ('', '.', '..') for part in match.group(1).split('/'))):
            return 'control_a_assertions must map registered refs to repo-relative path:positive-line'
    if required:
        proving = row.get('proving_refs', refs)
        if not isinstance(proving, list) or not proving or any(not isinstance(ref, str) or ref not in locations for ref in proving):
            return 'control_a_assertions must name every proving ref before promotion'
    return None



def _nextest_listing(text):
    decoder = json.JSONDecoder()
    for match in re.finditer(r'\{', text):
        try:
            value, _ = decoder.raw_decode(text[match.start():])
        except json.JSONDecodeError:
            continue
        if isinstance(value, dict) and 'rust-suites' in value:
            return value
    raise ValueError('nextest did not produce a test listing')


def _cargo_junit_failures(path, cargo):
    """Match exact ledger refs to executed nextest cases, never listing entries."""
    try:
        root = ET.parse(path).getroot()
        if root.tag != 'testsuites':
            raise ValueError('expected nextest testsuites')
    except (OSError, ET.ParseError, ValueError) as error:
        ids = set().union(*(ids for tests in cargo.values() for ids in tests.values()))
        return [f"{', '.join(sorted(ids))}: invalid or missing JUnit report {path}: {error}"]
    outcomes = defaultdict(set)
    for suite in root.findall('testsuite'):
        crate = suite.get('name', '').split('::', 1)[0]
        for case in suite.findall('testcase'):
            if case.find('skipped') is not None:
                state = 'skipped'
            elif case.find('failure') is not None or case.find('error') is not None:
                state = 'failed'
            else:
                state = 'passed'
            outcomes[crate, case.get('name')].add(state)
    failures = []
    for crate, tests in sorted(cargo.items()):
        for name, ids in sorted(tests.items()):
            states = outcomes.get((crate, name), set())
            if states != {'passed'}:
                reason = ', '.join(sorted(states)) if states else 'not executed (unknown or ignored test)'
                failures.extend(f'{ident}: {crate}:{name}: {reason}' for ident in sorted(ids))
    return failures


def _loader_live_command(scenario):
    """argv template for one loader-live scenario ref. `{server_bin}` and `{plugins_dir}`
    are substituted by ledger._run_harness once the tree's release server is built; the
    scenario must be a registered graphical loader-live entry (fail-closed otherwise)."""
    from . import scenarios

    entry = scenarios.SCENARIOS.get(scenario)
    if entry is None or entry.profile != 'loader-live' or entry.evidence != 'graphical':
        raise ValueError(f'unknown runnable scenario loader-live:{scenario}')
    return [sys.executable, '-m', 'tools.harness', 'run', 'scenario', scenario,
            '--platform', LOADER_LIVE_PLATFORM, '--server-bin', '{server_bin}',
            '--plugins-dir', '{plugins_dir}', '--timeout-seconds', '420']


def _client_command(profile, scenario):
    from . import scenarios

    entry = scenarios.SCENARIOS.get(scenario)
    if entry is None or entry.profile != profile or entry.evidence not in ('graphical', 'tcp', 'native'):
        raise ValueError(f'unknown runnable scenario {profile}:{scenario}')
    if profile == 'loader-live':
        return _loader_live_command(scenario)
    if profile == 'dh-gate':
        raise ValueError(f'unknown runnable scenario {profile}:{scenario}')
    argv = [sys.executable, '-m', 'tools.harness', 'run', 'scenario', scenario]
    if profile == 'battle-crash-recovery':
        # Its own Horizon clients and inputs (KRASNOKAMEN_BATTLE_*); no Java/native client selection.
        return argv
    # A scene whose fixture is the native client's own tool surface declares it; the rest keep the
    # id convention (`native-*` is the native client, everything else Java).
    client = entry.client or ('native' if scenario.startswith('native-') else 'java')
    argv.extend(['--client', client])
    if client == 'java' and profile == 'scene-shot':
        argv.append('--windowed')
    elif client == 'native':
        argv.append('--windowed')
    if profile == 'java-battle-functional':
        argv.extend(['--platform', 'neoforge', '--timeout-seconds', '1800'])
    return argv

# Only profiles explicitly supported by the CLI's windowed native client path.
_WINDOWED_PROFILES = frozenset({
    'survival', 'inventory', 'entities', 'core-client', 'native-lifecycle',
    'logical-native', 'native-scale', 'native-matrix', 'title-connect', 'singleplayer-regressions',
    'dialogs', 'admin-commands', 'chisel', 'anti-xray', 'join-lag-gate', 'block-log',
    'composter-chance', 'chat-visibility', 'datapack-reload', 'village-qa', 'village-autonomy-qa',
    'civilization-seed-qa', 'village-owner-order-qa', 'scene-shot',
    'settlement-map-qa', 'claim-only-qa', 'buildings-qa', 'army-qa', 'autocraft-qa', 'screen-share',
    'screens-voice-qa',
    'spider-contact-qa',
})
_AUTONOMY_VERDICTS = frozenset({
    'walk_to_village', 'ownerless_settlement', 'founding_chest_empty',
    'generated_buildings_certified', 'natural_zones', 'workers_produce_unfunded',
    'mutations_refused_unowned', 'builder_completes_storage_l1',
    'builder_completes_further_building', 'builder_completes_autonomous_upgrade',
    'claim_via_dialog_button', 'second_claim_refused', 'owner_orders_building',
    'restart_resume',
})
_BOOLEAN_PROFILE_VERDICTS = {
    # backends/join_lag.py VERDICTS: one criterion per ledger row the gate covers.
    'join-lag-gate': frozenset({
        'join_behind_slow_pump', 'live_pump_does_not_halt',
    }),
    'civilization-seed-qa': frozenset({
        'new_house', 'births', 'second_building', 'iron_smelted', 'iron_output_captured', 'all',
        'embedded_storage_reply_read',
        'planner_read_blocked_by_status_dialog',
        'local_building_scan_waits_for_chunks',
        'remote_scan_requires_arrival',
        'storage_worksite_replay',
        'observer_move_bounded_landing',
        'remote_house_door_load_fenced',
        'iron_recipe_outlives_collected_output',
        'birth_capture_beside_baby',
        'builder_shun_rotates_on_simulated_ticks',
        'church_roof_uses_walkable_perimeter',
        # Adoption certifies the generated Houses before any construction; not a
        # milestone of the four, but the only direct measurement of that fact.
        'adopted_houses_certified',
        # One per open civilization row (backends/civ_row_signals.ROWS): each is a named
        # assertion over the same run's client observations, and its False is the row's
        # own documented stall. `test_civ_row_signals` holds both sides together.
        'lumberjack_delivers_logs_within_a_day',
        'first_farm_gets_seeds_from_cleared_ground',
        'wool_reaches_a_wool_bill_without_a_shepherd',
        'funded_project_advances_within_a_day',
        'no_worker_stranded_past_the_simulated_boundary',
        'mixed_wood_load_reaches_storage',
        'natural_forest_site_is_felled_and_housing_grows',
        'street_completion_releases_the_builder',
    }),
    # backends/settlement_map_qa.py VERDICTS plus the quickwins-c1-race verdict
    # (settlement_quickwins_qa.C1_RACE_VERDICT); a test keeps them in step.
    'settlement-map-qa': frozenset({
        'bell_opens_hub', 'dashboard', 'map', 'building_order', 'shortage_icons',
        'storage_transfer', 'project_progress', 'residents', 'resources', 'production_order',
        'localized_text', 'all', 'starter_chest_race', 'selected_card', 'verge_connected',
        'blueprints', 'program_unknown',
    }),
}
# Run arguments of a profile ref: (client, args after `--`) per verdict that needs another client
# than native, and extra harness options per profile. The native client has no language option
# (it sends ClientInformation `en_us` fixed), so the Russian text check runs on vanilla Java.
_PROFILE_VERDICT_RUN = {
    ('spider-contact-qa', 'all'): ('java', []),
    ('screens-voice-qa', 'native_loads_computer_monitor'): (
        'native', ['--', '--scenario', 'native_loads_computer_monitor']),
    ('civilization-seed-qa', 'embedded_storage_reply_read'): (
        'native', ['--', '--scenario', 'embedded_storage_reply_read']),
    ('civilization-seed-qa', 'planner_read_blocked_by_status_dialog'): (
        'native', ['--', '--scenario', 'planner_read_blocked_by_status_dialog']),
    ('civilization-seed-qa', 'local_building_scan_waits_for_chunks'): (
        'native', ['--', '--scenario', 'local_building_scan_waits_for_chunks']),
    ('civilization-seed-qa', 'remote_scan_requires_arrival'): (
        'native', ['--', '--scenario', 'remote_scan_requires_arrival']),
    ('civilization-seed-qa', 'storage_worksite_replay'): (
        'native', ['--', '--scenario', 'storage_worksite_replay']),
    ('civilization-seed-qa', 'observer_move_bounded_landing'): (
        'native', ['--', '--scenario', 'observer_move_bounded_landing']),
    ('civilization-seed-qa', 'remote_house_door_load_fenced'): (
        'native', ['--', '--scenario', 'remote_house_door_load_fenced']),
    ('civilization-seed-qa', 'iron_recipe_outlives_collected_output'): (
        'native', ['--', '--scenario', 'iron_recipe_outlives_collected_output']),
    ('civilization-seed-qa', 'birth_capture_beside_baby'): (
        'native', ['--', '--scenario', 'birth_capture_beside_baby']),
    ('civilization-seed-qa', 'builder_shun_rotates_on_simulated_ticks'): (
        'native', ['--', '--scenario', 'builder_shun_rotates_on_simulated_ticks']),
    ('civilization-seed-qa', 'church_roof_uses_walkable_perimeter'): (
        'native', ['--', '--scenario', 'church_roof_uses_walkable_perimeter']),
    ('settlement-map-qa', 'localized_text'): ('java', ['--', '--language', 'ru_ru']),
    # The starter chest founded under block churn in its chunk (row JAVA-CLIENT-MISSES-FOUNDING-STARTER-CHEST-BLOCK
    # was seen on vanilla Java 26.3); the scenario's default race: 4 observer clocks, founded 100 ticks after the pad.
    ('settlement-map-qa', 'starter_chest_race'): ('java', ['--', '--scenario', 'quickwins-c1-race']),
    # The site/storage markers each open their own card (row SETTLEMENT-MAP-SITE-CLICK-LOSES-PROJECT);
    # one live construction site beside the certified storage, native windowed.
    ('settlement-map-qa', 'selected_card'): ('native', ['--', '--scenario', 'selected-card']),
    # The anchor bell opens its settlement's hub (row ISSUE-1-24): the civil walk's own first stage
    # with a lean fixture, so a later dialog page cannot hide this verdict.
    ('settlement-map-qa', 'bell_opens_hub'): ('native', ['--', '--scenario', 'bell-hub']),
    # A road-spanning obstruction must not hide a legally fronting lot (row CIVILIZATION-STREET-VERGE).
    ('settlement-map-qa', 'verge_connected'): ('native', ['--', '--scenario', 'verge']),
    # The Construction page's blueprint list must show localized names only (row
    # SETTLEMENT-BLUEPRINT-LIST-SHOWS-RAW-SPANISH-IDS); the quickwins setup founds the settlement.
    ('settlement-map-qa', 'blueprints'): ('native', ['--', '--scenario', 'blueprints']),
    # The planner's autonomous one-cell furnace project must carry its display name on the
    # Construction status page (row SETTLEMENT-PROJECT-BLUEPRINT-WITHOUT-NAME): the project has no
    # asset or layout entry, so its label comes only from ui_text::blueprint.
    ('settlement-map-qa', 'program_unknown'): ('native', ['--', '--scenario', 'program-unknown']),
    # The chisel resource-pack admission is a vanilla-Java client behaviour; the native client
    # never asks for the optional pack.
    ('chisel', 'vanilla_optional_admission'): ('java', []),
}
_PROFILE_RUN_OPTIONS = {
    'civilization-seed-qa': ['--timeout-seconds', '7200'],
    ('civilization-seed-qa', 'builder_shun_rotates_on_simulated_ticks'): ['--timeout-seconds', '900'],
    ('civilization-seed-qa', 'church_roof_uses_walkable_perimeter'): ['--timeout-seconds', '900'],
    'settlement-map-qa': ['--timeout-seconds', '3600'],
}
_PROFILE_VERDICTS = {
    'chisel': ('chisel_admission', frozenset({'vanilla_optional_admission'})),
    'village-qa': ('settlement_acceptance', frozenset({
        'door_walk', 'sleep_return', 'night_door', 'farmer_harvest', 'miner_deposit', 'lumberjack',
    })),
    'village-autonomy-qa': ('autonomy_acceptance', _AUTONOMY_VERDICTS),
    # D8 control: run the unchanged profile on its own reverted tree/pin with
    # MAX_PROJECTS=1. `two_projects_advance` must fail; never skip a player
    # command via environment. _release_server enforces the control tree's pin.
    'village-owner-order-qa': ('owner_order_acceptance', frozenset({
        'two_orders_pending', 'funded_later_starts', 'unfunded_head_fences_autonomy',
        'two_projects_advance', 'all_sites_on_map', 'parallel_restart',
        'queue_limit_named', 'cancel_by_index',
    })),
    # backends/screens_voice_qa.py verdicts: consent, audio, respawn and SVC proximity/group voice.
    'screens-voice-qa': ('screens_voice', frozenset({
        'native_loads_computer_monitor', 'owner_consent_names_app_audio', 'owner_deny_sends_no_audio',
        'owner_allow_streams_picture_and_audio', 'fabric_loader_plays_screen_audio',
        'viewer_keeps_screen_after_same_dimension_respawn', 'native_voice_resets_on_non_voice_server',
        'svc_proximity_fabric_to_fabric', 'svc_proximity_fabric_and_native', 'svc_group_fabric_to_fabric',
        'native_outsider_hears_no_group_audio', 'all',
    })),
    'claim-only-qa': ('claim_acceptance', frozenset({
        'ownerless_settlement', 'claim_via_dialog_button', 'second_claim_refused',
        'owner_orders_building', 'restart_resume',
    })),
    'army-qa': ('settlement_acceptance', frozenset({
        'follow_30_blocks', 'guard_holds_post', 'patrol_moves_inside',
        'return_to_barracks', 'soldiers_kill_zombies', 'villagers_survive',
        'guard_returns_after_combat', 'slot_refills_no_dupe',
    })),
    # Building verdicts use "<blueprint>.<behaviour>" below.
    'buildings-qa': ('buildings_acceptance', frozenset()),
}
# One blueprint's real-builder run: L1..LN built, block-matched and exercised (buildings-qa `--timeout-seconds`).
BLUEPRINT_RUN_SECONDS = 1800
_PROFILE_OVERRIDES = {
    'native-matrix': ('KRASNOKAMEN_MATRIX_PATH', 'KRASNOKAMEN_MATRIX_LEDGER', 'KRASNOKAMEN_MATRIX_RUN_ROOT'),
    'buildings-qa': ('BUILDINGS_QA_SELECT', 'BUILDINGS_QA_KEEP_WORLD',
                     'BUILDINGS_QA_STOP_AFTER_ORDER'),
    'army-qa': ('KRASNOKAMEN_ARMY_QA_PHASE', 'KRASNOKAMEN_ARMY_QA_PLUGINS'),
    'village-autonomy-qa': ('VILLAGE_AUTONOMY_RESUME_WORLD', 'VILLAGE_AUTONOMY_RESUME_PHASE'),
    'civilization-seed-qa': ('VILLAGE_AUTONOMY_RESUME_WORLD', 'VILLAGE_AUTONOMY_RESUME_PHASE',
                             'VILLAGE_AUTONOMY_SEED', 'VILLAGE_AUTONOMY_CENTER'),
    'village-owner-order-qa': ('VILLAGE_AUTONOMY_RESUME_WORLD', 'VILLAGE_AUTONOMY_RESUME_PHASE',
                             'VILLAGE_AUTONOMY_SEED', 'VILLAGE_AUTONOMY_CENTER'),
}



def _profile_command(profile, verdict):
    from . import profiles

    if profile == 'java-matrix':
        from .backends.java_matrix import FROZEN_LEDGER_CELLS

        if verdict not in FROZEN_LEDGER_CELLS:
            raise ValueError(f'unknown verdict {profile}:{verdict}')
        # java-matrix owns its Weston window; the generic --windowed switch is native-only here.
        return [sys.executable, '-m', 'tools.harness', 'run', profile, '--client', 'java',
                '--timeout-seconds', '90', '--id', verdict]

    spec = profiles.PROFILES.get(profile)
    if profile not in _WINDOWED_PROFILES or not spec or spec.get('scope') != 'real-client':
        raise ValueError(f'unknown runnable profile {profile}')
    overrides = [name for name in _PROFILE_OVERRIDES.get(profile, ()) if os.environ.get(name)]
    if overrides:
        raise ValueError(f'{profile}: partial or resumed profile overrides forbidden: {", ".join(overrides)}')
    if verdict == 'all':
        valid = True
    elif profile == 'native-matrix':
        from .backends.native_matrix import frozen_native_rows, verdict_key
        valid = verdict in {verdict_key(row['id']) for row in frozen_native_rows()}
    elif profile in _BOOLEAN_PROFILE_VERDICTS:
        valid = verdict in _BOOLEAN_PROFILE_VERDICTS[profile]
    elif profile == 'buildings-qa':
        from .backends.buildings_qa import LEVELS, PERIMETER
        from .backends.perimeter_qa import VERDICTS as PERIMETER_VERDICTS
        blueprint, separator, behaviour = verdict.partition('.')
        if blueprint == PERIMETER:
            valid = bool(separator) and behaviour in PERIMETER_VERDICTS
        else:
            valid = bool(separator) and blueprint in LEVELS and (
                behaviour in {'settlement_founded', 'L1_built'}
                or (blueprint, behaviour) == ('house', 'broken_cell_replaced')
                or behaviour == 'L2_upgrade' and LEVELS[blueprint] >= 2
                or behaviour == 'L3_upgrade' and LEVELS[blueprint] >= 3
            )
    else:
        valid = verdict in _PROFILE_VERDICTS.get(profile, (None, {'all'}))[1]
    if not valid:
        raise ValueError(f'unknown verdict {profile}:{verdict}')
    client, tail = _PROFILE_VERDICT_RUN.get((profile, verdict), ('native', []))
    options = _PROFILE_RUN_OPTIONS.get((profile, verdict), _PROFILE_RUN_OPTIONS.get(profile, []))
    command = [sys.executable, '-m', 'tools.harness', 'run', profile,
               '--client', client, '--windowed', *options, *tail]
    if profile == 'native-matrix' and verdict != 'all':
        return [*command, '--only-id', verdict.removeprefix('26.3.')]
    if profile == 'buildings-qa' and verdict != 'all':
        # A blueprint verdict is one blueprint's run: the default `ALL` run builds nine blueprints under one
        # 600 s deadline and can never pass. The select reaches the child through argv, never the caller's
        # environment (partial-profile overrides there stay forbidden).
        blueprint = verdict.partition('.')[0]
        return ['env', f'BUILDINGS_QA_SELECT={blueprint}', *command, '--timeout-seconds', str(BLUEPRINT_RUN_SECONDS)]
    return command


def _check_command(profile, check):
    from . import scenarios

    if check in scenarios.SCENARIOS:
        return _client_command(profile, check), False
    return _profile_command(profile, check), True


def _graphical_check(profile, check):
    from . import scenarios

    if check in scenarios.SCENARIOS:
        entry = scenarios.SCENARIOS[check]
        return entry.profile == profile and entry.evidence == 'graphical'
    try:
        _profile_command(profile, check)
        return True
    except ValueError:
        return False


class VerdictNotMet(RuntimeError):
    """A profile verdict is not met; `value` is None when the receipt never reported it."""

    def __init__(self, message, value):
        super().__init__(message)
        self.value = value


_STOCK_REJOIN_CHECKS = (
    'rejoin.Inventory', 'rejoin.Health', 'rejoin.foodLevel', 'rejoin.XpLevel', 'rejoin.XpTotal',
    'rejoin.XpP', 'rejoin.active_effects', 'rejoin.playerGameType', 'rejoin.Pos',
    'rejoin.Rotation', 'rejoin.diamond_custody',
)
_STOCK_TORCH_CHECKS = tuple(
    name
    for item, wall in (('torch', 'wall_torch'), ('soul_torch', 'soul_wall_torch'),
                       ('redstone_torch', 'redstone_wall_torch'))
    for name in (f'block:(1, 144, 0):{item}', f'block:(1, 144, 0):{wall}[facing=east]',
                 f'torch_supported:{item}', f'torch_unsupported:{item}')
)


def _java_matrix_verdict(receipt, verdict):
    from .backends.java_matrix import STOCK_REJOIN_CELL, STOCK_TORCH_CELL, frozen_matrix_sha

    required = {STOCK_REJOIN_CELL: _STOCK_REJOIN_CHECKS, STOCK_TORCH_CELL: _STOCK_TORCH_CHECKS}.get(verdict)

    summary = receipt.get('details', {}).get('java_matrix') or {}
    cell = summary.get('cell') or {}
    checks = cell.get('checks', [])
    if (receipt.get('profile') != 'java-matrix' or receipt.get('client') != 'java'
            or required is None or cell.get('id') != verdict
            or summary.get('selected') != 1 or summary.get('executed') != 1
            or summary.get('matrix_sha') != frozen_matrix_sha()
            or not cell.get('run_dir') or 'krasnokamen-auth' not in cell.get('enabled_plugins', [])
            or not isinstance(checks, list)
            or not all(isinstance(check, dict) and type(check.get('passed')) is bool for check in checks)
            or tuple(check.get('name') for check in checks) != required):
        raise VerdictNotMet(f'java-matrix:{verdict} lacks the executed frozen cell and its checks', None)
    passed = all(check['passed'] for check in checks)
    state, aggregate, outer = ('pass', 'pass', 'passed') if passed else ('fail', 'changes', 'failed')
    if (cell.get('status'), summary.get('verdict'), receipt.get('status')) != (state, aggregate, outer):
        raise VerdictNotMet(f'java-matrix:{verdict} has inconsistent cell evidence', None)
    if not passed:
        failed = [check['name'] for check in checks if not check['passed']]
        # The torch row's control must break supported-click placement or custody, not a setup check.
        target_failure = verdict != STOCK_TORCH_CELL or any(name.startswith('torch_supported:') for name in failed)
        raise VerdictNotMet(f'java-matrix:{verdict} failed {", ".join(failed)}', False if target_failure else None)


def _profile_verdict(receipt, profile, verdict):
    if profile == 'java-matrix':
        _java_matrix_verdict(receipt, verdict)
        return
    details = receipt.get('details', {})
    verdicts = details.get('verdicts')
    value = verdicts.get(verdict) if isinstance(verdicts, dict) else None
    if verdict == 'all':
        named = details.get('named_scenario')
        if isinstance(named, dict) and named.get('id'):
            raise VerdictNotMet(f'{profile}:{verdict} requires the full profile, not named scenario {named["id"]}', None)
    if profile == 'native-matrix' and details.get('matrix_full_run') is not True:
        if verdict == 'all':
            raise VerdictNotMet(f'{profile}:{verdict} requires the full frozen matrix', None)
        row_id = verdict.removeprefix('26.3.')
        rows = details.get('matrix', {}).get('rows')
        selected = (next((row for row in rows if isinstance(row, dict)
                          and row.get('id') == row_id and bool(row.get('run_dir'))), None)
                    if isinstance(rows, list) else None)
        if value is True:
            if selected is None or selected.get('status') != 'pass':
                raise VerdictNotMet(
                    f'{profile}:{verdict} has no selected passing matrix row receipt', None
                )
        elif value is False:
            if selected is None or selected.get('status') != 'fail':
                raise VerdictNotMet(
                    f'{profile}:{verdict} has no selected failing matrix row receipt', None
                )
        else:
            raise VerdictNotMet(f'{profile}:{verdict} verdict is {value!r}, not true', None)
    if profile == 'native-matrix' or profile in _BOOLEAN_PROFILE_VERDICTS or verdicts is not None:
        if value is not True:
            raise VerdictNotMet(f'{profile}:{verdict} verdict is {value!r}, not true', value)
        return
    if verdict == 'all':
        return
    section = _PROFILE_VERDICTS[profile][0]
    detail = receipt.get('details', {}).get('scenario', {}).get(section, {})
    if profile == 'buildings-qa':
        blueprint, _, verdict = verdict.partition('.')
        detail = detail.get('blueprints', {}).get(blueprint, {})
    behaviour = detail.get('behaviour', {})
    if behaviour.get(verdict) != 'PASS':
        raise VerdictNotMet(f'{profile}:{verdict} verdict is {behaviour.get(verdict)!r}, not PASS', behaviour.get(verdict))

def _failed_ids(text, cargo):
    failed = set()
    for binary, name in re.findall(r'^\s*FAIL\s+\[[^\]]+\]\s+\(\s*\d+/\d+\)\s+(\S+)\s+(\S+)', text, re.MULTILINE):
        failed.update(cargo.get(binary.split('::', 1)[0], {}).get(name, ()))
    return failed



MEM_RUN = Path(os.environ.get('KRASNOKAMEN_MEM_RUN', '/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh'))
LOADER_LIVE_PLATFORM = 'fabric'



def is_other_tree(tree):
    return tree is not None and Path(tree).resolve() != REPO_ROOT.resolve()


def tree_build_command(tree, argv):
    """(argv, env) for a build in `tree`. For a tree other than REPO_ROOT on the owner host it goes
    through mem-run with cwd=tree and without the caller's CARGO_TARGET_DIR, so the runner gives that
    tree its own pooled slot (marks it and touches the files on a tree switch): a build must never
    land in a slot marked for another tree. The cap is 12G: an mc-core test build peaks above 6G and
    was OOM-killed there, which left every mc-core negative control unrunnable (2026-11-12)."""
    env = os.environ.copy()
    if not is_other_tree(tree) or not MEM_RUN.exists():
        return list(argv), env
    env.pop('CARGO_TARGET_DIR', None)
    return [str(MEM_RUN), '-m', '12G', *argv], env


def _host_target():
    """The rustc host triple, the target pin-release builds by default."""
    version = subprocess.run(['rustc', '-vV'], check=True, capture_output=True, text=True).stdout
    for line in version.splitlines():
        if line.startswith('host: '):
            return line.removeprefix('host: ').strip()
    raise RuntimeError('rustc did not report its host target')


def _release_server(ctx, profiles, tree=None):
    """Select a registered pin of the exact tree; never build or relabel a server."""
    from ..dev import wtlib
    from . import ledger

    built = Path(tree or REPO_ROOT).resolve()
    fingerprint = ledger.tree_fingerprint(built)
    # The ledger hash appends untracked names/bytes; the manifest hashes a Git tree diff.
    working_tree, _ = wtlib.working_state(built)
    pin_diff_sha256 = wtlib.sha256_bytes(wtlib.pin_diff(built, fingerprint['head'], working_tree))
    registry = Path(os.environ.get('KRASNOKAMEN_LEDGER_ROOT') or built) / '.analysis/ledger-builds'
    command = shlex.join([str(MEM_RUN.with_name('pin-release')), str(built)])
    explicit = os.environ.get('KRASNOKAMEN_SERVER_BINARY')
    host = _host_target()
    manifests = ([Path(explicit).expanduser().resolve().parent / 'manifest.json'] if explicit
                 else sorted(PINS.glob('*/manifest.json')))
    reason = 'no registered pin-release server for this tree'
    for manifest in manifests:
        try:
            info = json.loads(manifest.read_text())
            binary = Path(info['binary']).resolve()
            digest = info['binary_sha256']
            if (info.get('repo') != 'core' or info.get('kind') != 'server'
                    or binary.parent != manifest.parent.resolve()
                    or (explicit and binary != Path(explicit).expanduser().resolve())):
                raise ValueError(f'{manifest} does not pin the requested server')
            if info.get('target') != host:
                raise ValueError(f'{manifest} pins target {info.get("target")!r}, not this host {host!r}')
            # The same provenance fence pin-release applies before reusing a pin.
            missing = [key for key in ('head', 'diff_sha256', 'inputs_sha256', 'env_deps') if info.get(key) is None]
            if missing:
                raise ValueError(f'{manifest} records no build provenance ({", ".join(missing)})')
            # A pin copied from another pin directory is used only if that source was built from
            # the same working state (pin-release's relabelled-pin fence).
            source = info.get('reused_from')
            if source:
                origin = json.loads((manifest.parent.parent / str(source) / 'manifest.json').read_text())
                if (origin.get('head'), origin.get('diff_sha256')) != (info['head'], info['diff_sha256']):
                    raise ValueError(f'{manifest} is a relabelled pin of {source}')
            if (info['head'], info['diff_sha256']) != (fingerprint['head'], pin_diff_sha256):
                raise ValueError(f'{manifest} pins a different tree (not {fingerprint["head"][:12]}/{pin_diff_sha256[:12]})')
            if ledger._registration(registry, digest, fingerprint) is None:
                raise ValueError(f'{manifest} has no ledger registration for the tested tree')
            if not os.access(binary, os.X_OK):
                raise ValueError(f'pin is not executable: {binary}')
            with binary.open('rb') as file:
                if hashlib.file_digest(file, 'sha256').hexdigest() != digest:
                    raise ValueError(f'pin checksum mismatch: {binary}')
        except (OSError, ValueError, KeyError, TypeError) as error:
            if explicit:
                reason = f'cannot use KRASNOKAMEN_SERVER_BINARY={explicit}: {error}'
            continue
        ctx.client_evidence['regressions_server'] = {
            'path': str(binary), 'sha256': digest, 'manifest': str(manifest), 'tree': fingerprint,
        }
        return binary
    raise RuntimeError(f'{reason}. Run `{command}` for the tree under test; '
                       'a negative control needs its own reverted-tree pin. No build fallback.')


def _client_env(binary):
    env = os.environ.copy()
    # A mutation control must never replace the binary in a ledger gate.
    env.pop('KRASNOKAMEN_FIRST_START_RECOVERY_BINARY', None)
    env['KRASNOKAMEN_SERVER_BINARY'] = str(binary)
    # A named scene that selects an exact registered pin again in a child
    # worktree must use the same registry as its parent.
    env.setdefault('KRASNOKAMEN_LEDGER_ROOT', str(REPO_ROOT))
    return env


class ReceiptNotPassed(RuntimeError):
    def __init__(self, status, detail='', receipt=None, path=None):
        super().__init__(f"client receipt is {status!r}, not passed{detail}")
        self.status = status
        self.receipt = receipt
        self.path = path


# What a kept client artifact holds: reports, logs, receipts and screenshots. Worlds, caches and
# binaries stay behind (the disk rule in docs/development/heavy-commands-and-memory.md#disk).
EVIDENCE_SUFFIXES = frozenset((
    '.json', '.jsonl', '.log', '.md', '.txt', '.yaml', '.toml', '.tsv', '.csv', '.sha256', '.html',
    '.png', '.jpg', '.webp', '.svg',
))


def _keep_artifact(ctx, artifact):
    """Copy a client run's evidence into this run's artifact dir -> the copy.

    `ledger promote` runs its control and restore in a temporary worktree that it removes afterwards,
    so a receipt path into that tree would dangle in promote.json."""
    kept = ctx.artifact_dir / 'client-artifacts' / artifact.name
    for source in artifact.rglob('*'):
        relative = source.relative_to(artifact)
        if source.is_file() and source.suffix in EVIDENCE_SUFFIXES and 'world' not in relative.parts:
            target = kept / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)
    return kept


def _attach_failed_scenario(receipt, artifact):
    """Attach the failed probe's structured report from its own artifact, never guessed text."""
    details = receipt.get('details')
    if not isinstance(details, dict) or 'scenario' in details:
        return
    if receipt.get('profile') == 'native-matrix' and details.get('matrix_full_run') is not True:
        rows = details.get('matrix', {}).get('rows')
        if not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict):
            return
        run_dir = rows[0].get('run_dir')
        paths = [Path(run_dir) / 'probe' / 'scenario.json'] if run_dir else []
        paths = [path for path in paths if path.is_file()]
        if not paths:
            paths = list(Path(artifact).glob('matrix-runs/*/*/probe/scenario.json'))
    else:
        paths = list(Path(artifact).glob('*/scenario.json'))
    if len(paths) != 1:
        return
    try:
        report = json.loads(paths[0].read_text())
    except (OSError, ValueError):
        return
    if isinstance(report, dict):
        details['scenario'] = report


def _fresh_client_data(ctx, env, log_name):
    """A private XDG_DATA_HOME for one client run -> its path.

    Windowed runs inherit the caller's XDG root, so a ledger probe or promote running many client
    gates in a row would share `client-settings.json` between them
    (docs/development/real-client-gates.md). The content directories are linked, never copied:
    from the caller's root when it has them, otherwise from the KRASNOKAMEN_CLIENT_DATA_DIR
    template that headless runs use."""
    from .preflight import CLIENT_CONTENT_DIRS, client_template

    source = Path(env.get('XDG_DATA_HOME') or Path.home() / '.local/share') / 'krasnokamen-client'
    if not (source / 'facts').is_dir() and env.get('KRASNOKAMEN_CLIENT_DATA_DIR'):
        source = client_template()
    root = ctx.artifact_dir / f'xdg-{Path(log_name).stem}'
    (root / 'krasnokamen-client').mkdir(parents=True)
    for name in CLIENT_CONTENT_DIRS:
        if (source / name).exists():
            (root / 'krasnokamen-client' / name).symlink_to((source / name).resolve(), target_is_directory=(source / name).is_dir())
    return root


def _client_receipt(ctx, profiles, command, env, profile, check, is_profile, cwd=None):
    """Run one real-client command; return its passed receipt and path, or raise."""
    from . import scenarios

    log_name = f'regressions-client-{len(ctx.logs)}.log'
    if profile == 'java-matrix':
        root = Path(cwd) if cwd is not None else REPO_ROOT
        data_root = Path(env.get('KRASNOKAMEN_VANILLA_DATA_ROOT') or main_checkout(root) / 'data')
        plugins = env.get('KRASNOKAMEN_MATRIX_PLUGINS_DIR')
        if not plugins:
            raise ValueError('java-matrix requires KRASNOKAMEN_MATRIX_PLUGINS_DIR with a built auth package')
        command = [*command, '--server-bin', env['KRASNOKAMEN_SERVER_BINARY'],
                   '--plugins-dir', str(Path(plugins).resolve()), '--clients', '1',
                   '--matrix', str(root / 'tools/harness/matrix_specs/matrix.yaml'),
                   '--ledger', str(ctx.artifact_dir / f'{Path(log_name).stem}-matrix.jsonl'),
                   '--data-dir', str(data_root / 'vanilla')]
    if profile in {'mob-footsteps', 'actor-mining-audio'} or check in {'java-peer-chest', 'java-mob-audio'}:
        root = Path(cwd) if cwd is not None else REPO_ROOT
        graph = ctx.artifact_dir / f'{Path(log_name).stem}-audio'
        graph.mkdir()
        env = {**env, 'KRASNOKAMEN_AUDIO_RECEIPT_DIR': str(graph)}
        command = [str(root / 'tools/harness/screen_audio_graph.sh'), *command]
    failure = None
    xdg = _fresh_client_data(ctx, env, log_name)
    try:
        profiles._run_command(list(command), ctx, log_name, env={**env, 'XDG_DATA_HOME': str(xdg)}, cwd=cwd)
    except RuntimeError as error:
        failure = error
    finally:
        shutil.rmtree(xdg, ignore_errors=True)
    log = ctx.artifact_dir / log_name
    paths = re.findall(r'artifact=(\S+)', log.read_text()) if log.exists() else []
    if not paths:
        raise failure or RuntimeError('client run produced no receipt')
    path = Path(paths[-1]) / 'result.json'
    if is_other_tree(cwd):
        path = _keep_artifact(ctx, path.parent) / 'result.json'
    receipt = json.loads(path.read_text())
    if receipt.get('status') != 'passed':
        _attach_failed_scenario(receipt, path.parent)
        raise ReceiptNotPassed(receipt.get('status'), f'; {failure}' if failure else '', receipt, path)
    if failure:
        raise failure
    server_hash = ctx.client_evidence['regressions_server']['sha256']
    if is_profile and receipt.get('details', {}).get('server_binary_sha256') != server_hash:
        raise RuntimeError('client receipt does not identify the built release server')
    if not is_profile and scenarios.SCENARIOS[check].evidence != 'native' and server_hash not in json.dumps(receipt.get('details', {})):
        raise RuntimeError('client receipt does not identify the built release server')
    return receipt, path


def _parse_ref(ref):
    """Split a registered check ref into (kind, a, b); ValueError when it cannot run."""
    parts = ref.split(':', 2)
    if len(parts) == 3 and parts[0] == 'cargo' and re.fullmatch(r'[A-Za-z0-9_-]+', parts[1]) and re.fullmatch(r'[A-Za-z0-9_:]+', parts[2]):
        return tuple(parts)
    if len(parts) == 3 and parts[0] == 'harness':
        _check_command(parts[1], parts[2])
        return tuple(parts)
    # A fix in the client repository: the test runs in the client checkout, not in this one.
    # `client:<crate>:<test>` (both resolved by cargo in runtime.sibling_root('client')).
    if (len(parts) == 3 and parts[0] == 'client'
            and re.fullmatch(r'[A-Za-z0-9_-]+', parts[1]) and re.fullmatch(r'[A-Za-z0-9_:]+', parts[2])):
        return tuple(parts)
    if ref.startswith(client_build.PREFIX):
        client_build.check_spec(ref)
        return tuple(parts)
    # A strict client-repository gate (a whole-repository lint command) is registered beside the
    # rows in tools/harness/client_gates.py: `client-gate:<id>`. It runs in the client checkout and
    # is a client-tier ref (regressions --include-regression-client), never part of the default L2.
    if len(parts) == 2 and parts[0] == 'client-gate' and re.fullmatch(r'[a-z0-9-]+', parts[1]):
        from . import client_gates as gates

        if gates.command(parts[1]) is None:
            raise ValueError(f'unknown client gate {parts[1]!r}: register it in '
                             f'tools/harness/client_gates.py (registered: {", ".join(gates.ids())})')
        return ('client-gate', parts[1], '')
    # A Loader fix's python test lives in the Loader checkout and imports its siblings from the
    # directory it lives in: `loader:python:<dir>:<module>.<TestClass.test_method>`.
    if len(parts) == 3 and parts[0] == 'loader':
        location, _, selector = parts[2].partition(':')
        if (not re.fullmatch(r'[A-Za-z0-9_./-]+', location) or not selector
                or '..' in location.split('/')):
            raise ValueError(f'invalid loader check {ref!r}')
        if parts[1] == 'python' and re.fullmatch(r'[A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)+', selector):
            return ('loader', 'python', parts[2])
        if parts[1] == 'gradle' and re.fullmatch(r'[A-Za-z0-9_.$]+', selector):
            return ('loader', 'gradle', parts[2])
        raise ValueError(f'invalid loader {parts[1]} check {ref!r}')
    # A python fix in tools/** has no cargo check and no windowed profile: its own unittest is the
    # regression guard. `python:<dotted module>:<dotted TestClass.test_method>`.
    if (len(parts) == 3 and parts[0] == 'python'
            and re.fullmatch(r'[A-Za-z0-9_.]+', parts[1])
            and re.fullmatch(r'[A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)*', parts[2])):
        return tuple(parts)
    raise ValueError(f'invalid check {ref!r}')


def needs_real_client(bug):
    """Client-surface rows and owner/real-client repros are closed only by a real-client check."""
    return bug.get('area') == 'client' or bug.get('repro') in ('manual', 'client')




def _script_proof_error(bug, *, require_checks):
    if bug.get('repro') != 'script':
        return None
    if bug.get('area') != 'harness':
        return 'a script repro is only for harness tooling, not a gameplay or client-surface symptom'
    refs = bug.get('regression')
    if (not isinstance(refs, list) or (require_checks and not refs)
            or any(not isinstance(ref, str) or not ref.startswith('python:') for ref in refs)):
        return 'a script repro needs only exact Python checks through the same tooling path'
    return None


def is_graphical_ref(ref):
    parts = ref.split(':', 2)
    return len(parts) == 3 and parts[0] == 'harness' and _graphical_check(parts[1], parts[2])


@dataclass(frozen=True)
class RegressionPlan:
    open_count: int
    fixed_count: int
    cargo: dict[str, dict[str, set[str]]]
    clients: dict[str, set[str]]
    python_refs: dict[tuple[str, str], set[str]]
    client_tests: dict[tuple[str, str], set[str]]
    client_gates: dict[str, set[str]]
    client_builds: dict[str, set[str]]
    loader_tests: dict[tuple[str, str], set[str]]
    loader_gradle: dict[tuple[str, str], set[str]]


def prepare(ctx) -> RegressionPlan:
    """Validate the ledger and collect the checks without executing them."""
    from . import ledger as ledger_tool

    bugs = ledger_tool.load_rows(REPO_ROOT)
    cargo = defaultdict(lambda: defaultdict(set))
    clients = defaultdict(set)
    python_refs = defaultdict(set)
    client_tests = defaultdict(set)
    client_gates = defaultdict(set)
    client_builds = defaultdict(set)
    loader_tests = defaultdict(set)
    loader_gradle = defaultdict(set)
    errors = []
    for bug in bugs:
        ident = bug['id']
        errors.extend(_promotion_errors(ident, bug))
        if REQUIRED - bug.keys() or bug.keys() - REQUIRED - OPTIONAL:
            errors.append(f'{ident}: missing or unknown fields')
        if any(not isinstance(bug.get(k), str) or not bug[k] for k in ('title', 'source')):
            errors.append(f'{ident}: missing title or source')
        if bug.get('area') not in ('gameplay', 'client', 'harness'):
            errors.append(f'{ident}: invalid area')
        if bug.get('severity') not in ('blocker', 'major', 'minor') or bug.get('status') not in ('open', 'fixed'):
            errors.append(f'{ident}: invalid severity or status')
        if bug.get('repro') not in ('manual', 'client', 'command', 'script', 'cargo', 'source'):
            errors.append(f'{ident}: invalid repro')
        repro_error = _repro_check_error(bug)
        if repro_error:
            errors.append(f'{ident}: {repro_error}')
        if 'ingress_proof' in bug:
            proofs = bug['ingress_proof'] if isinstance(bug['ingress_proof'], list) else [bug['ingress_proof']]
            if not proofs or any(not isinstance(ref, str) or not ref for ref in proofs):
                errors.append(f'{ident}: invalid ingress_proof')
        if 'failing_first' in bug and bug['failing_first'] not in ('not recorded', 'reported'):
            errors.append(f'{ident}: invalid failing_first')
        test_only = bug.get('test_only_fix')
        if 'test_only_fix' in bug and test_only is not True:
            errors.append(f'{ident}: test_only_fix must be the boolean true, never text')
        if test_only is True:
            if isinstance(bug.get('fix_commit'), str) and bug['fix_commit'].startswith(('client:', 'client-test:', 'loader:')):
                errors.append(f'{ident}: test_only_fix is for a committed core fix; a client fix is proved by a '
                              'real-client receipt pair or a client-test reversal, never by a core test oracle')
            defect = bug.get('control_b_patch')
            if not isinstance(defect, str) or not defect:
                errors.append(f'{ident}: test_only_fix needs control_b_patch (a committed defect-injection patch)')
            elif defect.startswith('/') or '..' in defect.split('/'):
                errors.append(f'{ident}: control_b_patch must be a repo-relative path')
            else:
                # The patch is proof only as the committed bytes: the recorded hash is of the
                # committed file, so an uncommitted edit cannot become the promotion's control.
                recorded = bug.get('control_b_sha256')
                if not isinstance(recorded, str) or not re.fullmatch(r'[0-9a-f]{64}', recorded):
                    errors.append(f'{ident}: test_only_fix needs control_b_sha256, the sha256 of the '
                                  f'committed {defect}')
                else:
                    try:
                        actual = hashlib.sha256((REPO_ROOT / defect).read_bytes()).hexdigest()
                    except OSError:
                        errors.append(f'{ident}: control_b_patch {defect} is missing (commit it with the row)')
                    else:
                        if actual != recorded:
                            errors.append(f'{ident}: control_b_sha256 does not match the committed {defect}')
        if 'control_b_patch' in bug and test_only is not True:
            errors.append(f'{ident}: control_b_patch is only for a row with test_only_fix = true')
        if 'control_files' in bug and not (isinstance(bug.get('fix_commit'), str)
                                           and bug['fix_commit'].startswith('loader:')):
            errors.append(f'{ident}: control_files is only for a row whose fix_commit is loader:<sha>')
        if 'control_a_files' in bug:
            narrowed = bug['control_a_files']
            if test_only is not True:
                errors.append(f'{ident}: control_a_files is only for a row with test_only_fix = true')
            elif (not isinstance(narrowed, list) or not narrowed
                  or any(not isinstance(path, str) or not path or path.startswith('/') or '..' in path.split('/')
                         or not re.search(r'\.(?:rs|py)$', path) for path in narrowed)):
                errors.append(f'{ident}: control_a_files must be a non-empty list of repo-relative .rs/.py paths')
        refs = bug.get('regression')
        if not isinstance(refs, list) or any(not isinstance(ref, str) for ref in refs):
            errors.append(f'{ident}: regression must be a list of check refs')
            continue
        a_error = _control_a_assertions_error(bug)
        if a_error:
            errors.append(f'{ident}: {a_error}')
        build_error = client_build.row_error(bug)
        if build_error:
            errors.append(f'{ident}: {build_error}')
        script_error = _script_proof_error(bug, require_checks=bug.get('status') == 'fixed')
        if script_error:
            errors.append(f'{ident}: {script_error}')
        if 'proving_assertions' in bug and (not isinstance(bug['proving_assertions'], dict) or any(
                ref not in refs or not isinstance(assertion, str) or not assertion
                for ref, assertion in bug['proving_assertions'].items())):
            errors.append(f'{ident}: proving_assertions must map registered refs to assertion names')
        if bug.get('status') == 'fixed' and not refs:
            errors.append(f'{ident}: fixed without regression')
        for ref in refs:
            try:
                kind, first, second = _parse_ref(ref)
            except ValueError as error:
                errors.append(f'{ident}: {error}')
                continue
            if kind == 'cargo':
                cargo[first][second].add(ident)
            elif kind == 'python':
                python_refs[(first, second)].add(ident)
            elif kind == 'client':
                client_tests[(first, second)].add(ident)
            elif kind == 'client-gate':
                client_gates[first].add(ident)
            elif kind == 'client-build':
                client_builds[ref].add(ident)
            elif kind == 'loader':
                location, _, selector = second.partition(':')
                (loader_tests if first == 'python' else loader_gradle)[(location, selector)].add(ident)
            else:
                clients[ref].add(ident)
        if (bug.get('status') == 'fixed' and needs_real_client(bug)
                and not any(is_graphical_ref(ref) for ref in refs) and not client_build.has_ref(bug)):
            if str(bug.get('fix_commit', '')).startswith('client-test:'):
                if not isinstance(bug.get('client_test_reason'), str) or len(bug['client_test_reason'].strip()) < 20:
                    errors.append(f'{ident}: a client-test:<sha> fix registers no graphical ref, so it needs '
                                  'client_test_reason: the exact observable no scene can flip (or the owner decision)')
            else:
                errors.append(f'{ident}: original or client-surface repro needs a real-client check')
        if isinstance(bug.get('fix_commit'), str) and bug['fix_commit'].startswith('client-test:') and not any(
                ref.startswith(('client:', 'client-gate:')) for ref in refs):
            errors.append(f'{ident}: a client-test:<sha> fix needs a client:<crate>:<test> or '
                          'client-gate:<id> ref to carry its pair')
        if isinstance(bug.get('fix_commit'), str) and bug['fix_commit'].startswith('loader:'):
            if not any(ref.startswith('loader:') for ref in refs):
                errors.append(f'{ident}: a loader:<sha> fix needs a loader:python:<dir>:<module>.<test> ref '
                              'to carry its pair')
            files = bug.get('control_files')
            if (not isinstance(files, list) or not files
                    or any(not isinstance(path, str) or not path or path.startswith('/')
                           or '..' in path.split('/') for path in files)):
                errors.append(f'{ident}: a loader:<sha> fix needs a non-empty control_files list of '
                              'repo-relative production paths')
        if bug.get('status') == 'fixed' and bug.get('repro') == 'command' and not any(ref.startswith('cargo:') for ref in refs):
            errors.append(f'{ident}: a command repro needs a cargo check through the same command path')
    statuses = {b['id']: b.get('status') for b in bugs if isinstance(b, dict) and isinstance(b.get('id'), str)}
    errors.extend(f'{ident}: reopened row is still in BASE_FIXED; remove it from ledger_base_fixed.py' for ident in sorted(BASE_FIXED) if statuses.get(ident) == 'open')
    stale = _stale_rows([bug for bug in bugs if isinstance(bug, dict) and isinstance(bug.get('id'), str)])
    if stale:
        # Report only: L2 must not fail because a historical fix's hunks were later rewritten.
        missing = sum(1 for _, reason in stale if reason == 'no committed patch')
        print(f'[regressions] stale patch-mode receipts: {len(stale)}, {missing} without patch', flush=True)
        try:
            (ctx.artifact_dir / 'stale-patch-mode.txt').write_text(
                ''.join(f'{ident}\t{reason}\n' for ident, reason in stale))
        except OSError:
            pass
    fixed = sum(isinstance(b, dict) and b.get('status') == 'fixed' for b in bugs)
    print(f'[regressions] open={len(bugs)-fixed} fixed={fixed}', flush=True)
    if errors:
        raise ValueError('; '.join(errors))
    return RegressionPlan(
        open_count=len(bugs) - fixed, fixed_count=fixed, cargo=cargo, clients=clients,
        python_refs=python_refs, client_tests=client_tests, client_gates=client_gates,
        client_builds=client_builds, loader_tests=loader_tests, loader_gradle=loader_gradle,
    )


def execute(ctx, plan: RegressionPlan, *, cargo_junit: Path | None = None):
    from . import ledger as ledger_tool
    from . import profiles

    cargo, clients = plan.cargo, plan.clients
    client_enabled = ctx.include_regression_client
    # Refuse before executing any ledger refs: a missing pin cannot be repaired here.
    binary = _release_server(ctx, profiles) if client_enabled and clients else None
    failures = []
    for refs, run_checks in ((plan.python_refs, ledger_tool._run_python),
                             (plan.client_tests if client_enabled else {}, ledger_tool._run_client),
                             (plan.client_builds if client_enabled else {}, ledger_tool._run_client_builds),
                             (plan.loader_tests if client_enabled else {}, ledger_tool._run_loader),
                             (plan.loader_gradle if client_enabled else {}, ledger_tool._run_loader_gradle)):
        if refs:
            results = run_checks(ctx, set(refs), REPO_ROOT)
            for test, ids in refs.items():
                entry = results.get(test, (ledger_tool.UNRUNNABLE, 'no result'))
                state, detail = entry[0], entry[1]
                if state != ledger_tool.GREEN:
                    failures.append(f"{', '.join(sorted(ids))}: {test}: {state}: {detail}")
    if client_enabled and plan.client_gates:
        results = ledger_tool._run_client_gates(ctx, set(plan.client_gates), REPO_ROOT)
        for gate, ids in sorted(plan.client_gates.items()):
            entry = results.get(gate, (ledger_tool.UNRUNNABLE, 'no result'))
            if entry[0] != ledger_tool.GREEN:
                failures.append(f"{', '.join(sorted(ids))}: client-gate:{gate}: {entry[0]}: {entry[1]}")
    if cargo and cargo_junit is not None:
        failures.extend(_cargo_junit_failures(cargo_junit, cargo))
    elif cargo:
        expression = ' | '.join(
            f'(package({crate}) & test(={name}))'
            for crate, tests in sorted(cargo.items()) for name in sorted(tests)
        )
        all_ids = set().union(*(ids for tests in cargo.values() for ids in tests.values()))
        package_args = [arg for crate in sorted(cargo) for arg in ('-p', crate)]
        try:
            profiles._run_command(['cargo', 'nextest', 'list', *package_args, '-E', expression, '--message-format', 'json'], ctx, 'regressions-list.log')
            listing = _nextest_listing((ctx.artifact_dir / 'regressions-list.log').read_text())
            found = {(suite['package-name'], name) for suite in listing['rust-suites'].values() for name, result in suite.get('testcases', {}).items() if result.get('filter-match', {}).get('status') == 'matches' and not result.get('ignored', False)}
            missing = {(crate, name) for crate, tests in cargo.items() for name in tests} - found
            for crate, name in sorted(missing):
                failures.extend(f'{ident}: unknown or ignored test {crate}:{name}' for ident in sorted(cargo[crate][name]))
            if not missing:
                profiles._run_command(['cargo', 'nextest', 'run', *package_args, '-E', expression, '--ignore-default-filter', '--no-fail-fast', '--no-tests=fail'], ctx, 'regressions-run.log')
        except Exception as error:
            log = ctx.artifact_dir / 'regressions-run.log'
            failed = _failed_ids(log.read_text(), cargo) if log.exists() else set()
            failures.append(f"{', '.join(sorted(failed or all_ids))}: {error}")
    if client_enabled and clients:
        env = _client_env(binary)
        grouped = defaultdict(list)
        for ref, bug_ids in sorted(clients.items()):
            _, profile, check = ref.split(':', 2)
            command, is_profile = _check_command(profile, check)
            grouped[tuple(command)].append((profile, check, bug_ids, is_profile))
        for command, checks in grouped.items():
            try:
                profile, check, _, is_profile = checks[0]
                receipt, _ = _client_receipt(ctx, profiles, command, env, profile, check, is_profile)
            except Exception as error:
                bug_ids = set().union(*(ids for _, _, ids, _ in checks))
                failures.append(f"{', '.join(sorted(bug_ids))}: {error}")
                continue
            for profile, check, bug_ids, is_profile in checks:
                if is_profile:
                    try:
                        _profile_verdict(receipt, profile, check)
                    except Exception as error:
                        failures.append(f"{', '.join(sorted(bug_ids))}: {error}")
    if failures:
        raise RuntimeError('; '.join(failures))
    details = {
        'open': plan.open_count,
        'fixed': plan.fixed_count,
        'cargo_checks': sum(map(len, cargo.values())),
        'client_checks': len(clients),
        'client_executed': client_enabled,
    }
    if cargo_junit is not None:
        details.update(cargo_junit=str(cargo_junit), cargo_checks_reused=details['cargo_checks'])
    return details


def run(ctx, *, cargo_junit: Path | None = None):
    return execute(ctx, prepare(ctx), cargo_junit=cargo_junit)
