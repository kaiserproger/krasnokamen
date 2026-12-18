# Changing the Minecraft protocol

Read [ADR 0015](../decisions/0015-multiversion-protocol-translation.md) before
changing adjacent steps. Canonical 26.3 (777); support 26.1.2–26.3 (775–777).
Import all caches. Add steps without dropping releases. Never guess wire facts.

## Reference boundary

[C2](../../DECISIONS.md#content-and-protocol) allows official unobfuscated jar
metadata for protocol: registrations, class/field names and types, record order
and constants. Never translate source, copy algorithms or adopt internal names
as Rust identifiers. Put cross-references in comments (`ClientboundLoginPacket`
→ `packets::play::LoginPlay`). Keep jars, classes, dumps and captures in ignored
`.analysis/` or external receipts. Cite version, class and local `javap` capture
in codec comment or commit. Keep layout and test together (e.g. `UpdateEnabledFeatures`
in `crates/mc-protocol/src/packets/configuration.rs`).

[Render rules](real-client-gates.md#vanilla-render-oracle-native-visual-parity)
forbid copying code, numbers, geometry or UVs, even from `javap`. Author rigs
by eye from public visuals. Protocol metadata is not a rendering exception.

## Inspect local metadata

Use a locally obtained, unobfuscated client jar for the exact version being
investigated and a compatible JDK. The script requires the path to `java` in
`JAVA25`, and derives `javap` from the same directory:

```sh
JAVA25="$(command -v java)" tools/dump-vanilla-protocol.sh /path/to/client.jar
```

The script temporarily extracts classes, prints registrations and declared
fields, then deletes classes. IDs start at zero per state/direction. **Identify
the jar yourself:** the label is always 26.1.2. Save ignored `.analysis/protocol-dump.txt`
between runs; each overwrites it. Fields alone do not prove encoding. Compare
wire captures and class metadata:

```sh
javap -classpath /path/to/client.jar -p net.minecraft.network.protocol.game.GameProtocols
javap -classpath /path/to/client.jar -p net.minecraft.network.protocol.game.ClientboundLoginPacket
```

## Capture the wire

Start an offline server separately. `wire-probe` records clientbound frames
through Play using `mc_protocol::PROTOCOL_VERSION`. For exact endpoints,
`--scenario chunk-batch --protocol 775|776|777` completes after three validated
batches and ACKs.

```sh
mkdir -p .analysis/protocol
cargo run -p mc-test-harness --bin wire-probe -- \
  --addr 127.0.0.1:25565 --server-kind vanilla \
  --scenario spawn-burst --out .analysis/protocol/vanilla.capture
```

Repeat with `--server-kind krasnokamen` and separate output. `--play-seconds`
bounds each command-fenced window. Absence cannot establish an ID. See
[paired scenarios](../physics-oracles.md).

## Equippable item components

The 775, 776 and 777 `Equippable` stream layouts have the same field order:
slot, equip sound holder, optional asset ID, optional camera overlay, optional
entity holder set, five booleans (dispensable, swappable, damage on hurt,
equip on interact, can be sheared), then shearing sound holder. Slot IDs are
wire IDs, not enum ordinals. Adjacent translation maps registered sound and
entity IDs; inline sounds and named entity sets retain their identifiers.
Inspect `net.minecraft.world.item.equipment.Equippable`,
`net.minecraft.world.entity.EquipmentSlot`, and `net.minecraft.sounds.SoundEvent`
in each version's jar when changing this codec.

## Spectator camera

**Wire.** `ClientboundSetCamera` = one signed VarInt entity ID. `javap -p -c`
on official `GameProtocols` and `ClientboundSetCameraPacket` gives Play IDs
`0x5d`, `0x5d`, `0x5f` for 26.1.2, 26.2, 26.3. Count common registrations and
bundle delimiter. Translate canonical `0x5f` by name; unchanged body. Commands
and counts: `receipts/SpectateFix/metadata-<version>.txt`, `ids-<version>.txt`.

**Ordering.** Use entity world FIFO, never reliable: pair before binding,
self-camera before removal. On world frame or atomic chunk refusal skip that
viewer's remaining world frames for the publication even if capacity returns.
Consume skipped groups whole without ACK debt. Repair the suffix next publication.
Other viewers and reliable frames continue. Test actual client cameras too.

**Projection** (26.3 `javap`, `receipts/SpectateFix/{camera-transfer,entity-transfer,spectator-visibility}-26.3.txt`):

- `ServerPlayer.setCamera` changes worlds before binding. Target travel moves
  attached viewers then releases cameras. Explicit player teleport clears camera.
- `ServerPlayer.updateInvisibilityStatus` sets invisibility and removes effect
  particles; `Entity.setInvisible` uses shared bit 5 (`0x20`). Preserve potion
  state through mode changes. Roster alone is insufficient. `Player.isPickable`
  rejects spectators independently; no client workaround.
- `ServerPlayer.broadcastToPlayer`: ordinary viewers never track spectators;
  spectator viewers track only self-camera subjects. `ChunkMap$TrackedEntity.updatePlayer`
  also requires range and tracked chunk, unpairing on failure. `Player`,
  `Avatar` and `LivingEntity` inherit `Entity`'s true predicate. Edge rechecks
  when authoritative roster or camera changes, retaining ordered removal/re-pair
  debt. No name/side filters. Evidence: `receipts/HzBattlePrep/vanilla-26.3-{ServerPlayer,TrackedEntity,Entity}.txt`.

## Relative entity movement

The common 775–777 `VecDeltaCodec` rounds each endpoint to the nearest
1/4096 block (half ties toward positive infinity), then subtracts the two
integers. It does **not** floor or round the raw displacement. The edge retains
the last sent authoritative endpoint for movement thresholds and quantizes
only when encoding a relative move. Rotation-only packets leave that position
baseline unchanged; position-only packets leave rotation unchanged. Differences
outside signed-short range use the existing absolute position sync.

Local `javap -p -c` of `VecDeltaCodec`, `ServerEntity` and
`ClientPacketListener` in the official 26.1.2, 26.2 and 26.3 client jars
establishes the rounding, endpoint subtraction and baseline contract. The
consumer preserves a zero-delta axis, otherwise adds the short to its rounded
base and decodes at 1/4096; absolute sync replaces the base. Command lines,
jar hashes and output are retained outside Git at
`wt/EntityMoveDelta/.analysis/codex-logs/entity-move-delta/vanilla-<release>.txt`
under the work root.

The focused `plan::plan_tests::shared_moves_tests::relative_movement_*` tests
decode production shared movement frames and apply this consumer contract.
They cover closed trajectories, signed half-step boundaries, near-world-border
coordinates, unsent components, threshold accumulation and absolute sync.
These tests do not establish a graphical/native-client outcome or explain the
Spain villagers' low received positions; that causal claim remains unproved.

## Operator permission presentation

26.3 `PlayerList.placeNewPlayer`, `sendPlayerPermissionLevel`, its enum switch
and `ClientboundEntityEventPacket`: levels 0–4 map to signed-byte events 24–28
on the player's own i32 entity ID, not connection ID. Native reliable outbox
sends effective level after `Joined`, applied updates and authenticated unlock.
Use `Joined` identity to order pre-registration replay and op/deop without
another cache. Locked sessions emit zero without changing stored authority.
Command tree delivery is independent.

Evidence: `receipts/HzClientQA/REPORT.md`, `receipts/HzCompatA4/REPORT.md`.
Packet tests do not prove completion; Main must pin integrated code for independent QA.

## Nested command completion

The advertised `execute run` literal redirects to the existing permission-filtered
command root. Clients can traverse the same native and plugin argument schemas,
including registry-backed item and block arguments, without a copied subtree.
Execution parsing and server-side permission checks do not change. Other
`execute` forms retain their existing greedy argument description.

This does not add nested server-side `ask_server` dispatch, such as sound
suggestions inside `execute run playsound`. Graph codec and reachability tests
are not client acceptance: the original Horizon completion scenario must pass
on the exact candidate pin.

## Implement and test

Packet types and IDs are under `crates/mc-protocol/src/packets/`; shared codecs
and framing are in `codec.rs` and `frame.rs`. Translation and session handling
belong to `mc-edge`, not native gameplay authority. Add focused packet/codec
round-trip and malformed-input tests alongside the affected code, and exercise
both versions when translation changes. The relevant crate tests can be run with:

```sh
tools/dev/mem-run.sh -m 6G cargo test -p mc-protocol
```

Use the shared-machine runner described in [heavy commands](heavy-commands-and-memory.md)
and the [real-client gates](real-client-gates.md) for changed client-visible
behavior. Passing codec tests or a wire capture alone does not prove rendering,
gameplay, or real-client compatibility.

## Chunk batches and client-paced quota

Every nonempty publication's full chunk packets use `chunk_batch_start` (empty,
0x0c), then the chunks, then `chunk_batch_finished` (VarInt count, 0x0b).
The layouts and IDs are identical in 775/776/777 and traverse the normal adjacent
translation chain. Local metadata commands and wire receipts belong in
`receipts/ChunkBatchFix/` outside Git.

Per connection (26.3 `PlayerChunkSender`):

- Start rate 9, outstanding limit 1. Every ACK, even unsolicited, raises limit
  to 10, clamps requested rate to [0.01, 64] (NaN → 0.01), and resets quota to
  1 if no debt remains. No wire IDs: duplicates with debt look like oldest ACKs.
- Below limit add rate per publication, cap at max(1, rate). Retain 16 chunks
  per publication and world credit bounds. Reserve two framing slots. Recheck
  sizes after cache misses; allow one oversize chunk for progress.
- Under one lock recheck quota/limit and debit whole chunks only on atomic
  group admission. Dimension fences discard whole groups. Internal FIFO tickets
  refund only unacknowledged, unwritten groups once. Writer drains a taken
  group of shared buffers before later reliable resets. Unloads, light-only
  updates and other packets spend no quota.
- ACK completed batches. Shared raw test client ACKs once on receipt at 8
  chunks/tick; never ACK again. Native requests 4; vanilla/Loader adapt.

## Timed battle swings (26.3)

The core `EntityEvent::Swing` carries a hand, `SwingKind` and `duration_ticks`;
edge projects all three to the existing `ClientboundSwingAnimation` codec,
not its six-tick default. Ordinary settlement swings retain that default.
Battle packets start at windup, with full cycle durations 21/23/25 and contact
offsets 10/11/12 for sword/spear/mace. The native clip owner uses the exact
contact fraction, not a generic midpoint. Bow draw is 30 ticks in a 40-tick
clip (crossbow presentation 30/75); off-hand shield cover uses 10 ticks and
parried attacks emit type NONE for 12/18 ticks of stagger.

Metadata was inspected locally with `javap -p -c` against the 26.3 server jar:
`ClientboundSwingAnimationPacket` composes entity VAR_INT, `InteractionHand`
id mapper, then `world.item.component.SwingAnimation`; the latter composes
`SwingAnimationType` id mapper (NONE=0, WHACK=1, STAB=2) and duration VAR_INT.
No new packet ID or layout is introduced. The local command receipt is
`receipts/BvCombatActions/protocol-evidence.txt` in the work root, outside Git.
Adjacent 26.1.2/26.2 clients retain their existing generic-swing downgrade;
only 26.3 carries these timing/type semantics. NONE is omitted for 26.1.2/26.2
because their generic arm animation cannot represent a no-swing stagger.

The 26.3 `SwingCommand` and `ArgumentTypeInfos` registrations were inspected
with `javap` (`receipts/PortB4/REPORT.md` in the work root): `/swing` takes
optional targets, `mainhand`/`offhand`, animation (`none`, `whack`, `stab`;
default `whack`) and duration (default 6 ticks); 26.1.2 and 26.2 have no
animation or duration children. Its `minecraft:swing_animation` argument is
registry ID 60 and is translated to a Brigadier word for older clients that
lack that parser. Real-client G2 is separate from these wire tests.
