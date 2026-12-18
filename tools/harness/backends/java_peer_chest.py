"""Three vanilla Java clients witness chest lids and isolated PCM, not packet-only sound."""
from __future__ import annotations

from pathlib import Path
import os
import threading
import time

from PIL import Image

from ..audio import JavaSoundCapture
from . import java_player_pair as pair
from .mob_footsteps import SoundWire, _ticks
from .probe_steps import ProbeSteps
from .scene_shot_client import capture_java, wait_play

SCENARIO = "java-peer-chest"
NAMES = ("JMatrix00", "JMatrix01", "JMatrix02")
TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block",
         "minecraft_read_block", "minecraft_list_entities", "minecraft_use_item_on", "minecraft_close_screen", "minecraft_look",
         "minecraft_wait_ticks", "minecraft_screenshot", "minecraft_disconnect", "minecraft_connect",
         "minecraft_wait_for_play"}
CHESTS = {"single": ((166, 144, 169), 63), "double": ((170, 144, 169), 90)}


def _difference(closed, opened, current):
    """Classify only pixels that actually changed between two retained control frames."""
    if closed.size != opened.size or closed.size != current.size:
        raise ValueError("lid comparison frame dimensions changed")
    a, b, c = (image.convert("RGB") for image in (closed, opened, current))
    pixels = [(x, y, z) for x, y, z in zip(a.getdata(), b.getdata(), c.getdata())
              if max(abs(x[i] - y[i]) for i in range(3)) >= 24]
    if len(pixels) < 400:
        raise ValueError("closed/open controls do not expose a distinct lid")
    dc = sum(sum(abs(x[i] - z[i]) for i in range(3)) for x, _, z in pixels)
    do = sum(sum(abs(y[i] - z[i]) for i in range(3)) for _, y, z in pixels)
    return {"changed_pixels": len(pixels), "closed_distance": dc, "open_distance": do,
            "state": "closed" if dc * 2 < do else "open" if do * 2 < dc else "ambiguous"}


def _sound_ok(events, pcm, threshold, expected):
    """Packets identify the source, PCM proves an output; neither alone proves hearing."""
    names = [event["id"] for event in events]
    return (names == ([] if expected is None else ["minecraft:block.chest." + expected])
            and (pcm["rms"] <= threshold if expected is None else pcm["rms"] > threshold))


class ListenerWire:
    def __init__(self, content):
        self.common = pair._observer(content)
        self.sound = SoundWire(content)
        self.system_chat = self.sound.packet_ids
        self.fence_wire = None
        self.marker = b""
        self.delivered = threading.Event()

    def receive(self, wire, phase, ident, raw):
        self.common(wire, phase, ident, raw)
        before = len(self.sound.events)
        self.sound.observe(wire, phase, ident, raw)
        if len(self.sound.events) != before:
            event = dict(self.sound.events.pop())
            event["kind"] = "chest_audio_packet"
            wire.events.append(event)
        if (phase == "play" and self.system_chat.get(ident) == "system_chat"
                and wire is self.fence_wire and self.marker and self.marker in raw):
            self.delivered.set()

    def connection(self, proxy, entity_id):
        with proxy.lock:
            return next(w for w in reversed(proxy.connections)
                        if any(e.get("kind") == "login" and e.get("player") == entity_id for e in w.events))

    def fence(self, server, wire, label):
        self.delivered.clear()
        self.fence_wire, self.marker = wire, label.encode()
        server.command('tellraw JMatrix02 {"text":"' + label + '"}')
        if not self.delivered.wait(15):
            raise TimeoutError("observer did not receive chest phase fence " + label)
        self.marker = b""


def _crop(path):
    # Fixture points the fixed camera at the chest. This excludes HUD, sky and
    # the parts of other players outside the chest area; actors are invisible.
    with Image.open(path) as frame:
        w, h = frame.size
        return frame.convert("RGB").crop((int(w * .30), int(h * .25), int(w * .70), int(h * .68)))


def _menu(probe, position, slots, label):
    probe.call("minecraft_use_item_on", dict(zip(("x", "y", "z"), position)) | {"face": "up", "hand": "main_hand"})
    return probe.wait(lambda s: s["container"]["container_id"] != 0
                      and s["container"]["menu_class"] == "net.minecraft.world.inventory.ChestMenu"
                      and s["container"]["slot_count"] == slots, label, timeout_seconds=20)


def _closed_menu(probe, label):
    probe.call("minecraft_close_screen")
    probe.wait(lambda s: s["container"]["container_id"] == 0 and not s["screen"]["open"], label,
               timeout_seconds=20)


def run(ctx, scenario):
    root = (ctx.artifact_dir / SCENARIO).resolve()
    root.mkdir(parents=True, exist_ok=True)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR",
                                  pair.runtime.REPO_ROOT / "data/vanilla")).resolve()
    wire = ListenerWire(content)
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 600, SCENARIO)
    gate.report.update(views={}, sounds={}, fixture_commands=[], limitations=[
        "PCM is measured on a private Java output sink; packets alone are not audibility.",
        "Frames are sequential, not simultaneous; references and camera are retained."])
    ctx.failure_scenario = {"scenario": gate.report}
    with gate:
        capture = JavaSoundCapture(root, "java-peer-chest")
        try:
            with pair.launch(ctx, scenario, gate, receive=wire.receive, send=None,
                             required_tools=TOOLS, sound_sink=capture.sink, count=3) as (server, players, group, proxy):
                actor, second, observer = players
                gate.report["audio_producer"] = capture.java_producer()
                gate.check("isolated_observer_sink_connected", bool(gate.report["audio_producer"]))
                for p in players:
                    p.call("minecraft_wait_for_loaded_block", {"x": 168, "y": 143, "z": 165,
                                                               "timeout_seconds": p.remaining()})
                def command(text):
                    gate.report["fixture_commands"].append(text)
                    return server.command(text)

                for step in scenario["steps"]:
                    command(step["cmd"])
                for name in NAMES[:2]:
                    command(f"effect give {name} minecraft:invisibility infinite 0 true")
                threshold = .0002

                def await_quiet(label):
                    # Consume the prior sound's tail before arming the next action.
                    samples = gate.report.setdefault("quiet_windows", {})[label] = []
                    for _ in range(10):
                        sample = capture.sample(1.0, ())
                        samples.append(sample)
                        if sample["rms"] <= threshold:
                            return sample
                    gate.check(label + "_quiet", False)

                quiet = await_quiet("initial")
                gate.report.update(quiet=quiet, pcm_path=str(capture.path), pcm_threshold=threshold)
                serial = 0

                def connection():
                    return wire.connection(proxy, observer.observe()["player"]["entity_id"])

                def phase(label, operation, expected_sound):
                    nonlocal serial
                    serial += 1
                    bound = connection()
                    idle = await_quiet(label + "_before")
                    gate.check(label + "_quiet_before", idle["rms"] <= threshold)
                    with proxy.lock:
                        start_event = len(bound.events)
                    start = capture.position()
                    operation()
                    wire.fence(server, bound, f"chest_fence_{serial}")
                    capture.sample(1.0, ())
                    end = capture.position()
                    with proxy.lock:
                        events = [event for event in bound.events[start_event:] if event.get("kind") == "chest_audio_packet"]
                    pcm = capture.segment(start, end, ())
                    gate.report["sounds"][label] = {"events": events, "pcm": pcm, "idle": idle}
                    gate.check(label + "_audible_event", _sound_ok(events, pcm, threshold, expected_sound))

                def disconnect(probe, label):
                    identity = probe.observe()["player"]["entity_uuid"]
                    probe.call("minecraft_disconnect")
                    probe.wait(lambda s: not s["in_play"], label + "_out", outside_play=True, timeout_seconds=20)
                    def removed(_state):
                        result = observer.call("minecraft_list_entities", {"radius": 16, "limit": 128})
                        if result["truncated"] is not False:
                            raise RuntimeError("observer entity census truncated")
                        return all(e["entity_uuid"] != identity for e in result["entities"])
                    observer.wait(removed, label + "_removed", timeout_seconds=20)

                def camera(chest, slots):
                    x, _, z = chest
                    center = x + (1.0 if slots == 90 else .5)
                    command(f"teleport JMatrix02 {center} 144 {z - 3.5} 0 15")
                    observer.wait(lambda s: abs(s["player"]["x"] - center) < .05
                                  and abs(s["player"]["z"] - (z - 3.5)) < .05
                                  and s["player"]["on_ground"] and not s["screen"]["open"]
                                  and not s["overlay"]["open"], "observer_at_chest", timeout_seconds=20)
                    observer.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 15})
                    for i, name in enumerate(NAMES[:2]):
                        command(f"teleport {name} {x + (-.5 if i == 0 else 1.5)} 144 {z - 1.5} 0 15")
                    for i, p in enumerate(players[:2]):
                        p.wait(lambda s: abs(s["player"]["x"] - (x + (-.5 if i == 0 else 1.5))) < .05
                               and abs(s["player"]["z"] - (z - 1.5)) < .05 and s["player"]["on_ground"],
                               f"actor_{i}_at_chest", timeout_seconds=20)
                    for p in players:
                        p.call("minecraft_wait_for_loaded_block", dict(zip(("x", "y", "z"), chest))
                               | {"timeout_seconds": p.remaining()})
                        gate.check("fixture_chest_loaded", p.call("minecraft_read_block", dict(zip(("x", "y", "z"), chest)))["block_id"] == "minecraft:chest")

                def frame(label, chest, slots):
                    # Allow Java's own lid interpolation to settle after the fenced server event.
                    observer.call("minecraft_wait_ticks", {"ticks": 40})
                    state = observer.observe()
                    p = state["player"]
                    x, _, z = chest
                    gate.check(label + "_fixed_camera", abs(p["x"] - (x + (1.0 if slots == 90 else .5))) < .05
                               and abs(p["z"] - (z - 3.5)) < .05 and abs(p["y"] - 144) < .05
                               and abs(p["yaw"]) < .1 and abs(p["pitch"] - 15) < .1
                               and not state["screen"]["open"] and not state["overlay"]["open"])
                    path = capture_java(observer, observer.artifact_dir, label)
                    gate.report["views"][label] = {"path": path, "player": p}
                    return _crop(path)

                for rate in (20, 5):
                    response = command(f"tick rate {rate}")
                    query = server.query("tick query")
                    gate.report.setdefault("tick_rates", {})[str(rate)] = {"set": response, "query": query}
                    gate.check(f"target_tick_rate_{rate}", f"Target tick rate: {rate}.0" in str(query))
                    start_tick = _ticks(server)
                    start_time = time.monotonic()
                    capture.sample(3.0, ())
                    end_tick = _ticks(server)
                    elapsed = time.monotonic() - start_time
                    measured = (end_tick - start_tick) / elapsed
                    gate.report["tick_rates"][str(rate)].update(ticks=end_tick - start_tick,
                                                               elapsed_seconds=elapsed, measured_tps=measured)
                    if rate == 5:
                        gate.check("measured_low_tps", 1 <= measured < 10)
                    for kind, (pos, slots) in CHESTS.items():
                        prefix = f"{rate}_{kind}"
                        camera(pos, slots)
                        closed = frame(prefix + "_closed_control", pos, slots)
                        phase(prefix + "_first_open", lambda: _menu(actor, pos, slots, prefix + "_first_menu"), "open")
                        opened = frame(prefix + "_open_control", pos, slots)
                        try:
                            controls = _difference(closed, opened, opened)
                        except ValueError:
                            gate.check(prefix + "_distinct_lid_controls", False)
                            raise
                        gate.report["views"][prefix + "_open_control"]["comparison"] = controls
                        gate.check(prefix + "_distinct_lid_controls", controls["state"] == "open")

                        def witness(label, want):
                            image = frame(prefix + "_" + label, pos, slots)
                            comparison = _difference(closed, opened, image)
                            gate.report["views"][prefix + "_" + label]["comparison"] = comparison
                            gate.check(prefix + "_" + label + "_lid", comparison["state"] == want)
                            if slots == 90:
                                midpoint = image.width // 2
                                for half, box in (("left", (0, 0, midpoint, image.height)),
                                                  ("right", (midpoint, 0, image.width, image.height))):
                                    result = _difference(closed.crop(box), opened.crop(box), image.crop(box))
                                    gate.report["views"][prefix + "_" + label][half] = result
                                    gate.check(prefix + "_" + label + "_" + half, result["state"] == want)

                        phase(prefix + "_second_open", lambda: _menu(second, pos, slots, prefix + "_second_menu"), None)
                        witness("two_open", "open")
                        phase(prefix + "_first_close", lambda: _closed_menu(actor, prefix + "_first_closed"), None)
                        witness("second_still_open", "open")
                        phase(prefix + "_first_reopen", lambda: _menu(actor, pos, slots, prefix + "_reopen_menu"), None)
                        phase(prefix + "_second_disconnect", lambda: disconnect(second, prefix + "_second"), None)
                        witness("first_still_open_after_disconnect", "open")
                        # A fresh chunk/connection must still represent the open chest.
                        observer.call("minecraft_disconnect")
                        observer.wait(lambda s: not s["in_play"], prefix + "_observer_out", outside_play=True, timeout_seconds=20)
                        observer.call("minecraft_connect", {"server_addr": proxy.address})
                        wait_play(observer)
                        observer.call("minecraft_wait_for_loaded_block", dict(zip(("x", "y", "z"), pos))
                                      | {"timeout_seconds": observer.remaining()})
                        observer.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 15})
                        witness("late_observer", "open")
                        phase(prefix + "_last_disconnect", lambda: disconnect(actor, prefix + "_first"), "close")
                        witness("last_disconnected", "closed")
                        for p in (actor, second):
                            p.call("minecraft_connect", {"server_addr": proxy.address})
                            wait_play(p)
                        phase(prefix + "_ordinary_reopen", lambda: _menu(actor, pos, slots, prefix + "_ordinary_menu"), "open")
                        witness("ordinary_reopened", "open")
                        phase(prefix + "_ordinary_last_close", lambda: _closed_menu(actor, prefix + "_ordinary_closed"), "close")
                        witness("ordinary_closed", "closed")
                        phase(prefix + "_reverse_first_open", lambda: _menu(second, pos, slots, prefix + "_reverse_first_menu"), "open")
                        witness("reverse_first_open", "open")
                        phase(prefix + "_reverse_second_open", lambda: _menu(actor, pos, slots, prefix + "_reverse_second_menu"), None)
                        witness("reverse_both_open", "open")
                        phase(prefix + "_reverse_second_close", lambda: _closed_menu(actor, prefix + "_reverse_second_closed"), None)
                        witness("reverse_first_still_open", "open")
                        phase(prefix + "_reverse_last_close", lambda: _closed_menu(second, prefix + "_reverse_last_closed"), "close")
                        witness("reverse_closed", "closed")
                gate.report["screenshots"] = [shot for p in players for shot in p.report.get("screenshots", [])]
                gate.check("proxy_has_no_errors", not proxy.errors)
        finally:
            capture.close()
    return {"scenario": gate.report, "screenshots": gate.report["screenshots"],
            "seed": scenario["seed"], "client_evidence": ctx.client_evidence}
