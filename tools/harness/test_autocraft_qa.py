"""Autocraft QA readback parsing (the server's exact `job`/`carry`/`building list` text)."""
from __future__ import annotations

import json
import os
import sys
import tomllib
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Lock
from types import SimpleNamespace
from unittest.mock import Mock, patch

from .backends import autocraft_qa, autocraft_race
from .backends.probe_steps import ProbeSteps
from .backends.autocraft_log_fence import LogFence
from .profiles import ProfileContext


class AutocraftFixtureTests(unittest.TestCase):
    def test_external_artifact_root_keeps_world_and_plugins_in_the_run(self) -> None:
        class LaunchIntercepted(Exception):
            pass

        env = {"KRASNOKAMEN_SERVER_BINARY": sys.executable,
               "KRASNOKAMEN_AUTOCRAFT_RACE_DIAGNOSTIC": "0",
               "KRASNOKAMEN_AUTOCRAFT_FIXTURE_REVERSAL": "0"}
        with TemporaryDirectory(prefix='autocraft "external" ') as directory:
            artifact = Path(directory)
            context = ProfileContext(artifact, client="native")
            with patch.dict(os.environ, env), patch.object(
                    autocraft_qa.runtime, "start_server", side_effect=LaunchIntercepted):
                try:
                    with self.assertRaises(LaunchIntercepted):
                        autocraft_qa.run(context)
                except ValueError as error:
                    self.fail(f"external artifact cannot reach server launch: {error}")
            config = tomllib.loads((artifact / "autocraft-qa.toml").read_text())
            self.assertEqual(Path(config["data"]["world_dir"]), artifact / "world")
            self.assertEqual(Path(config["plugins"]["directory"]), artifact / "plugins")

    def test_pad_waits_for_an_interior_chunk_and_names_a_floor_refusal(self) -> None:
        for refuse_floor in (False, True):
            with self.subTest(refuse_floor=refuse_floor), TemporaryDirectory() as directory:
                loaded = False
                floor = "minecraft:air"
                chat = ["Successfully filled 6561 block(s)"]  # stale response

                def call_tool(name, args):
                    nonlocal loaded, floor
                    if name == "minecraft_observe":
                        return {"in_play": True, "state_version": int(loaded), "recent_chat": list(chat)}
                    if name == "minecraft_read_block":
                        if not loaded and (args["x"] // 16, args["z"] // 16) == (11, -29):
                            raise RuntimeError("client chunk is not loaded at 176, 76, -464")
                        return {"block_id": floor}
                    if name == "minecraft_wait_for_state_change":
                        loaded = True
                        return {}
                    if name == "minecraft_send_chat":
                        message = args["message"]
                        if not args["command"]:
                            chat.insert(0, message)
                        elif not loaded or (refuse_floor and message.endswith("minecraft:grass_block")):
                            chat.insert(0, "Position is not loaded")
                        elif message.endswith("minecraft:air"):
                            chat.insert(0, "No blocks were changed")
                        else:
                            if message.endswith("minecraft:grass_block"):
                                floor = "minecraft:grass_block"
                            chat.insert(0, "Successfully filled 6561 block(s)")
                        return {}
                    if name == "minecraft_wait_for_block_state":
                        return {"block_id": floor}
                    self.fail(f"unexpected MCP call: {name}")

                probe = ProbeSteps(SimpleNamespace(call_tool=call_tool), Path(directory), 1.0, "pad")
                if refuse_floor:
                    with self.assertRaisesRegex(
                            RuntimeError, r"pad fill refused .*minecraft:grass_block.*Position is not loaded"):
                        autocraft_qa._prepare_pad(probe, 192, 77, -448)
                    self.assertEqual(floor, "minecraft:air")
                else:
                    autocraft_qa._prepare_pad(probe, 192, 77, -448)
                    self.assertEqual(floor, "minecraft:grass_block")

    def _check_delivery_storage(self, bread: tuple[int, int], founding_hay: int = 0) -> None:
        origin = (192, 77, -448)
        input_chest = (198, 77, -442)
        founding = (193, 77, -448)
        slots = {
            pos: {0: {"item_id": "minecraft:bread", "count": amount}} if amount else {}
            for pos, amount in zip((input_chest, founding), bread)
        }
        if founding_hay:
            slots[founding][1] = {"item_id": "minecraft:hay_block", "count": founding_hay}

        def call_tool(name: str, args: dict) -> dict:
            self.assertEqual(name, "minecraft_scan_blocks")
            return {"blocks": [{"block_id": "minecraft:chest", "x": x, "y": y, "z": z}
                               for x, y, z in (input_chest, founding)
                               if all(args[f"min_{axis}"] <= value <= args[f"max_{axis}"]
                                      for axis, value in zip("xyz", (x, y, z)))]}

        with TemporaryDirectory() as directory, patch.object(
                autocraft_qa, "_open_chest", side_effect=lambda _probe, pos: slots[pos]):
            probe = ProbeSteps(SimpleNamespace(call_tool=call_tool), Path(directory), 1.0, "output-storage")
            autocraft_qa._assert_output_storage(probe, {"origin": origin}, input_chest)

    def test_delivered_bread_can_be_in_the_founding_chest(self) -> None:
        # The stopped real-client run held exactly eight bread in the starter chest.
        for bread in ((0, 8), (3, 5), (8, 0)):
            with self.subTest(bread=bread):
                try:
                    self._check_delivery_storage(bread)
                except RuntimeError as error:
                    self.fail(str(error))

    def test_delivered_bread_and_hay_are_counted_across_both_chests(self) -> None:
        for bread in ((8, 1), (0, 7)):
            with self.subTest(bread=bread), self.assertRaisesRegex(RuntimeError, "storage_holds_exact_output"):
                self._check_delivery_storage(bread)
        with self.assertRaisesRegex(RuntimeError, "storage_hay_consumed_once"):
            self._check_delivery_storage((8, 0), founding_hay=1)

    def _check_aliased_storage(self, bread: int) -> None:
        # Same physical chest resolved as both certified input and founding
        # storage (recorded positions from the ordinary retained runs):
        # it must be counted once, mirroring storage_points dedup, so 4 bread
        # is a shortage and 8 bread is exact -- never 4+4 or 8+8.
        origin = (192, 77, -448)
        input_chest = (198, 77, -442)
        slots = {input_chest: {0: {"item_id": "minecraft:bread", "count": bread}} if bread else {}}
        with TemporaryDirectory() as directory, patch.object(
                autocraft_qa, "_open_chest", side_effect=lambda _probe, pos: slots[pos]), patch.object(
                autocraft_qa, "_founding_storage", return_value=input_chest):
            probe = ProbeSteps(SimpleNamespace(call_tool=lambda *a, **k: {}), Path(directory), 1.0, "aliased-storage")
            autocraft_qa._assert_output_storage(probe, {"origin": origin}, input_chest)

    def test_aliased_storage_counts_same_chest_once(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "storage_holds_exact_output"):
            self._check_aliased_storage(4)
        try:
            self._check_aliased_storage(8)
        except RuntimeError as error:
            self.fail(str(error))


class AutocraftReadbackTests(unittest.TestCase):
    def test_job_readback_reports_gate_and_receipts(self) -> None:
        receipt = {"job": "ui-1-1", "sequence": 1, "recipe": "krasnokamen-settlements:open_hay",
                   "recipe_revision": "1", "inputs": [], "outputs": [], "tool_wear": []}
        line = json.dumps({"after": None, "cancelled": False, "count": 3, "done": 1,
                           "id": "ui-1-1", "next_due": 90, "order": "ui-1", "paused": None,
                           "receipts": [receipt], "recipe": "krasnokamen-settlements:open_hay",
                           "recipe_revision": "1", "worker": "w"}, separators=(",", ":"))
        state = autocraft_qa.job_state(line)
        self.assertEqual((state["done"], state["receipts"], state["order"], state["after"]),
                         (1, 1, "ui-1", None))
        self.assertEqual(state["worker"], "w")
        # The readback needle for the product never matches its dependency.
        self.assertNotIn('"id":"ui-1"', line)

    def test_carry_readback_sums_slots_and_skips_empty(self) -> None:
        bread = {"item": "minecraft:bread", "stack": {"count": 5, "item_id": 1}}
        more = {"item": "minecraft:bread", "stack": {"count": 3, "item_id": 1}}
        wheat = {"item": "minecraft:wheat", "stack": {"count": 3, "item_id": 2}}
        line = json.dumps({"fence": {}, "slots": [bread, None, more, wheat, None, None, None, None],
                           "tick": 9, "worker": "w"})
        self.assertEqual(autocraft_qa.carry_counts(line),
                         {"minecraft:bread": 8, "minecraft:wheat": 3})

    def test_building_list_yields_full_ids(self) -> None:
        line = ("Buildings: #4294967297 storage level 1 [1, 2, 3]-[5, 6, 7], "
                "#4294967298 cartographer level 1 [0, 2, 3]-[4, 6, 7].")
        self.assertEqual(autocraft_qa.building_id([line], "cartographer"), 4294967298)
        self.assertEqual(autocraft_qa.building_id([line], "storage"), 4294967297)
        self.assertIsNone(autocraft_qa.building_id([line], "mason"))

    def test_readback_answer_is_the_oldest_match_newer_than_the_marker(self) -> None:
        # Exact newest-first order seen live on the first command after a
        # reconnect: the answer landed after the marker echo, and an older
        # stale answer sits below the marker.
        lines = ['{"id":"ui-1","done":1}',
                 '{"id":"ui-1","done":2}',
                 "<AutoCraftQA> autocraft-qa f8602a55",
                 "Settlements / Поселения: /settlement guide",
                 '{"id":"ui-1","done":0}']
        self.assertEqual(autocraft_qa.answer_after_marker(lines, "f8602a55", '"id":"ui-1"'), lines[1])
        self.assertIsNone(autocraft_qa.answer_after_marker(lines[2:], "f8602a55", '"id":"ui-1"'))
        self.assertIsNone(autocraft_qa.answer_after_marker(lines[:2], "f8602a55", '"id":"ui-1"'))

    def test_flat_undoes_dialog_wrapping(self) -> None:
        self.assertEqual(autocraft_qa._flat("Refused: missing 24\nminecraft:leather:  not"),
                         "Refused: missing 24 minecraft:leather: not")

    def test_admitted_worker_matches_its_form_not_an_earlier_refused_form(self) -> None:
        saddle = {"ui_nodes": [{"id": "dialog/input/worker", "label": "Resident: Ольга"}]}
        bread = {"ui_nodes": [{"id": "dialog/input/worker", "label": "Resident: Павел"}]}
        # Street work finished between forms; neither refusal reserved a worker.
        tags = {"former-builder": "Павел · безработный · работа",
                "cartographer": "Ольга · картограф · работа"}
        self.assertTrue(autocraft_qa.worker_matches_form(bread, "former-builder", tags))
        self.assertFalse(autocraft_qa.worker_matches_form(saddle, "former-builder", tags))
        self.assertFalse(autocraft_qa.worker_matches_form(bread, "cartographer", tags))
        self.assertFalse(autocraft_qa.worker_matches_form(bread, "not-a-resident", tags))

    def test_same_named_residents_do_not_make_the_admitted_uuid_ambiguous(self) -> None:
        form = {"ui_nodes": [{"id": "dialog/input/worker", "label": "Resident: Павел"}]}
        tags = {"one": "Павел · безработный · работа", "two": "Павел · картограф · работа"}
        self.assertTrue(autocraft_qa.worker_matches_form(form, "two", tags))

    def test_standard_saddle_uses_trained_cartographer_over_default_recruit(self) -> None:
        def form(name: str) -> dict:
            return {"in_play": True, "screen": {"title": "New production order",
                                                 "class": autocraft_qa.DIALOG},
                    "ui_nodes": [{"id": "dialog/input/worker", "label": f"Resident: {name}"}]}

        mcp = Mock(token="")
        mcp.call_tool.side_effect = [None, form("Пётр")]
        with TemporaryDirectory() as directory:
            with ProbeSteps(mcp, Path(directory), 1.0, "standard-saddle") as probe:
                selected = autocraft_qa._select_order_worker(probe, form("Анна"), "Пётр", "saddle")
                self.assertTrue(autocraft_qa.worker_matches_form(
                    selected, autocraft_race.PROTECTED, {autocraft_race.PROTECTED: "Пётр · картограф · работа"}))
                mcp.call_tool.assert_any_call("minecraft_click_screen_button", {
                    "expected_screen_class": autocraft_qa.DIALOG,
                    "expected_title": "New production order", "button_label": "Resident: Анна",
                })

    def test_standard_saddle_protection_is_role_level_and_uuid_not_activity_or_name(self) -> None:
        def row(uid: str, tag: str, level: int) -> dict:
            return {"entity_uuid": uid, "received_metadata": {
                "2": {"value": tag}, "19": {"value": [2, 3, level]},
            }}

        uid = autocraft_race.PROTECTED
        before = autocraft_qa._protected_cartographer([row(uid, "Пётр · картограф · прогулка", 2)])
        self.assertEqual(before, {"uuid": uid, "name": "Пётр", "profession": "картограф",
                                  "villager_data": [2, 3, 2]})
        self.assertEqual(autocraft_qa._protected_cartographer([row(uid, "Пётр · картограф · работа", 2)]),
                         before)
        for wrong in (row(uid, "Пётр · картограф · работа", 1),
                      row(uid, "Пётр · строитель · работа", 2),
                      row(autocraft_race.RECRUIT, "Пётр · картограф · работа", 2)):
            self.assertIsNone(autocraft_qa._protected_cartographer([wrong]))


class AutocraftOrderingFenceTests(unittest.TestCase):
    def test_fence_ignores_old_line_and_reads_fragmented_new_event(self) -> None:
        with TemporaryDirectory() as directory:
            log = Path(directory) / "server.log"
            log.write_text("assignment stale\n")
            with LogFence(log) as fence:
                with log.open("a") as stream:
                    stream.write("assignment new")
                    stream.flush()
                    stream.write(" complete\n")
                    stream.flush()
                self.assertEqual(fence.wait("assignment", 1.0), "assignment new complete")

    def test_input_failure_is_reported_instead_of_waiting_for_arm(self) -> None:
        with TemporaryDirectory() as directory:
            log = Path(directory) / "server.log"
            log.touch()
            with LogFence(log) as fence:
                with log.open("a") as stream:
                    stream.write("autocraft ordering: input error: FIFO EOF before UUID\n")
                with self.assertRaisesRegex(RuntimeError, "FIFO EOF before UUID"):
                    fence.wait("armed", 1.0, failure="autocraft ordering: input error:")


class AutocraftStartupEvidenceTests(unittest.TestCase):
    def test_wire_handshake_distinguishes_status_from_login(self) -> None:
        prefix = b"\x89\x06\x09127.0.0.1\x95\x2a"  # protocol 777 and port 38186
        self.assertEqual(autocraft_race._handshake_intention(prefix + b"\x01"), 1)
        self.assertEqual(autocraft_race._handshake_intention(prefix + b"\x02"), 2)

    def test_startup_wire_receipt_survives_probe_redaction(self) -> None:
        with TemporaryDirectory() as directory:
            artifact = Path(directory)
            startup = {
                1: {"username": "AutoCraftQA", "initial_teleport_ack_seen": True},
                2: {"username": "AutoCraftControl", "initial_teleport_ack_seen": False},
            }
            with ProbeSteps(None, artifact, 1.0, "startup") as probe:
                probe.report["startup_wire"] = autocraft_race._startup_wire_receipt(startup, "AutoCraftQA")
            receipt = json.loads((artifact / "scenario.json").read_text())
            self.assertEqual(receipt["startup_wire"], [
                {"connection": 1, "username": "AutoCraftQA", "initial_teleport_ack_seen": True},
            ])

    def test_presentation_timeout_preserves_last_window_frame_and_empty_terrain(self) -> None:
        mcp = Mock(token="")
        mcp.call_tool.side_effect = [
            {"in_play": False, "state_version": 26448},
            {
                "in_play": False,
                "loading_readiness": {
                    "phase": "play", "world_ready": True, "spawn_meshes_ready": True,
                    "spawn_meshes_presented": False,
                },
                "render": {
                    "render_target": "actual_window_scene_target", "offscreen_only": False,
                    "gpu_failed": False, "frame_id": "184", "present_requested_frame_id": "184",
                    "gpu_completed_frame_id": "184", "scene_revision": "0", "resident_chunks": 0,
                },
            },
        ]
        race = autocraft_race.RaceWitness.__new__(autocraft_race.RaceWitness)
        race.startup = {}
        race.proxy = SimpleNamespace(lock=Lock(), errors=[])
        with TemporaryDirectory() as directory:
            artifact = Path(directory)
            with self.assertRaisesRegex(RuntimeError, "failed to reach interactive Play: spawn_meshes_presented;"):
                with ProbeSteps(mcp, artifact, 1.0, "startup") as probe:
                    race.wait_for_play(probe, "AutoCraftQA", 0)
            failure = json.loads((artifact / "scenario.json").read_text())["play_readiness_failure"]
        self.assertEqual(failure["failed_at_observation"], ["spawn_meshes_presented"])
        self.assertEqual(failure["last_render"]["render_target"], "actual_window_scene_target")
        self.assertFalse(failure["last_render"]["offscreen_only"])
        self.assertEqual(failure["last_render"]["gpu_completed_frame_id"], "184")
        self.assertEqual(failure["last_render"]["resident_chunks"], 0)

    def test_launch_evidence_retains_content_overrides_without_unrelated_environment(self) -> None:
        with TemporaryDirectory() as directory:
            proc = Path(directory)
            (proc / "environ").write_bytes(
                b"XDG_DATA_HOME=/private/xdg\0"
                b"KRASNOKAMEN_CLIENT_RESOURCE_PACKS=/override\0"
                b"VK_ICD_FILENAMES=\0"
                b"KRASNOKAMEN_CLIENT_MCP_TOKEN=private\0"
            )
            self.assertEqual(autocraft_race.client_launch_environment(proc), {
                "XDG_DATA_HOME": "/private/xdg",
                "KRASNOKAMEN_CLIENT_RESOURCE_PACKS": "/override",
                "VK_ICD_FILENAMES": "",
            })

    def test_content_stall_sample_reads_bootstrap_not_render_thread(self) -> None:
        with TemporaryDirectory() as directory:
            proc = Path(directory)
            for tid, name, wait in (("21", "native-client", "futex_wait"),
                                    ("22", "session-bootstr", "io_schedule")):
                task = proc / "task" / tid
                task.mkdir(parents=True)
                (task / "comm").write_text(name + "\n")
                (task / "wchan").write_text(wait + "\n")
                (task / "schedstat").write_text("800 200 4\n")
                (task / "io").write_text("read_bytes: 4096\n")
            self.assertEqual(autocraft_race.content_bootstrap_sample(proc), {
                "tid": 22, "wchan": "io_schedule", "schedstat": "800 200 4", "io": "read_bytes: 4096",
            })


if __name__ == "__main__":
    unittest.main()
