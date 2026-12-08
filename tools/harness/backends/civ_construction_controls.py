"""Native client witnesses for the Spain builder-clock and perimeter controls."""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import subprocess
from typing import Any

from . import item_merge, native_client
from .probe_steps import ProbeSteps

BUILDER_SHUN = "builder_shun_rotates_on_simulated_ticks"
STALL_WINDOW = "builder_stall_requires_simulated_window"
PERIMETER_ROUTE = "church_roof_uses_walkable_perimeter"
FOCUSED = {BUILDER_SHUN: "shun", PERIMETER_ROUTE: "perimeter"}
INPUT_ENV = "KRASNOKAMEN_SPAIN_CONSTRUCTION_FIXTURES"


def input_for(scenario: str) -> tuple[Path, dict[str, Any]]:
    root = os.environ.get(INPUT_ENV)
    if not root:
        raise ValueError(f"{scenario} requires {INPUT_ENV} from export_spain_construction_control_worlds")
    fixture = Path(root).expanduser().resolve() / FOCUSED[scenario]
    world = fixture / "world"
    meta = json.loads((fixture / "fixture.json").read_text())
    with (world / "native/state.redb").open("rb") as source:
        meta["checkpoint_sha256"] = hashlib.file_digest(source, "sha256").hexdigest()
    return world, meta


class _Replay:
    def __init__(self, probe: ProbeSteps, server: subprocess.Popen[Any], log: Path,
                 meta: dict[str, Any]) -> None:
        self.probe = probe
        self.server = server
        self.log = log
        self.meta = meta
        self.offset = log.stat().st_size

    def time(self) -> int:
        from .civilization_seed_qa import baseline_server_tick

        return baseline_server_tick(self.server, self.log, self.probe.remaining())

    def advance(self, target: int) -> int:
        ticks = target - self.time()
        if ticks <= 0:
            raise RuntimeError(f"cannot sprint {ticks} ticks to {target}")
        # The native sprint restores freeze at the terminal tick; account for
        # the decided tick, not just the requested budget on the wire.
        item_merge._sprint(self.server, self.log, max(1, ticks - 1), self.probe.remaining(limit=None))
        actual = self.time()
        if not target - 1 <= actual <= target + 1:
            raise RuntimeError(f"sprint did not stop at {target} simulated ticks: {actual}")
        return actual

    def stop_shift(self) -> None:
        # Verify the held day phase from a fresh ordered reply, not localized chat.
        needle = "The time is 10000"
        count = self.log.read_text(errors="replace").count(needle)
        item_merge._console(self.server, "time set 10000")
        item_merge._console(self.server, "time query daytime")
        item_merge._wait_log(self.log, needle, count + 1, self.probe.remaining())

    def project(self, capture: Any = None) -> dict[str, Any] | None:
        from . import village_autonomy_qa as village

        return next((row for row in village._project_progress(village._project_status(self.probe, capture))
                     if row["blueprint"] == self.meta["blueprint"] and row["origin"] == self.meta["origin"]), None)

    def block(self, position: list[int]) -> str:
        from . import village_autonomy_qa as village

        return village._block_id(village._read(self.probe, tuple(position)))

    def command(self, command: str, reply: str) -> None:
        from . import village_autonomy_qa as village

        self.probe.report["fixture_commands"].append(command)
        before = village._recent_chat(self.probe.observe(), 20)
        self.probe.call("minecraft_send_chat", {"message": command, "command": True})
        self.probe.wait(lambda state: village._recent_chat(state, 20).count(reply) > before.count(reply),
                        f"confirmed_{command.split()[1]}_{reply}", timeout_seconds=15)

    def lines(self, needle: str) -> list[str]:
        with self.log.open("rb") as stream:
            stream.seek(self.offset)
            return [line for line in stream.read().decode(errors="replace").splitlines() if needle in line]

    def residents(self, *expected: dict[str, Any]) -> dict[str, dict[str, Any]]:
        from .civilization_seed_qa import entity_census

        rows = {row["entity_uuid"]: row for row in entity_census(self.probe, "minecraft:villager")["entities"]}
        observed = {row["uuid"]: rows[row["uuid"]] for row in expected if row["uuid"] in rows}
        if len(observed) != len(expected):
            raise RuntimeError(f"native client did not receive fixture villager UUIDs: {list(observed)}")
        return observed


def _bound_uuid(project: dict[str, Any] | None, *residents: dict[str, Any]) -> str | None:
    if project is None:
        return None
    return next((row["uuid"] for row in residents if row["label"] == project["builder"]), None)


def _close_resident(row: dict[str, Any], position: list[float]) -> bool:
    return all(abs(row[axis] - value) < 0.3 for axis, value in zip(("x", "y", "z"), position, strict=True))


def _release(replay: _Replay, start: int) -> dict[str, Any]:
    replay.advance(start + 1200)
    held = replay.time()
    # The native clock passes many global ticks without a world step. This
    # earns a capped elapsed charge on the old watcher, not on the fix.
    replay.probe.call("minecraft_wait_ticks", {"ticks": 220})
    replay.probe.check("shun_fixture_was_frozen", replay.time() == held)
    previous = replay.advance(start + 2860)
    if replay.lines("settlement_construction_stalled"):
        raise RuntimeError("the fixture released before the bounded observation window")
    for target in range(2880, 3041, 20):
        after = replay.advance(start + target)
        releases = replay.lines("settlement_construction_stalled")
        if releases:
            return {"previous": previous, "now": after, "lines": releases}
        previous = after
    raise RuntimeError("no release after a complete uninterrupted simulated shift window")


def _shun(replay: _Replay, detail: dict[str, Any], artifact: Path) -> None:
    probe = replay.probe
    a, b, c = replay.meta["residents"]
    names = a, b, c
    town = replay.meta["town"]
    initial = replay.project(lambda: native_client.capture(probe.client, artifact, "shun-incumbent"))
    start = replay.time()
    detail["initial"] = {"project": initial, "game_tick": start, "villagers": replay.residents(*names)}
    probe.check("shun_fixture_has_original_incumbent_and_storage_pair", _bound_uuid(initial, *names) == a["uuid"]
                and replay.block(replay.meta["storage"]) == "minecraft:chest"
                and all(_close_resident(detail["initial"]["villagers"][row["uuid"]], row["pos"]) for row in names))
    release = _release(replay, start)
    selected = replay.project(lambda: native_client.capture(probe.client, artifact, "shun-rotated"))
    detail["released"] = release | {"selected": selected, "selected_uuid": _bound_uuid(selected, *names)}
    probe.check("shun_fixture_observed_release", len(release["lines"]) == 1
                and 'recovery="builder_released"' in release["lines"][0]
                and f'builder=Some({a["uuid"]})' in release["lines"][0]
                and selected is not None and initial["done"] == selected["done"])
    probe.check(STALL_WINDOW,
                release["previous"] >= start + 2979 and release["now"] >= start + 3000)
    # Keep the same project/watcher but prevent the replacement from stalling
    # during the second contest. Both further contests remove only the current
    # binding via ordinary membership commands, and pair A with a fresh None.
    replay.stop_shift()
    replay.advance(release["previous"] + 24000 - 80)
    replay.command(f"settlement bind {town} {c['uuid']}", f"Bound {c['uuid']} to {town}.")
    replay.command(f"settlement unbind {b['uuid']}", f"Unbound {b['uuid']}.")
    before_tick = replay.advance(release["previous"] + 24000 - 40)
    before = replay.project(lambda: native_client.capture(probe.client, artifact, "shun-before-deadline"))
    replay.advance(release["now"] + 24000)
    replay.command(f"settlement bind {town} {b['uuid']}", f"Bound {b['uuid']} to {town}.")
    replay.command(f"settlement unbind {c['uuid']}", f"Unbound {c['uuid']}.")
    after_tick = replay.advance(release["now"] + 24040)
    after = replay.project(lambda: native_client.capture(probe.client, artifact, "shun-after-deadline"))
    before_uuid, after_uuid = _bound_uuid(before, *names), _bound_uuid(after, *names)
    detail["deadline"] = {"before": before, "before_tick": before_tick, "before_uuid": before_uuid,
                          "after": after, "after_tick": after_tick, "after_uuid": after_uuid}
    probe.check(BUILDER_SHUN, detail["released"]["selected_uuid"] == b["uuid"]
                and before_uuid == c["uuid"] and after_uuid == a["uuid"])


def _perimeter(replay: _Replay, detail: dict[str, Any], artifact: Path) -> None:
    probe = replay.probe
    meta = replay.meta
    initial = replay.project(lambda: native_client.capture(probe.client, artifact, "church-roof-before"))
    villager = replay.residents(meta)[meta["uuid"]]
    block_before = replay.block(meta["next"])
    x, y, z = meta["roof"]
    roof_support = replay.block([x, y - 1, z])
    detail["before"] = {"project": initial, "villager": villager, "pending_cell": block_before,
                        "neighbour_roof_support": roof_support, "game_tick": replay.time()}
    probe.check("church_fixture_has_unfinished_paid_roof_and_original_builder",
                _bound_uuid(initial, meta) == meta["uuid"] and initial["total"] - initial["done"] == meta["remaining"]
                and block_before == "minecraft:air" and roof_support == "minecraft:stone"
                and _close_resident(villager, meta["start"]))
    tick = replay.advance(detail["before"]["game_tick"] + 2400)
    # Observe the settled client view after the final simulated position and
    # block packets. No fixture mutation is sent between the before/after reads.
    probe.call("minecraft_wait_ticks", {"ticks": 10})
    block_after = replay.block(meta["next"])
    after = replay.project(lambda: native_client.capture(probe.client, artifact, "church-roof-after"))
    detail["after"] = {"project": after, "pending_cell": block_after, "game_tick": tick,
                       "villager": replay.residents(meta)[meta["uuid"]]}
    detail["resident_trace"] = replay.lines(f"uuid={meta['uuid']}")[:120]
    probe.check(PERIMETER_ROUTE, block_after == meta["block"]
                and (after is None or after["done"] > initial["done"]))


def run(scenario: str, probe: ProbeSteps, detail: dict[str, Any], artifact: Path,
        server: subprocess.Popen[Any], log: Path, meta: dict[str, Any],
        verdicts: dict[str, bool]) -> None:
    detail["input"] = meta
    # The startup capture already waits for the real client to present Play.
    # Observe the private loaded chunk while the server remains frozen.
    from .civilization_seed_qa import _wait_scan_loaded

    _wait_scan_loaded(probe, [0, 200, 0], [15, 213, 15])
    replay = _Replay(probe, server, log, meta)
    try:
        if scenario == BUILDER_SHUN:
            _shun(replay, detail, artifact)
        else:
            _perimeter(replay, detail, artifact)
    finally:
        assertions = probe.report["assertions"]
        # Missing setup or a timeout is not a negative control. Publish a
        # verdict only after an observation actually measured this behavior.
        if scenario == BUILDER_SHUN and assertions.get(STALL_WINDOW) is False:
            verdicts[scenario] = False
        elif scenario == PERIMETER_ROUTE and scenario in assertions:
            verdicts[scenario] = assertions[scenario]
        elif assertions.get(scenario) is True:
            verdicts[scenario] = True
