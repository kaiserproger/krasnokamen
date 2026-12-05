"""One live Nether exit in the same publication as source-world TNT knockback."""
from __future__ import annotations

import json
from pathlib import Path

from . import scene_shot
from .battle_recovery import FifoConsole
from .native_corrupt_block_entities import _gametime
from .native_v2 import _echo
from .probe_steps import ProbeSteps

NETHER = "minecraft:the_nether"
OVERWORLD = "minecraft:overworld"
FUNCTION = "portal_witness:open_return"
RETURN_CHECK = "nether_exit_explosion_keeps_connection"
# First contact starts at zero; the default Survival delay is 80 contacts.
RETURN_TICKS = 81


def world_fixture(artifact: Path) -> Path:
    world = artifact / "portal-fixture"
    pack = world / "datapacks" / "portal-witness"
    functions = pack / "data" / "portal_witness" / "function"
    functions.mkdir(parents=True)
    (pack / "pack.mcmeta").write_text(json.dumps({
        "pack": {"description": "Frozen portal return witness", "min_format": 121, "max_format": 121},
    }) + "\n")
    (functions / "open_return.mcfunction").write_text(
        "execute in minecraft:the_nether run fill 11 151 3 12 153 3 minecraft:nether_portal[axis=x]\n"
    )
    return world


def _play_in(state: dict, dimension: str) -> bool:
    return state.get("in_play") is True and state.get("dimension") == dimension


def _arrive(probe: ProbeSteps, dimension: str, x: float, z: float, label: str) -> dict:
    return probe.wait(lambda state: _play_in(state, dimension)
                      and abs(state["player"]["x"] - x) < 0.25
                      and abs(state["player"]["z"] - z) < 0.25,
                      label, outside_play=True)


def execute(probe: ProbeSteps, artifact: Path, _steps: list, _client: str) -> list[str]:
    probe.fixture("gamerule spawn_mobs false")
    probe.fixture("gamerule natural_health_regeneration false")
    probe.fixture("difficulty normal")
    probe.fixture("gamemode creative")
    probe.fixture("tp @s 91.5 151 29.5")
    _arrive(probe, OVERWORLD, 91.5, 29.5, "overworld_destination_setup")
    for command in (
        # Forced columns retain a two-chunk loading margin: covers the 19x19
        # return search around Overworld chunk (5,1) after prewarm and re-entry.
        "forceload add -32 -96 207 143",
        "fill 89 151 26 94 155 31 minecraft:air",
        "fill 89 150 26 94 150 31 minecraft:obsidian",
        "fill 90 150 27 93 154 27 minecraft:obsidian",
        "fill 91 151 27 92 153 27 minecraft:nether_portal[axis=x]",
        "execute in minecraft:the_nether run tp @s 11.5 151 5.5",
    ):
        probe.fixture(command)
    _arrive(probe, NETHER, 11.5, 5.5, "nether_source_setup")
    for command in (
        "fill 9 151 2 14 155 6 minecraft:air",
        "fill 9 150 2 14 150 6 minecraft:obsidian",
        "fill 10 150 3 13 154 3 minecraft:obsidian",
        "fill 11 151 3 12 153 3 minecraft:nether_portal[axis=x]",
        "tp @s 11.5 151 3.5",
    ):
        probe.fixture(command)
    # A harmless portal return proves residency, not just forced-ticket
    # registration. The TNT control enters the same held destination later.
    _arrive(probe, OVERWORLD, 91.5, 27.5, "return_destination_prewarmed")
    probe.fixture("execute in minecraft:the_nether run tp @s 11.5 151 5.5")
    _arrive(probe, NETHER, 11.5, 5.5, "nether_source_reentered")
    probe.fixture("fill 11 151 3 12 153 3 minecraft:air")
    probe.fixture("tick sprint 12")
    probe.wait(lambda state: any("Sprint completed with" in line for line in state["recent_chat"]),
               "portal_cooldown_elapsed")
    probe.fixture("gamemode survival")
    probe.fixture("tp @s 11.5 151 3.91")
    before = _arrive(probe, NETHER, 11.5, 3.91, "on_unlit_return_portal")
    # Power 1.03 can damage the player 1.66 blocks away (reach 2.06),
    # but its longest block ray is 1.5 blocks. The portal is 1.57 away.
    probe.fixture(f"summon minecraft:tnt 11.5 151 5.57 {{fuse:{RETURN_TICKS},explosion_power:1.03f}}")
    probe.report["primed_tnt"] = probe.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:tnt", "radius": 4, "timeout_seconds": probe.remaining(),
    })
    console = FifoConsole(artifact)
    arm = f"schedule function {FUNCTION} 1t"
    probe.report["fixture_commands"].append(arm)
    console.send(arm)
    # Fence the console enqueue before requesting a simulated tick. Frozen
    # outer ticks do not tick TNT or scheduled functions, but DO process
    # portal contact, so lighting the portal with a separate input is wrong.
    console.send("say portal_return_armed")
    probe.wait(lambda state: any("portal_return_armed" in line for line in state["recent_chat"]),
               "portal_open_scheduled_before_step")
    clock_before = _gametime(probe, "before_portal_step")
    mark = console.mark()
    probe.fixture(f"tick step {RETURN_TICKS}")
    result = probe.wait(lambda state: _play_in(state, OVERWORLD)
                        or (state.get("loading_readiness") or {}).get("phase") in ("disconnected", "error"),
                        "nether_exit_outcome_received", outside_play=True, timeout_seconds=12)
    probe.report["return_outcome"] = {"dimension": result.get("dimension"), "in_play": result.get("in_play"),
                                      "disconnect_reason": result.get("disconnect_reason")}
    if not _play_in(result, OVERWORLD):
        # A client transport error is not the bug unless the server identifies
        # the original delivery-policy cause on the isolated connection.
        closed = console.wait(r'connection closed by delivery policy .*cause="?dimension-switch-explosion-knockback',
                              mark=mark, timeout=probe.remaining(limit=3))
        probe.report["return_outcome"]["server_close"] = closed.group(0)
    probe.check(RETURN_CHECK, _play_in(result, OVERWORLD))
    health_before = before["player"]["health"]
    after = probe.wait(lambda state: state["player"]["health"] is not None
                       and 0 < state["player"]["health"] <= health_before - 2,
                       "survived_nonzero_source_blast")
    clock_after = _gametime(probe, "after_portal_step")
    probe.check("portal_delay_and_blast_used_exact_steps", clock_after == clock_before + RETURN_TICKS)
    player = before["player"]["entity_uuid"]
    probe.check("same_received_player", bool(player) and after["player"]["entity_uuid"] == player)
    probe.report["return_outcome"].update(
        health_before=health_before, health_after=after["player"]["health"],
        game_time_before=clock_before, game_time_after=clock_after, player_uuid=player,
    )
    _echo(probe, "portal_return_same_connection_alive")
    return [scene_shot.capture_native(probe, artifact, "survived-nether-return")]
