"""Controlled native autocraft experiment: two open forms, one planner transition."""
from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path
from typing import Any

from ..protocol_observations import Cursor
from . import item_merge
from .autocraft_log_fence import LogFence
from .army_qa import _body, _labels, _press, _screen_args, _villagers
from .light_wire import LEVEL_CHUNK_WITH_LIGHT, LightWireProxy
from .probe_steps import ProbeSteps

RECRUIT = "00000000-0000-0000-0000-000000000001"
PROTECTED = "00000000-0000-0000-0000-000000000002"
CONTROL_NAME = "AutoCraftControl"
MISSING_LEATHER = "Refused: missing 24 minecraft:leather: not in storage and no recipe makes it."
BUSY = "That resident already has an active order."


def summon_residents(probe: ProbeSteps, pos: dict[str, Any]) -> None:
    # Level > 1 satisfies allocator::traded, so the planner cannot retrain
    # the cartographer as a Builder. The unemployed resident can still be borrowed.
    for worker, profession, level in ((RECRUIT, "none", 1), (PROTECTED, "cartographer", 2)):
        probe.fixture(f"summon minecraft:villager {pos['x']:.1f} {pos['y']:.1f} {pos['z']:.1f} "
                      f'{{UUID:"{worker}",Age:0,VillagerData:{{type:"minecraft:plains",'
                      f'profession:"minecraft:{profession}",level:{level}}}}}')

_LAUNCH_ENV = frozenset(
    name.encode("ascii") for name in (
        "HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR", "DISPLAY", "WAYLAND_DISPLAY", "LIBGL_ALWAYS_SOFTWARE",
        "VK_DRIVER_FILES", "VK_ICD_FILENAMES", "LP_NUM_THREADS", "ALSA_CONFIG_PATH",
        "PIPEWIRE_REMOTE", "PULSE_SERVER", "SDL_AUDIODRIVER",
        *("SOLARIS_CLIENT_" + suffix for suffix in (
            "ROOT", "SETTINGS", "DATA_DIR", "ASSET_ROOT", "ASSET_INDEX", "RESOURCE_ROOT",
            "RESOURCE_PACKS", "LOADER_PERMISSIONS", "COLLISION_SHAPES", "TERRAIN_FACTS",
            "BLOCK_STATE_PREDICATES", "BLOCK_USE_FACTS", "ITEM_USE_FACTS", "INTERACTION_FACTS",
            "ITEM_PROPERTIES", "CREATIVE_TABS", "PLACEMENT_FACTS", "ITEM_PLACEMENT_FACTS",
            "ACTION_STATE_FACTS", "ENTITY_USE_STATIC",
        )),
    )
)


def client_launch_environment(proc: Path) -> dict[str, Any]:
    """Read only allowlisted exec-time inputs, never the raw client environment."""
    try:
        entries = (proc / "environ").read_bytes().split(b"\0")
    except OSError as error:
        return {"error": str(error)}
    return {key.decode("ascii"): os.fsdecode(value) for key, _, value in
            (entry.partition(b"=") for entry in entries) if key in _LAUNCH_ENV}


def content_bootstrap_sample(proc: Path) -> dict[str, Any]:
    """One Linux task sample; distinguish loader scheduling, I/O and blocked waits."""
    try:
        for task in (proc / "task").iterdir():
            try:
                name = (task / "comm").read_text().strip()
            except FileNotFoundError:
                continue  # A different task exited between listing and reading it.
            if name != "session-bootstr":  # Linux comm truncates session-bootstrap to 15 bytes.
                continue
            sample: dict[str, Any] = {"tid": int(task.name)}
            for field in ("wchan", "schedstat", "io"):
                try:
                    sample[field] = (task / field).read_text().strip()
                except OSError as error:
                    sample[field + "_error"] = str(error)
            return sample
    except OSError as error:
        return {"error": str(error)}
    return {"absent": "session-bootstrap"}


def _handshake_intention(body: bytes) -> int:
    cursor = Cursor(body)
    cursor.varint("protocol version")
    cursor.mc_string(255, "server address")
    cursor.u16()
    return cursor.varint("next state")


def _startup_wire_receipt(startup: dict[int, dict[str, Any]], username: str) -> list[dict[str, Any]]:
    # ProbeSteps redacts JSON object keys as strings. Keep connection numbers as values.
    return [{"connection": index, **join} for index, join in startup.items()
            if join.get("username") == username]


class RaceWitness:
    def __init__(self, port: int, artifact: Path, server: subprocess.Popen, log: Path) -> None:
        self.server = server
        self.log = log
        self.events: list[dict[str, Any]] = []
        self.startup: dict[int, dict[str, Any]] = {}
        self.proxy = LightWireProxy(port, artifact, self._receive, self._send, decode_light=False)
        self.address = self.proxy.address

    def _receive(self, wire, phase: str, packet: int, body: bytes) -> None:
        if phase != "play":
            return
        if packet in (0x32, 0x49, LEVEL_CHUNK_WITH_LIGHT):  # Login, PlayerPosition, chunk
            join = self.startup[self.proxy.connections.index(wire)]
            if packet == 0x32:
                join["play_login_seen"] = True
            elif packet == 0x49 and "initial_teleport_id" not in join:
                join["initial_teleport_id"] = Cursor(body).varint("teleport id")
            elif packet == LEVEL_CHUNK_WITH_LIGHT:
                join["spawn_chunk_seen"] = True
            return
        if packet != 0x8F:  # inline ShowDialog
            return
        cursor = Cursor(body)
        if cursor.varint() != 0:
            return
        dialog = cursor.read_nbt_compound()
        for entry in dialog.get("inputs", []):
            if entry.get("key") == "worker":
                self.events.append({"event": "form", "connection": self.proxy.connections.index(wire),
                                    "options": entry["options"]})

    def _send(self, wire, phase: str, packet: int, body: bytes) -> None:
        if phase == "login" and packet == 0:
            join = self.startup.setdefault(self.proxy.connections.index(wire), {})
            if "handshake_intention" not in join:
                join["handshake_intention"] = _handshake_intention(body)
            elif join["handshake_intention"] == 2:
                join["username"] = Cursor(body).mc_string(16, "login username")
            return
        if phase == "play" and packet == 0:  # AcceptTeleportation
            join = self.startup[self.proxy.connections.index(wire)]
            teleport_id = Cursor(body).varint("teleport id")
            if teleport_id == join.get("initial_teleport_id"):
                join["initial_teleport_ack_seen"] = True
            return
        if phase != "play" or packet != 0x44:  # CustomClickAction
            return
        cursor = Cursor(body)
        action = cursor.identifier()
        payload = Cursor(cursor.take(cursor.varint())).read_nbt_value()
        if isinstance(payload, dict) and "worker" in payload and "auto" in payload:
            self.events.append({"event": "submit", "connection": self.proxy.connections.index(wire),
                                "action": action, "payload": payload})

    def wait_for_play(self, probe: ProbeSteps, username: str, client_pid: int) -> None:
        budget = probe.remaining(limit=None)
        # The lifecycle tool's compact reply hides pose/dimension when not ready.
        # Leave time for one full observation without extending the scenario deadline.
        ready = probe.call("minecraft_wait_for_play",
                           {"timeout_seconds": min(120.0, budget - min(5.0, budget / 2))})
        if ready["in_play"]:
            return
        last = probe.observe(outside_play=True)
        loading = last["loading_readiness"]
        with self.proxy.lock:
            wire = _startup_wire_receipt(self.startup, username)
            proxy_errors = list(self.proxy.errors)
        failed = [name for name, passed in (
            ("protocol_play", loading["phase"] == "play"),
            ("world_ready (pose_known && dimension_known)", loading["world_ready"]),
            ("spawn_meshes_presented", loading["spawn_meshes_presented"]),
        ) if not passed]
        probe.report["play_readiness_failure"] = {
            "username": username, "wait_reply": ready, "loading_readiness": loading,
            "failed_at_observation": failed,
            "pose_known": (last.get("player") or {}).get("pose_known"),
            "dimension": last.get("dimension"), "startup_wire": wire,
            "proxy_errors": proxy_errors,
        }
        if loading["world_ready"] and not loading["spawn_meshes_presented"]:
            render = last.get("render") or {}
            probe.report["play_readiness_failure"]["last_render"] = {
                key: render[key] for key in (
                    "render_target", "offscreen_only", "gpu_failed", "frame_id",
                    "present_requested_frame_id", "gpu_completed_frame_id", "scene_revision",
                    "gpu_activated_texture_revision", "resident_chunks",
                ) if key in render
            }
        if loading["phase"] == "loading_resources":
            probe.report["play_readiness_failure"]["content_bootstrap_task"] = (
                content_bootstrap_sample(Path(f"/proc/{client_pid}"))
            )
        reason = ", ".join(failed) if failed else "became ready after the readiness wait expired"
        if proxy_errors:
            reason = f"diagnostic wire proxy failed: {proxy_errors}; readiness={reason}"
        raise RuntimeError(f"{username} failed to reach interactive Play: {reason}; "
                           f"loading={loading}, startup_wire={wire}, "
                           f"disconnect={last.get('disconnect_reason') or ready.get('disconnect_reason')!r}")

    def command(self, command: str, response: str) -> str:
        with LogFence(self.log) as fence:
            item_merge._console(self.server, command)
            return fence.wait(response, 15.0)

    def compare(self, green: ProbeSteps, red: ProbeSteps, fresh_green: dict[str, Any],
                fresh_red: dict[str, Any], detail: dict[str, Any], arm: Path,
                reversal: bool) -> str:
        report = detail["resident_race"] = {"offered": {"control": _labels(fresh_red),
                                                        "candidate": _labels(fresh_green)},
                                            "wire": self.events, "fixture_reversal": reversal}
        forms = [event for event in self.events if event["event"] == "form"]
        green.check("both_forms_offer_same_residents", len(forms) == 2 and
                    len({event["connection"] for event in forms}) == 2 and
                    [option["id"] for option in forms[0]["options"]] ==
                    [option["id"] for option in forms[1]["options"]] and
                    len(forms[0]["options"]) == 2)
        default_uuid = forms[0]["options"][0]["id"]
        default_label = next(label for label in _labels(fresh_green) if label.startswith("Resident: "))
        green.check("both_forms_default_to_same_resident", default_label in _labels(fresh_red))
        if not reversal:
            green.check("candidate_default_is_recruit", default_uuid == RECRUIT)
            row = next(row for row in _villagers(green) if row.get("entity_uuid") == PROTECTED)
            name = str(row["received_metadata"]["2"]["value"]).split(" · ")[0]
            green.call("minecraft_click_screen_button", {**_screen_args(fresh_green),
                                                         "button_label": default_label})
            green.wait(lambda s: f"Resident: {name}" in _labels(s),
                       "protected_uuid_selected", timeout_seconds=12)
        report["selected_before_transition"] = default_uuid if reversal else PROTECTED
        report["builder_target"] = default_uuid
        # The pre-305e form submits its default. Its randomly summoned resident
        # remains the actual input; the seam observes that UUID, not a choice.
        with LogFence(self.log) as fence:
            with os.fdopen(os.open(arm, os.O_WRONLY | os.O_NONBLOCK), "w") as stream:
                stream.write(default_uuid + "\n")
            report["armed_event"] = fence.wait(f"autocraft ordering: armed uuid={default_uuid}", 15.0,
                                                failure="autocraft ordering: input error:")
        with LogFence(self.log) as fence:
            item_merge._console(self.server, "tick unfreeze")
            paused = fence.wait('"event":"paused"', min(120.0, green.remaining(limit=None)))
        report["assignment_fence"] = json.loads(paused[paused.index("{"):])
        green.check("assignment_fence_matches_default",
                    report["assignment_fence"]["uuid"] == default_uuid)
        green.wait(lambda _state: any(
            row.get("entity_uuid") == default_uuid and
            "строитель" in str((row.get("received_metadata") or {}).get("2", {}).get("value"))
            for row in _villagers(green)), "builder_metadata_after_assignment", timeout_seconds=20)
        report["roster_after_assignment"] = {
            row["entity_uuid"]: str((row.get("received_metadata") or {}).get("2", {}).get("value"))
            for row in _villagers(green) if row.get("entity_uuid") in
            {option["id"] for option in forms[0]["options"]}}
        selected = red if reversal else green
        reply = " ".join(_body(_press(selected, "New order")).split())
        report["reply"] = reply
        clicks = [event for event in self.events if event["event"] == "submit"]
        green.check("submitted_worker_and_autocraft", bool(clicks) and
                    clicks[-1]["payload"].get("worker") == report["selected_before_transition"] and
                    clicks[-1]["payload"].get("auto") == 1 and
                    clicks[-1]["payload"].get("count") == 8 and
                    clicks[-1]["payload"].get("r", "").endswith(":saddle"))
        report["seam_scope"] = ("Only simulation is frozen after the real assignment; input and I/O "
                                "continue. This orders form, assignment, submit; it does not model "
                                "the original random delay or its probability.")
        return reply

    def resume(self, probe: ProbeSteps, detail: dict[str, Any]) -> None:
        report = detail["resident_race"]
        with LogFence(self.log) as fence:
            item_merge._console(self.server, "tick unfreeze")
            line = fence.wait('"event":"resumed"', min(120.0, probe.remaining(limit=None)))
        before = report["assignment_fence"]
        after = report["resumed_fence"] = json.loads(line[line.index("{"):])
        probe.check("simulation_resumed_with_same_single_builder_binding",
                    after["tick"] > before["tick"] and after["game_tick"] > before["game_tick"] and
                    after["uuid"] == before["uuid"] and
                    before["binding_count"] == after["binding_count"] == 1 and
                    before["binding"] is not None and after["binding"] == before["binding"] and
                    before["worker_slot"] == after["worker_slot"] == "Err(Busy)")
