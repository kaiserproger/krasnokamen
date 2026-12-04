# CIV-GATE-BIRTHS-MILESTONE-NEEDS-NET-GROWTH — fix-hunk map

[Exact patch](CIV-GATE-BIRTHS-MILESTONE-NEEDS-NET-GROWTH.patch) · [Promotion receipt](CIV-GATE-BIRTHS-MILESTONE-NEEDS-NET-GROWTH.json).

Original preimage `56c77aa8d274108417f52e71d748ee8540f7f25d`, fixes
`79fa663e9dd32d9c454d59630ee7644bc84618fe` and
`d0fe00e6fe492e7b191e3643ef6b732f5a8e1ccd`, promoted on
`9bb2c01efa1c8b82d1b7bfcffa195d190e47f072`.

| Original changed lines in `tools/harness/backends/civilization_seed_qa.py` (`git show -U0`) | Promoted-tree equivalent |
|---|---|
| `79fa663e9`: addition after old 215; `d0fe00e6f`: old 219 | `birth_diagnostic`, line 216: distinguish a birth audit and best observed population from the required net gain; include the baseline in the maximum. |
| `79fa663e9`: old 1678 | Line 1768: append the values only when the bounded observation fails with the birth milestone missing. The hunk applies at its shifted location. |

No production hunk was omitted or adapted. The regression
`CivilizationEvidenceTests.test_bounded_birth_diagnostic_distinguishes_birth_from_net_growth`
fails at `tools/harness/test_civilization_seed_qa.py:471` on reversal: the
bounded failure loses baseline 5, peak 6, one observed birth and required
population 7. The restored ref passes. This fixes reporting only: the
population threshold, pictured-baby requirement and gameplay result are unchanged.
