"""Physical player-input regressions on the harness-owned native window."""
from __future__ import annotations

import ctypes as c
import time
import uuid

from . import native_client
from .menu_observer import holds, observe_menu
from .native_craft_drag import Pointer, center
from .native_v2 import _echo
from .probe_steps import ObservationDeadlineExpired, ProbeSteps


def sent_drop_actions(state: dict) -> dict[str, int]:
    """The client's serverbound drop counters (`minecraft_observe` -> `sent_actions`), fail-closed.

    CLIENT-HELD-DROP-KEY-DOUBLE-DROP cannot be judged from `packets.counts` (clientbound only), so
    the client publishes a monotonic count of the PLAYER_ACTION drops it handed to the network
    writer. A build without the counters is an unreadable verdict, never a pass.
    """
    sent = state.get("sent_actions")
    if not isinstance(sent, dict):
        raise RuntimeError("native-v2-input-menus needs sent_actions in the observation: "
                           "this client build has no serverbound PLAYER_ACTION counters")
    values = {name: sent.get(name) for name in ("drop_item", "drop_stack")}
    if not all(isinstance(value, int) for value in values.values()):
        raise RuntimeError(f"sent_actions must carry integer drop_item/drop_stack: {sent!r}")
    return values


def one_drop(before: dict[str, int], after: dict[str, int]) -> bool:
    """One physical press: exactly one item dropped, and no whole-stack drop."""
    return (after["drop_item"] - before["drop_item"] == 1
            and after["drop_stack"] == before["drop_stack"])


def _input(steps: ProbeSteps, *, key: int | None = None, button: int | None = None,
           point: tuple[int, int] | None = None, control: bool = False) -> None:
    pointer = Pointer(steps.client.p4_window)
    before = steps.observe()["client_tick"]
    pointer.x.XKeysymToKeycode.argtypes = [c.c_void_p, c.c_ulong]
    pointer.x.XKeysymToKeycode.restype = c.c_ubyte
    pointer.xt.XTestFakeKeyEvent.argtypes = [c.c_void_p, c.c_uint, c.c_int, c.c_ulong]
    def event(code: int, down: bool) -> None:
        if not code or not pointer.xt.XTestFakeKeyEvent(pointer.display, code, int(down), 0):
            raise RuntimeError(f"owned Weston refused keycode {code}")
    controlcode = 0
    try:
        keycode = pointer.x.XKeysymToKeycode(pointer.display, key) if key is not None else None
        controlcode = pointer.x.XKeysymToKeycode(pointer.display, 0xffe3) if control else None
        if point is not None:
            pointer.move(*point)
        if control:
            event(controlcode, True)
        started = time.monotonic_ns()
        if key is not None:
            event(keycode, True)
            event(keycode, False)
        if button is not None:
            # Queue both edges before flushing; Pointer.button synchronizes each
            # edge separately, stretching short clicks by an X-server round trip.
            for down in (True, False):
                if not pointer.xt.XTestFakeButtonEvent(pointer.display, button, int(down), 0):
                    raise RuntimeError("owned Weston refused mouse button")
                pointer.down = button if down else None
        elapsed = (time.monotonic_ns() - started) / 1_000_000
    finally:
        if controlcode:
            event(controlcode, False)
        pointer.x.XSync(pointer.display, 0)
        pointer.close()
    steps.report.setdefault("physical_input_ms", []).append(elapsed)
    steps.check("physical_press_release_under_tick", elapsed < 50)
    steps.wait(lambda s: s["client_tick"] >= before + 2, "physical_input_processed")


def _hold_key(steps: ProbeSteps, key: int, ticks: int) -> None:
    """Press and hold one physical key across client ticks, then release it."""
    pointer = Pointer(steps.client.p4_window)
    pointer.x.XKeysymToKeycode.argtypes = [c.c_void_p, c.c_ulong]
    pointer.x.XKeysymToKeycode.restype = c.c_ubyte
    pointer.xt.XTestFakeKeyEvent.argtypes = [c.c_void_p, c.c_uint, c.c_int, c.c_ulong]
    code = pointer.x.XKeysymToKeycode(pointer.display, key)
    try:
        if not code or not pointer.xt.XTestFakeKeyEvent(pointer.display, code, 1, 0):
            raise RuntimeError(f"owned Weston refused keycode {key}")
        pointer.x.XFlush(pointer.display)
        steps.call("minecraft_wait_ticks", {"ticks": ticks})
    finally:
        pointer.xt.XTestFakeKeyEvent(pointer.display, code, 0, 0)
        pointer.x.XFlush(pointer.display)
        pointer.close()


def _shot(steps: ProbeSteps, label: str) -> dict:
    frame = native_client.capture(steps.client, steps.artifact_dir.parent, label)
    steps.report.setdefault("captures", {})[label] = frame
    return frame



def _seed_main(steps: ProbeSteps, item: str, count: int, slot: int) -> None:
    # debug give addresses hotbar slots only. Fill earlier slots, use ordinary
    # give, then remove the filler without relying on the input under test.
    for hotbar in range(9):
        steps.fixture(f"debug give minecraft:stone 64 {hotbar}")
    if slot > 9:
        steps.fixture(f"give @s minecraft:stone {64 * (slot - 9)}")
    steps.fixture(f"give @s {item} {count}")
    steps.fixture("clear @s minecraft:stone")

def _open_inventory(steps: ProbeSteps, creative: bool) -> dict:
    steps.call("minecraft_open_inventory")
    state = steps.wait(lambda s: s["screen"]["open"], "input_inventory_open")
    if creative:
        tab = next(n for n in state["ui_nodes"]
                   if n["id"].startswith("creative/tab/") and n["label"] == "Survival Inventory")
        x, y, w, h = tab["bounds"]
        _input(steps, button=1, point=(round(x + w / 2), round(y + h / 2)))
        state = steps.wait(lambda s: any(n["id"] == "slot/9" for n in s["ui_nodes"]),
                           "creative_inventory_tab_open")
    return state


def _physical_short_click(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    """QA5-FAST-CLICK: a press and its release queued inside one client tick still
    start one attack (vanilla `KeyMapping.click` keeps the press for the next tick),
    so a physical short click on the aimed block destroys it.

    The inventory's own short click cannot prove this: a slot click is handled by the
    open screen on the press event, never by the attack key mapping, and it passes on
    the pre-fix client. This step runs before the scene freezes the server so the
    authoritative break lands on a ticking world.
    """
    from .native_v2 import _block
    x, y, z = origin
    target = {"x": x, "y": y + 1, "z": z + 3}
    steps.fixture("gamemode survival")
    steps.fixture(f"setblock {target['x']} {target['y']} {target['z']} minecraft:slime_block")
    _block(steps, target, "minecraft:slime_block")
    pointer = Pointer(steps.client.p4_window)
    try:
        # The press must reach this window even when the pointer starts elsewhere;
        # warp first, then aim, so the warp's own motion cannot spoil the look.
        pointer.move(60, 60)
    finally:
        pointer.close()
    steps.call("minecraft_wait_ticks", {"ticks": 1})
    steps.call("minecraft_look_at_block", {**target, "face": "north"})
    _shot(steps, "short-click-aim")
    _input(steps, button=1)
    # The break is the world's own answer: the client stops holding the aimed slot only
    # once its authoritative block state says air. A click the tick never saw leaves the
    # block standing, and the bounded wait reports that instead of hanging the scenario.
    try:
        steps.call("minecraft_wait_for_block_state", {
            **target, "block_id": "minecraft:air", "timeout_seconds": 10,
        })
        broke = True
    except RuntimeError:
        broke = False
    steps.check("physical_short_click_breaks_block", broke)
    _shot(steps, "short-click-broken")


def _swap_while_carrying(steps: ProbeSteps, state: dict) -> None:
    """HC-2-SWAP-WHILE-CARRYING: a container number or F press while a stack rides the
    cursor leaves the hovered slot untouched (vanilla keeps the slot until the cursor is
    placed); `ui/state.rs` guards the Swap mode with a non-empty cursor.
    """
    seeded = observe_menu(steps, "survival_swap_seeded")
    hovered = 11  # second player-inventory slot after the diamond stack
    steps.check("survival_swap_fixture_slots",
                holds(seeded["slots"][9], "minecraft:diamond", 12)
                and holds(seeded["slots"][hovered], "minecraft:emerald", 3))
    _input(steps, button=1, point=center(state, 9))
    carrying = observe_menu(steps, "survival_swap_picked")
    steps.check("survival_swap_cursor_holds_the_pickup",
                holds(carrying["carried"], "minecraft:diamond", 12)
                and carrying["slots"][9]["count"] == 0)
    for key, name in ((ord("1"), "swap_while_carrying_keeps_slot"),
                      (ord("f"), "offhand_swap_while_carrying_keeps_slot")):
        _input(steps, key=key, point=center(state, hovered))
        image = observe_menu(steps, "survival_" + name)
        steps.check(name, holds(image["slots"][hovered], "minecraft:emerald", 3)
                    and holds(image["carried"], "minecraft:diamond", 12))
    _input(steps, button=1, point=center(state, 9))
    returned = observe_menu(steps, "survival_swap_returned")
    steps.check("survival_swap_returned",
                holds(returned["slots"][9], "minecraft:diamond", 12)
                and returned["carried"]["count"] == 0
                and holds(returned["slots"][hovered], "minecraft:emerald", 3))
    # The rest of this branch expects an empty hotbar for the number keys.
    steps.fixture("clear @s minecraft:emerald")


def menus(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from PIL import Image, ImageChops
    _physical_short_click(steps, origin)
    steps.fixture("tick freeze")
    _echo(steps, "menu_world_frozen")
    for creative in (False, True):
        mode = "creative" if creative else "survival"
        steps.fixture(f"gamemode {mode}")
        steps.fixture("clear @s")
        _seed_main(steps, "minecraft:diamond", 12, 9)
        if not creative:
            # HC-2-SWAP-WHILE-CARRYING needs a second occupied slot to hover while the
            # diamond stack rides the cursor, and it must not be the hotbar slot a number
            # press swaps with. `give` fills the hotbar first, so fill it and the next
            # main slot (10) with stone to land the emeralds in main slot 11, then clear.
            for hotbar in range(9):
                steps.fixture(f"debug give minecraft:stone 64 {hotbar}")
            steps.fixture("give @s minecraft:stone 64")
            steps.fixture("give @s minecraft:emerald 3")
            steps.fixture("clear @s minecraft:stone")
        _echo(steps, mode + "_fixture")
        state = _open_inventory(steps, creative)
        seeded = observe_menu(steps, mode + "_seeded")
        steps.check(mode + "_fixture_slot", holds(seeded["slots"][9], "minecraft:diamond", 12))
        if not creative:
            _swap_while_carrying(steps, state)
        # Each number key exchanges precisely the hovered slot, not the selected hand.
        for number in range(1, 10):
            point = center(state, 9)
            _input(steps, key=ord(str(number)), point=point)
            image = observe_menu(steps, f"{mode}_number_{number}")
            steps.check(f"{mode}_number_{number}_moves_hovered", holds(image["slots"][35 + number], "minecraft:diamond", 12)
                        and image["slots"][9]["count"] == 0)
            _input(steps, key=ord(str(number)), point=point)
            image = observe_menu(steps, f"{mode}_number_{number}_return")
            steps.check(f"{mode}_number_{number}_returns", holds(image["slots"][9], "minecraft:diamond", 12))
        _input(steps, key=ord("f"), point=center(state, 9))
        image = observe_menu(steps, mode + "_offhand")
        steps.check(mode + "_hovered_offhand", holds(image["slots"][45], "minecraft:diamond", 12))
        _input(steps, key=ord("f"), point=center(state, 9))
        _input(steps, key=ord("q"), point=center(state, 9))
        image = observe_menu(steps, mode + "_drop_one")
        steps.check(mode + "_q_one", holds(image["slots"][9], "minecraft:diamond", 11))
        _input(steps, key=ord("q"), control=True, point=center(state, 9))
        image = observe_menu(steps, mode + "_drop_stack")
        steps.check(mode + "_control_q_stack", image["slots"][9]["count"] == 0)
        steps.call("minecraft_close_screen")
        steps.fixture("clear @s")
        _seed_main(steps, "minecraft:emerald", 3, 10)
        _echo(steps, mode + "_move_fixture")
        state = _open_inventory(steps, creative)
        seeded = observe_menu(steps, mode + "_move_seeded")
        steps.check(mode + "_move_fixture_slot", holds(seeded["slots"][10], "minecraft:emerald", 3))
        pointer = Pointer(steps.client.p4_window)
        try:
            pointer.move(25, 25)
            steps.call("minecraft_wait_ticks", {"ticks": 2})
            empty = _shot(steps, mode + "-cursor-empty")
        finally:
            pointer.close()
        _input(steps, button=1, point=center(state, 10))
        image = observe_menu(steps, mode + "_short_pickup")
        # Creative SET_CREATIVE_MODE_SLOT has no carried-stack field: its cursor
        # is local. Prove that cursor with pixels below and the exact destination
        # stack after reopening, not by asking the server to own it.
        carried_ok = (image["carried"]["count"] == 0 if creative else
                      holds(image["carried"], "minecraft:emerald", 3))
        steps.check(mode + "_short_click_exact_pickup",
                    carried_ok and image["slots"][10]["count"] == 0)
        pointer = Pointer(steps.client.p4_window)
        try:
            pointer.move(25, 25)
            steps.call("minecraft_wait_ticks", {"ticks": 2})
            held = _shot(steps, mode + "-cursor-held")
        finally:
            pointer.close()
        with Image.open(empty["retained_path"]) as a, Image.open(held["retained_path"]) as b:
            diff = ImageChops.difference(a.convert("RGB").crop((0, 0, 80, 80)),
                                         b.convert("RGB").crop((0, 0, 80, 80)))
            steps.check(mode + "_held_cursor_pixels", sum(max(p) > 8 for p in diff.getdata()) > 30)
        _input(steps, button=1, point=center(state, 11))
        steps.call("minecraft_close_screen")
        _open_inventory(steps, creative)
        image = observe_menu(steps, mode + "_reopened")
        steps.check(mode + "_move_persists", holds(image["slots"][11], "minecraft:emerald", 3)
                    and image["slots"][10]["count"] == 0 and image["carried"]["count"] == 0)
        _shot(steps, mode + "-reopened")
        steps.call("minecraft_close_screen")
    steps.fixture("tick unfreeze")
    steps.fixture("gamemode survival")
    # CLIENT-HELD-DROP-KEY-DOUBLE-DROP: vanilla dispatches the drop key once per press, so a
    # physical Q held across client ticks writes exactly one PLAYER_ACTION drop and takes one item
    # out of the selected stack. The fixture is seeded through the paths the menu legs already
    # prove, but the *selection* is the ordinary one: the number key inside the menu only moves the
    # stack into hotbar 0 (vanilla swaps the hovered slot with the hotbar), so the hotbar slot is
    # selected afterwards by a physical `1` with the screen closed, and the precondition is read
    # exactly as the base gate read it: `source=selected`.
    steps.fixture("clear @s")
    steps.fixture("kill @e[type=minecraft:item]")
    _seed_main(steps, "minecraft:diamond", 5, 9)
    state = _open_inventory(steps, False)
    _input(steps, key=ord("1"), point=center(state, 9))
    swapped = observe_menu(steps, "held_drop_fixture")
    steps.check("held_q_fixture_swapped", holds(swapped["slots"][36], "minecraft:diamond", 5))
    steps.call("minecraft_close_screen")
    _input(steps, key=ord("1"))
    steps.call("minecraft_wait_ticks", {"ticks": 2})
    fixture = steps.call("minecraft_read_item_components", {"source": "selected"})
    steps.report["held_q_fixture"] = {"item_id": fixture.get("item_id"),
                                      "count": fixture.get("count")}
    steps.check("held_q_fixture_selected",
                fixture.get("item_id") == "minecraft:diamond" and fixture.get("count") == 5)
    before = sent_drop_actions(steps.observe())
    steps.report["held_q_hold_ticks"] = 3
    _hold_key(steps, ord("q"), 3)
    steps.call("minecraft_wait_ticks", {"ticks": 4})
    after = sent_drop_actions(steps.observe())
    steps.report["held_q_drop_actions"] = {"before": before, "after": after}
    steps.check("held_drop_once", one_drop(before, after))
    remaining = steps.call("minecraft_read_item_components", {"source": "selected"})
    steps.report["held_q_selected_after"] = {"item_id": remaining.get("item_id"),
                                             "count": remaining.get("count")}
    steps.check("held_drop_leaves_the_hand", remaining.get("count") == 4)


def camera(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from PIL import Image, ImageChops

    from .native_v2 import _block

    x, y, z = origin
    destination = [x + 3.5, y + 4, z + .5]
    _block(steps, {"x": x + 3, "y": y - 1, "z": z}, "minecraft:obsidian")
    steps.fixture("tick freeze")
    _echo(steps, "freeze_ordered")
    before = steps.observe()
    steps.check("camera_server_is_frozen", before["tick_path"]["server_frozen"] is True)
    first = _shot(steps, "frozen-before-teleport")
    steps.fixture(f"tp @s {destination[0]} {destination[1]} {destination[2]} 90 0")
    after = steps.wait(lambda s: s["player"]["server_position"] == destination,
                       "frozen_teleport_received", wait_for_play=True)
    teleport = _shot(steps, "frozen-teleport-received")
    # The packet alone moves the camera to the teleport. Landing on the
    # prepared floor requires local ticks while the server stays frozen.
    floor_eye = first["camera_position"][1]

    def at_landing_eye(position: list[float]) -> bool:
        return abs(position[0] - destination[0]) < .05 and abs(position[1] - floor_eye) < .35

    target = after["client_tick"] + 1
    try:
        current = steps.wait(lambda s: s["player"]["on_ground"]
                             and at_landing_eye(s["player"]["camera_position"]),
                             "frozen_camera_landing", timeout_seconds=5, record=False)
    except ObservationDeadlineExpired:
        current = steps.observe()
    second = _shot(steps, "frozen-after-teleport")
    steps.report["frozen_teleport"] = {
        "client_ticks": [after["client_tick"], current["client_tick"]],
        "world_ticks": [before["tick_path"]["world_tick"], current["tick_path"]["world_tick"]],
        "received_position": after["player"]["server_position"],
        "first_captured_position": teleport["camera_position"],
        "last_captured_position": second["camera_position"],
        "floor_eye": floor_eye,
    }
    steps.check("camera_world_stays_frozen",
                current["tick_path"]["server_frozen"] is True
                and current["tick_path"]["world_tick"] == before["tick_path"]["world_tick"])
    steps.check("frozen_captured_camera_lands_after_teleport",
                second["frame_id"] != teleport["frame_id"]
                and at_landing_eye(second["camera_position"]))
    steps.check("frozen_teleport_keeps_client_clock_live", current["client_tick"] >= target)
    steps.call("minecraft_wait_ticks", {"ticks": 3})
    current = steps.observe()
    steps.check("frozen_client_clock_advances", current["client_tick"] > before["client_tick"])
    steps.check("frozen_camera_tracks_teleport",
                abs(current["player"]["camera_position"][0] - destination[0]) < .05)
    steps.check("frozen_new_frame", first["frame_id"] != second["frame_id"])
    with Image.open(first["retained_path"]) as a, Image.open(second["retained_path"]) as b:
        steps.check("frozen_camera_changes_pixels", ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox() is not None)
    steps.check("frozen_captured_camera_tracks_teleport",
                abs(second["camera_position"][0] - destination[0]) < .05)
    # Separate diagnostic for entity partial ticks; not a local camera assertion.
    steps.fixture(f"summon minecraft:zombie {x + 4.5} {y} {z + 4.5} {{PersistenceRequired:1b}}")

    # `minecraft_observe` publishes no entity list (it carries player/screen state only), so the
    # summoned row comes from the entity tool, which is the same received census.
    summoned = steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:zombie", "radius": 8, "timeout_seconds": steps.remaining()})
    steps.check("frozen_witness_summoned", summoned.get("matched") is True)
    steps.fixture("tick step 3")
    steps.call("minecraft_wait_ticks", {"ticks": 5})
    _shot(steps, "frozen-witness-stepped")
    state = steps.observe()
    drawn = next((row for row in (state.get("gait_capture") or [])
                  if row.get("entity_uuid") == summoned["entity_uuid"]), None)
    received = steps.call("minecraft_list_entities", {
        "radius": 8, "limit": 128}).get("entities") or []
    received = next((row for row in received if row.get("entity_uuid") == summoned["entity_uuid"]), {})
    steps.report["frozen_witness"] = {
        "uuid": summoned["entity_uuid"],
        "drawn": (drawn or {}).get("position"),
        "received": {key: received.get(key) for key in ("x", "y", "z")},
        "server_frozen": state.get("minecraft", {}).get("server_frozen"),
    }
    steps.fixture("kill @e[type=minecraft:zombie]")
    shown = _shot(steps, "hud-shown")
    # TEST-NATIVE-F1: the automation seam must accept the supported physical key. Recorded as an
    # assertion because a refused key aborts the tool call before any HUD check can observe it.
    refused_f1 = "unsupported ordinary key key.keyboard.f1"
    steps.call_checked("minecraft_press_inputs", {"keys": ["key.keyboard.f1"], "ticks": 1},
                       "f1_automation_key_accepted", refusal_code=refused_f1)
    hidden = _shot(steps, "hud-hidden")
    steps.check("f1_hides_hud_setting", steps.observe()["client_settings"]["hide_hud"] is True)
    steps.call_checked("minecraft_press_inputs", {"keys": ["key.keyboard.f1"], "ticks": 1},
                       "f1_automation_key_accepted", refusal_code=refused_f1)
    restored = _shot(steps, "hud-restored")
    steps.check("f1_restores_hud_setting", steps.observe()["client_settings"]["hide_hud"] is False)
    with Image.open(shown["retained_path"]) as a, Image.open(hidden["retained_path"]) as b, Image.open(restored["retained_path"]) as d:
        box = (a.width // 2 - 180, a.height - 45, a.width // 2 + 180, a.height)
        a, b, d = [im.convert("RGB").crop(box) for im in (a, b, d)]
        steps.check("f1_hides_hotbar_pixels", sum(max(p) > 20 for p in ImageChops.difference(a, b).getdata()) > 200)
        steps.check("f1_restores_hotbar_pixels", sum(max(p) > 20 for p in ImageChops.difference(d, b).getdata()) > 200)
    steps.fixture("tick unfreeze")
    _echo(steps, "unfreeze_ordered")


def pick(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from .native_p1 import _aim
    from .native_v2 import _block
    x, y, z = origin
    steps.fixture(f"tp @s {x + .5} {y} {z + .5} 0 0")
    steps.wait(lambda s: abs(s["player"]["x"] - x - .5) < .05,
               "pick_player_position", wait_for_play=True)
    steps.fixture(f"setblock {x} {y + 1} {z + 3} minecraft:diamond_block")
    _block(steps, {"x": x, "y": y + 1, "z": z + 3}, "minecraft:diamond_block")
    for creative in (False, True):
        mode = "creative" if creative else "survival"
        steps.fixture(f"gamemode {mode}")
        steps.fixture("clear @s")
        if not creative:
            _seed_main(steps, "minecraft:diamond_block", 7, 12)
        steps.fixture("debug give minecraft:emerald 3 0")
        _echo(steps, mode + "_pick_fixture")
        steps.call("minecraft_set_hotbar_slot", {"slot": 0})
        steps.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 0})
        _input(steps, button=2)
        image = observe_menu(steps, mode + "_pick_block")
        diamonds = [(i, s) for i, s in enumerate(image["slots"]) if s and s.get("item") == "minecraft:diamond_block"]
        steps.check(mode + "_picked_block_hotbar", len(diamonds) == 1 and 36 <= diamonds[0][0] <= 44
                    and diamonds[0][1]["count"] == (1 if creative else 7))
        _input(steps, key=ord("f"))
        image = observe_menu(steps, mode + "_gameplay_offhand")
        steps.check(mode + "_gameplay_f_swaps", holds(image["slots"][45], "minecraft:diamond_block", 1 if creative else 7))
        _input(steps, key=ord("f"))
        steps.fixture("clear @s")
        _echo(steps, mode + "_empty_pick")
        _input(steps, button=2)
        image = observe_menu(steps, mode + "_empty_pick_result")
        steps.check(mode + "_no_free_survival_block",
                    sum(s["count"] for s in image["slots"] if s and s.get("item") == "minecraft:diamond_block") == int(creative))
    steps.fixture(f"summon minecraft:cow {x + 2.5} {y} {z + 2.5} {{NoAI:1b}}")
    cow = steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:cow", "radius": 8, "timeout_seconds": steps.remaining()})
    _aim(steps, cow)
    for creative in (False, True):
        mode = "creative" if creative else "survival"
        steps.fixture(f"gamemode {mode}")
        steps.fixture("clear @s")
        _echo(steps, mode + "_entity_fixture")
        _input(steps, button=2)
        image = observe_menu(steps, mode + "_pick_entity")
        steps.check(mode + "_entity_pick_custody",
                    sum(s["count"] for s in image["slots"] if s and s.get("item") == "minecraft:cow_spawn_egg") == int(creative))
    _shot(steps, "pick-block-and-entity")


# (double) 0.98f: 26.3 FallingBlockEntity.tick scales its motion by Entity.getAirDrag.
_FALL_DRAG = c.c_float(.98).value


def _vanilla_fall(row: dict, ticks: int) -> float:
    """Open-air 26.3 FallingBlockEntity.tick: 0.04 gravity, move, then air drag.

    The integrator starts from the client's own predicted velocity (`predicted_velocity`): between
    position packets the received `velocity` is the stale base, so consuming it would model a
    different tick sequence than the client actually ran. There is no fallback: a client without the
    field fails the `falling_block_predicted_velocity_field` contract check before the model runs."""
    y = row["predicted_position"][1]
    velocity = row["predicted_velocity"][1]
    for _ in range(ticks):
        velocity -= .04
        y += velocity
        velocity *= _FALL_DRAG
    return y


def sand(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    from PIL import Image, ImageChops
    from .native_p1 import _aim
    from .native_v2 import _block
    x, y, z = origin
    steps.fixture("gamemode creative")
    steps.fixture("kill @e[type=!minecraft:player]")
    steps.fixture(f"fill {x - 1} {y} {z + 2} {x + 1} {y + 32} {z + 4} minecraft:air")
    steps.fixture(f"tp @s {x + .5} {y} {z - 5.5} 0 -55")
    steps.call("minecraft_wait_for_play", {"timeout_seconds": steps.remaining()})
    steps.fixture("tick freeze")
    steps.fixture(f"setblock {x} {y + 30} {z + 3} minecraft:sand")
    _echo(steps, "sand_frozen_setup")
    _shot(steps, "sand-source")
    steps.fixture("tick step 3")
    falling = steps.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:falling_block", "radius": 64, "timeout_seconds": steps.remaining()})
    steps.report["falling_spawn"] = falling
    # A frozen world holds the block between steps (vanilla TickRateManager.isEntityFrozen).
    # Read the server's Pos until two successive reads agree. Each read is sent after its chat
    # marker came back and the previous reply arrived, so the one reply newer than the marker
    # (recent_chat lists newest first) is its own, answered by a later server tick. The spawn
    # may arrive before `tick step 3` is spent; a held block then stops changing, a dropping
    # one never does and soon lands ("No entity was found").
    data, missing, reads = "has the following entity data: ", "No entity was found", []
    def reply(state: dict, marker: str) -> str | None:
        chat = [line for line in state["recent_chat"] if isinstance(line, str)]
        newer = chat[:next((i for i, line in enumerate(chat) if marker in line), 0)]
        return next((line for line in reversed(newer) if data in line or missing in line), None)
    for index in range(8):
        marker = f"sand hold {index} {uuid.uuid4().hex}"
        steps.call("minecraft_send_chat", {"message": marker, "command": False})
        steps.wait(lambda s, marker=marker: any(isinstance(line, str) and marker in line
                                                for line in s["recent_chat"]),
                   f"sand_hold_marker_{index}")
        steps.fixture("data get entity @e[type=minecraft:falling_block,limit=1] Pos")
        line = reply(steps.wait(lambda s, marker=marker: reply(s, marker) is not None,
                                f"sand_hold_read_{index}"), marker)
        reads.append(line.split(data, 1)[1] if data in line else None)
        if reads[-1] is not None and reads[-2:] == [reads[-1]] * 2:
            break
    steps.report["falling_server_pos"] = reads
    steps.check("sand_server_holds_frozen_block",
                len(reads) > 1 and reads[-1] is not None and reads[-1] == reads[-2])
    _aim(steps, falling)
    def sample() -> dict:
        rows = steps.call("minecraft_list_entities", {
            "radius": 64, "limit": 16, "entity_type": "minecraft:falling_block"})["entities"]
        return next(r for r in rows if r["entity_uuid"] == falling["entity_uuid"])

    def step_two(row: dict, label: str) -> dict:
        # One command runs both stepped ticks on consecutive server ticks.
        steps.fixture("tick step 2")
        current = row

        def stepped(_: dict) -> bool:
            nonlocal current
            current = sample()
            return current["presentation_tick"] >= row["presentation_tick"] + 2

        steps.wait(stepped, label)
        return current

    first = _shot(steps, "sand-entity")
    # 26.3 ServerChunkCache.tick runs ChunkMap.tick -> ServerEntity.sendChanges on
    # every server tick, frozen or not, so a moved falling block is resent every 20
    # server ticks of wall clock, not every 20 stepped ticks. At one tick per second
    # a window that starts on a received update and steps twice in one command ends
    # long before the next update; one an update still interrupts restarts from it.
    steps.fixture("tick rate 1")
    start = sample()
    # The client's automation contract for a falling block: both poses and the presentation tick.
    # The oracle below reads them, so a client that stops exposing them must fail here with its
    # own assertion, not with a KeyError inside a wait predicate (client 54b79f73 dropped the
    # fields from minecraft_list_entities and this gate then failed as `'presentation_tick'`).
    steps.check("falling_block_presentation_fields",
                all(field in start for field in
                    ("presentation_tick", "predicted_position", "presented_position")))
    # The integrator state is its own field and its own assertion: `_vanilla_fall` has no fallback to
    # the stale received velocity, so a client without it must name the gap, not fail the model.
    steps.check("falling_block_predicted_velocity_field", "predicted_velocity" in start)
    received = step_two(start, "sand_client_step_prime")

    def updated(_: dict) -> bool:
        nonlocal received
        received = sample()
        return received["y"] != start["y"]

    steps.wait(updated, "sand_position_update_while_frozen", timeout_seconds=60)
    before, windows = received, []
    for index in range(4):
        after = step_two(before, f"sand_client_step_{index}")
        windows.append({"before": before, "after": after})
        if after["y"] == before["y"]:
            break
        before = after
    second = _shot(steps, "sand-descended")
    after = sample()
    steps.report.update(falling_windows=windows, falling_before_step=before,
                        falling_after_step=after)
    steps.check("sand_two_steps_without_position_packet",
                after["y"] == before["y"]
                and after["presentation_tick"] == before["presentation_tick"] + 2)
    steps.check("sand_predicts_between_received_updates",
                abs(after["predicted_position"][1] - _vanilla_fall(before, 2)) < 1e-9)
    # Vanilla draws a frozen entity at partial tick 1 (its predicted position); any
    # drawn pose must lie on the predicted path, below what any packet supplied.
    presented = after["presented_position"][1]
    steps.check("sand_presents_predicted_descent",
                after["predicted_position"][1] <= presented
                < min(before["presented_position"][1], after["y"]))
    steps.check("frozen_falling_presented_current_tick",
                abs(presented - after["predicted_position"][1]) < 1e-9)
    for frame in (first, second):
        steps.check("sand_entity_geometry_submitted",
                    frame["entity_extraction"]["entity_indices"] > 0
                    and frame["entity_geometry"]["gpu_completed_indices"] > 0)
    with Image.open(first["retained_path"]) as a, Image.open(second["retained_path"]) as b:
        steps.check("sand_fall_changes_pixels",
                    ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox() is not None)
    steps.fixture("tick rate 20")
    steps.fixture("tick unfreeze")
    _block(steps, {"x": x, "y": y, "z": z + 3}, "minecraft:sand")
    _block(steps, {"x": x, "y": y + 30, "z": z + 3}, "minecraft:air")
    steps.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 5})
    _shot(steps, "sand-landed")
    steps.check("setblock_sand_lands_and_source_clears", True)
