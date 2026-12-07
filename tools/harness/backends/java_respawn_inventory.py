"""A vanilla Java death-screen respawn with keep_inventory enabled."""
from __future__ import annotations

import re
from pathlib import Path
from typing import Any

from .java_p5 import capture
from .probe_steps import ProbeSteps

SCENARIO = "java-respawn-keep-inventory"
REQUIRED_TOOLS = frozenset({
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_send_chat",
    "minecraft_respawn", "minecraft_screenshot",
})
_DIAMOND = "minecraft:diamond"
_EXPECTED = [(0, _DIAMOND, 7)]
_ENTITY_DATA = "has the following entity data: "
_SERVER_STACK = re.compile(
    r'\[\s*\{\s*Slot:\s*0b,\s*count:\s*7,\s*id:\s*"minecraft:diamond"\s*\}\s*\]'
)


def _stacks(state: dict[str, Any]) -> list[tuple[int, str, int]]:
    return [(stack["slot"], stack["item_id"], stack["count"]) for stack in state["inventory"]
            if stack["count"]]


def _inventory_reply(state: dict[str, Any]) -> str | None:
    return next((line.split(_ENTITY_DATA, 1)[1] for line in state["recent_chat"]
                 if _ENTITY_DATA in line), None)


def run(client: Any, artifact: Path, timeout: float) -> dict[str, Any]:
    with ProbeSteps(client, artifact / SCENARIO, timeout, SCENARIO) as steps:
        steps.fixture("difficulty peaceful")
        steps.fixture("gamerule minecraft:keep_inventory true")
        steps.fixture("give @s minecraft:diamond 7")
        before = steps.wait(lambda state: _stacks(state) == _EXPECTED, "diamond_in_first_slot_before_death")
        steps.fixture("kill @s")
        steps.wait(lambda state: (state.get("player") or {}).get("health") == 0
                   and (state.get("screen") or {}).get("class", "").endswith("DeathScreen"),
                   "death_screen_open", outside_play=True)
        capture(steps, "death-screen")
        steps.call("minecraft_respawn", {"timeout_seconds": steps.remaining()})
        steps.wait(lambda state: (state.get("player") or {}).get("health") == 20
                   and (state.get("screen") or {}).get("open") is False,
                   "respawn_alive_screen_closed", wait_for_play=True)
        # The authoritative read is ordered after Respawn on the same connection.
        # Assert on the observed state at its reply, not a timed-out item wait.
        steps.fixture("data get entity @s Inventory")
        after = steps.wait(lambda state: _inventory_reply(state) is not None, "server_inventory_reply")
        steps.report.update(server_inventory=_inventory_reply(after), client_inventory=_stacks(after))
        steps.check("same_player_after_respawn", before["player"]["entity_uuid"] == after["player"]["entity_uuid"])
        steps.check("server_kept_seven_diamonds", _SERVER_STACK.fullmatch(steps.report["server_inventory"]) is not None)
        capture(steps, "respawn-hotbar")
        steps.check("client_kept_seven_diamonds", steps.report["client_inventory"] == _EXPECTED)
    return steps.report
