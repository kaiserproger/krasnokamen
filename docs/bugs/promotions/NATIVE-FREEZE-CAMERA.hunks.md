# NATIVE-FREEZE-CAMERA — client control map

Control: `client:7cb358659dfdde0c73232cc7a80894f8411b0f4b`. Restore: `client:e227649e20ad0e7097c3c9f353dd996eb1b2eaa5`.

`83994480`, `src/session.rs @@ -969,19 +974,29 @@` removed the early return before local ticks. Its parent supplies those three lines verbatim (the earlier standalone variant `96df6e4a` removed the same lines but is not an ancestor of the published client). The control restores just that early return before `client_tick += 1`. It keeps the split world clock and camera interpolation as existing API and behavior, including the independent `c6a56f1d` entity partial-tick change; the later refactor/telemetry and other RC5 hunks are unrelated. Tests stay untouched.

The named input scene observes the received teleport and captures a window frame before judging the frozen player's client-clock progress, then on restore retains the original wait, camera-coordinate, frame and F1 assertions. The full admin-command profile independently observes the ticking local clock while world time is frozen and stays a separate registered ref. A single named camera receipt cannot report that second scenario. The old classifier's no-verdict `:all` fallback must not be counted as passing admin; this row remains open pending genuine per-ref evidence and Main's multi-receipt ledger semantics.

Proving ref: `harness:entities:native-v2-input-camera` → `frozen_teleport_keeps_client_clock_live`.
