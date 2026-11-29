# Roofed plaza basin finding

Base `0dab6c69b11b`. SlotStall's retained trial-4 native probe (`/run/media/kaiserroman/games/solaris-work/receipts/SlotStall/README.md`, `logs/{before,dump}-trial4.log`) observed seven residents at (116.3–116.7, 69.6–69.7, 7.5), with navigation targets and paths for 24,000 ticks, but no departure. Its Builder was selected; the observed immediate failure was physical movement, not lack of assignment. This does not establish how they entered or whether assignment has other independent failures.

At base, `crates/mc-core/src/villager/brain/motion.rs:652-664,694-700` only applies the Swim lift in deep enough fluid. Its fluid-exit clearance check at 782–804 required a 0.6-block rise clear of collision and fluid; the leaf crown clips the 1.95-high body before that clearance, despite sufficient room to rise onto the rim. The path can remain committed while collision blocks it. `crates/mc-physics/src/lib.rs:1880-1889` implements the depth threshold. This change deliberately deviates from the prior vanilla-shaped villager escape rule; generic mob physics remains untouched. A blocked wet villager now checks the rise to the top of its fluid cell and actual motion still uses collision resolution.

Focused full libtest selector: `villager::brain::tests::stroll_swim_tests::resident_in_roofed_plaza_basin_reaches_an_available_worksite`. It places water, a wood rim, and leaf crown at trial-4-relative heights, gives a jobless resident an actual composter, and asserts it reaches the site and becomes a Farmer. This is a worksite/brain fixture, not an end-to-end construction Builder fixture. On base with test only, `.analysis/validation/20261129T104856-test-tza6n6os/test.log` failed at that assertion: position `[8.699999988079071, 200.62702852474925, 8.5]`, claimed site and target `(12,201,8)`, three path nodes. With production fix and identical assertion, `.analysis/validation/20261129T105140-test-d4wp19_l` passed. Test-only formatting subsequently changed no assertions. Fix-only patch: `docs/bugs/fix-patches/SETTLEMENT-RESIDENTS-TRAPPED-IN-PLAZA-BASIN.patch`.

Scoped commands, all via Main `tools/dev/mem-run.sh -m 12G`:

- `python3 -m tools.harness run test -p mc-core --lib villager::brain::tests::stroll_swim_tests` — pass, `.analysis/validation/20261129T105235-test-xyqiu3zn`.
- `python3 -m tools.harness run test -p mc-core --lib settlements::construction::` — pass, `.analysis/validation/20261129T105253-test-7vmslqo5`.
- `python3 -m tools.harness run fmt` — initially failed on fixture formatting (`20261129T105629-fmt-n86pzbjp`), corrected formatting then passed (`20261129T105657-fmt-41rp007i`).

Promotion still needs real-client evidence: observe a Builder beginning inside the copied trial-4 basin under the actual crown, an available assigned construction worksite, physical exit onto the rim, arrival at that worksite, and construction progress; capture matching before/after observations. No such live scene was run here.
