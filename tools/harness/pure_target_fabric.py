"""MC 26.3 publisher-only Fabric endpoints; no Krasnokamen Loader or Gradle run task.

Use ``build-bootstrap`` once, with the pinned Fabric loader in the usual Gradle
cache. Agent and publisher jars are inputs, never downloaded or built on launch.
"""
from __future__ import annotations

import argparse
from functools import lru_cache
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory
from zipfile import BadZipFile, ZipFile, ZipInfo

from .java_launcher import library_path, vanilla_command, verified
from .matrix_api import MissingCapability

_HERE = Path(__file__).resolve().parent
_INPUTS = _HERE.parents[1] / ".analysis/pure-target-fabric-inputs"
_PINS = json.loads((_HERE / "pure-target-fabric-artifacts.json").read_text())
_VERSION = _PINS["minecraft"]["version"]
_MAIN = "dev.krasnokamen.harness.PureTargetFabric"
_AGENT_PACKAGE = "dev/krasnokamen/agent/"
_AGENT = "dev.krasnokamen.agent.javaagent.KrasnokamenClientAgent"
_TASK = "direct-java:" + _MAIN
_BOOTSTRAP_ENV = "KRASNOKAMEN_PURE_TARGET_BOOTSTRAP_JAR"
_MOD_ENV = {"api": "KRASNOKAMEN_FABRIC_API_JAR", "svc": "KRASNOKAMEN_SVC_JAR", "dh": "KRASNOKAMEN_DH_JAR"}
_LOADER = _PINS["fabric"]["libraries"][0]
_LOADED_RECEIPT = "pure-target-loaded-mods.tsv"


def resolve_pure_target_profile(profile: str, platform: str | None = None) -> dict:
    if profile not in ("svc", "dh") or platform not in (None, "fabric"):
        raise ValueError(f"Pure target requires svc or dh on Fabric; got {profile!r}/{platform!r}")
    return {"platform": "fabric", "task": _TASK, "label": f"Fabric 26.3 + publisher {profile} + MCP java-agent",
            "composition": ["mojang-26.3", "fabric-loader", "fabric-api", profile, "java-agent"]}


def _inputs() -> Path:
    return Path(os.environ.get("KRASNOKAMEN_PURE_TARGET_INPUTS", _INPUTS)).expanduser()


def _gradle_home(gradle_home: Path | None) -> Path:
    return gradle_home or Path(os.environ.get("GRADLE_USER_HOME", Path.home() / ".gradle")).expanduser()


def _fabric_library(pin: dict, gradle_home: Path) -> Path:
    group, artifact, version = pin["name"].split(":")
    relative = f"{group.replace('.', '/')}/{artifact}/{version}/{artifact}-{version}.jar"
    url = "https://maven.fabricmc.net/" + relative
    entry = {"name": pin["name"], "downloads": {"artifact": {**pin, "path": relative, "url": url}}}
    try:
        return library_path(entry, gradle_home, [_inputs() / "libraries"])
    except MissingCapability as error:
        raise MissingCapability(f"{error}; size {pin['size']}, sha1 {pin['sha1']}") from error


@lru_cache(maxsize=128)
def _digest(path: Path, algorithm: str, size: int, modified: int) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, algorithm).hexdigest()


def _checks(path: Path, pin: dict) -> dict:
    stat = path.stat()
    if stat.st_size != pin["size"]:
        return {"size_ok": False, "sha1_ok": False, "sha512_ok": False}
    return {"size_ok": True, **{f"{algorithm}_ok": _digest(path, algorithm, stat.st_size, stat.st_mtime_ns)
                                 == pin[algorithm] for algorithm in ("sha1", "sha512")}}


def _mod_record(profile: str, default: Path | None = None) -> dict:
    pin = _PINS["mods"][profile]
    path = Path(os.environ.get(_MOD_ENV[profile], default or _inputs() / pin["filename"])).expanduser().resolve()
    present = path.is_file()
    checks = _checks(path, pin) if present else {}
    detail = {} if present and all(checks.values()) else {
        "detail": f"{profile}: {'size/hash mismatch' if present else 'jar missing'} at {path}; "
                  f"published {pin['url']}; size {pin['size']}; sha1 {pin['sha1']}; sha512 {pin['sha512']}"
    }
    return {**pin, "local_path": str(path), "present": present, **checks, **detail}


def pure_target_fabric_prerequisites(profile: str, platform: str | None = None, *,
                                     gradle_home: Path | None = None) -> dict:
    resolved = resolve_pure_target_profile(profile, platform)
    home = _gradle_home(gradle_home)
    api_cache = home / "caches/modules-2/files-2.1/net.fabricmc.fabric-api/fabric-api"
    api = _PINS["mods"]["api"]
    cached_api = api_cache / api["version"] / api["sha1"] / api["filename"]
    return {"client_profile": profile, **resolved, "minecraft": _PINS["minecraft"],
            "jar": _mod_record(profile), "fabric_api": _mod_record("api", cached_api if cached_api.is_file() else None)}


def _check_archive(archive: ZipFile, label: str, staged: bool = False) -> None:
    entries = set(archive.namelist())
    if "krasnokamen-loader" in Path(label).name or any(
        "/dev/krasnokamen/loader/" in "/" + name and name.endswith(".class") for name in entries
    ):
        raise MissingCapability(f"pure-target Fabric: Krasnokamen Loader classes or jar at {label}")
    if "META-INF/MANIFEST.MF" in entries:
        main = archive.read("META-INF/MANIFEST.MF").replace(b"\r\n", b"\n").split(b"\n\n", 1)[0]
        for line in main.replace(b"\n ", b"").splitlines():
            name, _, value = line.partition(b":")
            if name.lower() == b"class-path":
                # SVC's manifest names build-time siblings that aren't shipped separately.
                # Only simple sibling names are safe inside the exact two-jar staged directory.
                if not staged or any(not re.fullmatch(rb"[A-Za-z0-9_.+-]+\.jar", entry)
                                     for entry in value.split()):
                    raise MissingCapability(f"pure-target Fabric: unpinned manifest Class-Path at {label}")
    if "fabric.mod.json" in entries:
        mod = json.loads(archive.read("fabric.mod.json"))
        if mod["id"].replace("-", "_") == "krasnokamen_loader":
            raise MissingCapability(f"pure-target Fabric: Krasnokamen Loader mod at {label}")
        for nested in mod.get("jars", []):
            name = nested["file"]
            with ZipFile(io.BytesIO(archive.read(name))) as nested_jar:
                _check_archive(nested_jar, f"{label}!/{name}")


@lru_cache(maxsize=256)
def _inspect_archive(path: Path, size: int, modified: int, staged: bool) -> None:
    try:
        with ZipFile(path) as archive:
            _check_archive(archive, str(path), staged)
    except (BadZipFile, KeyError, ValueError) as error:
        raise MissingCapability(f"pure-target Fabric: cannot inspect {path}: {error}") from error


def _inspect(path: Path, *, staged: bool = False) -> None:
    stat = path.stat()
    _inspect_archive(path, stat.st_size, stat.st_mtime_ns, staged)


def _verify_agent(path: Path, main: str) -> str:
    if not path.is_file():
        raise MissingCapability(f"pure-target Fabric: missing {main} jar at {path}")
    _inspect(path)
    with ZipFile(path) as jar:
        if ("META-INF/MANIFEST.MF" not in jar.namelist()
                or f"Premain-Class: {main}".encode() not in jar.read("META-INF/MANIFEST.MF").splitlines()
                or main.replace(".", "/") + ".class" not in jar.namelist()):
            raise MissingCapability(f"pure-target Fabric: wrong premain jar at {path}; expected {main}")
    stat = path.stat()
    return _digest(path, "sha256", stat.st_size, stat.st_mtime_ns)


def _project_agent(source: Path, game_dir: Path) -> dict:
    # An unmodified fat -javaagent jar works for vanilla, but adding it to Knot
    # would define a second org.objectweb.asm.MethodVisitor in the child loader.
    # Keep the original agent/bridge bytes and use the pinned Fabric ASM and Mojang Gson.
    target = game_dir / "mcp-knot-agent.jar"
    with TemporaryDirectory(dir=game_dir) as tmp:
        staged = Path(tmp) / target.name
        with ZipFile(source) as src, ZipFile(staged, "w") as dst:
            for name in sorted(src.namelist()):
                if name.startswith(_AGENT_PACKAGE) and not name.endswith("/"):
                    dst.writestr(ZipInfo(name), src.read(name))
        staged.replace(target)
    stat = target.stat()
    return {"local_path": str(target), "sha256": _digest(target, "sha256", stat.st_size, stat.st_mtime_ns)}


def _stage_mods(game_dir: Path, mods: list[dict]) -> dict[str, Path]:
    mods_dir = game_dir / "mods"
    if mods_dir.is_symlink():
        raise MissingCapability(f"pure-target Fabric: mods directory is a symlink: {mods_dir}")
    mods_dir.mkdir(parents=True, exist_ok=True)
    stage = {mod["mod_id"]: mods_dir / mod["filename"] for mod in mods}
    unexpected = set(mods_dir.iterdir()) - set(stage.values())
    if unexpected:
        raise MissingCapability(f"pure-target Fabric: unexpected mods in {mods_dir}: {sorted(p.name for p in unexpected)}")
    for mod in mods:
        destination = stage[mod["mod_id"]]
        if destination.is_symlink():
            raise MissingCapability(f"pure-target Fabric: staged mod is a symlink: {destination}")
        if not destination.exists():
            shutil.copyfile(mod["local_path"], destination)
        if not all(_checks(destination, mod).values()):
            raise MissingCapability(f"pure-target Fabric: staged mod does not match publisher: {destination}")
        _inspect(destination, staged=True)
    return stage


def pure_target_fabric_command(profile: str, *, game_dir: Path, username: str, agent_jar: Path,
                               gradle_home: Path | None = None, window_size: tuple[int, int] | None = None) -> list[str]:
    """Stage verified jars and return argv; caller owns Weston, audio, MCP credentials and wait lifecycle."""
    if os.environ.get("KRASNOKAMEN_JAVA_VERSION") != _VERSION:
        raise MissingCapability(f"pure-target Fabric: set KRASNOKAMEN_JAVA_VERSION={_VERSION}")
    if window_size is not None and min(window_size) < 1:
        raise ValueError("client window dimensions must be positive")
    game_dir, agent_jar = game_dir.resolve(), agent_jar.resolve()
    home = _gradle_home(gradle_home)
    info = pure_target_fabric_prerequisites(profile, gradle_home=home)
    mods = [info["fabric_api"], info["jar"]]
    for mod in mods:
        if "detail" in mod:
            raise MissingCapability(mod["detail"])
    bootstrap = Path(os.environ.get(_BOOTSTRAP_ENV, _inputs() / "pure-target-fabric.jar")).expanduser().resolve()
    bootstrap_sha = _verify_agent(bootstrap, _MAIN)
    agent_sha = _verify_agent(agent_jar, _AGENT)
    fabric_pins = _PINS["fabric"]["libraries"]
    fabric_libraries = [_fabric_library(pin, home) for pin in fabric_pins]
    loader_jar = fabric_libraries[0]
    metadata = Path(os.environ.get("KRASNOKAMEN_JAVA_VERSION_METADATA",
                                   home / f"caches/fabric-loom/{_VERSION}/mojang_minecraft_info.json")).expanduser()
    verified(metadata, _PINS["minecraft"], "pure-target Fabric Mojang metadata")
    plain = vanilla_command(game_dir=game_dir, username=username, agent_jar=agent_jar,
                            metadata_path=metadata, gradle_home=home,
                            library_roots=[_inputs() / "libraries", home / "caches/minecraft/libraries",
                                           Path.home() / ".local/share/PrismLauncher/libraries"])
    cp_at = plain.index("-cp")
    mojang = list(map(Path, plain[cp_at + 1].split(os.pathsep)))
    classpath = [bootstrap, *fabric_libraries, *mojang]
    for jar in classpath:
        _inspect(jar)
    stage = _stage_mods(game_dir, mods)
    knot_agent = _project_agent(agent_jar, game_dir)
    (game_dir / _LOADED_RECEIPT).unlink(missing_ok=True)
    (game_dir / "krasnokamen-profile.json").write_text(json.dumps({
        **info,
        "classpath": [str(path) for path in classpath],
        "fabric_launcher_profile": _PINS["fabric"]["source"],
        "fabric_libraries": [{**pin, "local_path": str(path)} for pin, path in zip(fabric_pins, fabric_libraries)],
        "bootstrap": {"local_path": str(bootstrap), "sha256": bootstrap_sha},
        "mcp_java_agent": {"local_path": str(agent_jar), "sha256": agent_sha},
        "knot_agent": knot_agent,
        "staged_mods": {ident: str(path) for ident, path in stage.items()},
        "runtime_origin_receipt": _LOADED_RECEIPT,
    }, indent=2, sort_keys=True) + "\n")
    settings = {"clientJar": mojang[-1], "minecraftVersion": _VERSION,
                "agentJar": knot_agent["local_path"], "loaderJar": loader_jar,
                "loaderVersion": _LOADER["name"].split(":")[-1],
                "apiJar": stage["fabric-api"], "apiVersion": mods[0]["version"],
                "modId": mods[1]["mod_id"], "modVersion": mods[1]["version"], "modJar": stage[mods[1]["mod_id"]]}
    jvm = [option for option in plain[:cp_at] if not option.startswith(("-javaagent:", "-Xmx"))]
    # DH builds client-side LODs; it cannot share the plain-Mojang 512 MiB cap.
    jvm.extend(["-Xmx1024M", f"-javaagent:{bootstrap}"])
    args = plain[cp_at + 3:]
    if window_size is not None:
        args.extend(["--width", str(window_size[0]), "--height", str(window_size[1])])
    return [*jvm, *_PINS["fabric"]["jvm"], "-Dfabric.development=false",
            *(f"-Dkrasnokamen.pureTarget.{key}={value}" for key, value in settings.items()),
            "-cp", os.pathsep.join(map(str, classpath)), _MAIN, *args]


def _build_bootstrap(output: Path, gradle_home: Path) -> None:
    loader = _fabric_library(_LOADER, gradle_home)
    java = shutil.which("java")
    if java is None:
        raise MissingCapability("pure-target Fabric: a Java 25 JDK is required")
    jdk_bin = Path(java).resolve().parent
    output.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=output.parent) as tmp:
        build = Path(tmp)
        sources = _HERE / "pure_target_fabric_java" / "PureTargetFabric.java"
        classes = build / "classes"
        manifest = build / "MANIFEST.MF"
        manifest.write_text(f"Premain-Class: {_MAIN}\n")
        subprocess.run([str(jdk_bin / "javac"), "--release", "25", "-classpath", str(loader),
                        "-d", str(classes), str(sources)], check=True)
        jar = build / "bootstrap.jar"
        subprocess.run([str(jdk_bin / "jar"), "--create", "--file", str(jar), "--manifest", str(manifest),
                        "--date=2020-01-01T00:00:00Z", "-C", str(classes), "."], check=True)
        jar.replace(output)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("build-bootstrap", "compose"))
    parser.add_argument("--output", type=Path, default=_inputs() / "pure-target-fabric.jar")
    parser.add_argument("--profile", choices=("svc", "dh"))
    parser.add_argument("--game-dir", type=Path)
    parser.add_argument("--agent-jar", type=Path)
    parser.add_argument("--username", default="PureFabric")
    args = parser.parse_args()
    if args.action == "build-bootstrap":
        _build_bootstrap(args.output.resolve(), _gradle_home(None))
    else:
        if args.profile is None or args.game_dir is None or args.agent_jar is None:
            parser.error("compose requires --profile, --game-dir and --agent-jar")
        print(json.dumps(pure_target_fabric_command(args.profile, game_dir=args.game_dir,
                                                   agent_jar=args.agent_jar, username=args.username)))


if __name__ == "__main__":
    main()
