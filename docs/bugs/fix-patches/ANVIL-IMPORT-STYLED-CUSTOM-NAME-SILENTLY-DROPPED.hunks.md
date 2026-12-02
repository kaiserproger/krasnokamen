# Anvil styled CustomName import control hunk

- Original fix: `dd24526d35de8412587626a0f532537b979423a3`, reader hunk in `crates/mc-core/src/core/capture.rs`.
- Original preimage: blob `0c9069082`, whose reader accepts only `Tag::String` and stores `Some(name.clone())` in the then-current string-valued appearance.
- Fixed reader: blob `725db0e08`, which passes the whole tag to `Name::from_nbt`.
- Retained-API control: reader hunk represented by blob `6fe473c36`. Its string-only match hand-ports the original preimage behavior while retaining the current `Name` API: the patch a-side uses `Some(mc_data::Name::plain(name.clone()))` instead of the original `Some(name.clone())`. This is an explicit type adaptation, not a byte-identical preimage.
- `b6e111900af1432743a718756f3397bdacd04e4c` introduced that adapted reversal after the original fix; `664f0f723a79001df3c469e06963d898dfc85b03` restored the reader. Neither is the original fix provenance.
- Proving regression: `cargo:mc-core:core::capture::tests::an_imported_styled_custom_name_is_not_dropped`, at `crates/mc-core/src/core/capture_tests.rs:35`. A compound name is missing on the string-only control and retained on the fixed reader. The adapted control still requires an observed red run and green restore.
