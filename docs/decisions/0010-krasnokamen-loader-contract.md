# ADR 0010 - One untrusted client-bundle contract across loaders

**Date:** 2026-07-23
**Status:** Accepted, staged implementation
**Current wire contract:** Loader wire **3** with artifact index schema **2**
(`crates/mc-loader/src/lib.rs`). The server plugin frontend is the Wasmtime
component contract `krasnokamen:plugin@0.9.0` (the Luau frontend is retired).
Neither runs guest code on the client.

## Problem

Blocks, items, screens, assets and interactions need shared security, version
and cache rules across Fabric, NeoForge and Forge. A server-supplied artifact
must not implicitly gain client access.

## Decision

Use one versioned JSON descriptor and ACK protocol across platforms.

1. Plugin discovery rejects startup unless each bundle has bounded plugin-local
   ID/version, canonical relative artifact path, exact lowercase SHA-256 and
   byte size, supported loaders and kinds, explicit matching permissions and a
   cache identity from plugin ID, bundle ID, version and SHA-256.
2. With no client content, send no Loader payload and require no mod. Otherwise
   send `krasnokamen:loader/manifest` (wire 3) in deterministic plugin order
   during Configuration.
3. Explicitly request missing identities. Serve only matching validated bytes.
   Each chunk carries identity, contiguous offset and final marker. Stage on
   the destination filesystem, verify size and SHA-256, publish atomically.
   Never accept partial or stale same-version content. Register only permissions
   granted for this server/content.
4. Before normal finish ACK require `krasnokamen:loader/ack` with matching
   protocol, supported platform, bounded Loader version, all required permissions
   and exact cache identities.

Java `loader-core` owns matching codec and validation. Adapters provide platform,
version, grants and cached identities via shared core, not manifest policy.
Sibling `krasnokamen-loader` owns Java/Gradle (`KRASNOKAMEN_LOADER_ROOT` selects
checkout). Core keeps server protocol and cross-repo scenarios. Production
core build requires neither Java nor Loader checkout.

## Current staged boundary

**Configuration.** All three adapters register manifest, request, artifact and
ACK via native 26.1.2 APIs. Before requesting or staging bounded chunks, shared
core checks normalized server address plus exact permissions. Prompt for unknown
decisions and persist atomically in Loader cache. Denial disconnects without
download or ACK. Allow two minutes for active exchange, otherwise ten seconds
pre-Play. Per-connection controller/generation prevents inactive answers being
saved or stale artifacts reaching new staging.

After exact cache verification require closed `krasnokamen-client.json` as
first ZIP entry. Accept owner-namespaced views, items, blocks, sounds and declared
assets only. Reject unknown fields/entries and denied, unsupported or unverified
content. Verify asset size and SHA-256. Bound and publish one immutable registry
before ACK, retain into Play and clear on disconnect, including before vanilla.

**Views.** Bind exact ACK to the same Play session. For typed view open/present/close
via `ScriptBoundary`, native checks plugin, original session, activated `views`
and `present_views`. Server assigns instance and revision to `open_view` on
`krasnokamen:loader/view`. Require both live on updates/actions. Adapters bind
queued client work to the originating connection and drop superseded work.
Validate session, owner, revision, action and fields before replay classification.
Action sequences start at one and increase per revision. Never redeliver older
or duplicate events. CAS presentation advances revision and resets both ends.

Add native `krasnokamen-settlements` only when a plugin already requires a
manifest. After normal checks `krasnokamen-settlements:overview` opens the
same native dialog as `/settlement menu`, not a second UI. No extra Loader
requirement for vanilla/native sessions.

**Placement.** Bind `world_marker` IDs to bounded same-bundle `world_previews`.
Reject undeclared references. Render verified quarter-turn schematics and
labels only, never editable worlds or client blueprints. Native selection binds
opened view, player and action; present the returned token with matching
rotation. Require live view/revision, token, session, range and declared action;
reject superseded selections. Check all four authored palisade-gate rotations
against catalog and staged placements. Prepare includes expected blueprint
SHA-256; storage rejects drift as `stale-revision` before reservation.

**Presentation.** `loader-platform-common` owns one modal and multi-owner HUDs;
adapters supply payload/HUD hooks. Caption comes from activated declaration,
initial model from Open. HUD update/close targets one instance, never a modal.
Widgetless HUDs render nothing and may only bind declared input. Activation
and logout drop views, held bindings and action sinks.

**Assets.** Mount verified `assets/<namespace>/<path>` in one in-memory pack.
Fabric needs a narrow source-insertion accessor; NeoForge/Forge use public
hooks. ACK only after Minecraft reload returns exact bytes. Only the originating
Configuration connection's close may unmount its pack, never a newer one.

The sound slice adds at most 64 owner-namespaced `sounds` definitions (`id`)
under `play_sounds`. Each resolves only a same-bundle hash-verified mono
`assets/<owner>/sounds/<path>.ogg` asset. Shared preflight consumes the
entire mono Vorbis clip before acknowledgement, refusing over 256 KiB encoded,
over two decoded seconds (192 KiB maximum) or a sample rate outside 8–48 kHz.
The same pack generates `sounds.json` and rejects resource collisions. No
Java/native plugin code or frozen sound-event registry mutation is involved.

`play_client_sound` and `stop_client_sound` share one admitted command and
`krasnokamen:loader/sound` Play channel, with Loader protocol 3. Server ownership,
permission and live-session checks precede ordered publication; adapters capture
the source connection before scheduling and reject stale work. Shared playback
resolves only activated definitions, uses native one-shot sound instances,
master volume, bounded pitch and optional fixed-position linear attenuation.
The client starts at most eight distinct owner sounds per game tick and one
instance of each sound at a time; a repeat within that tick is ignored, while
a later repeat replaces the prior instance. Explicit stop and origin-guarded
disconnect clear the active sounds. No loops, moving sources or playback
completion callbacks are introduced. The settlements component plays its
verified short construction sound only after the server commits a portion
with placed blocks; a refused or paused operation produces no sound.

Input belongs to the same view/action contract, not a separate interaction
payload. A schema-2 overlay may declare up to eight `input_bindings` using
canonical native keyboard names and declared press/release actions. It may also
declare an additive `view_request_bindings` array of `{key, view}` pairs. Each
pair uses the same key bound and namespace, and `view` must name a screen in
that verified bundle. A key edge sends
`{"protocol":3,"message":"view_request","request_kind":"<view>"}` on
`krasnokamen:loader/view_action`; the server decodes it only for that negotiated
Loader connection, resolves the screen's declared owner, and emits one targeted
`loader.view_request` event. The core-owned settlements binding is
`key.keyboard.c` → `krasnokamen-settlements:overview`.

Admission requires `views`/`view_actions` content and
`present_views`/`send_view_actions` permissions. Each reported action edge
carries its instance, revision and revision-local sequence; the native owner
admits only actions enabled in the current model, suppresses replayed edges and
routes accepted ones to that plugin's `loader.view_action` event on the
original session. Shared `KeyboardHandler.keyPress` HEAD/RETURN hooks observe
gameplay input without cancelling vanilla handling. Autorepeat is not an edge;
presses must retain gameplay focus before and after vanilla handling. A
keyboard key remapped to vanilla attack or use keeps the vanilla action but
suppresses the Loader press, so a single edge never issues two gameplay
intents. Declared F2/F11 may report edges while vanilla still takes screenshots
or toggles fullscreen. Screen changes, overlays and the primary window's focus
callback release held bindings once; there is no per-tick focus polling. Shared
state is connection-scoped, and disconnect or content remount drops it rather
than replaying it into another session. Fixed bindings do not add rebinding UI,
chords, mouse/gamepad or client guest execution.

The shared mixin declares `JAVA_21` compatibility because Forge's bundled
Mixin 0.8.7 does not recognize `JAVA_25` (Minecraft still runs on Java 25); the
Forge development run, which loads class directories, supplies `--mixin.config`.

Client fields and input remain untrusted; no server physical-key authority
table is introduced. Plugins own mechanic state, while native view/session
owners enforce delivery and cleanup. MCP named-key batches are validated on
the client thread before any input mutation; press and respawn release through
`finally` after execution begins.

**Items.** Up to 128 owner-namespaced declarations, each with known vanilla
base and model derived from its ID. Require `items`, `register_items` and
verified `assets/<namespace>/items/<path>.json`. After reload, all three
adapters render same-bundle items with a local 26.1.2 `ItemStack`, `ITEM_MODEL`,
`CUSTOM_NAME` and standard widget. No registry mutation or generic player use.

Guest-backed items instead contribute bounded facts and an optional single-
ingredient recipe at configure. Require matching verified owner declaration
and `register_items`; reject invalid definitions or changed/removed world
catalogs. Persist owner via `minecraft:item_model`. Native stack, recipe,
equipment, combat and wear use registered facts, not the vanilla wire carrier.

**Block presentation stage.** The negotiated mapping below describes this
stage only. Do not combine it with the server-owned carrier contract in
[ADR 0018](0018-in-game-computer.md#monitor-block-carrier-backed-custom-block),
which rejects non-empty `carrier_block_state_ids`.

- Up to eight owner-namespaced blocks, bounded names and owner models. Require
  `blocks`, `register_blocks` and verified `assets/<namespace>/models/<path>.json`.
  Pre-register `krasnokamen_loader:loader_block` through `krasnokamen_loader:loader_block_7`
  on every platform before freeze. After pack mount, map sorted owner IDs by
  index to blockstate and item definitions. Screens render the standard block
  item without vanilla substitution or late mutation.
- Client ACK maps owner IDs to runtime default-state IDs. Server independently
  reads verified artifacts and requires exact identities and distinct usable
  states. Scope mapping to that connection. Before world open register full,
  opaque, non-emitting canonical states after vanilla in block/light tables.
  Persist owner names only. Project updates and palettes to acknowledged IDs;
  bypass cross-session frame cache.
- `grant-loader-block-item(request, session, block, count)` requires exact owner
  and current acknowledged Play session. Store canonical `minecraft:paper`,
  verified name and deterministic `minecraft:item_model = krasnokamen_loader:loader_block[_N]`.
  Use inventory transaction gate, persist before publication, reject full
  inventory unchanged and target `loader-item-grant-result` with actual outcome.
- `UseItemOn` requires live ACK and nonempty paper with one exact bounded
  carrier component. Resolve canonical state. Under player persistence lock
  recheck expected hand, mode, loaded target and mutation tokens. Commit
  conditional world edit, persist one consumed item, then publish block and
  inventory. Any mismatch or refusal leaves both unchanged.
- Survival breaking replaces root loot only on exact live projection match.
  Drop the same named paper/model via normal item entity lifetime, publication,
  `Item` compound persistence, partial claims and authoritative pickup credit.

## Consequences

One schema keeps vanilla play available without client content. Rich servers
fail closed; neither display versions nor platform-specific transport and
registration may weaken trust checks or substitute vanilla blocks/menus.
