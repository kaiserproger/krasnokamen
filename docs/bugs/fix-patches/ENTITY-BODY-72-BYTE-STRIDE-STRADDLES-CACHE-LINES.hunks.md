# ENTITY-BODY-72-BYTE-STRIDE-STRADDLES-CACHE-LINES — ancestry control

Patch: `docs/bugs/fix-patches/ENTITY-BODY-72-BYTE-STRIDE-STRADDLES-CACHE-LINES.patch`.
SHA-256: `3932beb15c09740a3b6dcf4f0a286c7e964e6c52785f5226a2bb3255ecec2426`.

## Real ancestry

- `8624269541eb6cc23620e04d879899968ef718fc`: actual parent of original fix `0cb9932758`.
- `9acbd63f3824956a1d87789813072d7865100762`: accessor/API and caller migration on the unchanged
  72-byte `Option<u64>` Body layout. Its existing row assertion expects 64 bytes and is red.
- `e09cc7cd272ab6aec3312464ebb319aead09e414`: production-only layout/encoding child of `9acbd63f38`.
  The patch is byte-identical to this commit's `entities.rs` plus `entities/hot.rs` diff.

Thus `9acbd63f38` is an actual ancestor of the fixed tree `e09cc7cd27`, and reversing the child
returns to that ancestor. No control commit descends from an already-optimized tree. No test file
is in the production patch.

## Hunk map

| original hunk | control child | disposition |
|---|---|---|
| contact-layout comment and `#[repr(C)]` → `#[repr(C, align(64))]` | `entities.rs` declaration | carried |
| `pub hurt_at: Option<u64>` → encoded private `u64` | `entities.rs` field | carried |
| spawn `hurt_at: None` → `hurt_at: 0` | `entities.rs` initializer | carried |
| encoded `hurt_at`/`set_hurt_at` bodies | current owner `entities/hot.rs` | carried |
| direct field callers in production and tests | parent `9acbd63f38` | committed separately on the old layout; omitted from the production layout patch under API/test-call contract (b) |
| original regression tests and 64-byte assertion | parent `9acbd63f38` | committed separately; omitted from the production patch |

## Observed red/green

At `9acbd63f38`, with no `mc-core` worktree diff, the test target compiled and
`body_layout_contact_set_in_first_cache_line` failed at `entity_body_tests.rs:47` with `left: 72`,
`right: 64`; cargo exited 101. Receipt: `receipts/PerfBodyAncestry/control-red.log`.

At `e09cc7cd27`, the exact body suite passed: 7 passed, 0 failed, 1 ignored; cargo exited 0.
Receipt: `receipts/PerfBodyAncestryFix/restore-green.log`.
