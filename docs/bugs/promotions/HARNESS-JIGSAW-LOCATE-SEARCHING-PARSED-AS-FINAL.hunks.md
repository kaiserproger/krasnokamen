# HARNESS-JIGSAW-LOCATE-SEARCHING-PARSED-AS-FINAL — hunk map

- Original commit: 54817cfc6f6d08ca2837243ea5335d106802db60 (merged via 6d431592d).
- HEAD equivalent: `tools/harness/backends/atm_structures.py` `terminal()` helper hunk (wait for final locate coordinates or not_found; single hunk, forward-ported by 3-way revert at 6d431592d).
- Left out: `tools/harness/test_atm_carry.py` — reason (b), the kept regression `NativeModeTests.test_locate_waits_for_final_coordinates` runs in both trees; only the production wait-condition hunk is reversed.
