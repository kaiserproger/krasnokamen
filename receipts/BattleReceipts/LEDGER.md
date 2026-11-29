# Battle row real-client evidence

All four rows remain open. This lane did not change product code, ledger rows,
scene assertions, or fixtures. The starting commit is
`ba7e82e635b918835869243672f41f37ada507c1` (Git tree
`29cfe24563101df30bca0adf8274013b2f106caa`). The harness-only decoder migration
is its own commit, `9b9ade2a64f47006d31ff9a41be120f1324d6099`. Receipts bind to
that run's HEAD and working-state hash, not to the later evidence commit.

## Inputs and invocation

In the commands below `W=/run/media/kaiserroman/games/solaris-work`,
`T=$W/wt/BattleReceipts`, and `D=$W/solaris/tools/dev`. Result paths are
`$T/.analysis/validation/<run-id>/result.json`; each run ID below names that
exact path. Shell transcripts live under `$W/receipts/BattleReceipts`.

Each arm used `pin-release --no-incremental "$T"` (battle runner rejects
incremental server pins), with `KRASNOKAMEN_LEDGER_ROOT=$T`. The pinned
`krasnokamen` path was set as `KRASNOKAMEN_SERVER_BINARY` per arm. From `$T`:

```sh
"$D/scene-slot.sh" "$D/mem-run.sh" -m 12G \
    python3 -m tools.harness run scenario "$scenario" --client native --windowed
```

The registered battle backend accepts those flags but launches **Horizon
`--offscreen` under private Xvfb** for the holder and spectator. The native
Krasnokamen client binary is the recorder, not an interactive native window;
these are the registered real-client scenes, not native-window or pixel proof.
Both arms used the same stopped world copied by the battle runner, client pins,
resources and env (from `receipts/D124/D124PackBattle/battle-env.sh`, overriding
the world path below). The world `native/state.redb` SHA-256 was
`f98c2b3257e5c54a9f9d852bae6b4687c8422c9d4aa87a43e61770808d5835de`.

| Variable | Value |
|---|---|
| `KRASNOKAMEN_BATTLE_WORLD` | `$W/receipts/BattleYawLive/natural-site-935/world` |
| `KRASNOKAMEN_BATTLE_WORLD_SEED` | `935` |
| `KRASNOKAMEN_BATTLE_RECORDER_DATA` | `$W/receipts/G2/host-kit/client-data` |
| `KRASNOKAMEN_CLIENT_BINARY` | `$W/pins/c879f0ae38b7-client-x86_64-unknown-linux-gnu-incr/krasnokamen-client` |
| `KRASNOKAMEN_BATTLE_HORIZON_CLIENT` | `$W/receipts/HzBattlePrep/client-pin/horizon-client` |
| `KRASNOKAMEN_BATTLE_HORIZON_CTL` | `$W/receipts/HzBattlePrep/client-pin/horizon-ctl` |
| `KRASNOKAMEN_BATTLE_HORIZON_RESOURCES` | `$W/targets/hzbattleprep-hz/.local/horizon-client/26.3` |
| `ALSOFT_DRIVERS`, `PIPEWIRE_REMOTE`, `PULSE_SERVER` | `null`, `/nonexistent`, `unix:/nonexistent` |

Sourced `$T/.wt-env` for the per-worktree XDG homes; `WAYLAND_DISPLAY`,
`MIMALLOC_SHOW_STATS`, and `MIMALLOC_VERBOSE` were unset. `result.json` records
binary hashes in `details.battle_inputs`; the vanilla cache is `$T/data/vanilla`.

## Before the harness repair

All three runs below were on clean `ba7e82e635b918835869243672f41f37ada507c1`,
working-state SHA-256 `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`.
Server: `$W/pins/ba7e82e635b9-server-x86_64-unknown-linux-gnu/krasnokamen`,
SHA-256 `65da142a8f2f524a59975a6b50e7f1b121285e344836cadb0ab9f17520616291`.

| Run ID | Exit | Observed result |
|---|---:|---|
| `20261129T112212-battle-live-dismounted-rider-walk-_jdplay9` | 0 | PASS. Horse killed, nine speed samples over 109 ticks, maximum `0.0` blocks/s. |
| `20261129T112359-battle-live-respawn-line-contact-svb_rm83` | 1 | Both clients reached Play and the holder respawned. The WAL witness raised `'module' object is not callable` before `holder_sees_an_enemy_after_respawn` or the verdict. |
| `20261129T112526-battle-live-spectator-follows-respawn-0vf9wzqb` | 1 | Both clients reached Play and the camera-gap assertion was true (`1.62` blocks), then the same WAL witness error aborted before the verdict. Captured `battle-live/run/CamSpec/after-respawn.png`; the frame alone does not demonstrate follow. |

`battle_live.py` was calling `battle_recovery.wal_frame(name, bytes)` as a
function even though that name now refers to the shared format-3 module. The
repair reads the same archived files and processes the decoded `Frame.payload`
with the same dimension filter, battle fold, distance computation, and verdict.
It checks file-name span and frame integrity as other battle readers do and
skips a torn frame, not an unsupported format.

Repair proof: the same `battle-live-respawn-line-contact` scene went from
the module error in `20261129T112359-battle-live-respawn-line-contact-svb_rm83`
to a complete PASS in `20261129T113312-battle-live-respawn-line-contact-o4wk4e7o`:
552 folded images, nearest enemy `11.17` blocks (limit `20`), all assertions
true. The after run is on clean `9b9ade2a64f47006d31ff9a41be120f1324d6099`, Git
tree `066ed1c6710993acd5b5f3fdbcb85ae479de480b`. Separately, replaying the old
failed run's archive with the corrected witness (using the old console
respawn position only for the diagnostic) folded 571 images with holder
`PovRed` and an enemy distance of `10.01` (`decoder-archive-replay.log`).

The corrected candidate server is
`$W/pins/9b9ade2a64f4-server-x86_64-unknown-linux-gnu/krasnokamen`
(SHA-256 `794008d578126012473fd3c6a27c0759b22ac1bcc1a3e734e3028085796ed62d`).
Its working-state SHA-256 is the same clean-tree value above; its HEAD differs.
Each control used the same corrected HEAD with only that row's patch reversed.
The patch stayed reversed through pinning and the scene, then was applied
forward. The pin registrations, pin manifests, and full validation directories
are retained. To use a receipt with ledger tooling, reproduce its exact clean
candidate HEAD and use this lane's pin registry (`KRASNOKAMEN_LEDGER_ROOT=$T`).

## Patch provenance and scene scope

| Open row | Registered scene / proving assertion | Exact patch source |
|---|---|---|
| `BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT` | `battle-dismount:battle-live-dismounted-rider-walk`: `dismounted_rider_keeps_walk_speed` | `docs/bugs/fix-patches/BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT.patch`, `ec8536013f1f005328f5b9e4a629dd6934f1a6303f5b6e379ef21e881353ba28` |
| `BATTLE-FOOT-STEERING-REVERSALS` | **No registered scene for the broad row.** Cargo proving ref `battle::tests::held_foot_soldier_does_not_undo_each_terrain_step`; the live held-slot scene belongs to the independently fixed `BATTLE-FOOT-HELD-SLOT-REVERSES-ITS-STEP`. | Exact `57ba9b854c29ccaf396da3bebedcb26a1241f0f1c4746ccfbd3c3376c3fcaf27` is `$W/receipts/D145Gameplay/BATTLE-FOOT-STEERING-REVERSALS/product-only.patch`, not in current `docs/bugs/fix-patches/`. It is the narrow held-slot patch, and its raw reverse check on the starting tree failed at `ground.rs:584`. No arms run. |
| `BATTLE-LIVE-RESPAWN-FAR-FROM-FIGHT` | `battle-live:battle-live-respawn-line-contact`: backend symptom `holder_sees_an_enemy_after_respawn` (no ledger `proving_assertions` override); `contact=true` is not symptom proof. | `0137ad88bbc386d22c0c942eb112974e118fea2a:docs/bugs/promotions/BATTLE-LIVE-RESPAWN-FAR-FROM-FIGHT.preimage.patch`, `0cf17053a18f903a5e067a51671ebf4322e659e6a0b639c558d268ec5e6a48a8` |
| `BATTLE-LIVE-SPECTATOR-LEFT-BEHIND` | `battle-live:battle-live-spectator-follows-respawn`: `spectator_camera_followed_the_respawn` | `0137ad88bbc386d22c0c942eb112974e118fea2a:docs/bugs/promotions/BATTLE-LIVE-SPECTATOR-LEFT-BEHIND.preimage.patch`, `58f02bb7959a01a3a4ca24e750f090e138eee5e0e057c9210f0cbd0d2e66f29d` |

The two live patches are absent under `docs/bugs/fix-patches/` at the starting
HEAD. Their historical blobs match the row hashes exactly and pass
`git apply --reverse --check`; the differently hashed three-call-site spectator
proposal was not substituted. The recorded spectator patch leaves the per-tick
`follow_cameras` path intact, as the row warns.

## Candidate scene outcomes on the corrected tree

| Row | Run ID | Exit | Exact outcome |
|---|---|---:|---|
| Dismounted rider | `20261129T114420-battle-live-dismounted-rider-walk-zm1bkekc` | 0 | PASS: horse `9.67` blocks/s before kill; rider max `0.0` blocks/s over nine speed intervals, 106 published ticks; all three assertions true. |
| Foot steering reversals | — | — | No scene registered for this row; no candidate or control run. |
| Respawn distance | `20261129T113312-battle-live-respawn-line-contact-o4wk4e7o` | 0 | PASS: `holder_sees_an_enemy_after_respawn=true` (`11.17` blocks); fall distance `33.42` blocks (limit `40`). |
| Spectator follow | `20261129T113409-battle-live-spectator-follows-respawn-vh7k876h` | 1 | Pre-assertion setup timeout after `610.9` s. PovRed and CamSpec were online and the recorder reached Play (`take.ready`), but `roster.ready` never arrived after `battle roster`. The runner never issued live placement or `battle start`; the harness timed out waiting for the spectator placement line. No camera assertion was evaluated. |

## Reversed arms and disposition

Each reverse run recorded the corrected HEAD with `dirty=true`; below,
the control hash is the exact recorded working-state SHA-256. The candidate
pin and run IDs above apply to these rows (except foot steering, which did not
run). On every completed reversal the forward restore exited `0`.

| Row | Reversed pin (`$W/pins/…/krasnokamen`) | Control hash | Control run ID | Exit and disposition |
|---|---|---|---|---|
| Dismounted rider | `9b9ade2a64f4-079e131a-server-x86_64-unknown-linux-gnu` | `079e131ab3cfa23e32e05772cedf5ad0ab45cdf31ea44dd6ad87ac1326abd61b` | `20261129T120042-battle-live-dismounted-rider-walk-xnrm7pmv` | `0`, **green/green**: the horse was killed and the witness passed at `0.0` blocks/s in both arms (control: eight speed intervals, 101 ticks). The scene selects by horse speed and does not require an active sweep plan for the rider. |
| Foot steering reversals | — | — | — | **No scene.** The separate held-slot row's receipt does not cover the broad row. |
| Respawn distance | `9b9ade2a64f4-b7762d22-server-x86_64-unknown-linux-gnu` | `b7762d22e326eac11926e009cdb23ebd5ebb377dfeae7324398cd3cb818eb721` | `20261129T115101-battle-live-respawn-line-contact-h9d2b5oc` | `0`, **green/green**: enemy assertion true (`10.17` blocks vs `11.17` candidate); both picked regiment 1, file 35, `contact=true`. The registered scene did not distinguish the fallback from the on-contact path. |
| Spectator follow | `9b9ade2a64f4-1abc6b75-server-x86_64-unknown-linux-gnu` | `1abc6b750105daa4b384a0a57424cb41156f5f8292ddf0febd68bb5c1dbf782b` | `20261129T115633-battle-live-spectator-follows-respawn-vezvnrxm` | `0`, **non-discriminating**: candidate stopped at the readiness step above; the control actually reached the verdict and passed `spectator_camera_followed_the_respawn` at `1.62` blocks. The reversal leaves the per-tick rebind in place. |

Control server SHA-256: dismount
`b234c888b9b3cb5ba88117de70b74f5ef616887acc5a2134ea440f8b826670f4`;
respawn
`4b35d776043a7d840acc3e5d69aab04023678b8cf3fdce4e3e2b52a07ea470f8`;
spectator
`363473e16f68c6cb4dc579f0ceb24fe7e5e1dead02f25366dff81fa8e75bc146`.

No row has a discriminating pair. There were no reruns for a green result
on the corrected tree. The initial incremental pin and the pre-repair
dismount-control build were cancelled before producing a scene receipt when
the non-incremental requirement and the decoder repair superseded them,
respectively. The latter reversal restored cleanly.
