"""Observe the matrix console fence on the receiving Java client."""
from __future__ import annotations

import secrets
import subprocess
from pathlib import Path
from typing import Any

from .probe_steps import ProbeSteps
from .protocol_lifecycle import run_fenced_command


def check(probe: ProbeSteps, server: subprocess.Popen[Any], log_path: Path) -> None:
    probe.report["console_query_reply"] = run_fenced_command(
        server, log_path, probe.remaining(), "time query daytime")
    sentinel = "matrix-console-visible-" + secrets.token_hex(8)
    run_fenced_command(server, log_path, probe.remaining(), "say " + sentinel)

    def chat(state: dict[str, Any]) -> list[str]:
        journal = state.get("received_system_chat")
        dropped = state.get("dropped_system_chat")
        if (type(dropped) is not int or dropped != 0 or not isinstance(journal, list)
                or not all(isinstance(message, str) for message in journal)):
            raise RuntimeError("the Java client did not expose a lossless system-chat journal")
        return journal

    # The sentinel came through the same server console after the first fence.
    # Its reception fences earlier chat packets without a delay or a negative wait.
    state = probe.wait(lambda state: any(sentinel in message for message in chat(state)),
                       "public_console_chat_received", record=False)
    messages = chat(state)
    end = next(i for i, message in enumerate(messages) if sentinel in message)
    probe.report["ordered_system_chat"] = messages[:end + 1]
    probe.check("matrix_console_fence_stays_out_of_player_chat",
                not any("MatrixConsoleFence" in message for message in messages[:end]))
