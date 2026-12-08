# SPAININTEG-F2-FOUNDING-OUTPOSTS — lateral survey control

Patch: [SPAININTEG-F2-FOUNDING-OUTPOSTS.patch](SPAININTEG-F2-FOUNDING-OUTPOSTS.patch), SHA-256 `1f02d36af5e4e05411c7e278f0940a8af8d236a3eb3babb52d795d194cdaa401`. The comparison uses candidate `a7e8c35285d9733c1afae0d7eb6d5ec18d5b69a4` and its fix-only reversed tree `80825f9a611781d85901bc5f77e93c8de29e84e9679d251b094319395ed67d65`.

## Origin and adaptation

`dccd363663e0da2256f597d29c62065b81fbcfff` first extends the four compass sites to lateral offsets; the exact earlier coordinate block is from `3511c5e815e857b0790f25df43fdb05f9b070bd6:crates/mc-core/src/settlements/construction_founding.rs`. Its direction uses `cursor as usize / record.households.len() % 4`, and the two coordinates have no lateral offset. The control restores those three statements byte for byte. It keeps the current local `anchor` binding for unchanged surface and claim logic, the current cursor source/write, and the current whole-household and split call paths. This is a compass-coordinate reversal, not a claim that the whole file or cadence returns to the old commit.

| Forward patch hunk in `construction_founding.rs` | Effect in the control |
| --- | --- |
| `@@ -7,6 +7,9` | Drops `SITE_STEP`, added with the lateral sweep. |
| `@@ -276,6 +279,22` | Drops `lateral_offset`, the later correct half-open ring enumeration from `b20a9fffb899b92a37b99d2da4228895abc15e84`. Its `+N/-N` and unique-corner rules have no four-point equivalent. |
| `@@ -372,10 +391,15` | Restores the original compass direction and coordinate expressions; no laterally offset destination can be admitted. |

## Kept port and proof

The source family is `7e9ad6c24`, `2195981eb`, `98eab23e3`, `a0ae2b282`. The target already carries the independent outpost work, separate survey and seed-apron authority (`dccd36366`, `b952c7543`), the whole-household split (`8f9d2b3a8`), once-per-site advancement (`e00161aea`), and cross-dimension/physical persistence fixes (`b20a9fffb`). The control does not remove the durable cursor side row, its WAL and checkpoint, resident/child custody, the apron route, or either public/test-callable API. Reversing the whole port would remove the real crash setup and corridor fixture path before their assertions. The 17 Rust compatibility refs actually passed on the narrow control, including the retained split crash drill and cross-dimension checks; those are not proofs that changing the compass coordinates fixes WAL or admission custody. The operator-created parent ref remains registered separately; it never proves the daughter.

The four surveyed symptoms turn red at their own assertions: adjacent lot expected after the four refusals, lateral lot under funded planning, duplicate fifth ring position instead of unique coordinates, and lateral split with multiple households. The native client on the funded restore observes an independent daughter at `[161,203,24]` with two split residents, without ordering or creating it, after 29,200 sprinted ticks. The same fixture with the old compass dispatch has no daughter at 40,000 and fails `f2_autonomous_daughter_became_visible_contains_0`; the initial parent, bank blocks and builder readbacks pass. Earlier runs with missing bank capacity or insufficient house stock are not controls.

The [canonical receipt](SPAININTEG-F2-FOUNDING-OUTPOSTS.json) records four Rust and one native daughter red, 18 unchanged compatibility greens, and a green restore for all 23 refs. The full existing operator-house profile passed founding, L1, L2 and L3 on both arms. The independent 400-second diagnostic stopped during L2 and is not used as a passing profile.
