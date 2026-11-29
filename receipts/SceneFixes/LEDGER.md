# SceneFixes

## NATIVE-FREEZE-CAMERA — open, experimental fixture does not discriminate

The uncommitted camera fixture spectates a teleported invisible armor stand across an
obsidian occluder and samples a magenta wall. It is not a completed regression.
Both runs used core worktree `1ea3ef3065af77687a3e684bdd0d66cbee556bfd`, the same
uncommitted fixture, and server pin `d3b459f55210-044551f7`:

- Fixed client `629c9c6c`: `20261129T043426-native-v2-input-camera-5hlp71r8`, failed `frozen_captured_camera_tracks_teleport`; camera x 194.50199997, magenta count 0.
- Control client `9681a82f`: `20261129T043459-native-v2-input-camera-l1x11klj`, failed the same assertion; camera x 194.5, magenta count 0.

The fixed capture visibly contains the purple wall, so the experimental RGB
threshold is also wrong. More importantly, the two poses do not meaningfully
differ. In client `9681a82f:src/entities.rs`, `Entity::presented_transform`
omits the partial-tick term when `physical.frozen` is true. Thus a frozen
spectated armor stand may not exercise the changed `presentation_partial` at
all; a discriminating actor/drive must be established before adjusting the
pixel oracle. Earlier fixed experiments `20261129T043205-native-v2-input-camera-llj1wm8d`,
`20261129T043250-native-v2-input-camera-_16u6zos`, and
`20261129T043333-native-v2-input-camera-njxzi7v9` also failed the same assertion
on different experimental fixture versions. The original previous-worker
control `20261128T195618-native-v2-input-camera-79__pfg3` is not a valid pair.

The camera scene patch was removed. A different observation is needed.

## CLIENT-MOUNTED-SCAN-REFUSES-BESIDE-UNHELD-CHUNK — red/green scene pair

The 40-tick drive now precedes the scan/refusal gate, and the gate and existing
`mount_beside_refused_column_not_blocked` assertion read the actual top-level
`movement_blocked` observation. The earlier nested `player.movement_blocked`
read always returned null; transcript
`20261129T043649-native-v2-mount-beside-refused-column-szyxxgzm` recorded the
top-level `unloaded_boat_water` while the old gate timed out.

- Control client `a4b1635a`: `20261129T043818-native-v2-mount-beside-refused-column-1d99oox9`,
  failed at `mount_beside_refused_column_not_blocked`.
- Restore client `8b6728e1`: `20261129T043958-native-v2-mount-beside-refused-column-00d936a1`,
  passed the entire scene.

Both used server pin `d3b459f55210-044551f7` and the same worktree state; the
candidate worktree still needs its own registered server pin before promotion.

## NATIVE-REPLACEMENT-INPUT-CLEARED — red/green scene pair

After B holds forward, F1 executes an ordinary UI intent without changing the
screen; the existing `replacement_input_retained` check runs after that sync.

- Control client `365939accb`: `20261129T044155-native-v2-lease-navigation-vkdmlji6`,
  failed at `replacement_input_retained`.
- Restore client `2635fc2ac5`: `20261129T044412-native-v2-lease-navigation-nquaw12q`,
  passed the entire scene.

Both used server pin `d3b459f55210-044551f7` and the same scene diff. The
candidate needs its own registered server pin before promotion.

## NATIVE-CANCELLED-OWNER-REVOKES-NEW-WRITER — still open

An experimental cancellation thread waited for A's controller to become
inactive and then admitted B before explicitly joining A. Control client
`208e4725`, run `20261129T044915-native-v2-lease-navigation-5x4o020t`, passed
the scene; the added observation
`replacement_admitted_while_old_request_pending` was **false**. The
experimental change was removed. The transport's cancellation notification
invalidates the old lease, but there is no harness-controlled barrier between
the owner reply and the old request's error-driven revoke. Admitting B while
that revoke is pending still needs a deterministic synchronization seam, not a
passing race or a weakened assertion.

## MODEL-OPUS-16 — still open

The historical pre-fix census already reports `received_baby: true` and
`cached_rig: minecraft:happy_ghast_baby#main` (run
`20261123T160950-native-entity-visuals-6fvqqr9c`). Rotating that ghast 180
degrees did not expose the pink pixels: in the existing ROI both experimental
captures measured zero. Control `35df28a0`, run
`20261129T044723-native-entity-visuals-c6hsb5lh`, failed earlier at
`vindicator_arms_not_teal`, not at this row's assertion; fixed `ee258651`, run
`20261129T044759-native-entity-visuals-b7ztimz7`, passed. The rotation was
removed. A fixture that exposes the pink layer and a control that reaches the
ghast assertion without unrelated pre-fix vindicator failure remain necessary.
