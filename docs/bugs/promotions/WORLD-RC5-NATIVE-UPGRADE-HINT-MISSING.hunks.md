# WORLD-RC5-NATIVE-UPGRADE-HINT-MISSING — fix-hunk map

[Exact patch](WORLD-RC5-NATIVE-UPGRADE-HINT-MISSING.patch) · [Promotion receipt](WORLD-RC5-NATIVE-UPGRADE-HINT-MISSING.json).

Original fix `d4d66b55650aaced3fce582e89c0a755147f3955`, parent
`6272559dc2b1e2e47cd7b0cbcf218d0a66da058d`. The production file is byte-identical
on promoted tree `9bb3264fd55a20f81583000e6670fb6e15a115dd`.

| Original hunk in `crates/mc-world/src/native.rs` | Promoted-tree equivalent |
|---|---|
| `@@ -90,6 +90,14 @@` | Same missing-store-id guidance: old-binary Anvil export/import for known older worlds; a matching backup otherwise. |
| `@@ -319,7 +327,7 @@` | Same guidance in the read-only identity path. |
| `@@ -1285,11 +1293,10 @@` | Same guidance when validating the required store id, without admitting an unidentified store. |

No production hunk was omitted or adapted. The whole-commit precheck cannot
reverse the original test hunk after rustfmt changed its layout. The exact
production patch leaves the current tests intact. On reversal,
`native::tests::missing_store_id_open_refuses_with_migration_guidance` fails at
`crates/mc-world/src/native/tests.rs:486`: the store is refused but the error
does not name the RC5 migration route. Restore passes. This proves guidance,
not an automatic conversion or a new migration rehearsal.
