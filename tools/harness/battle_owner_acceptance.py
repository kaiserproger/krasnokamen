"""Run the owner battle gate from explicit pins, without touching the owner session.

Use `python3 -m tools.harness.battle_owner_acceptance validate` for the static
scene check, or `run --help` for the private, Main-authorized acceptance route.
"""
from __future__ import annotations

import argparse
from contextlib import ExitStack, contextmanager
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import struct
import subprocess
import sys
import time
from types import SimpleNamespace
import uuid
import zipfile

from . import runtime
from .backends.battle_pack_fixture import BattlePackServer
from .backends.battle_recovery import Console

SCENE = Path(__file__).with_name('battle_owner_scene.json')
PACK_REVISION = '6da8e563eb5864bbed7f2a0a3a0d5674e0c449dd'
REFERENCE_ZIP_SHA256 = '71c51bfd2200e42827856f422039564a1a3a9ea4ba42d57d719e269abd086b0c'
NS = 'krasnokamen_battle'
HUSK = 'minecraft:husk'
NUMBER = r'[-+]?\d+(?:\.\d+)?(?:[eE][-+]?\d+)?'
COMBAT_PHASES = ('pack', 'pack-timeout', 'stab', 'archer', 'cavalry', 'wal')
PACK_HOLD_SECONDS = 12
SERVER_ERROR = re.compile(r'Battle error:|Unknown command|Found no elements matching|No entity was found')
OWNER_SCENES = {
    'owner-battle-pack-timeout': 'required_pack_survives_slow_download',
    'owner-battle-shutdown': 'clean_shutdown',
    'owner-battle-shutdown-order': 'shutdown_groups_queued_idle_wal',
    'owner-battle-surcoats': 'standard_composite_chest_accent',
    'owner-battle-archer': 'spent_archers_advance',
    'owner-battle-cavalry': 'rallied_cavalry_advances',
}
SURCOAT_PREIMAGE_REVISION = 'a74d19ec3ff26bbc6c7a40ff4b515a84a513dad4'
OWNER_INPUTS = (
    'SERVER_BINARY', 'HORIZON_CLIENT', 'HORIZON_CTL', 'CLIENT_ASSET_ROOT', 'RESOURCE_ROOT',
    'WORLD_SOURCE', 'VANILLA_DATA', 'HORIZON_PREIMAGE', 'ARCHER_PREIMAGE', 'CAVALRY_PREIMAGE',
    'BATTLE_STATE_DECODER', 'STOPPED_BATTLE_SOURCE', 'STOPPED_BATTLE_NOTE', 'WAL_CENSUS',
    'PACK_PREIMAGE', 'SURCOAT_PREIMAGE',
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def load_scene(path):
    scene = json.loads(path.read_text())
    require(scene.keys() == {'world_seed', 'battle_seed', 'preset', 'per_side', 'spawn', 'screen',
                             'formation', 'surcoat_flanks', 'stab_camera', 'budgets'}, 'invalid scene keys')
    require((scene['world_seed'], scene['battle_seed'], scene['preset'], scene['per_side']) ==
            (935, 42, 'field-10k', 1500), 'owner field must be seed 935 / battle seed 42 / field-10k 1500')
    scene['screen'] = runtime.validate_screen_size(scene['screen'])
    formation = scene['formation']
    require(set(formation) == {'red', 'blue'} and
            [(formation[s]['faction'], formation[s]['heading']) for s in ('red', 'blue')] ==
            [(1, 1), (2, -1)], 'invalid faction profile')
    flanks = scene['surcoat_flanks']
    require(set(flanks) == {'iron', 'holy', 'chainmail'} and
            all(f['outward'] in (-1, 1) for f in flanks.values()), 'invalid surcoat flank profile')
    camera = scene['stab_camera']
    require(camera.keys() == {'body', 'target'} and
            all(len(p) == 3 and all(math.isfinite(x) for x in p) for p in (scene['spawn'], *camera.values())) and
            all(math.isfinite(f['x']) for f in flanks.values()) and
            all(math.isfinite(f['front_z']) for f in formation.values()), 'invalid scene coordinates')
    b = scene['budgets']
    require(b.keys() == {'wall_seconds', 'grounding_server_ticks', 'stab_battle_ticks', 'archer_battle_ticks',
                         'cavalry_battle_ticks', 'wal_warmup_ticks', 'wal_measured_ticks'} and
            all(type(n) is int and 0 < n <= 2400 for n in b.values()) and
            b['stab_battle_ticks'] >= 157 and b['archer_battle_ticks'] > 90 and
            (b['wal_warmup_ticks'], b['wal_measured_ticks']) == (200, 200), 'invalid scene budgets')
    return scene


def write_json(path, value):
    temp = path.with_suffix('.tmp')
    temp.write_text(json.dumps(value, indent=2, allow_nan=False) + '\n')
    temp.replace(path)


def digest(path, algorithm='sha256'):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, algorithm).hexdigest()


def inventory(root, *, copy_source=False, check_deadline=None):
    files = {}
    for path in sorted(root.rglob('*')):
        if check_deadline is not None:
            check_deadline(1)
        require(not (path.is_symlink() and (copy_source or path.is_dir())),
                f'input tree is not self-contained: {path}')
        if path.is_file():
            files[path.relative_to(root).as_posix()] = digest(path)
        else:
            require(path.is_dir(), f'unsupported input entry: {path}')
    require(files, f'empty input directory: {root}')
    return files


def pin_path(value, name, *, directory=False):
    require(value, f'missing {name} (environment or --{name.lower().replace("_", "-")})')
    path = Path(value).resolve(strict=True)
    require(path.is_dir() if directory else path.is_file(), f'invalid {name}: {path}')
    return path


def git_pack_entries(root, timeout):
    def git(*args):
        return subprocess.check_output(['git', '-C', str(root), *args], timeout=timeout)

    prefix = git('rev-parse', '--show-prefix').decode().removesuffix('\n')
    require(prefix.endswith('assets/battle_video/'), f'{root}: expected checked-in assets/battle_video')
    entries = {}
    tree = git('ls-tree', '-r', '-z', '--full-name', PACK_REVISION, '--', 'pack.mcmeta', 'assets')
    for line in tree.split(b'\0')[:-1]:
        meta, filename = line.decode().split('\t', 1)
        mode, kind, oid = meta.split()
        require(kind == 'blob' and mode in ('100644', '100755') and filename.startswith(prefix),
                f'unsupported canonical pack entry: {line!r}')
        entries[filename.removeprefix(prefix)] = oid
    require('pack.mcmeta' in entries, f'{root}: canonical client Git object {PACK_REVISION} unavailable')
    return entries


def validate_pack(archive, entries):
    observed = {}
    with zipfile.ZipFile(archive) as pack:
        require(sorted(pack.namelist()) == sorted(entries), 'built pack does not contain exactly the published entries')
        for name, oid in entries.items():
            data = pack.read(name)
            actual = hashlib.sha1(f'blob {len(data)}\0'.encode() + data).hexdigest()
            require(actual == oid, f'pack entry differs from {PACK_REVISION}: {name}')
            observed[name] = hashlib.sha256(data).hexdigest()
        verified = {}
        for side in ('red', 'blue'):
            for base in ('iron', 'chainmail', 'holy'):
                metal = f'{NS}:holy_surcoat_base' if base == 'holy' else f'minecraft:{base}'
                cloth = f'{NS}:{side}_surcoat_tabard'
                name = f'assets/{NS}/equipment/{side}_{base}_surcoat.json'
                require(json.loads(pack.read(name)) == {'layers': {'humanoid': [
                    {'texture': metal}, {'texture': cloth}]}}, f'incorrect layer order/schema: {name}')
                verified[name] = observed[name]
        for texture in ('holy_surcoat_base', 'red_surcoat_tabard', 'blue_surcoat_tabard'):
            path = f'assets/{NS}/textures/entity/equipment/humanoid/{texture}.png'
            require(path in observed, f'missing composite layer: {path}')
    return {'git_revision': PACK_REVISION, 'sha256': digest(archive),
            'standard_receipt_zip_sha256': REFERENCE_ZIP_SHA256, 'entries_sha256': observed,
            'composite_assets_sha256': verified}


def private_env(root, display=None):
    env = {k: os.environ[k] for k in ('PATH', 'TZ') if k in os.environ}
    env.update(LC_ALL='C.UTF-8', RUST_LOG='info,wgpu_core=warn,wgpu_hal=warn')
    for key in ('HOME', 'XDG_RUNTIME_DIR', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME',
                'XDG_CACHE_HOME', 'XDG_STATE_HOME', 'HORIZON_HOME', 'HORIZON_LAUNCHER_HOME'):
        directory = root / key.lower()
        directory.mkdir(mode=0o700)
        env[key] = str(directory)
    if display is not None:
        runtime.use_weston(env, display)
        env.update(WGPU_BACKEND='vulkan',
                   HORIZON_NO_AUDIO='1', HORIZON_NO_DISCORD='1', HORIZON_TELEMETRY_URL='off',
                   HORIZON_LAUNCHER_NO_SELF_UPDATE='1')
    return env


def graceful(process, request, seconds):
    requested = process.poll() is None
    if requested:
        try:
            request()
            process.wait(timeout=seconds)
        except (OSError, ValueError, subprocess.TimeoutExpired, TimeoutError):
            runtime.stop_process(process, timeout_seconds=3)
            requested = False
    return {'pid': process.pid, 'exit': process.returncode,
            'graceful': requested and process.returncode == 0}


class Horizon:
    def __init__(self, leg, role, name, binary, display, stack):
        self.leg, self.name = leg, name
        self.root = leg.root / role
        self.game = self.root / 'game'
        self.game.mkdir(parents=True)
        (self.game / 'options.txt').write_text('onboardAccessibility:false\n')
        self.env = private_env(self.root, display)
        fd = os.open(self.env['XDG_RUNTIME_DIR'], os.O_RDONLY | os.O_DIRECTORY)
        stack.callback(os.close, fd)
        self.socket = f'/proc/{os.getpid()}/fd/{fd}/ctl.sock'
        width, height = leg.scene['screen']
        args = [str(binary), '--offscreen', '--resources', str(leg.run.resources), '--game-dir', str(self.game),
                '--control-socket', self.socket, '--width', str(width), '--height', str(height),
                '--render-distance', '8']
        log = self.root / 'horizon.log'
        with log.open('x') as out:
            self.process = subprocess.Popen(args, cwd=self.game, env=self.env, stdout=out,
                                            stderr=subprocess.STDOUT, start_new_session=True)
        self.evidence = leg.result.setdefault('clients', {})[role] = {
            'argv': args, 'pid': self.process.pid, 'cwd': str(self.game), 'log': str(log),
        }
        stack.callback(self.stop)
        runtime._wait_for_file(Path(self.socket), leg.run.remaining(100), self.process)
        self.ctl('hello')
        self.ctl('options-set', 'fov', 70)
        options = self.ctl('options-get')['options']
        self.evidence['settings'] = {k: options[k]['value'] for k in ('renderDistance', 'fov')}
        require(self.evidence['settings'] == {'renderDistance': 8, 'fov': 70}, 'unexpected Horizon settings')

    def ctl(self, *args, timeout=15, cleanup=False):
        seconds = timeout if cleanup else min(timeout, math.floor(self.leg.run.remaining(timeout + 2) - 1))
        require(seconds > 0, 'wall deadline before Horizon control request')
        argv = [str(self.leg.run.ctl), '--socket', self.socket, '--timeout', str(seconds), *map(str, args)]
        started = time.monotonic_ns()
        result = subprocess.run(argv, cwd=self.game, env=self.env, capture_output=True, text=True, timeout=seconds + 1)
        with (self.root / 'ctl.jsonl').open('a') as trace:
            print(json.dumps({'argv': argv, 'start_monotonic_ns': started, 'end_monotonic_ns': time.monotonic_ns(),
                              'exit': result.returncode, 'stdout': result.stdout, 'stderr': result.stderr}), file=trace)
        value = json.loads(result.stdout)
        require(result.returncode == 0, f'{self.name} {args}: {result.stderr or result.stdout}')
        require(isinstance(value, dict) and value.get('error') is None, f'{self.name} {args}: {value}')
        return value

    def begin_admission(self):
        mark = self.leg.console.mark()
        self.ctl('connect', f'127.0.0.1:{self.leg.port}', self.name)
        self.ctl('wait-for', 'widget', 'proceed', '--timeout', 40, timeout=45)
        runtime.horizon_renderer(self.root / 'horizon.log')
        self.evidence['required_pack_prompt'] = self.ctl('ui')
        self.ctl('click', 'proceed')
        return mark

    def finish_admission(self, mark):
        self.ctl('wait-ready', 110, timeout=115)
        if self.leg.stopped:
            # A frozen paused battle cannot process its queued watcher until a
            # world tick runs. Step exactly one non-battle tick and disclose it.
            before = self.leg.gametime()
            self.leg.cmd('tick step 1', r'Stepping 1 tick\(s\)')
            play = self.leg.wait(rf'Battle player online: {self.name} entity=\d+', mark, 25)
            after = self.leg.gametime()
            require(after - before == 1, f'watcher admission advanced {after - before} ticks')
            self.evidence['watcher_registration'] = {
                'battle_remained_paused': True, 'world_ticks': 1,
                'gametime_before': before, 'gametime_after': after,
            }
            self.leg.result['restored_frozen_game_time'] = after
        else:
            play = self.leg.wait(rf'Battle player online: {self.name} entity=\d+', mark, 25)
        observed = time.monotonic_ns()
        pack = self.leg.run.pack
        cached = [str(path.relative_to(self.root)) for path in (self.game / 'downloads').rglob('*')
                  if path.is_file() and digest(path) == self.leg.run.result['pack']['sha256']]
        require('/battle-pack.zip' in pack.requests and cached, f'{self.name}: required ZIP not downloaded')
        self.evidence['pack'] = {
            'admitted_to_play': True, 'downloaded_zip': cached, 'required': True, 'sha1': pack.sha1,
            'downloaded_sha256': self.leg.run.result['pack']['sha256'],
            'play_log': play.group(), 'play_observed_monotonic_ns': observed,
        }

    def pose(self, body, target, *, ready=False):
        dx, dy, dz = (target[0] - body[0], target[1] - (body[1] + 1.62), target[2] - body[2])
        yaw = math.degrees(math.atan2(-dx, dz))
        pitch = math.degrees(math.atan2(-dy, math.hypot(dx, dz)))
        coords = ' '.join(f'{v:.6f}' for v in (*body, yaw, pitch))
        self.leg.cmd(f'tp {self.name} {coords}', rf'Teleported {self.name}')
        if ready:
            self.ctl('wait-ready', 45, timeout=50)
        self.ctl('wait', 4)
        state = self.ctl('state')
        player = state['player']
        require(state['gamemode'] == 'spectator' and state['screen'] == 'playing' and
                math.dist(player['position'], body) < .03 and
                abs(math.remainder(player['yaw'] - yaw, 360)) < .03 and abs(player['pitch'] - pitch) < .03,
                f'{self.name}: teleport/pose not observed: {player}')
        return state

    def entities(self, radius, kind=HUSK):
        return self.ctl('entities', radius, kind)['entities']

    def shot(self, path):
        reply = self.ctl('screenshot', path)
        with path.open('rb') as picture:
            header = picture.read(24)
        size = self.leg.scene['screen']
        require(len(header) == 24 and header[:8] == b'\x89PNG\r\n\x1a\n' and header[12:16] == b'IHDR'
                and struct.unpack('>II', header[16:]) == size and (reply['width'], reply['height']) == size,
                f'invalid screenshot: {path}')
        return {'path': str(path.relative_to(self.leg.root)), 'sha256': digest(path), 'reply': reply}

    def stop(self):
        self.evidence['stop'] = graceful(self.process, lambda: self.ctl('quit', timeout=4, cleanup=True), 5)


class Leg:
    def __init__(self, run, root, world, result, stack, server, *, stopped, shutdown=None):
        self.run, self.scene, self.root, self.result = run, run.scene, root, result
        self.stopped = stopped
        root.mkdir()
        self.world = root / 'world'
        check_disk(root)
        expected = run.world_inventory(world)
        subprocess.run(['cp', '-a', '--reflink=auto', str(world), str(self.world)], check=True,
                       timeout=run.remaining(150))
        require(inventory(self.world, copy_source=True, check_deadline=run.remaining) == expected,
                f'world copy differs: {world}')
        subprocess.run(['chmod', '-R', 'u+rwX', str(self.world)], check=True, timeout=run.remaining(30))
        result['world_input'] = run.world_receipts[str(world)]
        self.port = runtime.reserve_port()
        cfg = root / 'server.toml'
        env = private_env(root)
        self.shutdown = shutdown
        if run.shutdown_load:
            from .battle_shutdown_witness import ShutdownLoad
            self.shutdown = ShutdownLoad(root)
            env['KRASNOKAMEN_TICK_HEALTH_FIFO'] = str(self.shutdown.fifo)
            stack.callback(self.shutdown.close)
        (root / 'empty-plugins').mkdir()
        quote = json.dumps
        cfg.write_text(f'''[server]
name = "Private owner battle acceptance"
view_distance = 18
simulation_distance = 12
pause_when_empty_seconds = 0
[network]
bind_address = "127.0.0.1"
port = {self.port}
[auth]
online_mode = false
[dashboard]
enabled = false
[plugins]
directory = {quote(str(root / 'empty-plugins'))}
[data]
world_dir = {quote(str(self.world))}
vanilla_data_dir = {quote(str(run.vanilla))}
seed = {self.scene['world_seed']}
checkpoint_every_ticks = 1000000
[resource_pack]
url = {quote(run.pack.url)}
sha1 = {quote(run.pack.sha1)}
required = true
''')
        argv = [str(server), '--config', str(cfg), '--start-frozen']
        result['server'] = {'argv': argv, 'cwd': str(root), 'sha256': digest(server), 'config_sha256': digest(cfg)}
        check_disk(root)
        start_server = runtime.start_server if shutdown is None else shutdown.start_server
        self.process = start_server(argv, cwd=root, env=env, stdin=subprocess.PIPE,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                    text=True, start_new_session=True)
        self.console = Console(self.process, root / 'server.log')
        stack.callback(self.stop)
        result['startup_freeze'] = self.wait('recovery simulation frozen before first tick', 0, 90).group()
        self.wait(r'Krasnokamen is listening \(edge v2\)', 0, 90)
        self.cmd('tick query', r'[Gg]ame is frozen')
        result['initial_battle_pause'] = self.cmd('battle pause', r'Battle paused tick=\d+').group()
        if stopped:
            result['restored_frozen_game_time'] = self.gametime()
        else:
            self.cmd('tick unfreeze', r'[Gg]ame is running')
        self.display = None
        self.stack = stack

    def wait(self, pattern, mark, timeout, fail=None):
        return self.console.wait(pattern, mark, timeout=self.run.remaining(timeout), fail=fail)

    def cmd(self, command, expect, seconds=15, *, allow_missing=False):
        mark = self.console.mark()
        self.console.send(command)
        return self.wait(expect, mark, seconds, None if allow_missing else SERVER_ERROR)

    def stop(self):
        if self.shutdown is not None and self.result.get('admission', {}).get('client_screen') == 'playing':
            self.shutdown.stop(self)
        else:
            self.stop_server()

    def stop_server(self):
        self.result['server']['stop'] = graceful(self.process, lambda: self.console.send('stop'), 60)
        self.console.close()

    def launch_client(self, role, name, binary):
        self.cmd(f'battle watch {name}', 'Battle watching:')
        if self.display is None:
            weston, self.display, log = runtime.start_weston(self.root / 'weston', self.scene['screen'])
            self.stack.callback(log.close)
            self.stack.callback(runtime.stop_process, weston)
            self.result['display'] = {'pid': weston.pid, 'display': self.display, 'offscreen': True}
        return Horizon(self, role, name, binary, self.display, self.stack)

    def client(self, role, name, binary):
        client = self.launch_client(role, name, binary)
        client.finish_admission(client.begin_admission())
        if self.data(name, 'playerGameType') != '3':
            self.cmd(f'gamemode spectator {name}', r'spectator|Spectator')
        client.ctl('key', 'f1', 'tap')
        return client

    def terrain(self):
        for command, expect in (('gamerule spawn_mobs false', 'false'), ('gamerule advance_time false', 'false'),
                                ('gamerule advance_weather false', 'false'), ('time set 3000', '3000'),
                                ('weather clear', 'clear')):
            self.cmd(command, expect)
        x, y, z = self.scene['spawn']
        self.cmd(f'setworldspawn {x} {y} {z}', f'Set world spawn to {x}, {y}, {z}')

    def status(self, mode='paused'):
        match = self.cmd('battle status', rf'Battle {mode} tick=(\d+)(.*)')
        return match.group(), int(match[1]), {k: int(v) for k, v in re.findall(r'(\w+)=(\d+)', match[2])}

    def roster(self):
        raw = self.cmd('battle roster', r'Battle roster: ([0-9a-f,-]+)', 30)[1].split(',')
        roster = {str(uuid.UUID(identity)) for identity in raw}
        require(len(roster) == len(raw), 'duplicate UUID in battle roster')
        (self.root / 'roster.txt').write_text('\n'.join(sorted(roster)) + '\n')
        return roster

    def stage(self, camera):
        scene = self.scene
        n = scene['per_side']
        self.result['staged'] = self.cmd(f"battle setup {scene['battle_seed']} {scene['preset']} {n}",
                                         f"Battle staged: {n} per side, seed {scene['battle_seed']}", 95).group()
        roster = self.roster()
        require(len(roster) == 2 * n + 2 * (n // 10), f'wrong staged roster size: {len(roster)}')
        status, start, counts = self.status()
        while counts['grounding'] or counts['active'] != 2 * n or counts['resident'] != 2 * n:
            camera.ctl('wait', 12)
            status, tick, counts = self.status()
            require(tick - start <= scene['budgets']['grounding_server_ticks'], f'grounding deadline: {status}')
        require((counts['side1'], counts['side2'], counts['horses'], counts['dead']) == (n, n, 2 * (n // 10), 0),
                f'wrong staged population: {status}')
        self.result['staged_census'] = status
        return roster

    def data(self, subject, key, *, optional=False):
        absent = r'|No entity was found|Found no elements matching.*' if optional else ''
        return self.cmd(f'data get entity {subject} {key}', rf'has the following entity data: (.*){absent}',
                        allow_missing=optional)[1]

    def resolve_entity(self, entity, kind=HUSK):
        x, y, z = entity['pos']
        selector = f'@e[type={kind},x={x:.5f},y={y:.5f},z={z:.5f},distance=..0.36,sort=nearest,limit=1]'
        raw = self.data(selector, 'UUID', optional=True)
        if raw is None:
            return None
        words = re.findall(r'-?\d+', raw)
        require(len(words) == 4, f'invalid UUID int array: {raw}')
        return str(uuid.UUID(bytes=struct.pack('>iiii', *map(int, words))))

    def gametime(self):
        return int(self.cmd('time query gametime', r'The time is (\d+)', 60)[1])

    def start_frozen(self, *, strict_ground=True):
        self.cmd('tick freeze', r'[Gg]ame is frozen')
        values = 'inside=0 floating=0 wet=0' if strict_ground else r'inside=\d+ floating=\d+ wet=\d+'
        self.result['start'] = self.cmd('battle start', rf'Battle started tick=\d+ ground: bodies=\d+ {values}', 45).group()
        game_time = self.gametime()
        require(self.result.get('restored_frozen_game_time', game_time) == game_time,
                'restored battle advanced before its first authorized simulation step')
        return game_time

    def step(self, camera, ticks):
        before = self.gametime()
        self.cmd(f'tick step {ticks}', rf'Stepping {ticks} tick\(s\)')
        while True:
            after = self.gametime()
            delta = (after - before) % (2**31 - 1)
            require(delta <= ticks, f'game clock ran past frozen step: {before} → {after} for {ticks} ticks')
            if delta == ticks:
                return after
            camera.ctl('wait', min(10, ticks - delta))


def chest_pixels(path, side):
    from PIL import Image

    # The center ray is the UUID-matched chest. Sample a narrow torso strip
    # below it; do not count the helmet, weapon tip or background colors.
    with Image.open(path) as source:
        w, h = source.size
        box = (w // 2 - round(h * 30 / 1080), h // 2 - round(h * 5 / 1080),
               w // 2 + round(h * 30 / 1080), h // 2 + round(h * 52 / 1080))
        crop = source.crop(box).convert('RGB')
    accent = neutral = 0
    for y in range(crop.height):
        for x in range(crop.width):
            r, g, b = crop.getpixel((x, y))
            if side == 'red':
                accent += r - max(g, b) > 23 and r > 1.36 * g and r > 1.32 * b
            else:
                accent += b - max(r, g) > 18 and b > 1.29 * r and b > 1.30 * g
            neutral += min(r, g, b) >= 35 and max(r, g, b) - min(r, g, b) <= 26
    area = crop.width * crop.height
    return {'box': box, 'faction_fraction': accent / area, 'neutral_fraction': neutral / area}


def capture_surcoats(leg, camera, roster, *, visual=False, historical=False):
    captures = leg.result['pairs'] = {}
    if visual:
        leg.result['chest_pixel_rule'] = {
            'composite_min_faction_fraction': {'front': .075, 'rear': .40},
            'legacy_max_faction_fraction': .035, 'legacy_min_rear_neutral_fraction': .45,
        }
    for side, row in leg.scene['formation'].items():
        faction, z, heading = row['faction'], row['front_z'], row['heading']
        for base, flank in leg.scene['surcoat_flanks'].items():
            key = f'{side}-{base}'
            x, outward = flank['x'] + .7 * (faction - 1), flank['outward']
            camera.pose((x + outward * 4, 105, z - heading * 7), (x, 91, z), ready=True)
            nearby = camera.entities(52)
            picks = [e for e in nearby if not e['baby'] and e['health'] > 0 and
                     abs(e['pos'][0] - x) < 6 and abs(e['pos'][2] - z) < 26]
            picks.sort(key=lambda e: (round(-outward * e['pos'][0], 1), abs(e['pos'][2] - z)))
            write_json(leg.root / f'{key}-nearby.json', picks)
            asset = f'{NS}:{side}_{base}_surcoat'
            for entity in picks[:48]:
                identity = leg.resolve_entity(entity)
                if identity not in roster:
                    continue
                chest = leg.data(identity, 'equipment.chest', optional=True)
                old_asset = f'{NS}:holy' if base == 'holy' else f'minecraft:{base}'
                legacy = (visual and chest is not None and '"minecraft:custom_data"' in chest and
                          f'"{NS}:surcoat"' in chest and f'"{NS}:{side}_surcoat"' in chest and
                          f'asset_id: "{old_asset}"' in chest)
                if not legacy and (historical or chest is None or f'"{asset}"' not in chest):
                    continue
                carrier = 'chainmail' if base == 'chainmail' else 'iron'
                standard = re.search(rf'"minecraft:equippable":\s*\{{[^}}]*asset_id: "{asset}"[^}}]*slot: "chest"', chest)
                require((legacy or standard and 'custom_data' not in chest) and
                        re.search(rf'\bcount: 1\b.*\bid: "minecraft:{carrier}_chestplate"', chest),
                        f'{identity}: unexpected chest stack: {chest}')
                require(int(leg.data(identity, '"krasnokamen:Faction"')) == faction, f'{identity}: faction mismatch')
                pos = tuple(map(float, re.findall(NUMBER, leg.data(identity, 'Pos'))))
                require(math.dist(pos, entity['pos']) < .12, f'{identity}: server/client position mismatch')
                yaw, pitch = map(float, re.findall(NUMBER, leg.data(identity, 'Rotation')))
                angle = math.radians(yaw)
                forward = (-math.sin(angle), math.cos(angle))
                ex, ey, ez = pos
                target = (ex, ey + 1.25, ez)
                for lateral, height, length in ((1.4, 1.02, 2.45), (1.65, .55, 2.6), (2.10, .64, 2.24), (1.75, .12, 2.45)):
                    views = {}
                    for label, sign in (('front', 1), ('rear', -1)):
                        body = (ex + outward * lateral + sign * forward[0] * length, ey + height,
                                ez + sign * forward[1] * length)
                        state = camera.pose(body, target)
                        ray = state['looking_at']
                        if ray['kind'] != 'entity' or ray['entity']['id'] != entity['id']:
                            break
                        views[label] = {'pose': state['player'], 'ray': ray,
                                        **camera.shot(leg.root / f'{key}-{label}.png')}
                        if visual:
                            views[label]['pixels'] = chest_pixels(leg.root / f'{key}-{label}.png', side)
                    if len(views) == 2:
                        pair = {'uuid': identity, 'entity_id': entity['id'], 'faction': faction,
                                'position': pos, 'rotation': [yaw, pitch], 'chest': chest, 'views': views}
                        if visual:
                            front, rear = (views[label]['pixels'] for label in ('front', 'rear'))
                            samples = leg.result.setdefault('pixel_samples', [])
                            samples.append({'case': key, 'uuid': identity, 'legacy': bool(legacy),
                                            'front': front, 'rear': rear})
                            if legacy:
                                # The rear must actually show the armor, not an occluding shield.
                                if (max(front['faction_fraction'], rear['faction_fraction']) <= .035 and
                                        rear['neutral_fraction'] >= .45):
                                    leg.result['legacy_no_accent'] = {'case': key, **pair}
                                    return False
                                continue
                            if front['faction_fraction'] < .075 or rear['faction_fraction'] < .40:
                                continue
                        captures[key] = pair
                        write_json(leg.root / 'evidence.json', leg.result)
                        break
                if key in captures:
                    break
    require(len(captures) == 6 and len({pair['uuid'] for pair in captures.values()}) == 6,
            f'expected six distinct matched actual roster UUIDs; captured {sorted(captures)}')
    return True


def check_disk(root):
    available = shutil.disk_usage(root).free
    require(available >= 80 * 1024**3, f'not enough free space for {root}: {available} bytes (<80 GiB)')


class Run:
    def __init__(self, args, scene, *, server_pin=None, timeout=None, shutdown_load=False, named_stop=False):
        self.args, self.scene = args, scene
        self.shutdown_load = shutdown_load
        self.named_stop = named_stop
        self.out = args.output.resolve()
        self.out.mkdir(parents=True, exist_ok=False)
        budget = scene['budgets']['wall_seconds']
        self.deadline = time.monotonic() + (budget if timeout is None else min(budget, timeout))
        self.server_pin = server_pin
        self.result = {'status': 'incomplete', 'scene': scene, 'scope': 'private offscreen owner-route evidence; no FPS claim',
                       'phases': {}, 'inputs': {}}
        self.worlds, self.world_receipts = {}, {}
        self.assertions = self.result['assertions'] = {}

    def assertion(self, name, passed, detail):
        self.assertions[name] = bool(passed)
        if not passed:
            raise ValueError(f'assertion failed: {name}: {detail}')

    def remaining(self, cap):
        seconds = min(cap, self.deadline - time.monotonic())
        if seconds <= 0:
            raise TimeoutError('owner battle wall deadline exceeded')
        return seconds

    def files(self, label, path, **kwargs):
        name = label.lower().replace('_', '-') + '.sha256.json'
        write_json(self.out / name, inventory(path, check_deadline=self.remaining, **kwargs))
        return {'path': str(path), 'inventory': name, 'inventory_sha256': digest(self.out / name)}

    def world_inventory(self, path):
        key = str(path)
        if key not in self.worlds:
            label = f'world-source-{len(self.worlds)}'
            receipt = self.files(label, path, copy_source=True)
            self.world_receipts[key] = self.result['inputs'][label] = receipt
            self.worlds[key] = json.loads((self.out / receipt['inventory']).read_text())
        return self.worlds[key]

    def binary(self, label):
        if label not in self.result['inputs']:
            path = pin_path(getattr(self.args, label.lower()), label)
            pin = self.pins.get(label, {})
            require(os.access(path, os.X_OK), f'{path}: not executable')
            sha = digest(path)
            require(pin.get('sha256') == sha and re.fullmatch(r'[0-9a-f]{64}', pin.get('source_sha256', ''))
                    and re.fullmatch(r'[0-9a-f]{40}', pin.get('revision', '')),
                    f'{label}: binary SHA-256/build-source identity not present or mismatched in --build-pins')
            self.result['inputs'][label] = {**pin, 'path': str(path)}
        return Path(self.result['inputs'][label]['path'])

    def prepare(self, stack):
        check_disk(self.out)
        args = self.args
        inputs = self.result['inputs']
        pins = pin_path(args.build_pins, 'BUILD_PINS')
        self.pins = json.loads(pins.read_text())
        if self.server_pin is not None:
            self.pins['SERVER_BINARY'] = self.server_pin
        inputs['build-pins'] = {'path': str(pins), 'sha256': digest(pins)}
        self.server = self.binary('SERVER_BINARY')
        self.client = self.binary('HORIZON_CLIENT')
        self.ctl = self.binary('HORIZON_CTL')
        tools = [pin_path(shutil.which(name), name) for name in runtime.WESTON_TOOLS]
        for executable in (*tools, Path(sys.executable).resolve(strict=True)):
            inputs[executable.name] = {'path': str(executable), 'sha256': digest(executable)}
        self.resources = pin_path(args.resource_root, 'RESOURCE_ROOT', directory=True)
        self.vanilla = pin_path(args.vanilla_data, 'VANILLA_DATA', directory=True)
        self.world = pin_path(args.world_source, 'WORLD_SOURCE', directory=True)
        for label, path in (('resource-root', self.resources), ('vanilla-data', self.vanilla)):
            inputs[label] = self.files(label, path)
        assets = pin_path(args.client_asset_root, 'CLIENT_ASSET_ROOT', directory=True)
        entries = git_pack_entries(assets, self.remaining(15))
        actual = {p.relative_to(assets).as_posix() for p in (assets / 'assets').rglob('*') if p.is_file()}
        require(actual | {'pack.mcmeta'} == entries.keys(), 'untracked/missing files in canonical pack source')
        self.pack = BattlePackServer(assets, self.out)
        stack.callback(self.pack.close)
        self.result['pack'] = {'source': str(assets), 'url': self.pack.url, 'sha1': self.pack.sha1,
                               'required': True, **validate_pack(self.out / 'battle-pack.zip', entries)}
        for file in (Path(__file__), Path(__file__).with_name('battle_owner_witness.py'), Path(args.scene),
                     Path(runtime.__file__), Path(sys.modules[Console.__module__].__file__),
                     Path(sys.modules[BattlePackServer.__module__].__file__)):
            inputs[file.name] = {'path': str(file.resolve()), 'sha256': digest(file)}

    @contextmanager
    def leg(self, name, *, stopped_world=None, server=None, shutdown=None):
        root = self.out / name
        leg_result = self.result['phases'][name] = {}
        try:
            with ExitStack() as stack:
                leg = Leg(self, root, stopped_world or self.world, leg_result, stack, server or self.server,
                          stopped=stopped_world is not None, shutdown=shutdown)
                yield leg
            self.stop_assertions(name, leg_result, root)
        finally:
            if root.is_dir():
                write_json(root / 'evidence.json', leg_result)

    def stop_assertions(self, name, leg_result, root):
        server_clean = leg_result['server']['stop']['graceful']
        clients_clean = all(c['stop']['graceful'] for c in leg_result.get('clients', {}).values())
        if not self.named_stop:
            require(server_clean, f'{name}: server did not stop cleanly')
            require(clients_clean, f'{name}: Horizon did not stop cleanly')
            return
        admission = leg_result.get('admission', {})
        admitted = (admission.get('admitted_to_play') is True and
                    admission.get('client_screen') == 'playing')
        self.assertion('required_pack_survives_slow_download', admitted,
                       f'{name}: no successful Play admission after the complete held pack response')
        if self.shutdown_load:
            from .battle_shutdown_witness import GOAL
            pressure = json.loads((root / 'io-pressure.json').read_text())
            before = pressure.get('before_console_stop') or {}
            observed = (pressure['same_device'] and pressure['goal_pending_ticks'] == GOAL and
                        before.get('pending', 0) >= GOAL and
                        pressure['all_workers_joined'] and pressure['scratch_removed'] and
                        all(worker['error'] is None for worker in pressure['workers']))
            self.assertion('shutdown_backlog_observed', observed,
                           f'{name}: invalid same-device backlog/load witness: {pressure}')
        self.assertion('clean_shutdown', server_clean and clients_clean,
                       f'{name}: server_clean={server_clean}, clients_clean={clients_clean}')

    def pack_phase(self):
        with self.leg('pack') as leg:
            leg.terrain()
            camera = leg.client('candidate', 'CamSpec', self.client)
            capture_surcoats(leg, camera, leg.stage(camera))
        return {'status': 'captured_pending_pixel_review', 'pairs': 6}

    def delayed_pack_leg(self, name, server, *, expect_timeout=False, detect_timeout=False):
        with self.leg(name, server=server) as leg:
            leg.terrain()
            client = leg.launch_client('horizon', 'CamSpec', self.client)
            with self.pack.delay_next_get(PACK_HOLD_SECONDS) as held:
                try:
                    mark = client.begin_admission()
                    play_pattern = r'Battle player online: CamSpec entity=\d+'
                    timeout_pattern = r'read timed out in Configuration\b'
                    if detect_timeout:
                        event = leg.wait(rf'(?P<pack_timeout>{timeout_pattern})|(?:{play_pattern})', mark, 60)
                        timed_out = event.group('pack_timeout') is not None
                    else:
                        timed_out = expect_timeout
                        if timed_out:
                            event = leg.wait(r'read timed out in Configuration\b', mark, 30)
                    if timed_out:
                        observed = time.monotonic_ns()
                        leg.result['admission'] = {'admitted_to_play': False, 'timeout_log': event.group(),
                                                   'timeout_observed_monotonic_ns': observed}
                    else:
                        client.finish_admission(mark)
                        screen = client.ctl('state')['screen']
                        require(screen == 'playing', 'Horizon did not enter Play')
                        leg.result['admission'] = {**client.evidence['pack'], 'client_screen': screen}

                    response = held.wait(self.remaining(20))
                    require(response['exact_gets'] == 1 and response['response_status'] == 200 and
                            response['observed_delay_seconds'] >= PACK_HOLD_SECONDS,
                            f'expected one real GET held for at least {PACK_HOLD_SECONDS} s: {response}')
                    if timed_out:
                        require(response['request_received_monotonic_ns'] < observed <
                                response['response_started_monotonic_ns'] and
                                leg.console.count(play_pattern, mark) == 0,
                                'preimage did not time out during the held GET without entering Play')
                    else:
                        require(response['response_bytes_written'] == (self.out / 'battle-pack.zip').stat().st_size and
                                not response['error'] and response['response_finished_monotonic_ns'] <=
                                leg.result['admission']['play_observed_monotonic_ns'],
                                'candidate did not enter Play after a complete held canonical ZIP response')
                finally:
                    leg.result['held_http'] = {**held.evidence(), 'canonical_zip_sha256': self.result['pack']['sha256']}
        return leg.result['held_http']['observed_delay_seconds'], not timed_out

    def pack_timeout_phase(self, control):
        observed, _ = self.delayed_pack_leg('pack-timeout', self.server)
        result = {'status': 'passed', 'requested_delay_seconds': PACK_HOLD_SECONDS,
                  'observed_delay_seconds': observed, 'preimage': 'not supplied'}
        if control is not None:
            elapsed, _ = self.delayed_pack_leg('pack-timeout-preimage', control, expect_timeout=True)
            result['preimage'] = {'timed_out_while_get_held': True, 'observed_delay_seconds': elapsed}
        return result

    def surcoat_scene(self, assertion):
        with self.leg('surcoats') as leg:
            leg.terrain()
            camera = leg.client('horizon', 'CamSpec', self.client)
            standard = capture_surcoats(leg, camera, leg.stage(camera), visual=True)
        if not standard:
            self.assertion(assertion, False, 'legacy custom_data chest has no faction accent on matched PNGs')

        control = pin_path(self.args.surcoat_preimage, 'SURCOAT_PREIMAGE')
        manifest = control.with_name('manifest.json')
        pin = json.loads(manifest.read_text())
        require(pin.get('head') == SURCOAT_PREIMAGE_REVISION and pin.get('dirty') is False and
                pin.get('repo') == 'core' and pin.get('kind') == 'server' and
                Path(pin['binary']).resolve() == control and os.access(control, os.X_OK) and
                pin.get('binary_sha256') == digest(control) != self.result['inputs']['SERVER_BINARY']['sha256'],
                'SURCOAT_PREIMAGE must have a clean, distinct a74d19ec3 server manifest and matching binary')
        self.result['inputs']['SURCOAT_PREIMAGE'] = {
            'path': str(control), 'sha256': pin['binary_sha256'], 'revision': pin['head'], 'manifest': str(manifest),
        }
        with self.leg('surcoats-a74-control', server=control) as leg:
            leg.terrain()
            camera = leg.client('horizon', 'CamSpec', self.client)
            legacy_missing = not capture_surcoats(leg, camera, leg.stage(camera), visual=True, historical=True)
        require(legacy_missing, 'historical server did not reproduce the private chest path without an accent')
        control_receipt = {
            'status': 'failed',
            'assertions': {assertion: False},
            'error': f'assertion failed: {assertion}: legacy custom_data chest has no faction accent',
            'tree': {'head': pin['head'], 'dirty': pin['dirty']},
            'server_binary': self.result['inputs']['SURCOAT_PREIMAGE'],
            'client_binary': self.result['inputs']['HORIZON_CLIENT'],
            'pack_sha256': self.result['pack']['sha256'], 'evidence': 'evidence.json',
        }
        write_json(leg.root / 'result.json', control_receipt)
        self.assertion(assertion, True, None)
        return {'status': 'passed', 'pairs': 6, 'visual_control': str(leg.root / 'result.json')}


def preflight_scene(ctx):
    require(os.environ.get('OWNER_BATTLE_GO') == '1', 'owner battle scene requires Main GO (OWNER_BATTLE_GO=1)')
    require(ctx.client == 'native' and ctx.windowed and ctx.plugins_dir is None,
            'owner battle scene requires --client native --windowed and uses no plugins')
    for name in runtime.WESTON_TOOLS:
        require(shutil.which(name), f'{name} is missing for the private offscreen Horizon client')
    check_disk(ctx.artifact_dir)
    return frozenset({'weston'})


def run_scene(ctx):
    """Run the registered assertion on the exact ledger-selected server, never on an old substitute."""
    from . import battle_owner_witness as witness, profiles, regressions

    name = ctx.scenario_id
    assertion = OWNER_SCENES[name]
    server = regressions._release_server(ctx, profiles)
    registered = ctx.client_evidence['regressions_server']
    manifest = json.loads(Path(registered['manifest']).read_text())
    pin = {'sha256': registered['sha256'], 'revision': registered['tree']['head'],
           'source_sha256': manifest['inputs_sha256'], 'manifest': registered['manifest']}
    ctx.client_evidence.update(server_binary_path=str(server), server_binary_sha256=pin['sha256'])
    args = SimpleNamespace(**{item.lower(): os.environ.get(item) for item in OWNER_INPUTS},
                           output=ctx.artifact_dir / 'owner-battle', scene=SCENE,
                           build_pins=os.environ.get('BUILD_PINS'))
    args.server_binary = str(server)
    run = Run(args, load_scene(SCENE), server_pin=pin, timeout=ctx.timeout_seconds,
              shutdown_load=name == 'owner-battle-shutdown',
              named_stop=name in ('owner-battle-pack-timeout', 'owner-battle-shutdown'))
    receipt = run.out / 'result.json'
    report = {'id': name, 'assertions': run.assertions, 'evidence': str(receipt)}
    ctx.failure_scenario = report
    run.result.update(scenario_id=name, tree=registered['tree'])
    try:
        with ExitStack() as stack:
            run.prepare(stack)
            actual = run.result['inputs']['HORIZON_CLIENT']
            ctx.client_binary = {**actual, 'head': actual['revision'], 'engine': 'Horizon'}
            ctx.client_evidence.update(binary_path=actual['path'], binary_sha256=actual['sha256'])
            if name == 'owner-battle-shutdown-order':
                from .battle_shutdown_order import execute
                evidence = execute(run, stack)
                run.assertion(assertion, evidence['grouped'], evidence)
                verdict = {'status': 'passed', 'wal_order': evidence}
            elif name in ('owner-battle-pack-timeout', 'owner-battle-shutdown'):
                elapsed, _ = run.delayed_pack_leg('pack-timeout', run.server, detect_timeout=True)
                verdict = {'status': 'passed', 'observed_delay_seconds': elapsed}
            elif name == 'owner-battle-surcoats':
                verdict = run.surcoat_scene(assertion)
            elif name == 'owner-battle-archer':
                verdict = witness.archer(run, assertion=assertion)
            else:
                verdict = witness.cavalry(run, assertion=assertion)
        run.result['status'] = 'passed'
        report.update(verdict)
        return {'scenario': report}
    except Exception as exc:
        run.result.update(status='failed', error=str(exc))
        raise
    finally:
        for phase, leg in run.result['phases'].items():
            if 'server' in leg:
                processes = [(leg['server'], run.out / phase / 'server.log')]
                processes.extend((client, Path(client['log'])) for client in leg.get('clients', {}).values())
                for record, log in processes:
                    ctx.commands.append(record['argv'])
                    ctx.cwds.append(record['cwd'])
                    ctx.exits.append(record.get('stop', {}).get('exit'))
                    ctx.logs.append(str(log))
        write_json(receipt, run.result)


def env_arg(parser, name, help=None):
    parser.add_argument('--' + name.lower().replace('_', '-'), default=os.environ.get(name), help=help)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--scene', type=Path, default=SCENE)
    commands = parser.add_subparsers(dest='action', required=True)
    commands.add_parser('validate', help='validate scene schema only; no build, copy, or launch')
    go = commands.add_parser('run', help='run selected isolated phases; requires Main GO and >=80 GiB free')
    go.add_argument('--go', action='store_true', help='acknowledge Main GO; there is no automatic launch')
    go.add_argument('--output', type=Path, required=True, help='new retained receipt directory')
    go.add_argument('--phase', choices=COMBAT_PHASES, action='append', help='repeat to select phases; default all')
    for name in OWNER_INPUTS:
        env_arg(go, name)
    env_arg(go, 'BUILD_PINS', 'JSON by executable env name: sha256, source_sha256, revision; '
            'controls also reversal_sha256 and preimage_of_sha256 (the candidate executable SHA-256)')
    args = parser.parse_args()
    scene = load_scene(args.scene)
    if args.action == 'validate':
        print(f'Valid owner battle scene: {args.scene}')
        return 0
    if not args.go:
        parser.error('run requires --go after Main authorization')
    from . import battle_owner_witness as witness

    run = Run(args, scene)
    selected = args.phase or COMBAT_PHASES
    run.result['selected'] = list(dict.fromkeys(selected))
    steps = {'pack': run.pack_phase,
             'pack-timeout': lambda: run.pack_timeout_phase(
                 witness.preimage(run, 'PACK_PREIMAGE', run.server) if args.pack_preimage else None),
             'stab': lambda: witness.stab(run), 'archer': lambda: witness.archer(run),
             'cavalry': lambda: witness.cavalry(run), 'wal': lambda: witness.wal(run)}
    try:
        with ExitStack() as stack:
            run.prepare(stack)
            for phase in run.result['selected']:
                try:
                    state = steps[phase]()
                except (OSError, ValueError, KeyError, RuntimeError, struct.error, zipfile.BadZipFile,
                        subprocess.SubprocessError) as exc:
                    state = {'status': 'failed', 'error': str(exc)}
                run.result.setdefault('verdicts', {})[phase] = state
                print(f'{phase}: {state["status"]}' + (f' — {state["error"]}' if 'error' in state else ''), flush=True)
                write_json(run.out / 'result.json', run.result)
        confirmed = {'passed', 'captured_pending_pixel_review'}
        run.result['status'] = ('evidence_collected' if all(v['status'] in confirmed for v in run.result['verdicts'].values())
                                else 'incomplete')
        return 0 if run.result['status'] == 'evidence_collected' else 1
    except BaseException as exc:
        run.result['error'] = repr(exc)
        raise
    finally:
        write_json(run.out / 'result.json', run.result)


if __name__ == '__main__':
    def interrupted(signum, _frame):
        # Keep cleanup bounded but let it run on the first stop request.
        signal.signal(signum, signal.SIG_IGN)
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, interrupted)
    signal.signal(signal.SIGINT, interrupted)
    sys.exit(main())
