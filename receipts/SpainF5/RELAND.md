# SpainInteg F5 reland — released-carry custody plus the construction-stall fix

Branch `wt/F5Reland`, worktree `/run/media/kaiserroman/games/solaris-work/wt/F5Reland`.
Base `89c90c220d4b9737ee9f31eb4ccb636e1dfbd86f` (main, already carrying the revert
`7893475b7`).

- Reland commit `c31777b9b152ee7b5e1d01b02194db428f5f9c87`:
  `git revert 7893475b7` inside the branch, applied clean. The relanded tree is
  byte-identical to the F5 merge `1ec664a89` for the two files the stall lives in
  (`crates/mc-core/src/villager/building.rs`,
  `crates/mc-core/src/plugin_structures/settlement_builds.rs`: 0 diff lines); the
  remaining differences against `1ec664a89` are main's later work.
- Fix commit: the commit that carries this receipt (branch head, parent
  `c31777b9b`).

## One-test control

```
tools/dev/mem-run.sh -m 12G cargo test -p mc-core --lib \
  settlements::construction::culture_tests::spanish_blueprints_finish_through_paid_resident_construction
```

| tree | result |
|---|---|
| `c31777b9b` (reland, no fix) | **FAILED**, 3.84 s: `construction did not finish: spanish_church · level 1 · 85% … Remaining materials … Materials ready; builder collecting and placing.` |
| fix tree | **ok**, 1.84 s, 1 passed |

## Cause: the route hook reloads a carry the caller holds detached

F5 moved the bank admissibility probe into the route computation
(`executor::pickup_point` → `bank_admissible` → `haul_request` →
`inventory::load(VillagerCarry)`). That load reads the villager out of the
entity row, but the builder route is computed from the brain hook, which holds
the villager detached:

- writer of the absence: `crates/mc-core/src/villager/brain.rs:1052`
  (`state.entities.row_mut(slot).villager.take()`); re-attached at
  `crates/mc-core/src/villager/brain.rs:1510`. `building.rs:406-407` states the
  contract: "Brain hook only selects a navigation target while villager state is
  detached."
- reader: `crates/mc-core/src/settlements/inventory.rs:79-99` (`resident()`),
  which answers `NotFound` while `row.villager` is `None`; reached from the
  reland tree's `crates/mc-core/src/plugin_structures/settlement_builds.rs:1731`
  (`inventory::load` inside `haul_request` at `:1725`) through
  `settlement_builds.rs:2184` (`bank_admissible`, whose call at `:2235` is in
  `pickup_point`) and `crates/mc-core/src/villager/building.rs:429`
  (`storage_target` in `work`).

Instrumented proof on the reland tree (`DBG` line, removed before the fix
commit): every probe printed
`bank_admissible: haul_request err Some(NotFound) villager_attached=false`.
With the probe refusing, `pickup_point` fell through to the released-carry
lookup, which has no debtor in the bank-only fixtures, so `storage_target`
returned `None`, `work` returned `None`, and the builder never walked back to
its chest. The tick path (row attached) could still fetch whenever the builder
already stood at the container, which is why the church got to 85% of its
blocks before the carry ran out.

A second gate had the same shape: `pickup_point` returned `None` whenever the
bank probe was inadmissible and no debtor existed, so a genuine `fetch` refusal
(a full carry giving `Failure::Capacity`) never happened and its stall reason
was lost. `settlements::construction::stall_tests::a_real_fetch_refusal_is_retained_for_the_stall_report_without_debiting_stock`
red on the tree with only the carry fix: `left: None, right:
Some("executor_capacity")` (`construction_stall_tests.rs:145`).

## Fix (start of the cause, no fallback)

Route planning takes the load from its caller instead of reloading the
canonical carry image:

- `VillagerState::carry_slots()` (`crates/mc-core/src/villager/mod.rs:468-477`)
  exposes the carried stacks in image shape, for both the detached hook copy and
  the attached row.
- `haul_plan_for(state, id, uuid, handle, carry)` (`settlement_builds.rs`)
  is the pure bill+plan computation; `fetch` loads the canonical image itself
  (it runs with the row attached and needs the fence) and passes
  `&carry.slots`; `bank_admissible` and `pickup_point` take the same slice.
- `building::work` passes `v.carry_slots()`; `building::tick` passes the
  attached row's `carry_slots()`. `HaulRequest`/`Haul::carry` are gone, so the
  probe can no longer reach the canonical load at all.

Second, the route no longer disappears when the bank probe is refused but no
debtor can pay: `pickup_point` still returns `Pickup::bank(position)`, so the
tick's `fetch` runs and `note_build_refusal` records the real reason (a full
carry stays `executor_capacity`). Admissibility now only decides between a bank
and a debtor; it never erases the destination.

No fallback to the old `BlockPos`, no `unwrap_or_default`, no retry, no sleep:
the route is planned from the load the caller holds, and a refused debit is
still attempted and named.

## Negative control

Two existing tests cover the two hunk groups and red when each is reverted:

- `settlements::construction::tests::builder_walks_to_solid_storage_then_selects_exact_site_target`
  detaches the villager and asserts `work` returns the chest cell with
  `exact == false`; without the carry threading `work` returns `None`.
- `settlements::construction::stall_tests::a_real_fetch_refusal_is_retained_for_the_stall_report_without_debiting_stock`
  asserts the tick records `executor_capacity`; without the bank fallback the
  probe hides the chest and nothing is recorded.

Both were run on the reverse-patched tree; see the validation table below.

Control tree: `git diff HEAD > /tmp/F5Reland-tracked-fix.patch`
(sha256 `e2a676b9004cdac85b9434b022590050eb8eb0350acb1b961dc978aa82877a15`),
`git apply -R` on it (head `c31777b9b`, the reland), the two test runs below,
then `git apply` to restore. Nothing else differed.

## Validation

| check | tree | receipt | result |
|---|---|---|---|
| one culture test (control) | `c31777b9b` reland, no fix | direct `cargo test` (see above) | FAILED 3.84 s (`85% … Remaining materials`) |
| one culture test (control) | fix tree | direct `cargo test` (see above) | ok 1.84 s |
| `settlements::construction` (module) | fix **A only** (carry threading) | `20261128T133326-test-zac9le3m` | 461/462; only `stall_tests::a_real_fetch_refusal_is_retained_for_the_stall_report_without_debiting_stock` failed (`None` vs `executor_capacity`) |
| `settlements::construction` (module) | fix A+B, pre-rustfmt | `20261128T134011-test-p2r0qcax` | **462/462 passed** |
| negative control (carry threading) | reverse patch on `c31777b9b` | direct `cargo test` | FAILED: `construction_tests.rs:1292` `Option::unwrap` on `None` (`work` returned `None`) |
| negative control (bank fallback) | reverse patch on `c31777b9b` | direct `cargo test` | FAILED: `left: None, right: Some("executor_capacity")` (`construction_stall_tests.rs:145`) |
| `run fmt` | fix tree | `20261128T135349-fmt-5wb3hwey` | passed (`--check`, exit 0) |
| `run code-health` | fix tree | `20261128T135401-code-health-46fnmohw` | passed |
| `settlements::construction` (module) | fix A+B, exact commit bytes | `20261128T135416-test-trefnfpq` | **462/462 passed**, exit 0 (830.7 s), includes all 66 tests the row listed |

