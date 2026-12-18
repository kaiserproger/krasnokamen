"""First login and reconnect: real Java Space and one aimed melee click per connection."""
from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from dataclasses import dataclass, field
import json
import math
import os
import re
import select
import socket
import struct
import subprocess
from threading import Condition, Event
import time
from uuid import UUID

from .. import wire
from ..profiles import ProfileContext
from . import java_player_pair as pair
from .java_sprint_swim import _held
from .light_wire import LightWireProxy, Reader
from .native_craft_drag import Pointer
from .probe_steps import ObservationDeadlineExpired, ProbeSteps
from .scene_shot_client import capture_java, wait_play

SCENARIO = "java-join-actions"
LEGS = (("first_join", False, 0), ("rejoin", False, 0), ("stationary_queued", True, 0),
        ("changed_direct", False, -1), ("changed_queued", True, -1))
TOOLS = {"minecraft_connect", "minecraft_disconnect", "minecraft_wait_for_play", "minecraft_observe",
         "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block", "minecraft_read_block",
         "minecraft_wait_ticks", "minecraft_list_entities", "minecraft_look", "minecraft_screenshot"}
SPAWN = (168, 144, 168)
START = (168.5, 144., 168.5)
VIEW = (165.5, 144., 167.5)
CHUNK = (10, 10)
ROCK, AIR, COW = "minecraft:stone", "minecraft:air", "minecraft:cow"
CELLS = {(168, y, 168) for y in range(141, 148)}
PACKED_CELLS = {wire.pack_block_position(pos): pos for pos in CELLS}
MOVES = {"move_player_pos", "move_player_pos_rot"}
ENTITY_MOVES = {"move_entity_pos", "move_entity_pos_rot", "entity_position_sync"}
JUMP = 0x10  # 26.3 Input's packed key flags (after forward/back/left/right).


def _fields(kind, raw):
    cur = Reader(raw)
    if kind == "login":
        return dict(entity=cur.int32())
    if kind in MOVES | {"move_player_status_only", "move_player_rot"}:
        row = dict(ground=bool(raw[-1] & 1), move_flags=raw[-1])
        if kind in MOVES:
            row["pos"] = struct.unpack_from(">ddd", raw)
        if kind in ("move_player_pos_rot", "move_player_rot"):
            row["yaw"], row["pitch"] = struct.unpack_from(">ff", raw, len(raw) - 9)
        return row
    if kind == "player_input":
        return dict(keys=raw[0])
    if kind == "attack":
        return dict(entity=cur.varint(), raw=raw.hex())
    if kind == "player_position":
        # SynchronizePlayerPosition: the vector can be relative; the accept carries applied coordinates.
        teleport = cur.varint()
        x, y, z, dx, dy, dz, yaw, pitch, flags = struct.unpack(">6d2fI", cur.take(60))
        return dict(teleport=teleport, pos=(x, y, z), velocity=(dx, dy, dz),
                    yaw=yaw, pitch=pitch, relative_flags=flags)
    if kind == "accept_teleportation":
        teleport = cur.varint()
        x, y, z, yaw, pitch = struct.unpack(">3d2f", cur.take(32))
        return dict(teleport=teleport, pos=(x, y, z), yaw=yaw, pitch=pitch)
    if kind in ("level_chunk_with_light", "forget_level_chunk"):
        if kind == "level_chunk_with_light":
            chunk = struct.unpack_from(">ii", raw)
        else:
            z, x = struct.unpack(">ii", raw)  # ChunkPos.pack: x low, z high.
            chunk = (x, z)
        return dict(chunk=chunk) if chunk == CHUNK else None
    if kind == "block_update":
        pos = PACKED_CELLS.get(cur.take(8))
        return dict(blocks=[(pos, cur.varint())]) if pos else None
    if kind == "section_blocks_update":
        blocks = [(pos, state) for pos, state in wire.decode_section_blocks(raw).items() if pos in CELLS]
        return dict(blocks=blocks) if blocks else None
    if kind == "add_entity":
        entity, uid = cur.varint(), str(UUID(bytes=cur.take(16)))
        cur.varint()  # registry type; the two real clients check entity type/name and identity
        return dict(entity=entity, uid=uid, pos=struct.unpack(">ddd", cur.take(24)))
    if kind == "remove_entities":
        return dict(removed=[cur.varint() for _ in range(cur.varint())])
    if kind == "set_passengers":
        vehicle = cur.varint()
        return dict(vehicle=vehicle, passengers=[cur.varint() for _ in range(cur.varint())])
    if kind == "damage_event":
        entity, source, cause, direct = (cur.varint() for _ in range(4))
        return dict(entity=entity, source=source, cause=cause - 1, direct=direct - 1)
    if kind == "set_time":
        return dict(game_time=struct.unpack_from(">q", raw)[0])
    if kind == "teleport_entity":
        return dict(entity=cur.varint(), raw=raw.hex())
    if kind in ENTITY_MOVES:
        return _entity_move(kind, cur)
    return {}  # client_tick_end, move_vehicle or respawn


def _entity_move(kind, cur):
    entity, mode = cur.varint(), cur.varint()
    if kind == "entity_position_sync":
        # 26.3: absolute single endpoint or ordered position path (protocol_entities._absolute).
        if mode == 0:
            steps = [(None, struct.unpack(">ddd", cur.take(24)))]
        elif mode == 1:
            count = cur.varint()
            if not 1 <= count <= (len(cur.data) - cur.offset) // 25:
                raise ValueError("invalid 26.3 position path length")
            steps = [(struct.unpack(">ddd", cur.take(24)), cur.varint()) for _ in range(count)]
            steps = [(tick, pos) for pos, tick in steps]
        else:
            raise ValueError("unknown 26.3 position path")
        cur.take(8)  # yaw, pitch
        ground = bool(cur.take(1)[0])
        row = dict(entity=entity, absolute=steps, ground=ground)
    else:
        # 26.3 VecDelta flags: ground bit and optional count of timed signed deltas.
        count = mode >> 1
        if not 0 <= count <= (len(cur.data) - cur.offset) // 7:
            raise ValueError("invalid 26.3 relative path length")
        steps = [(cur.varint() if count else None, struct.unpack(">hhh", cur.take(6)))
                 for _ in range(count or 1)]
        if kind == "move_entity_pos_rot":
            cur.take(2)
        row = dict(entity=entity, deltas=steps, ground=bool(mode & 1))
    if cur.offset != len(cur.data):
        raise ValueError(f"trailing 26.3 {kind} data")
    return row


class ActionWire:
    """One monotonic sequence of unmodified, pre-forwarding packets and input fences."""

    def __init__(self, content):
        reports = content / "reports"
        play = json.loads((reports / "packets.json").read_bytes())["play"]
        kinds = {
            "clientbound": ENTITY_MOVES | {"login", "player_position", "level_chunk_with_light",
                "forget_level_chunk", "block_update", "section_blocks_update", "add_entity", "remove_entities",
                "set_passengers", "damage_event", "set_time", "teleport_entity", "respawn", "move_vehicle"},
            "serverbound": MOVES | {"move_player_status_only", "move_player_rot", "player_input", "attack",
                "accept_teleportation", "client_tick_end", "move_vehicle"},
        }
        self.ids = {d: {play[d]["minecraft:" + name]["protocol_id"]: name for name in names}
                    for d, names in kinds.items()}
        blocks = json.loads((reports / "blocks.json").read_bytes())
        states = {name: next(s["id"] for s in blocks[name]["states"] if s.get("default")) for name in (ROCK, AIR)}
        self.states = states
        self.condition = Condition()
        self.sessions = {}
        self.ticks = {}
        self.rows = []

    def receive(self, conn, phase, packet, raw):
        self.record(conn, phase, packet, raw, "clientbound")

    def send(self, conn, phase, packet, raw):
        self.record(conn, phase, packet, raw, "serverbound")

    def record(self, conn, phase, packet, raw, direction):
        if phase != "play" or (kind := self.ids[direction].get(packet)) is None:
            return
        fields = _fields(kind, raw)
        with self.condition:
            if kind == "login":
                if conn in self.sessions:
                    raise ValueError("repeated Play login in one Java connection")
                self.sessions[conn] = len(self.sessions)
            session = self.sessions.get(conn)
            if session is None or fields is None:
                return
            tick = self.ticks.get(session, 0)
            if kind == "client_tick_end":
                self.ticks[session] = tick + 1
            else:
                self.rows.append(dict(index=len(self.rows), ns=time.monotonic_ns(), conn=session,
                                      tick=tick, kind=kind, direction=direction, **fields))
            self.condition.notify_all()

    def stamp(self):
        with self.condition:
            return dict(index=len(self.rows), ns=time.monotonic_ns(), client_ticks=dict(self.ticks))

    def wait(self, predicate, timeout):
        with self.condition:
            return self.condition.wait_for(predicate, timeout)

    def snapshot(self):
        with self.condition:
            return list(self.rows)


@dataclass
class TerrainHold:
    known: set
    reached: Event = field(default_factory=Event)
    forwarded: Event = field(default_factory=Event)
    evidence: dict = field(default_factory=dict)


class AdmissionProxy(LightWireProxy):
    """For queued trials hold exactly the first support frame and its TCP suffix.

    Forward every byte unmodified. Earlier server frames, the actor's outbound
    stream (including teleport accepts) and the other player never wait here.
    """

    def __init__(self, *args):
        self.pending = None
        self.framed = set()
        self.release_read, self.release_write = socket.socketpair()
        super().__init__(*args)

    @contextmanager
    def queue_support(self):
        # Only a socket accepted AFTER the arm can be framed/held; an old
        # connection might have already forwarded an incomplete frame.
        with self.lock:
            request = TerrainHold(set(self.connections))
            self.pending = request
        try:
            yield request
        finally:
            request.evidence["release_request_ns"] = time.monotonic_ns()
            self.release_write.sendall(b"x")

    def _server_data(self, client, server, conn, buffer, data, phase, compressed, client_buffer):
        request = self.pending
        hold = request is not None and conn not in request.known and not request.forwarded.is_set()
        if not hold and conn not in self.framed:
            return super()._server_data(client, server, conn, buffer, data, phase, compressed, client_buffer)
        self.framed.add(conn)
        buffer.extend(data)
        while buffer:
            try:
                head = Reader(bytes(buffer[:5]))
                length = head.varint()
            except ValueError:
                break
            if not 0 < length <= 16 * 1024 * 1024:
                raise ValueError("invalid Java admission frame length")
            end = head.offset + length
            if len(buffer) < end:
                break
            frame = bytes(buffer[:end])
            del buffer[:end]
            prior = len(conn.events)
            phase, compressed = self._frames(bytearray(frame), conn, phase, compressed)
            if hold and any(r["kind"] == "chunk" and tuple(r["chunk"]) == CHUNK for r in conn.events[prior:]):
                request.evidence.update(held_ns=time.monotonic_ns(), withheld_frame_bytes=len(frame), chunk=CHUNK)
                request.reached.set()
                if not self._await_release(client, server, conn, phase, compressed, client_buffer):
                    return phase, compressed
                client.sendall(frame)
                request.evidence["forwarded_ns"] = time.monotonic_ns()
                request.forwarded.set()
                hold = False
            else:
                client.sendall(frame)
        return phase, compressed

    def _await_release(self, client, server, conn, phase, compressed, client_buffer):
        # Use the shared client-frame path while the support frame is queued.
        deadline = time.monotonic() + 12
        while True:
            ready = select.select([client, self.release_read, self.wake], [], [],
                                  max(0, deadline - time.monotonic()))[0]
            if self.wake in ready:
                return False
            if self.release_read in ready:
                self.release_read.recv(1)
                return True
            if client in ready:
                outgoing = client.recv(65536)
                if not outgoing:
                    raise ConnectionResetError("Java disconnected while support chunk was queued")
                self._client_data(server, conn, outgoing, phase, compressed, client_buffer)
            if time.monotonic() >= deadline:
                raise TimeoutError("withheld Java support frame exceeded its 12-second deadline")

    def close(self):
        try:
            super().close()
        finally:
            self.release_read.close()
            self.release_write.close()


def _xyz(row):
    return tuple(row[k] for k in "xyz")


def _match(row, conn, kind, **fields):
    return row["conn"] == conn and row["kind"] == kind and all(row.get(k) == v for k, v in fields.items())


def _at_base(pos, base):
    return math.dist(pos, base) < .055


def _cells(base):
    x, y, z = map(math.floor, base)
    return {(x, h, z): ROCK if h == y - 1 else AIR for h in range(y - 1, y + 4)}


def _admission(previous, grounded, base, shift, terrain, hold):
    prior_ok = shift == 0 if previous is None else _at_base(previous, (base[0], base[1] - shift, base[2]))
    return (_at_base(grounded, base) and prior_ok and terrain is not None
            and (hold is None or terrain["ns"] <= hold["held_ns"] <= hold["observation_ns"] <
                 hold["release_request_ns"] <= hold["forwarded_ns"]))


def _resident(rows, conn, start, end, expected):
    """Join delivery is a prerequisite, not proof of a subsequent unchanged support."""
    loaded = False
    for row in rows[:end]:
        if row["conn"] != conn:
            continue
        if row["kind"] == "level_chunk_with_light":
            if row["index"] >= start:
                return False  # replacing a chunk during the action is not a grounded control
            loaded = True
        elif row["kind"] in ("forget_level_chunk", "respawn"):
            if row["index"] >= start:
                return False
            loaded = False
        elif row["index"] >= start and any(cell in expected and expected[cell] != state
                                           for cell, state in row.get("blocks", ())):
            return False
    return loaded


def _join_epochs(rows, conn, start, end, hold=None):
    relevant = [r for r in rows[start:end] if r["conn"] == conn]
    terrain = next((r for r in relevant if r["kind"] == "level_chunk_with_light"), None)
    moves = [r for r in relevant if r["kind"] in MOVES]
    corrections, acks, pending, matched = [], [], {}, []
    for row in relevant:
        if row["kind"] == "player_position":
            corrections.append(row)
            pending[row["teleport"]] = row
        elif row["kind"] == "accept_teleportation":
            acks.append(row)
            if (correction := pending.pop(row["teleport"], None)) is not None:
                matched.append(dict(issued=correction["index"], applied=row["index"], applied_pos=row["pos"]))
    queued = None if hold is None else [
        r for r in relevant if hold["held_ns"] <= r["ns"] < hold["forwarded_ns"]
        and r["kind"] in MOVES | {"player_position", "accept_teleportation"}
    ]
    return dict(first_support_chunk=terrain, initial_or_later_position_corrections=corrections,
                correction_acks=acks, matched_corrections=matched, position_events_while_queued=queued,
                moves_before_support_packet=[r for r in moves if terrain is None or r["index"] < terrain["index"]],
                moves_after_support_packet=[r for r in moves if terrain is not None and r["index"] > terrain["index"]],
                foot_cell_updates=[r for r in relevant if r.get("blocks")],
                note="Packet arrival is not Java application: proven solid contact is the MCP support sample.")


def _relative(base, delta):
    # Vanilla VecDeltaCodec quantizes the previous endpoint only on changing axes.
    return tuple((math.floor(p * 4096 + .5) + d) / 4096 if d else p for p, d in zip(base, delta, strict=True))


def _tracked(rows, observer, identity, joined_at, start, end):
    """Use the matching fresh AddEntity as the wire baseline, never the actor's prediction."""
    entity, uid = identity["entity_id"], identity["entity_uuid"]
    pos, samples, uninterrupted = None, [], True
    for row in rows[joined_at:end]:
        if row["conn"] != observer:
            continue
        kind, current = row["kind"], row["index"] >= start
        if _match(row, observer, "add_entity", entity=entity, uid=uid):
            uninterrupted &= not current
            pos = row["pos"]
        elif entity in row.get("removed", ()) or kind == "respawn" or (
                row.get("entity") == entity and kind in ("teleport_entity", "add_entity")):
            uninterrupted &= not current
            pos = None
        elif pos is not None and row.get("entity") == entity and kind in ENTITY_MOVES:
            path = row.get("absolute") or row["deltas"]
            for step, (offset, value) in enumerate(path):
                pos = value if "absolute" in row else _relative(pos, value)
                if current:
                    samples.append(dict(index=row["index"], step=step, offset=offset, pos=pos,
                                        ground=row["ground"] and step == len(path) - 1, kind=kind))
    return uninterrupted and pos is not None, samples


def _arc(positions, base):
    """A vertical impulse, ascent, descent and first return to the original footprint."""
    bx, by, bz = base
    air = []
    for p in positions:
        x, y, z = p["pos"]
        if math.hypot(x - bx, z - bz) > .08 or not by - .04 <= y <= by + 1.6:
            return False
        if y > by + .045:
            if p["ground"]:
                return False
            air.append(y)
        elif air and p["ground"]:
            apex = max(range(len(air)), key=air.__getitem__)
            return (_at_base(p["pos"], base) and 0 < apex < len(air) - 1
                    and air[apex] > by + .55 and air[apex] - air[-1] > .15
                    and all(b + .025 >= a for a, b in zip(air[:apex], air[1:apex + 1]))
                    and all(b <= a + .025 for a, b in zip(air[apex:], air[apex + 1:])))
    return False


def _jump_input(rows, conn):
    keys = [r for r in rows if _match(r, conn, "player_input")]
    if [r["keys"] for r in keys] != [JUMP, 0]:
        return None
    down, up = keys
    if not 1 <= up["tick"] - down["tick"] <= 8:
        return None
    return down


def _ordered_positions(outbound, tracked, base):
    """Allow an observer to omit intermediate reports, but not reverse their order."""
    cursor = 0
    for sample in tracked:
        if _at_base(sample["pos"], base):
            continue
        while cursor < len(outbound) and math.dist(outbound[cursor]["pos"], sample["pos"]) > .11:
            cursor += 1
        if cursor == len(outbound) or outbound[cursor]["index"] >= sample["index"]:
            return False
    return True


def _same_identity(row, identity):
    return row is not None and all(row.get(k) == identity[k] for k in ("entity_id", "entity_uuid"))


def _jump_checks(rows, actor, viewer, identity, joined_at, start, end, expected, base, client_samples,
                 actor_after, server_before, server_after, peer_after):
    window = rows[start:end]
    press = _jump_input(window, actor)
    # Keep both Pos and PosRot. A status-only ground bit can close the last
    # explicit position, but cannot invent an ascent or a return coordinate.
    outbound = []
    for row in window:
        if press is None or row["conn"] != actor or row["index"] < press["index"]:
            continue
        if row["kind"] in MOVES:
            outbound.append(row)
        elif row["kind"] in ("move_player_rot", "move_player_status_only") and row["ground"] and outbound:
            outbound.append(row | {"pos": outbound[-1]["pos"]})
    continuity, tracked = _tracked(rows, viewer, identity, joined_at, start, end)
    after_press = [sample for sample in tracked if press is not None and sample["index"] > press["index"]]
    same_support = all(_resident(rows, conn, start, end, expected) for conn in (actor, viewer))
    actor_id = identity["entity_id"]
    mounts = {}
    for row in rows[joined_at:start]:
        if _match(row, actor, "set_passengers"):
            mounts[row["vehicle"]] = row["passengers"]
    barefoot = (not any(actor_id in occupants for occupants in mounts.values())
                and not any((r["kind"] == "move_vehicle" and r["conn"] == actor)
                            or actor_id in r.get("passengers", ()) for r in window))
    corrections = [r for r in window if _match(r, actor, "player_position")]
    sent_arc = _arc(outbound, base)
    authority = (same_support and barefoot and not corrections and sent_arc and continuity
                 and _arc(after_press, base) and _ordered_positions(outbound, after_press, base)
                 and _at_base(server_before, base) and _at_base(server_after, base))
    midair = [s for s in client_samples if _same_identity(s["peer"], identity) and press is not None
              and s["before"]["index"] > press["index"] and _xyz(s["peer"])[1] > base[1] + .45
              and any(p["index"] < s["after"]["index"] and math.dist(p["pos"], _xyz(s["peer"])) < .32
                      for p in after_press)]
    checks = dict(jump_stayed_on_resident_footing=same_support,
                  jump_used_one_on_foot_space_press=press is not None and barefoot,
                  jump_outgoing_pos_and_landing=sent_arc,
                  jump_server_published_matching_arc=authority,
                  jump_second_java_saw_rise_and_return=authority and bool(midair) and actor_after is not None
                      and _same_identity(peer_after, identity)
                      and _at_base(_xyz(actor_after), base) and _at_base(_xyz(peer_after), base),
                  jump_without_player_position_correction=not corrections)
    return checks, dict(press=press, outgoing=outbound, tracked=tracked, midair_samples=midair,
                        player_position_corrections=corrections)


def _hit_checks(rows, actor, viewer, actor_id, target_id, hp_before, hp_after, actor_hp, viewer_hp):
    attacks = [r for r in rows if _match(r, actor, "attack")]
    sent = len(attacks) == 1 and attacks[0]["entity"] == target_id
    damage = [r for r in rows if _match(r, viewer, "damage_event", entity=target_id,
                                         cause=actor_id, direct=actor_id)
              and sent and r["index"] > attacks[0]["index"]]
    registered = sent and 0 < hp_after < hp_before
    return dict(hit_outgoing_one_attack_at_target=sent,
                hit_server_damaged_target=registered,
                hit_second_java_saw_same_damage=registered and len(damage) == 1 and viewer_hp == actor_hp == hp_after,
                hit_without_player_position_correction=not any(_match(r, actor, "player_position") for r in rows))


COUNTERS = (("network", "input_drops"), ("pump_skipped_ticks",), ("pump_stale_skipped_ticks",))


def _stats(server):
    before = time.monotonic_ns()
    try:
        data = server.dashboard_full_stats()
    except (OSError, ValueError) as error:
        return dict(request_ns=before, response_ns=time.monotonic_ns(), unavailable=str(error))
    counters = {}
    for path in COUNTERS:
        source = data
        for key in path:
            source = source.get(key) if isinstance(source, dict) else None
        if type(source) is int and source >= 0:
            counters[".".join(path)] = source
    return dict(request_ns=before, response_ns=time.monotonic_ns(), counters=counters,
                simulation_tick=data.get("simulation_tick"))


def _stats_window(before, after):
    deltas = {}
    for field in map(".".join, COUNTERS):
        a, b = (sample.get("counters", {}).get(field) for sample in (before, after))
        deltas[field] = b - a if a is not None and b is not None and a <= b else None
    a, b = (sample.get("simulation_tick") for sample in (before, after))
    elapsed_ns = after["response_ns"] - before["response_ns"]
    return dict(before=before, after=after, delta=deltas,
                simulation_ticks_per_wall_second=(b - a) * 1e9 / elapsed_ns
                    if type(a) is int and type(b) is int and a <= b and elapsed_ns > 0 else None,
                scope="process-wide /stats counters; null means unavailable or reset, not zero")


def _require(condition, explanation):
    if not condition:
        raise RuntimeError(f"{SCENARIO} fixture/evidence: {explanation}")


def _ready(state, i, pos):
    p = state.get("player")
    return (state.get("in_play") and state["dimension"] == "minecraft:overworld" and p is not None
            and p["name"] == pair.NAMES[i] and p["game_mode"] == "survival" and p["health"] > 0
            and p["on_ground"] and not p["in_water"] and math.dist(_xyz(p), pos) < .055
            and not state["screen"]["open"] and not state["overlay"]["open"])


class Scene:
    def __init__(self, gate, server, players, proxy, trace, group):
        self.gate, self.server, self.proxy, self.trace = gate, server, proxy, trace
        self.actor, self.viewer = players
        self.group = group
        self.cases = gate.report["cases"] = {}
        self.outcomes = gate.report["outcomes"] = {}

    def command(self, text, *, fixture=False):
        self.gate.remaining()
        if fixture:
            self.gate.report["fixture_commands"].append(text)
        reply = self.server.command(text)
        self.gate.report["console"].append(reply)
        return reply

    def data(self, entity, field):
        reply = self.command(f"data get entity {entity} {field}")
        match = re.search(r"has the following entity data: ([^\r\n]+)", reply)
        _require(match is not None, f"authoritative {entity}.{field} unavailable: {reply!r}")
        return match[1].strip()

    def position(self):
        answer = self.data(pair.NAMES[0], "Pos")
        _require(answer.startswith("[") and answer.endswith("]"), f"unexpected Pos: {answer!r}")
        pos = tuple(float(value.strip().rstrip("dD")) for value in answer[1:-1].split(","))
        _require(len(pos) == 3 and all(map(math.isfinite, pos)), f"invalid Pos: {pos}")
        return pos

    def health(self, uid):
        hp = float(self.data(uid, "Health").rstrip("fFdD"))
        _require(math.isfinite(hp), f"invalid {uid} Health")
        return hp

    def census(self, probe):
        rows = probe.call("minecraft_list_entities", {"radius": 12, "limit": 32})
        _require(not rows["truncated"], "Java entity census truncated")
        return rows["entities"]

    def entity(self, probe, uid, kind):
        rows = [r for r in self.census(probe) if r["entity_uuid"] == uid and r["entity_type"] == kind
                and not r["local_player"]]
        _require(len(rows) <= 1, f"duplicate Java entity {uid}")
        return rows[0] if rows else None

    def peer(self, identity):
        row = self.entity(self.viewer, identity["entity_uuid"], "minecraft:player")
        return row if _same_identity(row, identity) and row["name"] == pair.NAMES[0] else None

    def wire_rows(self):
        _require(not self.proxy.errors, f"wire capture error: {self.proxy.errors}")
        return self.trace.snapshot()

    def connect(self, probe):
        probe.call("minecraft_connect", {"server_addr": self.proxy.address})
        wait_play(probe)

    def support(self, probe, cells):
        read = {pos: probe.call("minecraft_read_block", dict(zip("xyz", pos))) for pos in cells}
        _require(all(row["block_id"] == cells[pos] and row["fluid"]["empty"]
                     for pos, row in read.items()), "client did not see stone, dry feet and jump clearance")
        return [dict(pos=pos, block=row) for pos, row in read.items()]

    def server_support(self, cells):
        for point, block in cells.items():
            pos = " ".join(map(str, point))
            _require("test passed" in self.command(f"execute if block {pos} {block}").lower(),
                     f"server fixture cell {point} is not {block}")

    def lower_support(self, base):
        y = math.floor(base[1])
        self.command(f"fill 167 {y - 1} 167 170 {y - 1} 172 {ROCK}", fixture=True)
        self.command(f"fill 167 {y} 167 170 {y} 172 {AIR}", fixture=True)

    def setup(self, scenario):
        _require(not any(p.observe(outside_play=True)["in_play"] for p in (self.actor, self.viewer)),
                 "first-login profiles must start disconnected")
        self.connect(self.viewer)
        self.viewer.call("minecraft_wait_for_loaded_block", dict(x=168, y=143, z=168,
                                                                  timeout_seconds=self.viewer.remaining(limit=20)))
        for step in scenario["steps"]:
            self.command(step["cmd"], fixture=True)
        self.server_support(_cells(VIEW))
        viewer = self.viewer.wait(lambda s: _ready(s, 1, VIEW), "observer_ready", timeout_seconds=15)["player"]
        self.gate.report["observer_fixture"] = dict(player=viewer, support=self.support(self.viewer, _cells(VIEW)))
        logins = [r for r in self.wire_rows() if r["kind"] == "login"]
        _require(len(logins) == 1 and logins[0]["entity"] == viewer["entity_id"], "actor already had a Play connection")
        self.viewer_conn = logins[0]["conn"]
        self.window, _ = pair._windows(self.group)
        self.env = {**os.environ, "DISPLAY": self.group["display"]}

    def summon(self, uid, target):
        self.command(f'summon {COW} {" ".join(map(str, target))} '
                     f'{{UUID:"{uid}",NoAI:1b,PersistenceRequired:1b}}', fixture=True)
        self.viewer.wait(lambda _: self.entity(self.viewer, uid, COW) is not None,
                         "observer_received_fresh_cow", timeout_seconds=12, record=False)
        _require(self.health(uid) == 10, "fresh cow did not start with full health")

    def queued_connect(self, record):
        with self.proxy.queue_support() as request:
            record["terrain_hold"] = request.evidence
            self.actor.call("minecraft_connect", {"server_addr": self.proxy.address})
            if not request.reached.wait(self.gate.remaining(limit=12)):
                self.wire_rows()
                raise TimeoutError(f"{SCENARIO}: no support frame reached the armed queue")
            before = self.trace.stamp()
            state = self.actor.observe(outside_play=True)
            after = self.trace.stamp()
            request.evidence.update(observation_ns=after["ns"], before_observe=before, after_observe=after,
                                    actor_in_play=state["in_play"], actor_player=state.get("player"),
                                    screen=state.get("screen"), overlay=state.get("overlay"))
        if not request.forwarded.wait(self.gate.remaining(limit=5)):
            self.wire_rows()
            raise TimeoutError(f"{SCENARIO}: withheld support frame was not forwarded")
        wait_play(self.actor)

    def join(self, label, case, previous):
        base = case["base"]
        before = _stats(self.server)
        mark = self.trace.stamp()
        record = case["connect"] = dict(mark=mark, previous_server_position=None if previous is None else previous[2])
        if case["queued"]:
            self.queued_connect(record)
        else:
            self.connect(self.actor)
        try:
            actor = self.actor.wait(lambda s: _ready(s, 0, base), label + "_ground_contact",
                                    timeout_seconds=15, record=False)["player"]
        except ObservationDeadlineExpired:
            rows = self.wire_rows()
            player = record["last_healthy_sample"] = self.actor.observe()
            actor_ids = [r["conn"] for r in rows[mark["index"]:] if r["kind"] == "login" and
                         r["entity"] == player["player"]["entity_id"]]
            if len(actor_ids) == 1:
                record["epochs"] = _join_epochs(rows, actor_ids[0], mark["index"], len(rows), record.get("terrain_hold"))
            record["stats"] = _stats_window(before, _stats(self.server))
            self.gate.check(label + "_joined_on_solid_support", False)
            raise
        record.update(player=actor, local_solid_support=self.support(self.actor, _cells(base)),
                      contact=self.trace.stamp(), stats=_stats_window(before, _stats(self.server)))
        rows = self.wire_rows()
        login = [r for r in rows[mark["index"]:] if r["kind"] == "login" and r["entity"] == actor["entity_id"]]
        _require(len(login) == 1 and login[0]["conn"] != self.viewer_conn, "missing unique actor session")
        conn = login[0]["conn"]
        record["session"] = conn
        _require(previous is None or (previous[0] != conn and previous[1]["entity_uuid"] == actor["entity_uuid"]),
                 "reconnect must be a new wire session of the same actor")
        viewer = self.viewer.wait(lambda s: _ready(s, 1, VIEW) and (peer := self.peer(actor)) is not None
                                  and _at_base(_xyz(peer), base), label + "_viewer_has_joined_actor", timeout_seconds=10,
                                  record=False)
        _require(viewer["player"]["entity_uuid"] != actor["entity_uuid"], "viewer must be another Java player")
        return conn, actor, mark["index"]

    def focus(self, pointer):
        subprocess.run(["xdotool", "windowraise", str(self.window), "windowfocus", str(self.window)],
                       env=self.env, timeout=5, check=True)
        pointer.move(pair.SIZES[0][0] // 2, pair.SIZES[0][1] // 2)

    def fenced(self, start):
        # Two fresh observer game clocks bound missing publications. Neither TCP ingress
        # nor a successful MCP call is a server tick or proof the action took effect.
        cursor, first = start, None

        def advanced():
            nonlocal cursor, first
            while cursor < len(self.trace.rows):
                row = self.trace.rows[cursor]
                cursor += 1
                if _match(row, self.viewer_conn, "set_time"):
                    if first is None:
                        first = row["game_time"]
                    elif row["game_time"] > first:
                        return True
            return False

        if not self.trace.wait(advanced, self.gate.remaining(limit=10)):
            self.wire_rows()
            raise TimeoutError(f"{SCENARIO}: no advancing observer server clock after input")
        self.gate.remaining()

    def space(self, conn):
        def key(name, action):
            subprocess.run(["xdotool", "keydown" if action == "down" else "keyup", name],
                           env=self.env, timeout=5, check=True)

        with _held(key, "space"):
            ready = self.trace.stamp()["client_ticks"].get(conn, 0)
            if not self.trace.wait(lambda: self.trace.ticks.get(conn, 0) >= ready + 2,
                                   self.gate.remaining(limit=3)):
                raise TimeoutError(f"{SCENARIO}: Java client tick did not advance during Space")

    def jump(self, case, conn, actor, joined_at):
        base = case["base"]
        expected = {cell: self.trace.states[block] for cell, block in _cells(base).items()}
        record = case["jump"] = dict(viewer_samples=[], server_before=self.position())
        stats = _stats(self.server)
        start = self.trace.stamp()
        record["start"] = start
        rows = self.wire_rows()
        ix = start["index"]
        admission = case["connect"]
        hold = admission.get("terrain_hold")
        epochs = admission["epochs"] = _join_epochs(rows, conn, joined_at, ix, hold)
        admitted = _admission(admission["previous_server_position"], record["server_before"], base,
                              case["shift"], epochs["first_support_chunk"], hold)
        self.gate.check(case["label"] + "_joined_on_solid_support",
                        admitted and _resident(rows, conn, ix, ix, expected))
        self.gate.check(case["label"] + "_initial_position_exchange_observed", bool(epochs["matched_corrections"]))
        with ThreadPoolExecutor(max_workers=1, thread_name_prefix="java-space") as executor:
            pressed = executor.submit(self.space, conn)
            # Sample the *other Java client* through the gesture, not merely its input stream.
            for _ in range(14):
                self.viewer.call("minecraft_wait_ticks", {"ticks": 1})
                before = self.trace.stamp()
                peer = self.peer(actor)
                after = self.trace.stamp()
                record["viewer_samples"].append(dict(before=before, after=after, peer=peer))
            pressed.result()
        self.fenced(self.trace.stamp()["index"])
        a = self.actor.observe()
        v = self.viewer.observe()
        local_after = a["player"] if _ready(a, 0, base) else None
        peer_after = self.peer(actor) if _ready(v, 1, VIEW) else None
        record.update(server_after=self.position(), actor_after=a["player"], viewer_after=v["player"],
                      peer_after=peer_after, end=self.trace.stamp(), stats=_stats_window(stats, _stats(self.server)))
        checks, detail = _jump_checks(self.wire_rows(), conn, self.viewer_conn, actor, joined_at, ix,
                                      record["end"]["index"], expected, base, record["viewer_samples"],
                                      local_after, record["server_before"], record["server_after"], peer_after)
        record.update(detail)
        return checks

    def aim_hit(self, uid, base, pointer):
        self.actor.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": -75})
        self.actor.wait(lambda s: s["target"]["type"] in ("none", "miss"), "empty_ray_for_mouse_capture",
                        timeout_seconds=5, record=False)
        # Recapture mouse after a GUI/focus transition without spending the one melee click.
        pointer.button(True, 3)
        pointer.button(False, 3)
        self.actor.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 21})
        aimed = self.actor.wait(lambda s: _ready(s, 0, base) and s["target"]["type"] == "entity"
                                and s["target"]["entity_uuid"] == uid, "crosshair_on_reachable_cow",
                                timeout_seconds=8, record=False)
        _require(aimed["selected_item"]["count"] == 0, "hit must use the empty main hand")
        return aimed["target"]

    def hit(self, case, conn, actor, uid, pointer):
        base = case["base"]
        record = case["hit"] = dict(ray=self.aim_hit(uid, base, pointer))
        target = self.entity(self.actor, uid, COW)
        seen = self.entity(self.viewer, uid, COW)
        hp = self.health(uid)
        record["actor_server_position"] = self.position()
        _require(target is not None and seen is not None and target["entity_id"] == seen["entity_id"]
                 and math.dist(_xyz(target), case["target_pos"]) < .1 and .75 < math.dist(base, _xyz(target)) < 2.8
                 and _at_base(record["actor_server_position"], base)
                 and target["health"] == seen["health"] == hp == 10, "no fresh, reachable, shared cow on steady footing")
        stats = _stats(self.server)
        start = self.trace.stamp()
        record.update(target_before=target, viewer_target_before=seen, server_health_before=hp, start=start)
        pointer.button(True)
        pointer.button(False)
        self.fenced(start["index"])
        actor_target, viewer_target = self.entity(self.actor, uid, COW), self.entity(self.viewer, uid, COW)
        after = self.health(uid)
        end = self.trace.stamp()
        rows = self.wire_rows()[start["index"]:end["index"]]
        record.update(actor_target_after=actor_target, viewer_target_after=viewer_target, server_health_after=after,
                      end=end, stats=_stats_window(stats, _stats(self.server)),
                      events=[r for r in rows if r["kind"] in ("attack", "damage_event", "player_position")])
        def observed_hp(row):
            return row["health"] if row is not None and row["entity_id"] == target["entity_id"] else None

        checks = _hit_checks(rows, conn, self.viewer_conn, actor["entity_id"], target["entity_id"], hp, after,
                             observed_hp(actor_target), observed_hp(viewer_target))
        record["observer_frame"] = capture_java(self.viewer, self.viewer.artifact_dir, case["label"] + "-after-hit")
        return checks

    def disconnect(self, conn, identity, case):
        start = self.trace.stamp()["index"]
        self.actor.call("minecraft_disconnect")
        self.actor.wait(lambda s: not s["in_play"], "actor_left_play", outside_play=True, timeout_seconds=12)
        self.viewer.wait(lambda s: _ready(s, 1, VIEW)
                         and any(identity["entity_id"] in r["removed"] for r in self.wire_rows()[start:]
                                 if _match(r, self.viewer_conn, "remove_entities"))
                         and self.entity(self.viewer, identity["entity_uuid"], "minecraft:player") is None,
                         "observer_saw_actor_depart", timeout_seconds=10)
        case["departure"] = dict(conn=conn, actor=identity, mark=start)

    def score(self, label, checks):
        outcomes = {f"{label}_{name}": verdict for name, verdict in checks.items()}
        self.outcomes.update(outcomes)
        self.gate.report["assertions"].update(outcomes)

    def play(self, scenario):
        self.setup(scenario)
        previous, base = None, START
        with closing(Pointer(dict(display=self.group["display"], window_id=self.window))) as pointer:
            for i, (label, queued, shift) in enumerate(LEGS, start=1):
                uid = f"00000000-0000-4000-8000-{i:012d}"
                base = (base[0], base[1] + shift, base[2])
                target = (base[0], base[1], base[2] + 2.25)
                case = self.cases[label] = dict(label=label, queued=queued, shift=shift, base=base,
                                               target_pos=target, target_uuid=uid)
                if shift:
                    self.lower_support(base)
                self.server_support(_cells(base) | {(168, math.floor(base[1]) - 1, 170): ROCK})
                self.support(self.viewer, _cells(base))
                self.summon(uid, target)
                conn, actor, joined_at = self.join(label, case, previous)
                self.focus(pointer)
                checks = self.jump(case, conn, actor, joined_at)
                case["assertions"] = checks
                self.score(label, checks)
                # A missing jump need not suppress an independent healthy hit.
                landed = _ready(self.actor.observe(), 0, base) and _at_base(case["jump"]["server_after"], base)
                if not landed:
                    case["hit_unexercised"] = "no return to verified floor; no forced recovery or retry"
                    break
                checks.update(self.hit(case, conn, actor, uid, pointer))
                self.score(label, checks)
                if i < len(LEGS):
                    departure_pos = self.position()
                    self.disconnect(conn, actor, case)
                    self.command(f"kill {uid}", fixture=True)
                    previous = (conn, actor, departure_pos)


def run(ctx: ProfileContext, scenario: dict) -> dict:
    root = (ctx.artifact_dir / SCENARIO).resolve()
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 300, SCENARIO)
    gate.report["scope"] = ("Two fresh private Java 26.3 profiles; the actor has no setup teleport. "
                            "Same versus lowered support, directly delivered versus one deliberately queued support frame. "
                            "Wire samples precede forwarding; viewer Java MCP samples are separately bracketed. "
                            "No claim about historical timing, current recurrence, or causal attribution to counters.")
    path = root / "action-wire.json"
    gate.report["action_wire"] = str(path)
    try:
        with gate:
            trace = ActionWire(pair.vanilla_content())
            try:
                with pair.launch(ctx, scenario, gate, receive=trace.receive, send=trace.send, required_tools=TOOLS,
                                 spawn=SPAWN, connect_on_start=False, proxy_type=AdmissionProxy
                                 ) as (server, players, group, proxy):
                    Scene(gate, server, players, proxy, trace, group).play(scenario)
            finally:
                if root.is_dir():
                    path.write_text(json.dumps(trace.snapshot()) + "\n")
            outcomes = gate.report["outcomes"]
            for name, passed in outcomes.items():
                gate.check(name, passed)
            _require(all("hit" in gate.report["cases"].get(label, {}) for label, _, _ in LEGS),
                     "first login and every support/delivery rejoin require a witnessed jump and hit")
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "screenshots": gate.report["screenshots"],
            "seed": scenario["seed"], "client_evidence": ctx.client_evidence}
