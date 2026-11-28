# SUMMON-REJECTS-UNUSED-ENTITY-NBT — fix receipt

Row: `docs/bugs/rows/SUMMON-REJECTS-UNUSED-ENTITY-NBT.toml` (gameplay, repro=command,
observed in the CMinor native-model fixture on 2026-11-28).
Worktree: `/run/media/kaiserroman/games/solaris-work/wt/SummonNbt`, base
`d3b459f55` (main). Branch: `SummonNbt`.

## Vanilla 26.3 evidence (local bundler, not memory)

`/run/media/kaiserroman/games/solaris-work/tools-cache/minecraft/26.3/server.jar`
sha256 `d052f14d7a173734fba553711e5b570162e2f2a313267ee31a21b975a679be64`,
Temurin `openjdk 25.0.5.1` (`tools-cache/jdk/temurin-25`). Probe:
`receipts/SummonNbt/vanilla-26.3-probe.sh`, full server log
`receipts/SummonNbt/vanilla-26.3-probe.log` (the script prints its own
`=== probe lines ===` extraction at the end; the server needs
`pause-when-empty-seconds=0` and `forceload add 0 0`; without them the summoned
entities die/are unloaded before `@e` can read them).

Commands sent to the console, all on the same flat world:

| # | command | vanilla 26.3 |
|---|---|---|
| t1 | `summon minecraft:chicken 0 100 0 {IsBaby:1b,NoAI:1b,Invulnerable:1b,Rotation:[0f,0f],Tags:["t1"]}` | `Summoned new Chicken` |
| t2 | `summon minecraft:chicken 0 100 2 {NoAI:1b,Invulnerable:1b,Saddle:1b,Tags:["t2"]}` | `Summoned new Chicken` |
| t3 | `summon minecraft:chicken 0 100 4 {NoAI:1b,Invulnerable:1b,FooBarBaz:1b,Tags:["t3"]}` | `Summoned new Chicken` |
| t4 | `summon minecraft:chicken 0 100 6 {NoAI:1b,Invulnerable:1b,IsBaby:"abc",Tags:["t4"]}` | `Summoned new Chicken` |
| t5 | `summon minecraft:chicken 0 100 8 {NoAI:1b,Invulnerable:1b,Health:"abc",Tags:["t5"]}` | `Summoned new Chicken` (with a logged serialization error, see below) |
| t6 | `summon minecraft:chicken 0 100 10 {NoAI:1b,Invulnerable:1b,Age:-24000,Tags:["t6"]}` | `Summoned new Chicken` |
| z1 | `summon minecraft:zombie 0 100 20 {NoAI:1b,Invulnerable:1b,IsBaby:1b,Tags:["z1"]}` | `Summoned new Zombie` |

Read-backs (server log lines 89-95 of `vanilla-26.3-probe.log`):

- `execute if entity @e[tag=t1..t6]` → `t1Present` … `t6Present`: every chicken
  exists after the summon, including the row's own command (t1).
- `data get entity @e[tag=z1,limit=1] IsBaby` → `1b`: `IsBaby` is a field the
  **zombie family** reads and applies.
- `data get entity @e[tag=t1,limit=1]` (whole chicken NBT) → the compound has
  `Health: 4.0f`, `Age: 0`, `NoAI: 1b`, `Invulnerable: 1b`, `Rotation: [0.0f, 0.0f]`,
  `Tags: ["t1"]`, `LeftHanded: 0b`, … and **no `IsBaby`**.
- `data get entity @e[tag=t1,limit=1] IsBaby` → `Found no elements matching IsBaby`.
- `data get entity @e[tag=t2,limit=1] Saddle` → `Found no elements matching Saddle`.
- `data get entity @e[tag=t3,limit=1] FooBarBaz` → `Found no elements matching FooBarBaz`.
- `data get entity @e[tag=t5,limit=1] Health` → `4.0f` (the chicken's default).
- `data get entity @e[tag=t6,limit=1] Age` → `-23718` (authored `-24000`, then the
  baby clock advanced): a key the chicken does read is applied.

So vanilla's entity codec decodes only the keys the spawned entity declares: a
key another species owns (`IsBaby` on a chicken), a real field of another species
(`Saddle`), a key no entity reads (`FooBarBaz`), and even such a key with a type
the owning entity would reject (`IsBaby:"abc"`) are all ignored — the entity
spawns and the key never appears in its saved NBT. `Rotation`, `NoAI`,
`Invulnerable` and `Tags` in the same command are applied, and `Age` on the
ageable chicken is applied.

### Named differences kept from vanilla

- **A malformed value for a key the entity does read.** `Health:"abc"` on a
  chicken logs `Serialization errors: Expected field 'Health' to contain number,
  but got STRING` and vanilla still spawns the chicken with the default
  `Health: 4.0f`. mc-core keeps refusing this (`Invalid Health`), and the same
  holds for every read field whose typed validation refuses (a bad `variant`,
  an out-of-range cargo slot, a negative `Time`, …): existing validation is not
  weakened by the row's fix. Difference: vanilla warns and keeps the entity with
  the default; mc-core refuses the summon.
- **Fields vanilla reads but this server does not model.** `Silent`, `Glowing`,
  `LeftHanded` are in vanilla's entity codec (the chicken dump shows
  `LeftHanded: 0b`) but mc-core has no behaviour for them. Before the fix they
  refused the whole summon; after it they are dropped and the entity spawns with
  its default. `crates/mc-core/src/command_summon_tests.rs`
  `summon_ignores_unmodelled_and_foreign_keys` states this.

## Refusal site (pre-fix, base d3b459f55)

- `crates/mc-core/src/command_summon.rs:322` — `supports`; `IsBaby` is bound to
  `crate::entity_life::uses_is_baby(name)` at `crates/mc-core/src/command_summon.rs:357`,
  which covers only the zombie/piglin families, so a chicken gets `Some(false)`.
- `crates/mc-core/src/command_summon.rs:412-421` — `authored_fields` turned
  `None` into `Unknown or unsupported summon NBT field {key}` and
  `Some(false)` into `Entity does not support summon NBT field {key}`, and the
  whole summon was refused before any entity was allocated. The caller is
  `prepare` (`crates/mc-core/src/command_summon.rs`), reached from the `/summon`
  command path (`command_execution` → `command_summon::prepare`).

## Fix

`crates/mc-core/src/command_summon.rs` `authored_fields`: after the duplicate
check, `supports` now classifies the key instead of gating the summon —
`Some(true)` validates and normalises it below as before, `Some(false)` and
`None` are skipped (`continue`), so the field is dropped like vanilla's codec
drops a key outside the entity's own. The change is generic: it is the same
branch for every entity that goes through the summon field set, not a chicken
special case. Known keys keep their existing type/range validation (wrong type,
duplicate key, bad variant, bad slot bound still refuse before allocation).

`/data merge entity` is unaffected: its own guard
(`crates/mc-core/src/command_data/entity.rs`) refuses any changed key whose
`supports` is not `Some(true)` before `prepare_edit` runs.

Before/after of the row's own command (driven through
`crate::commands::parse` + `crate::command_execution::execute`, the real command
path used by `command_execution`):

- before (base): `summon minecraft:chicken ~ ~ ~ {IsBaby:1b,NoAI:1b,Invulnerable:1b,Rotation:[0f,0f]}`
  allocated no entity and answered `Entity does not support summon NBT field IsBaby`.
  Negative control below shows the regression red on that tree.
- after: the same command spawns one chicken, adult (`child_ticks == 0`,
  `appearance.baby == false`), with `NoAI` and `Invulnerable` applied and no
  `IsBaby` in the checkpoint record.

## Regression

`cargo:mc-core:command_summon::tests::summon_ignores_nbt_fields_the_entity_does_not_read`
(`crates/mc-core/src/command_summon_tests.rs`) drives the row's command through
the real command path and asserts: one entity spawned, adult chicken, supported
keys in the same compound applied, and no `IsBaby` in the checkpoint. It also
covers a pig's `Saddle`, a key no entity reads, an unused key with the wrong
type, and `IsBaby` on an iron golem (not chicken-special-cased). The same test
is the negative control: on the base tree the summon allocates nothing and the
helper's spawn assertion fails.

## Flipped expectations in existing tests

The row changes a global contract, so tests that encoded the old fail-closed
behaviour now assert the vanilla behaviour (spawn + field dropped) at the same
call sites:

- `command_summon::tests::summon_ignores_unmodelled_and_foreign_keys` (new) —
  `Silent`, `Glowing`, `LeftHanded`, an unknown key, `fuse` on a zombie/falling
  block, `BlockState` on TNT: spawn with the key dropped.
- `command_summon::age_tests::summon_baby_tags_do_not_cross_families` — a foreign
  baby/age tag is dropped and never reaches `child_ticks`/`extra_fields`, instead
  of `prepare` returning `Err`.
- `is_baby_is_ignored_when_species_has_no_retained_baby_model`,
  `age_is_ignored_when_species_is_not_ageable`, `slime_size_is_applied_and_clamped`,
  `climate_variant_summons_reject_wrong_registry_and_type_before_allocation`
  (sheep `variant`), `villager_summon_keeps_its_authored_profession_and_rejects_bad_data`
  (cow `VillagerData`), `summon_equipment_rejects_invalid_stacks_components_and_chances_before_allocation`
  (boat kit keys), `container_vehicle_summon_carries_vanilla_items_cargo`
  (plain-minecart `Items`/`MinecartImproper`), `chested_horse_summon_carries_vanilla_items_cargo`
  (horse `ChestedHorse`/`Items`, mule `Strength`, cow `ChestedHorse`).
- `experience_orb_summon_rejects_invalid_or_misapplied_fields_before_allocation`
  became `experience_orb_summon_rejects_invalid_fields_before_allocation` (orb
  path unchanged) plus `experience_orb_fields_on_a_mob_are_ignored`.
- `summon_rejects_tnt_and_falling_block_fields_on_wrong_entities_and_bad_values`
  keeps its name because `SUMMON-NBT-FUSE-BLOCKSTATE` registers it: its body now
  keeps the bad-value refusals only, and says where the foreign-field cases live.
- The `unsupported_tag!` macro and its `Silent`/`Glowing`/`LeftHanded`/
  `UnsupportedExample` refusal tests are gone; the new acceptance test covers them.

## Validation

Tree: this worktree, base `d3b459f55` + the fix.

| command | result | artifact |
|---|---|---|
| `python3 -m tools.harness run test -p mc-core --lib command_summon` | PASS, 81 tests run, 81 passed (includes `summon_ignores_nbt_fields_the_entity_does_not_read` and `summon_baby_tags_do_not_cross_families`) | `.analysis/validation/20261128T183352-test-fm83df52` |
| `python3 -m tools.harness run test -p mc-core --lib 'command_summon::tests::summon_ignores_nbt_fields_the_entity_does_not_read'` on the same tree with only `crates/mc-core/src/command_summon.rs` reversed (`git apply -R` of the production hunk) | FAIL — negative control | `.analysis/validation/20261128T183453-test-9ieiba5d`, copied to `receipts/SummonNbt/control-prefix-test.log` |
| `python3 -m tools.harness run fmt` | PASS | `.analysis/validation/20261128T183624-fmt-d_5bnbpf` |
| `python3 -m tools.harness run code-health` | PASS | `.analysis/validation/20261128T183640-code-health-ix1nrkgd` |
| `cargo clippy -p mc-core --lib --tests -- -D warnings` (through `tools/dev/mem-run.sh -m 12G`) | PASS, `Finished dev profile` with no warnings (3m 14s) | bg_12389 |
| same scoped test on the committed tree (`HEAD 24e204903`, fix commit) | PASS, 81 tests run, 81 passed | `.analysis/validation/20261128T184124-test-6vfph5xg` |
| `python3 -m tools.harness ledger probe SUMMON-REJECTS-UNUSED-ENTITY-NBT` | `SUMMON-REJECTS-UNUSED-ENTITY-NBT: green` (the registered `cargo:` ref resolves and runs this test) | `.analysis/validation/20261128T184348-ledger-probe-jtvtr7t_/probe.json` |

Negative control panic (the row's own command on the pre-fix production code):

```
thread 'command_summon::tests::summon_ignores_nbt_fields_the_entity_does_not_read'
panicked at crates/mc-core/src/command_summon_tests.rs:27:5:
assertion `left == right` failed: chicken {IsBaby:1b,NoAI:1b,Invulnerable:1b,Rotation:[0f,0f]}:
{ConnectionId(1): [Chat { message: "Entity does not support summon NBT field IsBaby" }]}
  left: 0
 right: 1
```

That is the before behaviour of the row's command through the real command path:
no entity allocated and `Entity does not support summon NBT field IsBaby` in the
sender's chat. With the fix the same test passes: one chicken spawned, adult, no
`IsBaby` in the checkpoint. The production hunk was re-applied afterwards and
the 81-test run above was made on the re-applied tree.

Full `run correctness` (workspace Clippy `-D warnings` and every test) is Main's
per-batch pass; this lane ran the scoped tests plus the mc-core clippy above.

