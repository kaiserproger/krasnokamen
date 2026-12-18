# ADR 0019: proximity voice chat

Status: accepted design; draft implementation (native relay + Simple Voice Chat compatibility). Real-client gate `screens-voice-qa` passed on 2026-11-26 (see Validation).

## Decision

Push-to-talk native clients send 20 ms mono 48 kHz Opus (~24 kbps) via Play
`krasnokamen:voice`. `mc-edge` (`voice.rs` relay, `voice_service.rs` delivery)
adds speaker UUID and published pose; listeners spatialize locally. No native
channel or VOICE_STATE for vanilla or other clients. Run on the connection
reader and tick subscriber, never the tick. No server audio state or persistence.

Reject native UDP (extra NAT/firewall surface; draft TCP latency adequate),
server decoding/mixing (CPU) and claimed client positions (use published poses).
Only the optional Simple Voice Chat bridge needs UDP for mod compatibility.

## Wire (protocol 1)

Big-endian. Every payload is `u8 version=1, u8 kind, body`; unknown version/kind
or malformed body is ignored (never a kick, never an error response).

Client -> server:
- `0 AUDIO`: `u32 seq`, then 1..=1000 Opus bytes (one packet). `seq` increments
  per 20 ms frame and wraps; the server relays it verbatim. A client sends nothing
  while not talking; a receiver treats a >200 ms gap as end of speech.
- `1 LISTEN`: `u8 on` (0/1). A connection receives AUDIO only after `LISTEN(1)`
  (default off), so clients with voice off or deafened cost no bandwidth.

Server -> client (native clients only):
- `0 AUDIO`: `16B speaker uuid, f32 x, f32 y, f32 z, u32 seq, opus bytes`.
  x/y/z is the speaker's **eye** position (feet + 1.62) from the last published
  tick pose (at most one tick old).
- `1 VOICE_STATE`: `u8 enabled, u16 range_blocks`, sent once when the native
  client joins. `enabled = 0` when `[voice] enabled = false`; clients then neither
  send nor play.

## Relay rules and limits

- `[voice] enabled = true`, `range_blocks = 48` (1..=1024). Both parties need
  live published poses in the same dimension. Require registered `LISTEN(1)`,
  exclude self, compare squared eye distance ≤ range².
- Per speaker: 60 packets/s burst 20, 64 KiB/s burst 16 KiB, charge Opus bytes
  + 6. Drop overflow without further penalty. General `[anti_cheat]` Play
  packet limiter still applies.
- Encode once, deliver best effort. Drop when listener reliable queue is less
  than half free; audio cannot starve control or disconnect listeners.

## Simple Voice Chat compatibility

Bridge native and Fabric/NeoForge `henkelmax/simple-voice-chat` protocol 20
(`net/SecretPacket`, `voice/common/*Packet`, `NetworkMessage`, `Secret`).
`svc.rs` owns wire/crypto, `svc_service.rs` integration. Reuse `voice.rs`
proximity rules. Forward Opus unchanged (SVC VOIP, MTU 1275).

- Play plugin channels: on join the server sends `minecraft:register` listing the
  serverbound `voicechat:*` channels. `voicechat:request_secret` (client version
  must equal 20, otherwise ignored with a log line, like SVC) is answered with
  `voicechat:states` (all known players) then `voicechat:secret` (random
  per-player AES-128 key, UDP port, player uuid, codec, MTU, distance, keep-alive
  1000 ms, groups enabled, voice host, recording off). `voicechat:update_state`
  (disabled) marks an SVC player deaf; `voicechat:state`/`remove_state` are
  broadcast to SVC clients as players join/leave. SVC groups support passwords
  and normal, open and isolated routing; empty ephemeral groups are removed.
  Group members hear each other non-positionally; normal and isolated speakers
  are not relayed to native proximity listeners. Native clients do not join groups.
  Categories and recording are not bridged.
- UDP socket (`[voice] svc_bind_address:svc_port`, default `0.0.0.0:24454`):
  datagram `0xFF, uuid, VarInt len, AES-128-GCM(iv12 || ct || tag16)` client ->
  server; `0xFF, VarInt len, sealed` server -> client. Unknown uuid is only
  answered if it is the unauthenticated ping (`PING_V1`, raw echo). Authenticate
  binds the sender address to the player, then
  `AuthenticateAck`; `ConnectionCheck` -> ack; `KeepAlive` both ways each
  second (peer dropped after 10 s). `MicPacket` (Opus bytes, whispering) enters
  the relay as the speaker's AUDIO; an empty mic packet ends the burst.
- Bridging: SVC mic -> relay -> native listeners as `krasnokamen:voice` AUDIO
  (sequence from the SVC mic counter) and SVC listeners as `PlayerSoundPacket`
  (channel id = sender uuid, the client plays it at that entity). Native AUDIO ->
  SVC listeners as `PlayerSoundPacket` with the native `seq`; a native burst
  ends (empty sound packet) after the same >200 ms gap rule. Whispering SVC
  speakers are heard at half range. Rate limits apply to SVC speakers too.
- Config: opt in with `[voice] svc = true` (default false), `svc_port = 24454`, `svc_bind_address`,
  `svc_voice_host` (empty = the address the client joined on). Bind failure is
  logged and native voice keeps working.
- Deploy: open **UDP 24454** (or `svc_port`) on the host/VPS firewall.
- Only vanilla-like SVC clients are supported; the SVC server plugin API,
  proximity categories, audio recording and `forceVoicechat`/permission checks
  are out of scope.

## Validation status

Unit tests (`svc_tests.rs`: handshake bodies, AES vectors cross-checked with the SDK encoding, datagram framing, state packets; `voice_tests.rs`: native<->SVC bridging) and relay tests cover range, dimension, self-exclusion, listening,
pose requirement, limits, wire decode and disabled mode. The real-client gate
`screens-voice-qa` (2026-11-26, `wt/D123FinalCore/.analysis/validation/20261126T220225-screens-voice-qa-36dmz8v_/`)
passed its voice verdicts with Fabric clients running the SVC mod and native
clients: SVC proximity Fabric–Fabric and Fabric–native, SVC group Fabric–Fabric,
no group audio for a native outsider, and native voice reset on a server
without voice. NeoForge with SVC has not been run.

`svc_service_tests.rs` runs the whole SVC path in-process: plugin-channel
handshake, a UDP client that writes datagrams exactly like the mod (encrypted
Authenticate/ConnectionCheck/Mic), SVC<->SVC, SVC<->native bridging, end-of-speech,
range, forged-secret, disabled-client and disconnect cases. The AES-GCM and
byte-layout vectors come from a JDK program mirroring SVC's `Secret`/`toBytes`
code; the protocol 20 layouts were also checked against the
`voicechat-fabric-2.6.27+26.3.jar` release.
