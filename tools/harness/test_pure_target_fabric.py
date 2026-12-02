from __future__ import annotations

import hashlib
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from . import pure_target_fabric as fabric
from .matrix_api import MissingCapability


def jar_bytes(**entries: bytes) -> bytes:
    stream = io.BytesIO()
    with ZipFile(stream, "w") as jar:
        for name, body in entries.items():
            jar.writestr(name, body)
    return stream.getvalue()


def pinned(path: Path, mod_id: str, body: bytes) -> dict:
    path.write_bytes(body)
    return {"local_path": str(path), "filename": path.name, "mod_id": mod_id, "size": len(body),
            "sha1": hashlib.sha1(body).hexdigest(), "sha512": hashlib.sha512(body).hexdigest()}


class PureTargetFabricTest(unittest.TestCase):
    def setUp(self) -> None:
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def test_unknown_mod_or_directory_cannot_be_reused_as_a_pure_profile(self) -> None:
        game = self.root / "game"
        mods = game / "mods"
        mods.mkdir(parents=True)
        # Fabric scans subdirectories as well as the immediate mods/*.jar glob.
        (mods / "imported").mkdir()
        with self.assertRaisesRegex(MissingCapability, "unexpected mods.*imported"):
            fabric._stage_mods(game, [])

    def test_publisher_bytes_survive_staging_and_tampering_is_refused(self) -> None:
        files = {
            "fabric-api": jar_bytes(**{"fabric.mod.json": b'{"id":"fabric-api"}', "api.class": b"api"}),
            "voicechat": jar_bytes(**{
                "fabric.mod.json": b'{"id":"voicechat"}', "voice.class": b"voice",
                "META-INF/MANIFEST.MF": b"Manifest-Version: 1.0\r\nClass-Path: voicechat-build-\r\n only.jar\r\n",
            }),
        }
        mods = [pinned(self.root / (mod_id + ".jar"), mod_id, body) for mod_id, body in files.items()]
        game = self.root / "game"
        staged = fabric._stage_mods(game, mods)
        self.assertEqual({mod_id: path.read_bytes() for mod_id, path in staged.items()}, files)
        original = files["voicechat"]
        staged["voicechat"].write_bytes(bytes([original[0] ^ 1]) + original[1:])
        with self.assertRaisesRegex(MissingCapability, "does not match publisher.*voicechat.jar"):
            fabric._stage_mods(game, mods)

    def test_shaded_loader_classes_are_rejected_even_in_nested_publisher_jars(self) -> None:
        body = jar_bytes(**{
            "fabric.mod.json": json.dumps({"id": "voicechat", "jars": [{"file": "outers/renamed.jar"}]}).encode(),
            "outers/renamed.jar": jar_bytes(**{
                "META-INF/versions/25/dev/krasnokamen/loader/fabric/Loader.class": b"hidden",
            }),
        })
        mods = [pinned(self.root / "voicechat.jar", "voicechat", body)]
        with self.assertRaisesRegex(MissingCapability, "Krasnokamen Loader classes.*!/outers/renamed.jar"):
            fabric._stage_mods(self.root / "game", mods)

    def test_manifest_cannot_add_an_unpinned_second_classpath(self) -> None:
        extra = self.root / "agent.jar"
        extra.write_bytes(jar_bytes(**{"META-INF/MANIFEST.MF": b"Manifest-Version: 1.0\r\nClass-Path: extra.jar\r\n"}))
        with self.assertRaisesRegex(MissingCapability, "unpinned manifest Class-Path.*agent.jar"):
            fabric._inspect(extra)

    def test_publisher_manifest_cannot_escape_its_isolated_mods_directory(self) -> None:
        body = jar_bytes(**{"META-INF/MANIFEST.MF":
                            b"Manifest-Version: 1.0\r\nClass-Path: %2e%2e%2foutside.jar\r\n"})
        mods = [pinned(self.root / "voicechat.jar", "voicechat", body)]
        with self.assertRaisesRegex(MissingCapability, "unpinned manifest Class-Path.*voicechat.jar"):
            fabric._stage_mods(self.root / "game", mods)

    def test_knot_agent_preserves_mcp_without_shadowing_fabric_or_mojang_dependencies(self) -> None:
        stock_agent = self.root / "stock.jar"
        classes = {"dev/krasnokamen/agent/javaagent/KrasnokamenClientAgent.class": b"premain",
                   "dev/krasnokamen/agent/mcp/McpHttpServer.class": b"bridge"}
        stock_agent.write_bytes(jar_bytes(**classes, **{
            "org/objectweb/asm/MethodVisitor.class": b"duplicate-asm",
            "com/google/gson/Gson.class": b"duplicate-gson",
        }))
        projection = fabric._project_agent(stock_agent, self.root)
        with ZipFile(projection["local_path"]) as jar:
            self.assertEqual({name: jar.read(name) for name in jar.namelist()}, classes)

    def test_target_version_is_never_substituted(self) -> None:
        with patch.dict("os.environ", {"KRASNOKAMEN_JAVA_VERSION": "26.1.2"}):
            with self.assertRaisesRegex(MissingCapability, "KRASNOKAMEN_JAVA_VERSION=26.3"):
                fabric.pure_target_fabric_command("dh", game_dir=self.root / "game", username="Gate",
                                                  agent_jar=self.root / "java-agent.jar")
        self.assertFalse((self.root / "game").exists())
