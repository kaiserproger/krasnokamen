"""Replay spider contact against stock 26.3 or a pinned Solaris binary.

Run under the scene slot with the vanilla Java client configured. The result
contains adjacent frozen server snapshots at the onset of each bite. Setup
commands place the live player but neither deal damage nor move the test mob.
"""
from __future__ import annotations

import argparse
from contextlib import ExitStack
import hashlib
import json
import math
from pathlib import Path
import re

from .backends.protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .java_clients import client_group
from .java_matrix_client import JavaMatrixClient
from .quirk_parity.player import VanillaMatrixServer

PLAYER = "JMatrix00"
FLOOR = 144.0
PLAYER_POS = [8.5, FLOOR, 14.5]
SPECIES = {"spider": (1.4, 0.9), "cave_spider": (0.7, 0.5)}
# See Mob.DEFAULT_ATTACK_REACH and Mob.getAttackBoundingBox in stock 26.3.
INFLATION = math.sqrt(2.0399999618530273) - 0.6000000238418579
NUMBER = r"-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?"


class Arena:
    def __init__(self, server, java, out, stock):
        self.server, self.java, self.out, self.stock = server, java, out, stock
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

    def stage(self, species, distance, stationary):
        self.command("tick unfreeze")
        self.java.teleport_to(*PLAYER_POS)
        self.java.look_at(8.5, FLOOR + 0.55, PLAYER_POS[2] - distance)
        self.command(f"effect clear {PLAYER}")
        self.command(f"effect give {PLAYER} minecraft:instant_health 1 10 true")
        self.command(f"effect give {PLAYER} minecraft:night_vision 600 0 true")
        self.java.wait_until(lambda: self.java.call("minecraft_observe")["player"]["health"] == 20,
                             description="live survival player healed before scene")
        self.command("tick freeze")
        selector = f"@e[type=minecraft:{species},x=8,y=144,z=8,distance=..16,limit=1]"
        self.command(f"summon minecraft:{species} 8.5 144 {PLAYER_POS[2] - distance} {{}}")
        if stationary:
            self.command(f"attribute {selector} minecraft:movement_speed base set 0")
        return selector

    def run_case(self, case, species, name, distance, count, *, stationary=False, stop_at_hop=False):
        selector = self.stage(species, distance, stationary)
        trace = case["trace"]
        trace.append(self.sample(self.ticks(), selector))
        self.java.wait_until(lambda: any(row["entity_type"] == f"minecraft:{species}" for row in
                             self.java.call("minecraft_list_entities", {"radius": 12, "limit": 32})["entities"]),
                             description=f"visible live {species}")
        case["setup_frame"] = self.shot(f"{name}-setup", species, trace[0]["health"])
        for _ in range(count):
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
            if after["health"] < before["health"]:
                case["bite"] = {"pre": before, "post": after,
                                "separation": math.dist(after["spider"], after["player"]),
                                "pre_contact": contact(species, before), "post_contact": contact(species, after)}
                case["bite_frame"] = self.shot(f"{name}-bite", species, after["health"])
                break
        if stationary and not (stop_at_hop or "bite" in case):
            case["end_frame"] = self.shot(f"{name}-end", species, trace[-1]["health"])
        self.command(f"teleport {selector} 40.5 144 40.5")
        self.command(f"kill @e[type=minecraft:{species},x=40,y=144,z=40,distance=..4,limit=1]")


def contact(species, state):
    width, height = SPECIES[species]
    mob, player = state["spider"], state["player"]
    edge = width / 2 + 0.3 + INFLATION
    return (abs(mob[0] - player[0]) < edge and abs(mob[2] - player[2]) < edge
            and mob[1] < player[1] + 1.8 and player[1] < mob[1] + height)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("content", type=Path)
    parser.add_argument("--expect", choices=("observe", "fixed"), default="fixed")
    args = parser.parse_args()
    out, binary = args.output, args.binary
    out.mkdir()
    stock = binary.suffix == ".jar"
    (out / "screenshots").mkdir()
    report = {"source": str(binary), "stock": stock, "cases": [], "failures": []}
    with binary.open("rb") as handle:
        report["binary_sha256"] = hashlib.file_digest(handle, "sha256").hexdigest()
    try:
        with ExitStack() as stack:
            if stock:
                server = VanillaMatrixServer(out / "server", seed=81, jar=binary, use_mem_run=False,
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
                    vanilla_data=args.content, seed=81, view_distance=4, plugins_dir=plugins)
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
            arena = Arena(server, java, out, stock)
            for species in SPECIES:
                def run(label, distance, ticks, **options):
                    case = {"species": species, "name": label, "trace": []}
                    report["cases"].append(case)
                    arena.run_case(case, species, f"{species}-{label}", distance, ticks, **options)
                    print(species, label, json.dumps({key: case[key] for key in ("hop", "bite") if key in case}), flush=True)
                    return case

                far = run("stationary-five", 5, 12, stationary=True)
                initial = far["trace"][0]
                if "bite" in far or any(math.dist(row["spider"], initial["spider"]) > 0.01 for row in far["trace"]):
                    report["failures"].append(f"{species} stationary five-block control")
                # Below leap admission and between stock contact and the old radial reach.
                gap = run("stationary-gap", 1.9 if species == "spider" else 1.7, 12, stationary=True)
                if "bite" in gap:
                    report["failures"].append(f"{species} stationary out-of-contact bite")
                chase = run("chase-from-five", 5, 64)
                if not chase.get("bite", {}).get("pre_contact"):
                    report["failures"].append(f"{species} contact-at-bite")

                # Movement speed does not gate LeapAtTargetGoal. Keep the AI active and
                # leave it in the admission band until it gets to make the grounded roll.
                window = run("admitted-hop", 3.9, 32, stationary=True, stop_at_hop=True)
                hop = window.get("hop")
                if not (hop and "hop_frame" in window
                        and 2.0 <= math.dist(hop["pre"]["spider"], hop["pre"]["player"]) <= 4.0
                        and hop["post"]["health"] == hop["pre"]["health"]
                        and math.dist(hop["post"]["spider"][::2], hop["post"]["player"][::2])
                        < math.dist(hop["pre"]["spider"][::2], hop["pre"]["player"][::2])):
                    report["failures"].append(f"{species} grounded-hop-toward-player")
        if args.expect == "fixed" and report["failures"]:
            raise AssertionError(report["failures"])
    except BaseException as error:
        report["error"] = f"{type(error).__name__}: {error}"
        raise
    finally:
        (out / "contact.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
