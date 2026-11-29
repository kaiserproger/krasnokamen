# Battle scenario controls

Dismount and fallback respawn discriminate. The spectator roster now reaches
readiness, but the spectator row still lacks a valid red control. No product
code, verdict thresholds, or ledger status changed. All three rows remain open.

## Frozen inputs

`W=/run/media/kaiserroman/games/solaris-work`, `T=$W/wt/BattleScenarioFix`,
`D=$W/solaris/tools/dev`. Run IDs below name `$T/.analysis/validation/<run-id>/result.json`.
Raw console and pinning transcripts are in `$W/receipts/BattleScenarioFix/`.

- HEAD: `48faa3b0388bd4a0051aa21766c28d6bfb1d0070` (base Git tree
  `5a0d42605d3839da39e8690096ef69be6d67c1f4`). Frozen harness fixture Git tree:
  `ea5e2c6fbead30d4bb676f61c00241d5e951531e`. The receipt was written after the
  tests; its commit is not the tested HEAD. Do not submit these receipts as
  clean evidence on a later HEAD.
- On each control, exactly the named product patch was reversed over that
  fixture; reverse check, reverse, pin and forward restore all exited `0`.
  Dismount used `docs/bugs/fix-patches/BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT.patch`
  (`ec8536013f1f005328f5b9e4a629dd6934f1a6303f5b6e379ef21e881353ba28`).
  The other patches came from `0137ad88bbc386d22c0c942eb112974e118fea2a:docs/bugs/promotions/<ROW>.preimage.patch`:
  respawn `0cf17053a18f903a5e067a51671ebf4322e659e6a0b639c558d268ec5e6a48a8`,
  spectator `58f02bb7959a01a3a4ca24e750f090e138eee5e0e057c9210f0cbd0d2e66f29d`.
- All server pins are non-incremental, from `pin-release --no-incremental "$T"`,
  invoked through Main's `mem-run.sh -m 12G` (pin-release itself invokes its
  server Cargo build with the built-in 6 GiB cap). `KRASNOKAMEN_LEDGER_ROOT=$T`.

| Arm | Pin directory under `$W/pins/` (`krasnokamen`, `manifest.json`) | Harness working-state SHA-256 | Server binary SHA-256 |
|---|---|---|---|
| Candidate | `48faa3b0388b-acdce4de-server-x86_64-unknown-linux-gnu` | `1cd79419704f427c46bc74c43eee7ed60cf305563b474bd8ec92f835f7568434` | `c50a9b464356255eb270b8c6304563a21e9afad24cc8303c53ed3f8b454b2655` |
| Dismount reverse | `48faa3b0388b-3e836d26-server-x86_64-unknown-linux-gnu` | `27fea622a60cf597b2f3b3448b88e63f7848f3017a739964bced795155b5172c` | `f5d999a695bf404795d216a3283ede00796940e99492942c92f1def30ff5c218` |
| Respawn reverse | `48faa3b0388b-4a3201bf-server-x86_64-unknown-linux-gnu` | `0bb9a237ef620897ec50b066b0857c16bec9dff1c0de023fc506f8afa87df803` | `db38de8aeb6956220a265b446f706c4c628bd7582e745b96bcb5cd5cd6b6ffa3` |
| Spectator reverse | `48faa3b0388b-44a26291-server-x86_64-unknown-linux-gnu` | `28f385ecd4fbeafdcd7949b106f7849b0e0ab271a1dfd64e9d8b0d57e6371ac9` | `3c8ef9acb790d26eed40d8c617085b9cf17909542e4c4ca3ccde03b914548ec0` |

From `$T`, source `.wt-env` and `$W/receipts/D124/D124PackBattle/battle-env.sh`
with the arm's pin directory. Override `KRASNOKAMEN_BATTLE_WORLD` to
`$W/receipts/BattleYawLive/natural-site-935/world` (seed `935`, `native/state.redb`
SHA-256 `f98c2b3257e5c54a9f9d852bae6b4687c8422c9d4aa87a43e61770808d5835de`).
The stopped source was copied per run; nothing on it was edited. Unset
`WAYLAND_DISPLAY`, `MIMALLOC_SHOW_STATS` and `MIMALLOC_VERBOSE`. Audio was
isolated (`ALSOFT_DRIVERS=null`, `PIPEWIRE_REMOTE=/nonexistent`,
`PULSE_SERVER=unix:/nonexistent`). Invoke:

```sh
"$D/scene-slot.sh" "$D/mem-run.sh" -m 12G \
    python3 -m tools.harness run scenario "$scenario" --client native --windowed
```

The flags select the registered graphical harness route. PovRed and CamSpec
actually use private Xvfb with Horizon `--offscreen`; `krasnokamen-client` is
only the recorder. This is not interactive native-window or pixel proof. All
arms used the same Horizon client/ctl in `$W/receipts/HzBattlePrep/client-pin`,
resources in `$W/targets/hzbattleprep-hz/.local/horizon-client/26.3`, recorder
`$W/pins/c879f0ae38b7-client-x86_64-unknown-linux-gnu-incr/krasnokamen-client`, and
recorder data `$W/receipts/G2/host-kit/client-data`. `details.battle_inputs`
records the exact paths and binary SHA-256 values.

## Results

| Row | Candidate run and value | Patch-reversed run and value | Verdict |
|---|---|---|---|
| `BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT` | `20261129T134314-battle-live-dismounted-rider-walk-ufs7le33`, exit `0`, **2.776 blocks/s** | `20261129T135105-battle-live-dismounted-rider-walk-jhv_e74z`, exit `1`, **19.319 blocks/s** | Only `dismounted_rider_keeps_walk_speed` was false on reverse (limit `4.317 × 1.35` blocks/s). |
| `BATTLE-LIVE-RESPAWN-FAR-FROM-FIGHT` | `20261129T134216-battle-live-respawn-line-contact-l5the7z0`, exit `0`, nearest enemy **1.58 blocks** | `20261129T134823-battle-live-respawn-line-contact-uqsda12e`, exit `1`, nearest enemy **71.53 blocks** | `holder_sees_an_enemy_after_respawn` flipped at its unchanged 20-block bound. Contact, non-centre, and fall-distance assertions also went red on reverse. |
| `BATTLE-LIVE-SPECTATOR-LEFT-BEHIND` | `20261129T134528-battle-live-spectator-follows-respawn-2r3bt7g8`, exit `1`, **no camera gap** (`null`; CamSpec state had no camera entity) | `20261129T135444-battle-live-spectator-follows-respawn-dfr3lhfg`, exit `0`, **1.62 blocks** | Both arms staged a roster, reached Play, and respawned. Not a discriminating pair. |

### Dismounted rider

The old selector confused fall or charge velocity with a sweep. The new fixture
waits for the battle planner's opening flank condition (same-side foot within
24 blocks of its enemy), then selects a moving, untargeted, steady rider in a
mounted regiment and kills the observed horse UUID. The unmodified exposure
probe confirms the plan remained active **after** dismount on both arms. The
observer folds `EntityMotion` along with entity images: images alone had left
the rider's staged position unchanged even while the exposure probe saw him
walk. Both arms chose rider `1654`, mounted regiment `100`, elapsed battle tick
`369`, with horse horizontal speed `4.60` blocks/s. Each had ten intervals over
100 published ticks and 102 flank-exposure ticks. The exposure log independently
reported peak horizontal steps of `0.079` vs `1.765` blocks per tick. The verdict
uses the same position-difference speed and threshold as before.

### Respawn fallback

Normal first contact let both servers keep the holder in the same regiment.
This fixture freezes the opening, removes the holder's entire original line
(regiment `1`, all 100 members confirmed removed in the WAL), and moves the
outer file of regiment `2` and the holder to an authored blue melee opponent.
The two fighters stood `2.01535` blocks apart before death in both arms. No
production selector or scripted respawn is used: the holder's own Horizon
client sends the respawn, and a later server chat event fences the capture
from the ordinary initial spawn. Candidate took regiment `2`, file `35`
(`regiment_gone`, contact); the reversal chose regiment `2`, file `0` (centre).
Fall distances were `3.57` and `73.86` blocks, respectively. The result above
uses the client's post-respawn position and the WAL enemy witness, not the
server's rule string.

### Spectator blocker

The old failed wire recording never received exactly the 40 red archers,
roster indices 160–199. They were staged 120 blocks behind the field centre,
near the edge of an eight-chunk recorder view. The scenario now provisions a
12-chunk view and requires the runner's existing full-roster receipt before
placement. Both final arms received all 440 required UUIDs (442 observed,
including the two live players). Readiness no longer explains the red.

The exact row reversal removes two immediate `follow(...)` calls, but leaves
`spectator::tick` → `battle::live_players::follow_cameras` (introduced in
`baba07462`) running before state publication, including on frozen ticks.
The reversed run's log shows that path binding CamSpec after respawn, followed
by edge `Set Camera`, and the client measured the normal `1.62`-block gap. The
candidate's log also shows a rebind, then an edge `Set Camera` release/rebind
pair about 153 ms later; its after-respawn capture had no camera target although
both clients were at the respawn position. That is a different failure from
leaving the spectator at the dead body. An earlier 12-chunk candidate
(`20261129T133849-battle-live-spectator-follows-respawn-w8ha_i6j`, pin
`$W/pins/48faa3b0388b-584ee567-server-x86_64-unknown-linux-gnu/krasnokamen`,
working-state SHA-256 `c3971a1a077221601e16c4321270fdcc70882d6042fb795117ddd2451665d028`)
passed at `1.62` blocks. It is not the frozen pair above and cannot replace the
failed candidate. The current backend cannot disable the surviving native
rebind while keeping the initial camera binding. A valid historical control
must remove that redundant rebind as well, preserving initial placement and
unrelated respawn semantics. Racing `Set Camera`, stripping the initial bind,
or issuing a new `battle spectate` command would not prove the row.

## Earlier fixture diagnostics

`20261129T133340-battle-live-respawn-line-contact-z0n1gcsu` showed that a
3-block separation did not enter the live spear's reach; the run also sampled
the holder's ordinary spawn before the correction arrived.
`20261129T133619-battle-live-respawn-line-contact-4u2w8ci0` showed that the
retained target is staggered and not a contact prerequisite. The final
fixture verifies actual proximity instead. `20261129T133700-battle-live-dismounted-rider-walk-yl8ok116`
confirmed a live flank exposure but still ignored motion deltas, so its
`0.0` blocks/s result is not evidence. No failed final arm was retried for green.
