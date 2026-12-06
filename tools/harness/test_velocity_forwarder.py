"""The Velocity forwarding stand-in speaks the backend's login contract.

The scenes that need a published profile (`native-cape`, `native-placed-head-listed`)
depend on this proxy: if its frame parsing or HMAC drifts, the backend refuses the
login and the scene times out instead of failing one assertion. These tests pin the
payload layout to `crates/mc-edge/src/proxy.rs` and drive one real login handshake
against a stand-in backend that answers like `player_info_request`.
"""

from __future__ import annotations

import asyncio
import json
import os
import socket
import struct
import threading
import unittest
from pathlib import Path

from .backends import velocity_forwarder as vf

FIXTURES = Path(__file__).resolve().parent / "fixtures"


def fixture(name: str) -> dict:
    raw = json.loads((FIXTURES / name).read_text())
    return {"uuid": raw["uuid"], "name": raw["name"], "properties": [raw["property"]]}


class ForwardingPayloadTests(unittest.TestCase):
    def test_version_four_layout_is_the_rust_contract(self):
        profile = {
            "address": "1.2.3.4",
            "uuid": "00000000-0000-0000-0000-000000000001",
            "name": "Abc",
            "properties": [{"name": "textures", "value": "v", "signature": None}],
        }
        payload = vf.forwarding_payload(profile)
        expected = b"".join([
            bytes([4]),                 # forwarding version
            bytes([7]) + b"1.2.3.4",    # address
            bytes([0] * 15 + [1]),      # uuid
            bytes([3]) + b"Abc",        # name
            bytes([1]),                 # one property
            bytes([8]) + b"textures",   # property name
            bytes([1]) + b"v",          # property value
            bytes([0]),                 # no signature
        ])
        self.assertEqual(payload, expected)

    def test_signed_response_round_trips_a_real_signed_profile(self):
        profile = fixture("velocity_jeb.json")
        data = vf.signed_response("secret", {"address": "127.0.0.1", **profile})
        decoded = vf.verify_forwarding("secret", data)
        import uuid as uuidlib

        self.assertEqual(decoded["uuid"], str(uuidlib.UUID(profile["uuid"])))
        self.assertEqual(decoded["name"], "jeb_")
        self.assertEqual(decoded["properties"], profile["properties"])
        with self.assertRaisesRegex(ValueError, "signature mismatch"):
            vf.verify_forwarding("other", data)

    def test_both_baked_fixtures_are_mojang_signed_and_keep_their_payload(self):
        for name, need_cape in (("velocity_jeb.json", True), ("velocity_deadmau5.json", False)):
            profile = fixture(name)
            self.assertEqual(profile["properties"][0]["name"], "textures")
            self.assertTrue(profile["properties"][0]["signature"], name)
            import base64

            payload = json.loads(base64.b64decode(profile["properties"][0]["value"]))
            self.assertIn("SKIN", payload["textures"], name)
            self.assertEqual("CAPE" in payload["textures"], need_cape, name)


class ForwardingProxyTests(unittest.TestCase):
    def test_one_login_answers_the_forwards_request_and_relays_the_rest(self):
        """Backend: request/response, SetCompression, LoginSuccess and an opaque play byte."""
        seen = {}

        async def backend(reader, writer):
            handshake = await vf.read_frame(reader)
            login = await vf.read_frame(reader)
            seen["handshake"] = handshake
            seen["login"] = login
            request = vf.varint(vf.LOGIN_PLUGIN_REQUEST) + vf.varint(0) + vf.string("velocity:player_info") + bytes([4])
            writer.write(vf.varint(len(request)) + request)
            await writer.drain()
            frame = await vf.read_frame(reader)
            length, offset = vf.read_varint(frame)
            body = frame[offset:]
            packet_id, offset = vf.read_varint(body)
            message_id, offset = vf.read_varint(body, offset)
            successful = body[offset] == 1
            offset += 1
            seen["response"] = (packet_id, message_id, successful, vf.verify_forwarding("secret", body[offset:]))
            compression = vf.varint(3) + vf.varint(256)
            writer.write(vf.varint(len(compression)) + compression)
            success = vf.varint(2) + bytes([1]) + b"opaque-play"
            writer.write(vf.varint(len(success)) + success)
            await writer.drain()
            seen["play_tail"] = await reader.read()
            writer.write(b"reply-after-eof")
            await writer.drain()
            writer.close()

        loop = asyncio.new_event_loop()
        ready = threading.Event()
        state = {}

        def run():
            asyncio.set_event_loop(loop)
            server = loop.run_until_complete(asyncio.start_server(backend, "127.0.0.1", 0))
            state["port"] = server.sockets[0].getsockname()[1]
            ready.set()
            loop.run_forever()

        thread = threading.Thread(target=run, daemon=True)
        thread.start()
        ready.wait(5)
        proxy = vf.ForwardingProxy(state["port"], "secret", {"address": "127.0.0.1", **fixture("velocity_jeb.json")})
        port = proxy.start()
        received = []

        async def client():
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            hs = vf.varint(0) + vf.varint(765) + vf.string("127.0.0.1") + bytes([0x63, 0xDD]) + vf.varint(2)
            ls = vf.varint(0) + vf.string("SceneShot") + bytes(16)
            writer.write(vf.varint(len(hs)) + hs + vf.varint(len(ls)) + ls)
            await writer.drain()
            while data := await reader.read(65536):
                received.append(data)
                if b"opaque-play" in b"".join(received):
                    break
            writer.write(b"play-tail")
            await writer.drain()
            writer.write_eof()
            seen["reply_after_eof"] = await reader.read()
            writer.close()

        try:
            asyncio.run(asyncio.wait_for(client(), 5))
        finally:
            proxy.close()
            loop.call_soon_threadsafe(loop.stop)
            thread.join(5)
        packet_id, message_id, successful, decoded = seen["response"]
        self.assertEqual(packet_id, vf.LOGIN_PLUGIN_RESPONSE)
        self.assertEqual(message_id, 0)
        self.assertTrue(successful)
        # The scene player keeps its own identity; only the published property is forwarded.
        self.assertEqual(decoded["name"], "SceneShot")
        self.assertEqual(decoded["uuid"], "00000000-0000-0000-0000-000000000000")
        self.assertEqual(decoded["properties"], fixture("velocity_jeb.json")["properties"])
        self.assertIn(b"opaque-play", b"".join(received), "the post-login stream is relayed")
        self.assertEqual(seen["play_tail"], b"play-tail")
        self.assertEqual(seen["reply_after_eof"], b"reply-after-eof")
        self.assertEqual(proxy.forwarded, 1)


class ForwardingRelayTests(unittest.IsolatedAsyncioTestCase):
    async def test_peer_reset_ends_both_relay_directions(self):
        loop = asyncio.get_running_loop()
        upstream_closed = loop.create_future()
        relay_closed = loop.create_future()

        async def backend(reader, writer):
            try:
                await vf.read_frame(reader)
                writer.write(b"relaying")
                await writer.drain()
                upstream_closed.set_result(await reader.read())
            finally:
                writer.close()
                await writer.wait_closed()

        async with await asyncio.start_server(backend, "127.0.0.1", 0) as server:
            proxy = vf.ForwardingProxy(server.sockets[0].getsockname()[1], "", {})
            self.addCleanup(proxy.loop.close)

            async def relay(reader, writer):
                try:
                    await proxy._connection(reader, writer)
                except (BrokenPipeError, ConnectionResetError) as error:
                    relay_closed.set_result(error)
                else:
                    relay_closed.set_result(None)

            async with await asyncio.start_server(relay, "127.0.0.1", 0) as listener:
                reader, writer = await asyncio.open_connection(*listener.sockets[0].getsockname())
                try:
                    hs = (vf.varint(0) + vf.varint(765) + vf.string("127.0.0.1")
                          + bytes([0x63, 0xDD]) + vf.varint(1))
                    writer.write(vf.varint(len(hs)) + hs)
                    await writer.drain()
                    self.assertEqual(await asyncio.wait_for(reader.readexactly(8), 5), b"relaying")
                    linger = struct.pack("HH" if os.name == "nt" else "ii", 1, 0)
                    writer.get_extra_info("socket").setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, linger)
                    writer.transport.abort()
                    self.assertEqual(await asyncio.wait_for(upstream_closed, 5), b"")
                    self.assertIsNone(await asyncio.wait_for(relay_closed, 5))
                finally:
                    writer.close()
                    await writer.wait_closed()


if __name__ == "__main__":
    unittest.main()
