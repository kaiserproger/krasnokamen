# HARNESS-PIN-PRIVATE-POOL-ARTIFACT-REFUSED — control map

The forward patch is the complete production diff of `tools/dev/pin-release` from `6488b9bba138b9fc6e2571bda706f3c061a930ae` to the integration candidate. It makes no edits to `mem-run.sh` or the slot selector.

- `build`: the pre-image derived the slot for the native layout check from the default target pool. The candidate resolves the executable and checks it against the exact leased path before accepting either native or explicit layouts.
- `artifact_slot` and `main`: the pre-image also classified the artifact against the default pool immediately before capture. The candidate removes the duplicate classification; the executable returned by `build` is already checked against the held lease.

The retained regression `RuntimeTargetPoolTests.test_pin_accepts_the_exact_lease_in_a_private_target_pool` drives the real pin entry point and private slot selector. It fails on the exact pre-image at the first successful-capture assertion, which reports `not in a pooled target slot`. The fixture and test come through the reversal unchanged. The integration's alias and wrong-slot cases check capture invariants; they are not counted as additional failing-first controls.

The [promotion](../promotions/HARNESS-PIN-PRIVATE-POOL-ARTIFACT-REFUSED.json) records the exact inverse failing at the private-pool capture assertion, the restore passing, and no tests lost.
