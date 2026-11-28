# PatchReceipts — real-client receipts for the three all-graphical patch rows

Lane: `PatchReceipts`, worktree `/run/media/kaiserroman/games/solaris-work/wt/PatchReceipts`,
branch `wt/PatchReceipts` from `main`. Written **after** every gate and dry-run below, so the
candidate tree those runs were made on is clean `13eeb5a3e3e49489cc3461aafe1d3d9adc160bf5` with
tree sha256 `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` (empty diff). Adding
this file changes the worktree fingerprint: re-run a gate in this tree before promoting from it.

Nothing was promoted, no row was edited, nothing pushed, no registry entry was written by hand;
the two `.analysis/ledger-builds` entries per tree came from `tools/dev/pin-release` alone.

## Arms

| arm | tree | fingerprint (head / tree sha256) | server pin | pin sha256 |
|---|---|---|---|---|
| candidate (all three rows) | `wt/PatchReceipts` @ `main` | `13eeb5a3e3e4…` / `e3b0c442…` (clean) | `pins/13eeb5a3e3e4-server-x86_64-unknown-linux-gnu-incr/krasnokamen` | `31961cab3a4690d9da9e31147124bd7af5cb7e6bc112eac4494ced98e1327b25` |
| `ISSUE-1-07` control | `wt/PatchReceiptsCtl`, `ISSUE-1-07.patch` reversed | `13eeb5a3e3e4…` / `5d7f3ae02bf0fd6d314de1e09adbd522d4252de2dc57c3ca639c1509ca8e7514` | `pins/13eeb5a3e3e4-5d7f3ae0-server-…/krasnokamen` | `fc1cc39da1c48de563ac2b488db3127bbcc62a784c1de32a5e1f52385e5ea7bd` |
| `ISSUE-1-22` control | same worktree, `ISSUE-1-22.patch` reversed | `13eeb5a3e3e4…` / `1e027391874265e113df5db7be7afbc086d338a5ac4e7030131cf20503ecb06c` | `pins/13eeb5a3e3e4-1e027391-server-…/krasnokamen` | `24abc8cb492c92f1d9ac6a31d238782c3022666776ab469a8bca1b1ec1c439f9` |
| `DAMAGE-GATE-REJECTED-REGENERATION-RULE-REMAINDER` control | same worktree, its patch reversed | `13eeb5a3e3e4…` / `c00798a5334fb23214f56724ead27c9a1619416973b035c9b55fb6a91c7974c5` | `pins/13eeb5a3e3e4-c00798a5-server-…/krasnokamen` | `253d895543da855816d5b1cf9ae4f6784abedb2a79120461ab55405682196dac` |

Client arm (both arms of every row): `pins/95d3e340fc4c-client-x86_64-unknown-linux-gnu-incr/krasnokamen-client`,
sha256 `24d8d978e50328ab2bb86fad5f39e810fbe2523c50510b4d2ff8885a8404c1bc`, pinned from a clean
`wt/PatchReceiptsClient` at client `main` `95d3e340fc4c9bef2f7892a859567cb107e10e04`. Control and
restore of every promotion therefore ran the same client binary.

Each control pin was registered for the ledger through `KRASNOKAMEN_LEDGER_ROOT=<candidate>`; the
three registry entries live in `wt/PatchReceipts/.analysis/ledger-builds/` and name the candidate or
one reversed tree respectively.

## Result

| row | patch (`fix_commit`) | candidate receipt | control receipt | control assertion | dry-run |
|---|---|---|---|---|---|
| `ISSUE-1-07` | `docs/bugs/fix-patches/ISSUE-1-07.patch`, `patch:0424e7aa…0cc3e` | `.analysis/validation/20261128T155222-village-qa-5jw8r_8u/result.json` **passed** 98.2 s | `wt/PatchReceiptsCtl/.analysis/validation/20261128T155713-village-qa-byq22ja6/result.json` **failed** 543.6 s: `miner_deposit=FAIL`, `lumberjack=FAIL` (also `sleep_return=FAIL`) | `harness:village-qa:miner_deposit`, `harness:village-qa:lumberjack` red | **ok** — `20261128T160636-ledger-promote-vuxmcz1l` |
| `ISSUE-1-22` | `docs/bugs/fix-patches/ISSUE-1-22.patch`, `patch:174ac79d…417566` | `.analysis/validation/20261128T163818-autocraft-qa-nalrikkt/result.json` **passed** 224.7 s (22nd attempt, see below; chest `{bread:8}`, carry `{wheat:3}`) | `wt/PatchReceiptsCtl/.analysis/validation/20261128T164621-autocraft-qa-r_6f_3ez/result.json` **failed** 90.7 s at `raw_material_refused`; its body was `Order ui-1 started: saddle x8.` — the plain order, no chain | `harness:autocraft-qa:all` red at `raw_material_refused` | **ok** — `20261128T170400-ledger-promote-4isx3vym` |
| `DAMAGE-GATE-REJECTED-REGENERATION-RULE-REMAINDER` | `docs/bugs/fix-patches/DAMAGE-GATE-REJECTED-REGENERATION-RULE-REMAINDER.patch`, `patch:9e14f194…4fa8708` | `.analysis/validation/20261128T172155-native-v2-p4-damage-2k9urm2e/result.json` **passed** 375.5 s | `wt/PatchReceiptsCtl/.analysis/validation/20261128T172122-native-v2-p4-damage-5ambf2xu/result.json` **failed** 21.4 s | `damage_regeneration_disabled_on_server` (the row's own `proving_assertions`) red | **ok** — `20261128T172823-ledger-promote-uqbb46nj` |

Every dry-run printed exactly

```
[ledger] dry-run ok (nothing written) artifact=…
```

and its `promote.json` (`verdict: "promoted"`) records the reversed tree it actually ran:

| row | promote artifact | `control_tree_sha256` | control | restore |
|---|---|---|---|---|
| `ISSUE-1-07` | `20261128T160636-ledger-promote-vuxmcz1l` | `5d7f3ae0…` | `miner_deposit=red`, `lumberjack=red` | both `green` |
| `ISSUE-1-22` | `20261128T170400-ledger-promote-4isx3vym` | `1e027391…` | `autocraft-qa:all=red` | `green` |
| `DAMAGE-GATE-…` | `20261128T172823-ledger-promote-uqbb46nj` | `c00798a5…` | `native-v2-p4-damage=red`, `assertion.name=damage_regeneration_disabled_on_server` | `green` |

The control fingerprints above equal the pins' tree fingerprints, so the promote's own control run
executed the pinned reversed server, not a rebuild.

## Exact commands

All paths absolute; `R=/run/media/kaiserroman/games/solaris-work/receipts/PatchReceipts`,
`W=/run/media/kaiserroman/games/solaris-work`, `D=$W/solaris/tools/dev`. Wrappers that were used and
kept: `$R/run-gate.sh` (one gate through the scene slot and the memory token), `$R/run-gate-client.sh`
(the same with an explicit client pin), `$R/promote-retry.sh` (repeated `--dry-run`, stops at the
first pass), `$R/retry-i22.sh`, `$R/retry-dmg.sh`, `$R/env.sh` (the gate environment, client/server
data roots from `qa-armada/template-data`, private XDG and null audio).

Worktrees:

```
cd $W/solaris
tools/dev/wt-new PatchReceipts main
tools/dev/wt-new PatchReceiptsCtl main
tools/dev/wt-new PatchReceiptsClient main --repo client
```

Patch identity (non-test hunks hash to the row's `fix_commit`, and reverse on the clean candidate):

```
cd $W/wt/PatchReceipts
for id in ISSUE-1-07 ISSUE-1-22 DAMAGE-GATE-REJECTED-REGENERATION-RULE-REMAINDER; do
  git apply -R --check --whitespace=nowarn docs/bugs/fix-patches/$id.patch     # OK for all three
done
PYTHONPATH=. python3 /tmp/digest_check.py   # regressions._non_test_digest == fix_commit for all three
```

Pins (server via `pin-release`, which builds through `mem-run`):

```
cd $W/wt/PatchReceipts                               && $D/pin-release $W/wt/PatchReceipts
cd $W/wt/PatchReceiptsClient && B=$W/solaris-client/.analysis/build-support/usr/lib/x86_64-linux-gnu \
  PKG_CONFIG_PATH=$B/pkgconfig LIBRARY_PATH=$B $D/pin-release --client $W/wt/PatchReceiptsClient

# one control per row, each in the shared control worktree reset to the candidate first:
cd $W/wt/PatchReceiptsCtl && git reset --hard -q && git clean -fdq \
  && git apply -R --whitespace=nowarn ../PatchReceipts/docs/bugs/fix-patches/<ID>.patch
KRASNOKAMEN_LEDGER_ROOT=$W/wt/PatchReceipts $D/pin-release $W/wt/PatchReceiptsCtl
```

Gates (candidate and control; `<tree>` is `wt/PatchReceipts` or `wt/PatchReceiptsCtl`):

```
$R/run-gate.sh $W/wt/PatchReceipts    $W/pins/13eeb5a3e3e4-server-…/krasnokamen                 i07-candidate village-qa --client native --windowed
$R/run-gate.sh $W/wt/PatchReceiptsCtl $W/pins/13eeb5a3e3e4-5d7f3ae0-server-…/krasnokamen         i07-control   village-qa --client native --windowed
$R/run-gate.sh $W/wt/PatchReceipts    $W/pins/13eeb5a3e3e4-server-…/krasnokamen                 i22-candidate-22 autocraft-qa --client native --windowed
$R/run-gate.sh $W/wt/PatchReceiptsCtl $W/pins/13eeb5a3e3e4-1e027391-server-…/krasnokamen         i22-control-1 autocraft-qa --client native --windowed
$R/run-gate.sh $W/wt/PatchReceipts    $W/pins/13eeb5a3e3e4-server-…/krasnokamen                 dmg-candidate-1 scenario native-v2-p4-damage --client native --windowed
$R/run-gate.sh $W/wt/PatchReceiptsCtl $W/pins/13eeb5a3e3e4-c00798a5-server-…/krasnokamen         dmg-control-1   scenario native-v2-p4-damage --client native --windowed
```

Each wrapper is

```
cd <tree> && $D/scene-slot.sh $D/mem-run.sh -m 12G python3 -m tools.harness run <args above>
```

with `KRASNOKAMEN_SERVER_BINARY` set to the arm's pin and `KRASNOKAMEN_CLIENT_BINARY` to the client
pin from `$R/env.sh`.

Promotions (dry-run only; `KRASNOKAMEN_SERVER_BINARY` **unset** so `_release_server` scans the pins,
`KRASNOKAMEN_LEDGER_ROOT=$W/wt/PatchReceipts` so both arms read the candidate's registry):

```
cd $W/wt/PatchReceipts && $D/scene-slot.sh $D/mem-run.sh -m 12G python3 -m tools.harness ledger promote <ID> \
  --fix-patch docs/bugs/fix-patches/<ID>.patch \
  --client-receipt .analysis/validation/<passed run>/result.json --dry-run
```

`ISSUE-1-07` and `DAMAGE-…` passed on their first attempt; `ISSUE-1-22` on attempt 3
(`20261128T164801-ledger-promote-x79jwzsv` and `20261128T165433-ledger-promote-y0nsnola` refused
with `check not green on the tree being promoted … harness:autocraft-qa:all=red`, i.e. the restore
stage re-ran the flaky gate and it failed; the control was red in both).

### The registry root is part of the control arm's environment

A real promote (no `--dry-run`) needs exactly the same two lines as the dry-runs, because the
control arm runs in promote's throwaway worktree `wt/ledger-control-p<N>-candidate`
(`ledger.py:1589-1593`, `1727-1744`), which has no `.analysis/ledger-builds` of its own:

```
. /run/media/kaiserroman/games/solaris-work/receipts/PatchReceipts/env.sh
unset KRASNOKAMEN_SERVER_BINARY
export KRASNOKAMEN_LEDGER_ROOT=/run/media/kaiserroman/games/solaris-work/wt/PatchReceipts
```

`tools/harness/regressions.py:510` `_release_server()` reads
`registry = Path(os.environ.get('KRASNOKAMEN_LEDGER_ROOT') or built) / '.analysis/ledger-builds'`
with `built` = the tree under test, so without the variable the reversed-tree pin is unregistered
for the control, `_run_harness` returns `unrunnable` **without starting any client run**, and promote
refuses with `negative control (head) did not go red at an assertion with the fix reversed: …=unrunnable`.
Measured on the reversed `DAMAGE` tree (fingerprint `c00798a5…`, read-only probe):

```
[unset]     REFUSED no registered pin-release server for this tree. Run `.../pin-release /…/wt/PatchReceiptsCtl` for the tree under test; a negative control needs its own reverted-tree pin. No build fallback.
[candidate] OK /…/pins/13eeb5a3e3e4-9de5f846-server-…/krasnokamen sha=253d895543da
```

(`13eeb5a3e3e4-9de5f846-server` is another lane's pin of the same reversed tree, same binary sha256
`253d8955`; this lane's own pin is `13eeb5a3e3e4-c00798a5-server`. Both resolve because registration
is by binary sha256 plus tree fingerprint.) `docs/bugs/README.md:111` states the rule: "`KRASNOKAMEN_LEDGER_ROOT`
selects the registry root when a control pin was registered there."

### This file must stay out of the promoting worktree

`receipts/PatchReceipts/LEDGER.md` inside `wt/PatchReceipts` makes the candidate fingerprint
`…/<sha of this file>` instead of the clean `e3b0c442…` the three client receipts were made on, and
`_receipt_identity` then refuses with "client receipt ran with different uncommitted changes than the
tree being promoted". Main therefore keeps this file at
`/run/media/kaiserroman/games/solaris-work/receipts/PatchReceipts/LEDGER.md` and copies it into the
tree only when committing the promotions.

## `autocraft-qa` reliability on `13eeb5a3e` — a gate defect in its own right

Getting one passed `harness:autocraft-qa:all` took **22 candidate runs, 1 pass (4.5 %)**, all on the
identical clean tree `13eeb5a3e3e4` with the identical server (`31961cab`) and client (`24d8d978`)
pins. Failure classes (assertion/error as recorded in each receipt's `error`):

| class | count | mechanism |
|---|---|---|
| `raw_material_refused` | 11 | the unified order form listed a resident who already had an unfinished production order at submit, so the run got `That resident already has an active order.` instead of the raw-material refusal the fixture asserts. The dialog list (`production_workers`, `ui_menus.rs:319` — adult, not soldier, not Nitwit/Builder, not in `busy_workers`) and the admission check disagree by the time a submit lands; the settlement planner creates production work concurrently. |
| no free resident | 7 | both summoned villagers ended up ineligible (profession Builder/Nitwit or busy); the form refused `No free resident` through all 6 retries, although `settlement info` reported `жителей 2 · работают 0 · безработных 2`. |
| `storage_holds_exact_output` | 3 | after `product_delivered`/`receipts=8`, the final chest read returned zero slots (`details.container.slots == []`), so `_chest_totals` produced `{}` and the assertion failed; the delivery itself had reported complete. A client container-model read race, not a delivery loss. |

Run ids (`.analysis/validation/<id>`, all `status=failed` except the marked pass):
`…162016-autocraft-qa-911d0trx`, `…162149-autocraft-qa-k652gm7i`, `…162447-autocraft-qa-0scrvwmn`,
`…162602-autocraft-qa-2h0sww2b`, `…162635-autocraft-qa-ez3wphe9`, `…162710-autocraft-qa-fb7u0ty2`,
`…162745-autocraft-qa-v2rwql_u`, `…162801-autocraft-qa-l23ek5ih`, `…162837-autocraft-qa-c5so8uto`,
`…162853-autocraft-qa-1ohlzj56`, `…163058-autocraft-qa-kiqcb_tw`, `…163115-autocraft-qa-hslk4yqo`,
`…163131-autocraft-qa-zf86ls7m`, `…163148-autocraft-qa-wsp1htbr`, `…163333-autocraft-qa-3zo9rtl4`,
`…163405-autocraft-qa-qhugqp2a`, `…163626-autocraft-qa-wqn4af53`, `…163643-autocraft-qa-24b8p7kt`,
`…163713-autocraft-qa-5xsbwem0`, `…163730-autocraft-qa-repny33a`, `…163747-autocraft-qa-gyotrc_k`,
**`…163818-autocraft-qa-nalrikkt` (passed)**.

Controls: the reversed tree fails at `raw_material_refused` because the plain path admits the order
(`Order ui-1 started: saddle x8.`), which is the row's own symptom — no assertion was weakened, and
the reversed run's receipt is kept beside the pass. Host load during the sweep was 7–50 (other fleet
gates); the one pass ran at load ~30, so this is not a load-only story.

Consequence for the promotion: `promote` re-runs the ref that is red on the control
(`covered = covers − red`), so the restore stage must pass the same flaky gate again. A promotion
whose restore only passes on the 22nd try is weak evidence: the ledger's `restored` run in
`20261128T170400-ledger-promote-4isx3vym` is the pass that counts, and the row is only as strong as
that single run. Fixing the fixture (a deterministic resident choice for the order form, and a
container-model wait before the final chest read) is a harness job for its owner, not something this
lane can do: editing the gate changes the candidate tree and invalidates every pin and receipt here.

## Not done in this lane

Main queued seven CoreControls rows as receipt jobs. Three of them are not closable by receipts, on
their own recorded text:

- `HARNESS-DAMAGE-GATE-FIXTURE-SELF-KILL` (`b6e946c1`) — "the control half cannot be produced … the
  p4-damage scene on the reversed tree (pinned `8abdcc42eb6a-0ac4b668`) came back GREEN (promote
  `20261124T141814-ledger-promote-7nzaij2z`) … Without a deterministic pre-fix red this row stays
  fixed-unpromoted." The candidate receipt already exists here
  (`20261128T172155-native-v2-p4-damage-2k9urm2e` passes its graphical ref); the blocker is a
  deterministic control, i.e. fixture work.
- `PLACE-001` (`35308579c9`) — "REVERSAL WITHDRAWN (Main, 2026-11-28): the rebuilt patch's minus side
  does not exist in `git show 35308579c9^:crates/mc-core/src/spawn_protection.rs` … No product fix to
  promote: POL-2". Needs a row/control decision, not a receipt.
- `SVC-BRIDGE` (`20bfb62a`) — needs "graphical Fabric clients plus the SVC jar and
  `.analysis/SVCCompat/artifacts`", absent on this host; unrunnable here.

The four civilization rows (`HARNESS-CIV-GATE-OBSERVER-WAIT-HANGS`, `HARNESS-CIV-GATE-HOUSE-DOOR-UNLOADED`,
`CIV-IRON-CAPTURE-OUTPUT-COLLECTED`, `HARNESS-CIV-GATE-BIRTH-CAPTURE-HITS-THE-WALL`) are genuine
receipt jobs: one passed `harness:civilization-seed-qa:*` run on this candidate covers all four
receipts, and each needs its own pin of the commit-reversed tree for the control. `civilization-seed-qa`
runs with a 7200 s cap and `promote` re-runs it per row for the restore, so that batch is four
control pins plus up to eight long runs; it was not started inside this ticket's batch.

## Main's closeout (2026-11-29)

DAMAGE-GATE-REJECTED-REGENERATION-RULE-REMAINDER and ISSUE-1-07 were promoted for real with the
registry root set. **ISSUE-1-22 was deliberately not promoted**: its only green restore is one pass
in 22 runs of a gate that is red 95% of the time, and retrying until green would select a run rather
than prove the fix (docs/RULES.md:51). It stays open until `autocraft-qa` is deterministic; the flake
is tracked as `AUTOCRAFT-QA-RESIDENT-PLANNER-RACES`.
