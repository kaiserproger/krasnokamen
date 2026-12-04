"""Controlled native autocraft experiment: two open forms, one planner transition."""
from __future__ import annotations

import os
import subprocess
from pathlib import Path
from typing import Any

from ..protocol_observations import Cursor
from . import item_merge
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
        *("KRASNOKAMEN_CLIENT_" + suffix for suffix in (
            "ROOT", "SETTINGS", "DATA_DIR", "ASSET_ROOT", "ASSET_INDEX", "RESOURCE_ROOT",
            "RESOURCE_PACKS", "COLLISION_SHAPES", "TERRAIN_FACTS", "BLOCK_STATE_PREDICATES",
            "BLOCK_USE_FACTS", "ITEM_USE_FACTS", "INTERACTION_FACTS", "ITEM_PROPERTIES",
            "CREATIVE_TABS", "PLACEMENT_FACTS", "ITEM_PLACEMENT_FACTS", "ACTION_STATE_FACTS",
            "ENTITY_USE_STATIC",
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
        previously = self.log.read_text(errors="replace").count(response)
        item_merge._console(self.server, command)
        return item_merge._wait_log(self.log, response, previously + 1, 15.0)

    def compare(self, green: ProbeSteps, red: ProbeSteps, fresh_green: dict[str, Any],
                fresh_red: dict[str, Any], detail: dict[str, Any]) -> None:
        report = detail["resident_race"] = {"offered": {"control": _labels(fresh_red),
                                                        "protected": _labels(fresh_green)}}
        # Keep this list attached to the receipt even when a later condition fails.
        report["wire"] = self.events
        default, protected = "Resident: Анна", "Resident: Пётр"
        green.check("both_forms_default_to_recruit", all(
            default in _labels(state) for state in (fresh_red, fresh_green)))
        form_events = [event for event in self.events if event["event"] == "form"]
        green.check("both_forms_offer_same_two_uuids", len(form_events) == 2 and
                    len({event["connection"] for event in form_events}) == 2 and all(
                        [option["id"] for option in event["options"]] == [RECRUIT, PROTECTED]
                        for event in form_events))
        green.call("minecraft_click_screen_button", {**_screen_args(fresh_green), "button_label": default})
        green.wait(lambda s: protected in _labels(s), "protected_uuid_selected", timeout_seconds=12)

        def roster() -> dict[str, str]:
            return {row["entity_uuid"]: str((row.get("received_metadata") or {}).get("2", {}).get("value"))
                    for row in _villagers(green) if row.get("entity_uuid") in (RECRUIT, PROTECTED)}

        report["before"] = roster()
        report["game_tick_before"] = self.command("time query gametime", "The time is ")
        with self.log.open() as stream:
            stream.seek(0, 2)
            report["sprints"] = []
            for ticks in (40, 80, 160, 320):
                report["sprints"].append(item_merge._sprint(self.server, self.log, ticks, 22.0))
                report["after"] = roster()
                if "строитель" in report["after"].get(RECRUIT, ""):
                    break
            report["planner"] = [line.rstrip() for line in stream if (
                "settlement planner:" in line or
                ("settlement resident:" in line and (RECRUIT in line or PROTECTED in line)))]
        report["game_tick_after"] = self.command("time query gametime", "The time is ")
        green.check("same_recruit_now_builder_and_cartographer_unchanged",
                    "строитель" in report["after"].get(RECRUIT, "") and
                    "картограф" in report["after"].get(PROTECTED, ""))
        # Both real clients still hold their original form; neither resends the menu command.
        for side, probe, uid in (("control", red, RECRUIT), ("protected", green, PROTECTED)):
            reply = " ".join(_body(_press(probe, "New order")).split())
            report[side] = {"reply": reply, "raw_material_refused": MISSING_LEATHER in reply}
            clicks = [event for event in self.events if event["event"] == "submit"]
            green.check(f"{side}_wire_uuid_and_auto", bool(clicks) and
                        clicks[-1]["payload"].get("worker") == uid and
                        clicks[-1]["payload"].get("auto") == 1 and
                        clicks[-1]["payload"].get("count") == 8 and
                        clicks[-1]["payload"].get("r", "").endswith(":saddle"))
        green.check("original_raw_material_refused_control_is_busy",
                    not report["control"]["raw_material_refused"] and BUSY in report["control"]["reply"])
        green.check("raw_material_refused", report["protected"]["raw_material_refused"])
