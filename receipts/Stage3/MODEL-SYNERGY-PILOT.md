# MODEL-SYNERGY pilot — actual routing, models, fallbacks, outcomes (2026-11-30)

Applied the research (MODEL-SYNERGY-20261130.md) to the existing queue only:
no in-flight model changes, no duplicate implementations, no re-run of green
checks, no acceptance weakening. Model identity is verified from session JSONL
(model_change + resolvedModelIsFallback + the vote's provider/model), never
from the agent alias.

## Routing used on today's queue

| Task class | Author (verified model) | Independent reviewer (verified) | Outcome |
|---|---|---|---|
| Battle cold-recovery fix 245cc68548c5 | OpenAI Sol | **Kimi k3** (opencode-go, fallback=false) | review pass; merged, 3/3 SIGKILL continuations; ledger row remains open after blocked independent QA |
| Styled names 270d78001514 | OpenAI | Kimi k3 | pass; merged |
| Pack-reload tags 31af4a946 (client) | OpenAI | Kimi k3 | pass; client main d0bddba9 |
| Cavalry detour/run-out cd524ca56 | OpenAI | Kimi k3 | **changes** — partial fix shown by ≥45° windows; code later merged with flank retention in `977366e54`, row remains open |
| Basin escape aab173f14 | OpenAI | Kimi k3 | pass; re-landed (content had been reverted) |
| Cavalry flank retention 1fba56a5f | OpenAI Sol | Kimi k3 | pass; merged |
| Clip-step steering yaw a33be6bd4e | OpenAI Sol | Kimi k3 | pass; merged |
| Withdrawal/catch-up 1916514ab | OpenAI Sol | Kimi k3 | pass; merged |
| QA observer EntityState d87bbc6a1 | OpenAI Sol | Kimi k3 | pass; merged |
| mc-entity-motion cut a89fb828 | OpenAI Sol | Kimi k3 | pass; pre-publish hold honored |
| mc-plants cut 4dbabb3f0 | OpenAI Sol | Kimi k3 | pass; reviewer declined to verify two unverified numbers explicitly |
| Cavalry R3 5d44bc7f9a | OpenAI Sol | **blocked**: Kimi 429 (5h limit, ~2.5h), Mistral 402 budget, Claude 403 verification_required, DeepSeek 400 region | held unmerged, QA continued |
| QA/breaker lanes (battle, camera, datapack) | OpenAI Terra + Kimi k3.1-pro (worker-kimi) | n/a (QA not review) | real findings: missing-recorder P1, 3 jigsaw harness P1s, EntityState observer artifact, rendered cavalry residuals |
| Implementation lanes | OpenAI Sol + worker-kimi (kimi-code/k3.1-pro) | — | worker-kimi intermittent 400 tokenization on 2 lanes → moved to Sol, work preserved |

## What worked
- OpenAI implementation + **Kimi cross-vendor review** is the productive
  pairing: 10 verified passes and one `changes`. The cavalry review caught a
  partial fix. The Plants verdict was a `pass`; the reviewer did not independently
  confirm two test counts, which are recorded in the lane's test logs.
- Kimi's independent QA captured rendered yaw and flagged a saddle anomaly.
  An OpenAI Sol follow-up traced the anomaly to the QA observer dropping compact
  EntityState records and demonstrated remount on the unchanged server.
- Recording exact provider errors prevented disguised substitution: Sol fallback
  votes were invalidated once (A11-REVIEW-INVALID.md) and never reused.

## Limits recorded (no account/settings changes)
- Claude: 403 `verification_required` (account verification gate).
- DeepSeek: 400 model hosted outside EU/US (region setting not ours to change).
- Kimi reviews: 429 5-hour usage limit at ~16:30 UTC (~2.5h reset).
- Mistral: 402 vibe budget exhausted.
- worker-kimi implementation: intermittent 400 tokenization failed (2/6 lanes).

## Owner quota context (2026-11-30/12-01)
- Kimi Code: 69% monthly quota left (31% spent in two days, reset in 28d6h);
  which account maps to this host is UNVERIFIED — do not assume.
- Applied: batch required reviews instead of re-reviewing, no repeated green
  gates, no duplicate implementations, no status-chatter spawns, and no spending
  of resets. Running checks are never interrupted for quota reasons (the
  cancelled SKIP re-probe was a redundant green check, not an active proof).

## Pilot dispositions
- Cross-vendor review is REQUIRED but cannot always be satisfied: when all
  non-OpenAI channels are unavailable, the merge waits (current: cavalry R3 +
  slow-2125 candidates), while QA (not review-bound) proceeds on candidates.
- No permanent vendor stereotypes: QA and implementation run on whichever
  channel is available and suited; review stays cross-vendor or blocked.
- Cost control: no panels on small edits; single targeted reviewer per change;
  breakers batched by area; no repeated green gates (datapack re-probe cancelled
  on advisor's stop; retained green receipt reused instead).
- Quota metric (counts only, no inferred time/quota saving): one duplicate SKIP
  probe cancelled; one retained green native receipt reused for two rows.
