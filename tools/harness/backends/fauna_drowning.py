"""Zombie conversion witnessed by the two clients of the fauna profile."""
from __future__ import annotations

import re
import struct
import uuid
from threading import Event

from ..protocol_entities import _Cursor, _skip_metadata_value
from ..protocol_observations import decode_stack
from .fauna_float import _blocks, _ticks

SCENARIO = "drowned-conversion"
ASSERTION = "submerged_zombie_replaced_with_equipment"
CELLS = {"wet": 8, "drained": 11, "no_ai": 14}


class Witness:
    def __init__(self, packets, types, items):
        self.packets = packets
        self.types = {value: name for name, value in types.items()}
        self.items = items
        self.entities = set()
        self.events = []
        self.marker = b""
        self.delivered = Event()

    def observe(self, _wire, phase, packet_id, raw):
        kind = self.packets.get(packet_id)
        if phase != "play" or kind is None:
            return
        if kind == "system_chat":
            if self.marker and self.marker in raw:
                self.delivered.set()
            return
        cur = _Cursor(raw)
        if kind == "remove_entities":
            for entity in [cur.varint() for _ in range(cur.varint())]:
                if entity in self.entities:
                    self.entities.remove(entity)
                    self.events.append({"event": "remove", "id": entity})
            cur.end()
            return
        entity = cur.varint()
        if kind == "add_entity":
            identity = str(uuid.UUID(bytes=cur.take(16)))
            species = self.types.get(cur.varint())
            if species in ("zombie", "drowned"):
                pos = struct.unpack(">ddd", cur.take(24))
                if int(pos[0]) in CELLS.values() and abs(pos[2] - 8.5) < 1:
                    self.entities.add(entity)
                    self.events.append({"event": "spawn", "id": entity, "uuid": identity,
                                        "species": species, "pos": pos})
            return
        if entity not in self.entities:
            return
        if kind == "set_equipment":
            worn = {}
            while True:
                slot = cur.u8()
                stack, cur.off = decode_stack(cur.data, cur.off)
                worn[slot & 127] = [self.items[stack["item_id"]], stack["count"]] if stack else None
                if not slot & 128:
                    break
            cur.end()
            self.events.append({"event": "equipment", "id": entity, "worn": worn})
        elif kind == "set_entity_data":
            flags = {}
            while (index := cur.u8()) != 255:
                field_type = cur.varint()
                if field_type == 8:
                    value = cur.u8()
                    if value not in (0, 1):
                        raise ValueError(f"invalid boolean metadata {value}")
                    flags[index] = bool(value)
                else:
                    _skip_metadata_value(cur, field_type)
            cur.end()
            self.events.append({"event": "metadata", "id": entity, "flags": flags})


def _selector(species, x):
    return f"@e[type=minecraft:{species},x={x},y=144,z=8,dx=0,dy=4,dz=0,limit=1]"


def _snapshot(server):
    result = {}
    for case, x in CELLS.items():
        result[case] = {}
        for species in ("zombie", "drowned"):
            nbt = server.query(f"data get entity {_selector(species, x)}")
            if "No entity was found" in nbt:
                continue
            if "has the following entity data:" not in nbt:
                raise RuntimeError(f"cannot read {case} {species}: {nbt}")
            result[case][species] = nbt
    return result


def _sprint(server, count):
    before = _ticks(server)
    if count > 1:
        server.console(f"tick sprint {count - 1}", "tick sprint finished", 120)
    advanced = _ticks(server) - before
    if advanced == count - 1:
        server.command("tick step 1")
        advanced = _ticks(server) - before
    if advanced != count:
        raise RuntimeError(f"sprint expected {count} ticks, observed {advanced}")


def _fence(server, witnesses, label):
    marker = f"drowned-{label}"
    for witness in witnesses.values():
        witness.delivered.clear()
        witness.marker = marker.encode()
    server.command(f'tellraw @a {{"text":"{marker}"}}')
    for role, witness in witnesses.items():
        if not witness.delivered.wait(10):
            raise RuntimeError(f"{role} did not receive {marker}")


def _initial_witness(witness):
    spawns = [event for event in witness.events if event["event"] == "spawn"]
    selected = {}
    for case, x in CELLS.items():
        matches = [event for event in spawns if int(event["pos"][0]) == x
                   and event["species"] == "zombie"]
        if len(matches) != 1:
            raise RuntimeError(f"{case} zombie not tracked exactly once: {spawns}")
        selected[case] = (matches[0]["id"], matches[0]["uuid"])
    wet_id = selected["wet"][0]
    worn = [stack for event in witness.events
            if event["event"] == "equipment" and event["id"] == wet_id
            for stack in event["worn"].values()]
    if ["minecraft:golden_sword", 1] not in worn or ["minecraft:iron_boots", 1] not in worn:
        raise RuntimeError(f"initial equipment not tracked: {worn}")
    return selected


def _wire_verdict(witness):
    spawns = [event for event in witness.events if event["event"] == "spawn"]
    by_cell = {(int(event["pos"][0]), event["species"]): event for event in spawns}
    if any(sum(int(event["pos"][0]) == CELLS["wet"] and event["species"] == species
               for event in spawns) != 1 for species in ("zombie", "drowned")):
        return False
    old = by_cell.get((CELLS["wet"], "zombie"))
    new = by_cell.get((CELLS["wet"], "drowned"))
    dry = by_cell.get((CELLS["drained"], "zombie"))
    no_ai = by_cell.get((CELLS["no_ai"], "zombie"))
    if not all((old, new, dry, no_ai)):
        return False
    if old["id"] == new["id"] or old["uuid"] == new["uuid"]:
        return False
    removed = [event["id"] for event in witness.events if event["event"] == "remove"]
    if removed.count(old["id"]) != 1:
        return False
    for mob in (old, new):
        worn = [stack for event in witness.events
                if event["event"] == "equipment" and event["id"] == mob["id"]
                for stack in event["worn"].values()]
        if ["minecraft:golden_sword", 1] not in worn or ["minecraft:iron_boots", 1] not in worn:
            return False
    def flags(mob):
        return [event["flags"][18] for event in witness.events
                if event["event"] == "metadata" and event["id"] == mob["id"]
                and 18 in event["flags"]]
    return True in flags(old) and flags(dry)[-2:] == [True, False] and True not in flags(no_ai)


def scene(server, java, ctl, artifact, witnesses, report):
    for command in ("fill 2 143 2 17 143 17 minecraft:stone",
                    "fill 2 144 2 17 151 17 minecraft:air"):
        server.command(command)
    java.teleport_to(8.5, 146, 13.5)
    java.look_at(8.5, 145, 8.5)
    server.command("teleport HzWitness 8.5 145.5 12.5")
    ctl("look-at", 8.5, 145, 8.5)
    server.command("tick freeze")
    for case, x in CELLS.items():
        no_ai = "NoAI:1b," if case == "no_ai" else ""
        for command in (
            f"fill {x-1} 143 7 {x+1} 148 9 minecraft:glass outline",
            f"fill {x} 144 8 {x} 147 8 minecraft:water",
            f"summon minecraft:zombie {x}.5 144 8.5 {{{no_ai}Health:7f,PersistenceRequired:1b}}",
        ):
            server.command(command)
        _blocks(server, ((x, 145, 8, "water[level=0]"),))
        if case == "wet":
            for slot, item in (("weapon.mainhand", "golden_sword"), ("armor.feet", "iron_boots")):
                server.command(f"item replace entity {_selector('zombie', x)} {slot} with minecraft:{item}")
    baseline = _snapshot(server)
    if any(set(row) != {"zombie"} for row in baseline.values()):
        raise RuntimeError(f"fixture zombies not established: {baseline}")
    if any(name not in baseline["wet"]["zombie"] for name in ("golden_sword", "iron_boots")):
        raise RuntimeError(f"fixture equipment not established: {baseline['wet']}")
    _fence(server, witnesses, "spawn")
    initial = {role: _initial_witness(witness) for role, witness in witnesses.items()}
    if initial["java"] != initial["horizon"]:
        raise RuntimeError(f"clients tracked different initial identities: {initial}")
    report["baseline"] = baseline
    report["phases"] = []
    start = _ticks(server)
    previous = 0
    for target in (599, 600, 601, 602, 899, 900, 901, 904):
        _sprint(server, target - previous)
        if _ticks(server) != start + target:
            raise RuntimeError(f"world did not advance exactly {target} ticks")
        _blocks(server, ((8, 145, 8, "water[level=0]"), (8, 146, 8, "water[level=0]")))
        report["phases"].append({"tick": target, "trials": _snapshot(server)})
        if target == 601:
            ctl("screenshot", artifact / "horizon" / "wet-zombie.png")
        if target == 602:
            server.command("fill 11 144 8 11 147 8 minecraft:air")
            _blocks(server, ((11, 145, 8, "air"),))
        previous = target
    _fence(server, witnesses, "final")
    ctl("wait-for", "chat", "drowned-final", "--since", 0, "--timeout", 20)
    report["wire"] = {role: witness.events for role, witness in witnesses.items()}
    final = report["phases"][-1]["trials"]
    phases = {phase["tick"]: phase["trials"]["wet"] for phase in report["phases"]}

    def has_clock(tick, field, value):
        return re.search(rf"\b{field}:\s*{value}\b", phases[tick].get("zombie", "")) is not None

    spawns = [event for event in witnesses["horizon"].events
              if event["event"] == "spawn" and event["species"] == "drowned"
              and int(event["pos"][0]) == CELLS["wet"]]
    java_spawns = [event for event in witnesses["java"].events
                   if event["event"] == "spawn" and event["species"] == "drowned"
                   and int(event["pos"][0]) == CELLS["wet"]]
    same_successor = (len(spawns) == len(java_spawns) == 1
                      and (spawns[0]["id"], spawns[0]["uuid"])
                      == (java_spawns[0]["id"], java_spawns[0]["uuid"]))
    new_id = spawns[0]["id"] if len(spawns) == 1 else None
    if new_id is not None:
        java.call("minecraft_wait_for_visible_entity",
                  {"entity_type": "minecraft:drowned", "radius": 32, "timeout_seconds": 20})
    report["horizon_entities"] = ctl("entities")
    report["java_entities"] = java.call("minecraft_list_entities", {"radius": 32, "limit": 128})
    horizon = report["horizon_entities"]["entities"]
    java_entities = report["java_entities"]["entities"]
    report["assertions"][ASSERTION] = (
        has_clock(599, "InWaterTime", 599)
        and has_clock(600, "DrownedConversionTime", 300)
        and has_clock(900, "DrownedConversionTime", 0)
        and set(phases[901]) == {"drowned"}
        and "Health: 20.0f" in phases[901]["drowned"]
        and set(final["wet"]) == {"drowned"}
        and set(final["drained"]) == {"zombie"}
        and set(final["no_ai"]) == {"zombie"}
        and same_successor
        and all(_wire_verdict(witness) for witness in witnesses.values())
        and any(row.get("id") == new_id and row.get("type") == "minecraft:drowned"
                for row in horizon)
        and any(row.get("entity_id") == new_id and row.get("entity_type") == "minecraft:drowned"
                for row in java_entities)
    )
    if not report["assertions"][ASSERTION]:
        raise AssertionError(f"{SCENARIO} assertion failed: {ASSERTION}")
    ctl("screenshot", artifact / "horizon" / "converted-drowned.png")
