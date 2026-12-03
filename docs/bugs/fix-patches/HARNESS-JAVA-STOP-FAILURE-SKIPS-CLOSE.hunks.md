# HARNESS-JAVA-STOP-FAILURE-SKIPS-CLOSE: control provenance

The patch contains only the `server_instance` teardown hunk. `stop()` is wrapped
in `try/finally`; final `close()` and exit recording run whether stop returns or
raises. The a/-side is the exact pre-change block from the current candidate.

The regression keeps the same fake server on both trees: it is running, its
`stop()` raises `RuntimeError("server stop failed")`, and its saved process has
return code `-15`. On reversal, `close()` is never called and the close assertion
fails. On the candidate the original exception still propagates, `close()` runs
once, and the exit code is recorded.
