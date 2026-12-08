"""Load the D68 crash drill's checkpoint before daughter-outpost admission."""
from __future__ import annotations

import hashlib
import os
from pathlib import Path

WORLD_ENV = "KRASNOKAMEN_F2_SCENE_WORLD"
WORLD_HASHES = {
    "checkpoint.marker": "1c9b058dd403369e7cff76b218d24515fb1bdcc3fd97874288c0037f510f8816",
    "native/state.redb": "f9017a9b9c39faffb28bffd7e476f6d6f76767ee997acdcd99d2bb40fd6d618e",
}


def retained_world() -> str:
    value = os.environ.get(WORLD_ENV)
    if not value:
        raise ValueError(f"{WORLD_ENV} must name the sealed D68 pre-admission checkpoint")
    root = Path(value).expanduser().resolve()
    for relative, expected in WORLD_HASHES.items():
        path = root / relative
        if not path.is_file():
            raise ValueError(f"{WORLD_ENV}: missing {path}")
        with path.open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        if actual != expected:
            raise ValueError(f"{WORLD_ENV}: {path} sha256 {actual} != {expected}")
    # No WAL may advance the saved simulation before the client runs it.
    for entry in root.rglob("*"):
        if entry.is_file() and entry.relative_to(root).as_posix() not in (*WORLD_HASHES, "before.json"):
            raise ValueError(f"{WORLD_ENV}: unexpected checkpoint file {entry}")
    return str(root)
