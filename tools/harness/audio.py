"""Real audio-output checks on the private graph; no synthetic playback acknowledgement."""
from __future__ import annotations

import array
import math
import os
import json
from pathlib import Path
import subprocess
import threading
import time
from typing import Any, Callable

from .matrix_api import MissingCapability


def tone_amplitudes(mono: Any, rate: int, frequencies: tuple[int, ...]) -> dict[str, float]:
    """Mean Goertzel amplitude (full scale 1.0) of each frequency over consecutive 100 ms blocks.

    Relayed audio arrives in packets whose phases need not line up; one coherent sum over
    seconds would cancel a tone that is plainly audible, so each block is measured alone."""
    size = rate // 10
    blocks = [mono[start:start + size] for start in range(0, len(mono) - size + 1, size)] or [mono]
    amplitudes = {}
    for frequency in frequencies:
        coefficient = 2 * math.cos(2 * math.pi * frequency / rate)
        total = 0.0
        for block in blocks:
            previous = before_previous = 0.0
            for value in block:
                current = value + coefficient * previous - before_previous
                before_previous, previous = previous, current
            power = max(0.0, previous * previous + before_previous * before_previous
                        - coefficient * previous * before_previous)
            total += 2 * math.sqrt(power) / len(block) if len(block) else 0.0
        amplitudes[str(frequency)] = total / len(blocks)
    return amplitudes


class SoundCapture:
    """Record one private null sink's monitor; offsets mark measurement windows."""
    RATE = 48000
    BYTES_PER_FRAME = 8

    def __init__(self, artifact_dir: Path, sink: str | None = None,
                 description: str = "KrasnokamenLoaderGate"):
        self.sink = sink or f"krasnokamen_loader_gate_{os.getpid()}"
        self.path = artifact_dir / ("audio.f32le" if sink is None else f"{sink}.f32le")
        self.module = subprocess.check_output([
            "pactl", "load-module", "module-null-sink", f"sink_name={self.sink}",
            "rate=48000", "channels=2", f"sink_properties=device.description={description}",
        ], text=True).strip()
        self._start(artifact_dir, [
            "parec", f"--device={self.sink}.monitor", "--format=float32le",
            "--rate=48000", "--channels=2", "--latency-msec=20",
        ])

    def _start(self, artifact_dir: Path, command: list[str]) -> None:
        self.condition = threading.Condition()
        self.written = 0
        self.ended = False
        self.error: BaseException | None = None
        self.process: subprocess.Popen[bytes] | None = None
        self.thread: threading.Thread | None = None
        try:
            with (artifact_dir / f"{self.sink}-capture.log").open("wb") as log:
                self.process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=log)
            self.thread = threading.Thread(target=self._read, daemon=True)
            self.thread.start()
            self.sample(0.1)  # Readiness requires actual monitor samples.
        except BaseException:
            try:
                self._record_graph(artifact_dir)
            finally:
                self.close()
            raise

    def _record_graph(self, artifact_dir: Path) -> None:
        """Keep the graph next to the capture log when the monitor never became ready."""
        with (artifact_dir / f"{self.sink}-graph.txt").open("w") as out:
            out.write(f"parec returncode: {None if self.process is None else self.process.poll()}\n")
            for command in (["pw-top", "-b", "-n", "2"], ["pactl", "list", "source-outputs"], ["pw-dump"]):
                result = subprocess.run(command, capture_output=True, text=True, timeout=30)
                out.write(f"$ {' '.join(command)} (exit {result.returncode})\n{result.stdout}{result.stderr}\n")

    def _read(self) -> None:
        assert self.process is not None and self.process.stdout is not None
        try:
            with self.path.open("wb", buffering=0) as output:
                while data := self.process.stdout.read1(8192):
                    output.write(data)
                    with self.condition:
                        self.written += len(data)
                        self.condition.notify_all()
        except BaseException as error:
            self.error = error
        finally:
            with self.condition:
                self.ended = True
                self.condition.notify_all()

    def position(self) -> int:
        """Byte offset of the newest whole recorded frame."""
        with self.condition:
            return self.written - self.written % self.BYTES_PER_FRAME

    def wait_for(self, offset: int) -> None:
        """Block until the monitor has delivered audio up to `offset`."""
        with self.condition:
            deadline = time.monotonic() + 15 + (offset - self.written) / (self.RATE * self.BYTES_PER_FRAME)
            while self.written < offset:
                if self.ended:
                    raise RuntimeError(f"audio monitor {self.sink} stopped: {self.error}")
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise RuntimeError(f"audio monitor {self.sink} delivered no samples up to byte {offset}")
                self.condition.wait(remaining)

    def segment(self, start: int, end: int, frequencies: tuple[int, ...] = (440, 660)) -> dict[str, Any]:
        """Measure the recorded window [start, end) of this sink."""
        self.wait_for(end)
        with self.path.open("rb") as source:
            source.seek(start)
            raw = source.read(end - start)
        samples = array.array("f", raw)
        mono = [(samples[i] + samples[i + 1]) * 0.5 for i in range(0, len(samples), 2)]
        rms = math.sqrt(sum(value * value for value in mono) / len(mono)) if mono else 0.0
        return {"byte_offset": start, "byte_length": end - start, "frames": len(mono),
                "amplitude": tone_amplitudes(mono, self.RATE, frequencies), "rms": rms}

    def sample(self, seconds: float = 1.0, frequencies: tuple[int, ...] = (440, 660)) -> dict[str, Any]:
        start = self.position()
        return self.segment(start, start + int(seconds * self.RATE) * self.BYTES_PER_FRAME, frequencies)

    def _stop(self) -> None:
        if self.process is not None:
            self.process.terminate()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=5)
        if self.thread is not None:
            self.thread.join(timeout=5)

    def close(self) -> None:
        self._stop()
        subprocess.run(["pactl", "unload-module", self.module], check=True)


class JavaSoundCapture(SoundCapture):
    """Monitor a null sink owned by a single screen_audio_graph.sh run."""

    def __init__(self, root: Path, sink: str):
        private_audio_preflight(root / "audio-preflight", require_alsa=True)
        self.sink = sink
        self.path = root / f"{sink}.f32le"
        subprocess.run(["pw-cli", "create-node", "adapter",
                        "{ factory.name=support.null-audio-sink "
                        f"node.name={sink} node.description={sink} "
                        "media.class=Audio/Sink object.linger=true audio.position=[ FL FR ] }"],
                       check=True, timeout=10)
        self._start(root, [
            "pw-record", "--remote", os.environ["PIPEWIRE_REMOTE"], "--target", sink,
            "--properties", "{ stream.capture.sink = true }", "--raw", "--format", "f32",
            "--rate", str(self.RATE), "--channels", "2", "--latency", "20ms", "-",
        ])

    def _record_graph(self, artifact_dir: Path) -> None:
        with (artifact_dir / "failed-graph.json").open("wb") as out:
            subprocess.run(["pw-dump"], stdout=out, timeout=10)

    def java_producer(self) -> dict[str, Any]:
        graph = json.loads(subprocess.check_output(["pw-dump"], timeout=10))
        self.path.with_name("connected-graph.json").write_text(json.dumps(graph, indent=2) + "\n")
        nodes = {e["id"]: e["info"].get("props", {}) for e in graph
                 if e["type"] == "PipeWire:Interface:Node"}
        targets = [k for k, p in nodes.items() if p.get("node.name") == self.sink]
        if len(targets) != 1:
            raise RuntimeError(f"expected one private sink {self.sink}, got {targets}")
        sources = {e["info"]["output-node-id"] for e in graph if e["type"] == "PipeWire:Interface:Link"
                   and e["info"]["input-node-id"] == targets[0]}
        if len(sources) != 1:
            raise RuntimeError(f"expected one producer on {self.sink}, got {sources}")
        props = nodes[sources.pop()]
        if (props.get("media.class") != "Stream/Output/Audio"
                or props.get("application.process.binary") != "java"):
            raise RuntimeError(f"unexpected audio producer on {self.sink}: {props.get('node.name')}")
        return props

    def close(self) -> None:
        self._stop()


def exercise_sounds(
        capture: SoundCapture, request: Callable[[str, str], Any], player: dict[str, Any]
) -> dict[str, Any]:
    evidence: dict[str, Any] = {"format": "48000 Hz stereo float32le", "path": str(capture.path)}

    # Loader sounds are capped at two decoded seconds, and the multi-owner phase
    # takes three windows from one Sapphire tone, so each window stays short.
    def record(name: str) -> dict[str, Any]:
        capture.sample(0.1)  # Consume actual pipeline samples before the measurement window.
        result = capture.sample(0.25)
        evidence[name] = result
        return result

    def amplitude(sample: dict[str, Any], frequency: int = 440) -> float:
        return sample["amplitude"][str(frequency)]

    request("ruby", "sound")
    local = record("personal")
    baseline = amplitude(local)
    if baseline < 0.005:
        raise RuntimeError("Loader personal sound produced no measurable 440 Hz audio")
    request("ruby", "sound_stop")
    stopped = record("stopped")
    if amplitude(stopped) > baseline * 0.03:
        raise RuntimeError("stop_client_sound left Ruby audio audible")

    request("ruby", "sound_quiet")
    quiet = record("volume_quarter")
    if not 0.15 < amplitude(quiet) / baseline < 0.4:
        raise RuntimeError("Loader volume did not scale actual audio output")
    request("ruby", "sound_stop")
    request("ruby", "sound_pitch")
    pitched = record("pitch_one_and_half")
    if amplitude(pitched, 660) < baseline * 0.5 or amplitude(pitched) > baseline * 0.03:
        raise RuntimeError("Loader pitch did not shift output from 440 Hz to 660 Hz")
    request("ruby", "sound_stop")

    x, y, z = player["x"], player["y"] + 1.62, player["z"]
    for name, distance in (("world_near", 0), ("world_middle", 8), ("world_far", 32)):
        request("ruby", f"sound_world {x + distance} {y} {z}")
        record(name)
        request("ruby", "sound_stop")
    near = amplitude(evidence["world_near"])
    middle = amplitude(evidence["world_middle"])
    far = amplitude(evidence["world_far"])
    if near < baseline * 0.5 or not near * 0.05 < middle < near * 0.8 or far > near * 0.03:
        raise RuntimeError("Loader world sound did not preserve measured vanilla distance attenuation")

    request("ruby", "sound")
    request("sapphire", "sound")
    both = record("both_owners")
    if amplitude(both) < baseline * 0.5 or amplitude(both, 660) < baseline * 0.5:
        raise RuntimeError("both owner sounds did not play concurrently")
    request("ruby", "sound_stop")
    isolated = record("ruby_stopped_sapphire_remains")
    if amplitude(isolated) > baseline * 0.03 or amplitude(isolated, 660) < baseline * 0.5:
        raise RuntimeError("stopping Ruby affected Sapphire or left Ruby audible")
    request("ruby", "sound_foreign_stop")
    fenced = record("foreign_stop_rejected")
    if amplitude(fenced, 660) < baseline * 0.5:
        raise RuntimeError("Ruby stopped another owner's sound")
    request("sapphire", "sound_stop")
    stopped = record("all_stopped")
    if any(amplitude(stopped, frequency) > baseline * 0.03 for frequency in (440, 660)):
        raise RuntimeError("stop_client_sound left owner audio audible")
    return evidence


def private_alsa_config(root: Path) -> str:
    """ALSA default routes only to our private Pulse sink and silent source."""
    server=json.dumps("unix:"+str(root/"pulse/native"))
    return (
        'pcm.!default {\n  type asym\n'
        f'  playback.pcm {{ type pulse server {server} device "agents-null" }}\n'
        f'  capture.pcm {{ type pulse server {server} device "agents-silent-input" }}\n'
        '}\n'
        f'ctl.!default {{ type pulse server {server} }}\n'
    )


JAVA_NULL_ALSA_CONFIG = "pcm.!default { type null }\nctl.!default { type null }\n"
JAVA_AUDIO_RECEIPT = "java-audio-isolation.json"
_NO_SERVER = "/nonexistent"


def force_java_audio_isolation(env: dict[str, str], game_dir: Path) -> None:
    """Overwrite ``env`` so a Java client can reach neither speakers nor microphone.

    Owner rule (docs/development/real-client-gates.md "Isolation"): OpenAL runs
    the ``null`` backend whatever the caller exported; ALSA resolves only to a
    private null config, PipeWire and Pulse point at nothing, and the runtime
    directory is private to this client.
    """
    root = game_dir / ".audio"
    runtime_dir = root / "runtime"
    runtime_dir.mkdir(parents=True, exist_ok=True)
    runtime_dir.chmod(0o700)
    alsa = root / "alsa-null.conf"
    alsa.write_text(JAVA_NULL_ALSA_CONFIG)
    for name in ("PULSE_SINK", "PULSE_SOURCE", "PIPEWIRE_NODE", "PIPEWIRE_RUNTIME_DIR"):
        env.pop(name, None)
    env.update({
        "ALSOFT_DRIVERS": "null",
        "ALSA_CONFIG_PATH": str(alsa),
        "PIPEWIRE_REMOTE": _NO_SERVER,
        "PULSE_SERVER": "unix:" + _NO_SERVER,
        "XDG_RUNTIME_DIR": str(runtime_dir),
    })


def require_java_audio_isolation(env: dict[str, str], game_dir: Path) -> dict[str, Any]:
    """Fail closed unless the child ``env`` carries the null OpenAL backend and no audio server.

    Records ``java-audio-isolation.json`` in ``game_dir`` (the run artifacts)
    only after every check passed.
    """
    root = game_dir / ".audio"
    alsa = root / "alsa-null.conf"
    expected = {
        "ALSOFT_DRIVERS": "null",
        "ALSA_CONFIG_PATH": str(alsa),
        "PIPEWIRE_REMOTE": _NO_SERVER,
        "PULSE_SERVER": "unix:" + _NO_SERVER,
        "XDG_RUNTIME_DIR": str(root / "runtime"),
    }
    for name, value in expected.items():
        if env.get(name) != value:
            raise MissingCapability(f"java_audio:{name}_must_be_{value}_got_{env.get(name)!r}")
    for name in ("PULSE_SINK", "PULSE_SOURCE", "PIPEWIRE_NODE", "PIPEWIRE_RUNTIME_DIR"):
        if name in env:
            raise MissingCapability(f"java_audio:{name}_must_be_unset")
    if not alsa.is_file() or alsa.read_text() != JAVA_NULL_ALSA_CONFIG:
        raise MissingCapability("java_audio:private_null_alsa_config_required")
    result = {"openal_backend": "null", "isolation": expected, "alsa_config": JAVA_NULL_ALSA_CONFIG}
    game_dir.mkdir(parents=True, exist_ok=True)
    (game_dir / JAVA_AUDIO_RECEIPT).write_text(json.dumps(result, indent=2) + "\n")
    return result


def require_java_private_audio(env: dict[str, str], game_dir: Path, sink: str) -> None:
    """Allow audible Java only on the verified, hardware-free graph's named sink."""
    for key in ("KRASNOKAMEN_PW_ROOT", "PIPEWIRE_RUNTIME_DIR", "XDG_RUNTIME_DIR",
                "PULSE_SERVER", "PULSE_SOURCE", "ALSOFT_DRIVERS", "ALSA_CONFIG_PATH"):
        if env.get(key) != os.environ.get(key):
            raise MissingCapability(f"java_audio:private_graph_child_environment_mismatch:{key}")
    result = private_audio_preflight(game_dir / ".audio", require_alsa=True)
    sinks = [entry.get("info", {}).get("props", {}) for entry in result["graph"]
             if isinstance(entry.get("info"), dict)]
    if not any(props.get("node.name") == sink and props.get("media.class") == "Audio/Sink"
               and props.get("node.description") == sink for props in sinks):
        raise MissingCapability(f"java_audio:private_named_sink_missing:{sink}")
    env["PULSE_SINK"] = sink
    env.pop("PIPEWIRE_NODE", None)
    result["playback_sink"] = sink
    (game_dir / JAVA_AUDIO_RECEIPT).write_text(json.dumps(result, indent=2) + "\n")


def private_audio_preflight(artifact_dir: Path, *, require_source: bool = True,
                            require_alsa: bool = False) -> dict[str, Any]:
    """Fail before any native client starts unless capture is hardware-free.

    Native and explicitly audible Java clients use this graph; ordinary Java
    clients stay on OpenAL null. The ScreenAudio wrapper owns the graph; an
    explicit private Pulse socket prevents ALSA/default-server fallback.
    """
    root_text = os.environ.get("KRASNOKAMEN_PW_ROOT")
    if not root_text:
        raise MissingCapability("private_audio:screen_audio_graph_wrapper_required")
    root = Path(root_text).resolve()
    pulse = root / "pulse/native"
    if (os.environ.get("PIPEWIRE_RUNTIME_DIR") != str(root)
            or os.environ.get("XDG_RUNTIME_DIR") != str(root)
            or os.environ.get("PULSE_SERVER") != "unix:" + str(pulse)
            or os.environ.get("ALSOFT_DRIVERS") != "pulse"):
        raise MissingCapability("private_audio:isolated_runtime_and_pulse_only_backend_required")
    if not pulse.is_socket():
        raise MissingCapability(f"private_audio:pulse_socket_missing:{pulse}")
    alsa_config=None
    if require_alsa:
        config=root/"alsa.conf"
        if (os.environ.get("ALSA_CONFIG_PATH")!=str(config) or not config.is_file()
                or config.read_text()!=private_alsa_config(root)):
            raise MissingCapability("private_audio:private_alsa_default_config_required")
        alsa_config=config.read_text()
    observed = subprocess.run(["pw-dump"], capture_output=True, text=True, check=True)
    graph = json.loads(observed.stdout)
    if any(token in observed.stdout.lower() for token in ("alsa_", "bluez_", "api.alsa", "api.bluez")):
        raise MissingCapability("private_audio:hardware_audio_node_detected")
    names = {entry.get("info", {}).get("props", {}).get("node.name"):
             entry.get("info", {}).get("props", {}).get("media.class", "")
             for entry in graph if isinstance(entry.get("info"), dict)}
    source = os.environ.get("PULSE_SOURCE")
    if require_source and (source != "agents-silent-input"
                           or not names.get(source, "").startswith("Audio/Source")):
        raise MissingCapability("private_audio:virtual_silent_input_source_required")
    if require_source and not names.get("agents-null","").startswith("Audio/Sink"):
        raise MissingCapability("private_audio:virtual_null_output_sink_required")
    result = {"private_runtime": str(root), "pulse_server": str(pulse),
              "capture_source": source, "openal_backend": "pulse",
              "hardware_audio_nodes": [], "graph": graph}
    if alsa_config is not None:
        result["alsa_config_path"]=str(root/"alsa.conf")
        result["alsa_config"]=alsa_config
    artifact_dir.mkdir(parents=True, exist_ok=True)
    (artifact_dir / "private-audio-preflight.json").write_text(json.dumps(result, indent=2) + "\n")
    return result


def prepare_private_audio() -> None:
    """Create only silent input/output on the proven private graph."""
    from . import runtime

    root = Path(os.environ["KRASNOKAMEN_PW_ROOT"])
    pulse = root / "pulse/native"
    runtime.wait_for_path_condition(pulse, 30, lambda: (pulse.is_socket(), None))
    receipt = Path(os.environ["KRASNOKAMEN_AUDIO_RECEIPT_DIR"])
    (root/"alsa.conf").write_text(private_alsa_config(root))
    private_audio_preflight(receipt / "before", require_source=False, require_alsa=True)
    commands = [
        ["pw-cli", "create-node", "adapter",
         "{ factory.name=support.null-audio-sink node.name=agents-null node.description=KrasnokamenAgentsNull media.class=Audio/Sink object.linger=true audio.position=[ FL FR ] }"],
        ["pw-cli", "create-node", "adapter",
         "{ factory.name=support.null-audio-sink node.name=agents-silent-input media.class=Audio/Source/Virtual object.linger=true audio.position=[ FL FR ] }"],
    ]
    results = []
    for command in commands:
        result = subprocess.run(command, capture_output=True, text=True, check=True)
        results.append({"command": command, "stdout": result.stdout, "stderr": result.stderr})
    (receipt / "setup.json").write_text(json.dumps(results, indent=2) + "\n")
    private_audio_preflight(receipt / "ready", require_alsa=True)
