# Storage route-progress review — Sol

Verdict: changes for b8e4fc0f3cca83fb8fc76e864a1f68436e31514e.

Actual writer verified from session JSONL: openai-codex/gpt-6.2-sol, resolvedModelIsFallback=false; model_change timestamp 2026-12-01T13:28:21.028Z. Cross-vendor from worker-kimi implementer.

Blocking finding: route_progress accepts any committed route. A project-bound builder alternating Panic flee and return can reset watch.idle without completing construction work, recreating the original zombie-loop recovery failure. Qualify progress to this project's work/supply route and test that panic/return recovery still releases.

Additional boundaries noted: off-shift first-pass path state and changed-geometry/waypoint cases deserve precise coverage; ordinary motion baseline semantics otherwise match the predicate.

## Re-review of 0e9c961d1d

Verdict: changes. Actual writer re-verified as openai-codex/gpt-6.2-sol with no fallback.

Panic exclusion and pause-not-reset logic are accepted, including exact third-cycle release coverage. Blocking issue: `project_route → selected_target → site_target` can rerun A* with fresh cache/vector/Budget outside the tick's shared budget. The watchdog must read the already-committed route destination without calling `site_target` or `walks`.

Evidence correction: tick 98940 had progress_len=40 (not 46; that was tick 98900), so the live comparison is 38<40.

## Re-review of d92f45fc88

Verdict: changes. No-A* committed-intent validation, panic exclusion, paused idle and transient persistence/WAL handling are accepted. Serde skip/default None requires no format version or appearance_changed change.

Remaining boundary: at idle=2980 a builder can arrive with an empty path and be released before building::tick gets its first ordinary placement attempt in the same tick. Add an arrival-before-placement regression; a genuinely stopped route must still release after that attempt.

## Re-review of e6f5c667e5

Verdict: changes. The single-project placement test passes, but one-watch grace does not guarantee the target project's real admission. With eight projects, one admission per four ticks and a 20-tick watch cadence, index 7 can wait 28 ticks and lose grace at +20 before any attempt. Empty-path supply arrival is also excluded by collecting_material and can be released before ordinary fetch. Tie recovery to the target project's actual placement/fetch admission, or correct recovery/admission ordering; preserve paused idle and stopped-route release.

## Re-review of 15615a3c72

Verdict: changes. Pending survives unrelated admissions and successful fetch resets idle correctly. However `note_admission` currently fires before `executor::recover` can return early: a recovery-only admission that leaves the project active can mark Complete without reaching fetch or placement, so the next watch releases before a real work attempt. Recovery-only/non-work early returns must leave Pending intact; only the actual work/fetch path completes the barrier.

## Final desktop re-review of 7b4c445b1d

Verdict: pass. Actual writer verified from the migrated session JSONL at `host-migration-20261201.s7KWM6/2026-11-22T09-53-40-699Z_01a202ac-fb5b-7569-aa6a-6b0797c3e61a/StorageRouteReviewSol.jsonl`: `openai-codex/gpt-6.2-sol`, `resolvedModelIsFallback=false`, final assistant messages at 2026-12-01T16:36 UTC.

Recovery-only admission no longer consumes Pending; only actual fetch/placement completes it. Pending is bound to the ready incumbent UUID and clears when that builder disappears, is rebound or becomes ineligible. Paused idle, panic exclusion and no-A* behavior remain intact. The runtime-only `work_navigation` field is serde-skipped and zeroed in the WAL image; no serialized format change. Reviewer read the red controls and green 27/27 stall and 90/90 admission receipts but did not rerun tests. Documentation nit: update the row's stale 25/25 wording to 27/27 during closeout.
