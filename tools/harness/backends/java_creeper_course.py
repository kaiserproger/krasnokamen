"""java-creeper-course: creeper chase pace on stock 26.3 vs pinned Solaris.

One physical Java 26.3 client, one seeded course, two server arms (stock
`VanillaMatrixServer`, then Solaris `ProtocolServer`), following the
`java_efficiency` two-arm template. The player is a stationary visible bait.
A chase window opens only after the creeper is already closing inside aggro
range (horizontal distance <= 13, previous 10-tick poll also closing), so
distance spent outside aggro never enters a rate. Every rate divides by the
snapshot `game_time` delta taken on the client thread with the position;
wall-clock seconds are recorded raw alongside and never used for a verdict.

Course (tools/harness/java_creeper_course_scene.json, built by console fills
applied identically to both arms): a walled 5-wide lane along +X.
  land         x160..175, feet y144, bait on dry stone.
  water        x176..189 trench, floor top y142, water cells y142..143,
               bait standing on the trench floor in 2-deep water.
  shore        creeper starts swimming in the trench, bait on the dry bank
               x190.. (top y144, flush with the water surface). At the first
               sample out of the water the bait is re-teleported further
               along the bank (recorded event; creeper positions are
               continuous across it) so the post-exit land segment is long
               enough to rate instead of ending at the fuse distance.
"""
from __future__ import annotations

import hashlib
import json
import math
import os
import time
from contextlib import ExitStack
from pathlib import Path
from typing import Any, Callable

from .. import runtime
from ..java_clients import client_group
from ..profiles import ProfileContext, _server_binary
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from .gameplay import require_tools
from .mob_chase_oracle import _flags, measure
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "java-creeper-course"
PROVING_ASSERTION = "java_creeper_course_rates_match_stock"
PLAYER = "JMatrix00"
KIND = "minecraft:creeper"
TOOLS = {
    "minecraft_observe", "minecraft_list_entities", "minecraft_wait_ticks",
    "minecraft_wait_for_visible_entity", "minecraft_wait_for_entity_removed",
    "minecraft_wait_for_loaded_block", "minecraft_read_block", "minecraft_wait_for_state_change",
}
# Window discipline (game ticks / blocks, not wall seconds).
AGGRO_OPEN_DISTANCE = 13.0     # window opens at or inside this horizontal range
STOP_DISTANCE = 4.3            # stop before the swell/melee range (< 3)
MIN_LAST_DISTANCE = 3.0
POLL_TICKS = 10                # hunt for "already closing inside aggro"
# At stock land speed a 20-tick gap can skip the entire 4.3..3.0 band.
SAMPLE_TICKS = 5
MIN_WINDOW_TICKS = 40
MIN_APPROACH_BLOCKS = 2.0
LAND_BAND = (0.06, 0.20)       # sanity band only; the differential ratio gates
# Stock 26.3: 4.349 blocks in 174 ticks in the two-deep trench.
WATER_BAND = (0.020, 0.03125)
SHORE_LAND_VS_LAND = (0.6, 1.4)
RATE_RATIO_STOCK = (0.80, 1.25)        # solaris / stock, per case
RESISTANCE_RATIO_MATCH = (0.70, 1.43)  # (water/land) solaris vs stock, relative
LANE_Z = 169
CASES = {
    # name: (creeper spawn xyz, bait xyz, expected medium)
    "land": ((162.5, 144, LANE_Z), (174.5, 144, LANE_Z), "land"),
    "water": ((178.5, 142, LANE_Z), (187.5, 142, LANE_Z), "water"),
    "shore": ((184.5, 142, LANE_Z), (196.5, 144, LANE_Z), "shore"),
}
SHORE_FAR_BAIT = (203.5, 144, LANE_Z)


def _sha256(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def _horizontal(a: dict[str, Any], b: dict[str, Any]) -> float:
    return math.hypot(float(a["x"]) - float(b["x"]), float(a["z"]) - float(b["z"]))


def segment_rates(samples: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Raw per-step counts: game-time delta, displacement and approach per pair."""
    rows = []
    for first, last in zip(samples, samples[1:]):
        elapsed = last["game_time"] - first["game_time"]
        if elapsed <= 0:
            raise ValueError("sample game_time did not advance")
        rows.append({
            "game_time_first": first["game_time"], "game_time_last": last["game_time"],
            "elapsed_game_ticks": elapsed,
            "displacement_blocks": _horizontal(first["creeper"], last["creeper"]),
            "approach_blocks": (first["horizontal_distance"] - last["horizontal_distance"]),
            "creeper_in_water_first": first["creeper"].get("in_water"),
            "creeper_in_water_last": last["creeper"].get("in_water"),
        })
    return rows


def window_rate(samples: list[dict[str, Any]]) -> dict[str, Any]:
    """One whole-window rate from raw gametime samples (pure; unit-testable)."""
    if len(samples) < 2:
        raise ValueError("a chase window needs at least two samples")
    first, last = samples[0], samples[-1]
    elapsed = last["game_time"] - first["game_time"]
    if elapsed <= 0:
        raise ValueError("sample game_time did not advance")
    displacement = _horizontal(first["creeper"], last["creeper"])
    return {
        "elapsed_game_ticks": elapsed,
        "displacement_blocks": displacement,
        "approach_blocks": first["horizontal_distance"] - last["horizontal_distance"],
        "distance_first": first["horizontal_distance"],
        "distance_last": last["horizontal_distance"],
        "rate_blocks_per_game_tick": displacement / elapsed,
        "wall_seconds_first_last": last["wall_monotonic_s"] - first["wall_monotonic_s"],
        "segments": segment_rates(samples),
    }


def _drift(samples: list[dict[str, Any]], who: str) -> float:
    origin = samples[0][who]
    return max(_horizontal(origin, sample[who]) for sample in samples)


class Course:
    """One arm: console fixtures (both servers) + Java client observations."""

    def __init__(self, probe: ProbeSteps, server: Any) -> None:
        self.probe, self.server = probe, server
        self.replies = probe.report.setdefault("console", [])

    def fixture(self, text: str) -> str:
        self.probe.report["fixture_commands"].append(text)
        reply = self.server.command(text)
        self.replies.append([text, reply])
        return reply

    def place_player(self, xyz: tuple[float, float, float]) -> None:
        self.fixture(f"tp {PLAYER} {xyz[0]} {xyz[1]} {xyz[2]} 0 0")

        def ready(state: dict[str, Any]) -> bool:
            player = state["player"]
            return (math.dist(xyz, [player[k] for k in "xyz"]) < 0.6
                    and (player["on_ground"] or player["in_water"])
                    and player["game_mode"] == "survival"
                    and not state["screen"]["open"])

        self.probe.wait(ready, "bait_placed", timeout_seconds=10, record=False)

    def sample(self, identity: dict[str, Any]) -> dict[str, Any]:
        result = self.probe.call("minecraft_list_entities", {"radius": 32, "limit": 64})
        if result.get("truncated") is not False:
            raise RuntimeError(f"{SCENARIO}: entity snapshot truncated; cannot prove a lone creeper")
        game_time = result.get("game_time")
        if type(game_time) is not int:
            raise RuntimeError(f"{SCENARIO}: entity snapshot omitted same-thread game_time")
        rows = result["entities"]
        creepers = [row for row in rows if row.get("entity_type") == KIND]
        players = [row for row in rows if row.get("local_player")]
        if len(creepers) != 1 or len(players) != 1:
            raise RuntimeError(f"{SCENARIO}: expected one creeper and one player, "
                               f"got {len(creepers)} creeper(s), {len(players)} player(s)")
        creeper, player = creepers[0], players[0]
        if any(creeper[k] != identity[k] for k in ("entity_id", "entity_uuid", "entity_type")):
            raise RuntimeError(f"{SCENARIO}: creeper identity changed mid-case")
        keep = ("entity_id", "entity_uuid", "entity_type", "x", "y", "z", "yaw", "pitch",
                "health", "max_health", "in_water", "on_ground", "distance")
        return {
            "game_time": game_time,
            "wall_monotonic_s": time.monotonic(),
            "creeper": {k: creeper.get(k) for k in keep},
            "player": {k: player.get(k) for k in keep},
            "horizontal_distance": _horizontal(creeper, player),
            "flags": _flags(creeper),
            "snapshot": {"entities": rows},
        }

    def chase(self, case: dict[str, Any], spawn: tuple[float, float, float], *,
              on_exit: Callable[[dict[str, Any]], None] | None = None,
              max_samples: int = 32) -> list[dict[str, Any]]:
        """Hunt inside aggro, then sample one whole window to STOP_DISTANCE."""
        self.fixture(f"summon {KIND} {spawn[0]} {spawn[1]} {spawn[2]} {{PersistenceRequired:1b}}")
        mob = self.probe.call("minecraft_wait_for_visible_entity", {
            "entity_type": KIND, "radius": 32,
            "timeout_seconds": self.probe.remaining(limit=15)})
        identity = {k: mob[k] for k in ("entity_id", "entity_uuid", "entity_type")}
        case["identity"] = identity
        history: list[dict[str, Any]] = []
        window: list[dict[str, Any]] = []
        # Poll phase: distance outside aggro (or not yet closing) is recorded
        # as history but never enters the window.
        for _ in range(30):
            current = self.sample(identity)
            history.append(current)
            closing = (len(history) >= 2
                       and history[-2]["horizontal_distance"] - current["horizontal_distance"] >= 0.15)
            if (closing and current["horizontal_distance"] <= AGGRO_OPEN_DISTANCE
                    and current["horizontal_distance"] > STOP_DISTANCE):
                window.append(current)
                break
            self.probe.call("minecraft_wait_ticks", {"ticks": POLL_TICKS})
        case["poll_history"] = history
        if not window:
            raise RuntimeError(f"{SCENARIO}: creeper never closed inside aggro range: "
                               f"{[round(s['horizontal_distance'], 2) for s in history]}")
        exited = False
        while len(window) < max_samples:
            if window[-1]["horizontal_distance"] <= STOP_DISTANCE and (on_exit is None or exited):
                break
            self.probe.call("minecraft_wait_ticks", {"ticks": SAMPLE_TICKS})
            current = self.sample(identity)
            window.append(current)
            case["samples"] = window
            if on_exit is not None and not exited and window[-2]["creeper"].get("in_water") \
                    and not current["creeper"].get("in_water"):
                exited = True
                on_exit(current)
        case["samples"] = window
        case["identity"] = identity
        return window

    def remove(self, identity: dict[str, Any]) -> None:
        self.fixture(f"kill @e[type={KIND}]")
        removed = self.probe.call("minecraft_wait_for_entity_removed", {
            **identity, "timeout_seconds": self.probe.remaining(limit=10)})
        self.probe.check("creeper_removed", removed["removed"] is True
                         and removed["entity_uuid"] == identity["entity_uuid"])


def _judge(probe: ProbeSteps, label: str, samples: list[dict[str, Any]], medium: str,
           case: dict[str, Any]) -> dict[str, Any]:
    """Checks that the window moved, chased the bait player, and kept identity."""
    oracle = measure([{"game_time": s["game_time"], "snapshot": s["snapshot"]}
                      for s in samples], KIND)
    rate = window_rate(samples)
    case.update(oracle=oracle, window=rate,
                bait_drift_blocks=_drift(samples, "player"),
                creeper_drift_check="see segments")
    probe.check(label + "_identity_constant", oracle["identity_constant"])
    probe.check(label + "_window_at_least_40_gameticks",
                rate["elapsed_game_ticks"] >= MIN_WINDOW_TICKS)
    probe.check(label + "_moved", rate["displacement_blocks"] >= MIN_APPROACH_BLOCKS)
    probe.check(label + "_chased_bait", rate["approach_blocks"] >= MIN_APPROACH_BLOCKS
                and rate["approach_blocks"] >= 0.75 * rate["displacement_blocks"])
    probe.check(label + "_bait_held_still", case["bait_drift_blocks"] < (0.5 if medium == "water" else 0.1))
    probe.check(label + "_kept_fuse_distance", rate["distance_last"] >= MIN_LAST_DISTANCE)
    probe.check(label + "_aggressive_flag_or_approach",
                any(s["flags"] & 4 for s in samples) or rate["approach_blocks"] >= 3.0)
    if medium == "land":
        probe.check(label + "_dry", not any(s["creeper"].get("in_water") for s in samples)
                    and not any(s["player"].get("in_water") for s in samples))
        probe.check(label + "_band", LAND_BAND[0] <= rate["rate_blocks_per_game_tick"] <= LAND_BAND[1])
    elif medium == "water":
        wet = sum(bool(s["creeper"].get("in_water")) for s in samples)
        probe.check(label + "_wet", wet * 2 >= len(samples)
                    and all(s["player"].get("in_water") for s in samples))
        probe.check(label + "_band", WATER_BAND[0] <= rate["rate_blocks_per_game_tick"] <= WATER_BAND[1])
    return rate


def _arm(ctx: ProfileContext, gate: ProbeSteps, root: Path, scenario: dict,
         server: Any, stock: bool) -> dict[str, Any]:
    arm = "stock" if stock else "solaris"
    result = gate.report["arms"][arm] = {"cases": {}, "java_group": str(root / "java/group.json")}
    ctx.logs.extend(map(str, (server.log_path, root / "java/weston.log", root / "java/client-00/client.log")))
    with ExitStack() as stack:
        stack.enter_context(server)
        if not stock:
            server.start(timeout=gate.remaining(limit=75))
            stack.callback(server.stop)
        client, = stack.enter_context(client_group(
            root / "java", 1, f"127.0.0.1:{server.port}", client_profile="vanilla",
            timeout_seconds=gate.remaining(limit=65)))
        require_tools(client.list_tools(), TOOLS, SCENARIO)
        probe = stack.enter_context(ProbeSteps(
            client, root, gate.remaining(limit=None), SCENARIO + "-" + arm))
        result["probe"] = probe.report
        course = Course(probe, server)
        course.fixture(f"gamemode spectator {PLAYER}")
        course.fixture(f"tp {PLAYER} 184.5 149 169.5")
        for x in (156, 212):
            for z in (162, 178):
                probe.call("minecraft_wait_for_loaded_block",
                           {"x": x, "y": 144, "z": z, "timeout_seconds": probe.remaining(limit=15)})
        for step in scenario["steps"]:
            reply = course.fixture(step["cmd"])
            if "not loaded" in reply.lower():
                raise RuntimeError(f"{arm}: failed course setup: {step['cmd']}: {reply}")
        for x, y, expected in ((162, 143, "stone"), (178, 141, "stone"), (178, 142, "water"),
                               (187, 143, "water"), (190, 143, "stone")):
            probe.wait(lambda _, x=x, y=y, expected=expected:
                       probe.call("minecraft_read_block", {"x": x, "y": y, "z": LANE_Z})["block_id"]
                       == "minecraft:" + expected, f"{arm}_lane_{x}_{y}", timeout_seconds=10)
        for name, (spawn, bait, medium) in CASES.items():
            case = result["cases"][name] = {"spawn": spawn, "bait": bait, "medium": medium}
            label = f"{arm}_{name}"
            course.place_player(bait)
            if name != "shore":
                samples = course.chase(case, spawn)
                _judge(probe, label, samples, medium, case)
            else:
                def reposition(current: dict[str, Any]) -> None:
                    case.setdefault("events", []).append({
                        "shore_exit_game_time": current["game_time"],
                        "creeper_at_exit": current["creeper"],
                        "bait_from": case["bait"], "bait_to": SHORE_FAR_BAIT})
                    course.place_player(SHORE_FAR_BAIT)

                samples = course.chase(case, spawn, on_exit=reposition, max_samples=64)
                exits = [i for i in range(1, len(samples))
                         if samples[i - 1]["creeper"].get("in_water")
                         and not samples[i]["creeper"].get("in_water")]
                probe.check(label + "_exited_water", len(exits) == 1)
                case["exit_index"] = exits[0]
                case["water_segment"] = window_rate(samples[:exits[0] + 1])
                case["land_segment"] = window_rate(samples[exits[0]:])
                probe.check(label + "_water_segment_moved",
                            case["water_segment"]["displacement_blocks"] >= 1.0)
                probe.check(label + "_land_segment_moved",
                            case["land_segment"]["displacement_blocks"] >= 2.0)
                probe.check(label + "_land_segment_band",
                            SHORE_LAND_VS_LAND[0] * LAND_BAND[0]
                            <= case["land_segment"]["rate_blocks_per_game_tick"]
                            <= SHORE_LAND_VS_LAND[1] * LAND_BAND[1] + 0.05)
            course.remove(case["identity"])
        return result["cases"]


def _ratio(candidate: float, stock: float) -> float:
    if not stock > 0:
        raise RuntimeError(f"{SCENARIO}: stock rate is not positive")
    return candidate / stock


def run(ctx: ProfileContext, scenario: dict) -> dict:
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None
            or ctx.plugins_dir is not None or ctx.extra_args or not os.environ.get("KRASNOKAMEN_SERVER_BINARY")
            or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3"):
        raise ValueError(f"{SCENARIO} requires pinned Core and Java 26.3, --client java --windowed, "
                         "no Loader or plugins")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR",
                                  runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    jar = resolve_jar("26.3", os.environ.get("KRASNOKAMEN_ORACLE_JAR")).resolve()
    java = str(Path(resolve_java()).resolve())
    inputs = {"server": {"path": str(binary.resolve()), "sha256": _sha256(binary.resolve())},
              "stock_server": {"path": str(jar), "sha256": _sha256(jar)},
              "vanilla_data_version": "26.3"}
    root = ctx.artifact_dir / SCENARIO
    seed, view = scenario["seed"], scenario["server_view_distance"]
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False, java_version="26.3", seed=seed,
                               java_client_profile="vanilla", inputs=inputs,
                               server_binary_path=str(binary), server_binary_sha256=inputs["server"]["sha256"],
                               world_dir=str(root / "solaris/server/world"))
    gate = ProbeSteps(None, root, ctx.timeout_seconds if ctx.timeout_seconds is not None else 600, SCENARIO)
    gate.report.update(arms={}, inputs=inputs, scope={
        "clock": "Snapshot game_time (client thread) paired with each position; wall seconds raw only.",
        "aggro": f"Window opens only when already closing at horizontal distance <= {AGGRO_OPEN_DISTANCE}.",
        "cases": {name: {"spawn": spawn, "bait": bait, "medium": medium}
                  for name, (spawn, bait, medium) in CASES.items()},
        "rate_ratio_stock_band": RATE_RATIO_STOCK,
        "resistance_ratio_match_band": RESISTANCE_RATIO_MATCH,
    })
    try:
        with gate:
            stock = VanillaMatrixServer(
                root / "stock/server", seed=seed, jar=jar, java=java, use_mem_run=False, timeout=20,
                properties={"view-distance": str(view), "white-list": "false",
                            "generator-settings": json.dumps({
                                "biome": "minecraft:plains",
                                "layers": [{"height": 208, "block": "minecraft:stone"}],
                                "features": False, "lakes": False, "structure_overrides": []})})
            oracle = _arm(ctx, gate, root / "stock", scenario, stock, True)
            candidate_root = root / "solaris"
            plugins = candidate_root / "plugins"
            plugins.mkdir(parents=True)
            port = reserve_matrix_port()
            server = ProtocolServer(binary=binary, run_dir=candidate_root / "server", port=port,
                                    dashboard_port=reserve_matrix_port(exclude=port), vanilla_data=content,
                                    seed=seed, view_distance=view, plugins_dir=plugins,
                                    command_timeout_seconds=20)
            server.config_overrides = {"server": {"spawn_protection": 0}}
            candidate = _arm(ctx, gate, candidate_root, scenario, server, False)

            def rate(cases: dict[str, Any], case: str, segment: str | None = None) -> float:
                row = cases[case]["oracle"] if segment is None else cases[case][segment]
                key = "blocks_per_client_tick" if segment is None else "rate_blocks_per_game_tick"
                return float(row[key])

            comparison = gate.report["comparison"] = {}
            verdicts: dict[str, bool] = {}
            for case_name, segment in (("land", None), ("water", None),
                                       ("shore", "water_segment"), ("shore", "land_segment")):
                key = case_name if segment is None else f"shore_{segment[:-8]}"
                stock_rate, candidate_rate = rate(oracle, case_name, segment), rate(candidate, case_name, segment)
                ratio = _ratio(candidate_rate, stock_rate)
                comparison[key] = {"stock_rate": stock_rate, "solaris_rate": candidate_rate,
                                   "solaris_over_stock": ratio}
                verdicts[f"creeper_{key}_rate_matches_stock"] = RATE_RATIO_STOCK[0] <= ratio <= RATE_RATIO_STOCK[1]
            for arm_name, cases in (("stock", oracle), ("solaris", candidate)):
                resistance = rate(cases, "water") / rate(cases, "land")
                comparison[arm_name + "_water_over_land"] = resistance
            resistance_ratio = _ratio(comparison["solaris_water_over_land"],
                                      comparison["stock_water_over_land"])
            comparison["resistance_solaris_over_stock"] = resistance_ratio
            verdicts["creeper_water_resistance_ratio_matches_stock"] = (
                RESISTANCE_RATIO_MATCH[0] <= resistance_ratio <= RESISTANCE_RATIO_MATCH[1])
            verdicts["creeper_shore_land_matches_land_case"] = all(
                SHORE_LAND_VS_LAND[0] <= rate(cases, "shore", "land_segment") / rate(cases, "land")
                <= SHORE_LAND_VS_LAND[1]
                for cases in (oracle, candidate))
            for name, passed in verdicts.items():
                gate.check(name, passed)
            gate.check(PROVING_ASSERTION, all(verdicts.values()))
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "seed": seed, "client_evidence": ctx.client_evidence}
