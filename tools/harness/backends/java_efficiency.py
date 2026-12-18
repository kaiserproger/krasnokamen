"""One physical Java mining probe, run against stock 26.3 and pinned Solaris."""
from __future__ import annotations

from contextlib import ExitStack, closing
import hashlib
import json
import math
import os
from pathlib import Path
import re
from threading import Condition

from .. import runtime, wire
from ..java_clients import client_group
from ..profiles import ProfileContext, _server_binary
from ..protocol_input_verbs import ABORT_DIG, START_DIG, STOP_DIG
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_p5 import acquire_window
from .light_wire import LightWireProxy, Reader
from .native_craft_drag import Pointer
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .village_autonomy_qa import _snbt_fields

SCENARIO = "java-efficiency"
PROVING_ASSERTION = "java_efficiency_changes_authoritative_break_ticks"
PLAYER = "JMatrix00"
TARGET = (168, 145, 169)
STAND = (168.5, 144, 166.5)
BLOCK = "minecraft:obsidian"
AIR = "minecraft:air"
TOOL = "minecraft:diamond_pickaxe"
ENCHANTMENTS = "minecraft:enchantments"
EFFICIENCY = "minecraft:efficiency"
PACKED_TARGET = wire.pack_block_position(TARGET)
COORDS = dict(zip("xyz", TARGET))
BLOCK_POS = " ".join(map(str, TARGET))
STACKS = {"plain": {}, "efficiency_v": {EFFICIENCY: 5}}
# Scheduling/instrumentation budgets, not Minecraft mining constants. Calibrate
# the late sample from observed stock Java input, never from a hardness formula.
LATE_LEAD = 8
MAX_WINDOW_WIDTH = 20
PHASE_SKEW = 2
TOOLS = {
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block",
    "minecraft_read_block", "minecraft_set_hotbar_slot", "minecraft_read_item_components",
}


class MiningWire:
    """Passive loopback capture; only inbound world updates can signal air."""

    def __init__(self, content: Path):
        packets = json.loads((content / "reports/packets.json").read_bytes())["play"]
        blocks = json.loads((content / "reports/blocks.json").read_bytes())
        self.air = blocks[AIR]["states"][0]["id"]
        self.ids = {
            direction: {packets[direction]["minecraft:" + name]["protocol_id"]: name for name in names}
            for direction, names in (
                ("clientbound", ("block_update", "section_blocks_update", "block_changed_ack",
                                 "set_held_slot", "player_position", "respawn")),
                ("serverbound", ("player_action", "client_tick_end", "set_carried_item")),
            )
        }
        self.events = []
        self.connections = set()
        self.changed = Condition()
        self.client_tick = 0

    def observe(self, direction):
        ids = self.ids[direction]

        def packet(conn, phase, ident, raw):
            if phase != "play" or (name := ids.get(ident)) is None:
                return
            with self.changed:
                self.connections.add(id(conn))
                if name == "client_tick_end":
                    self.client_tick += 1
                else:
                    row = self._event(name, raw)
                    if row is None:
                        return
                    self.events.append({"packet": name, "client_tick": self.client_tick, **row})
                self.changed.notify_all()

        return packet

    @staticmethod
    def _event(name, raw):
        reader = Reader(raw)
        if name == "section_blocks_update":
            state = wire.decode_section_blocks(raw).get(TARGET)
            return None if state is None else {"state": state}
        if name == "block_update":
            return {"state": reader.varint()} if reader.take(8) == PACKED_TARGET else None
        if name == "player_action":
            action = reader.varint()
            if action not in (START_DIG, ABORT_DIG, STOP_DIG):
                return None
            return {"action": action, "target": reader.take(8) == PACKED_TARGET,
                    "face": reader.take(1)[0], "sequence": reader.varint()}
        if name == "block_changed_ack":
            return {"ack": reader.varint()}
        return {"payload": raw.hex()}

    def mark(self):
        with self.changed:
            return len(self.events)

    def since(self, mark):
        with self.changed:
            return self.events[mark:]

    def wait_event(self, mark, predicate, timeout):
        def next_match():
            nonlocal mark
            while mark < len(self.events):
                row = self.events[mark]
                mark += 1
                if predicate(row):
                    return row
            return None

        with self.changed:
            return self.changed.wait_for(next_match, timeout)

    def wait_late_sample(self, mark, tick, timeout):
        with self.changed:
            return self.changed.wait_for(lambda: self.client_tick >= tick or any(
                row.get("state") == self.air for row in self.events[mark:]), timeout)


def _game_time(feedback):
    times = re.findall(r"\bThe (?:game )?time is (\d+)\b", feedback)
    if len(times) > 1:
        raise RuntimeError(f"ambiguous authoritative game time: {feedback!r}")
    return int(times[0]) if times else None


def _bounds(before_start, after_start_ack, last_solid, first_air):
    """Inclusive lower/upper bounds, not subtraction of client tick counters."""
    if not before_start <= after_start_ack <= first_air or not before_start <= last_solid <= first_air:
        raise RuntimeError("non-monotone mining game-time witnesses")
    return [max(0, last_solid - after_start_ack), first_air - before_start]


def _faster(cases):
    return cases["efficiency_v"][1] < cases["plain"][0]


def _agree(stock, candidate):
    return all(max(stock[key][0], candidate[key][0]) <= min(stock[key][1], candidate[key][1]) + PHASE_SKEW
               for key in STACKS)


def _stack_patch(raw):
    fields = _snbt_fields(raw)
    if fields.get("Slot") != "0b" or fields.get("count") != "1" or fields.get("id") != json.dumps(TOOL):
        raise RuntimeError(f"server hotbar.0 is not the single fixture pickaxe: {raw}")
    return _snbt_fields(fields.get("components", "{}"))


class Arena:
    def __init__(self, probe, server, pointer, capture, proxy):
        self.probe, self.server, self.pointer = probe, server, pointer
        self.capture, self.proxy = capture, proxy
        self.reply = probe.report.setdefault("console", [])

    def command(self, text):
        self.probe.remaining()
        result = self.server.command(text)
        self.reply.append([text, result])
        return result

    def fixture(self, text):
        self.probe.report["fixture_commands"].append(text)
        self.command(text)

    def data(self, field):
        return self.command(f"data get entity {PLAYER} {field}")

    @staticmethod
    def value(reply):
        result = re.search(r"has the following entity data:\s*([^\r\n]+)", reply)
        if result is None:
            raise RuntimeError(f"missing authoritative entity data: {reply!r}")
        return result[1].strip()

    def time_if(self, block):
        # Condition and clock use the same server command evaluation. A past
        # SetTime packet received before BlockUpdate cannot prove last solid.
        return _game_time(self.command(f"execute if block {BLOCK_POS} {block} run time query gametime"))

    def prepare(self, label, enchantments, row):
        self.fixture(f"clear {PLAYER}")
        self.probe.wait(lambda s: s["selected_item"]["count"] == 0, label + "_empty_hand",
                        timeout_seconds=8, record=False)
        patch = f"[{ENCHANTMENTS}={json.dumps(enchantments)}]" if enchantments else ""
        self.fixture(f"item replace entity {PLAYER} hotbar.0 with {TOOL}{patch}")
        self.fixture(f"setblock {BLOCK_POS} {BLOCK}")
        state = self.probe.wait(lambda s: _ready(s), label + "_java_aim_and_hand",
                                timeout_seconds=10, record=False)
        active = self.probe.call("minecraft_read_item_components", {"source": "selected"})
        raw = self.value(self.data("Inventory[{Slot:0b}]"))
        server_components = _stack_patch(raw)
        expected_patch = {ENCHANTMENTS: {key: str(level) for key, level in enchantments.items()}} if enchantments else {}
        normalized = dict(server_components)
        if normalized.get("minecraft:damage") == "0":
            del normalized["minecraft:damage"]
        if ENCHANTMENTS in normalized:
            normalized[ENCHANTMENTS] = _snbt_fields(normalized[ENCHANTMENTS])
        player = state["player"]
        row.update(java_pre={"player": player, "target": state["target"], "selected": active},
                   server_pre={"slot": self.value(self.data("SelectedItemSlot")), "stack": raw,
                               "mode": self.value(self.data("playerGameType")),
                               "ground": self.value(self.data("OnGround")),
                               "position": self.value(self.data("Pos")),
                               "effects": self.data("active_effects")})
        before = row["server_pre"]
        effects = before["effects"]
        no_effects = (re.search(r"entity data:\s*\[\]\s*$", effects) is not None
                      or "Found no elements matching active_effects" in effects)
        reads = row["site"] = [self.probe.call("minecraft_read_block", dict(zip("xyz", pos)))
                               for pos in ((168, 143, 166), (168, 144, 166), (168, 145, 166), TARGET)]
        pos = [float(part.rstrip("dD")) for part in before["position"].strip("[]").split(",")]
        if ((before["slot"], before["mode"], before["ground"]) != ("0", "0", "1b")
                or not no_effects or math.dist(pos, STAND) >= .03):
            raise RuntimeError(f"{label}: not grounded, unbuffed Survival in server slot 0: {before}")
        if [cell["block_id"] for cell in reads] != ["minecraft:stone", AIR, AIR, BLOCK] or not all(
                cell["fluid"]["empty"] is True for cell in reads):
            raise RuntimeError(f"{label}: mining site is not dry and solid: {reads}")
        java_components = active["components"]
        if (active["item_id"], active["count"]) != (TOOL, 1) or normalized != expected_patch or (
                java_components.get(ENCHANTMENTS, {}) != enchantments
                or java_components.get("minecraft:damage", 0) != 0):
            raise RuntimeError(f"{label}: wrong active pickaxe or components: Java={active}, server={raw}")
        return {key: value for key, value in java_components.items() if key != ENCHANTMENTS}

    def measure(self, label, row, late_offset=None):
        clock = row["server_clock"] = {"solid_before_press": self.time_if(BLOCK)}
        if clock["solid_before_press"] is None:
            raise RuntimeError(f"{label}: missing solid-before-press game-time witness")
        mark = self.capture.mark()
        air = lambda event: event.get("state") == self.capture.air
        self.pointer.button(True)
        try:
            start = self._event(mark, lambda event: event.get("action") == START_DIG, 5)
            row["start"] = start
            if not start or not start["target"] or start["face"] != 2:  # north face
                raise RuntimeError(f"{label}: no physical START on the aimed north face: {start}")
            ack = self._event(mark, lambda event: event.get("ack", -1) >= start["sequence"], 5)
            if ack is None:
                raise RuntimeError(f"{label}: missing authoritative START acknowledgement")
            clock["after_start_ack"] = _game_time(self.command("time query gametime"))
            clock["solid_after_start_ack"] = self.time_if(BLOCK)
            if clock["after_start_ack"] is None:
                raise RuntimeError(f"{label}: missing authoritative START upper bound")
            if late_offset is not None:
                row["late_input_tick_offset"] = late_offset
                if not self.capture.wait_late_sample(mark, start["client_tick"] + late_offset,
                                                     self.probe.remaining(limit=16)):
                    raise RuntimeError(f"{label}: no Java late-sample input tick or earlier world update")
                clock["solid_late"] = self.time_if(BLOCK)
            row["server_air_update"] = self._event(mark, air, 16)
            clock["air_after_update"] = self.time_if(AIR)
        finally:
            self.pointer.button(False)
            row["wire"] = self.capture.since(mark)
        rows = row["wire"]
        stop = next((event for event in rows if event.get("action") == STOP_DIG and event["target"]), None)
        row["client_start_to_stop_ticks"] = stop["client_tick"] - start["client_tick"] if stop else None
        if self.proxy.errors:
            raise RuntimeError(f"{label}: passive Java wire failed: {self.proxy.errors}")
        published = row["server_air_update"]
        # If there is no publication, first prove uninterrupted input through
        # STOP; once a hold is over, an abort or retry is no longer part of it.
        end = rows.index(published) if published else rows.index(stop) + 1 if stop else len(rows)
        held = rows[:end]
        actions = [event for event in held if "action" in event]
        if ([event["action"] for event in actions] not in ([START_DIG], [START_DIG, STOP_DIG])
                or not all(event["target"] for event in actions) or any(event["packet"] in (
                    "set_held_slot", "set_carried_item", "respawn", "player_position") for event in held)):
            raise RuntimeError(f"{label}: interrupted aim, tool, or mining hold: {held}")
        if published is None:
            # A live world read discriminates prediction/refusal from missing publication.
            clock["solid_at_deadline"] = self.time_if(BLOCK)
            if stop and clock["solid_at_deadline"] is not None:
                return False
            raise RuntimeError(f"{label}: missing server air publication: {clock}")
        if clock["air_after_update"] is None:
            raise RuntimeError(f"{label}: an air packet was not confirmed by an authoritative air read")
        last_solid = max(tick for name, tick in clock.items() if name.startswith("solid_") and tick is not None)
        row["server_elapsed_bounds"] = _bounds(clock["solid_before_press"], clock["after_start_ack"],
                                               last_solid, clock["air_after_update"])
        marker = f"efficiency-authority-{label}"
        self.command("say " + marker)
        self.probe.wait(lambda s: any(marker in line for line in s["recent_chat"]), label + "_air_fence",
                        timeout_seconds=8, record=False)
        row["java_after_server_fence"] = self.probe.call("minecraft_read_block", COORDS)
        self.probe.check(label + "_java_reconciles_authoritative_air",
                         row["java_after_server_fence"]["block_id"] == AIR)
        return True

    def _event(self, mark, predicate, cap):
        return self.capture.wait_event(mark, predicate, self.probe.remaining(limit=cap))


def _ready(state):
    p, hit, stack = state["player"], state["target"], state["selected_item"]
    return (state["dimension"] == "minecraft:overworld"
            and p["game_mode"] == "survival" and p["on_ground"] and p["health"] == 20 and not p["in_water"]
            and not p["under_water"] and not p["crouching"] and p["selected_hotbar_slot"] == 0
            and math.dist(STAND, [p[k] for k in "xyz"]) < .03 and not state["screen"]["open"]
            and not state["overlay"]["open"] and hit.get("type") == "block"
            and hit.get("block_id") == BLOCK and hit.get("face") == "north"
            and all(hit.get(k) == v for k, v in COORDS.items())
            and stack["item_id"] == TOOL and stack["count"] == 1)


def _arm(ctx, gate, root, scenario, content, server, stock, offsets):
    arm = "stock" if stock else "solaris"
    result = gate.report["arms"][arm] = {"cases": {}, "java_group": str(root / "java/group.json")}
    capture = MiningWire(content)
    ctx.logs.extend(map(str, (server.log_path, root / "java/weston.log", root / "java/client-00/client.log")))
    with ExitStack() as stack:
        stack.enter_context(server)
        if not stock:
            server.start(timeout=gate.remaining(limit=75))
            stack.callback(server.stop)
        proxy = LightWireProxy(server.port, root, capture.observe("clientbound"), capture.observe("serverbound"),
                               decode_light=False)
        stack.callback(proxy.close)
        client, = stack.enter_context(client_group(root / "java", 1, proxy.address, client_profile="vanilla",
                                                   timeout_seconds=gate.remaining(limit=65)))
        require_tools(client.list_tools(), TOOLS, SCENARIO)
        probe = stack.enter_context(ProbeSteps(client, root, gate.remaining(limit=None), SCENARIO + "-" + arm))
        result["probe"] = probe.report
        display = json.loads((root / "java/group.json").read_text())["display"]
        pointer = stack.enter_context(closing(Pointer(acquire_window(display, gate.remaining(limit=10)))))
        arena = Arena(probe, server, pointer, capture, proxy)
        try:
            arena.fixture(f"gamemode spectator {PLAYER}")
            arena.fixture(f"tp {PLAYER} {' '.join(map(str, STAND))} 0 0")
            probe.wait(lambda s: s["player"]["game_mode"] == "spectator" and math.dist(
                STAND, [s["player"][k] for k in "xyz"]) < .03, arm + "_in_fixture_chunk", timeout_seconds=15,
                record=False)
            probe.call("minecraft_wait_for_loaded_block", COORDS | {"timeout_seconds": probe.remaining(limit=15)})
            for step in scenario["steps"]:
                arena.fixture(step["cmd"])
            probe.call("minecraft_set_hotbar_slot", {"slot": 0})
            plans = [("calibration_" + name, name) for name in STACKS] if stock else []
            plans += [(name, name) for name in (STACKS if stock else reversed(STACKS))]
            for case, name in plans:
                row = result["cases"][case] = {}
                label = f"{arm}_{case}"
                row["tool_defaults"] = arena.prepare(label, STACKS[name], row)
                calibration = case.startswith("calibration_")
                if not arena.measure(label, row, None if calibration else offsets[name]):
                    if stock:
                        raise RuntimeError(f"{label}: stock left the target solid after physical STOP")
                    gate.check(PROVING_ASSERTION, False)
                if calibration:
                    elapsed = row["client_start_to_stop_ticks"]
                    if elapsed is None or elapsed <= LATE_LEAD:
                        raise RuntimeError(f"{label}: stock lacks usable physical START-to-STOP calibration: {elapsed}")
                    offsets[name] = elapsed - LATE_LEAD
        finally:
            (root / "mining-wire.json").write_text(json.dumps(capture.since(0), indent=2) + "\n")
    if proxy.errors or len(capture.connections) != 1:
        raise RuntimeError(f"{arm}: expected one clean continuous Java wire: {proxy.errors}")
    return result["cases"]


def run(ctx: ProfileContext, scenario: dict) -> dict:
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None
            or ctx.extra_args or not os.environ.get("KRASNOKAMEN_SERVER_BINARY")
            or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3"):
        raise ValueError(f"{SCENARIO} requires pinned Core and Java 26.3, --client java --windowed, no Loader or plugins")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    jar = resolve_jar("26.3", os.environ.get("KRASNOKAMEN_ORACLE_JAR")).resolve()
    java = str(Path(resolve_java()).resolve())
    inputs = _identity(binary, content)
    with jar.open("rb") as stream:
        inputs["stock_server"] = {"path": str(jar), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    root = ctx.artifact_dir / SCENARIO
    seed, view = scenario["seed"], scenario["server_view_distance"]
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False, java_version="26.3", seed=seed,
                               java_client_profile="vanilla", inputs=inputs, server_binary_path=str(binary),
                               server_binary_sha256=inputs["server"]["sha256"],
                               world_dir=str(root / "solaris/server/world"))
    gate = ProbeSteps(None, root, ctx.timeout_seconds if ctx.timeout_seconds is not None else 300, SCENARIO)
    gate.report.update(arms={}, inputs=inputs, scope={
        "clock": "Server game-time bounds: solid before press through START ACK; last observed solid through air read after inbound update.",
        "client_ticks": "Outbound client_tick_end count schedules one late solid read; it is not the game-time oracle.",
        "mutation": "Inbound exact-cell air publication plus server conditional read; Java air alone is not evidence.",
        "max_window_width_ticks": MAX_WINDOW_WIDTH, "parity_phase_skew_ticks": PHASE_SKEW,
    })
    try:
        with gate:
            offsets = {}
            stock_root = root / "stock"
            stock = VanillaMatrixServer(stock_root / "server", seed=seed, jar=jar, java=java, use_mem_run=False,
                timeout=20, properties={"view-distance": str(view), "white-list": "false",
                    "generator-settings": json.dumps({"biome": "minecraft:plains",
                        "layers": [{"height": 208, "block": "minecraft:stone"}], "features": False,
                        "lakes": False, "structure_overrides": []})})
            oracle = _arm(ctx, gate, stock_root, scenario, content, stock, True, offsets)
            candidate_root = root / "solaris"
            plugins = candidate_root / "plugins"
            plugins.mkdir(parents=True)
            port = reserve_matrix_port()
            server = ProtocolServer(binary=binary, run_dir=candidate_root / "server", port=port,
                dashboard_port=reserve_matrix_port(exclude=port), vanilla_data=content, seed=seed,
                view_distance=view, plugins_dir=plugins, command_timeout_seconds=20)
            server.config_overrides = {"server": {"spawn_protection": 0}}
            candidate = _arm(ctx, gate, candidate_root, scenario, content, server, False, offsets)
            defaults = oracle["plain"]["tool_defaults"]
            if any(row["tool_defaults"] != defaults for arm in (oracle, candidate) for row in arm.values()):
                raise RuntimeError("Java active pickaxe components differ beyond Efficiency")
            stock_ticks, core_ticks = ({name: cases[name]["server_elapsed_bounds"] for name in STACKS}
                                       for cases in (oracle, candidate))
            gate.report["comparison"] = {"stock": stock_ticks, "solaris": core_ticks}
            for name, cases in (("stock", stock_ticks), ("solaris", core_ticks)):
                if any(hi - lo > MAX_WINDOW_WIDTH for lo, hi in cases.values()):
                    raise RuntimeError(f"{name}: game-tick bounds too wide for parity: {cases}")
            if not _faster(stock_ticks):
                raise RuntimeError(f"stock 26.3 did not resolve a speed difference: {stock_ticks}")
            gate.check(PROVING_ASSERTION, _faster(core_ticks))
            gate.check("java_efficiency_break_tick_windows_match_stock", _agree(stock_ticks, core_ticks))
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "seed": seed, "client_evidence": ctx.client_evidence}
