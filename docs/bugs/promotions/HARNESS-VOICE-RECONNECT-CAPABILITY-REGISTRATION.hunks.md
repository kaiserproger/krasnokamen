# Voice reconnect verdict control

The patch is the exact `tools/harness/backends/screens_voice_qa.py` diff of `0857a48c5^..0857a48c5`, reverse-applied to `voice_leg` at its current HEAD location. Its single production hunk restores the inline predicate from the real pre-image with no adaptation. The historical ledger and gate docs are not executable; the test additions are kept and now call the `voice_leg` entrypoint that exists on both trees.

The proving ref is `ScreensVoiceHelperTests.test_voice_reset_allows_fresh_capability_registration_only_after_reconnect`. Its `assertIs` in `tools/harness/test_screens_voice_qa.py:176` expects `True` for a cleared disconnect and independently advertised registration on a quiet server. The restored inline predicate returns `False` on precisely that case. Supporting cases still require absent microphone HUD, listening and server support.
