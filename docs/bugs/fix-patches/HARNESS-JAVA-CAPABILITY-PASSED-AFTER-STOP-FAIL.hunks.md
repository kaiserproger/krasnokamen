# HARNESS-JAVA-CAPABILITY-PASSED-AFTER-STOP-FAIL: control provenance

The registered patch is the exact one-line production change in
`run_capabilities`: the general exception path now writes `passed=False` along
with `status="fail"` and the error. Its pre-image is the current clean branch's
previous `result.update(status="fail", ...)` line; no stub or synthetic a-side
was introduced.

The consumer-path unit test remains on both sides. Its fake capability body
observes one client in Play and completes its body, then the server context
raises on teardown. Reversing the production line leaves `passed=True` and
fails the test's `assertFalse(result["passed"])`; restoring it preserves the
observation while marking both the returned and on-disk receipts failed.
