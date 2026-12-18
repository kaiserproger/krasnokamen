"""Two ordinary Java players: Tab, bodies, and the view after a nearby respawn."""
from __future__ import annotations

from contextlib import ExitStack, contextmanager
import json
import math
import os
from pathlib import Path
import re
import struct
import subprocess
import time
from uuid import UUID
from zipfile import ZipFile

from .. import java_clients, runtime
from ..profiles import ProfileContext, _server_binary
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_matrix import PORT_RANGE
from .java_sprint_swim import _weston_env
from .light_wire import LightWireProxy, Reader
from .probe_steps import ObservationDeadlineExpired, ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .scene_shot_client import capture_java, java_options, wait_play

SCENARIO = "java-player-pair"
JOIN_ASSERTION = "both_join_orders_list_and_draw_one_moving_peer"
RESPAWN_ASSERTION = "same_place_respawn_keeps_terrain_mobs_and_lighting_like_rejoin"
NAMES = ("JMatrix00", "JMatrix01")
SIZES = ((960, 540), (1024, 540))  # unique Xwayland windows, identical projection scale
Z = (165.5, 169.5)
PIG_X = (164.5, 172.5)
TORCH = (170, 144, 171)
CHUNK = [10, 10]  # deliberately not the new Java chunk cache's default center
TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block",
         "minecraft_read_block", "minecraft_list_entities", "minecraft_look", "minecraft_wait_ticks",
         "minecraft_press_inputs", "minecraft_screenshot", "minecraft_disconnect", "minecraft_connect",
         "minecraft_wait_for_play", "minecraft_respawn"}


def _player_info(reader):
    # 26.3 ClientboundPlayerInfoUpdatePacket.entryCodec: one fixed action set,
    # then the selected fields in enum order for EACH profile, not just the first.
    actions = reader.take(1)[0]
    rows = []
    for _ in range(reader.varint()):
        row = {"uuid": str(UUID(bytes=reader.take(16)))}
        if actions & 1:
            row["name"] = reader.byte_array().decode()
            for _ in range(reader.varint()):
                reader.byte_array()
                reader.byte_array()
                if reader.take(1)[0]:
                    reader.byte_array()
        if actions & 2 and reader.take(1)[0]:
            raise ValueError("unexpected signed chat session in the offline player pair")
        if actions & 4:
            row["mode"] = reader.varint()
        if actions & 8:
            row["listed"] = bool(reader.take(1)[0])
        if actions & 16:
            reader.varint()
        if actions & 32 and reader.take(1)[0]:
            reader.skip_nbt()
        if actions & 64:
            reader.varint()
        if actions & 128:
            reader.take(1)
        rows.append(row)
    if reader.offset != len(reader.data):
        raise ValueError("trailing bytes in 26.3 player info")
    return rows


def _observer(content):
    catalog = json.loads((content / "reports/packets.json").read_bytes())["play"]["clientbound"]
    kinds = {catalog["minecraft:" + name]["protocol_id"]: name for name in (
        "login", "player_info_update", "player_info_remove", "add_entity", "set_entity_data",
        "remove_entities", "respawn", "set_chunk_cache_center", "move_entity_pos",
        "move_entity_pos_rot", "entity_position_sync", "teleport_entity")}

    def receive(wire, phase, ident, raw):
        if phase != "play" or (kind := kinds.get(ident)) is None:
            return
        reader = Reader(raw)
        event = {"index": len(wire.events), "kind": kind, "ns": time.monotonic_ns()}
        if kind == "login":
            event["player"] = reader.int32()
        elif kind == "player_info_update":
            event["entries"] = _player_info(reader)
        elif kind == "player_info_remove":
            event["removed"] = [str(UUID(bytes=reader.take(16))) for _ in range(reader.varint())]
        elif kind == "remove_entities":
            event["removed"] = [reader.varint() for _ in range(reader.varint())]
        elif kind == "set_chunk_cache_center":
            event["chunk"] = [reader.varint(), reader.varint()]
        elif kind == "add_entity":
            event.update(entity=reader.varint(), uuid=str(UUID(bytes=reader.take(16))),
                         type_id=reader.varint(), position=struct.unpack(">ddd", reader.take(24)))
        elif kind != "respawn":
            event.update(entity=reader.varint(), payload=raw.hex())
        # LightWireProxy appends decoded full chunks, light updates and forgets
        # to this same per-connection sequence, under the same lock, before delivery.
        wire.events.append(event)
    return receive


def _lifecycle(events, peer, start):
    profiles, listed, spawns, premature = {}, set(), [], []
    order = {}
    center = None
    for event in events:
        kind = event["kind"]
        if kind == "player_info_update":
            for row in event["entries"]:
                uid = row["uuid"]
                if "name" in row:
                    profiles.setdefault(uid, row["name"])
                if uid in profiles and "listed" in row:
                    (listed.add if row["listed"] else listed.discard)(uid)
        elif kind == "player_info_remove":
            for uid in event["removed"]:
                profiles.pop(uid, None)
                listed.discard(uid)
        elif kind == "add_entity" and event["uuid"] == peer["entity_uuid"] and event["index"] >= start:
            # ClientPacketListener.createEntityFromPacket returns null without PlayerInfo.
            spawns.append(event["index"])
            if profiles.get(event["uuid"]) != peer["name"]:
                premature.append(event["index"])
        if kind == "set_chunk_cache_center":
            center = event["chunk"]
        if event["index"] < start:
            continue
        if kind in ("chunk", "light", "forget", "set_chunk_cache_center") and event["chunk"] != CHUNK:
            continue
        if kind == "remove_entities" and peer["entity_id"] not in event["removed"]:
            continue
        if kind == "player_info_remove" and peer["entity_uuid"] not in event["removed"]:
            continue
        if kind == "add_entity" and event["uuid"] != peer["entity_uuid"]:
            kind = "other_add_entity"
        if kind == "set_entity_data" and event["entity"] != peer["entity_id"]:
            continue
        order.setdefault(kind, []).append(event["index"])
    return {"listed": {uid: profiles[uid] for uid in sorted(listed)}, "peer_spawns": spawns,
            "before_profile": premature, "center": center, "order": order}


def _trace(proxy, viewer, peer, previous):
    with proxy.lock:
        if proxy.errors:
            raise RuntimeError(f"{SCENARIO} wire failure: {proxy.errors}")
        # The group boots concurrently. Map by the local Login entity id, never
        # by accept order. Each controlled reconnect creates a new stream.
        index = next(i for i in reversed(range(len(proxy.connections)))
                     if any(e.get("player") == viewer["entity_id"] for e in proxy.connections[i].events))
        wire = proxy.connections[index]
        start = previous["end"] if previous and previous["connection"] == index else 0
        return dict(_lifecycle(wire.events, peer, start), connection=index, start=start,
                    end=len(wire.events), torch_light=wire.levels(*TORCH))


def _tab_masks(client_jar):
    """Match the two actual names, which differ by just one digit, at GUI scale 2."""
    from PIL import Image

    with ZipFile(client_jar) as jar, jar.open("assets/minecraft/textures/font/ascii.png") as texture:
        atlas = Image.open(texture).convert("RGBA").getchannel("A")
    masks = {}
    for name in NAMES:
        text = Image.new("L", (8 * len(name), 8))
        offset = 0
        for code in map(ord, name):
            y, x = divmod(code, 16)
            glyph = atlas.crop((8*x, 8*y, 8*x+8, 8*y+8))
            text.paste(glyph, (offset, 0))
            offset += glyph.getbbox()[2] + 1
        masks[text.crop(text.getbbox()).tobytes()] = name
    return masks


def _tab_rows(frame, masks):
    from PIL import Image

    # PlayerTabOverlay.extractRenderState: offline names at y=10+9*row,
    # column width = longest name + 13; exclude the ping icon on its right.
    middle = frame.width // 2
    crop = frame.crop((middle-68, 18, middle+36, 72)).convert("L")
    white = crop.resize((52, 27), Image.Resampling.NEAREST).point(lambda c: 255 if c > 225 else 0)
    names = []
    for y in (0, 9, 18):
        row = white.crop((0, y, 52, y+9))
        if box := row.getbbox():
            names.append(masks.get(row.crop(box).tobytes(), "unrecognized"))
    return names


def _pixels(frame, i, eye, peer, vacant):
    # Standing eye, horizontal axis-aligned lane, 70° vertical FOV, 10° down.
    # Sample *inside* each mesh. Name tags, the crosshair and a torch alone
    # cannot satisfy all three vertically separated body patches.
    direction = 1 if i == 0 else -1
    pitch = math.radians(10)
    focal = frame.height / (2 * math.tan(math.radians(35)))

    def fraction(x, y, z, color, radius=.14):
        depth, down = (z-eye["z"]) * direction, eye["y"] + 1.62 - y
        scale = focal / (depth * math.cos(pitch) + down * math.sin(pitch))
        u = frame.width / 2 - direction * (x-eye["x"]) * scale
        v = frame.height / 2 + (down * math.cos(pitch) - depth * math.sin(pitch)) * scale
        half = scale * radius
        box = tuple(round(n) for n in (u-half, v-half, u+half, v+half))
        patch = frame.crop(box).convert("RGB")
        return round(sum(color(*rgb) for rgb in patch.getdata()) / (patch.width * patch.height), 4)

    def lime(r, g, b):
        return g > 40 and g > 1.3*r and g > 1.6*b

    def body(pos):
        return [round(1 - fraction(pos["x"], pos["y"] + h, pos["z"], lime), 4)
                for h in (1.58, 1.05, .42)]

    metrics = {"floor": fraction(eye["x"] + direction*1.25, 144, eye["z"] + direction*2.7, lime),
               # Keep the projected stripe left of Java's top-right chat toast in either lane.
               "wall": fraction(172.5 if i == 0 else 165.5, 147.5, 174 if i == 0 else 162,
                                lambda r, g, b: min(r, b) > max(45, 1.6*g)),
               "body": body(peer)}
    if vacant is not None:
        metrics["vacated_body"] = body(vacant)
    if i == 0:
        metrics["pigs"] = [fraction(x, 144.56, 171.5, lambda r, g, b: r > max(75, 1.2*g) and b > .7*g)
                           for x in PIG_X]
        metrics["torch"] = fraction(170.5, 144.55, 171.5, lambda r, g, b: r > 145 and g > 1.4*b, .11)
    return metrics


def _windows(group):
    env = _weston_env(group["display"])
    tree = subprocess.check_output(["xwininfo", "-root", "-tree"], env=env, text=True, timeout=5)
    windows = re.findall(r"^\s+(0x[0-9a-f]+).*?\s(\d+)x(\d+)[+-]\d+[+-]\d+", tree, re.M)
    owned = []
    for size in SIZES:
        window, = [int(w, 16) for w, x, y in windows if (int(x), int(y)) == size]
        owned.append(window)
    return owned


def _tab_frame(probe, name, display, window):
    # The Java input tool releases keys before returning. Hold real Tab on
    # this group's private display while the client captures its own frame.
    env = _weston_env(display)

    def xdo(*args):
        subprocess.run(["xdotool", *args], env=env, check=True, timeout=5)

    xdo("windowfocus", str(window), "keydown", "--delay", "0", "Tab")
    try:
        probe.call("minecraft_wait_ticks", {"ticks": 5})
        return capture_java(probe, probe.artifact_dir, name)
    finally:
        xdo("keyup", "--delay", "0", "Tab")


def _entities(probe):
    view = probe.call("minecraft_list_entities", {"radius": 16, "limit": 128})
    if view["truncated"] is not False:
        raise RuntimeError("incomplete Java entity census")
    return view["entities"]


def _same_body(rows, peer):
    return (len(rows) == 1 and rows[0]["health"] > 0
            and all(rows[0][k] == peer[k] for k in ("name", "entity_uuid", "entity_id"))
            and all(abs(rows[0][a] - peer[a]) < .12 for a in "xyz"))


def _landscape(wire, pixels, blocks, mobs, pig_ids):
    # Same-dimension handleRespawn can keep the existing ClientLevel. An
    # unchanged cache is valid; do not assume a particular retransmission order.
    return {
        "terrain": min(pixels["floor"], pixels["wall"]) > .8 and [b["block_id"] for b in blocks] == [
            "minecraft:lime_concrete", "minecraft:magenta_concrete", "minecraft:torch", "minecraft:air"],
        "mobs": sorted(e["entity_uuid"] for e in mobs) == pig_ids and min(pixels["pigs"]) > .5,
        "torch": pixels["torch"] > .045 and [b["block_light"] for b in blocks[2:]] == [14, 13],
        "delivery": wire["center"] == CHUNK and wire["torch_light"] is not None and wire["torch_light"][1] == 14,
    }


def _read(probe, pos):
    return probe.call("minecraft_read_block", dict(zip("xyz", pos)))


def _grounded(state, i):
    p = state["player"]
    return (state["dimension"] == "minecraft:overworld" and p["name"] == NAMES[i]
            and p["game_mode"] == "survival" and p["health"] > 0 and p["on_ground"] and not p["in_water"]
            and abs(p["y"] - 144) < .05 and abs(p["z"] - Z[i]) < .05 and abs(p["x"] - 168.5) < 2
            and not state["screen"]["open"] and not state["overlay"]["open"])


def _scene(gate, players, server, scenario, group, proxy, masks):
    from PIL import Image

    def command(text):
        gate.remaining()
        gate.report["fixture_commands"].append(text)
        gate.report["console"].append(server.command(text))

    windows = _windows(group)
    for p in players:
        p.call("minecraft_wait_for_loaded_block", {"x": 168, "y": 143, "z": 165, "timeout_seconds": p.remaining()})
    for step in scenario["steps"]:
        command(step["cmd"])
    identities = []
    for i, p in enumerate(players):
        state = p.wait(lambda s: _grounded(s, i) and abs(s["player"]["x"] - 168.5) < .05,
                       "dry_survival_start", timeout_seconds=20)
        identities.append(state["player"]["entity_uuid"])
        for z in Z:
            for y, block in ((143, "lime_concrete"), (144, "air"), (145, "air")):
                gate.check(f"{i}_arena_{y}_{int(z)}", _read(p, (168, y, int(z)))["block_id"] == "minecraft:" + block)
    gate.check("two_distinct_identities", len(set(identities)) == 2)
    pigs = []
    def received_pigs(_state):
        pigs[:] = [e for e in _entities(players[0]) if e["entity_type"] == "minecraft:pig"]
        return len(pigs) >= 2

    players[0].wait(received_pigs, "fixture_pigs_delivered", timeout_seconds=12, record=False)
    pig_ids = sorted(e["entity_uuid"] for e in pigs)
    gate.check("two_live_fixture_pigs", len(set(pig_ids)) == 2 and sorted(e["x"] for e in pigs) == list(PIG_X)
               and all(e["health"] > 0 and e["y"] == 144 and e["z"] == 171.5 for e in pigs))
    gate.report.update(identities=identities, pigs=pigs, views={})
    latest = [None, None]
    joins, terrain = [], []

    def sample(i, phase, peer, *, alone=False, vacant=None, arrived=False, landscape=False):
        p = players[i]
        label = f"{phase}-{NAMES[i]}"
        path = _tab_frame(p, label, group["display"], windows[i])
        state = p.observe()
        eye = state["player"]
        entities = _entities(p)
        remote = [e for e in entities if e["entity_type"] == "minecraft:player" and not e["local_player"]]
        with Image.open(path) as frame:
            pixels = _pixels(frame, i, eye, peer, vacant)
            tab = _tab_rows(frame, masks)
        wire = latest[i] = _trace(proxy, eye, peer, latest[i])
        view = gate.report["views"][label] = dict(frame=path, player=eye, dimension=state["dimension"],
            tab=tab, pixels=pixels, remote=remote, wire=wire, game_time=state["time"]["game_time"])
        expected = {identities[i]: NAMES[i]} if alone else dict(zip(identities, NAMES))
        checks = view["checks"] = {
            "viewer": _grounded(state, i) and eye["entity_uuid"] == identities[i]
                      and abs(abs(eye["yaw"]) - 180*i) < .1 and abs(eye["pitch"] - 10) < .1,
            "tab": tab == sorted(expected.values()) and wire["listed"] == expected,
            "entities": not remote if alone else _same_body(remote, peer),
            "pixels": max(pixels["body"]) < .2 if alone else min(pixels["body"]) > .55,
            "backdrop": min(pixels["floor"], pixels["wall"]) > .8,
        }
        if vacant is not None:
            checks["vacated"] = max(pixels["vacated_body"]) < .2
        if arrived:
            checks["spawn_after_profile"] = bool(wire["peer_spawns"]) and not wire["before_profile"]
        if alone and phase != "first-alone":
            checks["removed"] = all(wire["order"].get(k) for k in ("player_info_remove", "remove_entities"))
        if landscape:
            mobs = view["live_pigs"] = [e for e in entities if e["entity_type"] == "minecraft:pig" and e["health"] > 0]
            blocks = view["blocks"] = [_read(p, pos) for pos in ((168, 143, 165), (172, 147, 174), TORCH,
                       (169, 144, 171))] if eye["level_has_chunk"] else []
            world = view["landscape"] = _landscape(wire, pixels, blocks, mobs, pig_ids)
            if phase == "respawn":
                world["same_connection_respawn"] = len(wire["order"].get("respawn", [])) == 1 and wire["start"] > 0
            if phase == "same-place-rejoin":
                world["fresh_chunk"] = wire["start"] == 0 and bool(wire["order"].get("chunk"))
            terrain.append(world)
        outcomes.append(checks)
        return view

    def aim(i):
        players[i].call("minecraft_look", {"yaw_deg": 180*i, "pitch_deg": 10})

    def pair(phase, *, arrived=False, moved=None, landscape=False):
        positions = [p.observe()["player"] for p in players]
        return [sample(i, phase, positions[1-i], arrived=arrived, landscape=landscape and i == 0,
                       vacant=moved[1] if moved and i != moved[0] else None) for i in range(2)]

    def cycle(later, phase):
        earlier = 1-later
        guest, host = players[later], players[earlier]
        before = guest.observe()["player"]
        guest.call("minecraft_disconnect")
        guest.wait(lambda s: not s["in_play"], phase + "_out", outside_play=True, timeout_seconds=15)
        # Synchronize on actual removal, not a console reply or elapsed time.
        try:
            host.wait(lambda s: before["entity_uuid"] not in _trace(proxy, s["player"], before, None)["listed"]
                      and not any(e["entity_uuid"] == before["entity_uuid"] for e in _entities(host)),
                      phase + "_departure", timeout_seconds=8, record=False)
        except ObservationDeadlineExpired:
            departed = False
        else:
            departed = True
        solo = sample(earlier, phase + "-alone", before, alone=True)
        solo["checks"]["departed_by_deadline"] = departed
        guest.call("minecraft_connect", {"server_addr": proxy.address})
        wait_play(guest)
        returned = guest.wait(lambda s: _grounded(s, later), phase + "_returned", timeout_seconds=20)["player"]
        gate.check(phase + "_same_identity_and_location", returned["entity_uuid"] == before["entity_uuid"]
                   and abs(returned["x"] - before["x"]) < .12)
        aim(later)

    outcomes = joins
    for i in range(2):
        aim(i)
    # client_group's parallel startup only stages the arena. Each scored login
    # has an already-playing neighbour and no subsequent teleport or respawn.
    for first, phase in enumerate(("first", "reverse")):
        cycle(1-first, phase)
        before = pair(phase + "-joined", arrived=True)[first]["player"]
        mover = players[first]
        mover.call("minecraft_press_inputs", {"keys": ["right" if first == 0 else "left"], "ticks": 5})
        mover.call("minecraft_wait_ticks", {"ticks": 12})  # include friction and remote interpolation
        after = pair(phase + "-walked", moved=(first, before))[first]["player"]
        gate.check(phase + "_real_sidestep", .7 < before["x"] - after["x"] < 2)

    # Now both departures are from witnessed pairs, independent of which
    # client happened to finish the parallel fixture startup first.
    cycle(1, "return")
    pair("before-death", arrived=True, landscape=True)
    outcomes = terrain
    actor = players[0]
    command("kill JMatrix00")
    actor.wait(lambda s: s["screen"]["class"].endswith("DeathScreen") and s["player"]["health"] == 0,
               "ordinary_death_screen", outside_play=True, timeout_seconds=15)
    capture_java(actor, actor.artifact_dir, "death-screen")
    actor.call("minecraft_respawn", {"timeout_seconds": actor.remaining(limit=30)})
    actor.wait(lambda s: s["player"]["health"] > 0 and not s["screen"]["open"] and not s["overlay"]["open"],
               "returned_to_play", wait_for_play=True, timeout_seconds=20)
    aim(0)
    first = pair("respawn", landscape=True)[0]
    actor.call("minecraft_wait_ticks", {"ticks": 60})  # a later loss is a failure too
    late = pair("respawn-later", landscape=True)[0]
    cycle(0, "comparison")
    fresh = pair("same-place-rejoin", arrived=True, landscape=True)[0]
    terrain.append({"same_place": all(abs(view["player"]["x"] - 168.5) < .12 for view in (first, late, fresh)),
                    "same_session": first["wire"]["connection"] == late["wire"]["connection"]
                                    != fresh["wire"]["connection"]})
    gate.report["comparison"] = terrain[-1]
    return all(all(row.values()) for row in joins), all(all(row.values()) for row in terrain)


def vanilla_content():
    return Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()


@contextmanager
def launch(ctx: ProfileContext, scenario: dict, gate: ProbeSteps, *, receive=None, send=None,
           required_tools=TOOLS, count=2, sound_sink=None, spawn=(168, 144, 165), connect_on_start=True,
           proxy_type=LightWireProxy):
    """Own the pinned, private Java group and its transparent loopback trace."""
    scene = gate.report["id"]
    if ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None:
        raise ValueError(f"{scene} requires --client java --windowed without plugins or Loader")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{scene} requires pinned Core and Java 26.3")
    if count not in (2, 3) or (sound_sink is not None and count != 3):
        raise ValueError(f"{scene}: expected two or three players; the audio observer is player 2")
    binary, content = _server_binary(ctx), vanilla_content()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{scene} requires 26.3 server content")
    root = gate.artifact_dir
    java = root / "java"
    names, sizes = (*NAMES, "JMatrix02")[:count], (*SIZES, (1088, 540))[:count]
    inputs = _identity(binary, content)
    ctx.client_evidence.update(probe_scope=scene, server_binary_path=str(binary), inputs=inputs,
        server_binary_sha256=inputs["server"]["sha256"], world_dir=str(root / "server/world"), seed=scenario["seed"],
        headless=False, java_version="26.3", java_client_profile="vanilla", java_group_receipt=str(java / "group.json"))
    gate.report.update(console=[], wire=str(root / "light-wire-trace.json"), screenshots=[])
    for i, size in enumerate(sizes):
        game = java / f"client-{i:02d}/game"
        game.mkdir(parents=True)
        (game / "options.txt").write_text(java_options(**scenario["client_settings"], screen_size=size,
                                                        hide_chat=scenario["java_hide_chat"]))
        ctx.logs.append(str(game.parent / "client.log"))
    plugins = root / "plugins"
    plugins.mkdir()
    players = []
    try:
        with ExitStack() as stack:
            server = stack.enter_context(ProtocolServer(binary=binary, run_dir=root / "server", vanilla_data=content,
                port=reserve_matrix_port(port_range=PORT_RANGE), port_range=PORT_RANGE, seed=scenario["seed"],
                plugins_dir=plugins, view_distance=scenario["server_view_distance"], command_timeout_seconds=25))
            server.config_overrides = {"server": {"spawn_protection": 0}}
            ctx.logs.extend((str(server.log_path), str(java / "weston.log")))
            server.start(timeout=gate.remaining(limit=75))
            stack.callback(server.stop)
            for text in ("difficulty peaceful", "gamerule minecraft:spawn_mobs false", "time set noon",
                         "gamerule minecraft:advance_time false", "weather clear",
                         "gamerule minecraft:fall_damage false", "setworldspawn " + " ".join(map(str, spawn))):
                gate.report["fixture_commands"].append(text)
                gate.report["console"].append(server.command(text))
            proxy = proxy_type(server.port, root, receive, send)
            stack.callback(proxy.close)
            audio = {} if sound_sink is None else {"sound_sinks": {2: sound_sink}}
            clients = stack.enter_context(java_clients.client_group(java, count, proxy.address,
                client_profile="vanilla", timeout_seconds=gate.remaining(), connect_on_start=connect_on_start,
                **audio))
            group = json.loads((java / "group.json").read_bytes())
            for i, client in enumerate(clients):
                require_tools(client.list_tools(), required_tools, scene)
                client.scene_window_size = sizes[i]
                players.append(stack.enter_context(ProbeSteps(client, root / names[i], gate.remaining(limit=None), scene)))
            yield server, players, group, proxy
        if proxy.errors:
            raise RuntimeError(f"{scene} wire failure: {proxy.errors}")
    finally:
        gate.report["screenshots"] = [shot for p in players for shot in p.report.get("screenshots", ())]


def run(ctx: ProfileContext, scenario: dict) -> dict:
    root = (ctx.artifact_dir / SCENARIO).resolve()
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 300, SCENARIO)
    gate.report["scope"] = "Ordered per connection before forwarding. Java samples and retained frames are not simultaneous."
    try:
        with gate:
            with launch(ctx, scenario, gate, receive=_observer(vanilla_content())) as (server, players, group, proxy):
                masks = _tab_masks(ctx.client_evidence["inputs"]["java_client"]["path"])
                joined, landscape = _scene(gate, players, server, scenario, group, proxy, masks)
            gate.report["outcomes"] = {JOIN_ASSERTION: joined, RESPAWN_ASSERTION: landscape}
            gate.check(JOIN_ASSERTION, joined)
            gate.check(RESPAWN_ASSERTION, landscape)
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "screenshots": gate.report["screenshots"],
            "seed": scenario["seed"], "client_evidence": ctx.client_evidence}
