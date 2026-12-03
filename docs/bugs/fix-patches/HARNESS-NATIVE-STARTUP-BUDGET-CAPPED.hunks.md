# HARNESS-NATIVE-STARTUP-BUDGET-CAPPED: control provenance

The registered patch is the exact production diff from the observed pre-fix
`client_probes.py` line `startup_timeout = min(timeout, 120.0)`. It adds the
finite positive environment override and applies the total-timeout cap only
after validating the override itself. No pre-image lines were synthesized.

The candidate also adds the consumer-path regression in `test_native_v2.py`.
That test file is not in the registered production patch, so promotion keeps
it on both sides. Reversing the production hunk restores the fixed 120-second
cap; the test observes `120.0` at the mocked real `runtime.wait_port` call and
fails its `[300.0]` budget assertion. Restoring the hunk passes the same test,
including NaN, infinity, zero, negative and malformed overrides.
