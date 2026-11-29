# A11 — two more Horizon SIGKILL continuations

**Both new rounds are accepted on the held `wt/TargetLossFix` candidate.** With the previous matched restore, `245cc68548c5` now has **3 accepted continuations**, meeting the numerical repeat requirement on that exact pin. **Release A11 is not accepted:** these are review-branch results, not evidence on an integrated release pin, and the independent persistence review is still pending. No stamp was applied.

| Round | Last durable tick → first recovered tick | Same actor→target pairs | Lowest ordinary retention in prior 10 ticks | Accepted on review pin |
|---|---:|---:|---:|---|
| Prior matched restore | 4387 → 4388 | 1,556 / 1,568 (99.23%) | 92.25% | Yes |
| New 1 | 4453 → 4454 | 1,541 / 1,556 (99.04%) | 92.25% | Yes |
| New 2 | 4365 → 4366 | 1,693 / 1,704 (99.35%) | 91.63% | Yes |

The prior fix-reverted control retained **0 / 1,517**. Both new rounds passed the same unchanged assertion: at least 85% retained and no more than 10 percentage points below the least-retentive of the ten immediately preceding ordinary ticks. Retention is the intersection of actor–target pairs at the last complete pre-cut WAL tick and the first full recovered battle image, divided by the pre-cut count. WAL identity and the battle clock were contiguous; dashboard rows were not used for this comparison.

## Independent rounds and recovery

The existing `battle-resume-first-tick-target-retention` harness scenario ran twice in slot B through `mem-run.sh -m 12G`, with fresh independent clones of the stopped seed-935 natural-site world. It ran `field-1k`, battle seed 42, 1,500 soldiers per side, 1,200 pre-stage ticks, view distance 18, with Horizon PovRed and CamSpec on private Xvfb. Slot A was not used. The source checkpoint marker and native store matched `world.sha256` before and after both runs.

The clean nonincremental server pin was `245cc68548c5-server-x86_64-unknown-linux-gnu`, full commit `245cc68548c5337d32052756eae99c1e25550b7f`, SHA-256 `9957fddd72c7b13c8c0c6ff16a2bbe062f7c2370577168ecf601b91335bfad52`. No rebuild or code changes were needed.

| New round | Actual server PID, exit | Pre-cut melee trigger | Recovered strikes observed | Units with unchanged UUID / max one-tick movement | Windups unchanged + resolved on time |
|---|---|---|---:|---|---:|
| 1 | `1000115`, `-9` | Tick 4408: 288 fighting, 1 strike | 1,550 | 2,983 / 0.405 blocks | 53 + 1 / 54 |
| 2 | `1008426`, `-9` | Tick 4306: 288 fighting, 1 strike | 1,322 | 2,983 / 0.420 blocks | 64 + 1 / 65 |

- **No repair:** the runner killed the actual PID in `server-pid.json`, kept the stopped crash copy and WAL, and reopened the same private world with `run-battle.py --recover-from-crash`. Each recovery command log contains only `battle status`, `save-all`, and `stop`. Both WAL archives reported no errors and both recoveries exited 0.
- **Custody and roles:** PovRed retained the same durable hold and donor, stayed in survival at the same position, and rejoined with exactly one iron spear, shield, iron helmet, iron chestplate, and leather item. CamSpec held no kit, stayed in spectator, and rebound to PovRed's new entity ID `5103` without a command. This is holder-kit proof, not a world-wide kit census.
- **Formations and positions:** all 3,000 roster IDs kept their regiment, file, and original rank; all 10 regiment orders and enemy-regiment assignments stayed the same. Both rounds retained the same 17 casualties. All 2,983 survivors kept their UUIDs and had a pose on each side of the WAL boundary; none moved more than one block. Maximum formation-origin movement was 0.066 blocks in both rounds.
- **Windups:** no pre-cut windup silently disappeared. In round 1, actor `1854`'s sword windup against `283` started at local tick 586 and entered `Recover` until 607 on its scheduled impact tick 596. In round 2, actor `1820`'s sword windup against `390` started at 600; the defender's WAL block `[1820, 610]` matches its scheduled impact tick 610 and the attacker entered `Stagger` until 628. The first recovered WAL contains both transitions. The supplemental strict-equality summaries flag these two entries as changed; `first-tick-windup-transitions.jsonl` and `continuation-verdicts.json` show why both changes count as continuation. No gate assertion was changed.

## Receipts

Raw receipts live under `<work>/receipts/A11Repeats/`:

- `round-1/20261129T195434-battle-resume-first-tick-target-retention-v1xz94o6/`
- `round-2/20261129T195656-battle-resume-first-tick-target-retention-oy7854po/`
- Each includes `result.json`, server and Horizon client logs, client captures, and under `battle/` the crash copy, recovery WAL, commands, and `first-tick-target-retention.json`. The corresponding `round-N.exit` and the combined `continuation-verdicts.exit` are all `exit=0`.

The prior matched restore and reversal are in `<work>/receipts/TargetLossFix/A11-HANDOFF.md`. Its restore was also checked against the custody/pose observer: 2,983 surviving UUIDs, 10/10 formation orders, and 53/53 windups unchanged. The [original three failing continuations](../A11BattleResume/FINDING.md) are not counted. See the [A11 criterion](../../docs/DEFINITION_OF_DONE.md#finite-announcement-acceptance).
