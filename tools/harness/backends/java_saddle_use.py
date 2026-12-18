"""Stock Java 26.3 saddle use: real inputs, server custody and clean reopen."""
from __future__ import annotations

from contextlib import closing
import json
import math
import os
from pathlib import Path
import subprocess

from .. import runtime
from ..battle_crash import fields, simulation_tick
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from ..protocol_observations import decode_stack
from .battle_recovery import nbt_uuid
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_matrix import PORT_RANGE
from .java_p5 import acquire_window, capture
from .light_wire import LightWireProxy, Reader
from .probe_steps import ObservationDeadlineExpired, ProbeSteps, container_slot
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .village_autonomy_qa import _snbt_parts

PLAYER = "JMatrix00"
SADDLE = "minecraft:saddle"
ONE = (SADDLE, 1)
OFFHAND = 40  # Java Inventory indices, not player menu slot 45.
SADDLE_SLOT = 7  # EquipmentSlot.SADDLE, distinct from horse menu slot zero.
HOTBAR_MENU_SLOT = 29  # Two horse slots followed by 27 main inventory slots.
HORSE_MENU = "net.minecraft.world.inventory.HorseInventoryMenu"
CENTER = (8, 143, 8)
REQUIRED_TOOLS = {
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_list_entities",
    "minecraft_wait_for_loaded_block", "minecraft_wait_for_block_state", "minecraft_look",
    "minecraft_press_inputs", "minecraft_wait_ticks", "minecraft_set_hotbar_slot",
    "minecraft_screenshot", "minecraft_disconnect", "minecraft_connect", "minecraft_wait_for_play",
}
MENU_TOOLS = {"minecraft_click_container_slot", "minecraft_close_screen"}


def _event(kind, payload, items):
    cur = Reader(payload)
    event = {"kind": kind}
    if kind == "interact":
        event.update(entity=cur.varint(), hand=cur.varint())
        if len(payload) <= cur.offset + 1 or payload[-1] not in (0, 1):
            raise ValueError("invalid stock 26.3 entity interaction")
        return event | {"secondary": bool(payload[-1])}
    if kind == "container_click":
        event.update(menu=cur.varint(), state=cur.varint(),
                     slot=int.from_bytes(cur.take(2), "big", signed=True),
                     button=cur.take(1)[0], action=cur.varint())
        return event  # The remaining fields are client-predicted hashes, not server evidence.
    if kind == "mount_screen_open":
        event.update(menu=cur.varint(), columns=cur.varint(),
                     entity=int.from_bytes(cur.take(4), "big", signed=True))
    else:
        event["entity"] = cur.varint()
        if kind == "set_passengers":
            event["passengers"] = [cur.varint() for _ in range(cur.varint())]
        elif kind == "set_equipment":
            while True:
                slot = cur.take(1)[0]
                stack, cur.offset = decode_stack(payload, cur.offset)
                if slot & 127 == SADDLE_SLOT:
                    if "saddle" in event:
                        raise ValueError("duplicate saddle slot in equipment packet")
                    event["saddle"] = (items[stack["item_id"]], stack["count"]) if stack else None
                if not slot & 128:
                    break
        else:
            raise ValueError(f"unexpected saddle observer packet {kind}")
    if cur.offset != len(payload):
        raise ValueError(f"trailing bytes in {kind}")
    return event


def _observer(reports, direction, kinds, items):
    packets = reports["play"][direction]
    ids = {packets[f"minecraft:{kind}"]["protocol_id"]: kind for kind in kinds}

    def observe(wire, phase, ident, payload):
        if phase == "play" and (kind := ids.get(ident)) is not None:
            event = _event(kind, payload, items)
            if kind != "set_equipment" or "saddle" in event:
                wire.events.append(event)

    return observe


def _stack(row):
    return (row["item_id"], row["count"]) if row["count"] else None


def _nbt_stack(row):
    return (json.loads(row["id"]), int(row.get("count", "1"))) if row else None


def _equipment(row, slot):
    return _nbt_stack(fields(fields(row.get("equipment", "{}")).get(slot, "{}")))


def _one_entity(reply):
    marker = " has the following entity data: "
    rows = [fields(line.split(marker, 1)[1].strip()) for line in reply.splitlines() if marker in line]
    if len(rows) != 1:
        raise RuntimeError(f"expected exactly one authoritative entity row: {reply!r}")
    row = rows[0]
    return nbt_uuid(json.loads(row["UUID"].replace("[I;", "["))), row


def _server_player(row):
    inventory = row.get("Inventory", "[]")
    if not (inventory.startswith("[") and inventory.endswith("]")):
        raise ValueError("invalid authoritative player Inventory")
    stacks = []
    for text in _snbt_parts(inventory[1:-1]):
        stack = fields(text)
        stacks.append((int(stack["Slot"].removesuffix("b")), _nbt_stack(stack)))
    if (offhand := _equipment(row, "offhand")) is not None:
        stacks.append((OFFHAND, offhand))
    return sorted(stacks)


def _java_player(state):
    return sorted((row["slot"], _stack(row)) for row in state["inventory"] if row["count"] > 0)


def _held(slot):
    return [] if slot is None else [(slot, ONE)]


def _field(events, entity, field, default=None):
    return next((row[field] for row in reversed(events) if row.get("entity") == entity and field in row), default)


def _use_matches(events, entity, hands, secondary):
    return [(row["entity"], row["hand"], row["secondary"]) for row in events
            if row["kind"] == "interact"] == [(entity, hand, secondary) for hand in hands]


def _outcome(sample, *, mount, player, slot, saddle, riding, publish):
    return {
        "same_living_survival_actor": (sample["actor_uuid"] == player == sample["client_actor_uuid"]
                                       and sample["server_mode"] == 0 and sample["client_mode"] == "survival"
                                       and sample["alive"]),
        "same_mount": sample["server_mount_uuid"] == mount == sample["client_mount_uuid"],
        "exact_player_custody": sample["server_inventory"] == sample["client_inventory"] == _held(slot),
        "server_equipment": sample["server_saddle"] == saddle,
        "published_equipment": sample["wire_saddle"] == saddle and (not publish or sample["saddle_update"]),
        "same_passengers": (sample["wire_passengers"] == ([sample["actor_id"]] if riding else [])
                            and sample["client_passengers"] == ([player] if riding else [])),
        "no_open_menu": sample["menu_id"] == 0 and not sample["screen_open"],
    }


def _matches_menu(menu, screen_open, packets, entity, expected):
    return (screen_open and menu["container_id"] > 0 and menu["menu_class"] == HORSE_MENU
            and menu["slot_count"] == 38 and _stack(menu["carried"]) is None
            and _stack(container_slot({"container": menu}, 0)) == expected
            and packets == [{"kind": "mount_screen_open", "entity": entity,
                             "menu": menu["container_id"], "columns": 0}])


def _leather(pixel):
    r, g, b = pixel
    return r >= 45 and r - g >= 18 and g - b >= 11 and b <= 105


def _appearance(bare, equipped):
    """A centered leather overlay, not merely any moving pixels in two frames."""
    if bare.size != equipped.size:
        raise ValueError("saddle frames have different dimensions")
    w, h = bare.size
    # The fixed side-on camera keeps HUD, hands and neighboring lanes out of this crop.
    box = (w * 38 // 100, h * 28 // 100, w * 62 // 100, h * 59 // 100)
    old, added = 0, 0
    for a, b in zip(bare.crop(box).getdata(), equipped.crop(box).getdata()):
        if _leather(a):
            old += 1
        elif _leather(b):
            added += 1
    area = (box[2] - box[0]) * (box[3] - box[1])
    return {"box": box, "bare_leather": old, "new_leather": added,
            "visible": old * 200 < area and added * 200 > area}


class SaddleScene:
    def __init__(self, steps, server, java, proxy, species, display):
        self.steps, self.server, self.java, self.proxy = steps, server, java, proxy
        self.species = species
        self.window = acquire_window(display, steps.remaining(limit=8)) if species == "horse" else None
        self.player_uuid = None
        self.mounts = {}
        steps.report.update(samples={}, inputs={}, appearance={}, mounts=self.mounts)
        if self.window:
            self.xdo("windowfocus", str(self.window["window_id"]))

    def xdo(self, *args):
        self.steps.report["inputs"].setdefault("physical_keys", []).append(list(args))
        subprocess.run(["xdotool", *args], env={**os.environ, "DISPLAY": self.window["display"]},
                       timeout=5, check=True)

    def command(self, text):
        self.steps.remaining()
        self.steps.report["fixture_commands"].append(text)
        return self.server.command(text)

    def query(self, text):
        self.steps.remaining()
        return self.server.query(text)

    def events(self, start=0):
        if self.proxy.errors:
            raise RuntimeError(f"saddle wire refused a packet: {self.proxy.errors}")
        return self.proxy.query(lambda wire: wire.events[start:])

    def entity(self, case):
        view = self.steps.call("minecraft_list_entities", {"radius": 16, "limit": 64})
        if view["truncated"] is not False or view["visible_count"] != len(view["entities"]):
            raise RuntimeError("incomplete Java saddle entity census")
        uuid = self.mounts[case]["uuid"]
        rows = [e for e in view["entities"] if e["entity_uuid"] == uuid]
        if len(rows) > 1 or (rows and rows[0]["entity_type"] != f"minecraft:{self.species}"):
            raise RuntimeError(f"non-unique or wrong-species Java mount UUID {uuid}: {rows}")
        return rows[0] if rows else None

    def wait(self, predicate, label, seconds=8):
        try:
            return self.steps.wait(predicate, label, timeout_seconds=seconds, record=False)
        except ObservationDeadlineExpired:
            self.steps.check(label, False)
            raise

    def stand_z(self, case):
        # At three blocks horizontally the ray to a piglet's face ends
        # beyond the Survival entity interaction range.
        return 7.0 if self.species == "pig" and case == "control" else 6.5

    def ready(self, state, case):
        p = state["player"]
        return (p["entity_uuid"] == self.player_uuid and p["game_mode"] == "survival"
                and p["health"] > 0 and p["on_ground"] and not p["in_water"]
                and state["dimension"] == "minecraft:overworld" and not state["screen"]["open"]
                and not state["overlay"]["open"] and state["container"]["container_id"] == 0
                and math.dist([p[axis] for axis in "xyz"], (self.mounts[case]["x"], 144, self.stand_z(case))) < .1)

    def view(self, case, label):
        x = self.mounts[case]["x"]
        self.command(f"teleport {PLAYER} {x} 144 {self.stand_z(case)} 0 0")
        self.wait(lambda s: self.ready(s, case), label + "_fixture_view")
        mount = None

        def arrived(_):
            nonlocal mount
            mount = self.entity(case)
            return mount is not None

        self.wait(arrived, label + "_same_mount_received")
        height = 0.90 if self.species == "horse" else (0.22 if case == "control" else 0.55)
        self.java.look_at(mount["x"], mount["y"] + height, mount["z"])
        state = self.wait(lambda s: self.ready(s, case) and self.is_target(s, mount), label + "_target")
        self.steps.report["samples"][label + "_camera"] = {"player": state["player"], "mount": mount}
        return mount, state["player"]["entity_id"]

    @staticmethod
    def is_target(state, mount):
        target = state.get("target") or {}
        return (target.get("entity_uuid") == mount["entity_uuid"]
                and target.get("entity_type") == mount["entity_type"])

    def server_mount(self, case):
        return _one_entity(self.query(f"execute as @e[tag=saddle_{case}] run data get entity @s"))

    def player_inventory(self, state, slot):
        uuid, row = _one_entity(self.query(f"data get entity {PLAYER}"))
        return (uuid == state["player"]["entity_uuid"] == self.player_uuid
                and int(row["playerGameType"]) == 0 and state["player"]["game_mode"] == "survival"
                and _server_player(row) == _java_player(state) == _held(slot)
                and state["player"]["selected_hotbar_slot"] == 0
                and _stack(state["selected_item"]) == (ONE if slot == 0 else None))

    def expect(self, case, label, *, slot=None, saddle=None, riding=False, start=0, publish=False):
        state = self.steps.observe()
        mount = self.entity(case)
        if mount is None:
            raise RuntimeError(f"{label}: Java lost mount {self.mounts[case]['uuid']}")
        authority_uuid, authority = self.server_mount(case)
        actor_uuid, actor = _one_entity(self.query(f"data get entity {PLAYER}"))
        ident = mount["entity_id"]
        events = self.events()
        p = state["player"]
        sample = {
            "actor_uuid": actor_uuid, "client_actor_uuid": p["entity_uuid"],
            "actor_id": p["entity_id"], "alive": p["health"] > 0,
            "client_mode": p["game_mode"], "server_mode": int(actor["playerGameType"]),
            "server_inventory": _server_player(actor), "client_inventory": _java_player(state),
            "server_mount_uuid": authority_uuid, "client_mount_uuid": mount["entity_uuid"],
            "server_saddle": _equipment(authority, "saddle"),
            "wire_saddle": _field(events, ident, "saddle"),
            "saddle_update": any(e.get("entity") == ident and e.get("saddle") == ONE for e in events[start:]),
            "wire_passengers": _field(events, ident, "passengers", []), "client_passengers": mount["passengers"],
            "menu_id": state["container"]["container_id"], "screen_open": state["screen"]["open"],
            "server_mount": authority, "server_player": actor, "client_mount": mount,
        }
        checks = _outcome(sample, mount=self.mounts[case]["uuid"], player=self.player_uuid,
                          slot=slot, saddle=saddle, riding=riding, publish=publish)
        self.steps.report["samples"][label] = sample | {"checks": checks}
        self.steps.check(label, all(checks.values()))

    def setup(self):
        self.command(f"gamemode spectator {PLAYER}")
        self.command(f"teleport {PLAYER} 8.5 144 6.5 0 0")
        self.java.wait_for_chunk(CENTER)
        for cmd in ("difficulty peaceful", "gamerule minecraft:spawn_mobs false",
                    "gamerule minecraft:advance_time false", "gamerule minecraft:advance_weather false",
                    "time set noon", "weather clear", "fill 0 143 0 15 143 15 minecraft:stone",
                    "fill 0 144 0 15 150 15 minecraft:air", f"clear {PLAYER}",
                    f"gamemode survival {PLAYER}"):
            self.command(cmd)
        self.steps.call("minecraft_set_hotbar_slot", {"slot": 0})
        self.player_uuid = self.steps.observe()["player"]["entity_uuid"]
        self.steps.report["player_uuid"] = self.player_uuid
        for case, x in (("main", 3.5), ("off", 8.5), ("control", 13.5)):
            control = case == "control"
            age = -24000 if control and self.species == "pig" else 0
            horse = f",Variant:0,Tame:{0 if control else 1}b" if self.species == "horse" else ""
            self.command(f'summon minecraft:{self.species} {x} 144 9.5 '
                         f'{{NoAI:1b,PersistenceRequired:1b,Rotation:[90f,0f],Age:{age}{horse},'
                         f'Tags:["saddle_{case}"]}}')
            uuid, data = self.server_mount(case)
            self.steps.check(case + "_fixture_age", (int(data.get("Age", "0")) < 0) == (age < 0))
            if self.species == "horse":
                self.steps.check(case + "_fixture_tameness", data.get("Tame", "0b") == ("0b" if control else "1b"))
            self.mounts[case] = {"uuid": uuid, "x": x}
            for y, block in ((143, "minecraft:stone"), (144, "minecraft:air")):
                for z in (int(self.stand_z(case)), 9):
                    self.steps.call("minecraft_wait_for_block_state", {"x": int(x), "y": y, "z": z,
                        "block_id": block, "timeout_seconds": self.steps.remaining(limit=10)})
            self.view(case, case + "_bare")
            self.expect(case, case + "_initial_empty")
            self.mounts[case]["bare_frame"] = capture(self.steps, case + "_bare")
        self.steps.check("three_distinct_fixture_mounts", len({row["uuid"] for row in self.mounts.values()}) == 3)

    def use(self, label, mount, hands, *, secondary=False):
        start = len(self.events())
        if secondary:
            self.xdo("keydown", "--delay", "0", "Shift_L")
            try:
                self.wait(lambda s: s["player"]["crouching"] and self.is_target(s, mount), label + "_crouched")
                self.xdo("click", "--delay", "0", "3")
                self.wait(lambda _: any(e["kind"] == "interact" for e in self.events(start)), label + "_input")
            finally:
                self.xdo("keyup", "--delay", "0", "Shift_L")
        else:
            self.wait(lambda s: not s["player"]["crouching"] and self.is_target(s, mount), label + "_aimed")
            self.steps.call("minecraft_press_inputs", {"keys": ["use"], "ticks": 1})
        self.wait(lambda _: sum(e["kind"] == "interact" for e in self.events(start)) >= len(hands), label + "_input")
        sent = [e for e in self.events(start) if e["kind"] == "interact"]
        self.steps.report["inputs"][label] = sent
        self.steps.check(label + "_one_target_and_vanilla_hands", _use_matches(sent, mount["entity_id"], hands, secondary))
        return start

    def visible(self, case, label):
        from PIL import Image

        # One completed Java tick after equipment/inventory observation, not a wall-clock delay.
        self.steps.call("minecraft_wait_ticks", {"ticks": 1})
        frame = capture(self.steps, label)
        with Image.open(self.mounts[case]["bare_frame"]) as a, Image.open(frame) as b:
            result = _appearance(a.convert("RGB"), b.convert("RGB"))
        self.steps.report["appearance"][label] = result
        self.steps.check(label, result["visible"])

    def refuse(self):
        mount, _ = self.view("control", "refusal")
        self.command(f"item replace entity {PLAYER} hotbar.0 with {SADDLE} 1")
        self.wait(lambda s: _java_player(s) == _held(0), "refusal_one_saddle_received")
        self.steps.check("refusal_one_saddle_in_main_hand", self.player_inventory(self.steps.observe(), 0))
        tick = simulation_tick(self.server)
        start = self.use("refusal", mount, [0] if self.species == "horse" else [0, 1])
        ident = mount["entity_id"]
        label = self.species + "_control_refuses_saddle"

        def changed(state):
            return (_java_player(state) != _held(0) or state["screen"]["open"]
                    or any(e.get("entity") == ident and (e.get("saddle") is not None or e.get("passengers")
                           or e["kind"] == "mount_screen_open") for e in self.events(start)))

        try:
            self.steps.wait(changed, "refusal_side_effect_seen", timeout_seconds=3, record=False)
        except ObservationDeadlineExpired:
            pass  # A healthy bounded no-effect observation; transport and budget errors still propagate.
        else:
            self.steps.report["samples"]["refusal_side_effect"] = self.events(start)
            self.steps.check(label, False)
        end = simulation_tick(self.server)
        self.steps.report["refusal_ticks"] = [tick, end]
        if end <= tick:
            raise RuntimeError("server simulation did not advance across the refusal observation")
        self.expect("control", label, slot=0, start=start)

    def equipment_delivery(self, ident, label, start=0, *, check_debit=False):
        try:
            self.steps.wait(lambda s: _field(self.events(start), ident, "saddle") == ONE
                            and (not check_debit or not _java_player(s)),
                            label + "_delivery", timeout_seconds=8, record=False)
        except ObservationDeadlineExpired:
            # The named outcome below samples custody even on absent delivery.
            pass

    def equip(self, case, mount, hands):
        label = f"{self.species}_{case}_equips_once"
        start = self.use(label, mount, hands)
        self.equipment_delivery(mount["entity_id"], label, start, check_debit=True)
        self.expect(case, label, saddle=ONE, start=start, publish=True)
        self.visible(case, label + "_draws_saddle")

    def seated(self, case, mount, player, label, start):
        self.wait(lambda _: _field(self.events(start), mount["entity_id"], "passengers") == [player]
                  and self.entity(case)["passengers"] == [self.player_uuid], label)

    def dismount(self, case, mount, label):
        start = len(self.events())
        self.steps.call("minecraft_press_inputs", {"keys": ["sneak"], "ticks": 1})
        self.wait(lambda _: _field(self.events(start), mount["entity_id"], "passengers") == []
                  and self.entity(case)["passengers"] == [], label + "_dismount")

    def ride(self, case, label):
        mount, player = self.view(case, label)
        start = self.use(label, mount, [0])
        self.seated(case, mount, player, label + "_boarding", start)
        self.expect(case, label + "_same_rider_and_saddle", saddle=ONE, riding=True)
        self.dismount(case, mount, label)

    def move_to_main(self, mount, player):
        start = self.use("horse_offhand_main_hand_precedence", mount, [0])
        self.seated("off", mount, player, "horse_offhand_click_boards_before_swap", start)
        self.expect("off", "horse_offhand_mount_keeps_left_saddle", slot=OFFHAND, riding=True, start=start)
        self.dismount("off", mount, "horse_offhand")
        self.java.swap_hands()  # The real F binding; no command puts this saddle in the main hand.
        self.wait(lambda s: _java_player(s) == _held(0), "horse_f_swaps_saddle")
        self.steps.check("horse_f_moves_exact_saddle_to_main", self.player_inventory(self.steps.observe(), 0))

    def open_menu(self, case, label, expected):
        mount, _ = self.view(case, label)
        start = self.use(label, mount, [0], secondary=True)
        state = self.wait(lambda s: s["container"]["container_id"] > 0 and s["screen"]["open"]
                          and _stack(container_slot(s, 0)) == expected, label + "_opened")
        packets = [e for e in self.events(start) if e["kind"] == "mount_screen_open"]
        self.steps.report["samples"][label] = {"menu": state["container"], "opens": packets}
        self.steps.check(label, _matches_menu(state["container"], state["screen"]["open"], packets,
                                            mount["entity_id"], expected))
        capture(self.steps, label)
        return state["container"]["container_id"]

    def click(self, menu, slot, label, new_stack, cursor):
        start = len(self.events())
        self.steps.call("minecraft_click_container_slot", {
            "slot": slot, "button": "primary", "timeout_seconds": self.steps.remaining(limit=10)})
        self.wait(lambda s: s["container"]["container_id"] == menu
                  and _stack(container_slot(s, slot)) == new_stack and _stack(s["container"]["carried"]) == cursor,
                  label + "_cursor_and_slot")
        clicks = [e for e in self.events(start) if e["kind"] == "container_click"]
        self.steps.report["inputs"][label] = clicks
        self.steps.check(label + "_real_primary_click", [(e["menu"], e["slot"], e["button"], e["action"])
                          for e in clicks] == [(menu, slot, 0, 0)])

    def close_menu(self, label):
        self.steps.call("minecraft_close_screen")
        self.wait(lambda s: s["container"]["container_id"] == 0 and not s["screen"]["open"], label + "_closed")

    def menu_round_trip(self, mount):
        ident = mount["entity_id"]
        menu = self.open_menu("off", "horse_menu_after_use", ONE)
        start = len(self.events())
        self.click(menu, 0, "horse_take_saddle", None, ONE)
        self.click(menu, HOTBAR_MENU_SLOT, "horse_put_in_hotbar", ONE, None)
        self.close_menu("horse_menu_withdraw")
        self.wait(lambda _: any(e.get("entity") == ident and "saddle" in e and e["saddle"] is None
                                for e in self.events(start)), "horse_removed_saddle_unpublished")
        self.expect("off", "horse_menu_withdraws_to_player", slot=0)
        menu = self.open_menu("off", "horse_empty_menu_reopens", None)
        self.click(menu, HOTBAR_MENU_SLOT, "horse_pick_from_hotbar", None, ONE)
        start = len(self.events())
        self.click(menu, 0, "horse_place_in_saddle_slot", ONE, None)
        self.close_menu("horse_menu_deposit")
        self.equipment_delivery(ident, "horse_menu_equips_once", start, check_debit=True)
        self.expect("off", "horse_menu_equips_once", saddle=ONE, start=start, publish=True)

    def exercise(self):
        self.setup()
        self.refuse()  # The retained control saddle is the main-hand positive input.
        mount, _ = self.view("main", "ordinary_main_hand")
        self.steps.check("main_positive_has_control_saddle", self.player_inventory(self.steps.observe(), 0))
        self.equip("main", mount, [0])
        self.ride("main", "first_main_ride")
        mount, player = self.view("off", "ordinary_offhand")
        self.command(f"item replace entity {PLAYER} weapon.offhand with {SADDLE} 1")
        self.wait(lambda s: _java_player(s) == _held(OFFHAND), "offhand_saddle_received")
        self.steps.check("offhand_only_one_saddle", self.player_inventory(self.steps.observe(), OFFHAND))
        if self.species == "horse":
            self.move_to_main(mount, player)
            mount, _ = self.view("off", "after_f_swap")
            self.equip("off", mount, [0])
            self.menu_round_trip(mount)
        else:
            self.equip("off", mount, [0, 1])
        self.ride("off", "first_off_ride")

        self.java.disconnect()
        world = self.server.world_dir.stat()
        restart = self.steps.report["restart"] = self.server.clean_restart()
        self.steps.check("clean_restart_same_server_and_world", restart["same_world_dir"] == str(self.server.world_dir)
                         and restart["same_binary"] == str(self.server.binary)
                         and os.path.samestat(world, self.server.world_dir.stat()))
        self.java.reconnect()
        self.java.wait_for_chunk(CENTER)
        self.steps.check("two_distinct_java_play_connections",
                         self.proxy.query(lambda _: sum(conn.played for conn in self.proxy.connections)) == 2)
        for case in ("main", "off"):
            mount, _ = self.view(case, f"reopened_{case}")
            label = f"{self.species}_{case}_saddle_survives_restart"
            self.equipment_delivery(mount["entity_id"], label)
            self.expect(case, label, saddle=ONE, publish=True)
            self.visible(case, f"reopened_{case}_draws_saddle")
            if self.species == "horse":
                self.open_menu(case, f"reopened_{case}_has_saddle_in_slot_zero", ONE)
                self.close_menu(f"reopened_{case}_menu")
            self.ride(case, f"reopened_{case}_ride")
        self.view("control", "reopened_control")
        self.expect("control", "refused_mount_stays_unsaddled_after_restart")


def run(ctx: ProfileContext, fixture: dict) -> dict:
    scenario = ctx.scenario_id
    species = scenario.removeprefix("java-saddle-use-")
    if species == scenario or species not in ("horse", "pig"):
        raise ValueError(f"unsupported saddle-use scenario: {scenario}")
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None
            or ctx.extra_args or os.environ.get("SCENE_SHOT_SCENARIO")):
        raise ValueError(f"{scenario} requires its fixed --client java --windowed fixture without Loader or plugins")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{scenario} requires pinned Core and Java 26.3")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{scenario} requires 26.3 server content")
    reports = json.loads((content / "reports/packets.json").read_bytes())
    registry = json.loads((content / "reports/registries.json").read_bytes())["minecraft:item"]["entries"]
    items = {entry["protocol_id"]: name for name, entry in registry.items()}
    root = (ctx.artifact_dir / scenario).resolve()
    plugins = root / "plugins"
    plugins.mkdir(parents=True)
    wire = root / "wire"
    wire.mkdir()
    java_root = root / "java"
    seed = fixture["seed"]
    identity = _identity(binary, content)
    ctx.client_evidence.update(probe_scope=scenario, server_binary_path=str(binary),
                               server_binary_sha256=identity["server"]["sha256"], inputs=identity,
                               headless=False, java_version="26.3", java_client_profile="vanilla",
                               java_group_receipt=str(java_root / "group.json"), seed=seed,
                               world_dir=str(root / "server/world"), saddle_wire=str(wire / "light-wire-trace.json"))
    timeout = 240 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not 0 < timeout <= 3600:
        raise ValueError("scene-shot timeout must be in (0, 3600]")
    steps = ProbeSteps(None, root, timeout, scenario)
    steps.report["scope"] = ("Real Java Survival input; private NoAI adult/control fixtures and one clean restart. "
                             "No taming, purchase, steering, crash recovery, other client or public-world claims.")
    try:
        with steps, ProtocolServer(binary=binary, run_dir=root / "server", vanilla_data=content,
                port=reserve_matrix_port(port_range=PORT_RANGE), port_range=PORT_RANGE, seed=seed,
                plugins_dir=plugins, view_distance=4, command_timeout_seconds=25) as server:
            ctx.logs.extend(map(str, (server.log_path, java_root / "client-00/client.log", java_root / "weston.log")))
            server.start(timeout=steps.remaining(limit=75))
            try:
                receive = _observer(reports, "clientbound", ("set_equipment", "set_passengers", "mount_screen_open"), items)
                send = _observer(reports, "serverbound", ("interact", "container_click"), items)
                with closing(LightWireProxy(server.port, wire, receive, send, decode_light=False)) as proxy:
                    with client_group(java_root, 1, proxy.address, client_profile="vanilla",
                                      timeout_seconds=steps.remaining(limit=65)) as (client,):
                        steps.client = client
                        require_tools(client.list_tools(), REQUIRED_TOOLS | (MENU_TOOLS if species == "horse" else set()), scenario)
                        java = JavaMatrixClient(PLAYER, client, proxy.address, root, timeout_seconds=20)
                        display = json.loads((java_root / "group.json").read_bytes())["display"]
                        SaddleScene(steps, server, java, proxy, species, display).exercise()
            finally:
                if server.running:
                    server.stop()
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    return {"scenario": steps.report, "screenshots": steps.report["screenshots"],
            "seed": seed, "client_evidence": ctx.client_evidence}
