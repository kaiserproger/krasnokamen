# Styled custom names — LEDGER

Base: `4d6c584cde7df2b3e1f188dbfa4add8235f58de3`; branch: `wt/StyledNames`.
All three rows remain open for Main's review and promotion.

## Plain-text projection

The hold was reviewed at `ee88bbdc2`; its styled-names parent
`370c2f4bd8ff` had identical source for the affected projector and callers.
On that parent plus the new selector/display test only (tracked diff
SHA-256 `76beb3e5412c7704e429f747f073463066020c2bad79d5c56c309994fa1f30c9`),
the exact selector matched zero cows for `AB`, `CDE%F`, and `<D> E` (exit
101, `projection/red.log`). The unchanged unknown-key case already passed.

The local vanilla 26.3 jar decoded the same SNBT with
`ComponentSerialization.CODEC` and returned `AB`, `CDE%F`, `<D> E`, and
`example.missing` from `Component.getString()` (`projection/vanilla-bootstrapped.log`).
`name=` calls that projection via `Nameable.getPlainTextName`. A known key
uses the server's English table; an unknown key uses its fallback or
the key itself. Only template-referenced arguments appear. Debug traces
instead retain their existing `key[args]` notation using the same traversal.
The original network-NBT bytes still own the styled payload.

The corrected tree passed 154 core tests (including the unchanged control
cases), and 19 name and item NBT tests. The same production code passed 17
edge, nine NBT string-codec, and one captured-wire protocol test. Formatting
and code health passed. Local logs are in `.analysis/styled-names/projection/`;
`green-final.tree` identifies the final core and item test tree.

## Final review scope

- Malformed score is a batch regression: base `4d6c584cde` refused the
  compound at `crates/mc-core/src/command_summon.rs:651-665` and at the literal
  entity wire decoder (`crates/mc-protocol/src/packets/play.rs:773-794`).
  The new Name decoder now requires `score.name` and `score.objective` to be
  strings before a score component can enter an entity. The exact
  `command_summon::tests::summon_rejects_custom_name_score_without_name_or_objective`
  test was red on `d694a8d0e2` plus the test only (exit 101, 3 entities
  instead of 2) and green with the validation hunk (exit 0). On restore the
  six name-codec tests, including the valid unresolved score round trip,
  and the captured-wire test also passed. These commands used Main's
  12 GiB runner; logs are in `.analysis/styled-names/final-review/`.
  Tracked diff SHA-256: red
  `85d0178ed13b039a40e829b65157b89407290be7be5bdf87e7ae4b7e62c59a39`;
  green `7ba9c3cb23649a3853d196ae19d812c6812c4f0329899051396fd48997b77297`.
- Atlas sprite support is pre-existing missing behavior. On base
  `4d6c584cde`, summon and import did not admit any atlas CustomName compound,
  and the unchanged item validator
  (`crates/mc-data/src/item_component_values.rs:106-109,267`) refused both
  `{sprite:"block/emerald_block"}` and the explicit `object:"atlas"` form.
  Filed as an [open atlas sprite row](../../docs/bugs/rows/CUSTOM-NAME-ATLAS-SPRITE-COMPONENT-REFUSED.toml);
  this batch does not change atlas decoding.

## Review amendment and isolated controls

Tested candidate `99cc0c5edc7d1b62234529a41a56a025c0b82734`. A component no
longer needs a renderable server-side string: keybind, score, selector, NBT
and object content keep their NBT. Keybind import and summon, score journal
serde without a text projection, translated name-tag use, named spawn-egg
restart and named minecart placement now have coverage. The plain-name WAL
and region restart test is restored alongside a separate styled-name restart
test.

Each pair below ran the same `cargo test -p mc-core --lib <full-test-name>
-- --exact --nocapture` through Main's `mem-run.sh -m 12G`. Only the named
production hunk was reversed. The tracked diff was empty before each
reversal and again before its restore test. Local logs are
`.analysis/styled-names/amendment/<label>-{red,green}.log`.

| Label / registered test | Only change reversed | Control tracked diff SHA-256 | Red → restore |
|---|---|---|---|
| `import` / `core::capture::tests::an_imported_styled_custom_name_is_not_dropped` | `664f0f723a79001df3c469e06963d898dfc85b03`, only the native reader | `6335cfcc6cfb51722b7932e25dfda92b90939b3aa2b0595059bbce97b3ab93ab` | 101, missing compound name → 0, exact component |
| `tag` / `leash::tests::a_styled_name_tag_keeps_its_style_on_the_named_entity` | Exact `leash::apply` hunk from `2102a231cf`; retained name-tag admission and all other transfer fixes | `dc84670c4b8b29bfc04aad17145049aad63bf38e905df55eb63e040f14ad6eea` | 101, text present but style missing → 0, full style |
| `summon` / `command_summon::tests::summon_keeps_styled_custom_name_component` | Exact `authored_fields` hunk from `a29f54283d`; retained the decoder and other fixes | `102a7bdb6449d26b2716b5262c77835b12a16969814c33bf43807684bb66f969` | 101, unsupported component and 0 of 1 spawns → 0, one spawn with the full component |

The tag and summon ledger refs use `patch:` mode because the whole historical
commits no longer reverse after the amendment. Supply the corresponding
`docs/bugs/fix-patches/<ROW>.patch` as `--fix-patch` to promotion. Both patches
came directly from the historical fix diffs above; the harness's non-test
patch filter returned the same bytes and SHA-256 as each committed file.

Additional restore commands used `cargo test -p <crate> --lib <filter>`,
serially through the same runner. All exited 0 on the clean code candidate:

| Crate | Filter | Passed |
|---|---|---:|
| `mc-core` | `core::capture::tests` | 3 |
| `mc-core` | `leash::tests` | 6 |
| `mc-core` | `command_summon::tests` | 70 |
| `mc-core` | `spawn_egg::tests` | 5 |
| `mc-core` | `minecart_places_only_on_rail_and_follows_curves_and_slopes` | 1 |
| `mc-core` | `automation_regression_vehicle_placement` | 1 |
| `mc-core` | `dispenser_bucket_actions_commit_block_and_remainder_together` | 1 |
| `mc-data` | `text_component::tests` | 6 |
| `mc-protocol` | `styled_custom_name_keeps_optional_component_wire_payload` | 1 |

### Vanilla 26.3 TCP oracle

[Capture probe](capture-vanilla-wire.py) ran with the local 26.3 `server.jar`
(SHA-256 `d052f14d7a173734fba553711e5b570162e2f2a313267ee31a21b975a679be64`)
and Temurin Java 25 through the 12 GiB runner. The server listened only on
loopback with compression disabled. A minimal client joined, acknowledged
teleport and its initial chunk batch, then read three server-emitted
`SetEntityData` frames after console edits of armor stand entity 2.

```text
plain   id=0x65 payload=02020601080009506c61696e57697265050801090341a000000f0010ff
styled  id=0x65 payload=020206010a080005636f6c6f72000372656408000474657874000a5374796c65645769726500ff
keybind id=0x65 payload=020206010a080005636f6c6f7200037265640800076b657962696e64000d6b65792e696e76656e746f727900ff
exit=0
```

The Rust check independently constructs and encodes each packet, compares every
byte with the captured payload, and decodes the captured payload back to that
value. The plain name remains anonymous NBT `TAG_String`, as the pre-fix
literal writer emitted. This verifies bytes on the wire, not client rendering.

## Initial implementation (historical)

### Rows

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

### Scoped runs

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

### Vanilla 26.3 Anvil oracle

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

### Inherited changes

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
