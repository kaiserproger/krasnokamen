# TEST-MATRIX-CONSOLE-FENCE-CHAT: forward-ported fix

The genuine pre-image is `ef67d139e^:tools/harness/backends/protocol_lifecycle.py`,
`ProtocolServer.command`. The changed minus-side lines are its `proc.stdin.write`
using `say` and `return marker in fresh, fresh`, with only indentation adjusted
for the shared `run_fenced_command` extraction. The UUID marker from `0a54b273d`
stays in both arms: it is unrelated to whether the server broadcasts a marker.
The patch removes the scoreboard-only matcher and truncation along with the
query when reversed; leaving that matcher would make the historical broadcast
command time out before the client assertion. The old raw feedback return is
again the active return. No client, fixture, or assertion is reversed.
The current `process=proc` wait argument is unchanged context in both arms;
the newer process-exit signal is unrelated to which console command is sent.

| `ef67d139e` non-test path (under `tools/harness/`) | Original hunk starts (old file) | Disposition |
| --- | --- | --- |
| `backends/protocol_lifecycle.py` | 369 | (c) Docstring rewritten by the extraction; does not affect the wire. |
| `backends/protocol_lifecycle.py` | 387 | The exact `say` → `scoreboard players list` replacement in `run_fenced_command`. |
| `backends/protocol_lifecycle.py` | 397 | The scoreboard output exclusion now happens at the exact match, so the control restores the historical marker recognition and raw reply rather than timing out. |
| `backends/native_matrix.py` | 11, 44, 115, 137, 162, 227, 477, 520, 595, 615 | (a) Native matrix health oracles and boundary accounting. |
| `backends/protocol_end_restart.py` | 0 | (a) End restart/observer probe. |
| `backends/protocol_matrix.py` | 20, 29, 195 | (a) End restart dispatch. |
| `java_matrix_client.py` | 81 | (a) Chat receipt projection and Java observations; the proof needs the existing chat recorder. |
| `matrix_domains/_items.py` | 54 | (a) Block ACK domain oracle. |
| `protocol_input_verbs.py` | 222, 234 | (a) Protocol ACK and bow input. |
| `protocol_matrix_client.py` | 268 | (a) Protocol observation surfacing. |
| `regressions.py` | 69, 106, 126, 175 | (a) Other gates and regression classification. |
| `wire.py` | 520, 565 | (a) Protocol ACK and received-packet decoding. |

The registered live scene's `matrix_console_fence_stays_out_of_player_chat`
assertion uses the lossless chat journal of a real Java client. The unique public
message sent later on the same console fences all earlier received chat. The
registered domain unit test is still required green in both arms: it exercises
synthetic reply filtering, not the server console producer.
