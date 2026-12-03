# LEDGER-CLIENT-RECEIPT-FAIL-OPEN: control provenance

The adjacent patch contains the unchanged production diff of
`56459d05097b1956f88efdf5ba93cc50e8029443`, using its first parent as the
pre-image. The stored patch is the forward diff; promotion reverses it from
`ca6c462420fa84d9b680bb63bf5f4b7017b74914`. There are no pre-image adaptations.
Commit mode refused because the full reversal includes test hunks that no
longer reverse after the later native identity test was added. Patch mode
keeps every test and applies the exact production reversal.

| File under `tools/harness` | Original hunk starts (old file) | Behavior |
| --- | --- | --- |
| `ledger.py` | 989 | Classify passed-but-unmet profile verdict as unrunnable. |
| `ledger.py` | 1548 | Require recorded native client identity on both sides. |
| `ledger.py` | 2210, 2221 | Require matching profile and observed passed/failed status. |
| `ledger.py` | 2348, 2363 | Validate each supplied candidate receipt separately. |
| `ledger.py` | 3147, 3223, 3417, 3627 | Bind exact candidate receipts and compare their client identities to the negative control. |
| `regressions.py` | 505 | A named scenario cannot stand in for a full-profile verdict. |

All original production hunks are retained. The original documentation and
row registration, and every `test_regressions.py` hunk, are not reversed.

The exact registered refs fail on the production reversal: unrelated receipt
classified `green` (`test_regressions.py:59`); passed-but-unmet receipt
classified `green` instead of `unrunnable` (`:322`); missing native client
SHA not refused (`:1993`). The retained Python red is
`receipts/HarnessQuickReceiptAmendedRed/scoped-red.log` on the same HEAD.
