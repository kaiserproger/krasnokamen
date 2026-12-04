"""Live fixture inputs from complete overworld WAL batches, not product-only log markers."""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from .. import runtime, wal_frame
from . import battle_recovery


class PublishedBattle:
    def __init__(self, archive: Path):
        self.archive = archive
        self.tick = -1
        self.image: dict[str, Any] | None = None
        self.entities: dict[int, dict[str, Any]] = {}

    def _advance(self):
        paths = ((wal_frame.span(path.name), path) for path in self.archive.glob("batch-*.bin"))
        for span, path in sorted((span, path) for span, path in paths if span and span[1] > self.tick):
            try:
                frame = wal_frame.decode(path.read_bytes(), span)
            except wal_frame.TornFrame:
                break
            for line in frame.payload.splitlines():
                if not any(key in line for key in (
                    b'"Battle', b'"Entity"', b'"EntityMotion"', b'"EntityState"',
                    b'"EntityAppearance"', b'"EntityVitals"', b'"RemoveEntity"'
                )):
                    continue
                for dimension, entry in battle_recovery._visit(json.loads(line)):
                    if dimension != "minecraft:overworld":
                        continue
                    self.image = battle_recovery.fold_battle(self.image, entry)
                    if "Entity" in entry:
                        entity = entry["Entity"]
                        self.entities[entity["id"]] = entity
                    if (post := entry.get("EntityState")) and post["id"] in self.entities:
                        entity = self.entities[post["id"]]
                        if post["tick"] >= entity["tick"]:
                            state = post["state"]
                            entity.update(state=state, tick=post["tick"], age=state["age"],
                                          breed_cooldown=state["breed_cooldown"])
                    post = entry.get("EntityAppearance") or entry.get("EntityVitals")
                    if post and (entity := self.entities.get(post["id"])) and post["tick"] >= entity["tick"]:
                        entity.update(alive=post["alive"], health=post["health"], tick=post["tick"])
                    if (motion := entry.get("EntityMotion")) and motion["id"] in self.entities:
                        self.entities[motion["id"]].update(pos=motion["pos"], vel=motion["vel"])
                    if "RemoveEntity" in entry:
                        self.entities.pop(entry["RemoveEntity"]["id"], None)
            self.tick = frame.hi

    def wait(self, read, timeout: float = 120, process=None):
        def ready():
            self._advance()
            value = read(self)
            return value is not None, value

        return runtime.wait_for_path_condition(self.archive / "published", timeout, ready, process)

    def wait_after(self, elapsed: int, process=None):
        return self.wait(lambda state: state.image if state.image and
                         state.image["battle"]["elapsed_ticks"] > elapsed else None, process=process)
