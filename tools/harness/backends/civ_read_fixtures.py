"""Focused real-client witnesses for civilization observation failures."""
from __future__ import annotations

from pathlib import Path
from threading import Thread
from typing import Any, BinaryIO, Callable

from . import native_client
from .probe_steps import ProbeSteps


STORAGE_REPLY = "embedded_storage_reply_read"
# Reproduce the stdout framing in D123FinalPin server.log:5436644. Only the
# diagnostic prefix is supplied by the fixture; NBT always comes from the server.
PERF_FRAGMENT = b"tick outer ms: tick=141292 pre=0.02 run=1.91 journal=0.07 seal_send_generated=0.01 post=0.03"


class StorageReplyLog:
    """Relay real stdout, coalescing the live reply with an unterminated perf line."""

    def __init__(self, source: BinaryIO, destination: BinaryIO) -> None:
        self.target = b""
        self.reply = b""
        self.error: OSError | None = None
        self.thread = Thread(target=self._relay, args=(source, destination), daemon=True)
        self.thread.start()

    def _relay(self, source: BinaryIO, destination: BinaryIO) -> None:
        try:
            with source:
                for line in source:
                    if self.target and (offset := line.find(self.target)) >= 0:
                        self.reply = line[offset:]
                        if offset == 0:
                            line = PERF_FRAGMENT + line
                    destination.write(line)
        except OSError as error:
            self.error = error

    def arm(self, pos: tuple[int, int, int]) -> None:
        self.target = f"{pos[0]}, {pos[1]}, {pos[2]} has the following block data: ".encode()


def storage_reply(probe: ProbeSteps, detail: dict[str, Any], artifact: Path,
                  pos: tuple[int, int, int], relay: StorageReplyLog,
                  read_container: Callable[[tuple[int, int, int]], dict[str, int]]) -> None:
    """Compare the real console read with the same physical container's live menu."""
    witness = detail[STORAGE_REPLY] = {"position": pos, "menu_totals": detail["founding_stock_observed"]}
    witness["screenshot"] = native_client.capture(probe.client, artifact, STORAGE_REPLY)
    relay.arm(pos)
    try:
        witness["console_totals"] = read_container(pos)
    except TimeoutError as error:
        # Without a real reply on disk, this is an unrunnable fixture, not the old matcher bug.
        if relay.error or not relay.reply:
            raise RuntimeError(f"storage fixture did not relay a real reply for {pos}") from (relay.error or error)
        witness["error"] = str(error)
        witness["raw_reply"] = relay.reply.decode(errors="replace").strip()
        detail["verdicts"][STORAGE_REPLY] = False
        probe.check(STORAGE_REPLY, False)
    if not relay.reply or relay.error:
        raise RuntimeError(f"storage fixture did not relay a real reply for {pos}") from relay.error
    witness["raw_reply"] = relay.reply.decode(errors="replace").strip()
    probe.check("console_stock_matches_client_menu", witness["console_totals"] == witness["menu_totals"])
    detail["verdicts"][STORAGE_REPLY] = True
    probe.check(STORAGE_REPLY, True)
