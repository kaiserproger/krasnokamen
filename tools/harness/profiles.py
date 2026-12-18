#!/usr/bin/env python3
"""Named validation profiles for the centralized harness.

Every profile is a real implementation: either direct calls into sibling
scenario modules or a maintained internal backend command. Unknown
profiles, nonzero commands, exceptions, and prepared-only runs never pass.
"""

from __future__ import annotations

import json
import os
import runpy
import select
import shutil
import signal
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable

from .runtime import REPO_ROOT, ChildExited, PHASES, sibling_root, start_weston, stop_process, tag_failure, use_weston

BACKENDS = REPO_ROOT / "tools" / "harness" / "backends"



CORE_CLIENT_TIMEOUT_SECONDS = 600.0
LOADER_LIVE_TIMEOUT_SECONDS = 600.0
LOADER_PLATFORMS = ("fabric", "neoforge", "forge")


@dataclass
class ProfileContext:
    artifact_dir: Path
    extra_args: list[str] = field(default_factory=list)
    release: bool = False
    timeout_seconds: float | None = None
    stage_timeout_seconds: float | None = None
    platform: str | None = None
    # A named scenario's identity, set by `cmd_run` when the catalog entry
    # declares it. `None` keeps every profile's own default/override semantics.
    scenario_id: str | None = None
    manifest: str | None = None
    # Command evidence accumulated as the profile runs, so failure and
    # interruption receipts keep every command, exit code, and log.
    commands: list[list[str]] = field(default_factory=list)
    exits: list[int | None] = field(default_factory=list)
    logs: list[str] = field(default_factory=list)
    cwds: list[str] = field(default_factory=list)
    client: str = "java"
    include_regression_client: bool = False
    client_evidence: dict[str, Any] = field(default_factory=dict)
    # A backend that owns a different native client can supply its actual pin.
    client_binary: dict[str, Any] | None = None
    plugins_dir: Path | None = None
    windowed: bool = False
    # loader-live can exercise an immutable v2 candidate without building it.
    server_bin: Path | None = None
    # A scenario that failed after starting: its own report (assertions, fixture commands) so the
    # failure receipt can say which assertion failed, not only that the run failed.
    failure_scenario: dict[str, Any] | None = None
    # `--parts N` for a gate that has N independent parts; 1 keeps the single lifecycle.
    parts: int = 1


SPLIT_PART_ENV = "KRASNOKAMEN_SPLIT_PART"


@dataclass(frozen=True)
class SplitPart:
    """One independent part of a split gate: a label plus its selector environment."""

    label: str
    env: dict[str, str] = field(default_factory=dict)


def split_part_label() -> str | None:
    """The part this process was started as, or None for the parent run."""
    return os.environ.get(SPLIT_PART_ENV) or None


def profile_argv(ctx: ProfileContext) -> list[str]:
    """The parent's own profile options, so each child runs the same gate."""
    argv: list[str] = []
    if ctx.release:
        argv.append("--release")
    argv += ["--client", ctx.client]
    if ctx.windowed:
        argv.append("--windowed")
    if ctx.timeout_seconds is not None:
        argv += ["--timeout-seconds", str(ctx.timeout_seconds)]
    if ctx.platform is not None:
        argv += ["--platform", ctx.platform]
    if ctx.plugins_dir is not None:
        argv += ["--plugins-dir", str(ctx.plugins_dir)]
    if ctx.server_bin is not None:
        argv += ["--server-bin", str(ctx.server_bin)]
    argv += list(ctx.extra_args)
    return argv


def _spawn_split(argv: list[str], env: dict[str, str],
                 log_path: Path) -> subprocess.Popen[Any]:
    """Start one split child; its stdout/stderr belong to its own log file."""
    with log_path.open("wb") as handle:
        return subprocess.Popen(argv, cwd=REPO_ROOT, env=env, stdout=handle,
                                stderr=subprocess.STDOUT, start_new_session=True)


def _judge_split_part(part: SplitPart, root: Path, log_path: Path, exit_code: int | None,
                      failures: list[str]) -> dict[str, Any]:
    """One part's receipt: exactly one passed result.json, or a named failure."""
    receipts = sorted(root.glob("*/result.json"))
    block: dict[str, Any] = {"label": part.label, "log": str(log_path), "artifact": None,
                             "status": "missing", "exit": exit_code, "error": None, "details": {}}
    if not receipts:
        failures.append(f"{part.label}: no result.json under {root}")
    elif len(receipts) > 1:
        failures.append(f"{part.label}: {len(receipts)} result.json under {root}")
    else:
        block["artifact"] = str(receipts[0].parent)
        try:
            receipt = json.loads(receipts[0].read_text())
        except (OSError, ValueError) as error:
            failures.append(f"{part.label}: unreadable result.json: {error}")
        else:
            block.update(status=receipt.get("status"), error=receipt.get("error"),
                         details=receipt.get("details") or {})
            if receipt.get("status") != "passed":
                failures.append(f"{part.label}: {receipt.get('status')}: {receipt.get('error')}")
            elif exit_code != 0:
                failures.append(f"{part.label}: exit {exit_code}")
    return block


def _await_split_part(part: SplitPart, root: Path, log_path: Path,
                      proc: subprocess.Popen[Any], failures: list[str],
                      timeout: float, *, started_at: float | None = None) -> dict[str, Any]:
    """Wait for one child with that part's own full timeout, then judge its receipt.

    The budget is measured from this part's *spawn* (`ctx.timeout_seconds`, 3600 s when unset),
    which is also the per-leg timeout each child receives: a shared deadline would hand a later
    sequential leg whatever the earlier one left and false-time-out a healthy run, and an
    await-time deadline would give a queued concurrent part the time its earlier siblings spent
    before it was even started (review item 1, second pass)."""
    deadline = (started_at if started_at is not None else time.monotonic()) + timeout
    remaining = max(1.0, deadline - time.monotonic())
    try:
        exit_code = proc.wait(timeout=remaining)
    except subprocess.TimeoutExpired:
        stop_process(proc)
        exit_code = None
        failures.append(f"{part.label}: timed out after {remaining:.0f}s of its {timeout:.0f}s budget")
    return _judge_split_part(part, root, log_path, exit_code, failures)


def run_split(ctx: ProfileContext, profile: str, parts: list[SplitPart], *,
              sequential: bool = False) -> list[dict[str, Any]]:
    """Run every part as its own `tools.harness run <profile>` child, then judge them.

    `sequential` starts the next part only after the previous receipt is read;
    screens-voice-qa sets it because two overlapping full legs (server, client and Weston
    display each) exceeded one 12 GiB mem-run scope and were OOM-killed before any verdict
    (HARNESS-SCREENS-VOICE-PARTS-OOM). Other split gates keep the concurrent start, which
    their parts fit. Every part gets its own full `ctx.timeout_seconds` budget from its own
    start. The combined verdict is the whole point: a part that fails, exits nonzero, writes
    no receipt or writes more than one fails the split gate."""
    if not parts:
        raise ValueError("a split gate needs at least one part")
    parts_root = ctx.artifact_dir / "parts"
    parts_root.mkdir(parents=True, exist_ok=True)
    base_argv = [sys.executable, "-m", "tools.harness", "run", profile, *profile_argv(ctx)]
    per_part = ctx.timeout_seconds or 3600.0
    blocks: list[dict[str, Any]] = []
    failures: list[str] = []

    def prepare(part: SplitPart) -> tuple[Path, Path, dict[str, str]]:
        root = parts_root / part.label
        root.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ)
        env.update(part.env)
        env[SPLIT_PART_ENV] = part.label
        env["KRASNOKAMEN_VALIDATION_ROOT"] = str(root)
        return root, parts_root / (part.label + ".log"), env

    if sequential:
        for part in parts:
            root, log_path, env = prepare(part)
            spawned = time.monotonic()
            proc = _spawn_split(base_argv, env, log_path)
            blocks.append(_await_split_part(part, root, log_path, proc, failures, per_part,
                                            started_at=spawned))
    else:
        started = []
        for part in parts:
            root, log_path, env = prepare(part)
            spawned = time.monotonic()
            started.append((part, root, log_path, _spawn_split(base_argv, env, log_path), spawned))
        for part, root, log_path, proc, spawned in started:
            blocks.append(_await_split_part(part, root, log_path, proc, failures, per_part,
                                            started_at=spawned))
    if failures:
        raise RuntimeError("split part(s) failed: " + "; ".join(failures))
    return blocks


def _kill_stage_tree(proc: subprocess.Popen[Any]) -> None:
    """Freeze and kill descendants, including those in separate sessions."""
    pending = [proc.pid]
    descriptors: list[int] = []
    try:
        while pending:
            pid = pending.pop()
            try:
                fd = os.pidfd_open(pid)
            except ProcessLookupError:
                continue
            descriptors.append(fd)
            try:
                signal.pidfd_send_signal(fd, signal.SIGSTOP)
            except ProcessLookupError:
                continue
            for children in Path(f"/proc/{pid}/task").glob("*/children"):
                try:
                    pending.extend(int(child) for child in children.read_text().split())
                except FileNotFoundError:
                    pass
        for fd in reversed(descriptors):
            try:
                signal.pidfd_send_signal(fd, signal.SIGKILL)
            except ProcessLookupError:
                pass
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait()
        for fd in descriptors:
            if not select.select([fd], [], [], 5)[0]:
                raise RuntimeError("stage descendant did not exit after SIGKILL")
    finally:
        for fd in descriptors:
            os.close(fd)


def _run_command(
    argv: list[str],
    ctx: ProfileContext,
    log_name: str,
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    phase_name: str | None = None,
) -> dict[str, Any]:
    """Capture command output and preserve evidence even when launch or waiting fails."""
    log_path = ctx.artifact_dir / log_name
    log_path.parent.mkdir(parents=True, exist_ok=True)
    started = time.time()
    ctx.commands.append([str(part) for part in argv])
    ctx.cwds.append(str(cwd or REPO_ROOT))
    ctx.exits.append(None)
    try:
        ctx.logs.append(log_path.relative_to(REPO_ROOT).as_posix())
    except ValueError:
        ctx.logs.append(str(log_path))
    proc = None
    try:
        with log_path.open("wb") as log:
            proc = subprocess.Popen(
                argv,
                cwd=str(cwd or REPO_ROOT),
                env=env if env is not None else os.environ.copy(),
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            print(
                f"[harness] stage={log_name.removesuffix('.log')} starting "
                f"pid={proc.pid} command={' '.join(str(part) for part in argv)} "
                f"log={ctx.logs[-1]}",
                flush=True,
            )
            try:
                returncode = proc.wait(timeout=ctx.stage_timeout_seconds)
            except BaseException:
                _kill_stage_tree(proc)
                raise
    finally:
        if proc is not None:
            ctx.exits[-1] = proc.returncode
    duration_seconds = time.time() - started
    print(
        f"[harness] stage={log_name.removesuffix('.log')} exit={returncode} "
        f"in {duration_seconds:.1f}s log={ctx.logs[-1]}",
        flush=True,
    )
    if returncode != 0:
        error = ChildExited(
            f"{' '.join(str(part) for part in argv)} exited {returncode}; see {log_path}",
            returncode, log_path,
        )
        if phase_name:
            error.failure_phase = phase_name
        raise error
    return {"duration_seconds": duration_seconds}


def _merge_details(into: dict[str, Any], extra: dict[str, Any]) -> dict[str, Any]:
    for key, value in extra.items():
        if key in into and isinstance(into[key], list) and isinstance(value, list):
            into[key].extend(value)
        else:
            into[key] = value
    return into


def _with_backend_mode(argv: list[str], extra: list[str], modes: tuple[str, ...]) -> list[str]:
    if any(token in modes for token in extra):
        return argv + extra
    return argv + ["--run"] + extra


def _prepared_mode(argv: list[str]) -> bool:
    return "--prepare" in argv or "--check" in argv


def _backend_env(ctx: ProfileContext) -> dict[str, str]:
    """Base env for every backend: canonical run dir for child receipts."""
    env = os.environ.copy()
    env["KRASNOKAMEN_VALIDATION_RUN_DIR"] = str(ctx.artifact_dir)
    return env


def _server_binary(ctx: ProfileContext, log_name: str = "server-build.log") -> Path:
    """Resolve a frozen candidate or build the sole server executable."""
    override = os.environ.get("KRASNOKAMEN_SERVER_BINARY")
    if override:
        binary = Path(override).expanduser().resolve()
    else:
        env = os.environ.copy()
        env.setdefault("CARGO_BUILD_JOBS", "3")
        _run_command(
            ["cargo", "build", "--locked", "--bin", "krasnokamen", "-p", "mc-edge"],
            ctx, log_name, env=env, phase_name="server_start",
        )
        target = Path(env.get("CARGO_TARGET_DIR", str(REPO_ROOT / "target")))
        binary = (target if target.is_absolute() else REPO_ROOT / target) / "debug" / "krasnokamen"
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"missing executable server binary: {binary}")
    return binary


# ---------------------------------------------------------------- cargo/jdk


def run_fmt(ctx: ProfileContext) -> dict[str, Any]:
    return _run_command(
        ["cargo", "fmt", "--all", "--", "--check"], ctx, "fmt.log"
    )


def run_clippy(ctx: ProfileContext) -> dict[str, Any]:
    return _run_command(
        ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
        ctx,
        "clippy.log",
    )


def _code_health_summary(report: Path) -> int | None:
    data = json.loads(report.read_text(encoding="utf-8"))
    if not data["complete"]:
        print(f"[harness] code-health analysis incomplete; see {report}", flush=True)
        return None
    # Keep every site in the report. Five branches of one cascade should
    # not hide a second, independently actionable loop from the terminal.
    groups = set()
    count = 0
    for item in data["findings"]:
        if item["severity"] != "warn":
            continue
        count += 1
        key = (item["rule"], item["path"], item["symbol"])
        if item["rule"].startswith("PERF"):
            key += (item["loop_line"], item["receiver"])
        else:
            key += (item["line"],)
        if key not in groups:
            if len(groups) < 5:
                print(item["text"])
            groups.add(key)
    print(f"[harness] code-health warnings={count} groups={len(groups)} report={report}", flush=True)
    return count


def run_code_health(ctx: ProfileContext) -> dict[str, Any]:
    report = ctx.artifact_dir / "code-health.json"
    try:
        details = _run_command(
            ["cargo", "run", "-p", "xtask", "--", "code-health", "--report", str(report)],
            ctx,
            "code-health.log",
        )
    except ChildExited as error:
        # A completed scan with hard failures can still have advisories.
        if error.returncode == 1 and report.is_file():
            _code_health_summary(report)
        raise
    count = _code_health_summary(report)
    if count is None:
        raise RuntimeError(f"code-health analysis incomplete; see {report}")
    details.update(code_health_warnings=count, code_health_report=report.name)
    return details


def _test_scope_memory(
    cgroup_file: Path = Path("/proc/self/cgroup"),
    cgroup_root: Path = Path("/sys/fs/cgroup"),
) -> dict[str, Any]:
    """Read the kernel's exact peak while this transient test scope still exists."""
    try:
        group = next(
            line.removeprefix("0::")
            for line in cgroup_file.read_text().splitlines()
            if line.startswith("0::")
        )
        scope = cgroup_root / group.lstrip("/")
        peak = int((scope / "memory.peak").read_text().strip())
        limit = (scope / "memory.max").read_text().strip()
    except (OSError, StopIteration, ValueError) as error:
        return {"memory_peak_bytes": None, "memory_peak_error": str(error)}
    details = {
        "memory_peak_bytes": peak,
        "memory_limit_bytes": None if limit == "max" else int(limit),
        "memory_cgroup": group,
    }
    try:
        details["memory_events"] = {
            name: int(value)
            for name, value in (
                line.split() for line in (scope / "memory.events").read_text().splitlines()
            )
        }
        details["memory_swap_peak_bytes"] = int(
            (scope / "memory.swap.peak").read_text().strip()
        )
    except (OSError, ValueError) as error:
        details["memory_pressure_error"] = str(error)
    return details


def run_test(ctx: ProfileContext, *, full: bool = False) -> dict[str, Any]:
    # One runner for both the full L2 gate and focused selectors. Nextest rejects
    # unsupported Cargo/libtest arguments rather than changing execution engines.
    non_execution = {"--no-run", "--help", "-h", "--version", "-V"}
    if any(arg in non_execution for arg in ctx.extra_args):
        raise ValueError("the test gate must execute tests; preparation/help flags are unsupported")
    if full and any(arg == "--run-ignored" or arg.startswith("--run-ignored=") for arg in ctx.extra_args):
        raise ValueError("L2 requires the default non-ignored test selection")
    env = os.environ.copy()
    env["NEXTEST_TEST_THREADS"] = env.get(
        "RUST_TEST_THREADS", env.get("NEXTEST_TEST_THREADS", "num-cpus")
    )
    # CI sets KRASNOKAMEN_NEXTEST_PROFILE=ci (short run, slow tests filtered out)
    # for `run test`; the L2 `run correctness` gate always runs the full suite.
    profile = "default" if full else env.get("KRASNOKAMEN_NEXTEST_PROFILE", "default")
    argv = [
        "cargo", "nextest", "run",
        "--profile", profile,
        *(["--ignore-default-filter"] if profile == "default" else []),
        "--no-fail-fast", "--no-tests=fail",
        *(ctx.extra_args or ["--workspace", "--all-targets"]),
    ]
    report = ctx.artifact_dir / "test-junit.xml"
    if full:
        # Nextest's store (`[store] dir`, default `target/nextest`) is relative to the
        # workspace root, not CARGO_TARGET_DIR: mem-run's slot target holds no report.
        source = REPO_ROOT / "target" / "nextest" / profile / "junit.xml"
        # A previous run's report must never stand in for execution in this L2.
        source.unlink(missing_ok=True)
        report.unlink(missing_ok=True)
    try:
        details = _run_command(argv, ctx, "test.log", env=env)
    finally:
        # Nextest also emits results on test failure; retain those row diagnoses.
        if full and source.is_file():
            shutil.copyfile(source, report)
    if full:
        details["nextest_junit"] = str(report)
    details.update(_test_scope_memory())
    details["rust_test_threads_env"] = env.get("RUST_TEST_THREADS")
    details["test_runner"] = "nextest"
    details["nextest_test_threads_env"] = env["NEXTEST_TEST_THREADS"]
    details["nextest_profile"] = profile
    return details


def run_regressions(ctx: ProfileContext) -> dict[str, Any]:
    from . import regressions

    return regressions.run(ctx)


def run_correctness(ctx: ProfileContext) -> dict[str, Any]:
    """The L2 gates, sharing the full nextest execution with Cargo regressions."""
    from . import ledger, regressions

    # Include ledger rows and proofs, which promotion's candidate identity excludes.
    tree = ledger.tree_fingerprint(REPO_ROOT, include_ledger=True)
    plan = regressions.prepare(ctx)
    details: dict[str, Any] = {}
    _merge_details(details, run_fmt(ctx))
    _merge_details(details, run_clippy(ctx))
    _merge_details(details, run_code_health(ctx))
    test_error = None
    try:
        _merge_details(details, run_test(ctx, full=True))
    except Exception as error:
        test_error = error
    try:
        if ledger.tree_fingerprint(REPO_ROOT, include_ledger=True) != tree:
            raise RuntimeError("correctness: source or ledger changed after preflight; rerun on a stable tree")
        _merge_details(details, regressions.execute(ctx, plan, cargo_junit=ctx.artifact_dir / "test-junit.xml"))
    except Exception as error:
        if test_error is not None:
            raise RuntimeError(f"{test_error}; {error}") from error
        raise
    if test_error is not None:
        raise test_error
    return details


def run_build(ctx: ProfileContext) -> dict[str, Any]:
    argv = ["cargo", "build", "--locked", "-p", "mc-edge", "--bin", "krasnokamen"]
    if ctx.release:
        argv.append("--release")
    return _run_command(argv, ctx, "build.log")


def run_java(ctx: ProfileContext) -> dict[str, Any]:
    loader = sibling_root("loader")
    return _run_command(
        [
            str(loader / "gradlew"),
            "--no-daemon",
            "--console=plain",
            "--continue",
            ":bridge-core:test",
            ":java-agent:test",
            ":loader-core:test",
            ":loader-fabric:test",
            ":loader-neoforge:test",
            ":loader-forge:test",
        ],
        ctx,
        "java.log",
        cwd=loader,
    )


def run_fixture_check(ctx: ProfileContext) -> dict[str, Any]:
    return _run_command(
        ["bash", "tools/build-loader-live-gate-fixture.sh", "--check"],
        ctx,
        "fixture-check.log",
    )

def _run_first_party_gate(ctx: ProfileContext, profile: str) -> dict[str, Any]:
    plugins_root = sibling_root("plugins")
    argv = [
        sys.executable,
        str(plugins_root / "tools" / "run_integration.py"),
        profile,
        "--core-root",
        str(REPO_ROOT),
        "--artifact-dir",
        str(ctx.artifact_dir),
    ]
    if profile == "standard-pack" and "--real-client" in ctx.extra_args:
        argv.extend(["--real-client", "--timeout-seconds", str(
            ctx.timeout_seconds or CORE_CLIENT_TIMEOUT_SECONDS
        )])
    return _run_command(
        argv, ctx, f"{profile}.log", cwd=plugins_root, env=_backend_env(ctx)
    )


def run_standard_pack(ctx: ProfileContext) -> dict[str, Any]:
    return _run_first_party_gate(ctx, "standard-pack")


def run_installer(ctx: ProfileContext) -> dict[str, Any]:
    return _run_command(
        ["bash", str(BACKENDS / "installer.sh")] + ctx.extra_args,
        ctx,
        "installer.log",
        env=_backend_env(ctx),
    )




def run_survival(ctx: ProfileContext) -> dict[str, Any]:
    """One ordinary survival scenario, driven over MCP for either client."""
    from .backends import gameplay

    return gameplay.run(ctx)
def run_title_connect(ctx: ProfileContext) -> dict[str, Any]:
    """No-`--server` Title/connect windowed proof for the native client."""
    from .backends import title_connect

    return title_connect.run(ctx)

def run_singleplayer_regressions(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import singleplayer_regressions

    return singleplayer_regressions.run(ctx)


def run_weak_first_view(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import weak_first_view

    return weak_first_view.run(ctx)


def run_dialogs(ctx: ProfileContext) -> dict[str, Any]:
    """Server-driven dialog round trip (show_dialog -> custom_click_action) on the native client."""
    from .backends import dialogs

    return dialogs.run(ctx)


def run_admin_commands(ctx: ProfileContext) -> dict[str, Any]:
    """Vanilla /tellraw, /title, /bossbar, /tick and /locate observed through the native client."""
    from .backends import admin_commands

    return admin_commands.run(ctx)


def run_anti_xray(ctx: ProfileContext) -> dict[str, Any]:
    """Anti-xray gate: enclosed ores are absent from the native client's world until exposed."""
    from .backends import anti_xray

    return anti_xray.run(ctx)


def run_join_lag_gate(ctx: ProfileContext) -> dict[str, Any]:
    """Edge pump lagging behind the tick: joins, the stall watch and an anti-xray border reveal on native clients."""
    from .backends import join_lag

    return join_lag.run(ctx)


def run_composter_chance(ctx: ProfileContext) -> dict[str, Any]:
    """Graphical hopper-fed wheat-seed composter probability gate."""
    from .backends import composter_chance

    return composter_chance.run(ctx)


def run_chat_visibility(ctx: ProfileContext) -> dict[str, Any]:
    """Graphical chat-visibility gate: a proxy sets the real client's chat mode, the client shows what the server sent."""
    from .backends import chat_visibility

    return chat_visibility.run(ctx)

def run_screen_share(ctx: ProfileContext) -> dict[str, Any]:
    """Graphical screen-sharing gate: two native clients, F8 withdraws an unanswered request."""
    from .backends import screen_share

    return screen_share.run(ctx)


def run_datapack_reload(ctx: ProfileContext) -> dict[str, Any]:
    """Graphical datapack hot-reload recipe gate (enable and disable without a restart)."""
    from .backends import datapack_reload

    return datapack_reload.run(ctx)


def run_atm_structures(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import atm_structures

    return atm_structures.run(ctx)

def run_atm_full(ctx: ProfileContext) -> dict[str, Any]:
    from . import atm_full

    return atm_full.run(ctx)



def run_block_log(ctx: ProfileContext) -> dict[str, Any]:
    """Block-log gate: grief, /co rollback, restart and /co restore on the native client."""
    from .backends import block_log

    return block_log.run(ctx)

def run_chisel(ctx: ProfileContext) -> dict[str, Any]:
    """Chisel native block tools or plain Java optional-bundle admission."""
    from .backends import chisel

    return chisel.run(ctx)
def run_village_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Issue #1 settlement acceptance on the native client (windowed for evidence)."""
    from .backends import village_qa

    return village_qa.run(ctx)


def run_village_break(ctx: ProfileContext) -> dict[str, Any]:
    """BREAKER GLUE (BreakIssue1x11): ISSUE-1-11 attacks on the village-qa fixture."""
    from .backends import village_break

    return village_break.run(ctx)


def run_village_autonomy_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Generated-village autonomy: ownerless growth, no-give building, claim fencing (native)."""
    from .backends import village_autonomy_qa

    return village_autonomy_qa.run(ctx)

def run_civilization_seed_qa(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import village_autonomy_qa

    return village_autonomy_qa.run(ctx, civilization=True)


def run_village_owner_order_qa(ctx: ProfileContext) -> dict[str, Any]:
    """D8 parallel sites/queue/restart; negative control: own tree/pin with MAX_PROJECTS=1."""
    from .backends import village_autonomy_qa

    return village_autonomy_qa.run(ctx, owner_order=True)



def run_scene_shot(ctx: ProfileContext) -> dict[str, Any]:
    from . import battle_owner_acceptance

    if ctx.scenario_id in battle_owner_acceptance.OWNER_SCENES:
        return battle_owner_acceptance.run_scene(ctx)
    from .backends import scene_shot

    return scene_shot.run(ctx)


def run_settlement_map_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Settlement map dialog judged from a real native or vanilla-Java client's screenshots."""
    from .backends import settlement_map_qa

    return settlement_map_qa.run(ctx)


def run_settlement_quickwins_horizon(ctx: ProfileContext) -> dict[str, Any]:
    """The settlement quick-wins walk on the pinned Horizon client, owned by the harness lifecycle."""
    from .backends import settlement_quickwins_horizon

    return settlement_quickwins_horizon.run(ctx)


def run_claim_only_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Claim/fencing/restart checklist on a settled autonomous world (native)."""
    from .backends import claim_only_qa

    return claim_only_qa.run(ctx)

def run_screens_voice_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Screen sharing and SVC/native voice through Krasnokamen with native and Fabric clients."""
    from .backends import screens_voice_qa

    return screens_voice_qa.run(ctx)


def run_buildings_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Millenaire buildings: every blueprint L1..N built by a real Builder, block-match + function (native)."""
    from .backends import buildings_qa

    return buildings_qa.run(ctx)


def run_army_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Millenaire army: barracks L1/L2 slots, dialog-only recruit/order/dismiss, combat, adversarial, restart (native)."""
    from .backends import army_qa

    return army_qa.run(ctx)

def run_autocraft_qa(ctx: ProfileContext) -> dict[str, Any]:
    """Settlement autocraft: dialog-ordered dependency chain, refusals, restart, exact stock (native)."""
    from .backends import autocraft_qa

    return autocraft_qa.run(ctx)

def run_core_client(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import client_probes

    return client_probes.run(ctx, "core-client")


def run_inventory(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import client_probes

    return client_probes.run(ctx, "inventory")


def run_entities(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import client_probes

    return client_probes.run(ctx, "entities")


def run_native_lifecycle(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import client_probes

    return client_probes.run(ctx, "native-lifecycle")


def run_native_logical(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import native_logical

    return native_logical.run(ctx)


def run_pause_empty(ctx: ProfileContext) -> dict[str, Any]:
    """Empty-server pause: frozen tick, console save, status and protocol join resume."""
    from .backends import pause_empty

    return pause_empty.run(ctx)

def run_horizon_lod(ctx: ProfileContext) -> dict[str, Any]:
    """Protocol-level horizon:lod acceptance (Offer, stored tiles, refusals, off switch)."""
    from .backends import horizon_lod

    return horizon_lod.run(ctx)


def run_horizon_lod_live(ctx: ProfileContext) -> dict[str, Any]:
    """Real Horizon client acceptance of horizon:lod far terrain, with its OFF control."""
    from .backends import horizon_lod_live

    return horizon_lod_live.run(ctx)


def run_fauna_float(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import fauna_float

    return fauna_float.run(ctx)


def run_mob_footsteps(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import mob_footsteps

    return mob_footsteps.run(ctx)


def run_actor_mining_audio(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import actor_mining_audio

    return actor_mining_audio.run(ctx)


def run_item_merge(ctx: ProfileContext) -> dict[str, Any]:
    """Real item consolidation followed by hopper transfer observed from a chest."""
    from .backends import item_merge

    return item_merge.run(ctx)


def run_graves(ctx: ProfileContext) -> dict[str, Any]:
    """Death custody proven on the saved world: barrel contents, no inventory or drop copy."""
    from .backends import graves

    return graves.run(ctx)


def run_native_scale(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import native_scale

    return native_scale.run(ctx)


def validate_loader_live_args(ctx: ProfileContext) -> str:
    platform = ctx.platform or _flag_value(ctx.extra_args, "--platform")
    if platform not in LOADER_PLATFORMS:
        raise RuntimeError(
            f"loader-live requires --platform {'|'.join(LOADER_PLATFORMS)}, "
            f"got {platform!r}"
        )
    if ctx.server_bin is None or ctx.plugins_dir is None:
        raise ValueError("loader-live requires --server-bin and --plugins-dir")
    if ctx.scenario_id is None:
        raise ValueError("loader-live requires a named scenario")
    return platform


def run_loader_live(ctx: ProfileContext) -> dict[str, Any]:
    from . import loader

    platform = validate_loader_live_args(ctx)
    from .backends.gameplay import prepare_operator_fixture

    prepare_operator_fixture(ctx, [loader.USERNAMES[platform]])
    details: dict[str, Any] = {}
    timeout = ctx.timeout_seconds or LOADER_LIVE_TIMEOUT_SECONDS
    if ctx.scenario_id == "loader-fabric-mixed-interaction":
        from .mixed_interaction import run_candidate

        if platform != "fabric":
            raise ValueError("mixed interaction requires Fabric")
        return run_candidate(ctx, timeout)
    if ctx.scenario_id == "loader-fabric-mixed-version-build":
        from .loader_mixed_version import run_candidate

        if platform != "fabric":
            raise ValueError("mixed-version build gate requires Fabric")
        return run_candidate(ctx, timeout)
    scenario = None
    if ctx.scenario_id == "loader-v2-settlements-smoke":
        from .loader_settlements import run

        scenario = {"run": run}
    elif ctx.scenario_id == "loader-fabric-screen-admission":
        from .loader_screen_admission import run

        scenario = {"run": run}
    elif ctx.scenario_id is not None:
        # Named first-party scenarios normally live beside their sibling package.
        plugins_root = sibling_root("plugins")
        scenario = runpy.run_path(str(plugins_root / "tools" / f"{ctx.scenario_id}.py"))
    result = loader.run(
        platform, timeout, ctx.artifact_dir, scenario,
        server_bin=ctx.server_bin,
        plugins_dir=ctx.plugins_dir,
        client_ready_timeout_seconds=PROFILES["loader-live"]["client_ready_timeout_seconds"],
    )
    details["scenario"] = result
    if result.get("passed") is not True:
        raise RuntimeError(f"loader-live scenario did not pass: {result}")
    return details

def _flag_value(args: list[str], flag: str) -> str | None:
    for index, token in enumerate(args):
        if token == flag and index + 1 < len(args):
            return args[index + 1]
        if token.startswith(flag + "="):
            return token[len(flag) + 1 :]
    return None


_REGRESSION_MODES = ("--check", "--prepare", "--run", "--validate-run")


def _regression_env(ctx: ProfileContext) -> dict[str, str]:
    env = _backend_env(ctx)
    env.setdefault("KRASNOKAMEN_REAL_CLIENT_RUN_ROOT", str(ctx.artifact_dir / "regression"))
    if ctx.timeout_seconds is not None:
        seconds = int(ctx.timeout_seconds)
        if seconds <= 0 or seconds != ctx.timeout_seconds:
            raise ValueError("regression, playable and replay require a positive whole-second timeout")
        env["KRASNOKAMEN_REAL_CLIENT_TIMEOUT_SECONDS"] = str(seconds)
    return env


def _run_client_backend(
    argv: list[str], ctx: ProfileContext, log_name: str, *, env: dict[str, str]
) -> dict[str, Any]:
    if not any(mode in argv for mode in ("--run", "--real-client", "--all")):
        return _run_command(argv, ctx, log_name, env=env, phase_name=None)
    weston, display, display_log = start_weston(ctx.artifact_dir)
    try:
        use_weston(env, display)
        result = _run_command(argv, ctx, log_name, env=env, phase_name=None)
        result["display"] = display
        return result
    finally:
        stop_process(weston)
        display_log.close()
        ctx.logs.append(str(display_log.name))


def run_regression(ctx: ProfileContext) -> dict[str, Any]:
    argv = _with_backend_mode(
        ["bash", str(BACKENDS / "regression.sh")], ctx.extra_args, _REGRESSION_MODES
    )
    details = _run_client_backend(argv, ctx, "regression.log", env=_regression_env(ctx))
    details["mode"] = "prepared" if _prepared_mode(argv) else "run"
    return details


def run_playable(ctx: ProfileContext) -> dict[str, Any]:
    env = _regression_env(ctx)
    env.setdefault(
        "KRASNOKAMEN_REAL_CLIENT_MANIFEST", "docs/playable/real-client-playable-loop.json"
    )
    env.setdefault("KRASNOKAMEN_REAL_CLIENT_SERVER_CONFIG", "playable.toml")
    env.setdefault("KRASNOKAMEN_REAL_CLIENT_FRESH_WORLD", "1")
    env.setdefault(
        "KRASNOKAMEN_REAL_CLIENT_AGENT_SCENARIO", "playable-04-twenty-minute-survival-loop"
    )
    env.setdefault("KRASNOKAMEN_REAL_CLIENT_TIMEOUT_SECONDS", "1500")
    argv = _with_backend_mode(
        ["bash", str(BACKENDS / "regression.sh")], ctx.extra_args, _REGRESSION_MODES
    )
    details = _run_client_backend(argv, ctx, "playable.log", env=env)
    details["mode"] = "prepared" if _prepared_mode(argv) else "run"
    return details


def run_replay(ctx: ProfileContext) -> dict[str, Any]:
    env = _regression_env(ctx)
    # A named scenario binds its declared identity; a bare profile run keeps the
    # documented environment overrides (setdefault, not assignment).
    if ctx.manifest is not None:
        env["KRASNOKAMEN_REAL_CLIENT_MANIFEST"] = ctx.manifest
    else:
        env.setdefault(
            "KRASNOKAMEN_REAL_CLIENT_MANIFEST",
            "docs/real-client-regression/manifests/core-replay-seed-81.json",
        )
    if ctx.scenario_id is not None:
        env["KRASNOKAMEN_REAL_CLIENT_AGENT_SCENARIO"] = ctx.scenario_id
    else:
        env.setdefault("KRASNOKAMEN_REAL_CLIENT_AGENT_SCENARIO", "core-actions-seed-81")
    env.setdefault("KRASNOKAMEN_REAL_CLIENT_FRESH_WORLD", "1")
    env.setdefault("KRASNOKAMEN_REAL_CLIENT_TIMEOUT_SECONDS", "180")
    argv = _with_backend_mode(
        ["bash", str(BACKENDS / "regression.sh")], ctx.extra_args, _REGRESSION_MODES
    )
    details = _run_client_backend(argv, ctx, "replay.log", env=env)
    details["mode"] = "prepared" if _prepared_mode(argv) else "run"
    return details


def run_oracle(ctx: ProfileContext) -> dict[str, Any]:
    """Without --run this is readiness-only (blocked/degraded), never a pass."""
    env = _backend_env(ctx)
    env.setdefault("M79_ORACLE_REPORT_DIR", str(ctx.artifact_dir / "oracle"))
    argv = ["bash", str(BACKENDS / "oracle.sh")] + ctx.extra_args
    details = _run_command(argv, ctx, "oracle.log", env=env)
    details["mode"] = "run" if "--run" in argv else "prepared"
    return details


def run_oracle_check(ctx: ProfileContext) -> dict[str, Any]:
    env = _backend_env(ctx)
    env.setdefault("M79_ORACLE_CHECK_ROOT", str(ctx.artifact_dir / "oracle-check"))
    return _run_command(
        ["bash", str(BACKENDS / "oracle_check.sh")] + ctx.extra_args,
        ctx,
        "oracle-check.log",
        env=env,
    )




def run_protocol_matrix(ctx: ProfileContext) -> dict[str, Any]:
    from .backends.protocol_matrix import run
    return run(ctx)


def run_matrix_random(ctx: ProfileContext) -> dict[str, Any]:
    from .backends.matrix_random import run
    return run(ctx)


def run_java_matrix(ctx: ProfileContext) -> dict[str, Any]:
    from .backends.java_matrix import run
    return run(ctx)


def run_native_matrix(ctx: ProfileContext) -> dict[str, Any]:
    from .backends.native_matrix import run
    return run(ctx)


def run_catalog_load(ctx: ProfileContext) -> dict[str, Any]:
    """Explicit release artifacts; fixture preparation uses public v2 commands."""
    extra = ctx.extra_args[1:] if ctx.extra_args[:1] == ["--"] else ctx.extra_args
    details = _run_command(
        [sys.executable, "-m", "tools.harness.backends.catalog_load",
         "--out", str(ctx.artifact_dir / "catalog-load")] + extra,
        ctx, "catalog-load.log", env=_backend_env(ctx),
    )
    final_event = json.loads((ctx.artifact_dir / "catalog-load.log").read_text().splitlines()[-1])
    receipt_path = Path(final_event["receipt"])
    backend = json.loads(receipt_path.read_text())
    details.update({"backend_receipt": str(receipt_path), "backend_outcome": backend["outcome"],
                    "scenario_outcomes": backend["results"]})
    if backend["smoke_only"] or backend["outcome"] != "PASS":
        details["mode"] = "prepared"
    return details


def run_battle_crash(ctx: ProfileContext) -> dict[str, Any]:
    extra = ctx.extra_args[1:] if ctx.extra_args[:1] == ["--"] else ctx.extra_args
    receipt = ctx.artifact_dir / "battle-crash" / "campaign.json"
    try:
        details = _run_command(
            [sys.executable, "-m", "tools.harness.battle_crash",
             "--out", str(receipt.parent), *extra],
            ctx, "battle-crash.log", env=_backend_env(ctx),
        )
    except BaseException:
        if receipt.exists():
            ctx.failure_scenario = json.loads(receipt.read_text())
        raise
    details["campaign"] = json.loads(receipt.read_text())
    return details


def run_transit_crash(ctx: ProfileContext) -> dict[str, Any]:
    """Migration transit SIGKILL cuts (tools/harness/transit_crash.py) on a pinned binary."""
    extra = ctx.extra_args[1:] if ctx.extra_args[:1] == ["--"] else ctx.extra_args
    out = ctx.artifact_dir / "transit-crash"
    name = "negative-control.json" if "--control" in extra else "transit-crash.json"
    try:
        details = _run_command(
            [sys.executable, "-m", "tools.harness.transit_crash", "--out", str(out), *extra],
            ctx, "transit-crash.log", env=_backend_env(ctx),
        )
    except BaseException:
        if (out / name).exists():
            ctx.failure_scenario = json.loads((out / name).read_text())
        raise
    details["campaign"] = json.loads((out / name).read_text())
    return details


def run_server_load_profile(ctx: ProfileContext) -> dict[str, Any]:
    """Always capture stacks, exact tick budgets and neighbour receipts."""
    extra = ctx.extra_args[1:] if ctx.extra_args[:1] == ["--"] else ctx.extra_args
    out = ctx.artifact_dir / "server-load-profile"
    wrapper = [sys.executable, str(REPO_ROOT / "tools/harness/server_load_profile.py"),
               "--capture", "--out", str(out), "--"]
    import shlex
    extra = [part.replace("{out}", str(out)).replace("{wrapper}", shlex.join(wrapper)) for part in extra]
    details = _run_command(
        [sys.executable, "-m", "tools.harness.server_load_profile", "--out", str(out), *extra],
        ctx, "server-load-profile.log", env=_backend_env(ctx),
    )
    details["profile"] = json.loads((out / "profile-result.json").read_text())
    return details


def run_quirk_parity(ctx: ProfileContext) -> dict[str, Any]:
    """Vanilla differential oracle: Krasnokamen replayed against the recorded vanilla corpus.

    A first extra argument `record`, `re-record` or `verify` selects that oracle command instead
    of the replay gate (docs/QUIRK_PARITY.md)."""
    extra = ctx.extra_args[1:] if ctx.extra_args[:1] == ["--"] else ctx.extra_args
    command, extra = (extra[0], extra[1:]) if extra[:1] and extra[0] in ("record", "re-record", "verify") \
        else ("replay", extra[1:] if extra[:1] == ["replay"] else extra)
    out = ctx.artifact_dir / "quirk-parity"
    argv = [sys.executable, "-m", "tools.harness.quirk_parity", command]
    if command != "verify":
        argv += ["--out", str(out)]
    try:
        return _run_command(argv + extra, ctx, "quirk-parity.log", env=_backend_env(ctx))
    finally:  # the verdicts and mismatch ids reach result.json on failure as well
        if command != "verify" and (out / "receipt.json").is_file():
            receipt = json.loads((out / "receipt.json").read_text())
            rows = receipt.get("scenarios", receipt.get("cases", []))
            ctx.client_evidence["quirk_parity"] = {
                "command": command, "receipt": str(out / "receipt.json"), "status": receipt["status"],
                "error": receipt.get("error"), "cases": {row["id"]: row["status"] for row in rows},
                "mismatches": [{key: row[key] for key in ("mismatch_id", "case", "path", "status")}
                               for row in receipt.get("mismatches", [])],
            }


def run_constantinople(ctx: ProfileContext) -> dict[str, Any]:
    """Functional imported-city fixture; no throughput or performance verdict."""
    extra = ctx.extra_args[1:] if ctx.extra_args[:1] == ["--"] else ctx.extra_args
    native = "--native" in extra
    extra = [argument for argument in extra if argument != "--native"]
    details = _run_command(
        [sys.executable, "-m", "tools.coreperf.constantinople", "native-smoke" if native else "smoke",
         "--out", str(ctx.artifact_dir / "constantinople")] + extra,
        ctx, "constantinople.log", env=_backend_env(ctx),
    )
    final_event = json.loads((ctx.artifact_dir / "constantinople.log").read_text().splitlines()[-1])
    details.update({"fixture_receipt": final_event["receipt"], "performance_claim": False})
    return details



def run_seed_review(ctx: ProfileContext) -> dict[str, Any]:
    try:
        details = _run_command(
            ["python3", "-m", "tools.harness.backends.seed_review"] + ctx.extra_args,
            ctx,
            "seed-review.log",
            env=_backend_env(ctx),
        )
    except ChildExited as error:
        result_path = ctx.artifact_dir / "seed-review" / "result.json"
        try:
            failure_phase = json.loads(result_path.read_text()).get("failure_phase")
        except (OSError, ValueError, AttributeError):
            failure_phase = None
        if failure_phase in PHASES:
            tag_failure(error, failure_phase)
        raise
    details["mode"] = "prepared" if _prepared_mode(ctx.extra_args) else "run"
    return details


def run_seed_contact_sheet(ctx: ProfileContext) -> dict[str, Any]:
    """Capture preparation for the seed contact sheet; never a gameplay pass."""
    details = _run_command(
        ["python3", str(BACKENDS / "seed_contact_sheet.py")] + ctx.extra_args,
        ctx,
        "seed-contact-sheet.log",
        env=_backend_env(ctx),
    )
    details["mode"] = "prepared"
    return details


def run_bucket_resync(ctx: ProfileContext) -> dict[str, Any]:
    details = _run_client_backend(
        ["bash", str(BACKENDS / "bucket_resync.sh")] + (ctx.extra_args or ["--real-client"]),
        ctx,
        "bucket-resync.log",
        env=_backend_env(ctx),
    )
    details["mode"] = "prepared" if _prepared_mode(ctx.extra_args) else "run"
    return details


def run_harness_check(ctx: ProfileContext) -> dict[str, Any]:
    _run_command(
        [sys.executable, "-m", "unittest", "tools.harness.test_harness", "tools.harness.test_regressions"],
        ctx,
        "harness-tests.log",
    )
    for backend in sorted(BACKENDS.glob("*.sh")):
        _run_command(["bash", "-n", str(backend)], ctx, f"syntax-{backend.stem}.log")
    return {}


def run_dh_gate(ctx: ProfileContext) -> dict[str, Any]:
    """Run the real Java/DH protocol-16 baseline with fail-closed prerequisites."""
    from .backends import dh_gate

    return dh_gate.run(ctx)


def run_java_battle(ctx: ProfileContext) -> dict[str, Any]:
    """Delegate Java battle observations to the sibling that owns Java scenarios."""
    if ctx.client != "java" or ctx.platform not in ("fabric", "neoforge"):
        raise ValueError("java-battle-functional requires --client java --platform fabric|neoforge")
    driver = sibling_root("loader") / "tools" / "battle_scenario.py"
    extra = ctx.extra_args
    if ctx.scenario_id == "java-battle-end-camera":
        import hashlib

        if ctx.platform != "neoforge" or extra:
            raise ValueError("java-battle-end-camera requires NeoForge and its registered inputs")
        binary = Path(os.environ["KRASNOKAMEN_SERVER_BINARY"]).resolve(strict=True)
        with binary.open("rb") as source:
            ctx.client_evidence.update(server_binary_path=str(binary),
                                       server_binary_sha256=hashlib.file_digest(source, "sha256").hexdigest())
        extra = ["--pin", str(binary.parent), "--recorder", os.environ["KRASNOKAMEN_CLIENT_BINARY"],
                 "--recorder-data", os.environ["KRASNOKAMEN_BATTLE_RECORDER_DATA"],
                 "--world", os.environ["KRASNOKAMEN_BATTLE_WORLD"],
                 "--pack-root", os.environ["KRASNOKAMEN_BATTLE_PACK_ROOT"],
                 "--seed", "46", "--duration", "150", "--late-capture"]
        hit_counter = os.environ.get("KRASNOKAMEN_BATTLE_HIT_COUNTER")
        if hit_counter:
            extra.extend(["--hit-counter", hit_counter])
    report_path = ctx.artifact_dir / "java-battle.json"
    try:
        _run_command([sys.executable, str(driver), "--repo-root", str(REPO_ROOT),
                      "--artifact-dir", str(ctx.artifact_dir), "--platform", ctx.platform,
                      *extra], ctx, "java-battle-driver.log")
    except ChildExited as error:
        if ctx.scenario_id == "java-battle-end-camera" and error.returncode == 1:
            # The Loader reports this assertion before returning 1. Other exits
            # (including client startup failures) are not camera evidence.
            try:
                failed = json.loads(report_path.read_text())
            except (OSError, ValueError):
                failed = None
            message = "java-battle-end-camera assertion failed: server_alive_before_capture"
            if (isinstance(failed, dict) and failed.get("functional_passed") is False
                    and failed.get("error") == f"RuntimeError: {message}"):
                raise AssertionError(message) from error
            setup = "java-battle-end-camera assertion failed: pre_capture_setup"
            if (isinstance(failed, dict) and failed.get("functional_passed") is False
                    and failed.get("checks", {}).get("pre_capture_setup") is False
                    and failed.get("error", "").startswith(f"RuntimeError: {setup} (")):
                raise AssertionError(setup) from error
            frame = "raised_shield_in_frame"
            if (isinstance(failed, dict) and failed.get("functional_passed") is False
                    and failed.get("checks", {}).get(frame) is False
                    and failed.get("error", "").startswith(f"RuntimeError: {frame}: selected guard ")):
                ctx.failure_scenario = {"assertions": {frame: False}, "error": failed["error"]}
                raise AssertionError(f"java-battle-end-camera assertion failed: {frame}") from error
        raise
    result = json.loads(report_path.read_text())
    if not result.get("functional_passed"):
        raise RuntimeError(f"Java battle functional gate failed: {result.get('error', result)}")
    if ctx.scenario_id == "java-battle-end-camera":
        checks = result.get("checks", {})
        if checks.get("late_camera_capture") is not True:
            raise AssertionError("java-battle-end-camera assertion failed: late_camera_capture")
        if checks.get("raised_shield_in_frame") is not True:
            raise RuntimeError("java-battle-end-camera: missing same-frame raised shield proof")
    return result


def run_battle_crash_recovery(ctx: ProfileContext) -> dict[str, Any]:
    """SIGKILL battle recovery with real Horizon clients: kit census, runner handoff, auth-locked roles."""
    from .backends import battle_recovery

    return battle_recovery.run(ctx)


def run_battle_live(ctx: ProfileContext) -> dict[str, Any]:
    """One small staged battle with a real holder and a bound spectator (respawn and camera rebind)."""
    from .backends import battle_live

    return battle_live.run(ctx)


def run_battle_dismount(ctx: ProfileContext) -> dict[str, Any]:
    """A rider whose horse is killed mid-charge must walk, not keep a charge-sized drive."""
    from .backends import battle_dismount

    return battle_dismount.run(ctx)


def run_battle_cavalry_yaw(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import battle_cavalry_yaw

    return battle_cavalry_yaw.run(ctx)


def run_battle_foot_steering(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import battle_foot_steering

    return battle_foot_steering.run(ctx)


def run_battle_holder_cave(ctx: ProfileContext) -> dict[str, Any]:
    from .backends import battle_holder_cave

    return battle_holder_cave.run(ctx)


def run_spider_contact(ctx: ProfileContext) -> dict[str, Any]:
    from . import spider_contact

    return spider_contact.run(ctx)


Profile = Callable[[ProfileContext], dict[str, Any]]

PROFILES: dict[str, dict[str, Any]] = {
    "regressions": {
        "scope": "harness",
        "description": "Run all executable Cargo checks in the bug ledger",
        "run": run_regressions,
    },
    "regressions-client": {
        "scope": "harness",
        "description": "Run bug ledger Cargo and real-client checks",
        "run": run_regressions,
    },
    "harness-check": {
        "scope": "harness",
        "description": "Real process/receipt regression tests and private shell-engine syntax",
        "run": run_harness_check,
    },
    "correctness": {
        "scope": "rust",
        "description": "L2 gates: fmt, clippy, code-health, nextest workspace/all-target tests",
        "run": run_correctness,
    },
    "fmt": {
        "scope": "rust",
        "description": "cargo fmt --all -- --check",
        "run": run_fmt,
    },
    "clippy": {
        "scope": "rust",
        "description": "cargo clippy --workspace --all-targets -- -D warnings",
        "run": run_clippy,
    },
    "code-health": {
        "scope": "rust",
        "description": "cargo run -p xtask -- code-health",
        "run": run_code_health,
    },
    "test": {
        "scope": "rust",
        "description": "cargo nextest run --workspace --all-targets (Criterion test mode); trailing selectors use nextest",
        "run": run_test,
    },
    "build": {
        "scope": "rust",
        "description": "cargo build --locked -p mc-edge --bin krasnokamen; --release selects release",
        "run": run_build,
    },
    "java": {
        "scope": "loader",
        "description": "Gradle bridge/agent/loader module tests",
        "run": run_java,
    },
    "fixture-check": {
        "scope": "loader",
        "description": "verify the reproducible Loader fixture (--check)",
        "run": run_fixture_check,
    },
    "standard-pack": {
        "scope": "plugins",
        "description": "rebuild and byte-verify the explicit first-party standard-pack sibling",
        "run": run_standard_pack,
    },
    "installer": {
        "scope": "release",
        "description": "installer self-test backend",
        "run": run_installer,
    },
    "survival": {
        "scope": "real-client",
        "description": "Shared MCP survival mining, pickup and placement (--client java|native)",
        "run": run_survival,
    },
    "title-connect": {
        "scope": "real-client",
        "description": "Native Title → Multiplayer → Direct Connect, type address+name, join and disconnect back to Title (--client native, windowed for screenshots)",
        "run": run_title_connect,
    },
    "singleplayer-regressions": {
        "scope": "real-client",
        "description": "Graphical singleplayer interrupted-start, held-lease and weak-hardware regressions",
        "run": run_singleplayer_regressions,
    },
    "village-break": {
        "scope": "real-client",
        "description": "BREAKER GLUE: ISSUE-1-11 sleep/job attacks on the village-qa fixture",
        "run": run_village_break,
    },
    "village-qa": {
        "scope": "real-client",
        "description": "Issue #1 settlement acceptance: house/workshop/storage/mine/camp, bind, door/sleep/harvest/mine/lumber PASS-FAIL (native --client, windowed for screenshots)",
        "run": run_village_qa,
    },
    "weak-first-view": {
        "scope": "real-client",
        "description": "Fresh memory/CPU-capped dedicated server to a presented native-client view",
        "run": run_weak_first_view,
    },
    "village-autonomy-qa": {
        "scope": "real-client",
        "description": "Generated-village autonomy: walk-to-village adoption, unfunded Storage L1 + House L1, dialog claim, second-claim refusal (native --client, windowed for screenshots)",
        "run": run_village_autonomy_qa,
    },
    "civilization-seed-qa": {
        "scope": "real-client",
        "description": "Claim a generated village and observe growth after player-deposited founding stock (native, windowed)",
        "run": run_civilization_seed_qa,
    },
    "village-owner-order-qa": {
        "scope": "real-client",
        "description": "D8: funded later order, unfunded head fence, two advancing sites, map, restart, MAX_ORDERS and indexed cancel; control uses its own one-project tree/pin (native, windowed)",
        "run": run_village_owner_order_qa,
    },
    "scene-shot": {
        "scope": "real-client",
        "description": "Scripted windowed native or vanilla-Java (--client java, rendering oracle) scene captures on an isolated world",
        "run": run_scene_shot,
    },
    "spider-contact-qa": {
        "scope": "real-client",
        "description": "Java 26.3 spider contact and grounded lunges: both species, frozen-tick health/position samples and rendered frames",
        "run": run_spider_contact,
    },
    "settlement-map-qa": {
        "scope": "real-client",
        "description": "Settlement map dialog: territory and viewer on an empty town, a certified Storage after Refresh, Back to main; judged from client screenshots (--client native|java --windowed)",
        "run": run_settlement_map_qa,
    },
    "settlement-quickwins-horizon": {
        "scope": "real-client",
        "description": "Settlement quick wins walk on the pinned Horizon client (offscreen, harness Weston): dashboard, map, storage, certify, order, receipt; harness-owned processes and receipt",
        "run": run_settlement_quickwins_horizon,
    },
    "claim-only-qa": {
        "scope": "real-client",
        "description": "Claim/fencing/restart checklist on a settled autonomous world (native --client, windowed)",
        "run": run_claim_only_qa,
    },
    "screens-voice-qa": {
        "scope": "real-client",
        "description": "Screen sharing consent/audio/respawn and SVC proximity/group voice with native, Fabric Loader and Fabric SVC clients on the private audio graph (native --client, windowed)",
        "run": run_screens_voice_qa,
    },
    "buildings-qa": {
        "scope": "real-client",
        "description": "Millenaire buildings: every blueprint L1..N built by a real Builder, block-match + function (native --client, windowed for screenshots)",
        "run": run_buildings_qa,
    },
    "army-qa": {
        "scope": "real-client",
        "description": "Millenaire army: barracks L1/L2 recruit slots, dialog-only orders, combat, adversarial, restart (native --client, windowed for screenshots)",
        "run": run_army_qa,
    },
    "autocraft-qa": {
        "scope": "real-client",
        "description": "Settlement autocraft: New order with missing ingredients plans and runs a real dependency chain; raw-material and cycle refusals; restart mid-chain; exact stock (native --client, windowed for screenshots)",
        "run": run_autocraft_qa,
    },
    "dialogs": {
        "scope": "real-client",
        "description": "Native server-driven dialog: show_dialog with text/slider/checkbox inputs, submit, exact payload at the server (--client native, windowed for screenshots)",
        "run": run_dialogs,
    },
    "admin-commands": {
        "scope": "real-client",
        "description": "Vanilla admin commands as an operator player: /tellraw, /title, /bossbar, /tick freeze|step|sprint|rate|query and /locate biome|poi|structure read back from the client's chat and HUD nodes (native --client, windowed for screenshots)",
        "run": run_admin_commands,
    },
    "anti-xray": {
        "scope": "real-client",
        "description": "Anti-xray gate: an enclosed diamond ore is absent from the client's world data until survival mining beside it reveals it (native --client, windowed for screenshots)",
        "run": run_anti_xray,
    },
    "join-lag-gate": {
        "scope": "real-client",
        "description": "Edge pump lagging behind the tick on two native clients: a second join inside the 10 s deadline, no core halt under a live lagging pump, and an anti-xray border reveal that survives a skipped publish (native --client, windowed for screenshots)",
        "run": run_join_lag_gate,
    },
    "composter-chance": {
        "scope": "real-client",
        "description": "Native player loads wheat seeds into a hopper; observe individual debits and composter levels",
        "run": run_composter_chance,
    },
    "chat-visibility": {
        "scope": "real-client",
        "description": "Native player behind a proxy that sets its chat mode: full, commands-only and hidden clients, and a hidden client joining into the Nether, hear only what the server sends them",
        "run": run_chat_visibility,
    },
    "screen-share": {
        "scope": "real-client",
        "description": "Two native players share a computer monitor: F8 before the owner answers withdraws the request (a later Allow grants nothing); an allowed request streams the picture and F8 stops it",
        "run": run_screen_share,
    },
    "datapack-reload": {
        "scope": "real-client",
        "description": "Native player crafts before, during and after a live /datapack enable and disable; the output slot follows the reloaded recipe without a restart",
        "run": run_datapack_reload,
    },
    "atm-structures": {
        "scope": "real-client",
        "description": "Local ATM data: fresh-world exact-ID generated starts, exported template blocks and real-client screenshots",
        "run": run_atm_structures,
    },
    "atm-full": {
        "scope": "real-client",
        "description": "Full selected MVS Overworld and Nether generated starts with real Horizon visits and restart evidence",
        "run": run_atm_full,
    },
    "block-log": {
        "scope": "real-client",
        "description": "Block-log gate: grief (break/place/steal/break chest), /co lookup + rollback restores blocks and chest contents exactly, restart keeps history, /co restore re-applies (native --client, windowed for screenshots)",
        "run": run_block_log,
    },
    "chisel": {
        "scope": "real-client",
        "description": "Chisel native block-tool conversions (--client native), or plain Java optional-bundle admission (--client java --windowed)",
        "run": run_chisel,
    },
    "core-client": {
        "scope": "real-client",
        "description": "Java compatibility gate; native is explicitly a cheap server/own-chat subset",
        "run": run_core_client,
    },
    "inventory": {
        "scope": "real-client",
        "description": "Java compatibility default; native/named inventory-client share Python crafting/cursor/selection",
        "run": run_inventory,
    },
    "entities": {
        "scope": "real-client",
        "description": "Shared MCP bounded entity feeding, damage, death and pickup (--client java|native)",
        "run": run_entities,
    },
    "native-lifecycle": {
        "scope": "real-client",
        "description": "Reconnect, received death/respawn and 30-minute RSS soak (--client native|java; --soak-seconds 0 is smoke-only)",
        "run": run_native_lifecycle,
    },
    "logical-native": {
        "scope": "functional-native",
        "description": "Cheap headless movement/look and rejected-use state subset; excludes original graphical/20-minute contracts",
        "run": run_native_logical,
    },
    "native-scale": {
        "scope": "functional-native",
        "description": "Headless native CPU/RSS canaries beside real Rust protocol bots; non-exclusive diagnostic only",
        "run": run_native_scale,
    },
    "protocol-matrix": {
        "scope": "tcp",
        "description": "Release protocol bots executing shared matrix adapters with received-state oracles",
        "run": run_protocol_matrix,
    },
    "matrix-random": {
        "scope": "tcp",
        "description": "Seeded multiplayer invariant checks on the release server over real protocol sockets",
        "run": run_matrix_random,
    },
    "java-matrix": {
        "scope": "real-client",
        "description": "Java matrix; true-vanilla lifecycle/packet hooks currently blocked (see AGENT_TOOLING.md)",
        "run": run_java_matrix,
    },
    "native-matrix": {
        "scope": "real-client",
        "description": "Native clients executing shared matrix adapters on an isolated release server",
        "run": run_native_matrix,
    },
    "pause-empty": {
        "scope": "functional-native",
        "description": "Empty-server pause: pause log, frozen tick across console save, status while paused, offline protocol join resume, re-pause after leave",
        "run": run_pause_empty,
    },
    "horizon-lod": {
        "scope": "tcp",
        "description": "Horizon horizon:lod far terrain (D64): Offer, stored-terrain tiles beyond view distance, refusals, off switch; Horizon-like protocol client on a pregenerated world",
        "run": run_horizon_lod,
    },
    "horizon-lod-live": {
        "scope": "real-client",
        "description": "Real Horizon client (offscreen, harness Weston) at view 4 / LOD 64 draws far terrain from our server; OFF control with clean game folders",
        "run": run_horizon_lod_live,
    },
    "fauna-float": {
        "scope": "real-client",
        "description": "Java and Horizon witness land animals in deep, shallow and diagonal water",
        "run": run_fauna_float,
    },
    "mob-footsteps": {
        "scope": "real-client",
        "description": "Horizon hears a moving mob's inherited step cue through private audio capture",
        "run": run_mob_footsteps,
    },
    "actor-mining-audio": {
        "scope": "real-client",
        "description": "Horizon hears repeated block hits while physically holding a break",
        "run": run_actor_mining_audio,
    },
    "item-merge": {
        "scope": "functional-native",
        "description": "Live identical item merge, hopper pickup, and chest stack contents over the protocol wire",
        "run": run_item_merge,
    },
    "graves": {
        "scope": "functional-native",
        "description": "Death custody on the saved world: real protocol death, clean stop, then world probe asserts the barrel holds exactly the given stacks and no inventory/drop copy exists (requires --plugins-dir with the graves package)",
        "run": run_graves,
    },
    "loader-live": {
        "scope": "real-client",
        "description": "Loader gate via loader.run; requires --platform fabric|neoforge|forge",
        "run": run_loader_live,
        # Gradle runClient stays alive with the game; MCP readiness, not its exit, is completion.
        # Cold artifact compilation has no wall-clock deadline; process exit still fails closed.
        "client_ready_timeout_seconds": None,
    },
    "dh-gate": {
        "scope": "real-client",
        "description": "Real Java DH baseline: MC 26.1.2 + DH 3.3.3 protocol 16, isolated Fabric/NeoForge client gate",
        "run": run_dh_gate,
    },
    "java-battle-functional": {
        "scope": "real-client",
        "description": "MC 26.1.2 Fabric/NeoForge live battle functional checks; screenshots require separate visual review",
        "run": run_java_battle,
    },
    "battle-live": {
        "scope": "real-client",
        "description": "One small staged battle with a live holder and a bound spectator: the holder's "
                       "respawn lands in contact and the spectator's camera follows him (named scenarios only)",
        "run": run_battle_live,
    },
    "battle-dismount": {
        "scope": "real-client",
        "description": "A staged battle whose rider loses his horse mid-charge: his own ground speed must "
                       "fall to the walking speed (the sweep_drives skating symptom)",
        "run": run_battle_dismount,
    },
    "battle-cavalry-yaw": {
        "scope": "real-client",
        "description": "Wire body yaw of galloping mounted horses in a seed-935 native battle",
        "run": run_battle_cavalry_yaw,
    },
    "battle-foot-steering": {
        "scope": "real-client",
        "description": "Received foot motion joined to steering stages in a seed-935 native battle",
        "run": run_battle_foot_steering,
    },
    "battle-holder-cave": {
        "scope": "real-client",
        "description": "Reproduce a survival battle holder's fall into seed 935's natural shaft",
        "run": run_battle_holder_cave,
    },
    "battle-crash-recovery": {
        "scope": "real-client",
        "description": "SIGKILL battle recovery with real Horizon clients: full kit crash census, runner crash handoff, auth-locked role hydration (named scenarios only)",
        "run": run_battle_crash_recovery,
    },
    "regression": {
        "scope": "real-client",
        "description": "real-client regression backend (--run unless a mode is given)",
        "run": run_regression,
    },
    "playable": {
        "scope": "real-client",
        "description": "twenty-minute survival loop gate (thin-wrapper defaults are profile data)",
        "run": run_playable,
    },
    "replay": {
        "scope": "real-client",
        "description": "core replay seed-81 gate (thin-wrapper defaults are profile data)",
        "run": run_replay,
    },
    "oracle": {
        "scope": "oracle",
        "description": "M79 oracle suite backend (--run for gameplay; bare is readiness-only)",
        "run": run_oracle,
    },
    "oracle-check": {
        "scope": "oracle",
        "description": "oracle runner self-check backend",
        "run": run_oracle_check,
    },
    "quirk-parity": {
        "scope": "oracle",
        "description": "Vanilla differential oracle: Krasnokamen replayed against the recorded real-vanilla corpus (quirks, farm rates, ordinary gameplay); `record`/`re-record`/`verify` subcommands; receipts under the run artifact dir",
        "run": run_quirk_parity,
    },
    "catalog-load": {
        "scope": "scale",
        "description": "Owner catalog v2 open-loop controls, exact wall windows and classified receipts (explicit release binaries)",
        "run": run_catalog_load,
    },
    "battle-crash": {
        "scope": "harness",
        "description": "SIGKILL under battle with a kit and give; 5 attempts per WAL/checkpoint moment",
        "run": run_battle_crash,
    },
    "transit-crash": {
        "scope": "harness",
        "description": "Migration transit custody: SIGKILL at departure, in transit and arrival, then custody census",
        "run": run_transit_crash,
    },
    "server-load-profile": {
        "scope": "scale",
        "description": "Always-profile a real server window: call stacks, CPU ms/tick, budget and first/mid/last neighbours",
        "run": run_server_load_profile,
    },
    "constantinople": {
        "scope": "fixture",
        "description": "Imported vanilla city: deterministic population, street walking, native save/reopen (not performance)",
        "run": run_constantinople,
    },
    "seed-review": {
        "scope": "terrain",
        "description": "seed owner-review backend (module invocation)",
        "run": run_seed_review,
    },
    "seed-contact-sheet": {
        "scope": "terrain",
        "description": "seed contact-sheet capture preparation (never a gameplay pass)",
        "run": run_seed_contact_sheet,
    },
    "bucket-resync": {
        "scope": "debug",
        "description": "bucket resync debug-loop backend",
        "run": run_bucket_resync,
    },
}

# Prerequisites are declared per profile rather than inferred from scope.
# Keys are unconditional, native-client-only, Java-client-only, and native
# windowed requirements respectively.  Empty tuples are explicit declarations.
_NONE = ((), (), (), ())
_NATIVE = (("server_binary",), ("client_binary", "client_data"), (),
           ("windowed_assets", "weston"))
_NATIVE_BUILD = (("optional_server_binary",), ("client_binary", "client_data"), (),
                 ("windowed_assets", "weston"))
_SHARED_BUILD = (("optional_server_binary",), ("client_binary", "client_data"),
                 ("loader", "weston"), ("windowed_assets", "weston"))
_SHARED = (("server_binary",), ("client_binary", "client_data"),
           ("loader", "weston"), ("windowed_assets", "weston"))
PROFILE_PREREQUISITES = {
    "regressions": _NONE,
    # The regression runner requires a registered pin-release server for its exact tree.
    "regressions-client": _NONE,
    "harness-check": _NONE,
    "correctness": _NONE,
    "fmt": _NONE,
    "clippy": _NONE,
    "code-health": _NONE,
    "test": _NONE,
    "build": _NONE,
    "java": (("loader",), (), (), ()),
    "fixture-check": _NONE,
    "standard-pack": (("plugins_root",), (), (), ()),
    "installer": _NONE,
    "survival": _SHARED_BUILD,
    "title-connect": _NATIVE,
    "singleplayer-regressions": _NATIVE,
    "weak-first-view": _NATIVE,
    "village-qa": _NATIVE,
    "village-break": _NATIVE,
    "village-autonomy-qa": _NATIVE,
    "civilization-seed-qa": _NATIVE,
    "village-owner-order-qa": _NATIVE,
    "scene-shot": _SHARED,
    "spider-contact-qa": _SHARED,
    "settlement-map-qa": _SHARED,
    "claim-only-qa": _NATIVE,
    "screens-voice-qa": _NATIVE,
    "buildings-qa": _NATIVE,
    "army-qa": _NATIVE,
    "autocraft-qa": _NATIVE,
    "dialogs": _NATIVE,
    "admin-commands": _NATIVE,
    "anti-xray": _NATIVE,
    "join-lag-gate": _NATIVE,
    "composter-chance": _NATIVE,
    "chat-visibility": _NATIVE,
    "screen-share": _NATIVE,
    "datapack-reload": _NATIVE,
    "atm-structures": _NATIVE,
    "atm-full": (("server_binary", "weston"), (), (), ()),
    "block-log": _NATIVE,
    "chisel": _SHARED,
    "core-client": _SHARED_BUILD,
    "inventory": _SHARED_BUILD,
    "entities": _SHARED_BUILD,
    "native-lifecycle": _SHARED_BUILD,
    "logical-native": _NATIVE_BUILD,
    "native-scale": _NATIVE_BUILD,
    "protocol-matrix": (("server_binary",), (), (), ()),
    "matrix-random": (("server_binary",), (), (), ()),
    "java-matrix": (("server_binary", "loader", "weston"), (), (), ()),
    "native-matrix": (("server_binary", "client_binary", "client_data", "weston"), (), (), ()),
    "pause-empty": (("optional_server_binary",), (), (), ()),
    "horizon-lod": (("optional_server_binary",), (), (), ()),
    "horizon-lod-live": (("optional_server_binary", "weston"), (), (), ()),
    "fauna-float": (("server_binary", "weston"), (), (), ()),
    "mob-footsteps": (("server_binary", "weston"), (), (), ()),
    "actor-mining-audio": (("server_binary", "weston"), (), (), ()),
    "settlement-quickwins-horizon": (("optional_server_binary", "weston"), (), (), ()),
    "item-merge": (("optional_server_binary",), (), (), ()),
    "graves": (("optional_server_binary", "plugins_dir"), (), (), ()),
    "loader-live": (("server_binary", "loader", "weston", "plugins_dir"), (), (), ()),
    "dh-gate": (("server_binary", "loader", "weston"), (), (), ()),
    "java-battle-functional": (("server_binary", "loader", "weston"), (), (), ()),
    "battle-crash-recovery": (("server_binary", "weston"), (), (), ()),
    "battle-live": (("server_binary", "weston"), (), (), ()),
    "battle-dismount": (("server_binary", "weston"), (), (), ()),
    "battle-cavalry-yaw": (("server_binary", "weston"), ("client_binary", "client_data", "windowed_assets"), (), ()),
    "battle-foot-steering": (("server_binary", "weston"), ("client_binary", "client_data", "windowed_assets"), (), ()),
    "battle-holder-cave": (("server_binary", "weston"), ("client_binary", "client_data", "windowed_assets"), (), ()),
    "regression": ((), (), ("regression_client",), ()),
    "playable": ((), (), ("regression_client",), ()),
    "replay": ((), (), ("regression_client",), ()),
    "oracle": _NONE,
    "oracle-check": _NONE,
    "quirk-parity": _NONE,
    "catalog-load": _NONE,
    "battle-crash": _NONE,
    "transit-crash": _NONE,
    "server-load-profile": _NONE,
    "constantinople": _NONE,
    "seed-review": (("optional_server_binary", "seed_review_client"), (), (), ()),
    "seed-contact-sheet": _NONE,
    "bucket-resync": (("regression_client",), (), (), ()),
}
if PROFILES.keys() != PROFILE_PREREQUISITES.keys():
    raise RuntimeError("every harness profile must declare its prerequisites")
for _name, _spec in PROFILES.items():
    _spec["prerequisites"] = PROFILE_PREREQUISITES[_name]


def prerequisites(spec: dict[str, Any], ctx: ProfileContext) -> frozenset[str]:
    common, native, java, windowed = spec["prerequisites"]
    needs = set((*common, *(native if ctx.client == "native" else java),
                 *(windowed if ctx.client == "native" and ctx.windowed else ())))
    if "regression_client" in needs:
        needs.remove("regression_client")
        if "--check" in ctx.extra_args:
            needs.add("loader")
        elif not any(flag in ctx.extra_args for flag in ("--prepare", "--validate-run", "--help", "-h")):
            needs.update(("loader", "weston"))
    if "seed_review_client" in needs:
        needs.remove("seed_review_client")
        if "--check" not in ctx.extra_args:
            needs.update(("loader", "weston"))
    return frozenset(needs)


def list_profiles() -> dict[str, dict[str, str]]:
    return {
        name: {"scope": spec["scope"], "description": spec["description"]}
        for name, spec in PROFILES.items()
    }
