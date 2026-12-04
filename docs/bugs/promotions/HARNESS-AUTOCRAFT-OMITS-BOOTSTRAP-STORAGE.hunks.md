# HARNESS-AUTOCRAFT-OMITS-BOOTSTRAP-STORAGE — fix-hunk map

[Exact patch](HARNESS-AUTOCRAFT-OMITS-BOOTSTRAP-STORAGE.patch) · [Promotion receipt](HARNESS-AUTOCRAFT-OMITS-BOOTSTRAP-STORAGE.json).

Original fix `321b3a711d57bcf00ff9f5b1ba9ddb68a58e2efb`, parent
`3a764bb3a69e45de915c4239d87be30375f41f62` (the unchanged single-chest assertion).
The fix landed on the promoted tree as `0be851595f5c`.

| Original hunk in `tools/harness/backends/autocraft_qa.py` | Promoted-tree equivalent |
|---|---|
| `@@ -20,8 +20,9 @@` | Same description of total output across certified input and starter chests. |
| `@@ -69,6 +70,7 @@` | Same `_founding_storage` import. |
| `@@ -374,10 +376,19 @@` | Same `_assert_output_storage` hunk: observe both physical chests, require exactly eight bread and no hay in either. |

No production hunk was omitted or adapted. The test hunk in
`tools/harness/test_autocraft_qa.py` and the two ledger row updates are retained.

The single-chest control fails `storage_holds_exact_output` through
`tools/harness/test_autocraft_qa.py:118`; restore passes. The stopped ordinary world
showed eight bread in its starter chest. The full native profile, including cancellation,
did not pass in that run and was not repeated for this promotion.
