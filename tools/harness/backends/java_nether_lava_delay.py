"""Matched Java 26.3 Nether lava deadlines, with natural and frozen progression."""
from __future__ import annotations

import json
import math
from threading import Condition
import time

from . import java_water_channel as pair
from .light_wire import Reader

SCENARIO = "java-nether-lava-delay"
FROZEN_ASSERTION = "java_nether_lava_deadline_uses_game_time_while_frozen"
NATURAL_ASSERTION = "java_nether_lava_weakens_in_ordinary_progression"
WIRE_ASSERTION = "java_nether_lava_live_deltas_and_java_view_match_authority"
NETHER, AIR, STONE, LAVA = ("minecraft:" + name for name in ("the_nether", "air", "stone", "lava"))
Y = 151
POSE = (168.5, Y, 168.5)
ORDINARY, FROZEN = (tuple((x, Y, z) for x in range(163, 171)) for z in (165, 171))
GATE, TAP = 2, 3
DELAY = 10
HOLD_LABELS = tuple(f"hold-{n}" for n in range(1, 4))
FROZEN_LABELS = ("frozen-0", *HOLD_LABELS, *(f"frozen-{n}" for n in range(1, DELAY + 3)))


def _lava(level):
    return f"{LAVA}[level={level}]"


# The isolated flat pad is above the stock Nether roof. In each one-block-wide
# lane the left source reaches the tap in 3 moves, the right source in 4. A
# solid gate in the tap's left neighbour removes only the stronger feed.
GEOMETRY = {(x, Y + dy, z + dz): state
            for lane in (ORDINARY, FROZEN) for x, _, z in lane
            for dy, dz, state in ((-1, 0, STONE), (0, -1, STONE), (0, 1, STONE), (1, 0, AIR))}
GEOMETRY.update({(x, Y, lane[0][2]): STONE for lane in (ORDINARY, FROZEN) for x in (162, 171)})
POSITIONS = ORDINARY + FROZEN + tuple(GEOMETRY)


def _need(ok, why):
    if not ok:
        raise RuntimeError(f"{SCENARIO} evidence: {why}")


class NetherWire(pair.WaterWire):
    dimension_type = "the_nether"

    def __init__(self, content, positions):
        super().__init__(content, positions)
        play = json.loads((content / "reports/packets.json").read_bytes())["play"]["clientbound"]
        self.ids["clientbound"][play["minecraft:respawn"]["protocol_id"]] = "respawn"
        self.changed = Condition()

    def observe(self, direction):
        record = super().observe(direction)
        if direction == "serverbound":
            return record

        def observe(conn, phase, ident, raw):
            with self.changed:
                count = len(self.events)
                record(conn, phase, ident, raw)
                if len(self.events) != count and self.events[-1]["packet"] == "set_time":
                    self.changed.notify_all()

        return observe

    def _fields(self, kind, raw, session):
        if kind == "respawn":
            # Stock 26.3 CommonPlayerSpawnInfo starts with the dimension-type
            # holder ID, then the dimension resource key (not the same field).
            reader = Reader(raw)
            reader.varint()
            dimension = reader.byte_array().decode("utf-8")
            session.update(dimension=dimension, time=None)
            session["loaded"].clear()
            session["states"].clear()
            return {"dimension": dimension}
        if kind == "login":
            return {}
        if session.get("dimension") != NETHER:
            return None
        if kind == "set_time":
            return {"game_time": session["time"]}
        return super()._fields(kind, raw, session)

    def wait_publication(self, mark, timeout):
        def next_publication():
            nonlocal mark
            while mark < len(self.events):
                row = self.events[mark]
                mark += 1
                if row["packet"] == "set_time":
                    return row
            return None

        with self.changed:
            return self.changed.wait_for(next_publication, timeout)


class NetherArena(pair.Arena):
    wire_type = NetherWire
    required_tools = {"minecraft_observe", "minecraft_wait_for_play", "minecraft_wait_for_state_change",
                      "minecraft_wait_for_loaded_block", "minecraft_scan_blocks"}
    play_sessions = 1
    needs_pointer = False
    hide_chat = False
    dimension_context = f"in {NETHER} "
    known_blocks = (AIR, STONE, *map(_lava, range(16)))
    load_probes = (ORDINARY[TAP], FROZEN[TAP])

    def in_nether(self, command, *, fixture=False):
        return self.command(f"execute {self.dimension_context}run {command}", fixture=fixture)

    def mark(self):
        with self.proxy.lock:
            return len(self.trace.events)

    def publication(self, mark, timeout=8):
        row = self.trace.wait_publication(mark, self.p.remaining(limit=timeout))
        _need(row is not None, f"no fresh Nether SetTime publication after wire index {mark}")
        return row

    def advance_to(self, goal, timeout=20):
        # Packet receipt wakes the observer. The dimension-qualified command,
        # not the periodic packet value or the duration of the wait, owns time.
        mark = self.mark()
        deadline = time.monotonic() + timeout
        while (remaining := deadline - time.monotonic()) > 0:
            row = self.publication(mark, remaining)
            now = self.clock()
            if now >= goal:
                return now
            mark = row["index"] + 1
        raise RuntimeError(f"{SCENARIO} Nether gametime did not reach {goal}")

    def capture(self, label, expected_tick=None, *, origin=None):
        published = self.publication(self.mark())
        tick = self.clock(expected_tick)
        # Server originates this marker after the clock publication. Seeing it
        # on Java fences its receive queue without requiring the expected lava
        # state to arrive (a missing block update must remain observable).
        marker = f"lava-delay-evidence-{label}"
        self.command(f'tellraw {pair.PLAYER} {{"text":"{marker}"}}')
        client = self.p.wait(lambda state: any(marker in line for line in state["received_system_chat"]),
                             label + "_fence", timeout_seconds=8, record=False)
        _need(client["dimension"] == NETHER, f"{label}: Java left the Nether")
        sample = self.snapshot(label, POSITIONS, tick, age=None if origin is None else tick - origin)
        sample.update(publication=published["index"], wire_game_time=published["game_time"],
                      java_dimension=client["dimension"], java_fence=marker)
        return tick

    def setup_pad(self, scenario):
        self.command("difficulty peaceful", fixture=True)
        self.command(f"gamemode spectator {pair.PLAYER}", fixture=True)
        tp = f"tp {pair.PLAYER} {pair._coord(POSE)}"
        self.in_nether(tp, fixture=True)
        self.p.wait(lambda s: s["dimension"] == NETHER and not s["screen"]["open"]
                    and not s["overlay"]["open"], "nether_in_play", wait_for_play=True, timeout_seconds=45)
        self.loaded()
        with self.proxy.lock:
            session = next(iter(self.trace.sessions.values()))
            _need(session.get("dimension") == NETHER and pair._chunk(FROZEN[TAP]) in session["loaded"],
                  "no Nether respawn and initial watched chunk on wire")
        self.command("tick freeze")
        for row in scenario["steps"]:
            self.in_nether(row["cmd"], fixture=True)
        self.command(f"gamemode creative {pair.PLAYER}", fixture=True)
        self.in_nether(tp, fixture=True)
        self.p.wait(lambda s: s["dimension"] == NETHER and s["player"]["game_mode"] == "creative"
                    and math.dist(POSE, [s["player"][axis] for axis in "xyz"]) < .05,
                    "resident_on_flat_pad", timeout_seconds=12)

    def settle(self, ticks, label):
        goal = self.clock() + ticks
        self.command("tick unfreeze")
        self.advance_to(goal)
        self.command("tick freeze")
        self.capture(label)

    def cut(self, lane):
        self.in_nether(f"setblock {pair._coord(lane[GATE])} {STONE}")

    def run(self, scenario):
        self.setup_pad(scenario)
        self.settle(100, "settled")
        self.settle(20, "baseline")

        # An independent arm cuts while normally ticking. Only bracket its
        # mutation time; no packet or wall-clock timestamp is a simulation tick.
        self.command("tick unfreeze")
        before = self.clock()
        self.cut(ORDINARY)
        after = self.clock()
        self.report["ordinary_cut_clock"] = [before, after]
        self.advance_to(after + 20)
        self.command("tick freeze")
        origin = self.capture("ordinary-after")

        self.cut(FROZEN)
        self.capture("frozen-0", origin, origin=origin)
        for label in HOLD_LABELS:
            self.capture(label, origin, origin=origin)
        for age in range(1, DELAY + 3):
            self.command("tick step 1")
            self.advance_to(origin + age)
            self.capture(f"frozen-{age}", origin + age, origin=origin)


def _expected(*, ordinary_cut=False, frozen_cut=False, due=False):
    result = {pair._coord(pos): state for pos, state in GEOMETRY.items()}
    for lane, cut, changed in ((ORDINARY, ordinary_cut, ordinary_cut), (FROZEN, frozen_cut, due)):
        levels = [0, 1, 2, 3, 3, 2, 1, 0]
        if changed:
            levels[TAP] = 4
        result.update((pair._coord(pos), STONE if cut and i == GATE else _lava(level))
                      for i, (pos, level) in enumerate(zip(lane, levels)))
    return result


def _java_matches(row, state):
    if row["state"] != state:
        return False
    fluid = row["fluid"]
    if not state.startswith(LAVA + "["):
        return fluid["empty"] is True
    level = int(state.removeprefix(LAVA + "[level=").removesuffix("]"))
    return (fluid["empty"] is False and fluid["fluid_id"] in (LAVA, "minecraft:flowing_lava")
            and fluid["source"] is (level == 0) and fluid["amount"] == (8 - level if level < 8 else 8))


def _delivery(arm):
    samples, events = arm["samples"], arm["events"]
    errors = {}
    previous = None
    for label, row in samples.items():
        mismatch = [cell for cell, state in row["server"].items()
                    if row["wire"][cell] != state or not _java_matches(row["java"][cell], state)]
        if mismatch:
            errors[label] = {"wire_or_java": mismatch}
        if row["wire_game_time"] != row["tick"]:
            errors.setdefault(label, {})["clock"] = [row["tick"], row["wire_game_time"]]
        if previous is not None:
            bad, states = [], {}
            for packet in events[previous["mark"]:row["mark"]]:
                if packet["packet"] in {"respawn", "forget_level_chunk", "level_chunk_with_light"}:
                    bad.append(packet["index"])
                # Repeated states are harmless; an extra transition hidden
                # between correct snapshots is not, even during the hold.
                for cell, state in packet.get("applied", {}).items():
                    if state != states.get(cell, previous["server"][cell]):
                        if state != row["server"][cell]:
                            bad.append(packet["index"])
                        states[cell] = state
            missing = {cell: state for cell, state in row["server"].items()
                       if previous["server"][cell] != state and states.get(cell) != state}
            if bad or missing:
                errors[label + "_live"] = {"unexpected_packets": bad, "missing_deltas": missing}
        previous = row
    return errors


def _stock_control(stock, transport):
    samples, events = stock["samples"], stock["events"]
    comparisons = {"settled": _expected(), "baseline": _expected(),
                   "ordinary-after": _expected(ordinary_cut=True)}
    for label in FROZEN_LABELS:
        age = 0 if label.startswith("hold-") else int(label.removeprefix("frozen-"))
        _need(samples[label]["age"] == age, f"stock {label} sampled the wrong simulation age")
        comparisons[label] = _expected(ordinary_cut=True, frozen_cut=True, due=age >= DELAY)
    for label, states in comparisons.items():
        row = samples[label]
        differences = {cell: [wanted, row["server"][cell]] for cell, wanted in states.items()
                       if row["server"][cell] != wanted}
        _need(not differences, f"stock {label} failed the lava/geometry control: {differences}")
    before, after = stock["ordinary_cut_clock"]
    _need(samples["settled"]["tick"] + 20 <= samples["baseline"]["tick"] <= before <= after
          and samples["ordinary-after"]["tick"] >= after + 20, "stock ordinary run lacked simulated time")
    normal_deltas = events[samples["baseline"]["mark"]:samples["ordinary-after"]["mark"]]
    gate, tap = (next((event["index"] for event in normal_deltas
                       if event.get("applied", {}).get(pair._coord(pos)) == state), None)
                 for pos, state in ((ORDINARY[GATE], STONE), (ORDINARY[TAP], _lava(4))))
    _need(gate is not None and tap is not None and gate < tap and not transport,
          f"stock live delivery control did not show gate then weakened lava: {gate}, {tap}; {transport}")
    return {"normal_cut_packets": [gate, tap], "first_weaker_simulation_age": DELAY,
            "hold_publications": [samples[label]["publication"] for label in HOLD_LABELS],
            "hold_gametime": samples["frozen-0"]["tick"]}


def _compare(stock, candidate):
    stock_control = _stock_control(stock, _delivery(stock))
    ordinary = pair._series_diff(stock, candidate, ("settled", "baseline", "ordinary-after"))
    frozen = pair._series_diff(stock, candidate, FROZEN_LABELS)
    transport = _delivery(candidate)
    return {"stock_control": stock_control, "ordinary_diffs": ordinary, "frozen_diffs": frozen,
            "wire_or_client_diffs": transport,
            "checks": {FROZEN_ASSERTION: not frozen, NATURAL_ASSERTION: not ordinary,
                       WIRE_ASSERTION: not transport}}


def run(ctx, scenario):
    return pair.run_pair(ctx, scenario, SCENARIO, NetherArena, POSITIONS, _compare, {
        "mechanism": "Two matched lanes on an isolated flat pad in the real Nether. After source setup, "
                     "only a solid gate is placed in each channel; the tap is never written.",
        "authority": "Nether-qualified exact block and gametime commands with a normally ticking control; "
                     "the frozen lane holds across three fresh SetTime packets, then advances by single steps.",
        "wire": "Nether respawn key, loaded chunk and live deltas, sampled against the Java block/fluid view.",
        "facts": ["Java 26.3 LavaFluid#getTickDelay, #getDropOff, #getSpreadDelay",
                  "Java 26.3 LiquidBlock#neighborChanged, ServerLevel#tick and MinecraftServer#tickChildren",
                  "data/minecraft/dimension_type/the_nether.json: minecraft:gameplay/fast_lava"],
    })
