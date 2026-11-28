# BlueprintCut receipt — 2026-11-29

Task D160/D161: extract `crates/mc-core/src/blueprint.rs` and its `species.rs` child into the new `crates/mc-blueprint` crate, following the shape of D128's `mc-blueprint` sample without merging that old worktree.

Base: `4121af057216e762fcee2d51784ef942089fc0fe` (`origin/main`).
Worktree: `/run/media/kaiserroman/games/solaris-work/wt/BlueprintCut`.

## Scripted move and byte identity

Source spans were obtained with `git show 4121af057216...:<path> | nl -ba` and the complete file ranges were moved with `mv`, not copied manually:

- `crates/mc-core/src/blueprint.rs`: lines **1–1711**, SHA-256 `5830924e819bccefd487a777a5e7d0824f4e94d337b02139e2651bc33aa4751c` -> `crates/mc-blueprint/src/lib.rs` at byte offset **0**.
- `crates/mc-core/src/species.rs`: lines **1–396**, SHA-256 `143b3cd2cab39648e57112887ca3f732dc78d424cf23399cd763f613e1c6a665` -> `crates/mc-blueprint/src/species.rs` at byte offset **0**.

Only the required module/call-path and visibility wrappers were added:

- `lib.rs`: `pub mod species;`, `MobCategory` imported privately from `mc_data`, public visibility for cross-crate types/methods/constants used by existing callers.
- `species.rs`: `crate::{...}` replaces `super::{...}`; `apply_food_tags` becomes public for its existing blueprint tests.
- No assertion was renamed, changed or weakened. No tests moved into the new crate; existing tests remain in `mc-core`.

The new crate uses the sample's workspace `mc-data`/`mc-script`/`serde`/`serde_json` dependency set. `mc-core` and `mc-edge` depend on `mc-blueprint`; 109 existing Rust caller files now import the new crate, with no `crate::blueprint`, `crate::species` or `mc_core::blueprint/species` path left. The old `blueprint.rs` and `species.rs` are removed.

Related repository references were migrated in the same cut: architecture/ADR paths, `xtask` split-crate code-health budget, and matrix source readers/metadata. The matrix source-only `sha256` is `7bfd6f9d038ef617aabc3cbfb68e107754c2f157de07fa0fe1f4d11c63691d89`; no matrix ID was refrozen. Generation without `--check` still refused the same pre-existing `+2` ID drift, and `matrix.generated.json` is untouched.

## Test/assertion preservation (D162)

Exact sorted test lists, obtained with `--list`, are byte-identical:

| file | lines | tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5568 (includes summary/blank) | 5566 | `4d08c97d1aa7220783633a2ec578f708d153ac113fcb798a8df857e6f79c590b` |
| `after-tests.txt` | 5568 (includes summary/blank) | 5566 | `4d08c97d1aa7220783633a2ec578f708d153ac113fcb798a8df857e6f79c590b` |

Before binary: `targets/slot-d/debug/deps/mc_core-1f6e1c7d2b4b6cc5`. After binary: `targets/slot-f/debug/deps/mc_core-37d29dd01cc9a649`. `cmp` returned success. `after-blueprint-tests.txt` lists `0 tests, 0 benchmarks`, matching the moved production modules' original zero tests.

Static scans before/after:

- all `mc-core/src/**/*.rs`: `#[test]`/`#[ignore]` attributes **5535 -> 5535**; `assert!`/`assert_eq!`/`assert_ne!` macros **27657 -> 27657**.
- moved blueprint family plus `blueprint_tests`/`species_tests`: **16 -> 16** test/ignore attributes and **93 -> 93** assertion macros.
- moved production bodies alone: **0 -> 0** test attributes and assertions.

The attempted whole-crate after test run was stopped under D162 and was not restarted. It is not used as evidence here.

## Validation actually run

All Cargo/harness commands used Main's `/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh` with the required memory limit.

- `cargo check -p mc-blueprint --lib`: PASS. The initially expected private import was fixed by making `MobCategory` a private import, not a re-export.
- `cargo check -p mc-core -p mc-edge --lib --tests`: PASS, 46.08 s; only pre-existing unused-variable warnings.
- `cargo test -p mc-blueprint --lib`: PASS, 0 tests (as before the extraction).
- `cargo test -p mc-core --lib blueprint`: PASS, **60 passed / 0 failed / 0 ignored**; 5506 filtered out.
- `cargo test -p mc-core --lib species_tests`: PASS, **5 passed / 0 failed / 0 ignored**; 5561 filtered out.
- `cargo clippy -p mc-blueprint --lib -- -D warnings`: PASS, no warnings.
- `cargo fmt --all -- --check`: PASS after formatting.
- `tools.harness fmt`: PASS; `.analysis/validation/20261128T174409-fmt-qer2_kf0/result.json` (`status: passed`, `total_count: 0`).
- `tools.harness code-health`: PASS; `.analysis/validation/20261128T174550-code-health-5c0qnl9k/result.json` (`status: passed`, 4 budget assertions true; measured cycle unchanged at 174; `mc-blueprint` added to the split budget).
- Matrix parser/source unit tests: **9 passed** (`tests.test_matrix_codegen`); source metadata reads the new paths.
- `tools.docs doclinks check`: PASS; 0 broken links, 370 pre-existing unreachable-path references unchanged.
- Release server pin: PASS, 5 m 32 s build; `/run/media/kaiserroman/games/solaris-work/pins/4121af057216-504d02cc-server-x86_64-unknown-linux-gnu-incr/krasnokamen`.

Native graphical scenario before and after used the same pinned client and template data:

- client: `/run/media/kaiserroman/games/solaris-work/pins/629c9c6c80c7-c4846bf8-client-x86_64-unknown-linux-gnu-incr/krasnokamen-client`
- data/resources/assets: `/run/media/kaiserroman/games/solaris-work/qa-armada/template-data/{data/vanilla,resources,assets}`
- command: `python3 -m tools.harness run scenario native-v2-ledger-mob-attack --client native --windowed`

Before (base server pin `4121af057216-8bace49e-server-...`): PASS, **7/7 assertions**, health `20.0 -> 16.0`; `.analysis/validation/20261128T173149-native-v2-ledger-mob-attack-wmsuwult/result.json`.

After (extracted server pin `4121af057216-504d02cc-server-...`): PASS, **7/7 assertions**, health `20.0 -> 16.0`; `.analysis/validation/20261128T181312-native-v2-ledger-mob-attack-elgg7r_u/result.json`.

Logs and exact lists are alongside this receipt. Per D162, Main owns the single full-crate/L2 correctness pass before integration.
