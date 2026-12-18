"""Causal MCP steps and receipts shared by inventory and entity client probes."""
from __future__ import annotations

import json
import time
from pathlib import Path
from typing import Any, Callable

from .. import runtime
from ..mcp import McpToolRefusal

CLIENT_STATE_EVENT_EXPIRED = "client state event did not arrive"


class ObservationDeadlineExpired(TimeoutError):
    """The observation predicate stayed false through its local deadline."""


class ProbeSteps:
    def __init__(self, client: Any, artifact_dir: Path, timeout: float, scenario: str) -> None:
        self.client = client
        self.artifact_dir = artifact_dir
        self.deadline = time.monotonic() + timeout
        self.transcript: list[dict[str, Any]] = []
        self.report: dict[str, Any] = {
            "id": scenario, "passed": False, "assertions": {}, "fixture_commands": [],
        }

    def __enter__(self) -> ProbeSteps:
        return self

    def remaining(self, *, limit: float | None = 120.0) -> float:
        """Remaining scenario budget, capped for MCP requests by default."""
        remaining = self.deadline - time.monotonic()
        if remaining < 0.1:
            raise TimeoutError(f"{self.report['id']} deadline expired")
        return remaining if limit is None else min(remaining, limit)

    def call(self, name: str, arguments: dict[str, Any] | None = None) -> dict[str, Any]:
        self.remaining()
        self.artifact_dir.mkdir(parents=True, exist_ok=True)
        progress = self.artifact_dir / "mcp-progress.json"
        progress.write_text(json.dumps({"tool": name, "state": "started",
                                        "started_unix": time.time(),
                                        "remaining_seconds": self.remaining()}) + "\n")
        entry: dict[str, Any] = {"tool": name, "arguments": arguments or {}}
        self.transcript.append(entry)
        try:
            result = self.client.call_tool(name, arguments or {})
            entry["result"] = result
            progress.write_text(json.dumps({"tool": name, "state": "completed",
                                            "finished_unix": time.time()}) + "\n")
            return result
        except Exception as error:
            if name in {"minecraft_connect", "minecraft_wait_for_play"}:
                runtime.tag_failure(error, "join")
            progress.write_text(json.dumps({"tool": name, "state": "failed",
                                            "finished_unix": time.time(),
                                            "error_type": type(error).__name__}) + "\n")
            entry["error"] = str(error)
            raise

    def call_checked(self, name: str, arguments: dict[str, Any], label: str, *,
                     refusal_code: str) -> dict[str, Any]:
        """Record acceptance or the exact refusal this scenario expects to prove.

        A probe that only calls `call()` aborts on a refused tool argument without an assertion
        entry, so a row whose symptom is the refusal (TEST-NATIVE-F1: automation rejects
        `key.keyboard.f1`) could never be observed red in a control. The raised error keeps the
        `assertion failed: <label>` form the ledger reads, with the tool's own message appended
        after the label: the ledger takes the first non-space token as the name, so a colon
        directly after it would become part of the name.
        """
        try:
            result = self.call(name, arguments)
        except McpToolRefusal as error:
            if error.code != refusal_code:
                raise
            self.report["assertions"][label] = False
            with runtime.phase("assertion"):
                raise RuntimeError(f"{self.report['id']} assertion failed: {label} ({error})") from error
        self.report["assertions"][label] = True
        return result

    def observe(self, *, wait_for_play: bool = False, outside_play: bool = False) -> dict[str, Any]:
        """`outside_play` returns the state the client reports while it shows no playable world
        (the player below the world's block range); such a state has no player row."""
        state = self.call("minecraft_observe")
        if wait_for_play and state.get("in_play") is not True:
            # Only declared respawn/travel boundaries may await a rebuilt world.
            # The Play tool remains bounded and errors/timeouts still fail.
            self.call("minecraft_wait_for_play", {"timeout_seconds": self.remaining()})
            state = self.call("minecraft_observe")
        if not outside_play:
            self.check("in_play", state.get("in_play") is True)
        return state

    def check(self, name: str, condition: bool) -> None:
        self.report["assertions"][name] = bool(condition)
        if not condition:
            with runtime.phase("assertion"):
                raise RuntimeError(f"{self.report['id']} assertion failed: {name}")

    def wait(self, predicate: Callable[[dict[str, Any]], bool], label: str,
             *, wait_for_play: bool = False, outside_play: bool = False,
             timeout_seconds: float | None = None, record: bool = True) -> dict[str, Any]:
        """Wait event-driven for `predicate`; `record=False` makes a timeout non-evidence.

        A best-effort wait (a reply that may legitimately never arrive) must not write
        `assertions[label] = False`: a scenario's assertion map is evidence, and a held optional
        reply is not a failed behaviour (review wave2-8 m2).
        """
        deadline = None if timeout_seconds is None else time.monotonic() + timeout_seconds
        try:
            while True:
                # If a wait overran both deadlines, the scenario budget owns the failure.
                self.remaining()
                if deadline is not None and time.monotonic() >= deadline:
                    raise ObservationDeadlineExpired(f"{self.report['id']} timed out waiting for {label}")
                state = self.observe(wait_for_play=wait_for_play, outside_play=outside_play)
                if predicate(state):
                    self.check(label, True)
                    return state
                remaining = self.remaining()
                if deadline is not None:
                    remaining = min(remaining, deadline - time.monotonic())
                    # Below the tool's 0.1 s minimum: re-check until the deadline names the label.
                    if remaining < 0.1:
                        continue
                try:
                    self.call("minecraft_wait_for_state_change", {
                        "observed_version": state["state_version"], "timeout_seconds": remaining,
                    })
                except RuntimeError as error:
                    # The client reports "no state change inside this window" as a tool error.
                    # That is a normal outcome for an idle client (a dead player, an open
                    # screen): the predicate and the deadline above own the verdict, so
                    # re-observe and let the label name a timeout. Any other error is fatal.
                    if CLIENT_STATE_EVENT_EXPIRED not in str(error):
                        raise
        except ObservationDeadlineExpired as error:
            if record:
                self.report["assertions"][label] = False
                runtime.tag_failure(error, "assertion")
            raise

    def fixture(self, command: str) -> None:
        """Record privileged fixture setup separately from player action evidence."""
        self.report["fixture_commands"].append(command)
        self.call("minecraft_send_chat", {"message": command, "command": True})

    def __exit__(self, kind: Any, error: Any, traceback: Any) -> bool:
        if error is None:
            self.report["passed"] = True
        else:
            runtime.tag_failure(error, "scenario")
            self.report["error"] = f"{type(error).__name__}: {error}"
        self.artifact_dir.mkdir(parents=True, exist_ok=True)
        token = getattr(self.client, "token", "")

        def redact(value: Any) -> Any:
            if isinstance(value, dict):
                return {key: redact(item) for key, item in value.items()
                        if not isinstance(key, str) or ("token" not in key.lower() and "authorization" not in key.lower())}
            if isinstance(value, list):
                return [redact(item) for item in value]
            if isinstance(value, str) and token:
                return value.replace(token, "[REDACTED]")
            return value

        self.report = redact(self.report)
        (self.artifact_dir / "scenario.json").write_text(json.dumps(self.report, indent=2) + "\n")
        (self.artifact_dir / "transcript.json").write_text(json.dumps(redact(self.transcript), indent=2) + "\n")
        return False


def item_count(state: dict[str, Any], item_id: str) -> int:
    return sum(int(stack["count"]) for stack in state["inventory"] if stack["item_id"] == item_id)


def container_slot(state: dict[str, Any], slot: int) -> dict[str, Any]:
    container = state["container"]
    if not 0 <= slot < container["slot_count"]:
        raise RuntimeError(f"unknown container slot: {slot}")
    # The canonical observation omits empty stacks, not unknown slots.
    return next((stack for stack in container["slots"] if stack["slot"] == slot),
                {"slot": slot, "item_id": "minecraft:air", "count": 0})
