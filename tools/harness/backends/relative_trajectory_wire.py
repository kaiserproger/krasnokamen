"""Observe the target's relative-motion epoch without modifying its packets."""
import json
import struct
from threading import Lock

from .light_wire import Reader


class TrajectoryWire:
    def __init__(self, packet_report):
        names = ("move_entity_pos", "move_entity_pos_rot", "entity_position_sync",
                 "teleport_entity", "add_entity", "remove_entities")
        play = json.loads(packet_report.read_text())["play"]["clientbound"]
        self.ids = {play[f"minecraft:{name}"]["protocol_id"]: name for name in names}
        self.lock = Lock()
        self.entity = None
        self.events = []

    def arm(self, entity):
        with self.lock:
            self.entity = int(entity)
            self.events = []

    def snapshot(self):
        with self.lock:
            return list(self.events)

    def observe(self, _wire, phase, packet_id, raw):
        name = self.ids.get(packet_id)
        if phase != "play" or name is None:
            return
        reader = Reader(raw)
        first = reader.varint()
        with self.lock:
            if self.entity is None:
                return
            if name == "remove_entities":
                if any(reader.varint() == self.entity for _ in range(first)):
                    self.events.append((name, 0))
                return
            if first != self.entity:
                return
            if name not in ("move_entity_pos", "move_entity_pos_rot"):
                self.events.append((name, 0))
                return
            count = reader.varint() >> 1
            for _ in range(count or 1):
                if count:
                    reader.varint()
                dx, dy, dz = struct.unpack(">hhh", reader.take(6))
                self.events.append((name, dx, dy, dz))
