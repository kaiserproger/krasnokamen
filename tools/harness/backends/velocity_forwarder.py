"""A Velocity modern-forwarding stand-in for the skin/cape scenes.

MODEL-OPUS-CAPES and MODEL-PLACED-HEAD-PROFILE need a login whose profile carries
a published `textures` property: without Mojang credentials the only supported
way a server receives one is Velocity's modern forwarding, so the harness plays
the proxy. It logs the private native client into the real backend, answers
`velocity:player_info` with a baked, **real Mojang-signed** profile (fetched from
`sessionserver.mojang.com` with `?unsigned=false`), and then splices the rest of
the connection untouched.

Wire contract (backend side, `crates/mc-edge/src/proxy.rs`):

    S -> C  LoginPluginRequest   channel=velocity:player_info, data=[4]
    C -> S  LoginPluginResponse  successful, data = HMAC-SHA256(secret, payload) || payload
    payload = VarInt version, address, UUID, name, properties

Only the login state is parsed; from `SetCompression` on, both directions are
copied verbatim (frames are compressed from there and need no rewriting).
"""

from __future__ import annotations

import asyncio
import hashlib
import hmac
import threading
import uuid as uuidlib
from typing import Any

LOGIN_PLUGIN_REQUEST = 0x04
LOGIN_PLUGIN_RESPONSE = 0x02
LOGIN_SET_COMPRESSION = 0x03
FORWARDING_VERSION = 4
MAX_FRAME = 1 << 20


def varint(value: int) -> bytes:
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def read_varint(buf: bytes, offset: int = 0) -> tuple[int, int]:
    result = 0
    for shift in range(0, 35, 7):
        if offset >= len(buf):
            raise ValueError("truncated varint")
        byte = buf[offset]
        offset += 1
        result |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return result, offset
    raise ValueError("varint too long")


def string(text: str) -> bytes:
    data = text.encode("utf-8")
    return varint(len(data)) + data


def forwarding_payload(profile: dict[str, Any]) -> bytes:
    """`PlayerDataForwarding.createForwardingData` for MODERN_LAZY_SESSION (4).

    Version 4 forwards no chat key: address, UUID, name and properties only.
    """
    out = bytearray(varint(FORWARDING_VERSION))
    out += string(profile["address"])
    out += uuid_bytes(profile["uuid"])
    out += string(profile["name"])
    properties = profile.get("properties") or []
    out += varint(len(properties))
    for prop in properties:
        out += string(prop["name"])
        out += string(prop["value"])
        signature = prop.get("signature")
        out.append(0 if signature is None else 1)
        if signature is not None:
            out += string(signature)
    return bytes(out)


def uuid_bytes(value: str | bytes) -> bytes:
    return value if isinstance(value, bytes) else uuidlib.UUID(value).bytes


def offline_uuid(name: str) -> bytes:
    """Vanilla offline-mode UUID (`OfflinePlayer:<name>`, MD5 version 3)."""
    import hashlib

    digest = hashlib.md5(f"OfflinePlayer:{name}".encode(), usedforsecurity=False).digest()
    return uuidlib.UUID(bytes=digest, version=3).bytes


def handshake_next_state(frame: bytes) -> int:
    """`next_state` of a client `Handshake` frame (1 status, 2 login, 3 transfer)."""
    _length, offset = read_varint(frame)
    payload = frame[offset:]
    packet_id, offset = read_varint(payload)
    if packet_id != 0x00:
        raise ValueError(f"expected Handshake, got {packet_id}")
    _protocol, offset = read_varint(payload, offset)
    address_length, offset = read_varint(payload, offset)
    offset += address_length + 2  # server address + port
    next_state, _ = read_varint(payload, offset)
    return next_state


async def login_identity(frame: bytes) -> tuple[str, bytes]:
    """Name and profile UUID the client asked for, from its `LoginStart` frame."""
    _length, offset = read_varint(frame)
    payload = frame[offset:]
    packet_id, offset = read_varint(payload)
    if packet_id != 0x00:
        raise ValueError(f"expected LoginStart, got {packet_id}")
    length, offset = read_varint(payload, offset)
    name = payload[offset:offset + length].decode("utf-8")
    offset += length
    return name, payload[offset:offset + 16] if len(payload) - offset >= 16 else offline_uuid(name)


def signed_response(secret: str, profile: dict[str, Any]) -> bytes:
    payload = forwarding_payload(profile)
    mac = hmac.new(secret.encode("utf-8"), payload, hashlib.sha256).digest()
    return mac + payload


def verify_forwarding(secret: str, data: bytes) -> dict[str, Any]:
    """Independent decode of what the backend checks, for the harness's own test."""
    if len(data) < 32:
        raise ValueError("short")
    mac, payload = data[:32], data[32:]
    if not hmac.compare_digest(hmac.new(secret.encode("utf-8"), payload, hashlib.sha256).digest(), mac):
        raise ValueError("signature mismatch")
    version, offset = read_varint(payload)
    if version != FORWARDING_VERSION:
        raise ValueError(f"version {version}")
    length, offset = read_varint(payload, offset)
    address = payload[offset:offset + length].decode("utf-8")
    offset += length
    player = uuidlib.UUID(bytes=payload[offset:offset + 16])
    offset += 16
    length, offset = read_varint(payload, offset)
    name = payload[offset:offset + length].decode("utf-8")
    offset += length
    count, offset = read_varint(payload, offset)
    properties = []
    for _ in range(count):
        length, offset = read_varint(payload, offset)
        pname = payload[offset:offset + length].decode("utf-8")
        offset += length
        length, offset = read_varint(payload, offset)
        value = payload[offset:offset + length].decode("utf-8")
        offset += length
        has_signature = payload[offset] == 1
        offset += 1
        signature = None
        if has_signature:
            length, offset = read_varint(payload, offset)
            signature = payload[offset:offset + length].decode("utf-8")
            offset += length
        properties.append({"name": pname, "value": value, "signature": signature})
    if offset != len(payload):
        raise ValueError("trailing bytes")
    return {"address": address, "uuid": str(player), "name": name, "properties": properties}


async def read_frame(reader: asyncio.StreamReader) -> bytes:
    """One uncompressed `[length][payload]` frame, length prefix included unchanged."""
    length = 0
    for shift in range(0, 35, 7):
        byte = await reader.readexactly(1)
        length |= (byte[0] & 0x7F) << shift
        if not byte[0] & 0x80:
            break
    else:
        raise ValueError("frame length varint too long")
    if length > MAX_FRAME:
        raise ValueError("frame too large")
    payload = await reader.readexactly(length)
    return varint(length) + payload


class ForwardingProxy:
    """Accept the private client, log in through the backend with a baked profile."""

    def __init__(self, target_port: int, secret: str, profile: dict[str, Any]):
        self.target_port = target_port
        self.secret = secret
        self.profile = profile
        self.loop = asyncio.new_event_loop()
        self.ready = threading.Event()
        self.error: BaseException | None = None
        self.port: int | None = None
        # Scene steps that hold a writer (`server_eof`) use these; nothing here does.
        self.downstreams: list[Any] = []
        self.eof_writers: set[Any] = set()
        self.forwarded = 0
        self.thread = threading.Thread(target=self._run, daemon=True)

    # --- login state parsing -------------------------------------------------
    async def _read_frame(self, reader: asyncio.StreamReader) -> bytes:
        return await read_frame(reader)

    async def _answer_plugin_request(self, frame: bytes, upstream: asyncio.StreamWriter) -> bool:
        """True when the frame was the forwarding request and was answered here."""
        # Re-parse the frame without its length prefix, then skip the packet id: the body
        # is `message_id, channel, data`.
        _length, offset = read_varint(frame)
        payload = frame[offset:]
        _packet_id, offset = read_varint(payload)
        body = payload[offset:]
        message_id, offset = read_varint(body)
        channel_length, offset = read_varint(body, offset)
        channel = body[offset:offset + channel_length].decode("utf-8")
        offset += channel_length
        if channel != "velocity:player_info":
            packet = varint(LOGIN_PLUGIN_RESPONSE) + varint(message_id) + b"\x00"
            upstream.write(varint(len(packet)) + packet)
            await upstream.drain()
            return False
        response = bytearray()
        response += varint(message_id)
        response.append(1)
        response += signed_response(self.secret, self.profile)
        packet = varint(LOGIN_PLUGIN_RESPONSE) + bytes(response)
        upstream.write(varint(len(packet)) + packet)
        await upstream.drain()
        self.forwarded += 1
        return True

    async def _splice(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
        writer.write_eof()

    async def _relay(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter,
                     upstream_reader: asyncio.StreamReader, upstream_writer: asyncio.StreamWriter) -> None:
        try:
            async with asyncio.TaskGroup() as streams:
                streams.create_task(self._splice(upstream_reader, writer))
                streams.create_task(self._splice(reader, upstream_writer))
        except* (BrokenPipeError, ConnectionResetError):
            # A peer closed the relay. TaskGroup has already joined both directions.
            pass

    async def _connection(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        self.downstreams.append(writer)
        upstream_writer = None
        try:
            handshake = await self._read_frame(reader)
            next_state = handshake_next_state(handshake)
            if next_state != 2:
                # Status (or transfer) ping: the client's own server-list probe. Relay it
                # untouched; only the login connection carries forwarding.
                upstream_reader, upstream_writer = await asyncio.open_connection("127.0.0.1", self.target_port)
                upstream_writer.write(handshake)
                await upstream_writer.drain()
                await self._relay(reader, writer, upstream_reader, upstream_writer)
                return
            login_start = await self._read_frame(reader)
            # The scene player keeps its own name and UUID (the operator fixture lists the
            # offline UUID); only the published `textures` property is forwarded, exactly
            # as an offline-mode skin-restoring proxy attaches a Mojang-signed property.
            name, player_uuid = await login_identity(login_start)
            self.profile = {**self.profile, "name": name, "uuid": player_uuid}
            upstream_reader, upstream_writer = await asyncio.open_connection("127.0.0.1", self.target_port)
            upstream_writer.write(handshake)
            upstream_writer.write(login_start)
            await upstream_writer.drain()
            # Login state only: answer the forwarding request, then forward everything
            # until SetCompression; from there both streams are copied verbatim.
            while True:
                frame = await self._read_frame(upstream_reader)
                length, offset = read_varint(frame)
                packet_id, _ = read_varint(frame[offset:])
                if packet_id == LOGIN_PLUGIN_REQUEST:
                    await self._answer_plugin_request(frame, upstream_writer)
                    continue
                writer.write(frame)
                await writer.drain()
                if packet_id == LOGIN_SET_COMPRESSION:
                    break
            await self._relay(reader, writer, upstream_reader, upstream_writer)
        finally:
            if writer in self.downstreams:
                self.downstreams.remove(writer)
            self.eof_writers.discard(writer)
            writer.close()
            if upstream_writer is not None:
                upstream_writer.close()

    def _run(self) -> None:
        asyncio.set_event_loop(self.loop)
        try:
            server = self.loop.run_until_complete(asyncio.start_server(self._connection, "127.0.0.1", 0))
            self.port = server.sockets[0].getsockname()[1]
        except BaseException as error:  # noqa: BLE001 - surfaced to the scene
            self.error = error
            self.ready.set()
            self.loop.close()
            return
        self.ready.set()
        self.loop.run_forever()
        server.close()
        self.loop.run_until_complete(server.wait_closed())

    def start(self) -> int:
        self.thread.start()
        self.ready.wait(10)
        if self.error is not None or self.port is None:
            raise RuntimeError(f"velocity forwarder failed to start: {self.error}")
        return self.port

    def stop(self) -> None:
        self.loop.call_soon_threadsafe(self.loop.stop)
        self.thread.join(5)

    # The scene teardown calls `proxy.close()` on whichever proxy was started.
    def close(self) -> None:
        self.stop()
