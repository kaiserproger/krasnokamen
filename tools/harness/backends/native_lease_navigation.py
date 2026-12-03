"""Windowed native writer lifetime, handoff and navigation regressions."""
from __future__ import annotations

import json
import threading
import time

from ..mcp import McpClient
from .native_v2 import _block, _echo, _set
from .probe_steps import ProbeSteps


def _controller(client):
    resource = client._request("resources/read", {"uri": "krasnokamen-client://capabilities"})
    return json.loads(resource["contents"][0]["text"])["controller"]


def _arrived(steps, name, arguments):
    """One bounded navigation request; a client that refuses the route is this row's assertion false.

    `minecraft_navigate_to_block` reports an exhausted planner as `target is unreachable …` with
    `retryable: false` (stage `automation`). Only that refusal is the row's observable: a timeout, an
    MCP drop or any other tool error is re-raised, because it never observed the bug and must not
    become a red proving assertion."""
    try:
        result = steps.call("minecraft_navigate_to_block", arguments)
    except RuntimeError as error:
        text = str(error)
        if '"code": "target is unreachable' not in text or '"retryable": false' not in text:
            raise
        steps.report.setdefault("navigation_errors", {})[name] = text
        result = {}
    steps.check(name, result.get("arrived") is True)
    return result

def _approach_hold(client) -> float:
    """How long this client accepts one approach action.

    The row's control needs an action clearly longer than the lease idle TTL (120 s). The tool
    declares its own bound (120 s before 2026-11-25, 300 s after), so the scene asks the client and
    records the answer instead of assuming one: a client that still caps at 120 s runs the scene but
    cannot carry the margin, and the report says so."""
    for tool in client.list_tools():
        if tool.get("name") != "minecraft_approach_entity":
            continue
        schema = tool.get("inputSchema") or tool.get("input_schema") or {}
        maximum = (schema.get("properties") or {}).get("timeout_seconds", {}).get("maximum", 120.0)
        return min(150.0, float(maximum))
    raise RuntimeError("approach_entity declares no timeout range")


def _handoff(steps: ProbeSteps, b: McpClient) -> tuple[bool, bool]:
    a = steps.client
    request_id = a.request_id + 1
    result = {}

    def old_action():
        try:
            result["reply"] = a.call_tool_once("minecraft_press_inputs", {"keys": ["sneak"], "ticks": 255})
        except Exception as error:
            result["transport_error"] = str(error)

    worker = threading.Thread(target=old_action)
    worker.start()
    try:
        observer = ProbeSteps(b, steps.artifact_dir, 35, "replacement-observer")
        before = observer.wait(lambda state: "sneak" in state["inputs"]["held"], "old_writer_sneak",
                               timeout_seconds=20, record=False)
        steps.check("old_action_in_flight", worker.is_alive()
                    and _controller(b).get("controller") == a.session_id)
        a._post({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {
            "requestId": request_id, "reason": "handoff regression"}}, expect_json=False)
        parked = b._request("harness/lease_handoff", {"step": "wait"})
        if parked != {"owner_result": "cancelled", "owner_reply_parked": True} or not worker.is_alive():
            raise RuntimeError("missing real cancelled owner reply at handoff barrier")
        evidence = steps.report["handoff"] = {"parked": parked, "old_request_id": request_id}

        # One ordinary press applies forward, then F1. The opted-in owner runs the actual
        # cancellation ReleaseAll immediately before this press, in the same owner turn.
        keys = ["forward", "key.keyboard.f1"]
        press = b.call_tool_once("minecraft_press_inputs", {"keys": keys, "ticks": 1, "hold": True})
        if press.get("isError") or (press.get("structuredContent") or {}).get("held") is not True:
            raise RuntimeError(f"replacement press was not accepted: {press}")
        replacement = _controller(b)
        if replacement.get("active") is not True or replacement.get("controller") != b.session_id:
            raise RuntimeError("replacement MCP session did not acquire its own writer")
        synced = b.call_tool("minecraft_observe")
        evidence.update(replacement_admitted=True, screen_before=before["screen"],
                        screen_after_f1=synced["screen"], held_after_f1=synced["inputs"]["held"])
        steps.check("replacement_ui_screen_unchanged",
                    synced["in_play"] is True and synced["screen"] == before["screen"]
                    and synced["screen"]["open"] is False)
        input_retained = "forward" in synced["inputs"]["held"]

        if not worker.is_alive():
            raise RuntimeError("old MCP request completed before the replacement snapshot")
        resumed = b._request("harness/lease_handoff", {"step": "resume"})
        evidence["resumed"] = resumed
        if resumed != {"replacement_owner_turn": ["ReleaseAll", *keys], "owner_reply_resumed": True}:
            raise RuntimeError("missing replacement owner-turn witness")
        worker.join(timeout=20)
        if worker.is_alive() or "transport_error" in result:
            raise RuntimeError(f"old MCP request did not return its owner result: {result}")
        reply = result["reply"]
        owner_error = (reply.get("structuredContent") or {}).get("code")
        evidence["old_reply_code"] = owner_error
        steps.check("old_action_cancelled", reply.get("isError") is True and owner_error == "cancelled")
        current = _controller(b)
        writer_retained = current.get("active") is True and current.get("controller") == b.session_id
        evidence.update(replacement_active_after_reply=current.get("active"),
                        replacement_same_controller_after_reply=writer_retained,
                        last_release_reason=current.get("last_release_reason"))
        if writer_retained:
            b.call_tool("minecraft_press_inputs", {"keys": keys, "ticks": 1, "hold": False})
        elif current.get("active") is not False or current.get("last_release_reason") != "owner_error":
            raise RuntimeError("replacement writer lost for a reason other than the late owner error")
        return writer_retained, input_retained
    finally:
        worker.join(timeout=35)


def run(steps: ProbeSteps, origin: tuple[int, int, int]) -> None:
    a = steps.client
    b = McpClient(a.endpoint, a.token, 140)
    b.initialize()
    worker = None
    result = {}
    hold = 120.0
    try:
        x, y, z = origin
        _set(steps, {"x": x, "y": y + 11, "z": z}, "minecraft:stone")
        steps.fixture(f"summon minecraft:armor_stand {x + .5} {y + 12} {z + .5}")
        target = {}
        def received_target(_state):
            rows = steps.call("minecraft_list_entities", {
                "entity_type": "minecraft:armor_stand", "radius": 32, "limit": 64})["entities"]
            matches = [row for row in rows if abs(row["x"] - (x + .5)) < .1
                       and abs(row["y"] - (y + 12)) < .1 and abs(row["z"] - (z + .5)) < .1]
            if len(matches) != 1:
                return False
            target.update(matches[0])
            return True
        steps.wait(received_target, "stationary_out_of_reach_target", timeout_seconds=30)
        started = time.monotonic()
        hold = _approach_hold(a)
        # The harness MCP client has its own request timeout (130 s when the native client starts):
        # a longer action must not be aborted by the transport before the tool's own bound.
        a.request_timeout_seconds = max(a.request_timeout_seconds, hold + 20.0)
        def approach():
            # One request, no lease-retry: the row's symptom on the pre-fix client is the client's
            # own `controller_lease_revoked` answer at the ~120 s deadline, and `call_tool` would
            # re-issue that refused call and turn the evidence into a join timeout.
            started_call = time.monotonic()
            try:
                reply = a.call_tool_once("minecraft_approach_entity", {
                    "entity_id": target["entity_id"], "timeout_seconds": hold})
                payload = reply.get("structuredContent") or reply
                if reply.get("isError"):
                    code = (payload or {}).get("code") if isinstance(payload, dict) else None
                    # Only the client's own lease refusal is this row's observable (the same rule as
                    # `_arrived`): a timeout or any other tool error never saw the bug and must not
                    # become the red assertion.
                    if code != "controller_lease_revoked":
                        raise RuntimeError("approach refused by something other than the lease: "
                                           + json.dumps(payload, ensure_ascii=False)[:400])
                    result["approach_error"] = json.dumps(payload, ensure_ascii=False)[:400]
                    result["approach_error_code"] = code
                else:
                    result["approach"] = payload
            except Exception as error:
                result["approach_error"] = str(error)
                result["approach_failed"] = True
            result["approach_elapsed_seconds"] = round(time.monotonic() - started_call, 3)
        worker = threading.Thread(target=approach)
        worker.start()
        worker.join(timeout=hold + 15)
        # The row's own claim comes first: a client that loses the controller at the idle deadline
        # answers the single (unretried) approach request with `controller_lease_revoked` after about
        # 120 s, so `active_writer_survived_idle_deadline` is the assertion that has to flip, and the
        # generic completion check follows it.
        completed = not worker.is_alive()
        if result.get("approach_failed") and not result.get("approach_error_code"):
            # A transport failure observed nothing: fail the run instead of a red row assertion.
            raise RuntimeError(f"approach request failed: {result.get('approach_error')}")
        approach = result.get("approach") or {}
        controller_now = _controller(b)
        steps.report["idle_deadline"] = {
            "elapsed_seconds": round(time.monotonic() - started, 3),
            "approach_timeout_seconds": hold,
            "mcp_request_timeout_seconds": a.request_timeout_seconds,
            "completed": completed,
            "approach_entity_uuid": approach.get("entity_uuid"),
            "target_entity_uuid": target.get("entity_uuid"),
            "approach_error": result.get("approach_error"),
            "approach_error_code": result.get("approach_error_code"),
            "approach_elapsed_seconds": result.get("approach_elapsed_seconds"),
            "controller_active": controller_now.get("active"),
            "controller_remaining_ms": controller_now.get("remaining_ms"),
        }
        steps.check("active_writer_survived_idle_deadline",
                    time.monotonic() - started >= hold - 25.0 and completed
                    and approach.get("entity_uuid") == target.get("entity_uuid")
                    and controller_now.get("active") is True)
        steps.check("long_action_completed", completed)
        steps.check("long_action_released_input", not b.call_tool("minecraft_observe")["inputs"]["held"])
        writer_retained, input_retained = _handoff(steps, b)
    finally:
        b.close()
        if worker is not None:
            worker.join(timeout=hold + 25)

    # The client must receive the hole and adjacent supporting block before the
    # exact straddling pose is imposed by the private operator fixture.
    _set(steps, {"x": x, "y": y - 1, "z": z}, "minecraft:air")
    _block(steps, {"x": x + 1, "y": y - 1, "z": z}, "minecraft:obsidian")
    steps.fixture(f"tp @s {x + .85} {y} {z + .5}")
    state = steps.wait(lambda s: s["player"]["on_ground"] and abs(s["player"]["x"] - (x + .85)) < .03,
                       "grounded_edge_pose")
    steps.check("edge_center_over_air", int(state["player"]["x"] // 1) == x)
    _arrived(steps, "edge_navigation_arrived", {"x": x + 4, "y": y, "z": z, "timeout_seconds": 30.0})
    edge_after = steps.observe()["player"]
    steps.check("edge_grounded_movement", edge_after["on_ground"] and edge_after["x"] > x + 2)

    # Force the observed offset that fell inside both old waypoint deadzones;
    # the only route to the target is through the open one-block doorway.
    _set(steps, {"x": x, "y": y - 1, "z": z}, "minecraft:obsidian")
    steps.fixture(f"fill {x - 5} {y} {z - 2} {x + 5} {y + 2} {z - 2} minecraft:obsidian")
    for dy in (0, 1):
        half = "lower" if dy == 0 else "upper"
        _set(steps, {"x": x, "y": y + dy, "z": z - 2},
             f"minecraft:oak_door[facing=north,half={half},hinge=left,open=true]")
        _block(steps, {"x": x, "y": y + dy, "z": z - 2}, "minecraft:oak_door",
               {"half": half, "open": "true"})
    steps.fixture(f"tp @s {x + .416} {y} {z - .498}")
    steps.wait(lambda s: s["player"]["on_ground"] and abs(s["player"]["x"] - (x + .416)) < .03
               and abs(s["player"]["z"] - (z - .498)) < .03, "door_offset_pose")
    _arrived(steps, "open_door_navigation_arrived", {"x": x, "y": y, "z": z - 5, "timeout_seconds": 60.0})
    door_after = steps.observe()["player"]
    steps.check("door_grounded_crossing", door_after["on_ground"] and door_after["z"] < z - 2)
    _echo(steps, "lease_navigation_complete")
    # Report both independent observations, only after all the scenario setup and routes passed.
    steps.report["assertions"].update(replacement_writer_retained=writer_retained,
                                      replacement_input_retained=input_retained)
    steps.check("replacement_writer_retained", writer_retained)
    steps.check("replacement_input_retained", input_retained)
    steps.report["scope"] = "private fixture, native MCP writer and observed navigation; not general input or route coverage"
