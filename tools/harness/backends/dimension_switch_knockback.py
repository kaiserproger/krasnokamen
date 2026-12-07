"""Nether return witnesses for delivery policy and player-configured delays."""
from __future__ import annotations

import json
from pathlib import Path

from . import scene_shot
from .battle_recovery import FifoConsole
from .native_corrupt_block_entities import _gametime
from .native_v2 import _block, _echo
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


def _prepare_return(probe: ProbeSteps) -> None:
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
    # A harmless return proves residency, not just forced-ticket registration.
    # The measured return enters that same held destination.
    _arrive(probe, OVERWORLD, 91.5, 27.5, "return_destination_prewarmed")
    probe.fixture("execute in minecraft:the_nether run tp @s 11.5 151 5.5")
    _arrive(probe, NETHER, 11.5, 5.5, "nether_source_reentered")
    probe.fixture("fill 11 151 3 12 153 3 minecraft:air")
    probe.fixture("tick sprint 12")
    probe.wait(lambda state: any("Sprint completed with" in line for line in state["recent_chat"]),
               "portal_cooldown_elapsed")


def _arm_return(probe: ProbeSteps, artifact: Path) -> FifoConsole:
    console = FifoConsole(artifact)
    arm = f"schedule function {FUNCTION} 1t"
    probe.report["fixture_commands"].append(arm)
    console.send(arm)
    # Frozen outer ticks process portal contact but not scheduled functions.
    # Open on the first simulated tick, not during a separate fixture input.
    console.send("say portal_return_armed")
    probe.wait(lambda state: any("portal_return_armed" in line for line in state["recent_chat"]),
               "portal_open_scheduled_before_step")
    return console


def execute(probe: ProbeSteps, artifact: Path, _steps: list, _client: str) -> list[str]:
    _prepare_return(probe)
    probe.fixture("gamemode survival")
    probe.fixture("tp @s 11.5 151 3.91")
    before = _arrive(probe, NETHER, 11.5, 3.91, "on_unlit_return_portal")
    # Power 1.03 can damage the player 1.66 blocks away (reach 2.06),
    # but its longest block ray is 1.5 blocks. The portal is 1.57 away.
    probe.fixture(f"summon minecraft:tnt 11.5 151 5.57 {{fuse:{RETURN_TICKS},explosion_power:1.03f}}")
    probe.report["primed_tnt"] = probe.call("minecraft_wait_for_visible_entity", {
        "entity_type": "minecraft:tnt", "radius": 4, "timeout_seconds": probe.remaining(),
    })
    console = _arm_return(probe, artifact)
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


def execute_delay(probe: ProbeSteps, artifact: Path, _steps: list, _client: str,
                  *, creative: bool) -> list[str]:
    _prepare_return(probe)
    mode = "creative" if creative else "survival"
    rule = "players_nether_portal_creative_delay" if creative else "players_nether_portal_default_delay"
    delay = 240 if creative else 0
    expected = NETHER if creative else OVERWORLD
    probe.fixture(f"gamemode {mode}")
    probe.fixture(f"gamerule {rule} {delay}")
    feedback = f"Game rule {rule} is now set to {delay}"
    probe.wait(lambda state: feedback in state["recent_chat"], "nether_rule_set")
    probe.fixture("tp @s 11.5 151 3.91")
    before = _arrive(probe, NETHER, 11.5, 3.91, "on_unlit_return_portal")
    clock_before = _gametime(probe, "before_portal_open")
    _arm_return(probe, artifact)
    client_tick = probe.observe()["client_tick"]
    probe.fixture("tick step 1")
    # This frontend clock survives travel; the epoch-local wait_ticks does not.
    observed = probe.wait(
        lambda state: state["client_tick"] >= client_tick + 24 and state["in_play"] is True,
        "bounded_portal_window_reaches_play", outside_play=True, timeout_seconds=4,
    )
    clock_after = _gametime(probe, "after_portal_open")
    observed_ticks = observed["client_tick"] - client_tick
    probe.report["delay_outcome"] = {
        "mode": mode, "configured_delay": delay, "expected": expected,
        "observed": observed["dimension"], "simulated_ticks": clock_after - clock_before,
        "observed_client_ticks": observed_ticks,
    }
    # This is a client observation window, not a count of server portal contacts.
    probe.check("observed_before_default_survival_delay", observed_ticks < 60)
    probe.check("one_simulated_tick_opens_portal", clock_after == clock_before + 1)
    probe.check("configured_return_delay_observed", _play_in(observed, expected))
    shots = [scene_shot.capture_native(probe, artifact, "configured-delay-observed")]
    if creative:
        _block(probe, {"x": 11, "y": 151, "z": 3}, "minecraft:nether_portal", {"axis": "x"})
        probe.fixture(f"tick sprint {delay + 1}")
        observed = _arrive(probe, OVERWORLD, 91.5, 27.5, "delayed_creative_return_completed")
        shots.append(scene_shot.capture_native(probe, artifact, "after-creative-delay"))
    probe.check("same_player_remains_alive",
                observed["player"]["entity_uuid"] == before["player"]["entity_uuid"]
                and observed["player"]["health"] == before["player"]["health"] == 20)
    _echo(probe, "no_blast_same_connection_alive")
    return shots
