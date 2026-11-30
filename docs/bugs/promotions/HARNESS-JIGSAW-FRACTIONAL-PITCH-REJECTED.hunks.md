# HARNESS-JIGSAW-FRACTIONAL-PITCH-REJECTED — hunk map

- Original commit: 43ebcdb79a21f52b16c06c42636d3a11113d7da4 (merged via 6d431592d).
- HEAD equivalent: `tools/harness/backends/atm_structures.py` `look_at` body hunk — `round(...)` around yaw/pitch degrees. Only the rounding is reversed, exactly the defect's mechanism.
- Left out: the `look_at` function definition and its call-site replacement — reason (b), the retained regression `NativeModeTests.test_structure_camera_rounds_native_look_degrees` calls `look_at`; removing it would error the control before the assertion. Also left out: `tools/harness/test_atm_carry.py` (kept tests, reason (b)).
