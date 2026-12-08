import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from tools.harness import ledger, profiles, regressions


class RealClientRefTests(unittest.TestCase):
    def test_battle_ref_requires_late_capture_and_same_frame_shield_proof(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "krasnokamen"
            binary.write_bytes(b"server")
            env = {"KRASNOKAMEN_SERVER_BINARY": str(binary), "KRASNOKAMEN_CLIENT_BINARY": "/recorder",
                   "KRASNOKAMEN_BATTLE_RECORDER_DATA": "/data", "KRASNOKAMEN_BATTLE_WORLD": "/world",
                   "KRASNOKAMEN_BATTLE_PACK_ROOT": "/pack", "KRASNOKAMEN_BATTLE_HIT_COUNTER": "/counter"}
            ctx = profiles.ProfileContext(root, client="java", platform="neoforge", scenario_id="java-battle-end-camera")
            with patch.dict(os.environ, env), patch.object(profiles, "_run_command"):
                (root / "java-battle.json").write_text(json.dumps({"functional_passed": True, "checks": {}}))
                with self.assertRaisesRegex(AssertionError, "late_camera_capture"):
                    profiles.run_java_battle(ctx)
                (root / "java-battle.json").write_text(json.dumps({"functional_passed": True, "checks": {"late_camera_capture": True}}))
                with self.assertRaisesRegex(RuntimeError, "missing same-frame raised shield proof"):
                    profiles.run_java_battle(ctx)
                (root / "java-battle.json").write_text(json.dumps({"functional_passed": True, "checks": {
                    "late_camera_capture": True, "raised_shield_in_frame": True,
                }}))
                self.assertTrue(profiles.run_java_battle(ctx)["checks"]["raised_shield_in_frame"])

    def test_failed_battle_driver_reports_only_named_camera_or_setup_assertions(self):
        from tools.harness import __main__ as harness, preflight
        from tools.harness.runtime import ChildExited

        scenario = "java-battle-end-camera"
        assertion = "server_alive_before_capture"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "krasnokamen"
            binary.write_bytes(b"server")
            env = {"KRASNOKAMEN_SERVER_BINARY": str(binary), "KRASNOKAMEN_CLIENT_BINARY": "/recorder",
                   "KRASNOKAMEN_BATTLE_RECORDER_DATA": "/data", "KRASNOKAMEN_BATTLE_WORLD": "/world",
                   "KRASNOKAMEN_BATTLE_PACK_ROOT": "/pack", "KRASNOKAMEN_BATTLE_HIT_COUNTER": "/counter"}
            error = ChildExited("battle driver exited 1", 1, root / "java-battle-driver.log")
            with patch.dict(os.environ, env), patch.object(preflight, "check", return_value=set()), \
                    patch.object(profiles, "_run_command", side_effect=error), \
                    patch.object(harness, "_new_artifact_dir", return_value=root):
                for report, expected in (
                    ({"functional_passed": False,
                      "error": f"RuntimeError: {scenario} assertion failed: {assertion}"}, assertion),
                    ({"functional_passed": False, "checks": {"pre_capture_setup": False},
                      "error": f"RuntimeError: {scenario} assertion failed: pre_capture_setup (PovRed died before capture)"},
                     "pre_capture_setup"),
                    ({"functional_passed": False, "checks": {"raised_shield_in_frame": False},
                      "error": "RuntimeError: raised_shield_in_frame: selected guard guard-uuid is not live, "
                               "clear and blocking in raised-shield-poses.png: {}"}, "raised_shield_in_frame"),
                    ({"functional_passed": False, "checks": {"raised_shield_in_frame": False},
                      "error": "RuntimeError: raised_shield_in_frame: no same-frame witness for raised-shield-poses.png"},
                     None),
                    ({"functional_passed": False, "checks": {"pre_capture_setup": False},
                      "error": "RuntimeError: client left Play"}, None),
                    ({"functional_passed": True, "checks": {"late_camera_capture": True}}, None),
                    ({"functional_passed": False, "error": "RuntimeError: client left Play"}, None),
                ):
                    with self.subTest(report=report):
                        (root / "java-battle.json").write_text(json.dumps(report))
                        self.assertEqual(harness.cmd_run(["scenario", scenario, "--platform", "neoforge"]), 1)
                        receipt = json.loads((root / "result.json").read_text())
                        self.assertEqual(receipt["status"], "failed")
                        self.assertEqual(receipt["details"]["failure"]["exit_code"], 1)
                        self.assertEqual(ledger._scenario_assertion_failed(receipt, scenario), expected)
                        ref = f"harness:java-battle-functional:{scenario}"
                        self.assertEqual(
                            ledger._client_ref_states(receipt, [ref], {ref: "raised_shield_in_frame"})[ref],
                            ledger.RED if expected == "raised_shield_in_frame" else None,
                        )

    def test_mixed_version_observer_detects_overwritten_or_deleted_classes(self):
        from tools.harness.loader_mixed_version import class_hashes

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "Unchanged.class").write_bytes(b"same")
            versioned = root / "ClientVersionApi.class"
            versioned.write_bytes(b"26.3")
            before = class_hashes(root)
            versioned.write_bytes(b"26.1.2")
            self.assertNotEqual(before, class_hashes(root))
            versioned.unlink()
            self.assertNotEqual(before, class_hashes(root))

    def test_mixed_version_ref_runs_with_canonical_cache_and_reports_assertion(self):
        import json

        ref = "harness:loader-live:loader-fabric-mixed-version-build"
        _, profile, scenario = ref.split(":")
        # Assertion values and failure text from the two runs in receipts/MiscScenes/LEDGER.md.
        overlap_error = "mixed-version Loader build overlap failed: ['first_classes_preserved']"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            tree, artifacts, loader, gradle = (root / name for name in ("tree", "run", "loader", "gradle"))
            for path in (tree / "data/vanilla", tree / "data/vanilla-steps", artifacts, loader, gradle):
                path.mkdir(parents=True)
            (tree / "data/vanilla/version.json").write_text('{"id":"26.3"}')
            (loader / "gradle.properties").write_text("minecraftVersion=26.3\n")
            (loader / "gradlew").touch()
            jar = gradle / "caches/fabric-loom/26.3/minecraft-client.jar"
            jar.parent.mkdir(parents=True)
            jar.touch()
            binary = root / "pin" / "krasnokamen"
            server_hash = "server-binary-digest"
            ctx = profiles.ProfileContext(artifacts)
            ctx.client_evidence["regressions_server"] = {"sha256": server_hash}
            child = root / "child"
            child.mkdir()

            def run_child(argv, ctx, name, *, env, cwd):
                self.assertEqual(cwd, tree)
                self.assertEqual(env["KRASNOKAMEN_CLIENT_JAR"], str(jar))
                self.assertEqual(argv[argv.index("--server-bin") + 1], str(binary))
                self.assertIn(scenario, argv)
                (ctx.artifact_dir / name).write_text(f"[harness] artifact={child}\n")

            env = {"GRADLE_USER_HOME": str(gradle), "KRASNOKAMEN_VANILLA_DATA_ROOT": str(tree / "data")}
            fingerprint = {"head": "candidate", "dirty": False, "sha256": "candidate"}
            with patch.dict(os.environ, env, clear=True), patch.object(ledger, "sibling_root", return_value=loader), \
                    patch.object(ledger, "tree_fingerprint", return_value=fingerprint), \
                    patch.object(ledger, "_register_server"), \
                    patch.object(regressions, "_release_server", return_value=binary), \
                    patch.object(profiles, "_run_command", side_effect=run_child) as launch:
                for status, assertion, error, phase, expected in (
                    ("passed", True, None, None, ledger.GREEN),
                    ("failed", False, overlap_error, "unknown", ledger.RED),
                    ("failed", False, "client disconnected during capture", "unknown", ledger.UNRUNNABLE),
                    ("failed", False, overlap_error, "client_start", ledger.UNRUNNABLE),
                ):
                    with self.subTest(status=status, error=error, phase=phase):
                        details = {"named_scenario": {"id": scenario}, "server_binary_sha256": server_hash}
                        if phase:
                            details["failure"] = {"phase": phase}
                        (child / "result.json").write_text(json.dumps(
                            {"profile": profile, "status": status, "error": error, "details": details}))
                        (child / "mixed-version.json").write_text(json.dumps({
                            "passed": assertion,
                            "assertions": {"first_stays_in_play": True, "first_classes_preserved": assertion,
                                           "second_classes_present": True},
                        }))
                        launch.reset_mock()
                        result = ledger.run_refs(ctx, [ref], tree, client=True)[ref]
                        self.assertEqual(result["state"], expected, result)
                        launch.assert_called_once()
                        self.assertEqual(result.get("assertion"),
                                         {"name": "first_classes_preserved"} if expected == ledger.RED else None)
