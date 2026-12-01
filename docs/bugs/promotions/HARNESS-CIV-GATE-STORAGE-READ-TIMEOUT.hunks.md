# Storage reply timeout: close-and-retry promotion evidence

The original mid-line matcher fix is `a0c0f89026e9b1bd6b6d09fbfc54fedda2ee1d9c`.
Its earlier dry-run red/green evidence remains in the
[audit](HARNESS-CIV-GATE-STORAGE-READ-TIMEOUT.audit.json). This promotion extends
the focused real-client fixture to cover the branch CivGateBreaker2 could not
exercise: a real first reply fails to reach the reader while Status covers the
view, then the post-close retry succeeds.

The stored patch now reverses only that historical embedded-prefix matcher in
`_read_storage_container`. The focused relay, retry fixture and scenario stay on
both trees (patch-omission reason b): the control must exercise the same real
server reply and fail at the row's parser assertion, not at a synthetic missing
fixture event.

The earlier fixture-only promotion was reopened: its withholding reversal left
the matcher regression green and did not control the reported 15 s symptom.
Independent `CivGateFollowupQA` also found that normal resident deliveries could
change stock during the genuine delay (2 failures / 4 completed scenes).
Commit `04adadbf9e` therefore freezes simulation before the fresh chest-menu
sample and unfreezes in `finally`; exact menu equality and the real 15 s timeout
are unchanged. Normal production `_planner_status` behavior is not frozen or
otherwise modified by this fixture correction.

Independent production-path evidence before the fixture correction: a genuine
first 15 s timeout followed by a successful `_planner_status` retry passed 1/1;
disconnect and restart interruption checks passed 1/1 each. Post-freeze variance
and the production retry reversed-control witness are being checked separately.

## Integrated candidate

At `270d70b1ef4a`, candidate probe
`20261201T101814-ledger-probe-xhg8y58j` is green: the embedded-reply Python
regression, retry-fixture regression and focused windowed-native selector all
passed. The matcher-reversal control pin is `270d70b1ef4a-7227c235`. Final
promotion evidence will be recorded in
`HARNESS-CIV-GATE-STORAGE-READ-TIMEOUT.json` only after the independent
post-freeze QA and the tool's own reversed/restored runs pass.
