"""Capture potion impact LevelEvent packets without modifying the viewer stream."""
from __future__ import annotations

import struct


def observe(events: list[dict], packet_id: int, phase: str, incoming_id: int, payload: bytes) -> None:
    if phase != "play" or incoming_id != packet_id:
        return
    if len(payload) != 17:
        raise ValueError("invalid LevelEvent payload length")
    event, position, data, global_event = struct.unpack(">iqi?", payload)
    if event in (2002, 2007):
        events.append({"event": event, "position": position, "data": data, "global": global_event})
