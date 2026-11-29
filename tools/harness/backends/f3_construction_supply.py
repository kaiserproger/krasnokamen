"""Observe an active retained fortress bill and its town-tended stone furnace."""
from __future__ import annotations

import hashlib
import os
import re
from pathlib import Path

from . import scene_shot, village_autonomy_qa as village

WORLD_ENV = "KRASNOKAMEN_F3_SCENE_WORLD"
WORLD_HASHES = {
    "checkpoint.marker": "e0357e385d99f496d62306a2a12708cd1f6b668e60eab656bb10c77bc9e26a09",
    "native/state.redb": "a8091a364c9c81fd957c32012129e7f79941e2d8448847a48927410ae90764c8",
}


def retained_world() -> str:
    value = os.environ.get(WORLD_ENV)
    if not value:
        raise ValueError(f"{WORLD_ENV} must name the retained run-2 checkpoint 309939 world")
    root = Path(value).expanduser().resolve()
    for relative, expected in WORLD_HASHES.items():
        path = root / relative
        if not path.is_file():
            raise ValueError(f"{WORLD_ENV}: missing {path}")
        with path.open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        if actual != expected:
            raise ValueError(f"{WORLD_ENV}: {path} sha256 {actual} != {expected}")
    journal = root / "journal"
    if journal.exists() and any(path.is_file() for path in journal.rglob("*")):
        raise ValueError(f"{WORLD_ENV}: unexpected journal files in {journal}")
    return str(root)


def execute(probe, artifact, steps, client):
    shots = scene_shot.execute(probe, artifact, steps[:4], client)
    status = village._project_status(probe, lambda: shots.append(
        scene_shot.capture_native(probe, artifact, "f3-active-fortress")))
    body = village._dialog_body(status)
    probe.report["f3_project_dialog"] = body
    project = re.search(
        r"(?m)^(?:Spanish fortress|spanish_fortress) L1 · [^\n]+\n(\d+)/(\d+)\n91 71 76\nBuilder: [^\n]+$",
        body,
    )
    probe.check("f3_active_fortress_bill", project is not None
                and int(project[1]) < int(project[2]))
    shots.extend(scene_shot.execute(probe, artifact, steps[4:], client))
    return shots
