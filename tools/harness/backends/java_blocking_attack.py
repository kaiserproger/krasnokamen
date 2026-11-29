"""Real Java input and MCP attack comparison while using a shield."""
from __future__ import annotations

import os
import subprocess
from pathlib import Path
from typing import Any

from .java_p5 import capture
from .native_p1 import _aim
from .native_v2 import _echo, _prepare
from .probe_steps import ProbeSteps

SCENARIO = "java-blocking-attack"


def run(client: Any, artifact: Path, timeout: float) -> dict[str, Any]:
    with ProbeSteps(client, artifact / SCENARIO, timeout, SCENARIO) as steps:
        x, y, z = _prepare(steps)
        steps.fixture("gamemode survival @s")
        steps.fixture("item replace entity @s weapon.offhand with minecraft:shield")
        steps.fixture("give @s minecraft:iron_sword 1")
        steps.call("minecraft_select_hotbar_item", {"item_id": "minecraft:iron_sword", "count": 1, "timeout_seconds": steps.remaining()})
        steps.wait(lambda state: any(item.get("slot") == 40 and item.get("item_id") == "minecraft:shield" for item in state["inventory"]), "shield_in_offhand")
        env = {**os.environ, "DISPLAY": client.p4_window["display"]}

        def button(action: str, number: str) -> None:
            subprocess.run(["xdotool", action, number], env=env, check=True)

        def cow() -> dict[str, Any]:
            before = {row["entity_uuid"] for row in steps.call("minecraft_list_entities", {"radius": 16, "limit": 512})["entities"]}
            steps.fixture(f"summon minecraft:cow {x + .5} {y} {z + 2.5} {{NoAI:1b}}")
            _echo(steps, "summon_roundtrip")
            state = steps.wait(lambda _: any(row["entity_type"] == "minecraft:cow" and row["entity_uuid"] not in before for row in steps.call("minecraft_list_entities", {"radius": 16, "limit": 512})["entities"]), "fresh_cow_received")
            del state
            return next(row for row in steps.call("minecraft_list_entities", {"radius": 16, "limit": 512})["entities"] if row["entity_type"] == "minecraft:cow" and row["entity_uuid"] not in before)

        def current(target: dict[str, Any]) -> dict[str, Any]:
            return next(row for row in steps.call("minecraft_list_entities", {"radius": 16, "limit": 512})["entities"] if row["entity_uuid"] == target["entity_uuid"])

        def attack(target: dict[str, Any]) -> dict[str, Any]:
            return steps.call("minecraft_attack_entity_once", {**{key: target[key] for key in ("entity_id", "entity_uuid", "entity_type")}, "timeout_seconds": 3})

        button("click", "1")  # capture the pointer before the target exists
        target = cow()
        _aim(steps, target)
        button("mousedown", "3")
        try:
            steps.wait(lambda state: state.get("player", {}).get("blocking") is True, "shield_blocking")
            capture(steps, "blocking-before-attack")
            button("click", "1")
            steps.call("minecraft_wait_ticks", {"ticks": 5})
            native = current(target)
            steps.check("native_click_does_not_damage_blocking", native["health"] == target["health"])
            steps.check("blocking_before_helper", steps.observe()["player"].get("blocking") is True)
            try:
                result = attack(target)
            except RuntimeError as error:
                result = {"error": str(error)}
            after = current(target)
            steps.report["blocking_comparison"] = {"before": target, "after_native": native, "after_helper": after, "helper": result}
            steps.check("mcp_attack_does_not_damage_blocking", after["health"] == target["health"])
        finally:
            button("mouseup", "3")
        steps.wait(lambda state: state.get("player", {}).get("blocking") is False, "shield_released")
        steps.fixture("kill " + target["entity_uuid"])
        control = cow()
        _aim(steps, control)
        steps.call("minecraft_wait_ticks", {"ticks": 20})
        result = attack(control)
        after = current(control)
        steps.report["unblocked_comparison"] = {"before": control, "after": after, "helper": result}
        steps.check("mcp_attack_damages_fresh_cow_after_release", after["health"] < control["health"])
        capture(steps, "unblocked-after-attack")
    return steps.report
