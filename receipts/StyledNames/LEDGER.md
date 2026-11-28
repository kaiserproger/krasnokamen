# Styled custom names — LEDGER

Base: `4d6c584cde7df2b3e1f188dbfa4add8235f58de3`; branch: `wt/StyledNames`.
All three rows remain open for Main's review and promotion.

## Rows

| Row | Reproduction and pre-fix root cause | Fix commit | Control → restore |
|---|---|---|---|
| `ANVIL-IMPORT-STYLED-CUSTOM-NAME-SILENTLY-DROPPED` | Import a vanilla cow with `{CustomName:{text:"Bessie",color:"red"}}`. `crates/mc-core/src/core/capture.rs:118` read only `Tag::String`; `crates/mc-core/src/journal/replay.rs:558` excludes the field from opaque storage because the appearance owns it. | `664f0f723a79001df3c469e06963d898dfc85b03` | `core::capture::tests::an_imported_styled_custom_name_is_not_dropped`: no name, “a compound CustomName must be read, not dropped” (101) → same test passes with the full component (0). |
| `ENTITY-NAME-TAG-STYLED-COMPONENT-LOSES-STYLE` | Load a name tag with `minecraft:custom_name={text:"Bessie",color:"red"}` via item NBT and interact with a cow. `crates/mc-core/src/leash.rs:52` copied only the typed text projection from `crates/mc-data/src/item_nbt.rs:226`; `crates/mc-core/src/core/capture.rs:550` wrote a string. The reverse armor stand and copper statue paths also flattened names (`armor_stand.rs:419`, `copper_golem.rs:649`). | `2102a231cf5a254ac95da55b49e7760b646553a3` | `leash::tests::a_styled_name_tag_keeps_its_style_on_the_named_entity`: text present but “the tag's style reaches the entity” fails (101) → same test passes with color retained in appearance and checkpoint (0). |
| `ENTITY-STYLED-CUSTOM-NAME-REFUSED` | `/summon cow ~ ~ ~ {CustomName:{text:'NamedCow',color:'red'}}`. `crates/mc-core/src/command_summon.rs:651` rejected compounds with any field besides `text`, and the apply path at `:1124` read only strings. `CustomName` is a used key, not the already-fixed unused-NBT case. | `a29f54283df5086a7fadff0ae5084766d6c82af3` | `command_summon::tests::summon_keeps_styled_custom_name_component`: 0 spawns instead of 1, sender gets “Unsupported CustomName text component” (101) → same test passes with a spawn and exact live/checkpoint NBT (0). |

The base also stored plain names only in entity metadata (`crates/mc-protocol/src/packets/play.rs:773`).
The shared representation is `dd24526d35de8412587626a0f532537b979423a3`;
the wire follow-up is `fe3bdbb30a7bd4dbd905def2e2dd108afc87e287`.
The Anvil fix has its own reversible reader commit: its parent
`b6e111900af1432743a718756f3397bdacd04e4c` committed the observed string-only
control with just the constructor adapted to the shared name type. Reversing
the whole shared representation instead would remove an API the other fixes
use. Keep the individual fix commits when integrating.

## Scoped runs

All cargo commands ran serially through Main's `tools/dev/mem-run.sh -m 12G`,
with `set -o pipefail` and each invocation's own exit status. Full local logs
are in `.analysis/styled-names/` in this worktree.

- Control: `dd24526d35de8412587626a0f532537b979423a3` with the inherited
  string-only import arm and the registered test bodies; tracked diff SHA-256
  `4384d4b15a9995ce74eff88ad266587c94c3d04f3f89ddef5df745a2f73edf63`.
  `cargo test -p mc-core --lib styled_custom_name -- --nocapture`: 2 failed,
  exit 101 (`control-custom-name.log`).
  `cargo test -p mc-core --lib leash::tests::a_styled_name_tag_keeps_its_style_on_the_named_entity -- --exact --nocapture`:
  1 failed, exit 101 (`control-name-tag.log`).
- Restore: `b6e111900af1432743a718756f3397bdacd04e4c` plus the candidate code
  and tests later committed through `77d0d918a4ae8d16517b1e63f946ecad71bc28a8`;
  tracked diff SHA-256 `97732178512b1b27f4e51c5fbbb36c4e92854ba4f7641012af08e67e8e2ee35f`.
  The checks below used `cargo test -p <crate> --lib <filter>`.

| Crate | Filter | Passed | Exit | Local log |
|---|---|---:|---:|---|
| `mc-core` | `command_summon::tests` | 68 | 0 | `restore-summon.log` |
| `mc-core` | `core::capture::tests` | 2 | 0 | `restore-capture.log` |
| `mc-core` | `leash::tests` | 5 | 0 | `restore-leash.log` |
| `mc-core` | `armor_stand::tests` | 19 | 0 | `restore-armor.log` |
| `mc-core` | `copper_oxidation_statue_keeps_facing_pose_name_and_checkpoint` | 1 | 0 | `restore-copper.log` |
| `mc-data` | `text_component::tests` | 5 | 0 | `restore-names.log` |
| `mc-data` | `item_nbt::` | 11 | 0 | `restore-item.log` |
| `mc-protocol` | `styled_custom_name_keeps_optional_component_wire_payload` | 1 | 0 | `restore-wire.log` |
| `mc-edge` | `settlement_labels::tests` | 9 | 0 | `restore-edge.log` |

The summon suite reopened a real WAL and a written Anvil region with the exact
styled name. The wire check decoded fixed OptionalComponent bytes and re-encoded
the identical payload. The old string serde form and bare `/summon` literal
were also tested. No client rendering or ledger promotion was run.

## Vanilla 26.3 oracle

The retained local server logs in `/tmp/stylednames-probe/run*/logs/latest.log`
show the 26.3 jar accepted the styled literal and returned
`{color:"red",text:"Styled"}`. They also show plain `"Plain"`, bold+italic, and
translation-key data kept, a list of two literals announced as `ab`, and
color-only or `extra`-only compounds logged as undecodable (the cow spawned
unnamed). Krasnokamen retains its explicit malformed-used-key refusal.

The vanilla `r.0.0.mca` in that run's `world/dimensions/minecraft/overworld/entities/`
has SHA-256 `75a01d71b8971ef944db03d03471be10fd834bfadd2bbe9e19e6dde669875f0e`.
In zlib chunk `(0,0)` the decompressed byte at offset 561 is `TAG_Compound`,
with the named `CustomName` containing `color=red` and `text=Styled`. This
checks the fixture shape against actual Anvil data, not the project's writer.

## Inherited changes

- Kept the structured name, journal image/delta and budget, checkpoint NBT,
  and compatibility with older plain name records. Kept the render wire
  change for entity `OptionalComponent`; removed the unrelated `Component`
  change for TextDisplay.
- Kept the inherited capture edit only as the Anvil negative control, then
  restored the compound reader. Kept the summon regression and malformed-value
  test. Replaced the test-only name-tag setter with actual item NBT admission,
  leaving the original appearance/checkpoint expectations intact.
- Replaced provisional ledger claims and the status note with the observed
  scope, fix commits and control/restore outcomes above.
