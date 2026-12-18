# Module extraction and architecture audits

Placement: [K5 and B1](../../DECISIONS.md), [feature modules](adding-a-feature.md#new-features-are-modules).
Older receipts may name v1 crates.

## Splitting a giant module or test root

1. Move one lifecycle or contract and its private helpers, not a line quota.
   Check callers. Shared routers and helpers still used by the parent stay.
2. Script exact spans from the first `///` or `#[` through balanced braces.
   Require a unique match for each chunk; remove spans in reverse order.
3. Keep `foo.rs` as root. Declare `mod bar;` for `foo/bar.rs`, never add
   `foo/mod.rs` (E0761). Start the child with a short doc comment and
   `use super::*;`. Keep `impl` blocks; use `impl crate::path::Type` and
   absolute sibling paths since `super` now means `foo`.
4. Keep local helpers private. Use `pub(super)` only for parent/sibling users,
   `pub(in crate::path)` for types reached through existing `pub(super)` items.
5. For tests move one contiguous block byte-exactly, plus the child header.
   Register `#[path = "foo/bar_tests.rs"] mod bar_tests;` from the existing
   test root to reuse private fixtures. Never weaken or rename assertions.
6. In order: `cargo check -p <crate> --lib`, `cargo fmt --all`, harness
   `run fmt` and `run code-health`, compare sorted before/after `--list`
   outputs for registration and count, run affected scenarios, update
   architecture `file:line` pointers, then get one independent review of the
   bounded code move. [Owner review rules](../RULES.md#commits-reviews-and-publication)
   govern critical and test-only work.
7. Report files, line counts, moved symbols, visibility reasons and receipts.
   A file split keeps one compilation unit; it does not prove faster builds.

## Read-only architecture audit to ADR and plan

No code edits, Cargo or client gates.

1. Read the architecture, ADR index and prior non-goals. Sizes and dependency
   counts suggest where to look, not findings.
2. Brief read-only scouts together by area: ingress, simulation, entities,
   plugin storage, composition/world, tests/tooling, threading/waits. Use the
   code graph first. Each finding needs a violated invariant, `file:line` and
   reachable caller or consequence. Classify ownership, coupling, waits,
   durability or dead/duplicate paths. Note strengths and fix direction;
   propose no new bus, trait or crate without a concrete need.
3. Keep reports in ignored provenance. Check two or three central claims yourself.
4. Write evidence (verdict, findings, strengths), then ADR (required/absent
   dependencies, threads, durable streams and ACKs, enforcement, alternatives
   and consequences), then plan (frozen/forbidden paths, exact moves before
   behavior changes, ordered checkpoints and acceptance). Update architecture,
   index and superseded ADR links; check links.
5. One independent reviewer checks every blocking citation. Fix findings; no
   second review.

`use super::*` and transitive types hide dependencies. Schedule an explicit
dependency cut before moving; require `cargo check -p <new crate>`, not an
import search. Final save flushes before joining the journal writer. Count
streams by journal file, including plugin storage. Ordinary world/entity
decisions are write-behind; only receipt-bearing operations, flushes and
checkpoints wait for fsync.
