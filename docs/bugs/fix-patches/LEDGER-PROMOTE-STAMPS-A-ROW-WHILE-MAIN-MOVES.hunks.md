# Candidate movement control hunk

Patch SHA-256: `af102d3c34df0df9caaa4194af247b57cbdfbfd07c05dc77c25a293baaa0d076`.
Candidate: `4ae0096ce02db05ee9c65f865873525aa06d229b`.
Original fix: `0c13b59991c1c6a25407df7e3c43bd8caf72c006`;
its pre-fix parent is `410eea8f7a0544e3b2b79e219cdf1c03dec9404d`.

| File and candidate hunk | Original hunk and pre-image |
|---|---|
| `tools/harness/ledger.py`, `promote`, `@@ -3261,6 +3261,7 @@` | The call at original fix line 3291 (`@@ -3240,12 +3288,13 @@`) was added immediately before `receipt = {`. In the parent, the restored-test refusal is followed directly by `receipt = {` (lines 3240–3243). There are no removed (`-`) lines. The current context matches these original lines; no substitute check is introduced. |

The hunk isolates the ordinary core checkout's path from the movement of HEAD
through the final stamp. It leaves `_require_candidate_frozen` in place: the
separate client, client-test, and Loader promotion paths still call it and are
outside this control's scope. The original commit's tooling reversal policy,
receipt label change, documentation and test hunks are not part of this path.
No test code is reversed.

The registered Python ref fails at `tools/harness/test_regressions.py:2181`
with “a promotion must not stamp a row for a tree that moved under it” on the
reverse and passes on the byte-for-byte restore. See the
[run receipt](../../../receipts/ForwardPorts/LEDGER.md).
