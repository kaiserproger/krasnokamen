# PLAYER-DRY-RESPAWN-SPRINT-STATE-MISMATCH — production-only control

The complete fix and its acceptance are in `e214a3e176f064c2ac7ae30c957baafd4c06812b`,
whose genuine Git parent is `e893778a987ce8ed5d0115c32e33dd23b92d0d41`.
The two production additions are byte-identical to the earlier private development
commit `0ddd9df3d8237902d79de947888dd5453c52b2fa`; that development commit is not an
ancestor of the assembled fix. Both have the same pre-fix product source.

Patch SHA-256: `449f8defa21d25b857281825fe4b83a5e2a32d01c069ed5453f0df5fcdf0f9e7`.

| Carried product hunk | What the reversal restores |
|---|---|
| `crates/mc-core/src/player.rs`, `PlayerState::respawn` | Remove the new `self.sprinting = false`; retain the old sprint intent exactly as the parent did. |
| `crates/mc-core/src/tick/players.rs`, `respawn_player` | Remove the new `update_player_swimming` call before effects; retain the parent's publication ordering. |

There is no invented a/-side, constructor adaptation, substitute guard or test
reversal. The common swimming helper already existed in the parent.

The Rust regression files remain unchanged on the control. The independent
acceptance backend, its router and its scenario catalogue entry also remain:
`tools/harness/backends/java_dry_respawn.py`, `client_probes.py`, and `scenarios.py`
are kept acceptance APIs (class b), not parts of the product-state fix. Removing
them would prevent the retained graphical regression and its Python epoch tests
from running. Their code and inputs are identical on the control and candidate.
`tools/harness/test_java_dry_respawn.py` is retained test-side source.

The graphical proving assertion is
`respawn_never_publishes_sprint_to_either_viewer` in
`harness:entities:java-dry-respawn-sprint`. It retains every post-reset metadata
packet, including a sprint-only first packet later corrected to zero. Actual
living dry actor and peer observations are separate acceptance checks; their
snapshot instants are not claimed to be simultaneous. Omitted metadata remains
unknown. The manual/immediate and cross-dimension Rust refs also assert the
first published image, not a later corrected frame. No canonical result is
claimed by this map before `ledger promote` completes.
