# Loader receipt admission control

The patch is the exact `tools/harness/ledger.py` diff of `2632eca766e2^..2632eca766e2`, reverse-applied at its current HEAD locations without adaptation. It carries all six production hunks: receipt validation, the Loader promotion signature and receipt check, coverage of graphical refs by the receipt, proof recording, and admission in `promote`.

The original docs hunk is not executable and the `test_ledger.py` additions are kept; the proving test now executes the Loader fixture's actual test on the reversed and restored Loader trees. In `LoaderFixTests.test_promotes_a_client_surface_row_with_a_bound_graphical_receipt`, the old ledger rejects the bound receipt at `ledger.promote`, which fails the `self.fail(str(error))` assertion in `tools/harness/test_ledger.py:1092`. This tests the ledger CLI's evidence handling, not the Loader player's symptom.
