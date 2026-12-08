"""Replay spider contact against stock 26.3 or a pinned Solaris binary.

Run under the scene slot with the vanilla Java client configured. The result
contains adjacent authoritative snapshots at the first damage tick. Physical
player input, when used, is released and settled with the mob tick frozen.
"""
from __future__ import annotations

import argparse
from contextlib import ExitStack
import hashlib
import json
import math
import os
from pathlib import Path
import re
import sys

from .backends.java_sprint_swim import _held, _java_keys
from .backends.protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .java_clients import client_group
from .java_matrix_client import JavaMatrixClient
from .quirk_parity.player import VanillaMatrixServer

PLAYER = "JMatrix00"
SEED = 81
FLOOR = 144.0
PLAYER_POS = [8.5, FLOOR, 14.5]
# Float fields in stock 26.3 EntityTypes and Avatar.DEFAULT_BB_HEIGHT /
# standing dimensions, widened to double by EntityDimensions.makeBoundingBox.
SPECIES = {"spider": (1.399999976158142, 0.8999999761581421),
           "cave_spider": (0.699999988079071, 0.5)}
PLAYER_BOX = (0.6000000238418579, 1.7999999523162842)
# Mob.DEFAULT_ATTACK_REACH; Mob.getAttackBoundingBox inflates X and Z only.
INFLATION = math.sqrt(2.0399999618530273) - PLAYER_BOX[0]
EDGE_DELTA = 0.025
POSITION_TOLERANCE = 0.002
NUMBER = r"-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?"


class Arena:
    def __init__(self, server, java, out, stock, key):
        self.server, self.java, self.out, self.stock, self.key = server, java, out, stock, key
        self.command = server.command

    def ticks(self):
        text = self.command("time query gametime")
        return int(re.search(r"The (?:game )?time is (\d+)", text).group(1))

    def advance(self, count):
        before = self.ticks()
        if self.stock:
            self.server.sprint(count)
        else:
            feedback = self.command(f"tick step {count}")
            if "Stepping" not in feedback:
                raise AssertionError(f"frozen step refused: {feedback}")
        after = self.ticks()
        if after - before != count:
            raise AssertionError(f"expected {count} simulated ticks, got {before} -> {after}")
        return after

    def field(self, selector, field):
        return self.command(f"data get entity {selector} {field}").split("entity data: ", 1)[1]

    def position(self, selector):
        raw = self.field(selector, "Pos")
        match = re.search(rf"\[({NUMBER})[dD]?, ({NUMBER})[dD]?, ({NUMBER})[dD]?\]", raw)
        return list(map(float, match.groups()))

    def sample(self, tick, selector):
        return {"tick": tick, "spider": self.position(selector), "player": self.position(PLAYER),
                "health": float(re.match(NUMBER, self.field(PLAYER, "Health")).group()),
                "ground": bool(int(re.match(r"[01]", self.field(selector, "OnGround")).group()))}

    def shot(self, name, species, health):
        self.java.wait_until(lambda: self.java.call("minecraft_observe")["player"]["health"] == health,
                             description=f"rendered player health {health}")
        visible = self.java.call("minecraft_list_entities", {"radius": 12, "limit": 32})["entities"]
        mob, = [row for row in visible if row["entity_type"] == f"minecraft:{species}"]
        image = self.out / "screenshots" / f"{name}.png"
        self.java.call("minecraft_screenshot", {"path": str(image)})
        if image.read_bytes()[:8] != b"\x89PNG\r\n\x1a\n":
            raise AssertionError(f"no rendered PNG at {image}")
        return {"png": str(image.relative_to(self.out)), "client_mob": mob}

    def settled_player(self):
        player = self.java.call("minecraft_observe")["player"]
        if player["pose"] == "standing" and player["on_ground"] and math.hypot(
                player["velocity"]["x"], player["velocity"]["z"]) < POSITION_TOLERANCE:
            return [player[axis] for axis in ("x", "y", "z")]
        return None

    def player_at_rest(self):
        client = self.settled_player()
        if client is None:
            return False
        before = self.position(PLAYER)
        tick = self.ticks()
        self.java.wait_ticks(2)
        after_tick = self.ticks()
        after = self.position(PLAYER)
        return (after_tick - tick >= 2 and abs(after[1] - FLOOR) < POSITION_TOLERANCE
                and math.dist(before, after) < POSITION_TOLERANCE / 4
                and math.dist(client, after) < POSITION_TOLERANCE)

    def stage(self, species, distance, stationary, lateral):
        self.command("tick unfreeze")
        # The client can be settled while the authoritative post-hit player
        # still coasts. Verify both before placing the next fixture.
        self.java.wait_until(self.player_at_rest, description="authoritative player settled from previous scene")
        self.java.teleport_to(*PLAYER_POS)
        self.java.look_at(8.5 - lateral, FLOOR + 0.55, PLAYER_POS[2] - distance)
        self.command(f"effect clear {PLAYER}")
        self.command(f"effect give {PLAYER} minecraft:instant_health 1 10 true")
        self.command(f"effect give {PLAYER} minecraft:night_vision 600 0 true")
        self.java.wait_until(lambda: self.java.call("minecraft_observe")["player"]["health"] == 20,
                             description="live survival player healed before scene")
        self.command("tick freeze")
        selector = f"@e[type=minecraft:{species},x=8,y=144,z=8,distance=..16,limit=1]"
        self.command(f"summon minecraft:{species} {8.5 - lateral} 144 {PLAYER_POS[2] - distance} {{}}")
        if stationary:
            self.command(f"attribute {selector} minecraft:movement_speed base set 0")
        return selector

    def move_player(self, selector, before, keys):
        # Client/player ticks may run under a world freeze. Do not start a mob
        # step while the input is down or the client is still coasting.
        with _held(self.key, *keys):
            self.java.wait_ticks(2)

        client_position = self.java.wait_until(self.settled_player, description="released, settled physical player input")
        self.java.wait_ticks(1)
        after = self.sample(self.ticks(), selector)
        if (after["tick"] != before["tick"] or after["spider"] != before["spider"]
                or after["health"] != before["health"]
                or math.dist(after["player"], client_position) > POSITION_TOLERANCE
                or math.dist(after["player"], before["player"]) < 0.10):
            raise AssertionError(f"physical movement was not isolated from mob ticks: {before} -> {after}, "
                                 f"client={client_position}")
        return after

    def run_case(self, case, *, stop_at_hop=False):
        species, name = case["species"], f"{case['species']}-{case['name']}"
        selector = self.stage(species, case["distance"], case["held_speed"], case["lateral"])
        trace = case["trace"]
        trace.append(self.sample(self.ticks(), selector))
        spawn = [PLAYER_POS[0] - case["lateral"], FLOOR, PLAYER_POS[2] - case["distance"]]
        first = trace[0]
        if (first["health"] != 20.0 or math.dist(first["player"], PLAYER_POS) > POSITION_TOLERANCE
                or math.dist(first["spider"], spawn) > POSITION_TOLERANCE):
            raise AssertionError(f"{name}: expected clean full-health fixture {PLAYER_POS}, {spawn}; got {first}")
        self.java.wait_until(lambda: any(row["entity_type"] == f"minecraft:{species}" for row in
                             self.java.call("minecraft_list_entities", {"radius": 12, "limit": 32})["entities"]),
                             description=f"visible live {species}")
        case["setup_frame"] = self.shot(f"{name}-setup", species, trace[0]["health"])
        moves = case["physical_moves"]
        for index in range(case["tick_budget"]):
            if str(index) in moves:
                moved = self.move_player(selector, trace[-1], moves[str(index)])
                case.setdefault("player_motion", []).append({
                    "pre": trace[-1], "post": moved,
                    "frame": self.shot(f"{name}-move-{index}", species, moved["health"]),
                })
                trace.append(moved)
            before = trace[-1]
            after = self.sample(self.advance(1), selector)
            trace.append(after)
            if "hop" not in case and before["ground"] and after["spider"][1] > before["spider"][1] + 0.25:
                case["hop"] = {"pre": before, "post": after}
            if ("hop" in case and "hop_frame" not in case and after["spider"][1] - FLOOR > 0.62
                    and after["health"] == before["health"]):
                case["hop_frame"] = self.shot(f"{name}-hop", species, after["health"])
                if stop_at_hop:
                    break
            damage = before["health"] - after["health"]
            if damage > 0:
                # The stage clears effects and this is the first HP drop.
                # Stock PoisonMobEffect deals one HP; neither a poison tick
                # nor an unexpected amount is admissible melee evidence.
                event = {"pre": before, "post": after, "damage": damage,
                         "pre_contact": contact(species, before)}
                if damage != 2.0:
                    case["unattributed_damage"] = event
                    case["damage_frame"] = self.shot(f"{name}-unknown-damage", species, after["health"])
                else:
                    event["contact"] = contact_at_damage(species, before, after)
                    case["bite"] = event
                    case["bite_frame"] = self.shot(f"{name}-bite", species, after["health"])
                break
        if case["held_speed"] and not (stop_at_hop or "bite" in case or "unattributed_damage" in case):
            case["end_frame"] = self.shot(f"{name}-end", species, trace[-1]["health"])
        self.command(f"teleport {selector} 40.5 144 40.5")
        self.command(f"kill @e[type=minecraft:{species},x=40,y=144,z=40,distance=..4,limit=1]")


def contact_edge(species):
    return (SPECIES[species][0] + PLAYER_BOX[0]) / 2 + INFLATION


def overlaps(species, mob, player):
    edge = contact_edge(species)
    return (edge - (mob[0] - player[0]), edge - (player[0] - mob[0]),
            edge - (mob[2] - player[2]), edge - (player[2] - mob[2]),
            player[1] + PLAYER_BOX[1] - mob[1], mob[1] + SPECIES[species][1] - player[1])


def contact(species, state):
    return min(overlaps(species, state["spider"], state["player"])) > 0


def contact_at_damage(species, before, after):
    # The released, grounded player has no voluntary motion in the step.
    # Use its pre-damage position; the post-step player position can already
    # include knockback. The attacker may move in the damage tick. Certify
    # only cases agreed by the full single-tick bracket of its positions:
    # inside both boxes, or separated on the same plane throughout. An edge
    # crossing is unresolved, not proof of a legal (or illegal) bite.
    start = overlaps(species, before["spider"], before["player"])
    end = overlaps(species, after["spider"], before["player"])
    if min(*start, *end) > POSITION_TOLERANCE:
        return "inside"
    if any(max(a, b) < -POSITION_TOLERANCE for a, b in zip(start, end)):
        return "outside"
    return "unresolved"


def case_runner(arena, report, species):
    def run(name, distance, tick_budget, *, held=False, stop_at_hop=False,
            lateral=0.0, physical_moves=None, start_inside=None, require_bite=False):
        case = {"species": species, "name": name, "distance": distance, "lateral": lateral,
                "tick_budget": tick_budget, "held_speed": held, "physical_moves": physical_moves or {},
                "trace": [], "failures": []}
        report["cases"].append(case)
        arena.run_case(case, stop_at_hop=stop_at_hop)
        fail = case["failures"].append
        bite = case.get("bite")
        if start_inside is not None and contact(species, case["trace"][0]) != start_inside:
            fail("wrong initial box overlap")
        if "unattributed_damage" in case:
            fail("first damage is not an attributable two-HP melee hit")
        if bite and bite["contact"] != "inside":
            fail(f"{bite['contact']} contact at first damage")
        if require_bite and not bite:
            fail("no bite within tick budget")
        if len(case.get("player_motion", ())) != len(case["physical_moves"]):
            fail("unobserved physical movement")
        print(species, name, json.dumps({key: case[key] for key in
                                       ("hop", "bite", "unattributed_damage", "failures") if key in case}),
              flush=True)
        return case
    return run


def original_cases(arena, report, species):
    run = case_runner(arena, report, species)
    far = run("stationary-five", 5, 12, held=True, start_inside=False)
    initial = far["trace"][0]
    if "bite" in far or any(math.dist(row["spider"], initial["spider"]) > 0.01 for row in far["trace"]):
        far["failures"].append("stationary five-block control")
    gap = run("stationary-gap", 1.9 if species == "spider" else 1.7, 12, held=True, start_inside=False)
    if "bite" in gap:
        gap["failures"].append("stationary out-of-contact bite")
    chase = run("chase-from-five", 5, 64, start_inside=False)
    if not chase.get("bite", {}).get("pre_contact"):
        chase["failures"].append("contact-at-bite")
    # Movement speed does not gate LeapAtTargetGoal. Observe a grounded
    # launch in its own scenario, not as an admission rule for melee bites.
    window = run("admitted-hop", 3.9, 32, held=True, stop_at_hop=True, start_inside=False)
    hop = window.get("hop")
    if not (hop and "hop_frame" in window
            and 2.0 <= math.dist(hop["pre"]["spider"], hop["pre"]["player"]) <= 4.0
            and hop["post"]["health"] == hop["pre"]["health"]
            and math.dist(hop["post"]["spider"][::2], hop["post"]["player"][::2])
            < math.dist(hop["pre"]["spider"][::2], hop["pre"]["player"][::2])):
        window["failures"].append("grounded-hop-toward-player")


def range_cases(arena, report, species):
    run = case_runner(arena, report, species)
    # Stock target selection rolls randomly; none of these new positive
    # cases compares how quickly the mob decides to attack.
    bite_budget = 120
    inside, outside = (contact_edge(species) + sign * EDGE_DELTA for sign in (-1, 1))
    run("held-just-inside", inside, bite_budget, held=True, start_inside=True, require_bite=True)
    run("held-diagonal-just-inside", inside, bite_budget, lateral=0.65, held=True,
        start_inside=True, require_bite=True)
    gap = run("held-just-outside", outside, 12, held=True, start_inside=False)
    if "bite" in gap:
        gap["failures"].append("bite at a held gap below leap admission")
    run("chase-just-outside", outside, bite_budget, start_inside=False, require_bite=True)
    for distance in (2.5, 3.25, 4.0, 4.5):
        # The held-speed sample is not a frozen mob: 2..4 may produce an
        # actual leap. Classify first damage at the observed contact, not at
        # the original summon position.
        run(f"held-{distance:g}", distance, 18, held=True, start_inside=False)
        run(f"chase-{distance:g}", distance, bite_budget, start_inside=False, require_bite=True)
    for distance in (3.25, 5.0):
        run(f"player-strafe-{distance:g}", distance, bite_budget, start_inside=False, require_bite=True,
            physical_moves={"0": ["a"], "2": ["a"]})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("content", type=Path)
    parser.add_argument("--expect", choices=("observe", "fixed"), default="fixed")
    args = parser.parse_args()
    if os.environ.setdefault("KRASNOKAMEN_JAVA_VERSION", "26.3") != "26.3":
        parser.error("spider contact requires the stock Java 26.3 client")
    out, binary = args.output, args.binary
    out.mkdir()
    stock = binary.suffix == ".jar"
    (out / "screenshots").mkdir()
    report = {"source": str(binary), "stock": stock, "seed": SEED,
              "contact_edges": {species: contact_edge(species) for species in SPECIES},
              "cases": [], "failures": []}
    with binary.open("rb") as handle:
        report["binary_sha256"] = hashlib.file_digest(handle, "sha256").hexdigest()
    try:
        with ExitStack() as stack:
            if stock:
                server = VanillaMatrixServer(out / "server", seed=SEED, jar=binary, use_mem_run=False,
                    properties={"max-players": "2", "view-distance": "4", "white-list": "false",
                        "generator-settings": json.dumps({"biome": "minecraft:plains",
                            "layers": [{"height": 208, "block": "minecraft:stone"}],
                            "features": False, "lakes": False, "structure_overrides": []})})
                server.step_marker = (8, 8)
            else:
                ports = (26300, 26399)
                port = reserve_matrix_port(port_range=ports)
                plugins = out / "plugins"
                plugins.mkdir()
                server = ProtocolServer(binary=binary, run_dir=out / "server", port=port,
                    port_range=ports, dashboard_port=reserve_matrix_port(exclude=port, port_range=ports),
                    vanilla_data=args.content, seed=SEED, view_distance=4, plugins_dir=plugins)
                server.config_overrides = {"server": {"spawn_protection": 0}}
                stack.callback(server.close)
            server.start()
            stack.callback(server.stop)
            for command in ("setworldspawn 8 144 8", "difficulty normal", "time set midnight",
                            "gamerule minecraft:advance_time false", "gamerule minecraft:spawn_mobs false",
                            "gamerule minecraft:natural_health_regeneration false"):
                server.command(command)
            address = f"127.0.0.1:{server.port}"
            clients = stack.enter_context(client_group(out / "java", 1, address, timeout_seconds=65))
            java = JavaMatrixClient(PLAYER, clients[0], address, out, fixture_command=server.command)
            java.wait_for_chunk((8, 144, 8))
            server.command("fill 2 143 2 17 143 18 minecraft:stone")
            server.command("fill 2 144 2 17 151 18 minecraft:air")
            server.command(f"gamemode survival {PLAYER}")
            display = json.loads((out / "java" / "group.json").read_text())["display"]
            arena = Arena(server, java, out, stock, _java_keys(display))
            for species in SPECIES:
                original_cases(arena, report, species)
            for species in SPECIES:
                range_cases(arena, report, species)
        report["failures"] = [f"{case['species']} {case['name']}: {failure}" for case in report["cases"]
                              for failure in case["failures"]]
        report["verdicts"] = {"all": not report["failures"]}
        if args.expect == "fixed" and report["failures"]:
            raise AssertionError(report["failures"])
    except BaseException as error:
        report["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        (out / "contact.json").write_text(json.dumps(report, indent=2) + "\n")


def run(ctx):
    """Keep the existing Java contact probe's assertions in the harness receipt."""
    from . import profiles

    if ctx.client != "java":
        raise ValueError("spider-contact-qa requires --client java")
    binary = profiles._server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_VANILLA_DATA_ROOT", str(profiles.REPO_ROOT / "data"))) / "vanilla"
    out = ctx.artifact_dir / "spider-contact"
    try:
        return profiles._run_command(
            [sys.executable, "-m", "tools.harness.spider_contact", str(out), str(binary), str(content)],
            ctx, "spider-contact.log", env=profiles._backend_env(ctx),
        )
    finally:
        report_path = out / "contact.json"
        if report_path.is_file():
            report = json.loads(report_path.read_text())
            ctx.client_evidence.update({
                "server_binary_path": report["source"],
                "server_binary_sha256": report["binary_sha256"],
                "spider_contact": {"receipt": str(report_path), "failures": report["failures"]},
            })
            if "verdicts" in report:
                ctx.client_evidence["verdicts"] = report["verdicts"]


if __name__ == "__main__":
    main()
