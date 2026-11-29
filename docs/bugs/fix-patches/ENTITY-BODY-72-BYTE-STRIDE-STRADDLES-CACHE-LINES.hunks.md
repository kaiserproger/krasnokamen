# ENTITY-BODY-72-BYTE-STRIDE-STRADDLES-CACHE-LINES — patch map

Candidate: `34e551725e03ca2fd7cf1dbb649192aae76455f4` on current main. Original fix:
`0cb9932758f6573fb9887800643094fcdaa3104e` plus its accessor-owner move
`0f69806c29c188f67182166c747e44d889c1fa20`.

The committed patch is `docs/bugs/fix-patches/ENTITY-BODY-72-BYTE-STRIDE-STRADDLES-CACHE-LINES.patch`,
`patch:3932beb15c09740a3b6dcf4f0a286c7e964e6c52785f5226a2bb3255ecec2426`.
It is byte-identical to `git show --format= --binary 83658e8680 -- entities.rs entities/hot.rs`.
The fix's real Git parent is `bf44f1b3a1a75456dba9315230c53496bb5573bc`: that commit holds the
old `Option<u64>` layout and pass-through accessor API. The layout-only production fix is
`83658e8680e2fcabdea7566063b33dd127911442`. Thus every a/-line comes from `83658e8680^`, not from
an invented stub. The patch touches no test file.

| original hunk | candidate equivalent | disposition |
|---|---|---|
| `entities.rs`: contact-layout comment and `#[repr(C)]` → `#[repr(C, align(64))]` | same declaration at candidate lines 45–51 | carried; reversing it restores the original unaligned representation |
| `entities.rs`: `pub hurt_at: Option<u64>` → encoded private `u64` | same field at candidate lines 68–70 | carried; reversing it restores the original 16-byte `Option<u64>` field |
| `entities.rs`: spawn `hurt_at: None` → `hurt_at: 0` | same initializer | carried |
| `entities.rs`: encoded `hurt_at`/`set_hurt_at` implementation added by the original fix | `entities/hot.rs` implementation after `0f69806c29` | carried at its current owner; the real parent `bf44f1b3a1` holds the pass-through body over `Option<u64>` |
| `entities.rs` `land_hit`, `sniffer.rs`, `special_mobs/wither.rs`, `tick/damage.rs`, `tick/entity_phase/{prepare,rest}.rs`, `villager/{brain,conversion}.rs`: direct field access → accessor calls | unchanged on candidate | omitted under **(b) API the kept tests call**. The control retains `hurt_at()` and `set_hurt_at()` as real pass-throughs so unchanged production and test callers compile. Reversing these call sites is unnecessary for the layout symptom. |
| all original `*_tests.rs` and test-module hunks | unchanged on candidate | omitted: this is a production fix patch. The existing layout assertion remains in `entity_body_tests.rs:47`. |
| `0f69806c29`: move the accessor impl from `entities.rs` to `entities/hot.rs` | represented by the current-owner `hot.rs` hunk | carried; there is no second copy of the implementation |

## Observed control

The reversed production content is exactly commit `bf44f1b3a1a75456dba9315230c53496bb5573bc`.
The whole `mc-core` test target compiled on that content. The registered ref
`cargo:mc-core:entities::body_tests::body_layout_contact_set_in_first_cache_line`
then failed at `crates/mc-core/src/entity_body_tests.rs:47` with `left: 72`, `right: 64`
(`receipts/PerfBodyForwardControl/control-red.log`, cargo exit 101). This is an assertion failure,
not a compile failure.

At the restored layout-only fix `83658e8680e2fcabdea7566063b33dd127911442`,
`git apply -R --check` succeeded and the same ref passed
(`restore-green.log`). All body tests then passed: 7 passed, 1 ignored
(`restore-body-tests.log`), including every registered reference for the row.
