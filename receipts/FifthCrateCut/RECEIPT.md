# FifthCrateCut receipt — 2026-11-29

Base: `87369ff181de1774feb92f81de2164410389cc5b` (`main`). Branch/worktree: `wt/FifthCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/FifthCrateCut`.

## Selected unit and boundary

The fifth content slice is the bounded book-content encoder, `books::replacement`. ADR 0021 already identifies it as a pure leaf: the original stack, item registry, pages, optional title and explicit author produce a replacement or refusal using only `mc-data` and `mc-nbt`. It names no `TickState` or other core runtime owner. The existing seven-test book family covers UTF-16 limits, component replacement, inventory custody, lectern round trips, opening and persistence.

The new crate is `crates/mc-books`; `mc-core` is its only direct consumer. `tick::book_actions` retains session/alive/spectator/slot checks, custody-floor validation and authoritative inventory publication. Both production and test callers now use `mc_books::replacement`; the old `books` module and every live old path are gone, with no compatibility re-export. The seven tests remain registered under `mc-core::tick::book_actions::tests`, so `mc-books` registers zero tests of its own.

`docs/ARCHITECTURE.md` names the new owner, ADR 0021 names `crates/mc-books/src/lib.rs`, and the `items.books` matrix source points to that file. The crate joined the existing split-crate code-health counters.

## Scripted span and byte identity

The whole coherent module was backed up at `/tmp/FifthCrateCut-books.rs`, measured as one exact span with one occurrence and balanced braces (9/9), then moved with `git mv`; no body was hand-copied or rewritten. `before-books-span.json` and `move-proof.json` record the measurements and normalized comparison.

- `crates/mc-core/src/books.rs` **1–64** -> `crates/mc-books/src/lib.rs` **1–64**.
- Original span **2,212 bytes**, SHA-256 `e1ee010c3d87ced21c041fdff12e55159100b5c25c704978368f1e9fddd773df`; final moved file **2,205 bytes**, SHA-256 `0ac1a965ab79a7c8a358f7e64c20373359f9f3c6b6d80854a8c18841f7c3f578`.
- Reverting only the required `pub fn replacement` -> `pub(crate) fn replacement` visibility change reproduces the original file byte-for-byte. Private implementation details remain private; no `pub(super)` was needed.
- No statement, expression, test or assertion changed. The moved code retains its two pre-existing `unwrap`/`expect` calls and adds **zero** `unwrap`, `expect` or `panic!` constructs (`new_unwrap_expect_panic: 0`).

## Before/after registration and assertions

Both lists used `cargo test -p mc-core --lib -- --list | sort`, with `pipefail` and Cargo's own exit status recorded.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,590 | 5,588 | `193d2180f0e1aa89559ad727bc5f8b826173a120006846ad0df8f55bbffe4125` |
| `after-tests.txt` | 5,590 | 5,588 | `193d2180f0e1aa89559ad727bc5f8b826173a120006846ad0df8f55bbffe4125` |

`cmp before-tests.txt after-tests.txt` returned zero (`test-list-cmp.status`). Static scans in `before-counts.json` and `after-counts.json` preserve all **5,599** test/ignore attributes and **27,794** assertion macros across `mc-core/src`; the book family preserves **7** tests and **33** assertion macros.

The baseline `cargo test -p mc-core --lib 'tick::book_actions::tests::'` passed **7**, failed **0**, ignored **0**. The same post-cut filter passed **7**, failed **0**, ignored **0**.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; adjacent `.status` files contain each command's own exit status. No whole-crate suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-books --lib`: PASS; `check-mc-books.log`.
- `cargo check -p mc-core --lib --tests`: PASS; `check-consumers.log`. The existing unrelated `settlements/construction.rs:1709` unused-variable warning remains.
- `cargo test -p mc-books --lib`: PASS, **0 tests**; `test-mc-books.log`.
- `cargo test -p mc-core --lib 'tick::book_actions::tests::'`: PASS, **7 passed / 0 failed / 0 ignored**; `after-books-tests.log`.
- `cargo fmt --all`: PASS; `cargo-fmt.log`.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T093157-fmt-eijrg9wi/result.json`; outer log `fmt.log`.
- `python3 -m tools.harness run code-health`: PASS; `.analysis/validation/20261129T093215-code-health-g9d2gkq0/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-books --lib -- -D warnings`: PASS, no warnings; `clippy-mc-books.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken**, 416 unreachable path references, 522 files; `doclinks.log`.
- `git diff --check`: PASS on the final scoped tree.

The workspace formatter also rewrote two pre-existing settlement files and the large generated matrix YAML. Those unrelated formatter-only hunks were restored to HEAD; the matrix retains only its one-line book source update. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review.
