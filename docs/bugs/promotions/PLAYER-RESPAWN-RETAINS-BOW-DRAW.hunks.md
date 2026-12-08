# PLAYER-RESPAWN-RETAINS-BOW-DRAW control

The original 26.3 field server was `6488b9bba138` / binary `32715cb08d01…`. On the saved grave course, its Horizon peer drew the recovered bow even though the Java actor had released use at the death screen and had not drawn again. The live peer received living metadata bit 0 set after the original stack was recovered; the actor did not send another `UseItem`. The local view was undrawn. The published `c3076bbab802` / `131b7ad434f8…` clears the bit and shows the same idle bow in both views. See `receipts/D83HeldActions/reported-6488.nuPEwRB9/grave` and `receipts/D83HeldActions/published-restore.HEUNuDAl`.

The already-landed use-state fix is `1b25a9ae4ee5a3f92e38b638c514eca4e01b5992`. Its parent is the pre-image. Only the two paths that can clear the leaked bit are tested by this control:

| Original hunk (`git show -U0`) | Current equivalent / disposition |
|---|---|
| `projectiles/weapons.rs` `@@ -225,2 +225,2` | Restore the original `slot_of(actor)` lookup at `use_flags`. The dead row is still present but that historical lookup cannot address it. Keep the helper's existing mask parameter and all callers. |
| `tick/players.rs` `@@ -671,0 +775,64` | Remove only the added tail of `sync_player_active_hand` after the ordinary active-hand case. If dead-row clearing fails, the current live-tick fallback sees no `PlayerState` use, no projectile charge and a stale bit, then clears it immediately for this ordinary bow. The historical tree had no such fallback. Keep active-hand publication, other movement state, and respawn incarnation. |

No made-up pre-image or injected use state is involved. The line restored in `weapons.rs` is byte-for-byte from `1b25a9ae4^:crates/mc-core/src/projectiles/weapons.rs`. The other hunk deletes additions; its retained prefix and braces preserve the current helper's callers and shield/food start publication. This deliberately does not restore the historical corpse-pose bug or change the windows for grave/retained inventory custody.

Omissions from the mixed historical commit:

- `weapons.rs` `@@ -231`, `-233`, `-447`, `-523`, `-532`, `-545`, `-841`, `-908`, `-917`, `-937`: retained mask dispatch/call shape (b) and independent hand, release, crossbow and spin behaviour (a). `@@ -526` and `tick/damage.rs` `@@ -775` retain death-time runtime charge cancellation, spin and custom defense cleanup (a, b). With the historical live-only lookup those calls cannot remove the dead entity's advertised bit; the test therefore proves the metadata leak rather than removing an independent charge guard.
- `tick/players.rs` `@@ -5`, `-13`, `-17`, `-456`, `-632`, `-701` and the movement/spawn/active-hand portions of `@@ -671` and `-750`: flight, swimming, respawn incarnation and normal active-hand publication (a). The original source at `-671` is also the parent with no idle clear to run on respawn.
- `boundary.rs`, `core/recovery.rs`, `dimensions_travel.rs`, `player.rs`, `player_reservations.rs`, `tick/input/interact.rs`, `mc-edge` decoder/plan files, and `mc-protocol` packet files: movement, retained inventory, HUD, normal item use, and peer respawn incarnation are separate behaviour (a). The rest of the original commit is tests and is not reversed.

The registered graphical assertion is `recovered_bow_is_not_drawn_on_peer` in `java-bow-death`. Its prerequisites require an accepted physical draw, death, local health recovery, the original damaged bow and arrows and no second request, plus actual peer metadata. The separate Rust ref `tick_tests::player_use_metadata_tests::dying_with_a_drawn_bow_clears_charge_and_published_hand` reaches the real death commit and asserts the living metadata bit cleared, without relying on the appearance of a corpse pose.
