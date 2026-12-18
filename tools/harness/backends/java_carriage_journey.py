"""Stock Java 26.3: build a wagon, haul two parcels and recover the same team."""
from __future__ import annotations

from contextlib import closing, contextmanager, nullcontext
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import re
import struct
from threading import Thread
from uuid import UUID

from PIL import Image

from .. import runtime, wire
from ..battle_crash import fields, simulation_tick
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..matrix_execution import copy_plugins, plugin_set_fingerprint
from ..profiles import ProfileContext, _server_binary
from ..protocol_entities import _Cursor, _skip_metadata_value
from ..protocol_observations import COMPONENT_NAMES, Cursor, _decode_component
from .battle_recovery import nbt_uuid
from .gameplay import plugin_directory, require_tools
from .java_airborne_fall_rise import _identity
from .java_join_actions import ENTITY_MOVES, _fields as _motion_fields, _relative
from .java_matrix import PORT_RANGE
from .java_p5 import acquire_window, capture
from .java_saddle_use import (HORSE_MENU, ONE, PLAYER, _equipment, _event, _field, _java_player,
                              _nbt_stack, _one_entity, _server_player, _stack, _use_matches)
from .java_sprint_swim import _held, _java_keys
from .light_wire import LightWireProxy, Reader
from .native_craft_drag import Pointer
from .native_v2 import _click
from .probe_steps import ObservationDeadlineExpired, ProbeSteps, container_slot, item_count
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .village_autonomy_qa import _snbt_parts

SCENARIO = "java-carriage-journey"
PROVING_ASSERTION = "same_carriage_delivers_both_original_parcels_once"
ORIGIN = (168.5, 144, 168.5)
FOUNDATION = (168, 143, 168)
TABLE = (166, 144, 166)
START = (168.5, 144, 166.55)
ROAD = "x=160,y=143,z=160,dx=15,dy=7,dz=63"
TYPES = {"donkey": "minecraft:donkey", "cow": "minecraft:cow",
         "wagon": "minecraft:interaction", "display": "minecraft:item_display"}
WAGON_TYPE = "carriages:wagon"
HARNESS_MODEL, WAGON_MODEL, BODY_MODEL = "carriages:harness", WAGON_TYPE, "carriages:wagon_body"
MODELS = [HARNESS_MODEL, WAGON_MODEL, BODY_MODEL]
HARNESS = ("minecraft:stick", 1)
WAGON = ("minecraft:paper", 1)
LEAD = "minecraft:lead"
APPLES = "minecraft:golden_apple"
EMPTY_HAND, HARNESS_SLOT, WAGON_SLOT = 8, 5, 3
HITCH_DISTANCE, SEAT_HEIGHT = 2.35, .7
# Java Inventory index, item, count, unique name; each cargo's NBT slot is zero.
FREIGHT = {"wagon": (9, "minecraft:diamond", 7, "Wagon-41"),
           "donkey": (10, "minecraft:emerald", 5, "Pack-38")}
MENUS = {"wagon": ("net.minecraft.world.inventory.ChestMenu", 27, 0), "donkey": (HORSE_MENU, 17, 2)}
RECIPE = {1: "oak_planks", 3: "oak_planks", 4: "oak_planks", 5: "oak_planks", 6: "oak_planks",
          7: "iron_ingot", 8: "stick", 9: "iron_ingot"}
PROMPT_CLASS = "net.minecraft.client.multiplayer.ClientCommonPacketListenerImpl$PackConfirmScreen"
PROMPT_TITLE = "This server requires the use of a custom resource pack."
# Vanilla ServerboundResourcePackPacket.Action ordinals.
LOADED, ACCEPTED, DOWNLOADED = 0, 3, 4
TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_list_entities",
         "minecraft_wait_for_loaded_block", "minecraft_wait_for_block_state", "minecraft_read_block", "minecraft_scan_blocks",
         "minecraft_set_hotbar_slot", "minecraft_read_item_components", "minecraft_open_inventory",
         "minecraft_click_container_slot", "minecraft_close_screen",
         "minecraft_look", "minecraft_press_inputs", "minecraft_wait_ticks", "minecraft_screenshot", "minecraft_disconnect",
         "minecraft_connect", "minecraft_wait_for_play"}


@contextmanager
def _serve_pack(path, expected_sha1):
    data = path.read_bytes()
    if hashlib.sha1(data).hexdigest() != expected_sha1:
        raise ValueError(f"{path} does not match the pinned KRASNOKAMEN_CARRIAGE_PACK_SHA1")
    downloads = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != "/carriages.zip":
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/zip")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            downloads.append({"path": self.path, "bytes": len(data), "sha1": expected_sha1})

        def log_message(self, *_args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as http:
        thread = Thread(target=http.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{http.server_port}/carriages.zip", downloads
        finally:
            http.shutdown()
            thread.join()


def _stack_on_wire(cursor, items):
    """Carriage kit stacks are ordinary vanilla slots with an item_model patch."""
    count = cursor.varint()
    if count == 0:
        return None
    item, added, removed = cursor.varint(), cursor.varint(), cursor.varint()
    if count < 0 or not 0 <= added + removed <= 64 or min(added, removed) < 0:
        raise ValueError("invalid carriage stack patch")
    model, seen = None, set()
    for _ in range(added):
        component = cursor.varint()
        if component in seen:
            raise ValueError("duplicate stack component")
        seen.add(component)
        if component == 10:  # minecraft:item_model, Identifier (reports/registries.json)
            model = cursor.identifier("item_model")
        elif component == 1:
            cursor.varint("max_stack_size")
        elif component == 9:
            cursor.read_nbt_value()  # minecraft:item_name (Component)
        else:
            _decode_component(cursor, component)
    for _ in range(removed):
        component = cursor.varint()
        if component in seen or component not in COMPONENT_NAMES:
            raise ValueError("invalid removed stack component")
        seen.add(component)
    return {"item": items[item], "count": count, "model": model}


def _inventory_wire(kind, raw, items):
    cur = Cursor(raw)
    if kind == "set_player_inventory":
        menu, slot = 0, cur.varint()
    else:
        menu = cur.varint()
        cur.varint()  # state id
        slot = cur.i16() if kind == "container_set_slot" else None
    if slot is None:
        size = cur.varint()
        if not 0 <= size <= 128:
            raise ValueError("invalid carriage menu size")
        stacks = [(i, _stack_on_wire(cur, items)) for i in range(size)]
        _stack_on_wire(cur, items)  # cursor is not a player inventory slot
    else:
        stacks = [(slot, _stack_on_wire(cur, items))]
    if cur.remaining:
        raise ValueError(f"trailing bytes in {kind}")
    return [(slot, stack) for slot, stack in stacks if stack and stack["model"] in MODELS], menu


def _body_wire(raw, items, interaction):
    meta = _Cursor(raw)
    entity = meta.varint()
    result = {"entity": entity}
    while (index := meta.u8()) != 255:
        serializer = meta.varint()
        if interaction and index in (8, 9):
            if serializer != 3:
                raise ValueError("interaction hitbox dimension is not a float")
            result[{8: "width", 9: "height"}[index]] = meta.f32()
        elif interaction and index == 10:
            if serializer != 8:
                raise ValueError("interaction response is not a boolean")
            result["response"] = meta.boolean()
        elif not interaction and index == 23:
            if serializer != 7:
                raise ValueError("item_display item is not an ItemStack")
            cur = Cursor(raw, meta.off)
            result["stack"] = _stack_on_wire(cur, items)
            meta.off = cur.tell()
        elif not interaction and index == 24:
            if serializer != 0:
                raise ValueError("item_display context is not a byte")
            result["context"] = meta.u8()
        else:
            _skip_metadata_value(meta, serializer)
    meta.end()
    return result


def _observer(reports, direction, entities, items):
    if direction == "clientbound":
        kinds = ENTITY_MOVES | {"resource_pack_push", "login", "set_passengers", "set_entity_link",
                               "entity_event", "open_screen", "mount_screen_open", "add_entity", "remove_entities",
                               "respawn", "teleport_entity", "player_position", "set_entity_data",
                               "container_set_content", "container_set_slot", "set_player_inventory",
                               "move_minecart_along_track"}
        config_kinds = ("resource_pack_push",)
    else:
        kinds = {"resource_pack", "interact", "container_click", "player_input", "move_vehicle", "use_item_on"}
        config_kinds = ("resource_pack",)
    ids = {phase: {reports[phase][direction]["minecraft:" + kind]["protocol_id"]: kind for kind in names}
           for phase, names in (("play", kinds), ("configuration", config_kinds))}

    def observe(connection, phase, ident, raw):
        kind = ids.get(phase, {}).get(ident)
        if kind is None:
            return
        event = {"kind": kind}
        if kind in ("resource_pack_push", "resource_pack"):
            cur = Cursor(raw)
            event.update(id=str(UUID(bytes=cur.take(16))), phase=phase)
            if kind == "resource_pack_push":
                event.update(url=cur.mc_string(32767, "pack URL"), sha1=cur.mc_string(40, "pack SHA1"),
                             required=cur.u8() == 1)
                if cur.bool("pack has prompt"):
                    cur.read_nbt_value()
            else:
                event["action"] = cur.varint()
            if cur.remaining:
                raise ValueError(f"trailing bytes in {kind}")
        elif kind == "set_entity_link":
            event["entity"], event["holder"] = struct.unpack(">ii", raw)
        elif kind == "entity_event":
            event["entity"], event["status"] = struct.unpack(">ib", raw)
        elif kind == "add_entity":
            cur = Reader(raw)
            entity, uid, entity_type = cur.varint(), str(UUID(bytes=cur.take(16))), entities[cur.varint()]
            if entity_type in (TYPES["wagon"], TYPES["display"]):
                if not hasattr(connection, "carriage_bodies"):
                    connection.carriage_bodies = {}
                connection.carriage_bodies[entity] = entity_type
            event.update(entity=entity, uid=uid, type=entity_type, pos=struct.unpack(">ddd", cur.take(24)))
        elif kind == "set_entity_data":
            body_type = getattr(connection, "carriage_bodies", {}).get(Reader(raw).varint())
            if body_type is None:
                return
            event.update(_body_wire(raw, items, interaction=body_type == TYPES["wagon"]))
        elif kind in ("container_set_content", "container_set_slot", "set_player_inventory"):
            # Fast path only rejects irrelevant packets. A matching byte string is never evidence:
            # decode full slot framing and require that identifier in the item_model component.
            if not any(model.encode() in raw for model in MODELS):
                return
            stacks, menu = _inventory_wire(kind, raw, items)
            if not stacks:
                return
            event.update(menu=menu, stacks=stacks)
        elif kind in ("move_vehicle", "use_item_on", "open_screen"):
            cur = Reader(raw)
            if kind == "move_vehicle":
                x, y, z, yaw, pitch, ground = struct.unpack(">dddff?", raw)
                event.update(pos=[x, y, z], yaw=yaw, pitch=pitch, ground=ground)
            elif kind == "use_item_on":
                event.update(hand=cur.varint(), block=cur.take(8).hex(), face=cur.varint())
            else:
                event.update(menu=cur.varint(), menu_type=cur.varint())
        elif kind in ENTITY_MOVES | {"remove_entities", "respawn", "teleport_entity", "player_position", "player_input"}:
            event.update(_motion_fields(kind, raw))
            if kind == "remove_entities" and hasattr(connection, "carriage_bodies"):
                for entity in event["removed"]:
                    connection.carriage_bodies.pop(entity, None)
        elif kind in ("interact", "container_click", "mount_screen_open", "set_passengers"):
            event = _event(kind, raw, {})
        connection.events.append(event)

    return observe


def _pack_ok(events, url, sha1):
    offers = [(i, row) for i, row in enumerate(events) if row["kind"] == "resource_pack_push"]
    if len(offers) != 1:
        return False
    offer_index, offer = offers[0]
    statuses = [(i, row) for i, row in enumerate(events) if row["kind"] == "resource_pack"]
    actions = [row["action"] for _, row in statuses]
    if (offer["url"], offer["sha1"], offer["required"]) != (url, sha1, True):
        return False
    if actions not in ([ACCEPTED, LOADED], [ACCEPTED, DOWNLOADED, LOADED]):
        return False
    end = statuses[-1][0]
    return (all(i > offer_index and row["id"] == offer["id"] for i, row in statuses)
            and not any(row.get("stacks") or (row.get("stack") or {}).get("model") in MODELS
                        for row in events[:end]))


def _inventory_model(events, slot, carrier, model, crafting_menu=None):
    expected = {"item": carrier[0], "count": carrier[1], "model": model}
    for row in events:
        if row.get("menu") == 0:
            physical = slot if row["kind"] == "set_player_inventory" else 36 + slot
        elif crafting_menu is not None and row.get("menu") == crafting_menu:
            physical = 37 + slot  # crafting-table hotbar suffix, not result slot zero
        else:
            continue
        if (physical, expected) in row.get("stacks", ()):
            return True
    return False


def _display_uuid(wagon):
    return str(UUID(bytes=hashlib.md5(BODY_MODEL.encode() + UUID(wagon).bytes, usedforsecurity=False).digest(), version=3))


def _uuid(text):
    return nbt_uuid(json.loads(text.replace("[I;", "[")))


def _pos(row):
    return [float(x.strip().rstrip("dD")) for x in row["Pos"][1:-1].split(",")]


def _xyz(row):
    return [row[k] for k in "xyz"]


def _holder(row):
    return _uuid(fields(row["leash"])["UUID"]) if "leash" in row else None


def _items(text):
    """Preserve multiplicity and the entire component patch, not just totals."""
    if not text.startswith("[") or not text.endswith("]"):
        raise ValueError(f"not an item list: {text!r}")
    return sorted((int(stack["Slot"].removesuffix("b")), _nbt_stack(stack), stack.get("components", "{}"))
                  for stack in map(fields, _snbt_parts(text[1:-1])))


def _modeled(stack, carrier, model):
    return _stack(stack) == carrier and stack.get("item_model") == model


def _inventory_holds(inventory, slot, carrier, model):
    # The wagon recipe still needs a plain stick after crafting the harness.
    entries = [(index, stack) for index, stack, patch in _items(inventory)
               if json.loads(fields(patch).get("minecraft:item_model", "null")) == model]
    return entries == [(slot, carrier)]


def _freight_ok(rows, originals, delivered):
    # A matching total with swapped destinations, an extra stack, or stripped
    # components is not a successful delivery. Menu indices aren't NBT indices.
    player = _items(rows["player"]["Inventory"])
    carried = [entry for entry in player if entry[1][0] != LEAD and entry[:2] != (HARNESS_SLOT, HARNESS)]
    if carried != sorted(originals[key] for key in delivered):
        return False
    return all(_items(rows[key]["Items"]) == ([] if key in delivered else [(0, *originals[key][1:])])
               for key in FREIGHT)


def _convoy_ok(view, ids, riding, aboard):
    all_ids = ids | {"display": _display_uuid(ids["wagon"])}
    if set(view) != set(all_ids) or len({row["entity_id"] for row in view.values()}) != len(all_ids):
        return False
    if any(view[key]["entity_uuid"] != uid for key, uid in all_ids.items()):
        return False
    donkey, wagon, display, cow = (view[key] for key in ("donkey", "wagon", "display", "cow"))
    if (donkey["passengers"] != ([ids["player"]] if riding else []) or any(
            row["passengers"] for row in (wagon, display, cow))
            or math.dist(_xyz(wagon), _xyz(display)) > .12):
        return False
    horizontal = math.hypot(wagon["x"] - cow["x"], wagon["z"] - cow["z"])
    if aboard:
        return horizontal < .18 and abs(cow["y"] - wagon["y"] - SEAT_HEIGHT) < .12
    return .95 < horizontal < 3 and abs(cow["y"] - 144) < .1


def _independent_passenger(events, entity_ids):
    views = {entity_ids["wagon"], entity_ids["display"]}
    return all(row["entity"] not in views and entity_ids["cow"] not in row["passengers"]
               for row in events if row["kind"] == "set_passengers")


def _leg_ok(before, after, events, entity_ids):
    # The stock client steers its actual donkey. The server publishes the
    # hitbox, visible body and the living cow as three independent paths.
    if [row["keys"] for row in events if row["kind"] == "player_input"] != [1, 0]:
        return False
    if not _independent_passenger(events, entity_ids):
        return False
    tracked = {entity_ids[key]: key for key in ("wagon", "display", "cow")}
    team = set(entity_ids.values())
    positions = {key: before[key] for key in (*tracked.values(), "donkey")}
    moved = dict.fromkeys(positions, 0)
    driving = False
    for row in events:
        kind, entity = row["kind"], row.get("entity")
        if (kind in ("respawn", "player_position", "move_minecart_along_track")
                or not team.isdisjoint(row.get("removed", ()))
                or (entity in team and kind in ("add_entity", "teleport_entity", "set_passengers", "set_entity_link"))):
            return False
        if kind == "player_input":
            driving = row["keys"] == 1
        if kind == "move_vehicle":
            key, values, absolute = "donkey", [(None, row["pos"])], True
        elif entity in tracked and kind in ENTITY_MOVES:
            key = tracked[entity]
            absolute = "absolute" in row
            values = row["absolute"] if absolute else row["deltas"]
        else:
            continue
        for _, value in values:
            old = positions[key]
            new = value if absolute else _relative(old, value)
            if (not -.04 <= new[2] - old[2] <= 1.25 or abs(new[0] - before[key][0]) > .4
                    or abs(new[1] - before[key][1]) > .2):
                return False
            moved[key] += int(driving and new[2] - old[2] > .04)
            positions[key] = new
    return (moved["donkey"] >= 5 and all(moved[key] >= 3 for key in tracked.values())
            and all(math.dist(positions[key], after[key]) < .2 for key in positions)
            and all(after[key][2] - before[key][2] >= 5 and abs(after[key][0] - before[key][0]) < .4
                    for key in entity_ids))


class Journey:
    def __init__(self, steps, server, java, proxy, key, pointer, pack_url, pack_sha1, downloads, prompt_button):
        self.p, self.server, self.java, self.proxy = steps, server, java, proxy
        self.key, self.pointer = key, pointer
        self.pack_url, self.pack_sha1, self.prompt_button = pack_url, pack_sha1, prompt_button
        self.ids, self.originals, self.components = {}, {}, {}
        self.p.report.update(uuids=self.ids, original_freight=self.originals, components=self.components,
                             samples={}, inputs={}, menus={}, pack_downloads=downloads, pack_sessions={})

    def wait(self, label, predicate, seconds=12):
        return self.p.wait(predicate, label, timeout_seconds=seconds)

    def mark(self):
        return self.proxy.query(lambda conn: len(conn.events))

    def events(self, start=0, *, pending=False):
        if self.proxy.errors:
            raise RuntimeError(f"carriage packet observation failed: {self.proxy.errors}")
        if pending:
            with self.proxy.lock:
                return self.proxy.connections[-1].events[start:] if self.proxy.connections else []
        return self.proxy.query(lambda conn: conn.events[start:])

    def connect(self, label, *, fresh):
        self.p.call("minecraft_connect", {"server_addr": self.java.address})
        state = self.p.wait(lambda s: not s["overlay"]["open"] and
                            (s["screen"].get("class") == PROMPT_CLASS or s.get("in_play") is True),
                            label + "_pack_prompt_or_play", outside_play=True, timeout_seconds=35)
        prompt = state["screen"]
        record = self.p.report["pack_sessions"][label] = {"screen": prompt}
        if prompt.get("class") == PROMPT_CLASS:
            offer = [row for row in self.events(pending=True) if row["kind"] == "resource_pack_push"]
            self.p.check(label + "_only_exact_loopback_offer_at_prompt",
                         len(offer) == 1 and (offer[0]["url"], offer[0]["sha1"], offer[0]["required"])
                         == (self.pack_url, self.pack_sha1, True) and prompt.get("title") == PROMPT_TITLE)
            self.p.check(label + "_not_preaccepted", not any(row["kind"] == "resource_pack"
                         for row in self.events(pending=True)))
            record["prompt_png"] = capture(self.p, label + "-required-pack-prompt")
            # The offer is in Configuration, before the Play-only MCP screen
            # commands work. Use the owned Xwayland window, not a saved preference.
            with Image.open(record["prompt_png"]) as frame:
                self.p.check(label + "_stock_pack_prompt_geometry", frame.size == (854, 480))
            current = self.p.observe(outside_play=True)
            self.p.check(label + "_pack_prompt_ready", not current["overlay"]["open"]
                         and current["screen"] == prompt)
            # 26.3 PackConfirmScreen, GUI scale 2: left button (122,278)..(422,318).
            self.pointer.move(272, 298)
            self.pointer.button(True)
            self.pointer.button(False)
            record["click"] = {"button": self.prompt_button, "position": [272, 298]}
        else:
            self.p.check(label + "_no_cached_consent_on_fresh_client", not fresh)

        # A config-gated server need not enter Play after a failed pack. Retain
        # the actual action (including decline/failure), not a fabricated join.
        def terminal(_):
            return any(row.get("action") in (0, 1, 2, 5, 6, 7)
                       for row in self.events(pending=True) if row["kind"] == "resource_pack")

        try:
            self.p.wait(terminal, label + "_pack_terminal", outside_play=True, timeout_seconds=35, record=False)
        except ObservationDeadlineExpired:
            pass  # record and judge the successfully observed wire prefix below
        record["wire"] = [row for row in self.events(pending=True) if row["kind"].startswith("resource_pack")]
        self.p.check(label + "_same_offer_successfully_loaded", _pack_ok(self.events(pending=True), self.pack_url, self.pack_sha1))
        result = self.p.call("minecraft_wait_for_play", {"timeout_seconds": self.p.remaining(limit=25)})
        self.p.check(label + "_entered_play", result["in_play"] is True)

    def view(self):
        reply = self.p.call("minecraft_list_entities", {"radius": 12, "limit": 128})
        if reply["truncated"] or reply["visible_count"] != len(reply["entities"]):
            raise RuntimeError("incomplete Java carriage census")
        if any(e["entity_type"].endswith("minecart") for e in reply["entities"]):
            raise RuntimeError("minecart visible on a wagon-only road")
        result = {}
        for key, kind in TYPES.items():
            found = [e for e in reply["entities"] if e["entity_type"] == kind]
            if len(found) > 1:
                raise RuntimeError(f"ambiguous {kind} on private road: {found}")
            if found:
                result[key] = found[0]
        return result

    def data(self, key):
        if key == "wagon":
            # The interaction UUID is the authority, not the visual proxy UUID.
            selector = f"@e[type={WAGON_TYPE},{ROAD}]"
            uid, row = _one_entity(self.server.query(f"execute as {selector} run data get entity @s"))
        else:
            uid, row = _one_entity(self.server.query("data get entity " + self.ids[key]))
        if uid != self.ids[key]:
            raise RuntimeError(f"unexpected {key} UUID {uid}")
        return row

    def census(self, sample):
        # Includes drops behind the team. A second real (non-projection) body,
        # other than a dropped item, fails the private census.
        raw = sample["server"] = self.server.query(f"execute as @e[{ROAD}] run data get entity @s")
        by_id = {v: k for k, v in self.ids.items()}
        rows, seen, drops = {}, set(), []
        for line in raw.splitlines():
            if " has the following entity data: " not in line:
                continue
            uid, row = _one_entity(line)
            if uid in seen:
                raise RuntimeError(f"duplicate UUID in carriage census: {uid}")
            seen.add(uid)
            if uid in by_id:
                rows[by_id[uid]] = row
            elif "Item" in row:
                drops.append(_nbt_stack(fields(row["Item"])))
            else:
                raise RuntimeError(f"unexpected entity on private road: {uid}")
        sample["drops"] = drops
        if rows.keys() != self.ids.keys():
            raise RuntimeError(f"missing road entities: {self.ids.keys() - rows.keys()}")
        return rows

    @staticmethod
    def ready(state):
        p = state["player"]
        return (p["game_mode"] == "survival" and p["health"] > 0 and not p["in_water"]
                and state["dimension"] == "minecraft:overworld" and not state["screen"]["open"]
                and not state["overlay"]["open"] and state["container"]["container_id"] == 0
                and not state["container"]["carried"]["count"])

    def select(self, label, index, expected):
        self.p.call("minecraft_set_hotbar_slot", {"slot": index})
        state = self.wait(label + "_hand", lambda s: self.ready(s) and s["player"]["on_ground"]
                          and not s["player"]["crouching"] and s["player"]["selected_hotbar_slot"] == index
                          and _stack(s["selected_item"]) == expected)
        model = {HARNESS_SLOT: HARNESS_MODEL, WAGON_SLOT: WAGON_MODEL}.get(index)
        if model is not None:
            component = self.p.call("minecraft_read_item_components", {"source": "player", "slot": index})
            inventory = self.data("player")["Inventory"]
            packets = [row for row in self.events() if row.get("stacks")]
            self.p.report.setdefault("kits", {})[label] = {"java": component, "held": state["selected_item"],
                                                            "authoritative": inventory, "wire": packets}
            self.p.check(label + "_exact_model_in_inventory_and_hand",
                         _modeled(state["selected_item"], expected, model)
                         and _inventory_holds(inventory, index, expected, model)
                         and component["source"] == "player" and component["slot"] == index
                         and _stack(component) == expected and component["components"].get("minecraft:item_model") == model
                         and _inventory_model(packets, index, expected, model,
                                              self.wagon_craft_menu if model == WAGON_MODEL else None))

    def parcel(self, label, key, source, slot, menu_id=None):
        _, item, count, name = FREIGHT[key]
        receipt = self.p.call("minecraft_read_item_components", {"source": source, "slot": slot})
        components = receipt["components"]
        if source == "player" and label == "supplies":
            self.components[key] = components
        self.p.check(label + "_" + key + "_exact_components", _stack(receipt) == (item, count)
                     and receipt["slot"] == slot and receipt["source"] == source
                     and (source == "player" or receipt["container_id"] == menu_id)
                     and components == self.components[key] and "minecraft:custom_name" in components
                     and name in json.dumps(components["minecraft:custom_name"]))

    def road_scan(self, label):
        # Read all loaded support and clearance cells, not just the placement block.
        cells = {(x, y, z) for x in range(167, 172) for y in range(143, 146) for z in range(167, 224)}
        scan = self.p.call("minecraft_scan_blocks", {"min_x": 167, "max_x": 171, "min_y": 143, "max_y": 145,
                     "min_z": 167, "max_z": 223, "max_blocks": len(cells)})
        rows = {tuple(_xyz(row)): row["block_id"] for row in scan["blocks"]}
        self.p.report.setdefault("road_scans", {})[label] = {"cells": len(rows), "unexpected": [
            (pos, block) for pos, block in rows.items() if block != ("minecraft:stone" if pos[1] == 143 else "minecraft:air")]}
        self.p.check(label + "_complete_flat_rail_free_road", rows.keys() == cells and scan.get("next_offset") is None
                     and not self.p.report["road_scans"][label]["unexpected"])

    def setup(self, fixture):
        def command(text):
            self.p.remaining()
            self.p.report["fixture_commands"].append(text)
            self.server.command(text)

        command(f"gamemode spectator {PLAYER}")
        command(f"teleport {PLAYER} {' '.join(map(str, START))} 0 0")
        for z in range(168, 224, 16):
            self.java.wait_for_chunk((168, 143, z))
        # The southern view enters new mineshaft chunks on the second leg.
        # Clear natural underground chest carts before crafting anything;
        # neither connection's packet history is filtered or reset.
        fringe = "96 240 239 287"
        command(f"forceload add {fringe}")
        for x in range(96, 240, 16):
            for z in range(240, 288, 16):
                query = f"execute if block {x} 300 {z} minecraft:air run time query gametime"
                self.wait(f"road_fringe_loaded_{x}_{z}", lambda _, q=query: "time is " in self.server.query(q))
        command("kill @e[type=minecraft:chest_minecart,x=96,y=-64,z=240,dx=143,dy=206,dz=47]")
        command(f"forceload remove {fringe}")
        for step in fixture["steps"]:
            command(step["cmd"])
        for pos, block in ((FOUNDATION, "stone"), (TABLE, "crafting_table")):
            self.p.call("minecraft_wait_for_block_state", {**dict(zip("xyz", pos)), "block_id": "minecraft:" + block,
                                                          "timeout_seconds": self.p.remaining(limit=12)})
        self.road_scan("departure")
        supplies = {0: ONE, 1: ("minecraft:chest", 1), 2: (LEAD, 2), 4: (APPLES, 10),
                    5: ("minecraft:leather", 1), 6: ("minecraft:string", 1), 7: ("minecraft:iron_ingot", 1)}
        supplies.update({slot: (item, n) for slot, item, n, _ in FREIGHT.values()})
        supplies.update({slot: ("minecraft:" + item, 1) for slot, item in enumerate(RECIPE.values(), 11)})
        expected = sorted(supplies.items())
        state = self.wait("bare_road_and_survival_kit", lambda s: self.ready(s) and s["player"]["on_ground"]
                          and math.dist(_xyz(s["player"]), START) < .1 and _java_player(s) == expected
                          and set(self.view()) == {"donkey", "cow"}, 20)
        self.ids.update(player=state["player"]["entity_uuid"], **{k: v["entity_uuid"] for k, v in self.view().items()})
        wild = self.p.report["wild"] = self.data("donkey")
        self.p.check("wild_unowned_unladen_donkey", wild.get("Tame", "0b") == "0b" and "Owner" not in wild
                     and int(wild.get("Temper", "0")) == 0 and wild["ChestedHorse"] == "0b"
                     and _equipment(wild, "saddle") is None and _holder(wild) is None)
        cow = self.p.report["original_passenger"] = self.data("cow")
        self.p.check("living_free_adult_cow", float(cow["Health"].rstrip("fF")) > 0
                     and int(cow.get("Age", "0")) == 0 and _holder(cow) is None)
        player = self.data("player")
        self.p.check("server_kit_without_wagon_or_harness", _server_player(player) == expected and int(player["playerGameType"]) == 0)
        for key, (slot, item, count, name) in FREIGHT.items():
            original, = [e for e in _items(player["Inventory"]) if e[0] == slot]
            self.p.check(key + "_original_parcel", original[1] == (item, count)
                         and name in fields(original[2])["minecraft:custom_name"])
            self.originals[key] = original
            self.parcel("supplies", key, "player", slot)

    def move_stack(self, label, state, src, dst, stack):
        menu = state["container"]["container_id"]
        self.p.check(label + "_source", _stack(container_slot(state, src)) == stack
                     and not container_slot(state, dst)["count"] and not state["container"]["carried"]["count"])
        start = self.mark()
        _click(self.p, src)
        self.wait(label + "_pickup", lambda s: s["container"]["container_id"] == menu and s["screen"]["open"]
                  and _stack(s["container"]["carried"]) == stack and not container_slot(s, src)["count"])
        _click(self.p, dst)
        state = self.wait(label + "_placed", lambda s: s["container"]["container_id"] == menu and s["screen"]["open"]
                          and not s["container"]["carried"]["count"] and not container_slot(s, src)["count"]
                          and _stack(container_slot(s, dst)) == stack)
        clicks = [e for e in self.events(start) if e["kind"] == "container_click"]
        self.p.report["inputs"][label] = clicks
        self.p.check(label + "_ordinary_clicks", [(e["menu"], e["slot"], e["button"], e["action"]) for e in clicks]
                     == [(menu, src, 0, 0), (menu, dst, 0, 0)])
        return state

    def close(self, label):
        self.p.call("minecraft_close_screen")
        return self.wait(label + "_closed", self.ready)

    def craft(self):
        self.p.call("minecraft_open_inventory")
        state = self.wait("personal_grid", lambda s: s["screen"]["open"] and s["container"]["container_id"] == 0
                          and s["container"]["slot_count"] == 46 and not any(container_slot(s, i)["count"] for i in range(5)))
        for slot, item in enumerate(("leather", "string", "iron_ingot"), 1):
            state = self.move_stack("harness_" + item, state, 40 + slot, slot, ("minecraft:" + item, 1))
        self.wait("harness_recipe_model", lambda s: _modeled(container_slot(s, 0), HARNESS, HARNESS_MODEL))
        capture(self.p, "carriage-harness-recipe")
        state = self.move_stack("take_harness", state, 0, 36 + HARNESS_SLOT, HARNESS)
        self.p.check("harness_recipe_consumes_all_three", not any(container_slot(state, i)["count"] for i in range(5)))
        self.close("harness_recipe")
        self.select("crafted_harness", HARNESS_SLOT, HARNESS)

        self.select("crafting_table", EMPTY_HAND, None)
        self.aim_block("crafting_table", TABLE, "minecraft:crafting_table", .55)
        self.click()
        state = self.wait("wagon_grid", lambda s: s["screen"]["open"] and s["container"]["container_id"] > 0
                          and s["container"]["menu_class"] == "net.minecraft.world.inventory.CraftingMenu"
                          and s["container"]["slot_count"] == 46 and not any(container_slot(s, i)["count"] for i in range(10)))
        self.wagon_craft_menu = state["container"]["container_id"]
        for i, (slot, item) in enumerate(RECIPE.items(), 12):
            state = self.move_stack(f"wagon_ingredient_{slot}", state, i, slot, ("minecraft:" + item, 1))
        self.wait("wagon_recipe_model", lambda s: _modeled(container_slot(s, 0), WAGON, WAGON_MODEL))
        capture(self.p, "carriage-wagon-recipe")
        state = self.move_stack("take_wagon", state, 0, 37 + WAGON_SLOT, WAGON)
        self.p.check("wagon_recipe_consumes_all_eight", not any(container_slot(state, i)["count"] for i in range(10)))
        self.close("wagon_recipe")

    def aim_block(self, label, pos, block, surface):
        x, y, z = pos
        self.java.look_at(x + .5, y + surface, z + .5)
        return self.wait(label + "_blocks_in_reach", lambda s: self.ready(s)
                         and (s.get("target") or {}).get("block_id") == block and tuple(_xyz(s["target"])) == pos)

    def walk(self, label, x, z):
        # Short orthogonal on-foot approaches around the outside of the rig.
        # Separate axis legs avoid driving into the wagon or either animal.
        route = self.p.report["inputs"][label] = []
        for axis, target in (("x", x), ("z", z)):
            for _ in range(4):
                state = self.p.observe()
                here = state["player"][axis]
                delta = target - here
                if abs(delta) <= .42:
                    break
                yaw = (-90 if delta > 0 else 90) if axis == "x" else (0 if delta > 0 else 180)
                ticks = max(1, min(34, int((abs(delta) - .14) / .22)))
                self.p.call("minecraft_look", {"yaw_deg": yaw, "pitch_deg": 0})
                self.p.call("minecraft_press_inputs", {"keys": ["forward"], "ticks": ticks})
                self.p.call("minecraft_wait_ticks", {"ticks": 5})
                route.append({"axis": axis, "from": here, "target": target, "ticks": ticks})
        state = self.p.observe()
        self.p.check(label + "_reached_on_foot", self.ready(state) and state["player"]["on_ground"]
                     and math.hypot(state["player"]["x"] - x, state["player"]["z"] - z) < .57)

    def click(self):
        self.pointer.button(True, 3)
        self.pointer.button(False, 3)

    def use(self, label, who, slot, stack, *, secondary=False):
        self.select(label, slot, stack)
        target = self.view()[who]
        self.p.check(label + "_same_target", target["entity_uuid"] == self.ids[who])
        # Shift must already be down when vanilla processes the use binding.
        with _held(self.key, "Shift_L") if secondary else nullcontext():
            if secondary:
                self.wait(label + "_shift", lambda s: s["player"]["crouching"] and s["player"]["eye_y"] < 145.4)
            height = {"wagon": .68, "donkey": .75, "cow": .7}[who]
            self.java.look_at(target["x"], target["y"] + height, target["z"])
            aimed = self.wait(label + "_ray", lambda s: self.ready(s) and s["player"]["crouching"] == secondary
                              and (s.get("target") or {}).get("entity_uuid") == self.ids[who]
                              and s["target"]["entity_id"] == target["entity_id"] and _stack(s["selected_item"]) == stack)
            start = self.mark()
            self.click()
            self.wait(label + "_sent", lambda _: any(e["kind"] == "interact" for e in self.events(start)))
        events = self.events(start)
        self.p.report["inputs"][label] = {"hit": aimed["target"], "held": aimed["selected_item"], "wire": events}
        self.p.check(label + "_one_main_use", _use_matches(events, target["entity_id"], [0], secondary))
        return start

    def mount(self, label):
        start = self.use(label, "donkey", EMPTY_HAND, None)
        def seated(state):
            donkey = self.view()["donkey"]
            player = state["player"]
            return (donkey["passengers"] == [self.ids["player"]] and player["entity_uuid"] == self.ids["player"]
                    and math.dist(_xyz(player), [donkey["x"], donkey["y"] + .5125, donkey["z"]]) < .12)
        self.wait(label + "_rider", seated)
        return start

    def dismount(self, label):
        donkey = self.view()["donkey"]["entity_id"]
        start = self.mark()
        self.p.call("minecraft_press_inputs", {"keys": ["sneak"], "ticks": 1})
        state = self.wait(label + "_on_foot", lambda s: self.ready(s) and not s["player"]["crouching"]
                          and s["player"]["on_ground"] and s["player"]["x"] > 169.6
                          and not self.view()["donkey"]["passengers"])
        events = self.p.report["inputs"][label + "_dismount"] = self.events(start)
        detach = [i for i, e in enumerate(events) if e["kind"] == "set_passengers"
                  and e["entity"] == donkey and not e["passengers"]]
        landing = [i for i, e in enumerate(events) if e["kind"] == "player_position"]
        self.p.check(label + "_detach_before_landing", len(detach) == len(landing) == 1
                     and detach[0] < landing[0] and events[landing[0]]["relative_flags"] == 0
                     and math.dist(_xyz(state["player"]), events[landing[0]]["pos"]) < .1)

    def tame(self):
        # Ten distinct debits raise temper from zero to 100; exactly one wild ride.
        for n in range(10, 0, -1):
            self.use(f"feed_{n}", "donkey", 4, (APPLES, n))
            self.wait(f"apple_{n}_spent", lambda s: item_count(s, APPLES) == n - 1)
        fed = self.p.report["fed"] = self.data("donkey")
        self.p.check("fed_but_not_owned", int(fed["Temper"]) == 100 and "Owner" not in fed)
        ident = self.view()["donkey"]["entity_id"]
        start = self.mount("wild_ride")
        self.wait("tame_hearts", lambda _: any(e.get("entity") == ident and e.get("status") == 7
                  for e in self.events(start)), 45)
        animal = self.p.report["tamed"] = self.data("donkey")
        self.p.check("driver_earned_ownership", animal["Tame"] == "1b" and _uuid(animal["Owner"]) == self.ids["player"])
        self.dismount("tame")
        for index, item in enumerate((ONE, ("minecraft:chest", 1))):
            self.use(f"equip_{index}", "donkey", index, item)
            self.wait(f"equip_{index}_spent", lambda s: not item_count(s, item[0]))

    def place(self):
        self.select("place_wagon", WAGON_SLOT, WAGON)
        aimed = self.aim_block("flat_wagon_foundation", FOUNDATION, "minecraft:stone", 1.0)
        self.p.check("only_main_hand_can_place", _modeled(aimed["player"]["main_hand"], WAGON, WAGON_MODEL)
                     and aimed["player"]["off_hand"]["count"] == 0)
        self.p.check("no_wagon_before_use", set(self.view()) == {"donkey", "cow"})
        start = self.mark()
        self.click()
        self.wait("one_wagon_placed", lambda s: not item_count(s, WAGON[0])
                  and set(self.view()) == set(TYPES))
        view = self.view()
        wagon = view["wagon"]
        self.ids["wagon"] = wagon["entity_uuid"]
        uses = [row for row in self.events(start) if row["kind"] == "use_item_on"]
        self.p.report["inputs"]["place"] = uses
        # A paper carrier has PASS in stock. The same physical press checks
        # the empty off hand too, against the same face, without a second kit.
        self.p.check("one_wagon_from_main_hand_on_top_of_stone", uses == [
            {"kind": "use_item_on", "hand": hand, "block": wire.pack_block_position(FOUNDATION).hex(), "face": 1}
            for hand in (0, 1)]
            and len(set(self.ids.values())) == 4 and math.dist(_xyz(wagon), ORIGIN) < .12)
        empty = self.p.report["placed_authority"] = self.data("wagon")
        self.p.check("real_empty_owned_wagon_not_mounted_or_hitched", empty["Items"] == "[]" and not wagon["passengers"]
                     and _uuid(empty["carriages:Owner"]) == self.ids["player"] and _holder(empty) is None)
        self.wait("placed_display_metadata_arrived", lambda _: _field(self.events(), view["display"]["entity_id"], "stack") is not None)
        self.display("placed", view)

    def display(self, label, view):
        entities = {key: view[key]["entity_id"] for key in ("wagon", "display", "cow")}
        events = self.events()
        rendered = entities["display"]
        pair = {event["type"]: event for event in events if event["kind"] == "add_entity"
                and event["entity"] in (entities["wagon"], rendered)}
        updates = [event for event in events if event["kind"] == "set_entity_data"
                   and event["entity"] in (entities["wagon"], rendered)]
        self.p.report.setdefault("bodies", {})[label] = {"spawns": pair, "metadata": updates}
        hit, body = (pair.get(TYPES[key], {}) for key in ("wagon", "display"))
        self.p.check(label + "_separate_server_hitbox_and_exact_wagon_model", hit.get("uid") == self.ids["wagon"]
                     and body.get("uid") == view["display"]["entity_uuid"] == _display_uuid(self.ids["wagon"])
                     and _field(updates, entities["wagon"], "width") == 2
                     and abs(_field(updates, entities["wagon"], "height", 0) - 1.4) < 1e-5
                     and _field(updates, entities["wagon"], "response") is True
                     and _field(updates, rendered, "context") == 8
                     and _field(updates, rendered, "stack") == {"item": WAGON[0], "count": 1, "model": BODY_MODEL}
                     and body["entity"] < 0 and body["entity"] != hit["entity"]
                     and math.dist(hit["pos"], body["pos"]) < .12
                     and math.dist(_xyz(view["wagon"]), _xyz(view["display"])) < .12
                     and _independent_passenger(events, entities))
        self.p.check(label + "_no_minecart_publication", not any(event["kind"] == "move_minecart_along_track"
                     or (event.get("type") or "").endswith("minecart") for event in events))

    def lead(self, key, count):
        label = "lead_" + key
        entity = self.view()[key]["entity_id"]
        start = self.use(label, key, 2, (LEAD, count))
        self.wait(label + "_attached", lambda s: item_count(s, LEAD) == count - 1
                  and _field(self.events(start), entity, "holder") == s["player"]["entity_id"])
        row = self.p.report[label] = self.data(key)
        self.p.check(label + "_owned", _holder(row) == self.ids["player"])

    def handle(self, label, *, secondary=False):
        return self.use(label, "wagon", HARNESS_SLOT, HARNESS, secondary=secondary)

    def transfer(self, key, unload=False):
        label = ("take_" if unload else "load_") + key
        index, item, count, _ = FREIGHT[key]
        menu_class, first, cargo = MENUS[key]
        player = first + index - 9
        src, dst = (cargo, player) if unload else (player, cargo)
        start = self.use(label + "_open", key, EMPTY_HAND, None, secondary=key == "donkey")
        state = self.wait(label + "_menu", lambda s: s["screen"]["open"] and s["container"]["container_id"] > 0
                          and s["container"]["menu_class"] == menu_class and s["container"]["slot_count"] == first + 36
                          and _stack(container_slot(s, src)) == (item, count))
        menu = self.p.report["menus"][label] = state["container"]
        if key == "donkey":
            opens = [e for e in self.events(start) if e["kind"] == "mount_screen_open"]
            self.p.check(label + "_saddled_pack", _stack(container_slot(state, 0)) == ONE and opens == [
                {"kind": "mount_screen_open", "menu": menu["container_id"], "columns": 5,
                 "entity": self.view()[key]["entity_id"]}])
        else:
            opens = [e for e in self.events(start) if e["kind"] == "open_screen"]
            self.p.check(label + "_wagon_menu", state["screen"]["title"] == "Wagon" and len(opens) == 1
                         and opens[0]["menu"] == menu["container_id"])
        self.parcel(label + "_source", key, "container", src, menu["container_id"])
        if unload:
            capture(self.p, label + "-before")
        state = self.move_stack(label, state, src, dst, (item, count))
        self.parcel(label + "_destination", key, "container", dst, menu["container_id"])
        self.p.check(label + "_one_copy", sum(r["count"] for r in state["container"]["slots"] if r["item_id"] == item) == count)
        if not unload:
            capture(self.p, label + "-after")
        closed = self.close(label)
        self.p.check(label + "_player_balance", item_count(closed, item) == (count if unload else 0))

    def sample(self, label, *, riding=False, aboard=True, hitched=True, delivered=()):
        state = self.p.observe()
        view = self.view() | {"player": state["player"]}
        sample = self.p.report["samples"][label] = {"java": view, "inventory": state["inventory"],
                                                  "tick_lo": simulation_tick(self.server)}
        rows = self.census(sample)
        sample["tick_hi"] = simulation_tick(self.server)
        pos = sample["positions"] = {key: _pos(row) for key, row in rows.items()}
        pos["display"] = _xyz(view["display"])
        donkey, wagon, cow, player = (rows[k] for k in ("donkey", "wagon", "cow", "player"))
        events = self.events()
        entity_ids = {key: row["entity_id"] for key, row in view.items()}
        mount_id, wagon_id = entity_ids["donkey"], entity_ids["wagon"]
        harness = [s for s in state["inventory"] if s["item_id"] == HARNESS[0]]
        checks = sample["checks"] = {
            "driver": self.ready(state) and int(player["playerGameType"]) == 0 and _server_player(player) == _java_player(state),
            "seat_identity": _convoy_ok(view, self.ids, riding, aboard),
            "published_seats": (_independent_passenger(events, entity_ids)
                                and _field(events, mount_id, "passengers", []) == ([entity_ids["player"]] if riding else [])),
            "draft": (donkey["Tame"] == "1b" and _uuid(donkey["Owner"]) == self.ids["player"]
                      and donkey["ChestedHorse"] == "1b" and _equipment(donkey, "saddle") == ONE),
            "owned_wagon": _uuid(wagon["carriages:Owner"]) == self.ids["player"],
            "hitch": (_holder(wagon) == (self.ids["donkey"] if hitched else None)
                      and _field(events, wagon_id, "holder", 0) == (mount_id if hitched else 0)
                      and _holder(donkey) is None and _holder(cow) is None),
            "harness": (len(harness) == 1 and _modeled(harness[0], HARNESS, HARNESS_MODEL)
                        and _inventory_holds(player["Inventory"], HARNESS_SLOT, HARNESS, HARNESS_MODEL)),
            "lead_custody": (all(item == LEAD for item, _ in sample["drops"])
                             and sum(n for _, n in sample["drops"]) + item_count(state, LEAD) + int(hitched) == 2),
            "freight": _freight_ok(rows, self.originals, delivered),
            "same_place": all(math.dist(pos[k], _xyz(view[k])) < .2 for k in self.ids),
            "road": (all(160 < x < 175 and 143.9 < y < 146 and 160 < z < 223 for x, y, z in pos.values())
                     and abs(pos["donkey"][2] - pos["wagon"][2] - HITCH_DISTANCE) < .25
                     and abs(pos["donkey"][0] - pos["wagon"][0]) < .25),
            "living_cow": float(cow["Health"].rstrip("fF")) > 0 and int(cow.get("Age", "0")) == 0,
        }
        if aboard:
            checks["passenger"] = math.dist(pos["cow"], [pos["wagon"][0], pos["wagon"][1] + SEAT_HEIGHT, pos["wagon"][2]]) < .15
        else:
            x, y, z = pos["cow"]
            floor = self.p.call("minecraft_read_block", {"x": math.floor(x), "y": 143, "z": math.floor(z)})
            checks["landed"] = abs(y - 144) < .1 and floor["block_id"] == "minecraft:stone" and cow["OnGround"] == "1b"
        self.p.check(label, all(checks.values()))
        return pos

    def side_shot(self, label, *, aboard):
        view = self.view()
        wagon, donkey = view["wagon"], view["donkey"]
        aim_x = (wagon["x"] + donkey["x"]) / 2
        aim_z = (wagon["z"] + donkey["z"]) / 2
        self.walk(label + "_get_side_view", 173.2, aim_z - .85)
        self.java.look_at(aim_x, wagon["y"] + .8, aim_z)
        self.p.call("minecraft_wait_ticks", {"ticks": 4})
        state = self.p.observe()
        view = self.view() | {"player": state["player"]}
        eye = state["player"]
        dx, dz = aim_x - eye["x"], aim_z - eye["z"]
        yaw = math.degrees(math.atan2(-dx, dz))
        pitch = -math.degrees(math.atan2(wagon["y"] + .8 - eye["eye_y"], math.hypot(dx, dz)))
        self.p.check(label + "_same_team_framed_from_side", self.ready(state) and eye["on_ground"]
                     and eye["x"] - aim_x > 4 and _convoy_ok(view, self.ids, False, aboard)
                     and abs((eye["yaw"] - yaw + 180) % 360 - 180) < 2 and abs(eye["pitch"] - pitch) < 2)
        self.p.report.setdefault("camera", {})[label] = {key: state["player"][key] for key in ("x", "y", "z", "yaw", "pitch")}
        capture(self.p, label)
        self.walk(label + "_return_to_team", 170.65, aim_z)

    def drive(self, label):
        self.mount(label + "_mount")
        self.p.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 0})
        self.wait(label + "_facing_road", lambda s: self.ready(s) and abs(s["player"]["yaw"]) < .1)
        before = self.sample(label + "_seated", riding=True)
        start = self.mark()
        self.p.call("minecraft_press_inputs", {"keys": ["forward"], "ticks": 28})

        def stopped(_):
            if not any(row.get("keys") == 0 for row in self.events(start)):
                return False
            view = self.view()
            return (abs(view["donkey"]["velocity"]["z"]) < .008
                    and abs(view["donkey"]["z"] - view["wagon"]["z"] - HITCH_DISTANCE) < .15)

        self.wait(label + "_braked", stopped)
        after = self.sample(label + "_arrived", riding=True)
        self.p.call("minecraft_wait_ticks", {"ticks": 10})
        held = self.sample(label + "_stationary", riding=True)
        self.p.check(label + "_stays_parked_on_release", all(math.dist(after[key], held[key]) < .07 for key in after)
                     and self.p.report["samples"][label + "_stationary"]["tick_lo"]
                     > self.p.report["samples"][label + "_arrived"]["tick_hi"])
        events = self.p.report["inputs"][label] = self.events(start)
        seated = self.p.report["samples"][label + "_seated"]["java"]
        arrived = self.p.report["samples"][label + "_stationary"]["java"]
        entity_ids = {k: row["entity_id"] for k, row in seated.items()}
        self.p.check(label + "_whole_convoy_moved", all(arrived[k]["entity_id"] == v for k, v in entity_ids.items())
                     and _leg_ok({key: _xyz(seated[key]) for key in seated}, held, events, entity_ids))
        self.p.report.setdefault("camera", {})[label + "-driver"] = arrived["player"]
        capture(self.p, label + "-driver")
        self.dismount(label)
        self.side_shot(label + "-parked-with-passenger", aboard=True)
        return self.sample(label + "_parked")

    def restart(self, parked):
        self.p.report["save"] = self.server.save_all(timeout=self.p.remaining(limit=30))
        world = self.server.world_dir.stat()
        self.java.disconnect()
        result = self.p.report["restart"] = self.server.clean_restart()
        self.p.check("same_server_and_world", result["same_binary"] == str(self.server.binary)
                     and result["same_world_dir"] == str(self.server.world_dir) and os.path.samestat(world, self.server.world_dir.stat()))
        self.connect("reopened", fresh=False)
        self.java.wait_for_chunk(tuple(map(math.floor, parked["wagon"])))
        self.p.check("second_play", self.proxy.query(lambda _: sum(c.played for c in self.proxy.connections)) == 2)
        self.wait("same_saved_team_reappeared", lambda s: self.ready(s) and s["player"]["on_ground"]
                  and _convoy_ok(self.view() | {"player": s["player"]}, self.ids, False, True), 25)
        self.select("reloaded_harness", HARNESS_SLOT, HARNESS)
        self.display("reopened", self.view())
        restored = self.sample("restored_loaded_carriage")
        self.p.check("saved_poses", all(math.dist(parked[k], restored[k]) < .15 for k in parked))
        self.side_shot("reopened-carriage-with-passenger", aboard=True)

    def exercise(self, fixture):
        # Observe the entire connection, including first Play. A random spawn
        # can stream unrelated mineshaft carts before the road teleport.
        spawn = "setworldspawn " + " ".join(str(math.floor(v)) for v in START)
        self.p.report["fixture_commands"].append(spawn)
        self.server.command(spawn)
        self.connect("fresh", fresh=True)
        self.p.check("loopback_archive_downloaded", bool(self.p.report["pack_downloads"]))
        self.setup(fixture)
        self.craft()
        self.place()
        self.walk("approach_from_the_side", 170.65, 170.3)
        self.tame()
        self.transfer("donkey")
        self.transfer("wagon")
        self.lead("donkey", 2)
        hitch = self.handle("hitch")
        self.wait("hitch_published", lambda _: _field(self.events(hitch), self.view()["wagon"]["entity_id"], "holder")
                  == self.view()["donkey"]["entity_id"])
        self.p.check("lead_transferred_to_real_wagon", _holder(self.data("wagon")) == self.ids["donkey"]
                     and _holder(self.data("donkey")) is None)
        self.lead("cow", 1)
        self.handle("board")
        self.wait("cow_aboard_without_mount_packet", lambda s: _convoy_ok(self.view() | {"player": s["player"]}, self.ids, False, True))
        self.sample("loaded_and_hitched_off_rails")
        self.side_shot("loaded-side-with-passenger", aboard=True)
        self.restart(self.drive("departure"))
        parked = self.drive("continuation")
        self.handle("unload", secondary=True)
        self.wait("same_cow_beside_wagon", lambda s: _convoy_ok(self.view() | {"player": s["player"]}, self.ids, False, False)
                  and self.data("cow")["OnGround"] == "1b")
        self.sample("unloaded_still_hitched", aboard=False)
        # The cow now occupies the near side. Walk around her to the tailgate
        # so both uses actually hit the wagon, not the unloaded passenger.
        x, _, z = parked["wagon"]
        self.walk("clear_passenger", x + 3.3, z - 2.2)
        self.walk("approach_tailgate", x, z - 2.2)
        unhitch = self.handle("unhitch", secondary=True)
        self.wait("wagon_detached", lambda _: _field(self.events(unhitch), self.view()["wagon"]["entity_id"], "holder") == 0)
        self.sample("empty_seat_and_no_hitch", aboard=False, hitched=False)
        self.transfer("wagon", unload=True)
        self.sample("wagon_only_delivered", aboard=False, hitched=False, delivered=("wagon",))
        self.side_shot("unloaded-at-destination", aboard=False)
        self.transfer("donkey", unload=True)
        for key, (slot, *_) in FREIGHT.items():
            self.parcel("delivered", key, "player", slot)
        self.p.call("minecraft_open_inventory")
        self.wait("delivered_inventory", lambda s: s["screen"]["open"] and s["container"]["slot_count"] == 46)
        capture(self.p, "delivered-inventory")
        self.close("delivered_inventory")
        self.road_scan("delivery")
        self.display("delivered", self.view())
        final = self.sample(PROVING_ASSERTION, aboard=False, hitched=False, delivered=tuple(FREIGHT))
        self.p.check("unloaded_at_second_stop", math.dist(parked["wagon"], final["cow"]) < 3
                     and math.dist(parked["wagon"], final["wagon"]) < .15)


def run(ctx: ProfileContext, scenario: dict) -> dict:
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is None
            or ctx.extra_args or os.environ.get("SCENE_SHOT_SCENARIO")):
        raise ValueError(f"{SCENARIO} requires --client java --windowed --plugins-dir <parent of carriages> without Loader")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{SCENARIO} requires pinned Core and Java 26.3")
    sha1 = os.environ.get("KRASNOKAMEN_CARRIAGE_PACK_SHA1", "")
    if not re.fullmatch(r"[0-9a-f]{40}", sha1):
        raise ValueError(f"{SCENARIO} requires the pinned lowercase KRASNOKAMEN_CARRIAGE_PACK_SHA1")
    pack = scenario["resource_pack"]
    if pack != {"item_models": MODELS, "required": True, "prompt_button": "Proceed"}:
        raise ValueError(f"unexpected resource-pack contract for {SCENARIO}")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    root = (ctx.artifact_dir / SCENARIO).resolve()
    plugins = root / "plugins"
    source = plugin_directory(ctx)
    package_files = ("plugin.toml", "plugin.wasm", "carriages.zip")
    if not all((source / "carriages" / name).is_file() for name in package_files):
        raise ValueError(f"{source} must contain the deployed carriages package and stock Java carriages.zip")
    if copy_plugins(source, plugins) != ["carriages"]:
        raise ValueError(f"{SCENARIO} needs only the carriages package in {source}")
    identity = _identity(binary, content)
    for name in package_files:
        path = plugins / "carriages" / name
        with path.open("rb") as stream:
            identity[name] = {"path": str(path), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    registry_file = content / "reports/registries.json"
    registry_bytes = registry_file.read_bytes()
    identity["registries"] = {"path": str(registry_file), "sha256": hashlib.sha256(registry_bytes).hexdigest()}
    registry = json.loads(registry_bytes)
    entities, items = ({row["protocol_id"]: key for key, row in registry[name]["entries"].items()}
                       for name in ("minecraft:entity_type", "minecraft:item"))
    reports = json.loads((content / "reports/packets.json").read_bytes())
    trace, java_root = root / "wire", root / "java"
    trace.mkdir()
    ctx.client_evidence.update(probe_scope=SCENARIO, server_binary_path=str(binary), inputs=identity,
                               server_binary_sha256=identity["server"]["sha256"], plugins_directory=str(plugins),
                               plugin_set_sha256=plugin_set_fingerprint(plugins), headless=False, java_version="26.3",
                               java_client_profile="vanilla", java_group_receipt=str(java_root / "group.json"),
                               carriage_wire=str(trace / "light-wire-trace.json"), seed=scenario["seed"],
                               world_dir=str(root / "server/world"), resource_pack_sha1=sha1)
    timeout = 420 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not 0 < timeout <= 3600:
        raise ValueError("scene-shot timeout must be in (0, 3600]")
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    steps.report["scope"] = ("One Survival driver, wild NoAI donkey and living NoAI cow, two named loads, stock Java pack "
                             "consent and wire receipts, clean parked restart. PNGs require independent visual review.")
    try:
        with steps, _serve_pack(plugins / "carriages/carriages.zip", sha1) as (url, downloads), ProtocolServer(
                binary=binary, run_dir=root / "server", vanilla_data=content, port=reserve_matrix_port(port_range=PORT_RANGE),
                port_range=PORT_RANGE, seed=scenario["seed"], plugins_dir=plugins, view_distance=4,
                command_timeout_seconds=30) as server:
            server.config_overrides["resource_pack"] = {"url": url, "sha1": sha1, "required": pack["required"],
                                                        "item_models": pack["item_models"]}
            ctx.logs.extend(map(str, (server.log_path, java_root / "client-00/client.log", java_root / "weston.log")))
            server.start(timeout=steps.remaining(limit=75))
            try:
                with closing(LightWireProxy(server.port, trace, _observer(reports, "clientbound", entities, items),
                                            _observer(reports, "serverbound", entities, items), decode_light=False)) as proxy:
                    with client_group(java_root, 1, proxy.address, client_profile="vanilla",
                            timeout_seconds=steps.remaining(limit=65), connect_on_start=False) as (client,):
                        steps.client = client
                        require_tools(client.list_tools(), TOOLS, SCENARIO)
                        java = JavaMatrixClient(PLAYER, client, proxy.address, root, timeout_seconds=20)
                        display = json.loads((java_root / "group.json").read_bytes())["display"]
                        window = acquire_window(display, steps.remaining(limit=8))
                        key = _java_keys(display)
                        with closing(Pointer(window)) as pointer:
                            Journey(steps, server, java, proxy, key, pointer, url, sha1, downloads,
                                    pack["prompt_button"]).exercise(scenario)
                steps.check("unmodified_wire_observed", not proxy.errors)
            finally:
                if server.running:
                    server.stop()
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    return {"scenario": steps.report, "screenshots": steps.report["screenshots"],
            "seed": scenario["seed"], "client_evidence": ctx.client_evidence}
