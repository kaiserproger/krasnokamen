# Storage reply timeout: close-and-retry promotion evidence

The original mid-line matcher fix is `a0c0f89026e9b1bd6b6d09fbfc54fedda2ee1d9c`.
Its earlier dry-run red/green evidence remains in the
[audit](HARNESS-CIV-GATE-STORAGE-READ-TIMEOUT.audit.json). This promotion extends
the focused real-client fixture to cover the branch CivGateBreaker2 could not
exercise: a real first reply fails to reach the reader while Status covers the
view, then the post-close retry succeeds.

The stored patch reverses only the four-line first-reply withholding branch in
`StorageReplyLog._relay`. The control therefore retains the old relay behaviour:
every real server reply reaches the log. The `drop_next_reply` setup field and
`withheld` evidence list stay in the control as kept API used by the retained
regression and scenario (patch-omission reason b); they do not synthesize a
failure. With the forwarding branch reversed, the covered first read succeeds,
so `storage_retry_after_close` is false instead of proving a timeout followed by
a retry. The new Python regression likewise goes red because no reply is
withheld.

Open-chest, closed-chest and successful Status-covered reads run before the
failure injection and stay green in both trees. The retry assertion additionally
requires exactly one withheld real server reply, a closed screen and retried
stock equal to the client menu. The mid-line parser and its existing Python
regression are unchanged by this patch; that parser check is retained in
`regression` but excluded from `proving_refs` because it must remain green on
this fixture-only control.

## Observed pair

The promotion receipt is `HARNESS-CIV-GATE-STORAGE-READ-TIMEOUT.json`.

- Control `20261201T072552-civilization-seed-qa-ph94bv4c`: the open, closed and
  covered assertions were true, the covered first read returned `{}` without a
  timeout, and `storage_retry_after_close` was false. The new Python regression
  failed at `tools/harness/test_civilization_seed_qa.py:1407` because its
  withheld-reply list was empty; the unchanged mid-line parser regression stayed
  green.
- Restore `20261201T072720-civilization-seed-qa-ehokokn8`: the same baselines
  were true, the first covered read timed out after 15.0 s with the real chest
  reply retained in `withheld_raw_reply`, Status was closed, the retry returned
  the menu-equivalent `{}`, and `storage_retry_after_close` was true. Both Python
  regressions passed.
- Variance: the pre-promotion candidate `20261201T070328-civilization-seed-qa-vdw690am`,
  the promotion restore, and `20261201T072954-civilization-seed-qa-pmb1i2s0`
  passed the retry assertion and all three baselines (3/3).
