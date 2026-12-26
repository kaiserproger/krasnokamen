#!/usr/bin/env python3
"""Fail-closed receipts and real process lifecycle checks for the harness.

Run with: python3 -m unittest tools.harness.test_harness
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import select
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from . import __main__ as cli
from . import profiles, runtime


class ProcessStopTests(unittest.TestCase):
    def test_server_restart_can_wait_for_the_production_stop_deadline(self) -> None:
        process = mock.Mock(pid=123, returncode=0)
        process.poll.return_value = None
        with mock.patch.object(runtime.os, "killpg") as kill:
            runtime.stop_process(process, interrupt=True, timeout_seconds=90.0)
        kill.assert_called_once_with(123, signal.SIGINT)
        process.wait.assert_called_once_with(timeout=90.0)

    def test_server_stop_deadline_still_kills_a_process_that_does_not_exit(self) -> None:
        process = mock.Mock(pid=123)
        process.poll.return_value = None
        process.wait.side_effect = [subprocess.TimeoutExpired("server", 90.0), -9]
        with mock.patch.object(runtime.os, "killpg") as kill:
            runtime.stop_process(process, interrupt=True, timeout_seconds=90.0)
        self.assertEqual(kill.call_args_list, [
            mock.call(123, signal.SIGINT), mock.call(123, signal.SIGKILL),
        ])
        self.assertEqual(process.wait.call_args_list, [
            mock.call(timeout=90.0), mock.call(timeout=5),
        ])

    def test_server_process_stops_with_the_budget_beyond_its_shutdown_path(self) -> None:
        # A server kicks every connection, drains the connection tasks (10 s per
        # join) and then runs the final checkpoint and journal flush. A stop that
        # SIGKILLs earlier turns the gate's clean stop into a crash restart.
        self.assertGreater(runtime.SERVER_STOP_TIMEOUT_SECONDS, runtime.SERVER_DRAIN_SECONDS)
        self.assertGreaterEqual(
            runtime.SERVER_STOP_TIMEOUT_SECONDS,
            runtime.SERVER_DRAIN_SECONDS + runtime.SERVER_CHECKPOINT_SECONDS,
        )
        process = mock.Mock(pid=123, returncode=0)
        process.poll.return_value = None
        with mock.patch.object(runtime.subprocess, "Popen", return_value=process):
            server = runtime.start_server(["krasnokamen"])
        self.assertEqual(runtime.stop_budget(server), runtime.SERVER_STOP_TIMEOUT_SECONDS)
        with mock.patch.object(runtime.os, "killpg") as kill:
            runtime.stop_process(server)
        kill.assert_called_once_with(123, signal.SIGTERM)
        process.wait.assert_called_once_with(timeout=runtime.SERVER_STOP_TIMEOUT_SECONDS)

class ClientSettingsTests(unittest.TestCase):
    def test_invalid_username_rejected(self) -> None:
        with mock.patch.dict(os.environ, {
            "KRASNOKAMEN_CLIENT_MCP_TOKEN": "t",
            "KRASNOKAMEN_CLIENT_MCP_USERNAME": "bad-name!",
        }):
            with self.assertRaises(RuntimeError):
                cli.resolve_client_settings(None)

    def test_missing_token_rejected(self) -> None:
        env = {key: value for key, value in os.environ.items()
               if key != "KRASNOKAMEN_CLIENT_MCP_TOKEN"}
        with mock.patch.dict(os.environ, env, clear=True):
            with self.assertRaises(RuntimeError):
                cli.resolve_client_settings(None)

    def test_unknown_platform_rejected(self) -> None:
        with mock.patch.dict(os.environ, {"KRASNOKAMEN_CLIENT_MCP_TOKEN": "t"}):
            with self.assertRaises(ValueError):
                cli.resolve_client_settings("quilt")

class FailedScenarioReceiptTests(unittest.TestCase):
    def test_a_failed_scenario_keeps_its_own_assertions(self) -> None:
        # The ledger reads a client row's red control from details.scenario…assertions, so a failed
        # entities scenario has to attach the report ProbeSteps wrote before it raised.
        from .backends.client_probes import failure_scenario

        with tempfile.TemporaryDirectory(prefix="probe-") as directory:
            artifact = Path(directory)
            (artifact / "native-v2-input-menus").mkdir()
            (artifact / "native-v2-input-menus" / "scenario.json").write_text(json.dumps({
                "id": "native-v2-input-menus", "passed": False,
                "assertions": {"survival_number_1_moves_hovered": False},
            }))
            receipt = failure_scenario(artifact, "native-v2-input-menus",
                                       RuntimeError("native-v2-input-menus assertion failed: survival_number_1_moves_hovered"))
            self.assertIsNotNone(receipt)
            self.assertEqual(receipt["scenario"]["assertions"]["survival_number_1_moves_hovered"], False)
            self.assertIn("assertion failed", receipt["error"])

    def test_a_scenario_without_a_report_attaches_nothing(self) -> None:
        from .backends.client_probes import failure_scenario

        with tempfile.TemporaryDirectory(prefix="probe-") as directory:
            self.assertIsNone(failure_scenario(Path(directory), "native-v2-input-menus", RuntimeError("x")))
            self.assertIsNone(failure_scenario(Path(directory), None, RuntimeError("x")))


class NativeLaunchEnvironmentTests(unittest.TestCase):
    def test_a_launch_never_inherits_the_data_roots_managed_settings(self) -> None:
        # The client reads client-settings.json back on every start, so an inherited
        # file silently changes what a physical key does (a client unit test saving a
        # hotbar_2 rebinding rewrote the operator's file and did exactly that).
        from .backends.native_client import launch_environment

        with tempfile.TemporaryDirectory(prefix="native-env-") as directory:
            run = Path(directory)
            env = launch_environment(
                {"KRASNOKAMEN_CLIENT_DATA_DIR": "/content", "SOLARIS_CLIENT_SETTINGS":
                 "/home/owner/client-settings.json", "DISPLAY": ":0", "WAYLAND_DISPLAY": "owner",
                 "WAYLAND_SOCKET": "10", "XAUTHORITY": "owner-cookie"},
                windowed=False, display=None, run_dir=run)
            self.assertEqual(env.get("SOLARIS_CLIENT_SETTINGS"),
                             str(run / "client-settings.json"))
            self.assertFalse({"DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XAUTHORITY"} & env.keys())

    def test_a_prepared_settings_file_is_passed_explicitly(self) -> None:
        from .backends.native_client import launch_environment

        env = launch_environment({}, windowed=False, display=None, run_dir=Path("/run"),
                                 settings=Path("/prepared/settings.json"))
        self.assertEqual(env["SOLARIS_CLIENT_SETTINGS"], "/prepared/settings.json")

    def test_the_operator_environment_never_names_a_run_settings_file(self) -> None:
        # An operator's `SOLARIS_CLIENT_SETTINGS` must not override the run's
        # own settings file: only the explicit `settings` argument may name one.
        from .backends.native_client import launch_environment

        env = launch_environment(
            {"SOLARIS_CLIENT_SETTINGS": "/home/owner/client-settings.json"},
            windowed=False, display=None, run_dir=Path("/run"))
        self.assertEqual(env["SOLARIS_CLIENT_SETTINGS"], "/run/client-settings.json")

    def test_inherited_solaris_client_overrides_never_reach_the_run(self) -> None:
        # The client keeps explicit SOLARIS_CLIENT_* content roots over --data-dir/default XDG;
        # an operator's values must not redirect the selected content template or private root.
        from .backends.native_client import launch_environment

        base = {f"SOLARIS_CLIENT_{suffix}": f"/operator/{suffix}"
                for suffix in ("ROOT", "DATA_DIR", "RESOURCE_ROOT", "ASSET_ROOT", "ASSET_INDEX",
                               "COLLISION_SHAPES", "RESOURCE_PACKS", "LOADER_PERMISSIONS", "HIZ")}
        env = launch_environment(base, windowed=False, display=None, run_dir=Path("/run"))
        self.assertEqual({key: value for key, value in env.items()
                          if key.startswith("SOLARIS_CLIENT_")},
                         {"SOLARIS_CLIENT_SETTINGS": "/run/client-settings.json"})

        env = launch_environment(
            base, windowed=False, display=None, run_dir=Path("/run"),
            resource_packs="/run/head-pack", loader_permissions="load_assets")
        self.assertEqual({key: value for key, value in env.items()
                          if key.startswith("SOLARIS_CLIENT_")},
                         {"SOLARIS_CLIENT_SETTINGS": "/run/client-settings.json",
                          "SOLARIS_CLIENT_RESOURCE_PACKS": "/run/head-pack",
                          "SOLARIS_CLIENT_LOADER_PERMISSIONS": "load_assets"})

    def test_a_windowed_launch_binds_the_run_display(self) -> None:
        from .backends.native_client import launch_environment

        self.enterContext(runtime._client_authority(":99", bytes(16)))
        env = launch_environment({"WAYLAND_DISPLAY": "wayland-0"}, windowed=True,
                                 display=":99", run_dir=Path("/run"))
        self.assertEqual(env["DISPLAY"], ":99")
        self.assertNotIn("WAYLAND_DISPLAY", env)

    def test_a_windowed_launch_requires_a_display(self) -> None:
        from .backends.native_client import launch_environment

        with self.assertRaises(ValueError):
            launch_environment({}, windowed=True, display=None, run_dir=Path("/run"))


class NativeStartupDiagnosticTests(unittest.TestCase):
    def test_renderer_exit_exposes_only_allowlisted_facts(self) -> None:
        from .backends import native_client

        # Recorded private Weston stderr plus a value that must not be replayed.
        dri3_line = "MESA: info: vulkan: No DRI3 support detected - required for presentation\n"
        surface = (
            "WARNING: radv is not a conformant Vulkan implementation, testing use only.\n"
            f"{dri3_line}"
            "Note: you can probably enable DRI3 in your Xorg config\n"
            "client failed: renderer_initialization_failed: gpu_validation_failure: Validation Error\n"
            "\nCaused by:\n  In Surface::configure\n    Invalid surface\n"
            "private-credential-should-not-appear\n"
        )
        cases = ((surface, True, True),
                 (surface.replace(dri3_line, ""), True, False),
                 ("unrelated startup error private-credential-should-not-appear\n", False, False))
        for output, expected, dri3 in cases:
            with self.subTest(renderer=expected, dri3=dri3), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                template = root / "template"
                data = template / "data" / "vanilla"
                resources = template / "resources" / "assets"
                assets = template / "assets"
                for path in (data, resources, assets, template / "facts"):
                    path.mkdir(parents=True)
                index = assets / "asset-index.json"
                index.write_text("{}")
                binary = root / "client"
                binary.write_text(f"#!{sys.executable}\nimport sys\nsys.stderr.write({output!r})\nsys.exit(7)\n")
                binary.chmod(0o755)
                ctx = profiles.ProfileContext(root / "result", client="native", windowed=True)
                env = {"KRASNOKAMEN_CLIENT_DATA_DIR": str(data),
                       "KRASNOKAMEN_CLIENT_RESOURCE_ROOT": str(resources.parent),
                       "KRASNOKAMEN_CLIENT_ASSET_ROOT": str(assets),
                       "KRASNOKAMEN_CLIENT_ASSET_INDEX": str(index)}
                with mock.patch.object(runtime, "sibling_root", return_value=root), \
                        mock.patch.dict(os.environ, env, clear=True), \
                        runtime._client_authority(":99", bytes(16)), \
                        self.assertRaises(runtime.ChildExited) as caught:
                    native_client.start(ctx, binary, None, None, 10, display=":99")
                message = str(caught.exception)
                self.assertEqual(caught.exception.returncode, 7)
                self.assertIn("startup failed during descriptor", message)
                self.assertNotIn("private-credential-should-not-appear", message)
                self.assertEqual(ctx.client_evidence["failure_stage"], "descriptor")
                self.assertEqual(ctx.client_evidence["exit_code"], 7)
                if expected:
                    self.assertIn("Surface::configure: Invalid surface", message)
                    self.assertEqual("No DRI3 support detected" in message, dri3)
                    self.assertIn("log: native-client.log", message)
                    facts = ["Surface::configure: Invalid surface"]
                    if dri3:
                        facts.append("No DRI3 support detected")
                    self.assertEqual(ctx.client_evidence["renderer_initialization"],
                                     {"facts": facts, "log": "native-client.log"})
                else:
                    self.assertNotIn("renderer_initialization", ctx.client_evidence)
                    self.assertNotIn("Surface::configure", message)
                    self.assertNotIn("DRI3", message)


class McpLeaseRetryTests(unittest.TestCase):
    REVOKED = {"isError": True, "structuredContent": {
        "code": "controller_lease_revoked", "retryable": False, "stage": "automation"}}

    def test_a_call_refused_by_a_revoked_lease_is_issued_once_more(self) -> None:
        # Harness XTest input revokes the native client's writer lease while a call is in flight.
        from .mcp import McpClient

        client = McpClient("http://127.0.0.1:1/mcp", "t")
        replies = [self.REVOKED, {"structuredContent": {"frame_id": 7}}]
        with mock.patch.object(client, "_request", side_effect=replies) as request:
            self.assertEqual(client.call_tool("client_capture", {"name": "x"}), {"frame_id": 7})
        self.assertEqual(request.call_count, 2)

    def test_other_errors_and_a_second_revocation_still_fail(self) -> None:
        from .mcp import McpClient

        client = McpClient("http://127.0.0.1:1/mcp", "t")
        other = {"isError": True, "structuredContent": {"code": "controller_busy"}}
        with mock.patch.object(client, "_request", side_effect=[other]) as request:
            with self.assertRaisesRegex(RuntimeError, "controller_busy"):
                client.call_tool("minecraft_send_chat", {})
        self.assertEqual(request.call_count, 1)
        with mock.patch.object(client, "_request", side_effect=[self.REVOKED, self.REVOKED]):
            with self.assertRaisesRegex(RuntimeError, "controller_lease_revoked"):
                client.call_tool("minecraft_send_chat", {})

class SiblingRootTests(unittest.TestCase):
    def test_a_linked_worktree_finds_the_main_checkouts_sibling_and_the_variable_wins(self) -> None:
        # <work>/solaris (main checkout), <work>/wt/Name (git worktree), <work>/solaris-loader (sibling).
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp).resolve()
            main, worktree, loader = work / "solaris", work / "wt" / "Name", work / "solaris-loader"
            loader.mkdir()
            git = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main"]
            subprocess.run([*git, "init", "-q", str(main)], check=True)
            subprocess.run([*git, "-C", str(main), "commit", "-q", "--allow-empty", "-m", "base"], check=True)
            subprocess.run([*git, "-C", str(main), "worktree", "add", "-q", "-b", "wt/Name", str(worktree)],
                           check=True)
            unset = {key: value for key, value in os.environ.items() if key not in runtime.SIBLING_ENV.values()}
            with mock.patch.dict(os.environ, unset, clear=True):
                self.assertEqual(runtime.sibling_root("loader", worktree), loader)
                self.assertEqual(runtime.sibling_root("loader", main), loader)
            other = work / "other-loader"
            with mock.patch.dict(os.environ, {"KRASNOKAMEN_LOADER_ROOT": str(other)}):
                self.assertEqual(runtime.sibling_root("loader", worktree), other)


class RunTestPolicyTests(unittest.TestCase):
    def test_nextest_failure_is_not_retried_with_cargo(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(profiles, "_run_command", side_effect=RuntimeError("nextest failed")) as run:
                with self.assertRaisesRegex(RuntimeError, "nextest failed"):
                    profiles.run_test(profiles.ProfileContext(Path(tmp)))
            run.assert_called_once()

    def test_non_execution_flags_cannot_pass_the_gate(self) -> None:
        for flag in ["--no-run", "--help", "-h", "--version", "-V"]:
            with self.subTest(flag=flag), tempfile.TemporaryDirectory() as tmp:
                with mock.patch.object(profiles, "_run_command") as run:
                    with self.assertRaisesRegex(ValueError, "must execute tests"):
                        profiles.run_test(profiles.ProfileContext(Path(tmp), extra_args=[flag]))
                run.assert_not_called()

    def test_ci_short_profile_applies_to_test_but_not_correctness(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ctx = profiles.ProfileContext(Path(tmp))
            with mock.patch.dict(os.environ, {"KRASNOKAMEN_NEXTEST_PROFILE": "ci"}):
                with mock.patch.object(profiles, "_run_command", return_value={}) as run:
                    with mock.patch.object(profiles, "_test_scope_memory", return_value={}):
                        profiles.run_test(ctx)
                        short = run.call_args.args[0]
                        profiles.run_test(ctx, full=True)
                        full = run.call_args.args[0]
            self.assertEqual(short[3:5], ["--profile", "ci"])
            self.assertNotIn("--ignore-default-filter", short)
            self.assertEqual(full[3:6], ["--profile", "default", "--ignore-default-filter"])

    def test_named_scenario_reaches_scope_as_its_profile(self) -> None:
        for argv, expected in [(["run", "scenario", "battle-kit-census"], "battle-crash-recovery"),
                               (["run", "scenario", "java-battle-end-camera"], "java-battle-functional"),
                               (["run", "scenario", "no-such-scenario"], "scenario")]:
            with self.subTest(argv=argv), mock.patch.object(cli, "_exec_in_scope", return_value=0) as scope:
                self.assertEqual(cli.main(argv), 0)
                scope.assert_called_once_with(expected)

    def test_profile_memory_defaults_match_admission_and_scope(self) -> None:
        env = {key: value for key, value in os.environ.items()
               if key not in {cli.CPU_SCOPE_ENV, cli.MEMORY_MAX_ENV}}
        for profile, expected in [("test", "12G"), ("correctness", "12G"), ("check", "4G"),
                                  ("java-battle-functional", "12G"), ("scene-shot", "12G"),
                                  ("battle-crash-recovery", "12G"),
                                  ("regressions", "4G"), (None, "4G")]:
            with self.subTest(profile=profile), mock.patch.dict(os.environ, env, clear=True):
                with mock.patch.object(cli, "_default_cpu_quota", return_value="600%"):
                    with mock.patch.object(cli, "_available_bytes", return_value=16 * 1024**3):
                        with mock.patch.object(cli, "_scope_command", return_value=["scope"]) as scope:
                            with mock.patch.object(cli.os, "execvpe"):
                                with contextlib.redirect_stdout(io.StringIO()):
                                    self.assertEqual(cli._exec_in_scope(profile), 0)
                scope.assert_called_once_with("600%", expected)

    def test_test_profile_admission_uses_twelve_gib_and_preserves_focused_override(self) -> None:
        env = {key: value for key, value in os.environ.items()
               if key not in {cli.CPU_SCOPE_ENV, cli.MEMORY_MAX_ENV}}
        with mock.patch.dict(os.environ, env, clear=True):
            with mock.patch.object(cli, "_default_cpu_quota", return_value="600%"):
                with mock.patch.object(cli, "_available_bytes", return_value=12 * 1024**3):
                    with mock.patch.object(cli, "_scope_command", return_value=["scope"]) as scope:
                        with contextlib.redirect_stderr(io.StringIO()):
                            self.assertEqual(cli._exec_in_scope("test"), 1)
                        scope.assert_not_called()
                with mock.patch.dict(os.environ, {cli.MEMORY_MAX_ENV: "8G"}):
                    with mock.patch.object(cli, "_available_bytes", return_value=16 * 1024**3):
                        with mock.patch.object(cli, "_scope_command", return_value=["scope"]) as scope:
                            with mock.patch.object(cli.os, "execvpe"):
                                with contextlib.redirect_stdout(io.StringIO()):
                                    self.assertEqual(cli._exec_in_scope("correctness"), 0)
                        scope.assert_called_once_with("600%", "8G")

    def test_scope_peak_is_read_before_transient_scope_exits(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cgroup = root / "cgroup"
            cgroup.write_text("0::/solaris-heavy.slice/test.scope\n")
            scope = root / "solaris-heavy.slice/test.scope"
            scope.mkdir(parents=True)
            (scope / "memory.peak").write_text("512\n")
            (scope / "memory.max").write_text("1024\n")
            (scope / "memory.events").write_text("max 3\noom 0\noom_kill 0\n")
            (scope / "memory.swap.peak").write_text("128\n")
            self.assertEqual(profiles._test_scope_memory(cgroup, root), {
                "memory_peak_bytes": 512,
                "memory_limit_bytes": 1024,
                "memory_cgroup": "/solaris-heavy.slice/test.scope",
                "memory_events": {"max": 3, "oom": 0, "oom_kill": 0},
                "memory_swap_peak_bytes": 128,
            })

    def test_missing_scope_is_not_reported_as_zero_memory(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            details = profiles._test_scope_memory(Path(tmp) / "missing", Path(tmp))
            self.assertIsNone(details["memory_peak_bytes"])
            self.assertIn("memory_peak_error", details)


class ReceiptContractTests(unittest.TestCase):
    def test_test_stage_deadline_is_only_set_by_explicit_option(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            contexts = []
            spec = {"scope": "harness", "prerequisites": profiles._NONE,
                    "run": lambda ctx: contexts.append(ctx.stage_timeout_seconds) or {}}
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                with mock.patch.dict(profiles.PROFILES, {"test": spec}):
                    self.assertEqual(cli.cmd_run(["test"]), 0)
                    self.assertEqual(cli.cmd_run(["test", "--timeout-seconds", "7"]), 0)
            self.assertEqual(contexts, [None, 7.0])

    def test_java_receipt_does_not_attribute_a_native_client_pin(self) -> None:
        spec = {"scope": "real-client", "prerequisites": profiles._NONE, "run": lambda ctx: {}}
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)), \
                mock.patch.dict(profiles.PROFILES, {"java-receipt": spec}), \
                mock.patch.dict(os.environ, {"KRASNOKAMEN_CLIENT_BINARY": "/irrelevant/native"}):
            self.assertEqual(cli.cmd_run(["java-receipt", "--client", "java"]), 0)
            payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
        self.assertEqual(payload["client"], "java")
        self.assertIsNone(payload["client_binary"])

    def test_unknown_profile_never_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                code = cli.cmd_run(["no-such-profile"])
            self.assertEqual(code, 2)
            receipts = list(Path(tmp).glob("*/result.json"))
            self.assertEqual(len(receipts), 1)
            payload = json.loads(receipts[0].read_text())
            self.assertEqual(payload["status"], "failed")

    def test_failed_command_keeps_prior_success_and_failure_evidence(self) -> None:
        commands = [
            [sys.executable, "-c", "print('first step completed')"],
            [sys.executable, "-c", "print('second step failed'); raise SystemExit(7)"],
        ]

        def run_commands(ctx):
            for index, command in enumerate(commands):
                profiles._run_command(command, ctx, f"step-{index}.log")
            return {}

        spec = {"scope": "harness", "run": run_commands, "prerequisites": profiles._NONE}
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                # The owner host injects MIMALLOC_VERBOSE/SHOW_STATS into every child process, so the
                # children's stderr carries the allocator banner and the captured log is no longer the
                # step's own text. The banner is host decoration, not the step's output, so the child
                # environment pins it off; the receipt contract still stores each step's log verbatim.
                with mock.patch.dict(
                    os.environ, {"MIMALLOC_VERBOSE": "0", "MIMALLOC_SHOW_STATS": "0"}
                ):
                    with mock.patch.dict(profiles.PROFILES, {"failing-commands": spec}):
                        code = cli.cmd_run(["failing-commands"])
            self.assertEqual(code, 1)
            receipt = next(Path(tmp).glob("*/result.json"))
            payload = json.loads(receipt.read_text())
            self.assertEqual(payload["status"], "failed")
            self.assertEqual(payload["commands"], commands)
            self.assertEqual(payload["exits"], [0, 7])
            self.assertEqual(
                [Path(path).read_text().strip() for path in payload["logs"]],
                ["first step completed", "second step failed"],
            )

    def test_missing_executable_records_attempt_without_a_fake_exit_code(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ctx = profiles.ProfileContext(Path(tmp))
            command = [str(Path(tmp) / "missing-executable")]
            with self.assertRaises(FileNotFoundError):
                profiles._run_command(command, ctx, "missing.log")
            self.assertEqual(ctx.commands, [command])
            self.assertEqual(ctx.exits, [None])
            self.assertTrue(Path(ctx.logs[0]).is_file())

    def test_native_missing_tools_fail_receipt_before_gameplay(self) -> None:
        from .backends.gameplay import require_tools

        def missing_tools(ctx):
            require_tools(
                [{"name": "minecraft_observe"}],
                {"minecraft_observe", "minecraft_break_block", "minecraft_use_item_on"},
                "survival",
            )
            self.fail("gameplay must not execute after missing tool discovery")

        with tempfile.TemporaryDirectory() as tmp:
            reports = Path(tmp) / "data" / "vanilla" / "reports"
            reports.mkdir(parents=True)
            (Path(tmp) / "facts").mkdir()
            (Path(tmp) / "resources" / "assets").mkdir(parents=True)
            for name in ("blocks.json", "block_mining.json", "block_light.json", "registries.json"):
                (reports / name).touch()
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)), mock.patch("tools.harness.mcp_schema.native_schema", return_value={}), mock.patch.dict(os.environ, {"KRASNOKAMEN_CLIENT_DATA_DIR": str(reports.parent), "KRASNOKAMEN_SERVER_BINARY": "/bin/true", "KRASNOKAMEN_CLIENT_BINARY": "/bin/true"}):
                with mock.patch.dict(profiles.PROFILES, {
                    "survival": {"scope": "real-client", "run": missing_tools,
                                 "prerequisites": profiles.PROFILE_PREREQUISITES["survival"]},
                }):
                    code = cli.cmd_run(["survival", "--client", "native"])
            payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
        self.assertEqual(code, 1)
        self.assertEqual(payload["status"], "failed")
        self.assertEqual(payload["client"], "native")
        self.assertIn("minecraft_break_block", payload["error"])
        self.assertIn("minecraft_use_item_on", payload["error"])

    def test_native_never_falls_back_to_java_only_profile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                code = cli.cmd_run(["loader-live", "--client", "native"])
            payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
        self.assertEqual(code, 1)
        self.assertEqual(payload["status"], "failed")
        self.assertEqual(payload["client"], "native")
        self.assertEqual(payload["commands"], [])


class GravesCustodyTests(unittest.TestCase):
    """The gate's own assertions must fail closed on duplication."""

    @staticmethod
    def receipt(**overrides):
        receipt = {
            "status": "PASS",
            "source_unchanged": True,
            "blocks": [{
                "dimension": "minecraft:overworld", "x": -574, "y": 71, "z": 320,
                "state": 1, "block": "minecraft:barrel",
                "items": [{"item": "minecraft:dirt", "count": 7, "place": "container", "slot": 0}],
            }],
            "players": [{"uuid": "u", "items": []}],
            "item_entities": [],
        }
        receipt.update(overrides)
        return receipt

    def test_custody_passes_with_exact_barrel_and_no_copies(self) -> None:
        from .backends.graves import check_custody

        checks: dict[str, object] = {}
        check_custody(checks, self.receipt(), item="minecraft:dirt", count=7)
        self.assertTrue(all(check["passed"] for check in checks.values()))

    def test_inventory_copy_fails_closed(self) -> None:
        from .backends.graves import check_custody

        receipt = self.receipt(players=[{"uuid": "u", "items": [
            {"item": "minecraft:dirt", "count": 7, "place": "inventory", "slot": 0}]}])
        with self.assertRaisesRegex(RuntimeError, "player_inventory_holds_no_copy"):
            check_custody({}, receipt, item="minecraft:dirt", count=7)

    def test_dropped_copy_fails_closed(self) -> None:
        from .backends.graves import check_custody

        receipt = self.receipt(item_entities=[
            {"type_id": 40, "position": [0.0, 0.0, 0.0], "item": "minecraft:dirt", "count": 7}])
        with self.assertRaisesRegex(RuntimeError, "no_dropped_copy"):
            check_custody({}, receipt, item="minecraft:dirt", count=7)

    def test_wrong_barrel_count_fails_closed(self) -> None:
        from .backends.graves import check_custody

        receipt = self.receipt()
        receipt["blocks"][0]["items"][0]["count"] = 6
        with self.assertRaisesRegex(RuntimeError, "barrel_holds_exactly_given_stacks"):
            check_custody({}, receipt, item="minecraft:dirt", count=7)

    def test_non_barrel_cell_fails_closed(self) -> None:
        from .backends.graves import check_custody

        receipt = self.receipt()
        receipt["blocks"][0]["block"] = "minecraft:air"
        with self.assertRaisesRegex(RuntimeError, "grave_is_barrel"):
            check_custody({}, receipt, item="minecraft:dirt", count=7)

    def test_probe_failure_receipt_never_passes(self) -> None:
        from .backends.graves import check_custody

        receipt = self.receipt(status="FAIL", source_unchanged=None)
        receipt["error"] = "journal tail"
        with self.assertRaisesRegex(RuntimeError, "probe_pass"):
            check_custody({}, receipt, item="minecraft:dirt", count=7)

class SharedClientProbeTests(unittest.TestCase):
    def test_inventory_missing_click_tools_fails_before_fixture_actions(self) -> None:
        from . import compatibility

        class MissingClicks:
            def list_tools(self):
                return [{"name": name} for name in compatibility.INVENTORY_TOOLS
                        if name not in {"minecraft_click_container_slot", "minecraft_quick_move_container_slot"}]

            def call_tool(self, *args):
                raise AssertionError("a missing tool must fail before any fixture or action")

        def probe(ctx):
            return compatibility.run_inventory_probe(MissingClicks(), ctx.artifact_dir)

        with tempfile.TemporaryDirectory() as tmp:
            reports = Path(tmp) / "data" / "vanilla" / "reports"
            reports.mkdir(parents=True)
            (Path(tmp) / "facts").mkdir()
            (Path(tmp) / "resources" / "assets").mkdir(parents=True)
            for name in ("blocks.json", "block_mining.json", "block_light.json", "registries.json"):
                (reports / name).touch()
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)), mock.patch("tools.harness.mcp_schema.native_schema", return_value={}), mock.patch.dict(os.environ, {"KRASNOKAMEN_CLIENT_DATA_DIR": str(reports.parent), "KRASNOKAMEN_SERVER_BINARY": "/bin/true", "KRASNOKAMEN_CLIENT_BINARY": "/bin/true"}), mock.patch.dict(profiles.PROFILES, {
                "inventory": {"scope": "real-client", "run": probe,
                              "prerequisites": profiles.PROFILE_PREREQUISITES["inventory"]},
            }):
                code = cli.cmd_run(["inventory", "--client", "native"])
            payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
        self.assertEqual(code, 1)
        self.assertEqual(payload["status"], "failed")
        self.assertEqual(payload["client"], "native")
        self.assertIn("minecraft_click_container_slot", payload["error"])
        self.assertIn("minecraft_quick_move_container_slot", payload["error"])

    def test_entities_missing_attack_tool_fails_before_summon(self) -> None:
        from .backends import entities_probe

        class MissingAttack:
            def list_tools(self):
                return [{"name": name} for name in entities_probe.REQUIRED_TOOLS
                        if name != "minecraft_attack_entity_once"]

            def call_tool(self, *args):
                raise AssertionError("a missing attack tool must fail before summon")

        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaisesRegex(RuntimeError, "minecraft_attack_entity_once"):
                entities_probe.run(MissingAttack(), Path(tmp), 1.0)

    def test_entities_fixture_ignores_existing_pigs_and_waits_for_authored_uuid(self) -> None:
        from .backends import entities_probe

        fixture_uuid = "11111111-2222-4333-8444-555555555555"
        natural = {"entity_id": 1, "entity_uuid": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                   "entity_type": "minecraft:pig"}
        fixture = {"entity_id": 2, "entity_uuid": fixture_uuid, "entity_type": "minecraft:pig"}
        steps = mock.Mock()
        steps.observe.side_effect = [{"state_version": 10}, {"state_version": 11}]
        steps.remaining.return_value = 9
        steps.call.side_effect = [{"entities": [natural]}, {}, {"entities": [natural, fixture]}]
        steps.check.side_effect = lambda label, condition: self.assertTrue(condition, label)
        with mock.patch.object(entities_probe.uuid, "uuid4", return_value=fixture_uuid):
            result = entities_probe._summon_fixture_pig(steps, {"x": 0, "y": 64, "z": 0})
        self.assertEqual(result, fixture)
        self.assertIn(fixture_uuid, steps.fixture.call_args.args[0])
        self.assertEqual(steps.call.call_args_list[1], mock.call(
            "minecraft_wait_for_state_change", {"observed_version": 10, "timeout_seconds": 9}))

    def test_entities_probe_can_start_when_natural_pigs_are_present(self) -> None:
        from .backends import entities_probe

        natural = {"entity_id": 1, "entity_uuid": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                   "entity_type": "minecraft:pig"}
        visible = [natural]
        steps = mock.MagicMock()
        steps.__enter__.return_value = steps
        steps.__exit__.return_value = False
        steps.wait.return_value = {"player": {"x": 0, "y": 64, "z": 0}, "inventory": []}
        steps.observe.return_value = {"state_version": 10}
        steps.check.side_effect = lambda label, condition: self.assertTrue(condition, label)
        steps.call.side_effect = lambda name, args=None: {"entities": list(visible)}

        def fixture(command):
            if command.startswith("summon "):
                authored_uuid = command.split("UUID:'", 1)[1].split("'", 1)[0]
                visible.append({"entity_id": 2, "entity_uuid": authored_uuid,
                                "entity_type": "minecraft:pig"})
            else:
                raise RuntimeError("reached combat setup")

        steps.fixture.side_effect = fixture
        client = mock.Mock()
        client.list_tools.return_value = [{"name": name} for name in entities_probe.REQUIRED_TOOLS]
        with mock.patch.object(entities_probe, "ProbeSteps", return_value=steps):
            with self.assertRaisesRegex(RuntimeError, "reached combat setup"):
                entities_probe.run(client, Path("/unused"), 10)

    def test_unknown_container_slot_is_not_treated_as_empty(self) -> None:
        from .backends.probe_steps import container_slot

        with self.assertRaises(RuntimeError):
            container_slot({"container": {"slot_count": 9, "slots": []}}, 9)


class NativeDescriptorTests(unittest.TestCase):
    def test_descriptor_refuses_a_different_process(self) -> None:
        from .backends.native_client import _read_descriptor

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "native-test.json"
            path.write_text(json.dumps({"instance_id": "native-test", "pid": os.getpid() + 1}))
            with self.assertRaisesRegex(RuntimeError, "PID"):
                _read_descriptor(path, root, os.getpid(), {})

    def test_world_readable_token_is_not_used_for_attach(self) -> None:
        from .backends.native_client import _read_descriptor

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            token = root / "native-test.token"
            token.write_text("private-bearer-value")
            token.chmod(0o644)
            path = root / "native-test.json"
            path.write_text(json.dumps({
                "instance_id": "native-test", "pid": os.getpid(),
                "endpoint": "http://127.0.0.1:12345/mcp", "token_file": str(token),
            }))
            evidence = {}
            with self.assertRaisesRegex(RuntimeError, "0600"):
                _read_descriptor(path, root, os.getpid(), evidence)
            self.assertNotIn("private-bearer-value", json.dumps(evidence))


class SurvivalTargetTests(unittest.TestCase):
    def test_only_loaded_exposed_nonstanding_ground_is_targeted(self) -> None:
        from .backends.survival import _candidates

        blocks = []
        for x, z in ((0, 0), (1, 0), (2, 0), (0, 1)):
            blocks.append({"x": x, "y": 64, "z": z, "block_id": "minecraft:grass_block"})
            for y in (65, 66):
                blocks.append({"x": x, "y": y, "z": z, "block_id": "minecraft:air"})
        # The standing column, an occluded face and an unloaded air cell are unsafe.
        blocks.append({"x": 2, "y": 65, "z": 0, "block_id": "minecraft:stone"})
        blocks = [block for block in blocks
                  if not (block["x"] == 0 and block["z"] == 1 and block["y"] == 66)]
        targets = _candidates(blocks, {"x": 0.5, "y": 65.0, "z": 0.5})
        self.assertEqual([(block["x"], block["y"], block["z"]) for block in targets],
                         [(1, 64, 0)])


class ScenarioCatalogTests(unittest.TestCase):
    """The catalog must resolve to real checks and never report false green."""

    def _fake_scenario(self, tests, log_line):
        from . import scenarios as scenario_catalog

        def run(ctx):
            log_path = ctx.artifact_dir / "test.log"
            log_path.write_text(log_line)
            ctx.logs.append(str(log_path))
            return {}

        scenario = scenario_catalog.Scenario(
            id="fake-scenario",
            summary="fake",
            owner="test",
            evidence="native",
            profile="fake-profile",
            selector=("-p", "mc-edge", "--lib", "fake"),
            tests=tests,
            proves="nothing",
            limits="test fixture",
        )
        return scenario, {"fake-profile": {"scope": "harness", "run": run, "prerequisites": profiles._NONE}}

    def test_unknown_scenario_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                code = cli.cmd_run(["scenario", "no-such-scenario"])
            self.assertEqual(code, 2)
            receipt = next(Path(tmp).glob("*/result.json"))
            payload = json.loads(receipt.read_text())
            self.assertEqual(payload["status"], "failed")
            self.assertNotIn("named_scenario", payload["details"])

    def test_named_scenario_rejects_free_form_arguments(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                code = cli.cmd_run(["scenario", "inventory-client", "extra-arg"])
            self.assertEqual(code, 2)
            payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
            self.assertEqual(payload["status"], "failed")
            self.assertEqual(payload["commands"], [])

    def test_matrix_scenario_takes_its_server_from_the_environment(self) -> None:
        seen = {}

        def run(ctx):
            seen["server_bin"] = ctx.server_bin
            seen["extra_args"] = list(ctx.extra_args)
            return {}

        with tempfile.TemporaryDirectory() as tmp:
            server = Path(tmp) / "krasnokamen"
            server.write_text("#!/bin/sh\n")
            server.chmod(0o755)
            patched = dict(profiles.PROFILES["protocol-matrix"], run=run)
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp) / "artifacts"), \
                    mock.patch.dict(profiles.PROFILES, {"protocol-matrix": patched}), \
                    mock.patch.dict(os.environ, {"KRASNOKAMEN_SERVER_BINARY": str(server)}):
                code = cli.cmd_run(["scenario", "protocol-mob-attack-cow"])
        self.assertEqual(code, 0)
        self.assertEqual(seen["server_bin"], server)
        self.assertEqual(seen["extra_args"][:2], ["--subject", "mobs.cow"])

    def test_named_scenario_requires_every_expected_test_to_run(self) -> None:
        from . import scenarios as scenario_catalog

        passing = (
            "test native::fake_case ... ok\n\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2389 filtered out\n"
        )
        failing = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored\n"
        scenario, profile = self._fake_scenario(("native::fake_case",), passing)
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                with mock.patch.dict(profiles.PROFILES, profile), mock.patch.dict(
                    scenario_catalog.SCENARIOS, {"fake-scenario": scenario}
                ):
                    code = cli.cmd_run(["scenario", "fake-scenario"])
            payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
            self.assertEqual(code, 0)
            self.assertEqual(payload["status"], "passed")
            self.assertEqual(payload["details"]["named_scenario"]["missing_tests"], [])
            self.assertEqual(
                payload["details"]["named_scenario"]["engine_counts"],
                {"selected": 1, "executed": 1, "passed": 1, "failed": 0,
                 "ignored": 0, "filtered_out": 2389},
            )

        scenario, profile = self._fake_scenario(("native::fake_case",), failing)
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                with mock.patch.dict(profiles.PROFILES, profile), mock.patch.dict(
                    scenario_catalog.SCENARIOS, {"fake-scenario": scenario}
                ):
                    code = cli.cmd_run(["scenario", "fake-scenario"])
            payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
            self.assertEqual(code, 1)
            self.assertEqual(payload["status"], "failed")
            self.assertEqual(
                payload["details"]["named_scenario"]["missing_tests"],
                ["native::fake_case"],
            )

    def test_named_scenario_rejects_invalid_engine_counts(self) -> None:
        from . import scenarios as scenario_catalog

        passed_test = "test script::storage::settlement_tests::fake_case ... ok\n"
        summaries = {
            "executed": ("test result: ok. 3 passed; 0 failed; 1 ignored\n", 0, "passed"),
            "zero-selected": ("test result: ok. 0 passed; 0 failed; 0 ignored\n", 1, "failed"),
            "ignored-only": ("test result: ok. 0 passed; 0 failed; 2 ignored\n", 1, "failed"),
            "failed": ("test result: FAILED. 1 passed; 1 failed; 0 ignored\n", 1, "failed"),
            "missing-summary": ("", 1, "failed"),
        }
        for label, (summary, expected_exit, expected_status) in summaries.items():
            with self.subTest(label=label), tempfile.TemporaryDirectory() as tmp:
                scenario, profile = self._fake_scenario(
                    ("script::storage::settlement_tests::fake_case",), passed_test + summary
                )
                with mock.patch.object(cli, "ARTIFACT_ROOT", Path(tmp)):
                    with mock.patch.dict(profiles.PROFILES, profile), mock.patch.dict(
                        scenario_catalog.SCENARIOS, {"fake-scenario": scenario}
                    ):
                        code = cli.cmd_run(["scenario", "fake-scenario"])
                payload = json.loads(next(Path(tmp).glob("*/result.json")).read_text())
                self.assertEqual(code, expected_exit)
                self.assertEqual(payload["status"], expected_status)


class ReadinessCleanupTests(unittest.TestCase):
    def test_client_bootstrap_retries_only_render_thread_timeout(self) -> None:
        client = mock.Mock()
        title = {'state_version': 1, 'in_play': False, 'screen': {'class': 'TitleScreen'}}
        client.call_tool.side_effect = [
            RuntimeError('minecraft_observe failed: {"code": "tool-execution-failed", "message": "TimeoutException"}'),
            title,
        ]
        self.assertEqual(runtime.wait_client_ready_for_connect(client, 60), title)
        self.assertEqual(client.call_tool.call_count, 2)
        client.call_tool.reset_mock()
        client.call_tool.side_effect = RuntimeError('minecraft_observe failed: {"code": "other", "message": "TimeoutException"}')
        with self.assertRaisesRegex(RuntimeError, 'other'):
            runtime.wait_client_ready_for_connect(client, 60)
        self.assertEqual(client.call_tool.call_count, 1)

    def test_wait_port_observes_real_server_startup(self) -> None:
        port = runtime.reserve_port()
        source = (
            "import signal,socket,sys; "
            "listener=socket.socket(); "
            "listener.bind(('127.0.0.1',int(sys.argv[1]))); "
            "listener.listen(); print('ready',flush=True); signal.pause()"
        )
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "server.log"
            with log_path.open("wb") as log:
                process = subprocess.Popen(
                    [sys.executable, "-c", source, str(port)],
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                )
                try:
                    runtime.wait_port(port, 10.0, process, log_path=log_path)
                    self.assertTrue(runtime.port_open(port))
                    self.assertIsNone(process.poll())
                finally:
                    runtime.stop_process(process)
            self.assertFalse(runtime.port_open(port))

    def test_wait_port_reports_early_exit(self) -> None:
        port = runtime.reserve_port()
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "early.log"
            with log_path.open("wb") as log:
                process = subprocess.Popen(
                    [sys.executable, "-c", "print('startup failed',flush=True); raise SystemExit(3)"],
                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                )
                try:
                    with self.assertRaises(RuntimeError):
                        runtime.wait_port(port, 10.0, process, log_path=log_path)
                    self.assertEqual(process.wait(timeout=10), 3)
                finally:
                    runtime.stop_process(process)

    def test_path_condition_wait_ends_at_a_silent_exit(self) -> None:
        """A child that exits without touching the watched directory ends the
        wait through its pidfd, long before the timeout."""
        with tempfile.TemporaryDirectory() as tmp:
            watched = Path(tmp) / "journal" / ".event"
            process = subprocess.Popen(
                [sys.executable, "-c", "import time; time.sleep(0.3); raise SystemExit(4)"],
                start_new_session=True,
            )
            try:
                started = time.monotonic()
                with self.assertRaises(runtime.ChildExited) as caught:
                    runtime.wait_for_path_condition(
                        watched, 20.0, lambda: (False, None), process)
                self.assertLess(time.monotonic() - started, 10.0)
                self.assertEqual(caught.exception.returncode, 4)
            finally:
                runtime.stop_process(process)

    def test_wait_port_does_not_accept_a_foreign_listener(self) -> None:
        # Regression: a concurrent/stale server holding the port made wait_port
        # return success for a child that never bound it, so clients joined the
        # wrong server (java-matrix auth ack missing, "logged in from another
        # location"). Readiness must be the child's own LISTEN socket.
        port = runtime.reserve_port()
        holder_source = (
            "import signal,socket,sys; "
            "listener=socket.socket(); "
            "listener.bind(('127.0.0.1',int(sys.argv[1]))); "
            "listener.listen(); print('foreign ready',flush=True); signal.pause()"
        )
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "child.log"
            with log_path.open("wb") as log:
                holder = subprocess.Popen(
                    [sys.executable, "-c", holder_source, str(port)],
                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                )
                child = subprocess.Popen(
                    [sys.executable, "-c", "import signal; signal.pause()"],
                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                )
                try:
                    runtime.wait_port(port, 10.0, holder, log_path=log_path)  # holder owns it
                    self.assertTrue(runtime.port_open(port))  # the foreign listener accepts
                    with self.assertRaises(RuntimeError) as raised:
                        runtime.wait_port(port, 3.0, child, log_path=log_path)
                    self.assertIn("did not become ready", str(raised.exception))
                    self.assertIsNone(child.poll())
                finally:
                    runtime.stop_process(holder)
                    runtime.stop_process(child)

    def test_wait_port_child_exit_wins_over_foreign_listener(self) -> None:
        port = runtime.reserve_port()
        holder_source = (
            "import signal,socket,sys; "
            "listener=socket.socket(); "
            "listener.bind(('127.0.0.1',int(sys.argv[1]))); "
            "listener.listen(); signal.pause()"
        )
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "child.log"
            with log_path.open("wb") as log:
                holder = subprocess.Popen(
                    [sys.executable, "-c", holder_source, str(port)],
                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                )
                child = subprocess.Popen(
                    [sys.executable, "-c", "import time; time.sleep(0.5); raise SystemExit(3)"],
                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                )
                try:
                    with self.assertRaises(runtime.ChildExited):
                        runtime.wait_port(port, 10.0, child, log_path=log_path)
                finally:
                    runtime.stop_process(holder)
                    runtime.stop_process(child)

    def test_wait_port_accepts_a_descendant_listener(self) -> None:
        # Loader clients are forked by Gradle's JavaExec: the MCP listener
        # belongs to a child of the spawned process and must count as ready.
        port = runtime.reserve_port()
        binder = (
            "import signal,socket,sys; "
            "listener=socket.socket(); "
            "listener.bind(('127.0.0.1',int(sys.argv[1]))); "
            "listener.listen(); print('bound',flush=True); signal.pause()"
        )
        parent_source = (
            "import signal,subprocess,sys; "
            f"subprocess.Popen([sys.executable,'-c',{binder!r},str(sys.argv[1])]); "
            "print('parent ready',flush=True); signal.pause()"
        )
        with tempfile.TemporaryDirectory() as tmp:
            log_path = Path(tmp) / "parent.log"
            with log_path.open("wb") as log:
                parent = subprocess.Popen(
                    [sys.executable, "-c", parent_source, str(port)],
                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                )
                try:
                    runtime.wait_port(port, 10.0, parent, log_path=log_path)
                    self.assertIsNone(parent.poll())
                finally:
                    runtime.stop_process(parent)

    def test_closed_display_announcement_reaps_the_compositor(self) -> None:
        popen = subprocess.Popen
        processes = []

        def launch(argv, **kwargs):
            source = f"import os,signal; os.write(1, {announcement!r}); os.close(1); signal.pause()"
            proc = popen([sys.executable, "-c", source], **kwargs)
            processes.append((proc, kwargs["stderr"], Path(kwargs["env"]["HOME"])))
            return proc

        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(runtime, "_X11_ABSTRACT_PREFIX", f"\0{tmp}/X"), \
                mock.patch.object(runtime, "_WESTON_DISPLAYS", (412,)), \
                mock.patch.object(runtime.subprocess, "Popen", launch):
            for announcement, reason in ((b"", "incomplete Xwayland display"), (b"413\n", "expected :412")):
                with self.subTest(announcement=announcement):
                    try:
                        with self.assertRaisesRegex(RuntimeError, reason):
                            runtime.start_weston(Path(tmp))
                        proc, log, home = processes[-1]
                        self.assertLess(proc.wait(timeout=10), 0)
                        self.assertTrue(log.closed)
                        self.assertFalse(home.exists())
                        with socket.socket(socket.AF_UNIX) as released:
                            released.bind(f"\0{tmp}/X412")
                    finally:
                        for process, _, _ in processes:
                            runtime.stop_process(process)

    def test_stop_process_terminates_descendants(self) -> None:
        source = (
            "import signal,subprocess,sys; "
            "child=subprocess.Popen([sys.executable,'-c','import signal; signal.pause()']); "
            "print(child.pid,flush=True); signal.pause()"
        )
        process = subprocess.Popen(
            [sys.executable, "-c", source], stdout=subprocess.PIPE,
            text=True, start_new_session=True,
        )
        child_pid = None
        child_fd = None
        try:
            ready, _, _ = select.select([process.stdout], [], [], 10.0)
            self.assertTrue(ready, "fixture did not publish its child PID")
            child_pid = int(process.stdout.readline())
            child_fd = os.pidfd_open(child_pid)
            runtime.stop_process(process)
            self.assertLess(process.wait(timeout=10), 0)
            exited, _, _ = select.select([child_fd], [], [], 10.0)
            self.assertTrue(exited, "descendant survived process-group cleanup")
        finally:
            runtime.stop_process(process)
            if child_pid is not None:
                try:
                    os.kill(child_pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            if child_fd is not None:
                os.close(child_fd)
            process.stdout.close()



def load_tests(loader, tests, pattern):
    tests.addTests(loader.loadTestsFromNames([
        "tools.harness.test_protocol_lifecycle.LifecycleGuardTests.test_command_fence_uses_private_read_only_query",
        "tools.harness.test_native_matrix.NativeMatrixTests.test_health_interval_requires_live_complete_below_budget_samples_and_clean_log",
        "tools.harness.test_native_matrix.NativeMatrixTests.test_bad_health_prevents_restart",
        "tools.harness.test_native_matrix.NativeMatrixTests.test_shared_domain_restarts_require_complete_exit_witness",
        "tools.harness.test_native_matrix.NativeMatrixTests.test_row_verdicts_distinguish_declared_blockers_and_failures",
        "tools.harness.test_protocol_entities.ProtocolEntitiesTests.test_end_restart_spawn_then_removal_is_not_missing_spawn",
        "tools.harness.test_native_matrix.NativeMatrixTests.test_native_missing_content_is_blocked_not_product_failure",
        "tools.harness.test_native_matrix.NativeMatrixTests.test_native_other_startup_crash_remains_failure",
        "tools.harness.test_matrix_blocks.BlocksContractTests.test_every_matrix_domain_imports",
        "tools.harness.test_matrix_blocks.BlocksContractTests.test_falling_blocks_health_uses_received_metadata",
        "tools.harness.test_matrix_runtime.MatrixRuntimeTests.test_closed_menu_does_not_override_newer_player_inventory",
        "tools.harness.test_protocol_wire.ProtocolWireTests.test_newer_window_zero_updates_override_stale_open_menu",
        "tools.harness.test_protocol_wire.ProtocolWireTests.test_original_bow_window_zero_packet_supersedes_old_menu",
        "tools.harness.test_protocol_wire.ProtocolWireTests.test_original_bow_packet_replays_through_wire_and_snapshot",
        "tools.harness.test_protocol_input_verbs.EncodingTests.test_break_block_sends_start_then_stop_with_sequence",
        "tools.harness.test_protocol_input_verbs.EncodingTests.test_select_hotbar_uses_263_set_carried_item_packet",
        "tools.harness.test_protocol_input_verbs.EncodingTests.test_use_hold_starts_after_admission_and_new_time_sample",
        "tools.harness.test_java_matrix_client.JavaMatrixClientTest.test_cumulative_system_chat_requires_lossless_ordered_receipts",
        "tools.harness.test_matrix_items.ItemAdaptersTest.test_ack_missing_chat_is_capability_failure_not_type_error",
        "tools.harness.test_protocol_wire.ProtocolWireTests.test_received_container_suffix_survives_menu_closure",
        "tools.harness.test_battle_recovery",
        "tools.harness.test_first_divergence",
    ]))
    return tests


class WestonTests(unittest.TestCase):
    def test_occupied_abstract_displays_refuse_before_launch_without_touching_path_sockets(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as cleanup, \
                mock.patch.object(runtime, "_X11_ABSTRACT_PREFIX", f"\0{tmp}/X"), \
                mock.patch.dict(os.environ, {"PATH": tmp}):
            first = runtime._WESTON_DISPLAYS[0]
            socket_path = Path(tmp) / f"X{first}"
            lock = Path(tmp) / f".X{first}-lock"
            lock.write_text("other display\n")
            foreign = cleanup.enter_context(socket.socket(socket.AF_UNIX))
            foreign.bind(str(socket_path))
            foreign.listen()
            inode = socket_path.stat().st_ino

            # Two overlapping leases must stay reachable at distinct
            # addresses, even with an unrelated pathname socket of the same name.
            listeners = {}
            for _ in range(2):
                listener = cleanup.enter_context(socket.socket(socket.AF_UNIX))
                display = runtime._bind_xwayland(listener)
                self.assertNotIn(display, (":0", ":1"))
                self.assertNotIn(display, listeners)
                listeners[display] = listener
            for display, listener in listeners.items():
                with socket.socket(socket.AF_UNIX) as peer:
                    peer.connect(f"\0{tmp}/X{display[1:]}")
                    self.assertEqual(select.select(list(listeners.values()), [], [], 1)[0], [listener])
                    listener.accept()[0].close()

            artifact = Path(tmp) / "must-not-start"
            occupied = [int(display[1:]) for display in listeners]
            with mock.patch.object(runtime, "_WESTON_DISPLAYS", occupied), \
                    self.assertRaisesRegex(RuntimeError, "no free private abstract X11 display"):
                runtime.start_weston(artifact)
            self.assertFalse(artifact.exists())
            self.assertEqual(socket_path.stat().st_ino, inode)
            self.assertEqual(lock.read_text(), "other display\n")
            self.assertFalse(select.select([foreign], [], [], 0)[0])

    def test_unowned_and_expired_displays_never_reach_a_client(self):
        with runtime._client_authority(":99", bytes(16)):
            with self.assertRaisesRegex(RuntimeError, "active lease"):
                with runtime._client_authority(":99", bytes(16)):
                    self.fail("duplicate authority replaced a live lease")
            env = {}
            runtime.use_weston(env, ":99")
            self.assertTrue(Path(env["XAUTHORITY"]).is_file())
        for display in (":0", ":1", ":99", "other:42"):
            with self.subTest(display=display), self.assertRaisesRegex(ValueError, "private Weston"):
                runtime.use_weston({}, display)

    def test_missing_compositor_does_not_borrow_the_desktop(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.dict(os.environ, {
            "PATH": tmp, "DISPLAY": ":0", "WAYLAND_DISPLAY": "owner", "XAUTHORITY": "owner-cookie",
        }):
            with self.assertRaises(FileNotFoundError) as error:
                runtime.start_weston(Path(tmp))
            self.assertEqual(error.exception.filename, "weston")
            self.assertEqual(os.environ["XAUTHORITY"], "owner-cookie")

    def test_accelerated_xwayland_does_not_hide_a_software_compositor(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "weston.log"
            log.write_text("[18:00:00] GL renderer: llvmpipe (LLVM)\n"
                           "    Accelerated: yes\nOpenGL renderer string: AMD Radeon\n")
            with self.assertRaisesRegex(RuntimeError, "hardware Weston"):
                runtime._hardware_renderer(log, "Weston", "GL renderer:")

    def test_unaccelerated_gl_stops_before_client_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            before = os.environ.get("XAUTHORITY")
            with mock.patch.object(runtime.subprocess, "run", return_value=subprocess.CompletedProcess(
                    ["glxinfo", "-B"], 0, stdout=b"Accelerated: no\n")):
                with self.assertRaisesRegex(RuntimeError, "no accelerated GLX"):
                    runtime.start_weston(Path(tmp))
            self.assertEqual(os.environ.get("XAUTHORITY"), before)

    def test_overlapping_displays_keep_their_geometry_and_authority_in_either_close_order(self):
        for first in (0, 1):
            with self.subTest(first=first), tempfile.TemporaryDirectory() as tmp, mock.patch.dict(os.environ, {
                "CI": "true", "DISPLAY": ":0", "WAYLAND_DISPLAY": "owner", "XAUTHORITY": "owner-cookie",
                "LIBGL_ALWAYS_SOFTWARE": "1", "VK_ICD_FILENAMES": "unusable",
            }), contextlib.ExitStack() as cleanup:
                clients = []
                for i, size in enumerate(((1280, 720), (1920, 1080))):
                    env = os.environ.copy()  # Some callers prepare their child before the compositor.
                    proc, display, log = runtime.start_weston(Path(tmp) / str(i), size)
                    cleanup.callback(runtime.stop_process, proc)
                    runtime.use_weston(env, display)
                    self.assertNotIn("WAYLAND_DISPLAY", env)
                    self.assertNotIn("LIBGL_ALWAYS_SOFTWARE", env)
                    self.assertNotIn("VK_ICD_FILENAMES", env)
                    self.assertNotEqual(env["XAUTHORITY"], "owner-cookie")
                    clients.append((proc, env, log, size))
                self.assertNotEqual(clients[0][1]["DISPLAY"], clients[1][1]["DISPLAY"])
                for index in (first, 1 - first):
                    proc, env, log, (width, height) = clients[index]
                    info = subprocess.check_output(["xdpyinfo"], env=env, text=True, timeout=10)
                    self.assertRegex(info, rf"dimensions:\s+{width}x{height} pixels")
                    gpu = subprocess.check_output(["glxinfo", "-B"], env=env, timeout=10)
                    self.assertIn(b"Accelerated: yes", gpu)
                    runtime.stop_process(proc)
                    self.assertTrue(log.closed)
                    self.assertIsNotNone(proc.returncode)
                self.assertEqual(os.environ["XAUTHORITY"], "owner-cookie")
                self.assertFalse(Path(env["XAUTHORITY"]).exists())


if __name__ == "__main__":
    raise SystemExit(unittest.main())
