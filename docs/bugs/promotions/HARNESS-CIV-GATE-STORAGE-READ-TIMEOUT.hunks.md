# Storage reply timeout: dry-run promotion evidence

The original matcher fix is in `a0c0f89026e9b1bd6b6d09fbfc54fedda2ee1d9c`.
The stored patch's `@@ -528,6 +528,15 @@ def _read_storage_container(`
reverses only the mid-line reply match in `tools/harness/backends/village_autonomy_qa.py`.
The older line-start matcher remains as the pre-image. The commit's planner
retry and dialog-close hunks and house-door navigation hunks are separate
behavior and are not reversed; the original storage matcher also has a
focused Python test with nonempty stock. No pre-image adaptation is used.

The prior full reversed scene had 28 successful storage snapshots; its sole
mid-line block reply was for furnace RecipesUsed, not storage. The focused
seed-24 scene supplies only the historical unterminated timing prefix. The
server still answers the actual `data get block 132 78 -217` request and
supplies every byte of the chest NBT. A native client opens the same chest.

- Reversal: in the retained control's `server.log:49779`, the real chest reply
  is mid-line. The production read timed out after 15.0 s. `result.json`
  records `embedded_storage_reply_read=false`; the scenario report retains
  the coordinate, the timeout and the actual reply. The Python test fails
  at `tools/harness/test_civilization_seed_qa.py:1519`.
- Restore: `server.log:48203` again contains the real reply mid-line. The
  reader returned `{}`, matching the empty chest menu (viewed in the candidate
  frame), and `result.json` records `embedded_storage_reply_read=true`.
  The same Python test passed.

The [audit](HARNESS-CIV-GATE-STORAGE-READ-TIMEOUT.audit.json) links the unmodified
red and green artifacts. `ledger promote --dry-run` ran both arms and left
the row open for independent breaker review.
