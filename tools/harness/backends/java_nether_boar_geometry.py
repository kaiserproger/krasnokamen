"""Paired Java 26.3 observation of individual adult Nether mobs on dry courses."""
from __future__ import annotations

from contextlib import ExitStack
import hashlib
import json
import math
import os
from pathlib import Path
from uuid import NAMESPACE_URL, uuid5
import struct

from ..java_clients import client_group
from ..profiles import ProfileContext, _server_binary
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_efficiency import _game_time
from .java_p5 import acquire_window
from .java_player_pair import vanilla_content
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .scene_shot_client import capture_java, check_java_render_distance, java_options, resize_window

SCENARIO = "java-nether-boar-geometry"
PROVING_ASSERTION = "java_nether_boar_geometry_matches_stock"
NETHER = "minecraft:the_nether"
PLAYER = "JMatrix00"
SOLID, AIR, LIGHT = (f"minecraft:{name}" for name in ("nether_bricks", "air", "sea_lantern"))
# 26.3 EntityTypes registers these adult client entity dimensions (width, height).
ADULT = {"hoglin": (1.3964844, 1.4), "piglin": (0.6, 1.95)}
IDENTITY = ("entity_type", "entity_uuid", "entity_id")
SIZE = (960, 540)
STEP = 12
IDLE_TICKS, ACTIVE_TICKS, TAIL_TICKS = 48, 144, 36
MOTION = 2.0
GOAL_RANGE = 3.0
QUIET_SPAN = .5
STOP_TOLERANCE = 1.25
HEIGHT_TOLERANCE = .2
BAIT_DRIFT = .35
TOOLS = {
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_for_play",
    "minecraft_wait_for_loaded_block", "minecraft_wait_for_block_state", "minecraft_scan_blocks",
    "minecraft_list_entities", "minecraft_wait_for_visible_entity", "minecraft_wait_for_entity_removed",
    "minecraft_wait_ticks", "minecraft_screenshot",
}


def _require(ok, detail):
    if not ok:
        raise RuntimeError(f"{SCENARIO} evidence: {detail}")


def _coord(values):
    return " ".join(map(str, values))


def _position(row):
    return tuple(row[axis] for axis in "xyz")


def _horizontal(a, b):
    return math.hypot(a[0] - b[0], a[2] - b[2])


def _bounds(lo, hi):
    return {f"{side}_{axis}": v for side, edge in (("min", lo), ("max", hi))
            for axis, v in zip("xyz", edge)}


def _cells(lo, hi):
    return ((x, y, z) for x in range(lo[0], hi[0] + 1) for y in range(lo[1], hi[1] + 1)
            for z in range(lo[2], hi[2] + 1))


def _state(row):
    properties = row["properties"]
    return row["block_id"] + ("[" + ",".join(f"{k}={v}" for k, v in sorted(properties.items())) + "]"
                              if properties else "")


def _body(mob):
    box = mob["bounding_box"]
    return tuple(box[f"max_{a}"] - box[f"min_{a}"] for a in "xyz")


def _summon_id(label):
    identity = uuid5(NAMESPACE_URL, f"{SCENARIO}/{label}")
    return str(identity), "[I;" + ",".join(map(str, struct.unpack(">4i", identity.bytes))) + "]"


def _measure(samples, goal, exit_x, active):
    first_tick = samples[0]["server_game_time"]
    elapsed = [row["server_game_time"] - first_tick for row in samples]
    centers = [_position(row["mob"]) for row in samples]
    gaps = [_horizontal(pos, goal) for pos in centers]
    tail = [pos for pos, tick in zip(centers, elapsed) if tick >= elapsed[-1] - TAIL_TICKS]
    span = max(math.dist(a, b) for a in tail for b in tail)
    out = {
        "elapsed_game_ticks": elapsed[-1], "max_displacement": max(math.dist(centers[0], p) for p in centers),
        "max_forward_x": max(p[0] for p in centers) - centers[0][0],
        "tail_ticks": TAIL_TICKS, "tail_position_span": span, "sampled_quiet": span <= QUIET_SPAN,
        "last_position": centers[-1], "last_body": _body(samples[-1]["mob"]),
        "start_gap": gaps[0], "closest_gap": min(gaps), "last_gap": gaps[-1],
    }
    if active:
        far_side = [row["mob"]["bounding_box"]["min_x"] >= exit_x - .02
                    and pos[1] >= goal[1] - HEIGHT_TOLERANCE for row, pos in zip(samples, centers)]
        first_cross = next((t for t, crossed in zip(elapsed, far_side) if crossed), None)
        first_goal = next((t for t, crossed, gap in zip(elapsed, far_side, gaps)
                           if crossed and gap <= GOAL_RANGE), None)
        out.update(approached=gaps[0] - min(gaps) >= MOTION and out["max_forward_x"] >= MOTION,
                   crossed=first_cross is not None, reached_goal=first_goal is not None,
                   first_cross_elapsed=first_cross, first_goal_elapsed=first_goal)
    return out


class Arena:
    def __init__(self, probe, server, scenario, report):
        self.p, self.server, self.scene, self.report = probe, server, scenario, report
        self.course = scenario["course"]
        self.x0, self.x1 = self.course["x"]
        self.floor, self.roof = self.course["floor_y"], self.course["roof_y"]
        report.update(console=[], geometry={}, cases={}, screenshots=[])

    def command(self, command, *, nether=False, fixture=False):
        self.p.remaining()
        text = f"execute in {NETHER} run {command}" if nether else command
        if fixture:
            self.p.report["fixture_commands"].append(text)
        reply = self.server.command(text)
        self.report["console"].append([text, reply])
        _require(not any(fragment in reply for fragment in (
            "Position is not loaded", "position is not loaded", "Unknown or incomplete command",
            "Incorrect argument", "Outside of the world", "Unable to summon entity")), f"{text}: {reply}")
        return reply

    def clock(self, expected=None):
        now = _game_time(self.command("time query gametime", nether=True))
        _require(now is not None and (expected is None or now == expected),
                 f"Nether game time expected {expected}, got {now}")
        return now

    def step(self, before, count):
        self.command(f"tick step {count}")
        # As in java-water-channel: game time, not Java tick count, proves the
        # simulation span. Extra client ticks drain ordinary receive/render work.
        self.p.call("minecraft_wait_ticks", {"ticks": count + 6})
        return self.clock(before + count)

    def goal(self, lane):
        return self.course["goal_x"], self.floor + 1 + lane["goal_rise"], lane["z"] + .5

    def place(self, xyz, mode, label):
        self.command(f"gamemode spectator {PLAYER}", fixture=True)
        self.command(f"tp {PLAYER} {_coord(xyz)} 90 12", nether=True, fixture=True)
        if mode != "spectator":
            self.command(f"gamemode {mode} {PLAYER}", fixture=True)

        def ready(state):
            player = state.get("player") or {}
            return (state.get("dimension") == NETHER and player.get("game_mode") == mode
                    and not state["screen"]["open"] and not state["overlay"]["open"]
                    and math.dist(xyz, _position(player)) < .08
                    and (mode == "spectator" or player["on_ground"] and not player["in_water"]))

        return self.p.wait(ready, label + "_nether_pose", wait_for_play=True, timeout_seconds=30, record=False)

    def build(self, lane):
        name, z = lane["id"], lane["z"]
        lo, hi = (self.x0, self.floor, z - 2), (self.x1, self.roof, z + 2)
        interior_lo = (self.x0 + 1, self.floor + 1, z - 1)
        interior_hi = (self.x1 - 1, self.roof - 1, z + 1)
        self.p.call("minecraft_wait_for_loaded_block", dict(zip("xyz", lo)) | {
            "timeout_seconds": self.p.remaining(limit=20)})
        expected = {}
        volumes = [(lo, hi, SOLID), (interior_lo, interior_hi, AIR)] + [
            (spec[:3], spec[3:6], spec[6]) for spec in lane["volumes"]]
        for start, end, block in volumes:
            self.command(f"fill {_coord(start)} {_coord(end)} {block}", nether=True, fixture=True)
            expected.update((pos, (block, True)) for pos in _cells(start, end))
        for x in self.course["light_x"]:
            pos = (x, self.roof, z)
            self.command(f"setblock {_coord(pos)} {LIGHT}", nether=True, fixture=True)
            expected[pos] = (LIGHT, True)
        self.p.call("minecraft_wait_for_block_state", dict(zip("xyz", pos)) | {
            "block_id": LIGHT, "timeout_seconds": self.p.remaining(limit=15)})
        rows = self.p.call("minecraft_scan_blocks", _bounds(lo, hi))["blocks"]
        actual = {_position(row): (_state(row), row["fluid"]["empty"]) for row in rows}
        differences = [(p, expected.get(p), actual.get(p)) for p in sorted(expected.keys() | actual.keys())
                       if expected.get(p) != actual.get(p)]
        self.report["geometry"][name] = {"bounds": [lo, hi], "cells": len(actual), "diff": differences,
                                         "received_sha256": hashlib.sha256(json.dumps(
                                             sorted(actual.items())).encode()).hexdigest()}
        _require(not differences and len(actual) == len(rows), f"{name} Java course differs: {differences[:8]}")
        self.report["screenshots"].append(capture_java(self.p, self.p.artifact_dir, "geometry-" + name))

    def setup(self):
        origin = self.p.observe()
        _require(origin["dimension"] == "minecraft:overworld" and origin["player"]["name"] == PLAYER,
                 f"expected fresh Java Play in the Overworld as {PLAYER}")
        self.report["initial_java_dimension"] = origin["dimension"]
        for step in self.scene["steps"]:
            self.command(step["cmd"], fixture=True)
        lanes = self.course["lanes"]
        for lane in lanes:
            received = self.place(self.goal(lane), "spectator", "build_" + lane["id"])
            self.build(lane)
        self.report["course_java_dimension"] = received["dimension"]
        self.report["actor_uuid"] = received["player"]["entity_uuid"]
        # Clean only the occupied lab's vicinity in this isolated Nether. None
        # of these commands, or the capture, drive the measured mob's movement.
        self.command(f"execute positioned {self.x0 + 8} {self.floor + 1} 174 run "
                     "kill @e[type=!minecraft:player,distance=..32]", nether=True, fixture=True)
        self.command("tick freeze")
        return self.step(self.clock(), 24)

    def sample(self, case, tick, goal, mode):
        state = self.p.observe()
        snapshot = self.p.call("minecraft_list_entities", {"radius": 16, "limit": 128})
        mob_rows = [row for row in snapshot["entities"] if not row["local_player"] and "health" in row]
        player_rows = [row for row in snapshot["entities"] if row["local_player"]]
        _require(snapshot.get("truncated") is False and len(mob_rows) == len(player_rows) == 1,
                 f"{case['label']}: Java did not see one isolated living subject and the local player")
        mob, player = mob_rows[0], player_rows[0]
        case["samples"].append({"server_game_time": tick, "java_game_time": snapshot.get("game_time"),
                                "dimension": state["dimension"], "mode": state["player"]["game_mode"],
                                "mob": mob, "player": player})
        _require(type(snapshot.get("game_time")) is int, "Java entity snapshot lacks a game clock")
        _require(state["dimension"] == NETHER and state["player"]["game_mode"] == mode
                 and not state["screen"]["open"] and not state["overlay"]["open"]
                 and state["player"]["entity_uuid"] == player["entity_uuid"] == self.report["actor_uuid"]
                 and player["health"] > 0 and not state["inventory"] and not player["in_water"]
                 and math.dist(goal, _position(player)) <= BAIT_DRIFT
                 and (mode == "spectator" or state["player"]["on_ground"]),
                 f"{case['label']}: Java observer/goal moved, died, acquired items or left Nether Play")
        _require(all(mob[k] == case["identity"][k] for k in IDENTITY) and mob["health"] > 0
                 and not mob["in_water"], f"{case['label']}: subject identity, life or dry footing lost")
        _require(all(mob[hand]["item_id"] == "minecraft:air" for hand in ("main_hand", "off_hand")),
                 f"{case['label']}: subject is equipped")
        return mob

    def trial(self, lane, species, active, tick):
        mode = "survival" if active else "spectator"
        label = f"{species}_{lane['id'] if active else 'idle'}"
        goal = self.goal(lane)
        spawn = self.course["start_x"], self.floor + 1, lane["z"] + .5
        self.place(goal, mode, label)
        identity, nbt_uuid = _summon_id(label)
        kind = "minecraft:" + species
        case = self.report["cases"][label] = {
            "label": label, "lane": lane["id"], "spawn": spawn, "goal": goal if active else None,
            "camera_origin": goal, "exit_x": self.course["exit_x"], "targetable_player": active, "samples": [],
        }
        # Explicit adult age; do not inject an AI/path/target state.
        adult = "Age:0" if species == "hoglin" else "IsBaby:0b"
        self.command(f"summon {kind} {_coord(spawn)} {{UUID:{nbt_uuid},PersistenceRequired:1b,{adult}}}",
                     nether=True, fixture=True)
        if species == "piglin":
            self.command(f"item replace entity {identity} weapon.mainhand with minecraft:air",
                         nether=True, fixture=True)
            self.command(f"item replace entity {identity} weapon.offhand with minecraft:air",
                         nether=True, fixture=True)
        visible = self.p.call("minecraft_wait_for_visible_entity", {
            "entity_type": kind, "radius": 16, "timeout_seconds": self.p.remaining(limit=15)})
        case["identity"] = {"entity_type": kind, "entity_uuid": identity, "entity_id": visible["entity_id"]}
        self.clock(tick)
        first = self.sample(case, tick, goal, mode)
        _require(math.dist(spawn, _position(first)) <= .08 and first["health"] == first["max_health"],
                 f"{label}: fresh subject did not start healthy at the authored origin")
        for _ in range((ACTIVE_TICKS if active else IDLE_TICKS) // STEP):
            tick = self.step(tick, STEP)
            self.sample(case, tick, goal, mode)
        path = capture_java(self.p, self.p.artifact_dir, label.replace("_", "-"))
        case["screenshot"] = path
        self.report["screenshots"].append(path)
        self.clock(tick)
        case["measure"] = _measure(case["samples"], goal, case["exit_x"], active)
        w, h = ADULT[species]
        case["adult_body"] = all(math.dist(_body(row["mob"]), (w, h, w)) <= .025 for row in case["samples"])
        self.command(f"kill {identity}", nether=True, fixture=True)
        tick = self.step(tick, 24)
        gone = self.p.call("minecraft_wait_for_entity_removed", {
            **case["identity"], "timeout_seconds": self.p.remaining(limit=10)})
        _require(gone["removed"] is True and gone["entity_uuid"] == identity, f"{label}: subject cleanup failed")
        return tick

    def run(self):
        tick = self.setup()
        lanes = self.course["lanes"]
        for species in ADULT:
            tick = self.trial(lanes[0], species, False, tick)
        for species in ADULT:
            for lane in lanes:
                tick = self.trial(lane, species, True, tick)


def _compare(stock, core):
    stock_rows, core_rows = stock["cases"], core["cases"]
    _require(stock_rows.keys() == core_rows.keys() and stock_rows, "missing paired case data")
    _require(stock["geometry"] == core["geometry"], "paired Java block scans differ")
    comparison = {}
    for name, oracle in stock_rows.items():
        candidate = core_rows[name]
        a, b = oracle["measure"], candidate["measure"]
        _require(oracle["adult_body"], f"{name}: stock did not expose the 26.3 adult body")
        predicates = {"adult_body": candidate["adult_body"]}
        if oracle["targetable_player"]:
            predicates.update({key: a[key] == b[key] for key in ("approached", "crossed", "reached_goal")})
            predicates["quiet_tail"] = a["sampled_quiet"] == b["sampled_quiet"]
            if a["sampled_quiet"] and b["sampled_quiet"]:
                predicates["stop_position"] = (
                    _horizontal(a["last_position"], b["last_position"]) <= STOP_TOLERANCE
                    and abs(a["last_position"][1] - b["last_position"][1]) <= HEIGHT_TOLERANCE)
        # The spectator control is a no-target observation, not a claim that
        # vanilla idle AI never wanders. Do not compare random idle paths.
        comparison[name] = {"stock": a, "solaris": b, "checks": predicates}
    return comparison


def _arm(ctx, gate, root, scenario, server, stock):
    name = "stock" if stock else "solaris"
    report = gate.report["arms"][name] = {}
    java = root / "java"
    game = java / "client-00/game"
    game.mkdir(parents=True)
    options = game / "options.txt"
    view = scenario["server_view_distance"]
    options.write_text(java_options(view, 70, gui_scale=2, screen_size=SIZE, hide_chat=True)
                       + "bobView:false\nfovEffectScale:0.0\n")
    ctx.logs.extend(map(str, (server.log_path, java / "weston.log", java / "client-00/client.log")))
    with ExitStack() as stack:
        stack.enter_context(server)
        if not stock:
            server.start(timeout=gate.remaining(limit=75))
            stack.callback(server.stop)
        client, = stack.enter_context(client_group(java, 1, f"127.0.0.1:{server.port}",
                                                   client_profile="vanilla", timeout_seconds=gate.remaining(limit=85)))
        require_tools(client.list_tools(), TOOLS, SCENARIO)
        client.scene_window_size = SIZE
        report["java_group"] = str(java / "group.json")
        display = json.loads((java / "group.json").read_text())["display"]
        resize_window(acquire_window(display, gate.remaining(limit=10)), SIZE)
        probe = stack.enter_context(ProbeSteps(client, root / "probe", gate.remaining(limit=None), f"{SCENARIO}-{name}"))
        report["probe"] = probe.report
        Arena(probe, server, scenario, report).run()
    check_java_render_distance(options, view)
    return report


def run(ctx: ProfileContext, scenario: dict) -> dict:
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None
            or ctx.extra_args or not os.environ.get("KRASNOKAMEN_SERVER_BINARY")
            or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3"):
        raise ValueError(f"{SCENARIO} requires pinned Core and Java 26.3, --client java --windowed, no Loader or plugins")
    binary, content = _server_binary(ctx), vanilla_content()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    jar = resolve_jar("26.3", os.environ.get("KRASNOKAMEN_ORACLE_JAR")).resolve()
    java = str(Path(resolve_java()).resolve())
    inputs = _identity(binary, content)
    for label, path in (("stock_server", jar), ("block_states", content / "reports/blocks.json")):
        with path.open("rb") as stream:
            inputs[label] = {"path": str(path), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    root = ctx.artifact_dir / SCENARIO
    seed, view = scenario["seed"], scenario["server_view_distance"]
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False, java_version="26.3", seed=seed,
                               java_client_profile="vanilla", inputs=inputs,
                               server_binary_path=str(binary), server_binary_sha256=inputs["server"]["sha256"],
                               world_dir=str(root / "solaris/server/world"))
    gate = ProbeSteps(None, root, ctx.timeout_seconds if ctx.timeout_seconds is not None else 600, SCENARIO)
    gate.report.update(arms={}, inputs=inputs, course=scenario["course"], scope={
        "clock": "Frozen Nether game time, ordinary simulation steps; Java game time retained, not the step authority.",
        "idle": "One fresh adult per species, spectator only; incidental dark or idle wander is not a pursuit verdict.",
        "active": "Fresh adult on each separate course; a stationary, empty Survival target with damage protection.",
        "crossing": "Java AABB trailing face beyond the course exit plane and feet at the raised floor, if any.",
        "quiet": "Last 36 game ticks sampled every 12 ticks; no claim of zero between-sample movement.",
        "bands": {"approach": MOTION, "goal": GOAL_RANGE, "quiet_span": QUIET_SPAN,
                  "stop_horizontal": STOP_TOLERANCE, "stop_vertical": HEIGHT_TOLERANCE},
        "limits": "Matched reactions in these lanes, not brain state, attack damage, RNG parity or cause of a stall.",
    })
    try:
        with gate:
            stock = VanillaMatrixServer(root / "stock/server", seed=seed, jar=jar, java=java,
                                       use_mem_run=False, timeout=20,
                                       properties={"view-distance": str(view), "simulation-distance": str(view),
                                                   "white-list": "false"})
            oracle = _arm(ctx, gate, root / "stock", scenario, stock, True)
            core_root = root / "solaris"
            plugins = core_root / "plugins"
            plugins.mkdir(parents=True)
            port = reserve_matrix_port()
            core = ProtocolServer(binary=binary, run_dir=core_root / "server", port=port,
                                  dashboard_port=reserve_matrix_port(exclude=port), vanilla_data=content,
                                  seed=seed, view_distance=view, plugins_dir=plugins, command_timeout_seconds=20)
            candidate = _arm(ctx, gate, core_root, scenario, core, False)
            comparison = gate.report["comparison"] = _compare(oracle, candidate)
            for species in ADULT:
                wide = comparison[f"{species}_wide"]["stock"]
                _require(all(wide[k] for k in ("approached", "crossed", "reached_goal")),
                         f"stock {species} did not exercise ordinary pursuit on the wide course: {wide}")
            gate.check(PROVING_ASSERTION, all(all(case["checks"].values()) for case in comparison.values()))
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "seed": seed, "client_evidence": ctx.client_evidence}
