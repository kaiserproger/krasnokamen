# F4 and F6 native scene investigation

Both rows remain open. Neither has a new graphical proving reference. This is
partial evidence, not a promotion receipt.

## F4: a builder change is not a shun proof

At base `23643f13385ecbcc9b5c2ea31ab0ffeef4d029b2`, an exploratory native
windowed scene copied the hash-checked F3 retained checkpoint, read the project
dialog, set day time to 3000, sprinted 3060 ticks, and read the dialog again.
The assertion was that the named fortress builder changed. The assertion and
scene inputs were identical in both observations; the temporary exploratory
scene was removed because it did not discriminate the fix.

| Server | Result path under this worktree | Observed dialog |
|---|---|---|
| Base | `.analysis/validation/20261129T103448-native-f4-builder-rotation-75cd73ex/result.json` | PASS, Дарья → Любовь |
| F4 reversal | `.analysis/validation/20261129T103822-native-f4-builder-rotation-g1aweozq/result.json` | PASS, Дарья → Павел |

Both server logs report a `settlement_construction_stalled` release for the
fortress. The reversed run is **not red**, so different names do not establish
that the shun caused the selection. The retained checkpoint contains three
projects initially; it does not establish that the released incumbent and an
unshunned alternative are simultaneously eligible when reassignment occurs.
Neither run exercises held simulation time. A discriminating fixture must
establish those preconditions and observe the released identity versus the
rebound identity, or demonstrate the premature stall-window expiry with a
held simulation and a known simulated-tick budget. Merely asserting a changed
name would accept the known bad side.

The initial F3 fixture preflight passed at
`.analysis/validation/20261129T103315-native-f3-construction-supply-h3pahyjg/result.json`;
it shows the fortress at 261/426 and is not F4 or F6 proof. Runs used
`KRASNOKAMEN_F3_SCENE_WORLD=/run/media/kaiserroman/games/solaris-work/receipts/SpainFounding/integ-r2-seed100-x4-d12/world`,
the native client pin `8a7817c8b0fb` (SHA-256
`e422e47d7ecd2abe67adc762fdd2ed91ea8f6d3d23efe5cf4b564127e4eb853e`),
private XDG and Xvfb, `scene-slot.sh`, and `mem-run.sh -m 12G`.

## F6: missing matching retained state

The F3 checkpoint cannot serve the church case: its church had completed at
simulation tick 81664 before the retained checkpoint at tick 309939 (see
`receipts/SpainFounding/SPAIN-INTEG-TRIALS.md` on the owner host). The Rust
regression `crates/mc-core/src/villager/building_site_reach_tests.rs:131-222`
constructs an unfinished church, a six-high neighbouring wall, and a builder
beneath it, then inspects an internal route goal. A screenshot of the completed
church or a generic wall would not establish this precondition or the chosen
goal. No F6 graphical scene was run; a retained or naturally constructed live
fixture with an active project, reachable alternative stand, and observable
builder/goal is still needed. This is a missing witness, not a conclusion that
the behaviour is inherently invisible to a client.

## Pins and limitations

The base server pin is
`/run/media/kaiserroman/games/solaris-work/pins/23643f13385e-server-x86_64-unknown-linux-gnu-incr/krasnokamen`,
SHA-256 `f9542c4b453bf4dbda167af12772a315bb67fbb5b7cd2aa471d680b90faa8509`.
Exploratory reversal pins, built with the temporary scene present, are:

- F4: `/run/media/kaiserroman/games/solaris-work/pins/23643f13385e-f5de4248-server-x86_64-unknown-linux-gnu-incr/krasnokamen`, SHA-256 `d15679810e9552a686ed38cf22afc8190c0d863140192cd59b19a1e6d512ed35`.
- F6: `/run/media/kaiserroman/games/solaris-work/pins/23643f13385e-72d8586e-server-x86_64-unknown-linux-gnu-incr/krasnokamen`, SHA-256 `052d485062d450c74c8650ce85f3d910dfc74f4168f751bb6e3b112374796022`.

These pins are **not registered against a final scene tree**: their manifests
include the exploratory uncommitted harness files and their respective
reversals. Re-pin the final committed candidate and each fix-only reversal for
promotion. The F6 pin has no accompanying graphical run. Product files were
restored after pinning; no row was promoted.
