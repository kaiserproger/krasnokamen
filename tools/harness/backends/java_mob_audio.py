"""Hear mob footsteps, idle calls and a Warden roar on a private Java 26.3 sink."""
from __future__ import annotations

from contextlib import ExitStack
import math
import os
import re
from uuid import UUID, uuid4

from ..audio import JavaSoundCapture, SoundCapture
from . import java_player_pair as pair
from .java_join_actions import ENTITY_MOVES, _entity_move, _relative
from .java_peer_chest import ListenerWire, NAMES
from .light_wire import Reader
from .mob_footsteps import CASES, _feet, _ticks
from .probe_steps import ProbeSteps
from .scene_shot_client import capture_java

SCENARIO = "java-mob-audio"
STEPS = "moving_mobs_audible_on_both_surfaces"
STILL = "stationary_mobs_have_no_footsteps_and_quiet_pcm"
AMBIENT = "stationary_animal_and_hostile_ambient_packets_are_audible"
ROAR = "warden_roar_on_real_anger_transition_is_audible"
ACTOR, _, LISTENER = NAMES
TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_list_entities",
         "minecraft_wait_for_loaded_block", "minecraft_scan_blocks", "minecraft_wait_ticks",
         "minecraft_press_inputs", "minecraft_set_hotbar_slot", "minecraft_screenshot"}
MOB_AT = (168.5, 144, 172.5)
EAR_AT = (165.5, 145.5, 169.5)
ROAR_ID = "minecraft:entity.warden.roar"
MATERIAL_STEPS = {"stone": CASES["creeper-footsteps"][1], "oak_planks": "minecraft:block.wood.step"}
COW_AMBIENT = {"minecraft:entity.cow.ambient", "minecraft:entity.cow_moody.ambient"}
IDLE = {"cow": COW_AMBIENT, "cat": {"minecraft:entity.cat." + name for name in (
    "ambient", "stray_ambient", "purr", "purreow")},
    "cave_spider": {"minecraft:entity.spider.ambient"}, "creeper": set()}
FLOOR = {(x, 143, z) for x in range(164, 173) for z in range(160, 176)}
RMS_FLOOR = .0002


def _bytes(seconds):
    return round(seconds * SoundCapture.RATE) * SoundCapture.BYTES_PER_FRAME


def _xyz(row):
    return tuple(row[axis] for axis in "xyz")


class AudioWire(ListenerWire):
    """Use the chest gate's connection fences and mob gate's sound decoder."""

    def __init__(self, content, capture):
        super().__init__(content)
        self.capture = capture
        self.listener = None

    def receive(self, wire, phase, ident, raw):
        kind = self.sound.packet_ids.get(ident) if phase == "play" else None
        if kind in ("sound", "sound_entity"):
            if wire is self.listener:
                super().receive(wire, phase, ident, raw)
                # Offset at forwarding, not at the delayed audio callback. Include
                # the following samples to cover Java scheduling and monitor latency.
                wire.events[-1].update(kind=kind, pcm_offset=self.capture.position())
            return
        super().receive(wire, phase, ident, raw)


def _motion(rows, entity, before):
    """Reconstruct the uninterrupted Java-side path, including return-to-origin movement."""
    path = [tuple(before)]
    for row in rows:
        kind = row["kind"]
        if kind == "respawn" or entity in row.get("removed", ()):
            return None
        if row.get("entity") != entity:
            continue
        if kind in ("teleport_entity", "add_entity"):
            return None
        if kind in ENTITY_MOVES:
            move = _entity_move(kind, Reader(bytes.fromhex(row["payload"])))
            for _, value in move["absolute"] if "absolute" in move else move["deltas"]:
                path.append(value if "absolute" in move else _relative(path[-1], value))
    return path


def _stationary(path, before, after):
    return (path is not None and math.dist(before, after) <= .08
            and all(math.dist(before, p) <= .08 for p in path))


def _walked(path, before, after):
    return (path is not None and abs(path[-1][2] - after[2]) < .20
            and before[2] - after[2] >= 1.6 and before[2] - path[-1][2] >= 1.6
            and sum(a[2] - b[2] >= .04 for a, b in zip(path, path[1:])) >= 3
            and all((math.floor(x), 143, math.floor(z)) in FLOOR and abs(y - 144) < .15
                    for x, y, z in (*path, after)))


def _source(event, entity, path, category):
    if (event["source"] != category or not math.isfinite(event["volume"]) or event["volume"] <= 0
            or not math.isfinite(event["pitch"]) or event["pitch"] <= 0):
        return False
    if event["kind"] == "sound_entity":
        return event["entity"] == entity
    return any(math.dist(event["position"], p) <= .9 for p in path)


def _isolated_spans(packets, wanted, end, *, width=.45, earlier_tail=1.5, min_stop=0):
    """Do not borrow PCM from a neighboring call, hit, or look-alike sound packet."""
    offsets = [e["pcm_offset"] for i, e in enumerate(packets) if i not in wanted]
    for i in sorted(wanted):
        start = packets[i]["pcm_offset"]
        stop = max(start + _bytes(width), min_stop)
        if stop <= end and not any(start - _bytes(earlier_tail) <= offset < stop for offset in offsets):
            yield start, stop


def _quiet_spans(packets, start, end):
    # Score complete 200 ms blocks during the active stationary observation,
    # excluding legitimate call tails (not simply the time after the world freezes).
    width = _bytes(.2)
    offsets = [e["pcm_offset"] for e in packets]
    for start in range(start, end - width + 1, width):
        if not any(start - _bytes(1.5) <= offset < start + width for offset in offsets):
            yield start, start + width


def _audible(capture, window, wanted, *, sustained=False):
    end = window["pcm_range"][1]
    if sustained:
        # Java plays the heartbeat locally, not as a server packet. The
        # longest stock heartbeat is 1.382 s and its lowest adult pitch .8,
        # so require roar energy also beyond its lifetime after freezing.
        late = window["active_pcm_range"][1] + _bytes(1.8)
        spans = _isolated_spans(window["packets"], wanted, end, width=1.45,
                                earlier_tail=4.75, min_stop=late + _bytes(.15))
        clips = [[capture.segment(start + _bytes(.85 + i * .2),
                                  start + _bytes(1.05 + i * .2), ()) for i in range(3)]
                 + [capture.segment(late, late + _bytes(.15), ())] for start, _ in spans]
    else:
        clips = [[capture.segment(start, stop, ())]
                 for start, stop in _isolated_spans(window["packets"], wanted, end)]
    window["isolated_pcm"] = clips
    return any(all(pcm["rms"] > RMS_FLOOR for pcm in group) for group in clips)


class Arena:
    def __init__(self, gate, server, actor, ear, proxy, wire, capture):
        self.gate, self.server, self.actor, self.ear = gate, server, actor, ear
        self.proxy, self.wire, self.capture = proxy, wire, capture
        self.bound = wire.connection(proxy, ear.observe()["player"]["entity_id"])
        wire.listener = self.bound
        self.windows = gate.report["windows"]

    def command(self, text):
        self.gate.remaining()
        self.gate.report["fixture_commands"].append(text)
        reply = self.server.command(text)
        self.gate.report["console"].append(reply)
        return reply

    def entity(self, uid):
        snapshot = self.ear.call("minecraft_list_entities", {"radius": 20, "limit": 128})
        if snapshot["truncated"] or snapshot["visible_count"] != len(snapshot["entities"]):
            raise RuntimeError("incomplete listener entity census")
        return next((row for row in snapshot["entities"] if row["entity_uuid"] == uid), None)

    def summon(self, species, nbt=""):
        uid = str(uuid4())
        self.command(f'summon minecraft:{species} 168.5 144 172.5 '
                     f'{{UUID:"{uid}",PersistenceRequired:1b{nbt}}}')
        self.ear.wait(lambda _: self.entity(uid) is not None, species + "_received", timeout_seconds=15)
        row = self.entity(uid)
        with self.proxy.lock:
            spawned = [event for event in self.bound.events if event["kind"] == "add_entity"
                       and event["uuid"] == uid and event["entity"] == row["entity_id"]]
        self.gate.check(species + "_java_identity", row["entity_type"] == "minecraft:" + species
                        and len(spawned) == 1 and math.dist(_xyz(row), MOB_AT) <= .1)
        return uid, row

    def steps(self, count):
        self.command(f"tick step {count}")
        self.ear.call("minecraft_wait_ticks", {"ticks": count + 8})

    def sprint(self, count):
        text = f"tick sprint {count}"
        self.gate.report["fixture_commands"].append(text)
        reply = self.server.console(text, "tick sprint finished", self.gate.remaining(limit=20))
        self.gate.report["console"].append(reply)

    def fence(self, label):
        self.wire.fence(self.server, self.bound, "mob_audio_" + label)
        if self.proxy.errors:
            raise RuntimeError(f"mob audio Play trace: {self.proxy.errors}")

    def record(self, label, action, *, uid=None, subject=None, ticks=0, sprint=False, tail=1.65):
        self.fence(label + "_start")
        with self.proxy.lock:
            mark = len(self.bound.events)
        start = self.capture.position()
        before = _feet(self.server, uid) if uid else None
        tick = _ticks(self.server)
        active_start = self.capture.position()
        action()
        active_end = self.capture.position()
        tick_end = _ticks(self.server)
        after = _feet(self.server, uid) if uid else None
        self.fence(label + "_emitted")
        final = self.capture.sample(tail, ())
        self.fence(label + "_end")
        end = final["byte_offset"] + final["byte_length"]
        with self.proxy.lock:
            rows = self.bound.events[mark:]
        packets = [e for e in rows if e["kind"] in ("sound", "sound_entity")]
        path = _motion(rows, subject["entity_id"], before) if subject else None
        now = self.ear.observe()["player"]
        window = self.windows[label] = dict(packets=packets, pcm_range=[start, end],
                                           active_pcm_range=[active_start, active_end], gametime=[tick, tick_end],
                                           feet=[before, after], path=path, subject=subject, listener=now)
        self.gate.check(label + "_listener_fixed", now["name"] == LISTENER and now["game_mode"] == "spectator"
                        and math.dist(_xyz(now), EAR_AT) <= .07)
        if ticks is not None:
            expected = (ticks, ticks + 1) if sprint else (ticks,)
            self.gate.check(label + "_gametime", tick_end - tick in expected)
        if subject:
            peer = window["java_after"] = self.entity(uid)
            # Freezing can stop a remote Java mob still interpolating toward its
            # last target. Verify the authority endpoint on the wire and the
            # actual Java pose somewhere on that same uninterrupted path.
            self.gate.check(label + "_same_received_mob", peer is not None
                            and peer["entity_id"] == subject["entity_id"] and path is not None
                            and any(math.dist(_xyz(peer), p) < .25 for p in path)
                            and math.dist(path[-1], after) < .25)
        return window

    def quiet(self, window, *, active=False, final=None):
        start, end = window["pcm_range"]
        if active:
            # Discard arming and the extra client ticks at the end of the step.
            start, end = window["active_pcm_range"]
            start += _bytes(.1)
            end -= _bytes(.4)
        elif final is not None:
            start = max(start, end - _bytes(final))
        clips = window["quiet_pcm"] = [self.capture.segment(a, b, ())
                                        for a, b in _quiet_spans(window["packets"], start, end)]
        return (not window["packets"] or active) and bool(clips) and all(pcm["rms"] <= RMS_FLOOR for pcm in clips)

    def floor(self, material):
        self.command(f"fill 164 143 160 172 143 175 minecraft:{material}")
        # Confirm both authority and what the listener loaded. Scan all cells a
        # scored foot position is allowed to traverse, not just the first block.
        corners = ("164 143 160", "172 143 175")
        for coord in corners:
            for y, want in ((143, material), (144, "air")):
                x, _, z = coord.split()
                if "test passed" not in self.command(f"execute if block {x} {y} {z} minecraft:{want}").lower():
                    raise RuntimeError(f"wrong authoritative arena support at {x} {y} {z}: {want}")
        def loaded(_state):
            rows = self.ear.call("minecraft_scan_blocks", {
                "min_x": 164, "min_y": 143, "min_z": 160, "max_x": 172, "max_y": 144, "max_z": 175})["blocks"]
            actual = {_xyz(row): row["block_id"] for row in rows}
            return all(actual.get((x, y, z)) == "minecraft:" + material
                       and actual.get((x, y + 1, z)) == "minecraft:air" for x, y, z in FLOOR)
        self.ear.wait(loaded, "received_" + material + "_lane", timeout_seconds=15)

    def setup_actor(self, at, held=None):
        self.command(f"clear {ACTOR}")
        self.command(f"teleport {ACTOR} 168.5 144 {at} 0 0")
        self.command(f"gamemode survival {ACTOR}")
        if held:
            self.command(f"item replace entity {ACTOR} hotbar.0 with minecraft:{held}")
        self.actor.call("minecraft_set_hotbar_slot", {"slot": 0})
        self.actor.wait(lambda s: s["player"]["on_ground"] and s["player"]["game_mode"] == "survival"
                        and math.dist(_xyz(s["player"]), (168.5, 144, at)) <= .06
                        and not s["overlay"]["open"] and not s["screen"]["open"]
                        and (held is None or s["selected_item"]["item_id"] == "minecraft:" + held),
                        "real_survival_target_ready", timeout_seconds=20)

    def cleanup(self, uid):
        # Remove the same mob beyond playback range without any kill at the ear.
        self.command(f"teleport {uid} 168.5 238 172.5")
        self.ear.wait(lambda _: self.entity(uid) is None, "old_mob_out_of_listener_range", timeout_seconds=15)
        self.command(f"kill {uid}")

    def footing(self, material, species):
        label = f"{species}_{material}"
        cat = species == "cat"
        cow = species == "cow"
        self.setup_actor(167.5 if cow else 161.5, "wheat" if cow else None)
        nbt = ",NoAI:1b"
        if cat:
            owner = UUID(self.actor.observe()["player"]["entity_uuid"])
            nbt += ",Owner:[I;" + ",".join(str(int.from_bytes(owner.bytes[i:i+4], "big", signed=True))
                                         for i in range(0, 16, 4)) + "]"
        uid, mob = self.summon(species, nbt)
        category = 6 if cow or cat else 5
        idle = self.record(label + "_still", lambda: self.steps(28), uid=uid, subject=mob, ticks=28)
        before, after = idle["feet"]
        still = _stationary(idle["path"], before, after)
        idle["stationary"] = still
        idle["only_ambient_packets"] = all(
            e["id"] in IDLE[species] and _source(e, mob["entity_id"], [after], category) for e in idle["packets"])
        idle["passed"] = self.quiet(idle, active=True) and still and idle["only_ambient_packets"]
        self.command(f"data merge entity {uid} {{NoAI:0b}}")
        count = 36 if cat or cow else 26
        walk = self.record(label + "_walk", lambda: self.steps(count), uid=uid, subject=mob, ticks=count)
        before, after = walk["feet"]
        walk["continuous_real_walk"] = _walked(walk["path"], before, after)
        intrinsic = {"cow": "minecraft:entity.cow.step", "cave_spider": CASES["cave-spider-footsteps"][1]}
        expected = walk["expected_step"] = intrinsic.get(species, MATERIAL_STEPS[material])
        wanted = {i for i, e in enumerate(walk["packets"]) if e["id"] == expected}
        walk["only_expected_packets"] = walk["path"] is not None and all(
            (e["id"] == expected or e["id"] in IDLE[species])
            and _source(e, mob["entity_id"], walk["path"], category) for e in walk["packets"])
        walk["passed"] = (_audible(self.capture, walk, wanted) and walk["continuous_real_walk"]
                          and walk["only_expected_packets"])
        self.cleanup(uid)
        return idle["passed"], walk["passed"]

    def ambient(self):
        # One subject at a time, without disabling AI or silencing either mob.
        # The actor stays alive on the pad but outside the glass cell.
        self.setup_actor(161.5)
        self.command("fill 167 144 171 169 146 173 minecraft:glass outline")
        self.command("fill 168 144 172 168 145 172 minecraft:air")
        outcomes = []
        for species, category in (("cow", 6), ("cave_spider", 5)):
            uid, mob = self.summon(species)
            self.command(f"attribute {uid} minecraft:movement_speed base set 0")
            window = self.record(species + "_ambient", lambda: self.sprint(380),
                                 uid=uid, subject=mob, ticks=380, sprint=True)
            wanted = set(range(len(window["packets"])))
            window["passed"] = (_stationary(window["path"], *window["feet"])
                                and all(e["id"] in IDLE[species] and _source(e, mob["entity_id"], [MOB_AT], category)
                                        for e in window["packets"])
                                and _audible(self.capture, window, wanted))
            outcomes.append(window["passed"])
            self.cleanup(uid)
        self.command("fill 167 144 171 169 146 173 minecraft:air")
        return all(outcomes)

    def roar(self):
        self.setup_actor(164.5)
        uid, warden = self.summon("warden")
        self.command(f"attribute {uid} minecraft:movement_speed base set 0")
        calm = self.record("warden_calm", lambda: self.steps(12), uid=uid, subject=warden, ticks=12)
        self.gate.check("warden_calm_without_roar", calm["java_after"]["pose"].lower() == "standing"
                        and not any(e["id"] == ROAR_ID for e in calm["packets"]))

        # Three separated, real player vibrations, not an injected anger value,
        # pose, or playsound. Walking across the lane stays out of sniff range.
        provocations = self.gate.report["warden_vibrations"] = []
        previous = 0
        for i, key in enumerate(("left", "right", "left")):
            before = _feet(self.server, ACTOR)
            self.actor.call("minecraft_press_inputs", {"keys": [key], "ticks": 12})
            after = _feet(self.server, ACTOR)
            angry = self.command(f"data get entity {uid} anger")
            amounts = re.findall(r'\banger:\s*(\d+)', angry)
            value, = map(int, amounts)
            provocations.append(dict(before=before, after=after, feedback=angry, anger=value))
            self.gate.check(f"warden_vibration_{i+1}_from_real_walk",
                            abs(after[0] - before[0]) >= .7 and abs(after[2] - before[2]) < .2
                            and min(math.dist(before, MOB_AT), math.dist(after, MOB_AT)) > 6
                            and value > previous and ((value < 80) == (i < 2)))
            if i < 2:
                # The accepted step cannot be credited twice inside the
                # listener's vibration refractory period.
                self.steps(44)
            previous = value

        # A graphical Warden also makes local heartbeat sounds without any
        # server packet. Drain prior playback, then require independent quiet
        # blocks while the same Warden is still present and the game frozen.
        preroll = self.record("warden_before_roar", lambda: None, tail=4.8)
        self.gate.check("warden_trigger_tail_drained", self.quiet(preroll, final=.6))

        advanced = []

        def advance_to_cue():
            # A Warden can already be sniffing. Start the PCM window before
            # simulating the transition, and stop stepping on the first cue
            # so the listener's heartbeat can expire before the roar does.
            with self.proxy.lock:
                mark = len(self.bound.events)
            for elapsed in range(6, 133, 6):
                self.steps(6)
                with self.proxy.lock:
                    new = self.bound.events[mark:]
                    mark += len(new)
                if any(e.get("id") == ROAR_ID for e in new):
                    break
            advanced.append(elapsed)

        roar = self.record("warden_roaring", advance_to_cue, uid=uid, subject=warden, ticks=None, tail=2.3)
        self.gate.check("warden_roar_observed_game_ticks", roar["gametime"][1] - roar["gametime"][0] == advanced[0])
        roar["entered_roaring_pose"] = roar["java_after"]["pose"].lower() == "roaring"
        wanted = {i for i, e in enumerate(roar["packets"]) if e["id"] == ROAR_ID}
        roar["passed"] = (roar["entered_roaring_pose"] and len(wanted) == 1
                          and _source(roar["packets"][next(iter(wanted))], warden["entity_id"], [MOB_AT], 5)
                          and _audible(self.capture, roar, wanted, sustained=True))
        capture_java(self.ear, self.ear.artifact_dir, "java-warden-roaring")
        self.cleanup(uid)
        return roar["passed"]


def run(ctx, scenario):
    root = (ctx.artifact_dir / SCENARIO).resolve()
    root.mkdir(parents=True, exist_ok=True)
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 600, SCENARIO)
    gate.report.update(windows={}, scope="Vanilla Java 26.3 listener; no sound injection or playback on hardware.",
                       pcm_format="48000 Hz stereo float32le", quiet_rms_limit=RMS_FLOOR,
                       sources=["https://minecraft.wiki/w/Cow#Sounds", "https://minecraft.wiki/w/Spider#Sounds",
                                "https://minecraft.wiki/w/Warden#Suspense", "https://mojira.dev/MC-298355",
                                "https://minecraft.wiki/w/Block_sound_type"])
    ctx.failure_scenario = {"scenario": gate.report}
    with gate, ExitStack() as stack:
        sink = f"java-mob-audio-{os.getpid()}"
        capture = JavaSoundCapture(root, sink)
        stack.callback(capture.close)
        gate.report.update(pcm_path=str(capture.path), sink=sink, before_java=capture.sample(.2, ()))
        gate.check("private_pcm_silent_before_java", gate.report["before_java"]["rms"] <= RMS_FLOOR)
        wire = AudioWire(pair.vanilla_content(), capture)
        server, players, group, proxy = stack.enter_context(pair.launch(
            ctx, scenario, gate, receive=wire.receive, required_tools=TOOLS, count=3, sound_sink=sink))
        actor, _, ear = players
        display = group["display"]
        gate.check("owned_private_weston", display.startswith(":") and display not in (":0", ":1"))
        gate.report["audio_producer"] = capture.java_producer()
        gate.check("one_stream_on_private_java_sink", bool(gate.report["audio_producer"]))
        for x, z in ((160, 160), (175, 175)):
            ear.call("minecraft_wait_for_loaded_block", {"x": x, "y": 143, "z": z,
                                                         "timeout_seconds": ear.remaining(limit=20)})
        arena = Arena(gate, server, actor, ear, proxy, wire, capture)
        for step in scenario["steps"]:
            arena.command(step["cmd"])
        ear.wait(lambda s: s["player"]["game_mode"] == "spectator" and math.dist(_xyz(s["player"]), EAR_AT) <= .07
                 and not s["screen"]["open"] and not s["overlay"]["open"], "listener_settled", timeout_seconds=20)
        gate.check("empty_arena_silent", arena.quiet(arena.record("empty", lambda: None, tail=.65)))
        capture_java(ear, ear.artifact_dir, "java-private-listener")
        feet = []
        for material in MATERIAL_STEPS:
            arena.floor(material)
            feet.extend(arena.footing(material, species) for species in IDLE)
        gate.report["assertions"][STILL] = all(still for still, _ in feet)
        gate.report["assertions"][STEPS] = all(walk for _, walk in feet)
        gate.report["assertions"][AMBIENT] = arena.ambient()
        gate.report["assertions"][ROAR] = arena.roar()
        capture.sample(2.0, ())
        gate.check("empty_arena_silent_after_all_mobs", arena.quiet(arena.record("cleanup", lambda: None, tail=.65)))
        arena.command("tick unfreeze")
        for assertion in (STILL, STEPS, AMBIENT, ROAR):
            gate.check(assertion, gate.report["assertions"][assertion])
    return {"scenario": gate.report, "screenshots": gate.report["screenshots"],
            "seed": scenario["seed"], "client_evidence": ctx.client_evidence}
