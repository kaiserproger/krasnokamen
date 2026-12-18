#!/usr/bin/env python3
"""Shared process lifecycle and real-client readiness for the harness.

Every wait here is push-driven: port readiness is observed with
non-blocking connects plus selector waits, process exit with pidfd, and
log/file readiness with inotify or -displayfd. Nothing declares success
merely because a timeout elapsed or time passed.
"""

from __future__ import annotations

import contextlib
import ctypes
import errno
import functools
import hashlib
import json
import os
import re
import secrets
import select
import selectors
import shutil
import signal
import socket
import struct
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from typing import Any
from zipfile import BadZipFile, ZipFile

from .matrix_api import MissingCapability

REPO_ROOT = Path(__file__).resolve().parents[2]
# The sibling repositories beside the core checkout, and the variable that names another checkout of each.
SIBLING_NAMES = {"client": "solaris-client", "loader": "solaris-loader", "plugins": "solaris-default-plugins"}
SIBLING_ENV = {"client": "KRASNOKAMEN_CLIENT_ROOT", "loader": "KRASNOKAMEN_LOADER_ROOT",
               "plugins": "KRASNOKAMEN_DEFAULT_PLUGINS_ROOT"}


@functools.lru_cache(maxsize=None)
def main_checkout(root: Path = REPO_ROOT) -> Path:
    """The main working tree of the repository holding ``root``.

    In the main checkout that is ``root`` itself. In a linked worktree (`git worktree add`, e.g.
    `<work>/wt/<Name>`) it is the checkout the worktree belongs to: the parent of the shared
    `--git-common-dir`. Without git or outside a repository it is ``root``."""
    try:
        completed = subprocess.run(
            ["git", "-C", str(root), "rev-parse", "--path-format=absolute", "--git-common-dir"],
            capture_output=True, text=True, timeout=10, check=False)
    except (OSError, subprocess.SubprocessError):
        return root
    common = completed.stdout.strip()
    return Path(common).parent if completed.returncode == 0 and common else root


def sibling_root(kind: str, root: Path = REPO_ROOT) -> Path:
    """The checkout of sibling repository ``kind`` (a SIBLING_NAMES key).

    Its SIBLING_ENV variable wins; otherwise it is the sibling beside the main checkout, so a
    linked worktree finds the same `<work>/solaris-loader` as the main checkout instead of a
    nonexistent `<work>/wt/solaris-loader`."""
    override = os.environ.get(SIBLING_ENV[kind])
    if override:
        return Path(override).expanduser().resolve()
    return main_checkout(root).parent / SIBLING_NAMES[kind]


USERNAME_RE = re.compile(r"[A-Za-z0-9_]{1,16}\Z")
CLIENT_PROFILES = ("vanilla", "loader", "svc", "dh", "svc-pure", "dh-pure")
PLATFORMS = ("fabric", "neoforge", "forge")

_PROFILE_MOD_ARTIFACTS = {"svc": "svc-artifacts.json", "dh": "dh-artifacts.json"}


def _mod_artifact_path(profile: str) -> Path:
    return Path(__file__).resolve().parent / _PROFILE_MOD_ARTIFACTS[profile]


def _default_mod_jar_dir(profile: str) -> Path:
    stem = {"svc": "SVCCompat", "dh": "DHCompat"}[profile]
    return REPO_ROOT / ".analysis" / stem / "artifacts"


def _mod_env_override(profile: str) -> str | None:
    override = os.environ.get({"svc": "KRASNOKAMEN_SVC_JAR", "dh": "KRASNOKAMEN_DH_JAR"}[profile])
    return override or None


def _hash_file(path: Path, algorithm: str) -> str:
    digest = hashlib.new(algorithm)
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _select_mod_entry(profile: str, platform: str) -> dict[str, Any]:
    """Return the pinned publisher artifact for this MC 26.1.2 profile/platform cell."""
    payload = json.loads(_mod_artifact_path(profile).read_text())
    if profile == "dh":
        entries = [item for item in payload["artifacts"] if item["minecraft"] == "26.1.2"]
    else:
        entries = [
            item for item in payload["artifacts"]
            if "26.1.2" in item["game_versions"] and platform in item["loaders"]
        ]
    compatible = [item for item in entries if platform in item["loaders"]]
    if not compatible:
        raise MissingCapability(
            f"no published {profile} artifact covers MC 26.1.2 on {platform}; "
            "the profile is blocked until the publisher ships one"
        )
    if profile == "dh":
        baseline = payload.get("baseline", {})
        for item in compatible:
            if item.get("distant_horizons") == baseline.get("distant_horizons"):
                return dict(item)
    return dict(sorted(compatible, key=lambda item: item.get("date_published", ""))[-1])


def _profile_jar_path(profile: str, entry: dict[str, Any]) -> Path:
    override = _mod_env_override(profile)
    if override:
        return Path(override).expanduser()
    return _default_mod_jar_dir(profile) / entry["filename"]


def _verify_mod_jar(profile: str, entry: dict[str, Any], jar: Path) -> None:
    """Fail closed unless the staged jar matches every publisher-pinned field."""
    if not jar.is_file():
        raise MissingCapability(
            f"{profile} jar missing at {jar} (fetch {entry['url']} and verify "
            "size/sha512/sha1 before use; no download happens inside this call)"
        )
    actual_size = jar.stat().st_size
    if actual_size != entry["size"]:
        raise MissingCapability(
            f"{profile} jar size mismatch at {jar}: {actual_size} != published {entry['size']}; "
            "re-fetch, do not trust"
        )
    for algorithm in ("sha512", "sha1"):
        actual = _hash_file(jar, algorithm)
        if actual != entry[algorithm]:
            raise MissingCapability(
                f"{profile} jar {algorithm} mismatch at {jar}: {actual} != published {entry[algorithm]}; "
                "re-fetch, do not trust"
            )


def _stage_profile_mods(profile: str, platform: str, game_dir: Path) -> list[str]:
    """Verify the pinned jar and stage it into this run's isolated game_dir/mods.

    Returns the staged filenames. Presence of a jar is never treated as
    working voice/DH support; the mod still has to negotiate at runtime.
    """
    entry = _select_mod_entry(profile, platform)
    jar = _profile_jar_path(profile, entry)
    _verify_mod_jar(profile, entry, jar)
    mods_dir = game_dir / "mods"
    mods_dir.mkdir(parents=True, exist_ok=True)
    unexpected = [path.name for path in mods_dir.glob("*.jar") if path.name != entry["filename"]]
    if unexpected:
        raise MissingCapability(f"{profile}:isolated_mods_directory:unexpected {sorted(unexpected)}")
    staged = mods_dir / entry["filename"]
    if not staged.is_file() or _hash_file(staged, "sha512") != entry["sha512"]:
        shutil.copy2(jar, staged)
    _verify_mod_jar(profile, entry, staged)
    marker = game_dir / "krasnokamen-profile.json"
    marker.write_text(json.dumps({
        "client_profile": profile,
        "platform": platform,
        "composition": _resolve_profile_task(profile, platform)["composition"],
        "task": _resolve_profile_task(profile, platform)["task"],
        "mod": {key: entry[key] for key in ("filename", "url", "size", "sha512", "sha1") if key in entry},
    }, indent=2, sort_keys=True) + "\n")
    return [staged.name]


def profile_prerequisites(profile: str, platform: str | None) -> dict[str, Any]:
    """Describe the pinned mod jar for a profile without launching anything.

    Never downloads. ``present`` is False with a fetch hint when the jar is
    absent; hash fields report mismatch details when it is staged wrong.
    """
    if profile not in CLIENT_PROFILES:
        raise ValueError(f"client_profile must be one of {CLIENT_PROFILES}, got {profile!r}")
    resolved = _resolve_profile_task(profile, platform)
    if profile in ("svc-pure", "dh-pure"):
        from .pure_target_fabric import pure_target_fabric_prerequisites

        info = pure_target_fabric_prerequisites(profile.removesuffix("-pure"), platform)
        info["client_profile"] = profile
        return info
    info: dict[str, Any] = {"client_profile": profile, "platform": resolved["platform"],
                             "task": resolved["task"], "label": resolved["label"],
                             "composition": resolved["composition"]}
    if profile in ("svc", "dh"):
        try:
            entry = _select_mod_entry(profile, resolved["platform"])
        except RuntimeError as error:
            return {**info, "jar": {"present": False, "detail": str(error)}}
        jar = _profile_jar_path(profile, entry)
        record: dict[str, Any] = {
            "filename": entry["filename"], "url": entry["url"], "size": entry["size"],
            "sha512": entry["sha512"], "sha1": entry["sha1"], "local_path": str(jar),
            "present": jar.is_file(),
        }
        if jar.is_file():
            record["size_ok"] = jar.stat().st_size == entry["size"]
            record["sha512_ok"] = _hash_file(jar, "sha512") == entry["sha512"]
            record["sha1_ok"] = _hash_file(jar, "sha1") == entry["sha1"]
            if not all((record["size_ok"], record["sha512_ok"], record["sha1_ok"])):
                record["detail"] = (
                    f"size/hash mismatch at {jar}; re-fetch {entry['url']} and verify "
                    "size/sha512/sha1 before use"
                )
        else:
            record["detail"] = (
                f"not downloaded; fetch {entry['url']} and verify size/sha512/sha1 before use. "
                "No download happens inside the harness."
            )
        info["jar"] = record
    return info


def _resolve_profile_task(profile: str | None, platform: str | None) -> dict[str, Any]:
    """Map (client_profile, platform) to the one real launch path.

    ``None`` (legacy default) preserves the historic no-Loader Fabric agent
    task ``:fabric-agent:runClientMcp`` — the ``fabric-agent`` module is a
    NeoForge mod despite its directory name, so ``None`` must never be
    described as vanilla Minecraft. Explicit ``vanilla`` runs the true
    plain-Mojang 26.1.2 client via ``java_launcher.vanilla_command``
    (unmodified Mojang main + ``-javaagent``, no modloader). ``loader``
    requires an explicit platform and uses the matching Loader task.
    ``svc``/``dh`` reuse the real ``:loader-fabric:runClientMcp`` launch with
    the pinned publisher jar staged into the run's mods dir — that lane also
    carries the Krasnokamen Loader, so receipts must record the full composition
    (``krasnokamen-loader`` + the mod) and never claim a Loader-free mod-only
    client. ``svc-pure``/``dh-pure`` instead use the pinned MC 26.3 publisher
    jars on Fabric Knot directly, with no Krasnokamen Loader classes or Gradle
    run task. Exact voice/DH behavior additionally needs runtime negotiation,
    not just jar presence.
    """
    if profile is None:
        if platform is not None:
            return _resolve_profile_task("loader", platform)
        return {"platform": None, "task": ":fabric-agent:runClientMcp",
                "label": "legacy no-Loader Fabric agent task (NeoForge mod; not vanilla Minecraft)",
                "composition": ["krasnokamen-agent-neoforge-mod"]}
    if profile == "vanilla":
        if platform is not None:
            raise ValueError("vanilla client_profile takes no platform; pass platform=None")
        return {"platform": None, "task": "direct-java:net.minecraft.client.main.Main+javaagent",
                "label": "true plain-Mojang 26.1.2 client + java-agent (no modloader)",
                "composition": ["plain-mojang-26.1.2", "java-agent"]}
    if profile == "loader":
        if platform is None:
            raise ValueError("loader client_profile requires platform fabric|neoforge|forge")
        return {"platform": platform, "task": f":loader-{platform}:runClientMcp",
                "label": f"Loader {platform}",
                "composition": [f"krasnokamen-loader-{platform}"]}
    if profile in ("svc-pure", "dh-pure"):
        from .pure_target_fabric import resolve_pure_target_profile

        return resolve_pure_target_profile(profile.removesuffix("-pure"), platform)
    if profile in ("svc", "dh"):
        if platform is not None and platform != "fabric":
            raise ValueError(f"{profile} client_profile is Fabric-only; got platform={platform!r}")
        return {"platform": "fabric", "task": ":loader-fabric:runClientMcp",
                "label": f"Krasnokamen Loader (Fabric) + {profile}",
                "composition": ["krasnokamen-loader-fabric", profile]}
    raise ValueError(f"client_profile must be one of {CLIENT_PROFILES}, got {profile!r}")


_CLIENT_READY_TIMEOUT_SECONDS = 180.0
_WESTON_READY_TIMEOUT_SECONDS = 20.0
# Owner rule (real-client gates, isolation): agent clients never use :0 or :1.
_OWNER_DISPLAYS = frozenset({0, 1})
_LOG_TAIL_BYTES = 8192

_LIBC = ctypes.CDLL(None, use_errno=True)


def _pidfd_open(pid: int) -> int:
    """Return a pidfd for pid, or -1 when the platform lacks pidfd_open."""
    try:
        pidfd_open = _LIBC.pidfd_open
    except AttributeError:
        return -1
    pidfd_open.argtypes = [ctypes.c_int, ctypes.c_uint]
    pidfd_open.restype = ctypes.c_int
    fd = pidfd_open(pid, 0)
    if fd < 0:
        return -1
    return int(fd)


def _inotify_for(parent: Path) -> int:
    """Return an inotify fd watching parent, or -1 when unavailable."""
    try:
        init = _LIBC.inotify_init1
        add = _LIBC.inotify_add_watch
    except AttributeError:
        return -1
    init.argtypes = [ctypes.c_int]
    init.restype = ctypes.c_int
    add.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_uint32]
    add.restype = ctypes.c_int
    fd = init(os.O_CLOEXEC | os.O_NONBLOCK)
    if fd < 0:
        return -1
    # IN_MODIFY | IN_ATTRIB | IN_CLOSE_WRITE | IN_CREATE | IN_MOVED_TO | IN_DELETE_SELF.
    watch = add(int(fd), os.fsencode(parent), 0x2 | 0x4 | 0x8 | 0x100 | 0x80 | 0x400)
    if watch < 0:
        os.close(int(fd))
        return -1
    return int(fd)


def _drain(fd: int) -> None:
    try:
        while os.read(fd, 65536):
            pass
    except (BlockingIOError, OSError):
        pass


def _tail_log(log_path: Path, max_bytes: int = _LOG_TAIL_BYTES) -> str:
    try:
        with log_path.open("rb") as handle:
            handle.seek(0, os.SEEK_END)
            size = handle.tell()
            handle.seek(max(0, size - max_bytes))
            return handle.read().decode("utf-8", "replace")
    except OSError:
        return ""


def ensure_loader_gradle_home(loader_root: Path | None = None) -> Path:
    """The Gradle home Loader gates use. When GRADLE_USER_HOME is unset and the owner host's
    `<work>/loader-gradle-home` (beside the Loader checkout; the one `ledger probe` uses)
    exists, export it so the schema compiler and the Gradle client launch share one cache."""
    if not os.environ.get("GRADLE_USER_HOME"):
        shared = (loader_root or sibling_root("loader")).parent / "loader-gradle-home"
        if shared.is_dir():
            os.environ["GRADLE_USER_HOME"] = str(shared)
    return Path(os.environ.get("GRADLE_USER_HOME", Path.home() / ".gradle"))


def reserve_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def port_open(port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.settimeout(2.0)
        try:
            sock.connect(("127.0.0.1", port))
        except OSError:
            return False
        return True


def _probe_port(port: int, timeout_seconds: float | None) -> bool:
    """Non-blocking connect; True only when the port accepts.

    The wait for writability is the readiness event itself, not a sleep.
    """
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.setblocking(False)
        error = sock.connect_ex(("127.0.0.1", port))
        if error not in (0, errno.EINPROGRESS, errno.EALREADY):
            return False
        _, writable, _ = select.select([], [sock], [], None if timeout_seconds is None else max(0.0, timeout_seconds))
        if not writable:
            return False
        return sock.getsockopt(socket.SOL_SOCKET, socket.SO_ERROR) == 0
    except OSError:
        return False
    finally:
        sock.close()


def _listener_inodes(port: int) -> set[int]:
    """Socket inodes of the LISTEN sockets on 127.0.0.1:<port> (procfs)."""
    inodes: set[int] = set()
    for table in ("/proc/net/tcp", "/proc/net/tcp6"):
        try:
            rows = Path(table).read_text().splitlines()[1:]
        except OSError:
            continue
        for row in rows:
            fields = row.split()
            if len(fields) < 10 or fields[3] != "0A":  # 0A = LISTEN
                continue
            if int(fields[1].rsplit(":", 1)[1], 16) == port:
                inodes.add(int(fields[9]))
    return inodes


def _descendant_pids(root_pid: int) -> set[int]:
    """`root_pid` plus all its descendants, via /proc/<pid>/task/<tid>/children.

    Loader clients are forked by Gradle's JavaExec, so the MCP listener can
    belong to a grandchild of the spawned process.
    """
    seen = {root_pid}
    pending = [root_pid]
    while pending:
        pid = pending.pop()
        task_dir = Path(f"/proc/{pid}/task")
        try:
            tids = os.listdir(task_dir)
        except OSError:
            continue
        for tid in tids:
            try:
                children = (task_dir / tid / "children").read_text().split()
            except OSError:
                continue
            for child in children:
                child_pid = int(child)
                if child_pid not in seen:
                    seen.add(child_pid)
                    pending.append(child_pid)
    return seen


def _owns_listener(process: subprocess.Popen[Any], port: int) -> bool:
    """True only when a LISTEN socket on `port` belongs to `process` or one of
    its descendants.

    A port that merely accepts may belong to a foreign process (a concurrent
    or stale server on the shared host); readiness must be proven, not assumed.
    """
    inodes = _listener_inodes(port)
    if not inodes:
        return False
    for pid in _descendant_pids(process.pid):
        fd_dir = Path(f"/proc/{pid}/fd")
        try:
            entries = os.listdir(fd_dir)
        except OSError:
            continue
        for entry in entries:
            try:
                target = os.readlink(fd_dir / entry)
            except OSError:
                continue
            if target.startswith("socket:[") and int(target[8:-1]) in inodes:
                return True
    return False


def _require_event_fds(
    process: subprocess.Popen[Any] | None, parent: Path
) -> tuple[selectors.BaseSelector, int, int]:
    """Selector over pidfd + inotify; Linux event sources are mandatory."""
    notify_fd = _inotify_for(parent)
    if notify_fd < 0:
        raise RuntimeError("harness readiness requires Linux inotify")
    pid_fd = -1
    if process is not None:
        if process.pid is None:
            os.close(notify_fd)
            raise RuntimeError("harness readiness requires a running process")
        pid_fd = _pidfd_open(process.pid)
        if pid_fd < 0:
            os.close(notify_fd)
            raise RuntimeError("harness readiness requires Linux pidfd")
    selector = selectors.DefaultSelector()
    selector.register(notify_fd, selectors.EVENT_READ)
    if pid_fd >= 0:
        selector.register(pid_fd, selectors.EVENT_READ)
    return selector, notify_fd, pid_fd


PHASES = ("preflight", "server_start", "client_start", "join",
          "scenario", "assertion", "teardown")


def tag_failure(error: BaseException, name: str) -> None:
    if name not in PHASES:
        raise ValueError(f"unknown lifecycle phase: {name}")
    if not hasattr(error, "failure_phase"):
        error.failure_phase = name


@contextlib.contextmanager
def phase(name: str):
    """Tag a failure escaping this block with the lifecycle phase it was observed in.

    The first (innermost) tag wins, so a helper's own phase is never
    overwritten by an enclosing scenario section.
    """
    if name not in PHASES:
        raise ValueError(f"unknown lifecycle phase: {name}")
    try:
        yield
    except BaseException as error:
        tag_failure(error, name)
        raise


def in_phase(name: str):
    """Decorator form of `phase` for the shared launch/join/teardown helpers."""
    def wrap(function):
        @functools.wraps(function)
        def tagged(*args, **kwargs):
            with phase(name):
                return function(*args, **kwargs)
        return tagged
    return wrap


def _causes(error: BaseException):
    """The error and everything it was raised from or during, outermost first."""
    seen: set[int] = set()
    pending: list[BaseException] = [error]
    while pending:
        current = pending.pop(0)
        if id(current) in seen:
            continue
        seen.add(id(current))
        yield current
        pending += [link for link in (current.__cause__, current.__context__) if link is not None]


def observed_phase(error: BaseException) -> str:
    """The phase tagged on `error` or on a failure that caused it; `unknown` if none."""
    return next((current.failure_phase for current in _causes(error)
                 if getattr(current, "failure_phase", None) in PHASES), "unknown")


def child_exit(error: BaseException) -> ChildExited | None:
    """The first ChildExited in the failure's cause chain."""
    return next((current for current in _causes(error) if isinstance(current, ChildExited)), None)


class ChildExited(RuntimeError):
    """A child process exited (returncode < 0: killed by that signal) while it was awaited."""

    def __init__(self, message: str, returncode: int, log_path: Path) -> None:
        super().__init__(message)
        self.returncode = returncode
        self.log_path = log_path


def wait_port(
    port: int,
    timeout_seconds: float | None,
    process: subprocess.Popen[Any],
    *,
    log_path: Path,
    phase_name: str = "server_start",
) -> None:
    """Return once `process` itself listens on the port; raise if the process
    exits or time runs out. `None` waits for readiness or exit without a build deadline.

    A bare accept on the port is not readiness: on the shared host another
    run's server may hold it. `phase_name` is the lifecycle phase a failure
    belongs to: the server's readiness by default, `client_start` when the
    port is a client's MCP.
    """
    with phase(phase_name):
        _wait_port(port, timeout_seconds, process, log_path)


def _wait_port(port: int, timeout_seconds: float | None, process: subprocess.Popen[Any], log_path: Path) -> None:
    """Re-probes happen only after real events: socket writability, log growth
    (inotify), or process exit (pidfd). There is no polling quantum.

    A probe that succeeds against a foreign listener is not readiness: the
    port counts as ready only once `process` owns the LISTEN socket itself.
    """
    if timeout_seconds is not None and timeout_seconds <= 0:
        raise ValueError("timeout_seconds must be positive")
    deadline = None if timeout_seconds is None else time.monotonic() + timeout_seconds
    parent = log_path.parent
    parent.mkdir(parents=True, exist_ok=True)
    selector, notify_fd, pid_fd = _require_event_fds(process, parent)
    try:
        while True:
            if process.poll() is not None:
                tail = _tail_log(log_path)
                raise ChildExited(
                    f"process exited with {process.returncode} before port "
                    f"{port} became ready; log {log_path}: {tail[-2000:]}",
                    process.returncode, log_path,
                )
            remaining = None if deadline is None else deadline - time.monotonic()
            if remaining is not None and remaining <= 0:
                tail = _tail_log(log_path)
                raise RuntimeError(
                    f"port {port} did not become ready within "
                    f"{timeout_seconds:.1f}s; log {log_path}: {tail[-2000:]}"
                )
            if _probe_port(port, remaining) and _owns_listener(process, port):
                return
            # Only log growth or process exit wakes us to probe again.
            for key, _ in selector.select(None if deadline is None else max(0.0, deadline - time.monotonic())):
                _drain(key.fd)
    finally:
        selector.close()
        os.close(notify_fd)
        if pid_fd >= 0:
            os.close(pid_fd)


def wait_for_path_condition(path: Path, timeout_seconds: float, condition: Any,
                            process: subprocess.Popen[Any] | None = None) -> Any:
    """Evaluate a filesystem condition again only when its parent changes or,
    with `process`, when it exits (pidfd): an exit that leaves the condition
    unmet raises ChildExited at once, never at the timeout."""
    path.parent.mkdir(parents=True, exist_ok=True)
    if process is not None and process.poll() is not None:
        # Already reaped: it has no pidfd and nothing is left to wait for.
        return _judge_after_exit(path, condition, process)
    selector, notify_fd, pid_fd = _require_event_fds(process, path.parent)
    try:
        deadline = time.monotonic() + timeout_seconds
        while True:
            if process is not None and process.poll() is not None:
                return _judge_after_exit(path, condition, process)
            matched, value = condition()
            if matched:
                return value
            remaining = deadline - time.monotonic()
            if remaining <= 0.0 or not selector.select(remaining):
                raise TimeoutError(f"filesystem event timeout for {path}")
            _drain(notify_fd)
    finally:
        selector.close()
        os.close(notify_fd)
        if pid_fd >= 0:
            os.close(pid_fd)


def _judge_after_exit(path: Path, condition: Any, process: subprocess.Popen[Any]) -> Any:
    """The condition evaluated once after `process` exited: its value, else ChildExited."""
    matched, value = condition()
    if matched:
        return value
    raise ChildExited(f"process exited with {process.returncode} while waiting on {path}",
                      process.returncode, path)


@in_phase("server_start")
def start_server(*args: Any, **kwargs: Any) -> subprocess.Popen[Any]:
    """Launch a server process; readiness is observed separately by wait_port.

    The process carries the server stop budget, so a later `stop_process` waits
    for its clean stop instead of applying the short cleanup deadline."""
    process = subprocess.Popen(*args, **kwargs)
    process.harness_stop_budget = SERVER_STOP_TIMEOUT_SECONDS
    return process


# A server's own stop path (`crates/mc-edge/src/server.rs`, `serve_with_console`):
# kick every connection, join the connection tasks (10 s per join before
# `abort_all`), then `hub.shutdown()` — the final checkpoint and journal flush,
# which has no internal bound. A stop that gives the server less than that
# SIGKILLs it mid-checkpoint: nothing is corrupted (WAL replay is the designed
# path), but the next start recovers a crash, and the gate can no longer tell a
# clean stop from a killed one.
SERVER_DRAIN_SECONDS = 10.0
SERVER_CHECKPOINT_SECONDS = 50.0
SERVER_STOP_TIMEOUT_SECONDS = SERVER_DRAIN_SECONDS + SERVER_CHECKPOINT_SECONDS
# Everything else (Weston, clients, probes) keeps the short budget: a wedged one
# has no journal to flush.
STOP_TIMEOUT_SECONDS = 8.0


def stop_budget(process: subprocess.Popen[Any]) -> float:
    """Seconds a stop waits for `process` to exit before SIGKILL."""
    budget = getattr(process, "harness_stop_budget", None)
    return float(budget) if isinstance(budget, (int, float)) else STOP_TIMEOUT_SECONDS


@in_phase("teardown")
def stop_process(
    process: subprocess.Popen[Any] | None,
    *,
    interrupt: bool = False,
    timeout_seconds: float | None = None,
) -> None:
    if process is None:
        return
    resources = _WESTON_RESOURCES.pop(id(process), None)
    if resources is None and process.poll() is not None:
        return
    try:
        _stop_group(process, interrupt, stop_budget(process) if timeout_seconds is None else timeout_seconds)
    finally:
        if resources is not None:
            resources.close()


def _stop_group(process: subprocess.Popen[Any], interrupt: bool, timeout_seconds: float) -> None:
    # Weston can exit before Xwayland. Terminate its group even in that case.
    try:
        os.killpg(process.pid, signal.SIGINT if interrupt else signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        return
    try:
        process.wait(timeout=timeout_seconds)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        process.wait(timeout=5)


def _wait_for_file(path: Path, timeout_seconds: float, process: subprocess.Popen[Any]) -> None:
    """Block until path exists; raise if process exits first (event-driven)."""
    if timeout_seconds <= 0:
        raise ValueError("timeout_seconds must be positive")
    deadline = time.monotonic() + timeout_seconds
    path.parent.mkdir(parents=True, exist_ok=True)
    selector, notify_fd, pid_fd = _require_event_fds(process, path.parent)
    try:
        while not path.exists():
            if process.poll() is not None:
                raise RuntimeError(
                    f"Process exited with {process.returncode} before {path} appeared"
                )
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise RuntimeError(f"Expected socket {path} did not appear in time")
            for key, _ in selector.select(remaining):
                _drain(key.fd)
    finally:
        selector.close()
        os.close(notify_fd)
        if pid_fd >= 0:
            os.close(pid_fd)


def validate_screen_size(size: tuple[int, int] | list[int]) -> tuple[int, int]:
    """Bound a private display before creating files or starting a process."""
    if (not isinstance(size, (tuple, list)) or len(size) != 2
            or any(type(side) is not int for side in size)
            or not 320 <= size[0] <= 3840 or not 240 <= size[1] <= 2160):
        raise ValueError("screen_size must be [width, height] in 320..3840 × 240..2160")
    return size[0], size[1]


WESTON_TOOLS = ("weston", "Xwayland", "glxinfo")
_X11_ABSTRACT_PREFIX = "\0/tmp/.X11-unix/X"
_WESTON_DISPLAYS = range(10000, 11000)
_WESTON_LOCK = threading.Lock()
_WESTON_RESOURCES: dict[int, contextlib.ExitStack] = {}
_DISPLAY_COOKIES: dict[str, bytes] = {}


def _bind_xwayland(listener: socket.socket) -> str:
    # Xwayland's own display search starts at :0 and may unlink a live
    # filesystem socket when /tmp is shared across network namespaces.
    # Claim only a Linux abstract address, atomically, before either exec.
    for number in _WESTON_DISPLAYS:
        try:
            listener.bind(f"{_X11_ABSTRACT_PREFIX}{number}")
        except OSError as error:
            if error.errno != errno.EADDRINUSE:
                raise
            continue
        listener.listen()
        return f":{number}"
    raise RuntimeError("Weston: no free private abstract X11 display")


def _cookie(display: str, secret: bytes) -> bytes:
    # FamilyWild: the X11 host name may differ in a child namespace.
    fields = (b"", display[1:].encode("ascii"), b"MIT-MAGIC-COOKIE-1", secret)
    return b"\xff\xff" + b"".join(struct.pack(">H", len(field)) + field for field in fields)


def _publish_cookies(path: Path) -> None:
    pending = path.with_suffix(".new")
    pending.write_bytes(b"".join(_DISPLAY_COOKIES.values()))
    pending.replace(path)


@contextlib.contextmanager
def _client_authority(display: str, secret: bytes):
    # Xlib observers open displays by name, not with an explicit environment.
    # Keep the same authority path valid when peer displays close out of order.
    global _authority_dir, _previous_authority
    registered = False
    try:
        with _WESTON_LOCK:
            if display in _DISPLAY_COOKIES:
                raise RuntimeError(f"Xwayland display {display} already has an active lease")
            if not _DISPLAY_COOKIES:
                _authority_dir = tempfile.TemporaryDirectory(prefix="kk-xauth-", dir="/tmp")
                _previous_authority = os.environ.get("XAUTHORITY")
            path = Path(_authority_dir.name) / "clients"
            _DISPLAY_COOKIES[display] = _cookie(display, secret)
            registered = True
            _publish_cookies(path)
            os.environ["XAUTHORITY"] = str(path)
        yield
    finally:
        if registered:
            with _WESTON_LOCK:
                del _DISPLAY_COOKIES[display]
                if _DISPLAY_COOKIES:
                    _publish_cookies(path)
                else:
                    if _previous_authority is None:
                        os.environ.pop("XAUTHORITY", None)
                    else:
                        os.environ["XAUTHORITY"] = _previous_authority
                    _authority_dir.cleanup()


def use_weston(env: dict[str, str], display: str) -> None:
    """Bind even environments prepared before display startup to private X11."""
    with _WESTON_LOCK:
        if display not in _DISPLAY_COOKIES:
            raise ValueError(f"not an active private Weston display: {display!r}")
        env["XAUTHORITY"] = str(Path(_authority_dir.name) / "clients")
    for key in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "LIBGL_ALWAYS_SOFTWARE",
                "LIBGL_DRI3_DISABLE", "GALLIUM_DRIVER", "MESA_LOADER_DRIVER_OVERRIDE",
                "VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES", "WGPU_ADAPTER_NAME"):
        env.pop(key, None)
    env.update(DISPLAY=display, SDL_VIDEODRIVER="x11", SDL_VIDEO_DRIVER="x11", GDK_BACKEND="x11",
               XDG_SESSION_TYPE="x11", VK_LOADER_DRIVERS_DISABLE="*lvp*,*lavapipe*,*swiftshader*")


def _read_display(fd: int, log_path: Path) -> str:
    # Closing the reader after the digits aborts Xwayland if it writes
    # the terminating newline separately.
    deadline = time.monotonic() + _WESTON_READY_TIMEOUT_SECONDS
    line = bytearray()
    while not line.endswith(b"\n"):
        left = deadline - time.monotonic()
        if left <= 0 or not select.select([fd], [], [], left)[0]:
            raise TimeoutError(f"Weston: no Xwayland display announcement; see {log_path}")
        chunk = os.read(fd, 32)
        if not chunk or len(line) + len(chunk) > 32:
            raise RuntimeError(f"Weston: incomplete Xwayland display announcement; see {log_path}")
        line.extend(chunk)
    number = line[:-1]
    if not number.isdigit() or int(number) in _OWNER_DISPLAYS:
        raise RuntimeError(f"Weston: invalid or reserved Xwayland display {number!r}; see {log_path}")
    return ":" + number.decode("ascii")


def _hardware_renderer(log_path: Path, source: str, prefix: str) -> str:
    renderer = None
    with log_path.open(errors="replace") as log:
        for line in log:
            _, marker, value = line.partition(prefix)
            if not marker:
                continue
            renderer = value.strip()
            if (re.search(r"llvmpipe|lavapipe|softpipe|swrast|swiftshader|software|basic render driver|"
                          r"\b(cpu|lvp|warp|unknown|unavailable)\b", renderer, re.I)
                    or not re.search(r"\b(AMD|Radeon|RADV|NVIDIA|GeForce|Nouveau|NVK|Intel|ANV|Apple|"
                                     r"Adreno|Mali|PowerVR|V3D)\b", renderer, re.I)):
                raise RuntimeError(f"expected a hardware {source} renderer in {log_path}, got {renderer!r}")
    if renderer is None:
        raise RuntimeError(f"missing {source} renderer in {log_path}")
    return renderer


def horizon_renderer(log_path: Path) -> str:
    return _hardware_renderer(log_path, "Horizon", "Horizon renderer:")


@in_phase("client_start")
def start_weston(
    artifact_dir: Path, screen_size: tuple[int, int] = (1280, 720),
) -> tuple[subprocess.Popen[Any], str, Any]:
    """Start a private hardware-accelerated Xwayland. Release with stop_process."""
    width, height = validate_screen_size(screen_size)
    with contextlib.ExitStack() as resources:
        listener = resources.enter_context(socket.socket(socket.AF_UNIX))
        display = _bind_xwayland(listener)
        artifact_dir.mkdir(parents=True, exist_ok=True)
        log_path = artifact_dir / "weston.log"
        home = resources.enter_context(tempfile.TemporaryDirectory(prefix="kk-wl-", dir="/tmp"))
        log = resources.enter_context(log_path.open("wb"))
        auth = Path(home) / ".Xauthority"
        secret = secrets.token_bytes(16)
        auth.write_bytes(_cookie(display, secret))
        # No inherited desktop, seat, audio or settings. Keep the real runner's
        # XDG_RUNTIME_DIR (and systemd bus) outside this compositor process.
        env = dict(PATH=os.environ["PATH"], HOME=home, XDG_RUNTIME_DIR=home, XAUTHORITY=str(auth),
                   ALSOFT_DRIVERS="null", PULSE_SERVER="unix:/nonexistent", PIPEWIRE_REMOTE="/nonexistent")
        # -listenfd disables Xwayland's own listeners and lock files. With
        # an explicit display, -displayfd only signals readiness.
        fd = listener.fileno()
        command = ["weston", "--no-config", "--backend=headless", "--renderer=gl", "--shell=kiosk",
                   "--socket=wayland-test", "--idle-time=0", f"--width={width}", f"--height={height}", "--",
                   "Xwayland", display, "-listenfd", str(fd), "-geometry", f"{width}x{height}",
                   "-noreset", "-nolisten", "tcp", "-auth", str(auth), "-displayfd", "1"]
        process = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                   stderr=log, pass_fds=(fd,), start_new_session=True)
        try:
            assert process.stdout is not None
            with process.stdout as pipe:
                announced = _read_display(pipe.fileno(), log_path)
            if announced != display:
                raise RuntimeError(f"Weston: Xwayland announced {announced}, expected {display}; see {log_path}")
            _hardware_renderer(log_path, "Weston", "GL renderer:")
            resources.enter_context(_client_authority(display, secret))
            use_weston(env, display)
            info = subprocess.run(["glxinfo", "-B"], env=env, stdout=subprocess.PIPE, stderr=log,
                                  timeout=10, check=True)
            log.write(info.stdout)
            log.flush()
            if not re.search(rb"^\s*Accelerated: yes\s*$", info.stdout, re.M):
                raise RuntimeError(f"Weston: no accelerated GLX on {display}; see {log_path}")
        except BaseException:
            _stop_group(process, False, stop_budget(process))
            raise
        _WESTON_RESOURCES[id(process)] = resources.pop_all()
        return process, display, log


def current_client_state(client: Any, timeout_seconds: float) -> dict[str, Any]:
    if timeout_seconds <= 0:
        raise ValueError("timeout_seconds must be positive")
    observed = client.call_tool("minecraft_observe")
    version = observed.get("state_version")
    if not isinstance(version, int) or version < 0:
        raise RuntimeError(f"client observation omitted state_version: {observed}")
    return observed


def next_client_state(client: Any, observed: dict[str, Any], deadline: float) -> dict[str, Any]:
    version = observed.get("state_version")
    if not isinstance(version, int) or version < 0:
        raise RuntimeError(f"client state snapshot omitted state_version: {observed}")
    remaining = deadline - time.monotonic()
    if remaining < 0.1:
        raise TimeoutError(f"client state event deadline elapsed: {observed.get('screen')}")
    # Push-driven: the client pushes a state-change notification; the call
    # returns when it fires, not when a sleep interval ends.
    client.call_tool(
        "minecraft_wait_for_state_change",
        {"observed_version": version, "timeout_seconds": min(remaining, 120.0)},
    )
    return current_client_state(client, remaining)


def retry_tool(
    client: Any, name: str, arguments: dict[str, Any], timeout_seconds: float
) -> dict[str, Any]:
    deadline = time.monotonic() + timeout_seconds
    last_error: Exception | None = None
    observed: dict[str, Any] | None = None
    while time.monotonic() < deadline:
        try:
            return client.call_tool(name, arguments)
        except Exception as error:  # MCP reports transient screen/state mismatches.
            last_error = error
            if observed is None:
                observed = current_client_state(client, min(timeout_seconds, 120.0))
            else:
                observed = next_client_state(client, observed, deadline)
    raise RuntimeError(f"{name} did not succeed within {timeout_seconds:.1f}s: {last_error}")


@in_phase("client_start")
def wait_client_ready_for_connect(client: Any, timeout_seconds: float) -> dict[str, Any]:
    import json as _json

    deadline = time.monotonic() + timeout_seconds
    while True:
        try:
            last = current_client_state(client, min(timeout_seconds, 120.0))
            break
        except RuntimeError as error:
            prefix = 'minecraft_observe failed: '
            try:
                payload = _json.loads(str(error).removeprefix(prefix)) if str(error).startswith(prefix) else {}
            except _json.JSONDecodeError:
                payload = {}
            if (payload != {'code': 'tool-execution-failed', 'message': 'TimeoutException'}
                    or time.monotonic() >= deadline):
                raise
    while True:
        screen_payload = last.get("screen")
        if isinstance(screen_payload, dict):
            screen = str(screen_payload.get("class", ""))
        else:
            screen = str(last.get("current_screen", ""))
        if not last.get("in_play") and screen.endswith("TitleScreen"):
            return last
        if screen.endswith("LoadingErrorScreen"):
            raise RuntimeError(
                "Forge loading warning/error screen blocked bootstrap: "
                + _json.dumps(last, ensure_ascii=False, sort_keys=True)
            )
        if time.monotonic() >= deadline:
            break
        last = next_client_state(client, last, deadline)
    raise RuntimeError(
        "client bootstrap did not reach TitleScreen before connect: "
        + _json.dumps(last, ensure_ascii=False, sort_keys=True)
    )


def _agent_jar_problem(path: Path) -> str | None:
    premain = "dev.krasnokamen.agent.javaagent.KrasnokamenClientAgent"
    entry = f"Premain-Class: {premain}".encode()
    try:
        with ZipFile(path) as jar, jar.open("META-INF/MANIFEST.MF") as manifest:
            for line in manifest:
                line = line.rstrip(b"\r\n")
                if not line:
                    break
                if line == entry:
                    jar.getinfo(premain.replace(".", "/") + ".class")
                    return None
    except (BadZipFile, KeyError, OSError) as error:
        return str(error)
    return f"manifest does not declare {premain} as Premain-Class"


def _agent_jar_path() -> Path:
    """Resolve a built agent that uses the current MCP configuration."""
    override = os.environ.get("KRASNOKAMEN_JAVA_AGENT_JAR")
    if override:
        path = Path(override).expanduser()
        if (problem := _agent_jar_problem(path)) is not None:
            raise MissingCapability(f"KRASNOKAMEN_JAVA_AGENT_JAR {path}: {problem}")
        return path
    libs = sibling_root("loader") / "java-agent/build/libs"
    current, rejected = [], []
    for path in sorted(libs.glob("*.jar")):
        if (problem := _agent_jar_problem(path)) is None:
            current.append(path)
        else:
            rejected.append(f"{path.name}: {problem}")
    if len(current) == 1:
        return current[0]
    if current:
        names = ", ".join(path.name for path in current)
        raise MissingCapability(f"multiple current java-agent jars in {libs}: {names}; set KRASNOKAMEN_JAVA_AGENT_JAR")
    details = "; ".join(rejected) or "no jars found"
    raise MissingCapability(
        f"no current java-agent jar in {libs} ({details}); "
        "build :java-agent:jar once through mem-run or set KRASNOKAMEN_JAVA_AGENT_JAR"
    )


@in_phase("client_start")
def start_client(
    *,
    game_dir: Path,
    log_path: Path,
    token: str,
    mcp_port: int,
    username: str,
    display: str,
    platform: str | None = None,
    client_profile: str | None = None,
    window_size: tuple[int, int] | None = None,
    sound_sink: str | None = None,
    ready_timeout_seconds: float | None = _CLIENT_READY_TIMEOUT_SECONDS,
) -> tuple[subprocess.Popen[Any], Any]:
    """Launch a real client and return (process, log_handle) once MCP is ready.

    ``client_profile`` selects the launch. ``None`` (legacy default) preserves
    the historic no-Loader Fabric agent task ``:fabric-agent:runClientMcp`` —
    that module is a NeoForge mod despite its directory name, so ``None`` must
    never be described as vanilla Minecraft. Explicit ``vanilla`` runs the
    true plain-Mojang 26.1.2 client: the unmodified ``net.minecraft.client.main.Main``
    from locally cached Mojang metadata plus ``-javaagent`` instrumentation
    (``tools/harness/java_launcher.py::vanilla_command``), no modloader, one
    direct Java process per client (512M heap, isolated natives/game dir,
    read-only Gradle/Prism caches). ``loader`` requires an explicit platform and
    uses the matching Loader task; ``svc``/``dh`` reuse the real
    ``:loader-fabric:runClientMcp`` Fabric launch with the pinned publisher
    jar staged into the run's isolated ``game_dir/mods`` (verified
    size/sha512/sha1, fail-closed before launch starts).
    ``svc-pure``/``dh-pure`` instead launch MC 26.3 Fabric Knot directly with
    only Fabric API, the verified publisher jar and the MCP agent; no Loader
    classes or Gradle run task are used. Prewritten game options are preserved.
    Readiness is the MCP port accepting (via log/process events), followed by
    Minecraft's ``Setting user:`` initialization on either direct-Java path;
    the call never returns merely because time passed.
    Profile artifacts stay under the caller's game dir (runs/RunJava or a
    worktree .analysis dir on the games disk), never the root disk.
    ``sound_sink`` names an audible client's own null sink on the private
    graph, whose description equals its name: OpenAL opens it by that name
    (``soundDevice``; OpenAL Soft ignores ``PULSE_SINK`` for its default)
    and game sound is at full volume. Without it the client plays muted
    into ``agents-null``.
    ``ready_timeout_seconds`` bounds the event-driven MCP readiness wait.
    Loader live gates pass None: cold Gradle builds finish on MCP readiness or process exit,
    not an arbitrary compilation deadline. Cancellation still tears down the process group.
    """
    if not token:
        raise ValueError("token must not be empty")
    if not isinstance(mcp_port, int) or not 1 <= mcp_port <= 65535:
        raise ValueError(f"mcp_port must be 1..65535, got {mcp_port!r}")
    if not USERNAME_RE.match(username or ""):
        raise ValueError(
            f"username must be 1..16 ASCII letters, digits, or underscores, got {username!r}"
        )
    if not display:
        raise ValueError("display must not be empty")
    if platform is not None and platform not in PLATFORMS:
        raise ValueError(f"platform must be one of {PLATFORMS}, got {platform!r}")
    if client_profile is not None and client_profile not in CLIENT_PROFILES:
        raise ValueError(f"client_profile must be one of {CLIENT_PROFILES}, got {client_profile!r}")
    resolved = _resolve_profile_task(client_profile, platform)
    task = resolved["task"]
    pure_target = client_profile in ("svc-pure", "dh-pure")
    game_dir = REPO_ROOT / game_dir if not game_dir.is_absolute() else game_dir
    game_dir.mkdir(parents=True, exist_ok=True)
    options = game_dir / "options.txt"
    audio_options = {"soundCategory_master": "1.0" if sound_sink is not None else "0.0",
                     "soundCategory_music": "0.0"}
    if sound_sink is not None:
        audio_options["soundDevice"] = sound_sink
    lines = options.read_text().splitlines() if options.exists() else ["version:4790", "onboardAccessibility:false"]
    lines = [line for line in lines if line.partition(":")[0] not in (*audio_options, "soundDevice")]
    options.write_text("\n".join(lines + [f"{key}:{value}" for key, value in audio_options.items()]) + "\n")
    if client_profile in ("svc", "dh"):
        _stage_profile_mods(client_profile, resolved["platform"], game_dir)
    if port_open(mcp_port):
        raise RuntimeError(
            f"MCP port {mcp_port} is already in use; stop the existing client first"
        )
    env = os.environ.copy()
    # HOME alone does not change Java's user.home on Unix. Pass the property
    # to Gradle and its forked client so Forge's assets root is private too.
    home = game_dir / ".home"
    home.mkdir(parents=True, exist_ok=True)
    env["HOME"] = str(home)
    env["JAVA_TOOL_OPTIONS"] = (
        f'{env.get("JAVA_TOOL_OPTIONS", "")} -Duser.home="{home}"'
    ).strip()
    # Only the harness-owned Weston may reach this client; audio is the OpenAL
    # null backend with no audio server reachable (owner rule, never the
    # owner's speakers or microphone).
    use_weston(env, display)
    # CI makes Loom start a second display instead of using the harness display.
    env.pop("CI", None)
    env.update(
        {
            "KRASNOKAMEN_CLIENT_MCP_TOKEN": token,
            "KRASNOKAMEN_CLIENT_MCP_PORT": str(mcp_port),
            "KRASNOKAMEN_CLIENT_MCP_GAME_DIR": str(game_dir),
            "KRASNOKAMEN_CLIENT_MCP_USERNAME": username,
        }
    )
    from .audio import force_java_audio_isolation, require_java_audio_isolation, require_java_private_audio
    if sound_sink is None:
        force_java_audio_isolation(env, game_dir)
        require_java_audio_isolation(env, game_dir)
    else:
        require_java_private_audio(env, game_dir, sound_sink)
    log_path.parent.mkdir(parents=True, exist_ok=True)
    log_handle = log_path.open("wb")
    try:
        if client_profile == "vanilla":
            from .java_launcher import vanilla_command

            command = vanilla_command(
                game_dir=game_dir, username=username, agent_jar=_agent_jar_path())
            if window_size is not None:
                if min(window_size) < 1:
                    raise ValueError("client window dimensions must be positive")
                command.extend(["--width", str(window_size[0]), "--height", str(window_size[1])])
            process = subprocess.Popen(
                command,
                cwd=REPO_ROOT,
                env=env,
                stdout=log_handle,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        elif pure_target:
            from .pure_target_fabric import pure_target_fabric_command

            command = pure_target_fabric_command(
                client_profile.removesuffix("-pure"), game_dir=game_dir, username=username,
                agent_jar=_agent_jar_path(),
                gradle_home=Path(env["GRADLE_USER_HOME"]) if env.get("GRADLE_USER_HOME") else None,
                window_size=window_size)
            process = subprocess.Popen(
                command,
                cwd=game_dir,
                env=env,
                stdout=log_handle,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        else:
            from .java_launcher import gradle_project_cache, modded_gradle_arguments, write_gradle_init

            loader_root = sibling_root("loader")
            # Resolve the build cache before the private HOME/user.home reaches
            # Gradle; otherwise each client recompiles Minecraft in game/.home.
            env["GRADLE_USER_HOME"] = str(ensure_loader_gradle_home(loader_root).resolve())
            gradlew = loader_root / "gradlew"
            if not (gradlew.is_file() and os.access(gradlew, os.X_OK)):
                raise RuntimeError(f"missing executable Gradle wrapper: {gradlew}")
            init = write_gradle_init(game_dir, task, cap_heap="JDK_JAVA_OPTIONS" not in env)
            process = subprocess.Popen(
                [
                    str(gradlew),
                    "--no-daemon",
                    "--no-configuration-cache",
                    "--init-script", str(init),
                    "--project-cache-dir", str(gradle_project_cache(loader_root, task)),
                    "-p",
                    str(loader_root),
                    f"-Pkrasnokamen.clientMcp.gameDir={game_dir}",
                    f"-Pkrasnokamen.clientMcp.username={username}",
                    *modded_gradle_arguments(task),
                ],
                cwd=REPO_ROOT,
                env=env,
                stdout=log_handle,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
    except Exception:
        log_handle.close()
        raise
    try:
        wait_port(mcp_port, ready_timeout_seconds, process, log_path=log_path,
                  phase_name="client_start")
        if client_profile == "vanilla" or pure_target:
            # premain exposes MCP before Minecraft.getInstance() is assigned.
            # This constructor log precedes the render loop's event snapshots.
            def initialized():
                code = process.poll()
                if code is not None:
                    raise ChildExited("Java exited before Minecraft initialized", code, log_path)
                text = log_path.read_text(errors="replace")
                return "Setting user:" in text, text
            wait_for_path_condition(log_path, _CLIENT_READY_TIMEOUT_SECONDS, initialized)
    except BaseException:
        stop_process(process)
        log_handle.close()
        raise
    return process, log_handle
