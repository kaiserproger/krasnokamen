# HARNESS-ATM-STRUCTURES-NATIVE-DISPATCH-REFUSED — hunk map

- Original commit: ca17a2efda8b15f44fff4b940fd21695289a111e (`fix(harness): enable ATM structures on native`, merged via 6d431592d).
- HEAD equivalent: `tools/harness/__main__.py` native dispatch registration hunk (single hunk, forward-ported by 3-way revert at 6d431592d).
- Left out: `tools/harness/test_atm_carry.py` and `tools/harness/backends/atm_structures.py` test-side changes — reason (b), the kept regression `NativeModeTests.test_native_atm_structures_reaches_backend` and its siblings run in both trees; only the production dispatch hunk is reversed. atm_structures.py had no production hunk in this fix.
