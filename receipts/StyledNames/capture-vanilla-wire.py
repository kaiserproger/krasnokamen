#!/usr/bin/env python3
"""Capture real 26.3 SetEntityData frames from an isolated, local Mojang server.

Run with the local 26.3 bundler jar and Java 25 paths as arguments. The operator
must have accepted the Minecraft EULA. Only metadata hex and console evidence
are printed; the temporary world and expanded jar are removed on exit.
"""
import io
import pathlib
import queue
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time


def varint(value):
    out = bytearray()
    while value > 127:
        out.append((value & 127) | 128)
        value >>= 7
    out.append(value)
    return bytes(out)


def read_exact(stream, size):
    data = stream.read(size)
    if len(data) != size:
        raise EOFError(f"wanted {size} bytes, got {len(data)}")
    return data


def read_varint(stream):
    result = 0
    for shift in range(0, 35, 7):
        value = read_exact(stream, 1)[0]
        result |= (value & 127) << shift
        if value < 128:
            return result
    raise ValueError("overlong VarInt")


def text(value):
    value = value.encode()
    return varint(len(value)) + value


def packet(stream):
    size = read_varint(stream)
    if size > 8 << 20:
        raise ValueError(f"oversized frame: {size}")
    data = read_exact(stream, size)
    end = next(i + 1 for i, value in enumerate(data[:5]) if value < 128)
    ident = sum((data[i] & 127) << (7 * i) for i in range(end))
    return ident, data[end:]


def capture(port, command):
    with socket.create_connection(("127.0.0.1", port), timeout=25) as conn, conn.makefile("rb") as stream:
        def send(ident, body=b""):
            data = varint(ident) + body
            conn.sendall(varint(len(data)) + data)

        send(0, varint(777) + text("localhost") + struct.pack(">H", port) + varint(2))
        send(0, text("WireProbe") + bytes(16))
        ident, _ = packet(stream)
        assert ident == 2, ident  # LoginFinished; compression disabled
        send(3)
        while True:
            ident, _ = packet(stream)
            if ident == 0x0F:  # SelectKnownPacks
                send(7, b"\x00")
            elif ident == 3:  # FinishConfiguration
                send(3)
                break
            elif ident == 2:
                raise ValueError("configuration disconnected")

        def play_packet():
            ident, body = packet(stream)
            if ident == 0x2D:  # KeepAlive
                send(0x1C, body)
            elif ident == 0x49:  # PlayerPosition
                fields = io.BytesIO(body)
                teleport = varint(read_varint(fields))
                position = read_exact(fields, 24)
                read_exact(fields, 24)  # Delta movement
                rotation = read_exact(fields, 8)
                assert read_exact(fields, 4) == bytes(4), "expected absolute join position"
                send(0, teleport + position + rotation)
            elif ident == 0x0B:  # ChunkBatchFinished
                send(0x0B, struct.pack(">f", 16.0))
            return ident, body

        while play_packet()[0] != 0x0B:
            pass
        send(0x2C)  # PlayerLoaded
        command('execute at WireProbe run summon minecraft:armor_stand ~1 ~ ~ {Marker:1b,NoGravity:1b,Tags:["wire_probe"]}')
        command('data merge entity @e[tag=wire_probe,limit=1] {CustomName:"PlainWire"}')
        for label, marker, next_command in [
            ("plain", b"PlainWire", 'data merge entity @e[tag=wire_probe,limit=1] {CustomName:{text:"StyledWire",color:"red"}}'),
            ("styled", b"StyledWire", 'data modify entity @e[tag=wire_probe,limit=1] CustomName set value {keybind:"key.inventory",color:"red"}'),
            ("keybind", b"key.inventory", None),
        ]:
            deadline = time.monotonic() + 12
            for _ in range(12000):
                if time.monotonic() >= deadline:
                    raise TimeoutError(f"no {label} metadata before deadline")
                ident, payload = play_packet()
                if ident == 0x65 and marker in payload:
                    print(f"{label} id=0x{ident:02x} payload={payload.hex()}", flush=True)
                    break
            else:
                raise ValueError(f"no {label} metadata")
            if next_command:
                command(next_command)


def main(jar, java):
    with tempfile.TemporaryDirectory(prefix="styled-vanilla-") as work:
        with socket.socket() as reserver:
            reserver.bind(("127.0.0.1", 0))
            port = reserver.getsockname()[1]
        root = pathlib.Path(work)
        (root / "eula.txt").write_text("eula=true\n")
        (root / "server.properties").write_text(
            "white-list=false\n"
            f"server-ip=127.0.0.1\nserver-port={port}\nonline-mode=false\n"
            "network-compression-threshold=-1\nlevel-type=minecraft:flat\n"
            "view-distance=3\nsimulation-distance=3\npause-when-empty-seconds=0\n"
            "difficulty=peaceful\n"
        )
        with subprocess.Popen(
            [java, "-Xms256M", "-Xmx1280M", "-jar", jar, "nogui"], cwd=root,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, bufsize=1,
        ) as proc:
            lines = queue.Queue()

            def drain():
                for line in proc.stdout:
                    print(line, end="", flush=True)
                    if "Done (" in line:
                        lines.put(True)
                lines.put(False)

            threading.Thread(target=drain, daemon=True).start()

            def command(message):
                print(f"console> {message}", flush=True)
                proc.stdin.write(message + "\n")
                proc.stdin.flush()

            try:
                if not lines.get(timeout=150):
                    raise RuntimeError("vanilla stopped before readiness")
                capture(port, command)
            finally:
                if proc.poll() is None:
                    command("stop")
                    try:
                        proc.wait(timeout=20)
                    except subprocess.TimeoutExpired:
                        proc.kill()
            if proc.wait():
                raise RuntimeError(f"vanilla exited {proc.returncode}")


if __name__ == "__main__":
    main(*sys.argv[1:])
