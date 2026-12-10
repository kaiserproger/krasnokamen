"""Real-client gate for Factorio-style settlement autocraft (issue #1, item 10).

Native client, isolated world, server from KRASNOKAMEN_SERVER_BINARY (release build).
The operator player levels a pad and certifies a storage hut (one chest) and a
cartographer workshop (cartography table + crafting table; a cartographer never
bakes or deposits). It binds a trained cartographer for production and an
unemployed villager the planner can borrow for street work, and puts 3 hay blocks into the
chest through the chest menu. Then, only through the server-driven
/settlement menus (Production orders menu -> New order -> recipe icon -> order
dialog, with the default craft count 8 and "Craft missing ingredients" set ON
explicitly: the box is unchecked by default, so the gate clicks it):

- saddle x8 is refused: missing 24 leather, a raw material. No job is created.
- hay_block x8 is refused: recipe cycle hay_block -> open_hay -> hay_block.
  No job is created.
- bread x8 is planned "open_hay x3 -> bread x8"; the bread step shows
  "waiting for ui-1-1".

The real villager then walks to storage and to the table. Owner readbacks
(`/settlement production autocraft job|carry`) prove ui-1-1 makes its 3 crafts
first. The server restarts between the steps, and the chain resumes without
duplicate receipts. Crafting counts before delivery, so the gate waits for the order's
output delivery: the carry holds only the 3 leftover wheat, and the certified
input chest plus the settlement's starter chest hold exactly 8 bread and no hay.
Re-ordering id ui-1 by command is refused.

Then, by owner command with one more stored hay block, order qa-cancel
(bread x4) plans "open_hay x1 -> bread x4". Once its dependency qa-cancel-1
is done, cancelling that finished step must cancel the unfinished bread step,
which then crafts nothing more while the finished step keeps its receipt.

Fixture commands (pad, blocks, /give, summon, bind) are recorded separately and
never count as behaviour evidence. The storage chest must be observed before
certification; sending its setblock command alone is not a completion fence.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
import time
import uuid
from contextlib import nullcontext
from dataclasses import replace
from pathlib import Path
from typing import Any

from .. import runtime
from ..profiles import ProfileContext
from . import autocraft_race, native_client
from .army_qa import (
    DIALOG,
    PAD_HALF,
    _body,
    _bwait,
    _chest_totals,
    _deposit_all,
    _do_restart,
    _expect,
    _labels,
    _open_at,
    _open_chest,
    _pad_commands,
    _press,
    _read,
    _screen_args,
    _villagers,
)
from .gameplay import peak_rss_kib, prepare_operator_fixture
from .probe_steps import ProbeSteps
from .village_autonomy_qa import _founding_storage

USERNAME = "AutoCraftQA"
SETTLEMENT = "autocraft"
TIMEOUT = 900.0
HAY = 3
COUNT = 8  # the order dialog's initial craft count
CONTAINER = "net.minecraft.client.gui.screens.inventory.ContainerScreen"
ACTION_SLOT, RECIPE_SLOTS = 52, 45  # server icon menu layout (ui_menus.rs): New order icon; recipe icons per page
AUTO_LABEL = "Craft missing ingredients"
RESIDENTS = 2
CANCEL = "qa-cancel"
CANCEL_COUNT = 4  # carry's 3 wheat + one opened hay block (9) = 12 wheat


def _flat(text: str) -> str:
    """Dialog body with wrapping undone: wrapped lines join at spaces."""
    return " ".join(text.split())


def answer_after_marker(lines: list[str], marker: str, needle: str, *also: str) -> str | None:
    """`recent_chat` is newest first; the answer is the oldest match newer than the marker."""
    start = next((i for i, line in enumerate(lines) if marker in line), None)
    if start is None:
        return None
    needles = (needle, *also)
    return next((lines[i] for i in range(start - 1, -1, -1)
                 if any(candidate in lines[i] for candidate in needles)), None)


def _readback(probe: ProbeSteps, command: str, needle: str, *also: str) -> str:
    """Echo a chat marker, then send the owner command and wait for its answer.

    Command answers may arrive after a later chat echo (seen live on the first
    command after a reconnect), so the marker goes first and fences off every
    older line instead of the answer being expected before it.
    """
    marker = f"autocraft-qa {uuid.uuid4().hex[:8]}"
    probe.call("minecraft_send_chat", {"message": marker, "command": False})
    _bwait(probe, lambda s: any(marker in line for line in s.get("recent_chat", [])),
           f"marker_{needle[:24]}")
    probe.call("minecraft_send_chat", {"message": command, "command": True})
    state = _bwait(probe, lambda s: answer_after_marker(s.get("recent_chat", []), marker, needle, *also)
                   is not None, f"readback_{needle[:24]}")
    return answer_after_marker(state.get("recent_chat", []), marker, needle, *also)


def _prepare_pad(probe: ProbeSteps, ox: int, y0: int, oz: int) -> None:
    # One read per intersecting chunk; a loaded centre or four corners do not
    # establish the interior, and /fill rejects the whole box if any cell is missing.
    x0, z0 = ox - PAD_HALF, oz - PAD_HALF
    cells = ((max(x0, cx * 16), y0 - 1, max(z0, cz * 16))
             for cx in range(x0 // 16, (ox + PAD_HALF) // 16 + 1)
             for cz in range(z0 // 16, (oz + PAD_HALF) // 16 + 1))
    pending = next(cells, None)

    def loaded(_state: dict[str, Any]) -> bool:
        nonlocal pending
        while pending is not None:
            try:
                _read(probe, pending)
            except RuntimeError as error:
                if "client chunk is not loaded" not in str(error) and "client block is not loaded" not in str(error):
                    raise
                return False
            pending = next(cells, None)
        return True

    probe.wait(loaded, "pad_chunks_loaded", timeout_seconds=30)
    for command in _pad_commands(ox, y0, oz):
        probe.report["fixture_commands"].append(command)
        answer = _readback(probe, command, "Successfully filled", "No blocks were changed", "Position is not loaded")
        if "Position is not loaded" in answer:
            raise RuntimeError(f"autocraft-qa pad fill refused {command!r}: {answer}")
    _expect(probe, (ox, y0 - 1, oz), "minecraft:grass_block", "pad_floor_present", timeout=30.0)


def parse_json_line(line: str) -> dict[str, Any]:
    return json.loads(line[line.index("{"):])


def job_state(line: str) -> dict[str, Any]:
    """`job` readback -> the fields this gate asserts."""
    job = parse_json_line(line)
    return {"id": job["id"], "worker": job["worker"],
            "recipe": job["recipe"], "count": job["count"], "done": job["done"],
            "order": job.get("order"), "after": job.get("after"),
            "cancelled": job["cancelled"], "paused": job.get("paused"),
            "delivery_complete": job.get("delivery_complete"),
            "receipts": len(job.get("receipts", []))}


def carry_counts(line: str) -> dict[str, int]:
    """`carry` readback -> item id -> count over the eight carry slots."""
    totals: dict[str, int] = {}
    for slot in parse_json_line(line)["slots"]:
        if slot:
            totals[slot["item"]] = totals.get(slot["item"], 0) + int(slot["stack"]["count"])
    return totals


def _protected_cartographer(rows: list[dict[str, Any]]) -> dict[str, Any] | None:
    for row in rows:
        if row.get("entity_uuid") != autocraft_race.PROTECTED:
            continue
        metadata = row.get("received_metadata") or {}
        tag = metadata.get("2", {}).get("value") or ""
        name, _, rest = tag.partition(" · ")
        profession = rest.partition(" · ")[0]
        # Villager data is [type, profession, level]; level > 1 locks the
        # profession against planner retraining. The activity may still change.
        data = metadata.get("19", {}).get("value")
        if name and profession == "картограф" and data and data[2] > 1:
            return {"uuid": row["entity_uuid"], "name": name, "profession": profession,
                    "villager_data": data}
    return None


def _select_order_worker(probe: ProbeSteps, form: dict[str, Any], name: str,
                         recipe: str) -> dict[str, Any]:
    target = f"Resident: {name}"
    current = next((label for label in _labels(form) if label.startswith("Resident: ")), None)
    probe.check(f"worker_control_present_{recipe}", current is not None)
    if current == target:
        return form
    # At most two authored residents are offered, so one cycle must find the target.
    probe.call("minecraft_click_screen_button", {**_screen_args(form), "button_label": current})
    return probe.wait(lambda state: target in _labels(state), f"protected_worker_selected_{recipe}",
                      timeout_seconds=12)


def worker_matches_form(form: dict[str, Any], worker: str, tags: dict[str, str]) -> bool:
    """Check the admitted UUID against the selected name, without treating names as unique IDs."""
    tag = tags.get(worker)
    return tag is not None and f"Resident: {tag.split(' · ')[0]}" in _labels(form)


def building_id(lines: list[str], kind: str) -> int | None:
    for line in lines:
        match = re.search(rf"#(\d+) {kind} level", line)
        if match:
            return int(match.group(1))
    return None


def validate_args(ctx: ProfileContext) -> float:
    if ctx.client != "native":
        raise ValueError("autocraft-qa requires --client native")
    if ctx.extra_args or ctx.platform is not None:
        raise ValueError("autocraft-qa accepts only --client, --windowed and --timeout-seconds")
    timeout = ctx.timeout_seconds if ctx.timeout_seconds is not None else TIMEOUT
    if not 0 < timeout <= 3600:
        raise ValueError("autocraft-qa --timeout-seconds must be in (0, 3600]")
    return timeout


def run(ctx: ProfileContext) -> dict[str, Any]:
    timeout = validate_args(ctx)
    diagnose = os.environ.get("KRASNOKAMEN_AUTOCRAFT_RACE_DIAGNOSTIC") == "1"
    reversal = os.environ.get("KRASNOKAMEN_AUTOCRAFT_FIXTURE_REVERSAL") == "1"
    if reversal and not diagnose:
        raise ValueError("autocraft fixture reversal requires the ordering diagnostic")
    if diagnose and not ctx.windowed:
        raise ValueError("autocraft race diagnosis requires --windowed for native dialog buttons")
    artifact = ctx.artifact_dir
    override = os.environ.get("KRASNOKAMEN_SERVER_BINARY")
    if not override:
        raise RuntimeError("autocraft-qa requires KRASNOKAMEN_SERVER_BINARY (a krasnokamen built from this tree)")
    binary = Path(override).expanduser().resolve()
    if not binary.is_file():
        raise RuntimeError(f"missing executable server binary: {binary}")
    server_port = runtime.reserve_port()
    address = f"127.0.0.1:{server_port}"
    config = artifact / "autocraft-qa.toml"
    source = (runtime.REPO_ROOT / "playable.toml").read_text()
    replacements = (
        ("port = 25565", f"port = {server_port}"),
        ('world_dir = ".analysis/test-world-v12"', f'world_dir = {json.dumps(str(artifact / "world"))}'),
        ('directory = "plugins"', f"directory = {json.dumps(str(artifact / 'plugins'))}"),
        ("seed = 0", "seed = 81"),
    )
    for old_tok, new_tok in replacements:
        if source.count(old_tok) != 1:
            raise RuntimeError(f"expected one autocraft-qa config token: {old_tok}")
        source = source.replace(old_tok, new_tok, 1)
    config.write_text(source)
    # Empty plugin directory: no auth gate can time the client out mid-scenario.
    (artifact / "plugins").mkdir(parents=True, exist_ok=True)
    prepare_operator_fixture(ctx, [USERNAME, autocraft_race.CONTROL_NAME] if diagnose else [USERNAME])
    evidence = ctx.client_evidence
    with binary.open("rb") as server_executable:
        server_hash = hashlib.file_digest(server_executable, "sha256").hexdigest()
    evidence.update(server_address=address, server_binary_path=str(binary),
                    server_binary_sha256=server_hash, world_dir=str(artifact / "world"), seed=81)
    servers: list[Any] = []
    client_process = xvfb = mcp = None
    control_process = control_mcp = control_log = race = None
    control_xvfb = xvfb_log = control_xvfb_log = None
    server_log = None
    server_log_path = artifact / "server.log"
    try:
        server_log = server_log_path.open("wb")
        env = os.environ.copy()
        env["KRASNOKAMEN_HARNESS_LOG_STDOUT"] = "1"
        argv = [str(binary), "--config", str(config)]
        if diagnose:
            os.mkfifo(artifact / "autocraft-ordering-arm", 0o600)
            env["KRASNOKAMEN_AUTOCRAFT_ORDERING_ARM"] = str(artifact / "autocraft-ordering-arm")
        else:
            argv.append("--no-console")
        servers.append(runtime.start_server(
            argv, cwd=runtime.REPO_ROOT, stdout=server_log, stderr=subprocess.STDOUT,
            stdin=subprocess.PIPE if diagnose else None, start_new_session=True, env=env))
        ctx.logs.append(str(server_log_path))
        runtime.wait_port(server_port, timeout, servers[0], log_path=server_log_path)
        if diagnose:
            race = autocraft_race.RaceWitness(server_port, artifact, servers[0], server_log_path)
            evidence.update(validation_scope="controlled_autocraft_resident_race", proxy_address=race.address)
        display = None
        if ctx.windowed:
            xvfb, display, xvfb_log = runtime.start_xvfb(artifact)
            ctx.logs.append(str(artifact / "xvfb.log"))
        client_process, _client_log, mcp = native_client.start(
            ctx, native_client.resolve_binary(ctx), race.address if race else address,
            USERNAME, timeout, display=display)
        if ctx.windowed:
            mcp.p4_window = evidence.get("window_focus")
        mcp.request_timeout_seconds = min(timeout + 10, 130.0)
        control = nullcontext()
        if race:
            evidence["startup_client_environment"] = {
                USERNAME: autocraft_race.client_launch_environment(Path(f"/proc/{client_process.pid}")),
            }
            control_ctx = replace(ctx, artifact_dir=artifact / "control", client_evidence={})
            # Both native clients map a screen-sized window at (0, 0). On one
            # Xvfb, raising the control window stops the experiment client's
            # redraws and prevents it from presenting its spawn meshes.
            control_xvfb, control_display, control_xvfb_log = runtime.start_xvfb(control_ctx.artifact_dir)
            ctx.logs.append(str(control_ctx.artifact_dir / "xvfb.log"))
            control_process, control_log, control_mcp = native_client.start(
                control_ctx, native_client.resolve_binary(control_ctx), race.address,
                autocraft_race.CONTROL_NAME, timeout, display=control_display)
            evidence["startup_client_environment"][autocraft_race.CONTROL_NAME] = (
                autocraft_race.client_launch_environment(Path(f"/proc/{control_process.pid}"))
            )
            evidence["startup_window_focus"] = {
                USERNAME: evidence["window_focus"],
                autocraft_race.CONTROL_NAME: control_ctx.client_evidence["window_focus"],
            }
            control = ProbeSteps(control_mcp, artifact / "control", timeout, "autocraft-race-control")
        scenario = "autocraft-resident-race-diagnostic" if race else "autocraft-qa-settlements"
        with ProbeSteps(mcp, artifact / "autocraft-qa", timeout, scenario) as probe, control as red:
            if race:
                race.wait_for_play(probe, USERNAME, client_process.pid)
                race.wait_for_play(red, autocraft_race.CONTROL_NAME, control_process.pid)
            else:
                probe.call("minecraft_wait_for_play", {"timeout_seconds": probe.remaining()})
            detail: dict[str, Any] = {}
            probe.report["autocraft"] = detail
            if race:
                detail["wire_events"] = race.events
            _scenario(probe, detail, ctx, artifact, address, config, server_log_path, servers, race, red)
        if ctx.windowed:
            evidence["capture"] = native_client.capture(mcp, artifact)
        if client_process is not None:
            rss = peak_rss_kib(client_process.pid)
            if rss is not None:
                evidence["peak_client_rss_kib"] = rss
        return {"scenario": probe.report}
    finally:
        if mcp is not None:
            try:
                mcp.close()
            except Exception:
                pass
        try:
            if control_mcp is not None:
                try:
                    control_mcp.close()
                finally:
                    runtime.stop_process(control_process)
                    control_log.close()
        finally:
            runtime.stop_process(client_process)
            for server in servers:
                runtime.stop_process(server, interrupt=True)
            for display_process, log in ((control_xvfb, control_xvfb_log), (xvfb, xvfb_log)):
                runtime.stop_process(display_process)
                if log is not None:
                    log.close()
            if race:
                race.proxy.close()
                evidence["race_teardown"] = {
                    "server": [server.returncode for server in servers],
                    "native": client_process.returncode if client_process else None,
                    "control_native": control_process.returncode if control_process else None,
                    "xvfb": xvfb.returncode if xvfb else None,
                    "control_xvfb": control_xvfb.returncode if control_xvfb else None,
                    "wire_errors": race.proxy.errors,
                }
            if server_log is not None:
                server_log.close()


def _assert_output_storage(probe: ProbeSteps, detail: dict[str, Any],
                           chest: tuple[int, int, int]) -> None:
    # Both physical containers are delivery targets (settlements/buildings.rs storage_points).
    ox, y0, oz = detail["origin"]
    founding = _founding_storage(probe, (ox, y0, oz))
    detail["founding_chest"] = founding
    # storage_points dedups identical points: when the founding scan resolves
    # to the same physical chest, count that one chest once, never twice.
    aliases_input = founding == chest
    detail["founding_chest_aliases_input"] = aliases_input
    after = _chest_totals(_open_chest(probe, chest))
    founding_after = {} if aliases_input else _chest_totals(_open_chest(probe, founding))
    detail["chest_after"] = after
    detail["founding_chest_after"] = founding_after
    probe.check("storage_holds_exact_output",
                after.get("minecraft:bread", 0) + founding_after.get("minecraft:bread", 0) == COUNT)
    probe.check("storage_hay_consumed_once",
                "minecraft:hay_block" not in after and "minecraft:hay_block" not in founding_after)


def _scenario(probe: ProbeSteps, detail: dict[str, Any], ctx: ProfileContext, artifact: Path,
              address: str, config: Path, server_log_path: Path, servers: list[Any],
              race: autocraft_race.RaceWitness | None = None,
              red: ProbeSteps | None = None) -> None:
    def shot(name: str) -> None:
        if ctx.windowed:
            native_client.capture(probe.client, artifact, f"autocraft-qa-{name}")

    def fenced_fixture(command: str, response: str) -> str:
        probe.report["fixture_commands"].append(command)
        return _readback(probe, command, response)

    def job(name: str) -> dict[str, Any]:
        return job_state(_readback(probe, f"settlement production {SETTLEMENT} job {name}",
                                   f'"id":"{name}"'))

    def wait_done(name: str, count: int, limit: float) -> dict[str, Any]:
        deadline = time.monotonic() + limit
        while True:
            state = job(name)
            if state["done"] >= count or state["cancelled"]:
                return state
            if time.monotonic() >= deadline:
                raise RuntimeError(f"autocraft-qa WEDGED: {name} stuck at {state}")
            # Dialogs are closed here, so the client clock runs: wait on game
            # ticks, not wall-clock sleeps.
            probe.call("minecraft_wait_ticks", {"ticks": 40})

    def wait_delivered(name: str, limit: float) -> dict[str, Any]:
        """Crafting is counted before delivery (production.md): the last portion's output is still owed
        until the worker walks to storage and the transfer commits."""
        deadline = time.monotonic() + limit
        while True:
            state = job(name)
            if state["delivery_complete"] or state["cancelled"]:
                return state
            if time.monotonic() >= deadline:
                raise RuntimeError(f"autocraft-qa WEDGED: {name} output not delivered, {state}")
            probe.call("minecraft_wait_ticks", {"ticks": 40})

    rooted = _bwait(probe, lambda s: isinstance((s.get("player") or {}).get("x"), float),
                    "player_present")
    ox, y0, oz = (int(rooted["player"][axis] // 1) for axis in ("x", "y", "z"))
    detail["origin"] = [ox, y0, oz]
    _prepare_pad(probe, ox, y0, oz)
    for command in ("gamemode creative @s", "gamerule advance_time false",
                    "gamerule spawn_mobs false", "gamerule random_tick_speed 0", "time set 3000"):
        probe.fixture(command)
    _expect(probe, (ox + 6, y0, oz + 6), "minecraft:air", "pad_cleared", timeout=30.0)
    # Clearing the pad removes the player's floor. Restore the founder above
    # the completed surface before /settlement create chooses its anchor.
    probe.fixture(f"tp @s {ox + 0.5} {y0} {oz + 0.5}")
    probe.wait(lambda s: bool(s.get("player")) and
               abs(s["player"]["x"] - (ox + 0.5)) < 0.5 and
               abs(s["player"]["y"] - y0) < 0.1 and
               abs(s["player"]["z"] - (oz + 0.5)) < 0.5,
               "founder_on_finished_pad", timeout_seconds=20)

    # Storage hut bounds hold one chest; the workshop holds its profession
    # station and the crafting table. Everything stands on the pad's grass.
    sx, sz = ox + 4, oz + 4
    chest = (sx + 2, y0, sz + 2)
    probe.fixture(f"setblock {chest[0]} {chest[1]} {chest[2]} "
                  "minecraft:chest[facing=north,type=single,waterlogged=false]")
    _expect(probe, chest, "minecraft:chest", "storage_chest_placed")
    wx, wz = ox - 8, oz + 4
    table = (wx + 3, y0, wz + 3)
    probe.fixture(f"setblock {wx + 1} {y0} {wz + 1} minecraft:cartography_table")
    probe.fixture(f"setblock {table[0]} {table[1]} {table[2]} minecraft:crafting_table")
    _expect(probe, table, "minecraft:crafting_table", "table_placed")
    detail["settlement_created"] = fenced_fixture(f"settlement create {SETTLEMENT} 32",
                                                   f"Founded {SETTLEMENT}")
    detail["storage_certified"] = fenced_fixture(
        f"settlement building certify storage {sx} {y0 - 1} {sz} {sx + 4} {y0 + 3} {sz + 4}",
        "Certified storage")
    detail["workshop_certified"] = fenced_fixture(
        f"settlement building certify cartographer {wx} {y0 - 1} {wz} {wx + 4} {y0 + 3} {wz + 4}",
        "Certified cartographer")
    listing = _readback(probe, "settlement building list", "Buildings:")
    workshop = building_id([listing], "cartographer")
    detail["building_list"] = listing
    probe.check("storage_and_workshop_certified",
                workshop is not None and building_id([listing], "storage") is not None)

    # Real player stock path: /give, then shift-click into the chest menu.
    probe.fixture(f"give @s minecraft:hay_block {HAY}")
    _open_at(probe, chest)
    detail["deposit"] = _deposit_all(probe, chest, ["minecraft:hay_block"])
    stocked = _chest_totals(_open_chest(probe, chest))
    detail["chest_before"] = stocked
    probe.check("chest_holds_hay", stocked.get("minecraft:hay_block") == HAY)

    # Only the unemployed resident can be retrained for street work.
    before = {str(row.get("entity_uuid")) for row in _villagers(probe)}
    player = probe.observe()["player"]
    if race:
        detail["freeze"] = race.command("tick freeze", "The game is frozen")
    reversal = race is not None and os.environ.get("KRASNOKAMEN_AUTOCRAFT_FIXTURE_REVERSAL") == "1"
    if reversal:
        # Exact pre-305e standard fixture: neither villager data nor UUID is authored.
        for _ in range(RESIDENTS):
            probe.fixture(f"summon minecraft:villager {player['x']:.1f} {player['y']:.1f} {player['z']:.1f}")
    else:
        autocraft_race.summon_residents(probe, player)
    _bwait(probe, lambda s: sum(str(row.get("entity_uuid")) not in before
                                for row in _villagers(probe)) >= RESIDENTS, "villagers_summoned")
    residents = [str(row["entity_uuid"]) for row in _villagers(probe)
                 if str(row.get("entity_uuid")) not in before]
    if not reversal:
        probe.check("authored_resident_uuids_observed",
                    set(residents) == {autocraft_race.RECRUIT, autocraft_race.PROTECTED})
    for resident in residents:
        probe.fixture(f"settlement bind {SETTLEMENT} {resident}")
    detail["residents"] = residents

    def nametags() -> dict[str, str]:
        """uuid -> `<name> · <profession> · <activity>` of each summoned villager."""
        return {str(row["entity_uuid"]): str((row.get("received_metadata") or {}).get("2", {}).get("value"))
                for row in _villagers(probe) if str(row.get("entity_uuid")) in residents}


    # --- settlement menus and the order dialog only from here on ---
    def menu(title: str, label: str, probe: ProbeSteps, icon: str) -> dict[str, Any]:
        return _bwait(probe, lambda s: (s.get("screen") or {}).get("class") == CONTAINER
                      and str((s["screen"]).get("title") or "").startswith(title)
                      and (not race or any(row.get("name") == icon
                                           for row in s["container"]["slots"])), label)

    def order_form(recipe: str, worker: str) -> dict[str, Any]:
        form = _order_form_once(recipe)
        probe.check(f"protected_order_form_opened_{recipe}", form is not None)
        return _select_order_worker(probe, form, worker, recipe)

    def _order_form_once(recipe: str, probe: ProbeSteps = probe) -> dict[str, Any] | None:
        probe.call("minecraft_send_chat", {"message": "settlement menu production", "command": True})
        orders = menu("Production orders", f"orders_open_{recipe}", probe, "New order")
        action = next((row for row in orders["container"]["slots"] if row.get("slot") == ACTION_SLOT), {})
        probe.check(f"new_order_icon_{recipe}", action.get("name") == "New order")
        probe.call("minecraft_click_container_slot",
                   {"slot": ACTION_SLOT, "button": "primary", "timeout_seconds": probe.remaining()})
        recipes = menu("New production order", f"recipes_open_{recipe}", probe, recipe)
        icon = next((row["slot"] for row in recipes["container"]["slots"]
                     if row.get("slot", RECIPE_SLOTS) < RECIPE_SLOTS and row.get("name") == recipe), None)
        probe.check(f"recipe_icon_{recipe}", icon is not None)
        probe.call("minecraft_click_container_slot",
                   {"slot": icon, "button": "primary", "timeout_seconds": probe.remaining()})
        # Either the form opens or the settlement refuses it for want of a free
        # resident; the refusal text sits in the dialog body (not the action
        # labels), so poll the observation briefly for either instead of waiting
        # out the 90 s wedge.
        form: dict[str, Any] | None = None
        for _ in range(60):
            state = probe.observe()
            screen = state.get("screen") or {}
            if screen.get("class") == DIALOG and (screen.get("title") or "") == "New production order":
                form = state
                break
            body = _body(state)
            if "No free resident" in body:
                detail.setdefault("form_refusals", []).append(body[:200])
                return None
            probe.call("minecraft_wait_ticks", {"ticks": 2})
        if form is None:
            raise RuntimeError(f"the {recipe} order dialog neither opened nor refused within 120 ticks")
        if race:
            form = probe.wait(lambda s: (s.get("screen") or {}).get("title") == "New production order"
                              and any(label.startswith("Craft count: ") for label in _labels(s)),
                              f"rendered_order_controls_{recipe}", timeout_seconds=12)
        detail.setdefault("resident_options", {})[recipe] = [
            label for label in _labels(form) if label.startswith("Resident: ")]
        auto = next((label for label in _labels(form) if label.startswith(AUTO_LABEL)), None)
        probe.check(f"autocraft_checkbox_present_{recipe}", auto is not None)
        detail.setdefault("form_labels", _labels(form))
        detail.setdefault("checkbox_initial", auto)
        if auto.endswith(": OFF"):
            probe.call("minecraft_click_screen_button", {**_screen_args(form), "button_label": auto})
        return _bwait(probe, lambda s: f"{AUTO_LABEL}: ON" in _labels(s), f"autocraft_checkbox_on_{recipe}")

    def submit(_form: dict[str, Any]) -> str:
        return _flat(_body(_press(probe, "New order")))

    def admitted() -> str:
        return _readback(probe, f"settlement production {SETTLEMENT} status", "Production: jobs=")

    # Fence settlement membership before opening the order form.
    info: list[str] = []
    for _ in range(8):
        info = _readback(probe, f"settlement info {SETTLEMENT}", "«").splitlines()
        if any(f"members={RESIDENTS}" in line for line in info):
            break
        probe.call("minecraft_wait_ticks", {"ticks": 20})
    detail["residents_before_order"] = info
    probe.check("settlers_visible_to_server",
                any(f"members={RESIDENTS}" in line for line in info))
    anchor = re.search(r"anchor=\[(-?\d+), (-?\d+), (-?\d+)\]", " ".join(info))
    probe.check("settlement_anchor_on_pad", anchor is not None and
                int(anchor.group(1)) == ox and abs(int(anchor.group(2)) - y0) <= 1 and
                int(anchor.group(3)) == oz)

    if race:
        detail["production_before_forms"] = admitted()
        probe.check("no_production_jobs_before_forms", "jobs=0" in detail["production_before_forms"])
        red.fixture(f"tp @s {player['x']} {player['y']} {player['z']}")
        red.wait(lambda s: bool(s.get("player")) and
                 all(abs(s["player"][axis] - player[axis]) < 1 for axis in ("x", "y", "z")),
                 "control_in_same_settlement", timeout_seconds=20)
        old_form = _order_form_once("saddle", red)
        protected_form = _order_form_once("saddle", probe)
        probe.check("both_clients_opened_saddle_form", old_form is not None and protected_form is not None)
        reply = race.compare(probe, red, protected_form, old_form, detail,
                             artifact / "autocraft-ordering-arm", reversal)
        _press(red if reversal else probe, "Close")
        if reversal:
            probe.call("minecraft_close_screen", {})
        detail["production_after_forms"] = admitted()
        race.resume(probe, detail)
        detail["production_after_resume"] = admitted()
        probe.check("no_production_job_after_resume", "jobs=0" in detail["production_after_resume"])
        probe.check("saddle_raw_refusal_without_job",
                    autocraft_race.MISSING_LEATHER in reply and
                    "jobs=0" in detail["production_after_forms"])
        return

    protected = _protected_cartographer(_villagers(probe))
    detail["protected_resident"] = protected
    probe.check("trained_cartographer_available", protected is not None)
    detail["production_before_saddle"] = admitted()
    probe.check("no_production_jobs_before_saddle", "jobs=0" in detail["production_before_saddle"])
    form = order_form("saddle", protected["name"])
    labels = _labels(form)
    probe.check("autocraft_checkbox_on", f"{AUTO_LABEL}: ON" in labels)
    probe.check(f"quantity_defaults_to_{COUNT}", f"Craft count: {COUNT}" in labels)
    shot("form")
    detail["saddle_worker_before_submit"] = _protected_cartographer(_villagers(probe))
    probe.check("saddle_worker_protected_before_submit",
                detail["saddle_worker_before_submit"] == protected)

    raw = submit(form)
    detail["refused_raw"] = raw
    detail["saddle_worker_after_submit"] = _protected_cartographer(_villagers(probe))
    probe.check("saddle_worker_protected_after_submit",
                detail["saddle_worker_after_submit"] == protected)
    probe.check("raw_material_refused", autocraft_race.MISSING_LEATHER in raw)
    _press(probe, "Close")
    probe.check("raw_refusal_admits_nothing", "jobs=0" in admitted())

    cycle = submit(order_form("hay_block", protected["name"]))
    detail["refused_cycle"] = cycle
    probe.check("cycle_refused",
                "missing 5 minecraft:hay_block: its recipes form a cycle "
                "(hay_block -> open_hay -> hay_block)" in cycle)
    shot("refused")
    _press(probe, "Close")
    probe.check("cycle_refusal_admits_nothing", "jobs=0" in admitted())

    form = order_form("bread", protected["name"])
    planned = submit(form)
    detail["planned"] = planned
    probe.check("chain_planned", "Order ui-1 planned: open_hay x3 -> bread x8." in planned)
    shot("planned")
    _press(probe, "Close")

    # --- the real villager runs the chain ---
    first = job("ui-1")
    detail["product_admitted"] = first
    worker = first["worker"]
    detail["worker"] = worker
    tags = nametags()
    detail["resident_nametags"] = tags
    probe.check("admitted_worker_matches_bread_dialog",
                worker == protected["uuid"] and worker_matches_form(form, worker, tags))
    probe.check("product_gated_on_dependency",
                first["after"] == "ui-1-1" and first["order"] == "ui-1" and first["done"] == 0)
    dependency = wait_done("ui-1-1", 3, 300.0)
    detail["dependency_done"] = dependency
    probe.check("dependency_uses_selected_worker", dependency["worker"] == worker)
    probe.check("dependency_crafted_three_times",
                dependency["done"] == 3 and dependency["receipts"] == 3 and not dependency["cancelled"])
    released = job("ui-1")
    detail["product_released"] = released
    probe.check("product_released_after_dependency", released["after"] is None)

    servers.append(_do_restart(ctx, artifact, address, config, probe, server_log_path, servers[-1]))
    resumed = job("ui-1")
    detail["product_after_restart"] = resumed
    probe.check("restart_keeps_order_and_progress",
                resumed["order"] == "ui-1" and resumed["after"] is None
                and resumed["receipts"] == resumed["done"] >= released["done"])
    probe.check("restart_keeps_selected_worker", resumed["worker"] == worker)
    probe.check("restart_keeps_dependency_receipts", job("ui-1-1")["receipts"] == 3)

    product = wait_done("ui-1", COUNT, 600.0)
    detail["product_done"] = product
    probe.check("product_crafted_exactly", product["done"] == COUNT and product["receipts"] == COUNT)
    delivered = wait_delivered("ui-1", 300.0)
    detail["product_delivered"] = delivered
    probe.check("product_output_delivered", delivered["delivery_complete"] is True)
    carried = carry_counts(_readback(probe, f"settlement production {SETTLEMENT} carry {worker}",
                                     '"worker"'))
    detail["carry_after"] = carried
    # Each portion's bread went to storage; the carry keeps only the unconsumed wheat.
    probe.check("carry_holds_leftover_wheat_only",
                carried.get("minecraft:wheat") == HAY * 9 - COUNT * 3
                and "minecraft:bread" not in carried
                and "minecraft:hay_block" not in carried)
    _assert_output_storage(probe, detail, chest)

    again = _readback(probe, f"settlement production {SETTLEMENT} order ui-1 {worker} "
                             f"krasnokamen-settlements:bread {COUNT} {workshop} "
                             f"{table[0]},{table[1]},{table[2]} {table[0] - 1},{table[1]},{table[2]}",
                      "Autocraft")
    detail["reorder"] = again
    probe.check("reorder_refused", "Autocraft refused: order ui-1 already exists" in again)
    probe.check("reorder_admits_nothing", job("ui-1")["receipts"] == COUNT)

    # --- cancelling a finished dependency stops the rest of its order ---
    probe.fixture("give @s minecraft:hay_block 1")
    _open_at(probe, chest)
    detail["cancel_deposit"] = _deposit_all(probe, chest, ["minecraft:hay_block"])
    planned_cancel = _readback(
        probe, f"settlement production {SETTLEMENT} order {CANCEL} {worker} "
               f"krasnokamen-settlements:bread {CANCEL_COUNT} {workshop} "
               f"{table[0]},{table[1]},{table[2]} {table[0] - 1},{table[1]},{table[2]}",
        "Autocraft")
    detail["cancel_planned"] = planned_cancel
    probe.check("cancel_chain_planned",
                f"Autocraft order {CANCEL} planned: open_hay x1 -> bread x{CANCEL_COUNT}"
                in planned_cancel)
    detail["cancel_dependency_done"] = wait_done(f"{CANCEL}-1", 1, 300.0)
    detail["cancel_answer"] = _readback(
        probe, f"settlement production {SETTLEMENT} cancel {CANCEL}-1", "operation processed")
    stopped = job(CANCEL)
    detail["cancel_product"] = stopped
    probe.check("finished_dependency_cancel_stops_product",
                stopped["cancelled"] and stopped["done"] < CANCEL_COUNT)
    # Two bread portions (120 ticks each); the native tool caps one wait at 255.
    probe.call("minecraft_wait_ticks", {"ticks": 240})
    later = job(CANCEL)
    detail["cancel_product_later"] = later
    probe.check("cancelled_product_crafts_nothing_more",
                later["done"] == stopped["done"] and later["receipts"] == stopped["receipts"])
    probe.check("finished_dependency_keeps_receipt", job(f"{CANCEL}-1")["receipts"] == 1)
    shot("final")
    (artifact / "autocraft-qa").mkdir(parents=True, exist_ok=True)
    (artifact / "autocraft-qa" / "result.json").write_text(json.dumps(detail, indent=2) + "\n")
