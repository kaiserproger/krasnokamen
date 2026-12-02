"""Bind retained client QA screenshots, input captures and server events to one packaged run."""
from datetime import datetime
import hashlib
from io import BytesIO
import json
from pathlib import Path
import re
from zipfile import ZipFile, BadZipFile

_REQUIRED_GATES = {'title', 'join_local_and_enter_play', 'clean_disconnect'}
_LOG_GATES = {'walk', 'break', 'place', 'keepalive'}
_CONNECTION = re.compile(
    r'(?P<at>\S+) +(?:INFO|WARN) mc_edge::server::connection: (?P<event>login admitted|connection closed) '
    r'peer=\S+ connection=(?P<connection>\d+) (?:stage="(?P<stage>[^"]+)" )?name=(?P<name>\S+) (?P<details>.+)')


def _sessions(text):
    admissions = {}
    for line in text.splitlines():
        event = _CONNECTION.fullmatch(line)
        if not event:
            continue
        key = (int(event['connection']), event['name'])
        at = datetime.fromisoformat(event['at'])
        if event['event'] == 'login admitted':
            admissions[key] = at
        elif key in admissions:
            joined = admissions.pop(key)
            if event['stage'] == 'play-read' and event['details'] == 'error=connection closed (EOF)' and at > joined:
                yield (*key, joined, at)


def _actions(text):
    for line in text.splitlines():
        record = json.loads(line)
        request, response = record.get('request'), record.get('response')
        if not request or not response or response.get('ok') is not True or request['id'] != response['id']:
            continue
        started, finished = (datetime.fromisoformat(record[key]) for key in ('started', 'finished'))
        if finished >= started:
            yield started, finished, request, response


def _executable_path(command, name):
    for quoted, word in re.findall(r'"([^"]+)"|(\S+)', command):
        token = quoted or word
        if re.split(r'[/\\]', token)[-1].casefold() == name.casefold() and ('/' in token or '\\' in token):
            return token.casefold() if '\\' in token else token
    return None


def _validate_png(raw, path):
    from PIL import Image

    try:
        with Image.open(BytesIO(raw), formats=('PNG',)) as image:
            image.verify()
        with Image.open(BytesIO(raw), formats=('PNG',)) as image:
            image.load()
    except (OSError, SyntaxError, ValueError) as error:
        raise ValueError(f'invalid captured PNG {path}: {error}') from error


def _inputs(text, command, connections):
    for line in text.splitlines():
        for entry in json.loads(line)['Tick']['inputs']:
            event = entry.get('Input', {}).get(command)
            if event and event['connection'] in connections:
                yield event


def verify(base, receipt, binary):
    """Return measured session and artifact identities; never infer Play from a screenshot filename."""
    runtime, candidate = receipt['runtime'], receipt['candidate']
    gates = runtime['gates']
    if not _REQUIRED_GATES <= gates.keys():
        raise ValueError('runtime must record title, local Play and clean disconnect gates')
    action_path = base / 'actions.jsonl'
    action_bytes = action_path.read_bytes()
    actions = list(_actions(action_bytes.decode()))
    digests = {str(action_path): hashlib.sha256(action_bytes).hexdigest()}
    captures = {Path(response['path']).resolve(): finished
                for _, finished, request, response in actions if request['cmd'] == 'shot' and 'path' in response}

    def read(rel):
        path = (base / rel).resolve()
        raw = path.read_bytes()
        digests[str(path)] = hashlib.sha256(raw).hexdigest()
        return raw

    def capture(rel):
        path = (base / rel).resolve()
        _validate_png(read(rel), path)
        if path not in captures:
            raise ValueError(f'PNG was not captured by the runtime action log: {path}')
        return captures[path]

    shots = {}
    for name, gate in gates.items():
        paths = list(gate.get('screenshots', []))
        if 'screenshot' in gate:
            paths.append(gate['screenshot'])
        if gate['result'] != 'pass' or (not paths and name not in _LOG_GATES):
            raise ValueError(f'runtime gate {name!r} did not pass with captured evidence')
        shots[name] = [capture(path) for path in paths]
    admitted = list(_sessions(read(runtime['server_admit']).decode()))
    clicks = [end for _, end, req, _ in actions if req['cmd'] in ('click', 'key')]
    for session in sorted(admitted, key=lambda session: session[2], reverse=True):
        connection, player, joined, left = session
        if (any(joined <= at < left for at in shots['join_local_and_enter_play'])
                and any(at < joined for at in shots['title'])
                and any(left <= at for at in shots['clean_disconnect'])
                and any(0 <= (left - at).total_seconds() <= 5 for at in clicks)):
            break
    else:
        raise ValueError('server log and action capture do not show a matching Play session and clean disconnect')

    hash_at = capture(receipt['build']['extracted_hash_evidence'])
    commands = [(end, req['text']) for _, end, req, _ in actions if req['cmd'] == 'type' and 'text' in req]
    hashed = {path for end, text in commands if end <= hash_at and 'sha256' in text.casefold()
              if (path := _executable_path(text, binary.name))}
    if not any(hash_at < end < joined and _executable_path(text, binary.name) in hashed
               and re.search(rf'(?<![\w-]){re.escape(player)}(?![\w-])', text, re.I) for end, text in commands):
        raise ValueError('runtime action log does not launch the extracted, hash-checked client as the admitted player')
    package = (base / candidate['package']).resolve()
    try:
        with package.open('rb') as stream:
            package_sha = hashlib.file_digest(stream, 'sha256').hexdigest()
            if package_sha != candidate['package_sha256']:
                raise ValueError('runtime package SHA-256 differs from its receipt')
            with ZipFile(stream) as archive:
                member, = [info for info in archive.infolist() if Path(info.filename).name == binary.name]
                with archive.open(member) as executable:
                    if hashlib.file_digest(executable, 'sha256').hexdigest() != candidate['client_exe_sha256']:
                        raise ValueError('packaged client does not match the runtime pin')
    except BadZipFile as error:
        raise ValueError(f'invalid client package {package}: {error}') from error
    digests[str(package)] = package_sha

    connections = {conn for conn, name, _, _ in admitted if name == player}
    if 'walk' in gates:
        positions = {}
        for event in _inputs(read(gates['walk']['evidence']).decode(), 'Move', connections):
            positions.setdefault(event['connection'], set()).add(tuple(event['position']))
        if not any(len(seen) >= 2 for seen in positions.values()):
            raise ValueError('runtime walk gate lacks position changes from the admitted player')
    if 'break' in gates and not any(event['action'] == 'Finish' for event in
                                   _inputs(read(gates['break']['evidence']).decode(), 'Dig', connections)):
        raise ValueError('runtime break gate lacks a Dig Finish from the admitted player')
    if 'place' in gates and (not any(_inputs(read(gates['place']['evidence']).decode(), 'UseItemOn', {connection}))
                             or read(gates['place']['rcon']).strip() != b'Test passed'):
        raise ValueError('runtime place gate lacks UseItemOn or server block confirmation')
    if 'keepalive' in gates:
        server = read(gates['keepalive']['evidence']).decode()
        if session not in _sessions(server):
            raise ValueError('keepalive server log does not contain the captured Play session')
    return {'gates': sorted(gates), 'connection': connection, 'joined': joined.isoformat(),
            'disconnected': left.isoformat(), 'duration_seconds': (left - joined).total_seconds(),
            'artifacts': digests}
