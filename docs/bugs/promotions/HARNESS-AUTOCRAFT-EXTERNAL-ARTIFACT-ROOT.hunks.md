# HARNESS-AUTOCRAFT-EXTERNAL-ARTIFACT-ROOT — fix-hunk map

[Exact patch](HARNESS-AUTOCRAFT-EXTERNAL-ARTIFACT-ROOT.patch) · [Promotion receipt](HARNESS-AUTOCRAFT-EXTERNAL-ARTIFACT-ROOT.json).

Original fix `dbfbc283219e94f3b9c970d052e82ad711459c90`, parent
`956a73561145459dc0dbef1ccdbc0f6ca6b0032b`; promoted tree `0be851595f5c`.

| Original production hunk | Promoted-tree equivalent |
|---|---|
| `tools/harness/backends/autocraft_qa.py` `@@ -211,8 +211,7 @@` | `run` config replacements for `world_dir` and `plugins.directory`: serialize both absolute, per-run paths instead of making them relative to the checkout. The production hunk is unchanged; only its offset moved. |

No production hunk was omitted or adapted. The original `tools/harness/test_autocraft_qa.py`
hunk `@@ -2,16 +2,43 @@` is retained as test code, not reversed; later fixture additions mean
reversing the whole commit no longer applies.

The exact control reaches `tools/harness/test_autocraft_qa.py:38` and reports the original
external-world `relative_to` refusal; the same launch assertion is green after restore.
The test verifies config handoff with quote-bearing paths, not the rest of the native profile.
