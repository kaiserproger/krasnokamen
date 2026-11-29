# F5 paid-resident construction: fix-only control

`SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION` remains **open**. No promotion
was run. Both sides used main `39ca95138f8a054085188e1764d239efec2549d7` in
`wt/F5Control`, its local vanilla fixture, and the unchanged registered ref.

The [patch](../../docs/bugs/fix-patches/SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION.patch)
reverses only the canonical carry read/plan and bank fallback in
`plugin_structures/settlement_builds.rs`. The seven-argument `pickup_point`
(and all other signatures and test code) stays intact. See the
[hunk map](../../docs/bugs/fix-patches/SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION.hunks.md)
for exact preimage lines and retained API. Patch SHA-256:
`45ce85fd02c4d8ad63bf6d61715b4d5e936b6348bf0c2a55eb094cedf1eddd47`.
`git apply --check` passed on the reversed tree; `git apply -R --check`
passed on the restored tree. The two source blob IDs below are the patch's
old and new index IDs; the restored source matched the HEAD blob exactly.

```sh
/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh -m 12G \
  cargo test -p mc-core --lib \
  settlements::construction::culture_tests::spanish_blueprints_finish_through_paid_resident_construction \
  -- --exact --nocapture
```

| Side | `settlement_builds.rs` blob | Compile | Test result |
|---|---|---|---|
| Reversed | `d0630219848d78a01e5f9b1cb4eefee7f357783f` | Finished test profile | Exit **101**, 0 passed, 1 failed in 4.83 s (5590 filtered). `construction_tests.rs:448:5`: `spanish_church · level 1 · 85%`; **268/314 blocks**. |
| Restored | `43e3053c41d91c3af44b782fc25207b55fcb578f` | Finished test profile | Exit **0**, 1 passed, 0 failed in 2.06 s (5590 filtered). All five blueprints completed; their projects were empty and building/culture assertions passed. |

At the red completion bound, the report listed 1 bell, 19 calcite and 26
terracotta still needed, but said `Materials ready; builder collecting and
placing.` Next cell `[3, 206, 5]`, next material `(item_id=11, count=1)`,
builder `[1.5, 201.0, 4.5]`, all eight carry slots empty. The green harness
prints no intermediate counts; its unchanged completion/placement checks are
the observation on that side.

The reversed tree emits an unused `carry` warning: that argument must remain
for the kept API, but the real preimage shadows it with the row load. Both
runs emit the base's unused `record` warning in `construction.rs`. Neither
warning prevented compilation.

Raw logs are in the lane's external receipts directory
`/run/media/kaiserroman/games/solaris-work/receipts/F5Control/`:

| Log | SHA-256 |
|---|---|
| `control.log` | `02655077a114d98e9a7ec733e0358f17d90051c5a445b3c49d64af14f50ce898` |
| `restored.log` | `1a8642e863c2e69df7fd943f5b5930d83779213953b2b79da8ab4258f13914ba` |
