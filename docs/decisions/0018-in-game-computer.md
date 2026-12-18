# ADR 0018: opt-in in-game computer

Status: accepted design; draft implementation. Screen sharing passed the real-client gate `screens-voice-qa` on 2026-11-26; the text terminal has no real-client gate.

## Decision and alternatives

Keep native authority. An ordinary **iron block** uses vanilla placement,
breaking and persistence. When enabled, Fabric right-click opens a terminal.
Edge checks authenticated operator, dimension, loaded carrier and reach from
published native state. No custom registry, inventory alias or second store.
When disabled, iron behaves normally.

Use an opt-in `krasnokamen:computer` Play service, not new guest privileges.
`krasnokamen:plugin@0.9.0` (`crates/mc-script/wit/plugin.wit`) lacks arbitrary
Play payloads, process spawning and block-use callbacks (`world-events.wit`
has `player-entity-interacted`; blocks only have `before-build`). Keep Loader
wire 3 unchanged.

Reject an embedded Wayland compositor (Linux only), server desktop streaming
(privacy/privilege) and bundle capture/input rights. Plain UTF-8 lines, not a
PTY; curses needs another adapter.

## Security and lifetime

- `[computer] enabled = false`, `local_only = true`. Require unlocked level 4
  on every open/input. Local means loopback TCP peer **without forwarding**.
  Remote opt-in requires online Minecraft auth or authenticated Velocity;
  offline names are insufficient.
- Default echo, not shell. Operator sets `command = [absolute executable, arguments...]`
  and explicit `working_directory` for persistent stdin/stdout. Never interpolate
  player input into argv/shell. Hide stderr. Agent CLIs need line adapters in
  an OS/container sandbox under a dedicated unprivileged account. Spawning
  does not sandbox; never use a privileged host shell.
- Bound pipe pressure and direct children: `max_processes` defaults to four
  server-wide, zero disables spawning, echo uses no slot. Refuse when full;
  release only on child exit. Sandbox must cap CPU, memory and descendants
  and supervise/reap its own children.
- Close, disconnect or revocation kills the direct child. Native publication
  closes sessions on carrier removal, dimension change, lost reach, auth lock
  or deop. Persist neither transcript nor process state.

## Protocol 1

One Play channel `krasnokamen:computer` in both directions. Big-endian header:
`u8 version=1, u8 kind, u32 session` (nonzero, chosen by client).
Client kinds: 0=open followed by three i32 block coordinates; 1=input followed
by UTF-8 (at most 4096 bytes, no control characters); 2=close, no body.
Server kinds: 0=opened, 1=plain UTF-8 output, 2=closed/refused; remaining bytes
are text, at most 16384. Replies retain session id; clients discard stale replies.
The channel grants no world mutation. A session is connection-bound and cannot
attach to another player's process. Native publication is the sole pose/block
observation source, not client coordinates claiming authority.

## Desktop capture spike and next stage

Use a local native helper with bounded RGBA. AWT Robot lacks Wayland portal
selection. Java validates size/dimensions and uploads to its LWJGL texture on
the render thread. In this spike no bytes reach the server. Require separate
explicit local consent for capture and keyboard/mouse forwarding, never on join.

First spike: explicit Linux FFmpeg x11grab. Planned: Windows Graphics Capture
(DXGI fallback), macOS ScreenCaptureKit with OS consent, X11 XShm/XComposite,
Wayland xdg-desktop-portal ScreenCast + PipeWire with explicit selection (never
silent XWayland substitution). Require per-OS client receipts. Desktop input
and in-world dynamic textures are outside the terminal.

## Acceptance

Server codec/security/lifecycle tests; Fabric compilation and unit tests; Linux
capture-to-OpenGL-texture smoke on an isolated display, not the owner's desktop.
The text terminal has no real-client run; unit and smoke receipts do not prove
in-world rendering or other operating systems. Screen sharing's real-client
evidence: `screens-voice-qa` (2026-11-26) passed consent, deny, app audio,
viewer respawn and the Fabric Loader screen-audio verdicts with native and
Fabric clients.

## Screen sharing (`krasnokamen:screen`, protocol 1)

`mc-edge` alone relays `computer:monitor` rows (`screen.rs` state,
`screen_service.rs` delivery), without decoding or viewer input. Admit negotiated
native and Fabric Loader sessions only. This does not establish native package
support. Others see only `ACTIVE` (generic on texture). Relay frames and set
owner `DEMAND` only for approved viewers looking at the screen.

Play custom payload on both directions, big-endian: `u8 version=1, u8 kind, body`.
`ScreenId` (16 bytes): `i32 x,y,z` of the min-coordinate anchor block, `u8 side`
(2 N, 3 S, 4 W, 5 E: the face carrying the screen), `u8 width` (1..=16 blocks,
extending +X for sides 2/3 and +Z for 4/5), `u8 height` (1..=16, extending +Y), `u8 dimension`
(`Dimension::ALL` index, must equal the sender's dimension).

Client -> server: `0 OPEN(id)` owner starts (within 8 blocks; every one of the width x height blocks must
be a monitor, i.e. a `minecraft:gray_glazed_terracotta` carrier state whose
`facing` equals `side`; at most 4 per owner and 128 open screens; one owner per rectangle); `1 CLOSE(id)`;
`2 FRAME_PART(id, u32 seq, u16 w, u16 h, u8 codec=1 H.264, u8 key, u8 idx, u8 count, bytes)`
with every part carrying the full header, <=30000 data bytes per part (the
serverbound payload limit is 32767), <=5 parts, <=131072 bytes, w<=640, h<=640
(`key` is 1 for a self-contained SPS/PPS + IDR picture, 0 for a delta; the JPEG codec 0 is gone);
`3 REQUEST(id)` viewer asks the owner; `4 ANSWER(u32 request, u8 allow)`;
`5 REVOKE(id, 16-byte viewer uuid)`; `6 LEAVE(id)` viewer drops permission and
cancels its unanswered request to that owner (a later ANSWER grants nothing).
`8 KEY_REQUEST(id)` a watching viewer could not decode and needs a key frame.

Server -> client: `0 DEMAND(id, u8 on, u16 max_width=640, u8 fps=5)` to the owner;
`1 FRAME(id, u32 seq, u16 w, u16 h, u8 codec, u8 key, bytes)` reassembled, to viewers
only; `2 STOP(id, u8 reason)` 0 looked away, 1 owner closed, 2 revoked, 3 owner
left; `3 REFUSED(id, u8 reason)` 0 not allowed, 1 not a monitor, 2 out of reach,
3 too many, 4 taken, 5 bad frame, 6 no such screen, 7 repeat/rate limited;
`4 REQUESTED(id, u32 request, 16-byte uuid, u8 len, utf8 name)` to the owner;
`5 PERMISSION(id, u8 allowed)` to the requester; `6 ACTIVE(id, u8 on)` to every
admitted native or Fabric client in that dimension on open/close/owner leave, and
as a snapshot when an admitted client joins or changes dimension.
`7 AUDIO(id, u32 seq, opus)` to viewers only (see "Screen audio");
`8 KEYFRAME_REQUEST(id)` to the owner: the next picture must be a key frame.

Permission is per (owner, viewer) and covers all of the owner's open screens;
it ends on REVOKE/LEAVE, when the owner closes their last screen, or when
either player disconnects. "Looking" is derived from the published native pose
only: eye position (feet + 1.62), yaw/pitch, on the face's front side, within
32 blocks and within 35 degrees plus the rectangle's angular size of its centre; no
occlusion. Reach (8 blocks) applies to OPEN only; a show ends on CLOSE, revoke,
disconnect, or when its monitor blocks are broken or unloaded (`REFUSED`). Frames are accepted only
while DEMAND is on, only from the owner, within a 1 MiB/s byte budget (256 KiB
burst); overflow frames are dropped, malformed or repeated unsolicited frames
close the screen. A viewer's full reliable queue drops the frame, never the
connection.

### Screen video codec

Pictures are H.264 (Cisco OpenH264, Constrained Baseline, `ScreenContentRealTime`, compiled from
the bundled C++ source by the client so Linux and `x86_64-pc-windows-gnu` need no system library),
one picture per FRAME, Annex B. The server still never decodes: it only reads the `key` flag.

- Track `needs_key` per viewer/screen on grant, return or mid-stream join.
  Suppress deltas until a key reaches all watchers. `DEMAND on` requests one;
  while on, new watchers trigger `KEYFRAME_REQUEST` (one outstanding per screen
  until next key). Queue drops (`deliver` → `Relay::frame_dropped`) or owner
  budget drops (`resync`) reset affected watchers and request a key. Honor
  decoder `KEY_REQUEST` only from watchers.
- No periodic two-second keys: reliable transport and deterministic decoding.
  Request on first picture, join, resync, resize or oversize restart. OpenH264
  forces scene-change detection in real-time screen mode; request it explicitly.
  Measurements include content-driven keys.
- Scale to even dimensions ≤640 px. Skip identical pictures except requested
  keys from retained picture; near-identical frames become small P-frames. Above
  131072 bytes restart at 3/4 size with a key, never a partial chain.

Measured per viewer (2026-10-23; own server, two real windowed clients on private Xvfb displays,
owner sharing a scripted 1280x720 test source scaled to 640x360, one granted looking viewer;
payload bytes of the `krasnokamen:screen` messages counted by the clients, 14-24 s windows after the
opening key frame; client repo `tools/screen_codec_live.py`, receipts kept outside the repository
in `solaris-work/evidence/screen-codec/{jpeg,h264-v1,h264-2000000,h264-4000000}`). The
software-rendered owner produces only about 3 to 5 new captures per second, so every
"pictures/s" below is delivered pictures, bounded by that capture rate, not by the protocol's 5.
Each cell is bytes/s, delivered pictures/s, bytes per delivered picture.

| content | JPEG q60 (before) | H.264 cap 0.5 Mbit/s | H.264 cap 2 Mbit/s | H.264 cap 4 Mbit/s (default) |
|---|---|---|---|---|
| static desktop | 282 KB/s, 2.5/s, 114 KB | 4 KB/s, 0.04/s, 95 KB (one key frame) | 3 KB/s, 0.04/s, 76 KB | 3 KB/s, 0.04/s, 77 KB |
| scrolling text (glyph noise, harsher than real text) | 440 KB/s, 3.9/s, 114 KB | 48 KB/s, 0.8/s, 62 KB | 196 KB/s, 2.6/s, 74 KB | 268 KB/s, 4.3/s, 63 KB |
| video-like moving gradient | 72 KB/s, 3.6/s, 20 KB | 12 KB/s, 4.0/s, 3 KB | 9 KB/s, 4.0/s, 2 KB | 10 KB/s, 4.5/s, 2 KB |
| full-frame noise (incompressible) | 194 KB/s, 3.4/s, 58 KB (JPEG halves the size to fit 128 KiB) | 49 KB/s, 0.4/s, 115 KB | 195 KB/s, 2.0/s, 97 KB | 350 KB/s, 3.5/s, 99 KB (full 640x360) |

Tradeoff, stated plainly. The first measurement (0.5 Mbit/s cap) overstated the saving on busy
content: there the encoder's rate control skipped pictures, so scrolling text and noise were
delivered at 0.8 and 0.4 pictures/s against JPEG's 3.9 and 3.4, i.e. fewer frames, not just
cheaper ones. With the cap raised to 4 Mbit/s H.264 delivers at least JPEG's picture rate
(4.3 vs 3.9 for scrolling, 3.5 vs 3.4 for noise) and the honest saving is: scrolling text
268 vs 440 KB/s (-39 %, 63 vs 114 KB per picture, ~1.8x), moving video 10 vs 72 KB/s (~7x), static
desktop 3 vs 282 KB/s (~90x, because an unchanged picture is not sent; the JPEG baseline resent
an identical 114 KB picture 2.5 times a second), and noise costs more than the JPEG baseline
(350 vs 194 KB/s) because that JPEG was downscaled to fit 128 KiB while H.264 stays at full
640x360. The cap is a ceiling for pathological content: below roughly 3 Mbit/s scrolling
content drops under JPEG's picture rate. The default is therefore 4 Mbit/s (500 KB/s per
viewer at most, half of the server's 1 MiB/s owner budget); a single owner screen is thus worth
its saving mainly for static and video-like desktops, and 50 viewers of a static screen cost
about 150 KB/s instead of 14 MB/s. Scrolling text still produced a key frame on about half of
its pictures (`rx_keys` 123 of 255 over a run), so large-motion content remains the weakest case.
Looking away then back restarted the stream from a key frame (`rx_keys` rose, viewer resumed).

### Screen audio

The captured app's sound rides the same channel and the same rules as its picture.
Client -> server `7 AUDIO_PART(id, u32 seq, opus)`: one Opus packet (48 kHz mono, 20 ms,
1..=1000 bytes; the codec and jitter buffer are the voice-chat ones, ADR 0019). Server ->
client `7 AUDIO(id, u32 seq, opus)`, rewritten from the owner's part with the same id and `seq`.
The relay never decodes Opus. Audio is accepted only from the owner and only while `DEMAND`
is on; it is delivered only to granted viewers that are looking (the `watching` set that also
gates frames), so a viewer who looks away or is revoked hears nothing within one tick. It has
its own token buckets (60 packets/s with a burst of 25, 32 KiB/s with an 8 KiB burst):
overflow is dropped, never queued. Audio sent without demand is dropped and counted
separately (150 strikes close the screen as `BAD_FRAME`); an empty or >1000-byte packet closes
the screen like a malformed frame. A full reliable queue drops the packet, not the connection
(`Effect::is_media`). No new `DEMAND` field: a client captures audio exactly when it is asked
for pictures and locally approved at least one viewer.

Playback is positional: the client mixes each screen as one speaker at the monitor
rectangle's face centre with linear distance attenuation, silent beyond 32 blocks (the server's
looking range). The owner hears a nested app the same way, because its private sink is the
app's only output.

Sources, by routing rule (a capture must never contain Krasnokamen's own playback or voice chat;
there is no echo cancellation):

- **Linux nested compositor apps**: a private PipeWire null sink per monitor (held-open `pw-cli`,
  `object.linger=false`). The app is launched with `PIPEWIRE_NODE` and `PULSE_SINK` set to it and
  `pw-cat` records the sink's monitor (48 kHz mono f32). The sink outlives every capture and is
  destroyed only after the app is killed, so a stopped capture cannot spill the app onto the
  owner's speakers. Without PipeWire tools the app simply runs without audio routing.
- **Windows**: WASAPI process loopback (`VAD\Process_Loopback`, Windows 10 2004+) of the shared
  window's process tree; our own process is refused. The app keeps playing on the owner's output,
  so the owner is not given a second positioned copy. Compile-checked for
  `x86_64-pc-windows-gnu`; **not executed on Windows**.
- **Linux portal windows**: video only. The portal offers no per-window audio and the only
  alternative is the whole-system monitor, which would loop Krasnokamen's playback into the stream.
- Test hook: `KRASNOKAMEN_SCREEN_AUDIO_WAV` replaces the source's audio by a looped 48 kHz 16-bit
  WAV through the same capture abstraction (no behaviour change when unset).

## Monitor block (carrier-backed custom block)

Require `content = [.., "blocks", ..]`, `register_blocks` and exactly one
`{"id","name","model","carrier","drop_item"}` entry. All keys required;
`id` and installed `drop_item` belong to owner. Item must use that block as
carrier. Reject other shapes at startup.

- Reserve `minecraft:gray_glazed_terracotta` for monitor and
  `minecraft:pink_glazed_terracotta` / `minecraft:blue_glazed_terracotta` for
  Ruby/Sapphire. One declaration per carrier. Full cubes, horizontal `facing`,
  no block entity.
- World, WAL and store keep only four vanilla facing states. The state **is**
  the block. Place facing the player via custom item; disable plain carrier
  placement. Break/explosion drops custom item except in creative. Vanilla
  sees terracotta. Reject nonempty `carrier_block_state_ids`; no per-client
  negotiation or projection.
- Optional `computer` package declares `computer:monitor`, custom item, gray
  carrier and authored assets. No `krasnokamen:monitor` alias or ownership
  exception. Keep `krasnokamen:screen` and `krasnokamen:computer` channels.

The genuine package and the unchanged Ruby/Sapphire fixtures passed simultaneous
placement/rendering and custom-item break/pickup cycles on Fabric, NeoForge and
Forge. Receipts: `20261101T065856-loader-v2-settlements-smoke-b7ev_wvt`,
`20261101T065935-loader-v2-settlements-smoke-ncms3_27` and
`20261101T070012-loader-v2-settlements-smoke-0a0j0s7_` under local
`.analysis/validation/`. The monitor archive targets those three Java adapters;
the native Loader still rejects block archives. These content gates do not prove
native capture-to-monitor playback, terminal behavior or other operating systems.
Rows of adjacent monitors remain a client rule, not core state.

The original black/red palette was withdrawn after inspection of all 1,511 local
vanilla 26.3 structure templates found black glazed terracotta in four trail-ruins
templates (49 placed-block references) and red glazed terracotta in
`trial_chambers/reward/ominous_vault.nbt` (two references). The replacement
gray/pink/blue palette had no placed references in those templates; none of the
1,144 inspected worldgen JSON files directly referenced glazed terracotta.
This avoids the confirmed natural-template collisions, not every possible
generation path or arbitrary imported player-built world.

`CarrierBlocks::for_state` and `drop_for_state` identify only the block state,
not its origin, so an admitted carrier still aliases matching imported vanilla
states. Black/red declarations are rejected rather than retained as aliases.
The persisted plugin startup identity includes custom-item carriers and
carrier-block declarations. A copied old Ruby/Sapphire QA world was refused
under the replacement packages with `native world plugin startup policy differs
from its checkpoint`; it was not silently reinterpreted or rewritten. Existing
worlds are not automatically migrated, and no second block-identity store is
introduced.

An admitted `grant-loader-block-item` resolves the requested block against these
declarations and requires its namespace to match the issuing plugin. It grants
the declaration's installed `drop_item`, including its custom item model and
name, through the native player-inventory plan and commit. The whole bounded
count must fit under the item's stack limit and inventory reservation rules;
otherwise nothing is added. The correlated result reports the actual commit or
refusal. This server-owned carrier path does not require a client Loader ACK:
vanilla clients see the carrier item.

Desktop input limits: with Wayland RemoteDesktop, pointer motion maps to the
captured stream, but buttons and keys are seat-wide (no target window), so the
native client fails closed when the pointer is over the game or the game has
focus. Windows uses window-targeted `PostMessage`.
