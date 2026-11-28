# MODEL-OPUS-N7 — hunk map for the committed reversal pair

Row: *the generic `armor_baby_{head,chest,legs,feet}` are unreachable*. Area `client`, repro
`source`. Scene: `native-baby-armor-shells`, proving assertion `baby_armor_family_shells_reachable`,
plus the client regression `baby_armor_only_embeds_reachable_family_shells` (and
`small_armor_stands_resolve_to_their_own_layers` for the resolver's stand half).

**What is actually wrong against vanilla.** The 26.3 jar has no generic baby armour mesh: every baby
armour wearer asks for its own `*_baby#helmet/chestplate/leggings/boots` layer
(`LayerDefinitions` builds them per family from `HumanoidModel.createBabyArmorMeshSet`), and a small
armour stand wears `armor_stand_small#*`, which is the adult stand's armour model scaled through its
bone hierarchy, not the baby mesh (`vanilla_layers_26_3.json`: `armor_stand_small#chestplate` keeps
`/right_arm scale 0.5`, cube 4x12x4). The generic four were dead assets and were deleted by
`client:dcbb8916` (after the stage-0 rebrand resurrected them); the resolver reaches every wearer
through its family table, which `da704d9b` wrote.

| half | client commit | content |
|---|---|---|
| control | `client:c410861d` | the four `armor_baby_{head,chest,legs,feet}.json` restored from `dcbb8916^`; no wearer selects them, so the frame is unchanged and only the inventory regression can see them — which is exactly the row's claim |
| restore | `client:a8d34e7d` | the four files removed again; the tree equals `89a56056` and the published tip `8a54bdaa` (no `armor_baby_{head,chest,legs,feet}.json` at either) |

## What the pair carries

`git diff c410861d a8d34e7d -- assets/krasnokamen/models/entity` — four deletions:

| file | hunk |
|---|---|
| `assets/krasnokamen/models/entity/armor_baby_chest.json` | `@@ -1,143 +0,0 @@` |
| `assets/krasnokamen/models/entity/armor_baby_feet.json` | `@@ -1,23 +0,0 @@` |
| `assets/krasnokamen/models/entity/armor_baby_head.json` | `@@ -1,16 +0,0 @@` |
| `assets/krasnokamen/models/entity/armor_baby_legs.json` | `@@ -1,29 +0,0 @@` |

HEAD equivalents: absent at published client tip `8a54bdaa` (same four absences).

Pair patch id: `2190afc4d96b1024fa1de13b082b8195406e0011` — `git diff c410861d a8d34e7d -- assets | git patch-id` equals
`a8d34e7d`'s own non-test patch id, which is what `ledger._check_client_control_delta` requires.

## Omissions

* (a) test hunk — `src/entities/resources.rs`'s `baby_armor_only_embeds_reachable_family_shells` is
  the row's regression (restored by `dcbb8916` itself); carried by both halves.
* (b) the resolver — `src/entities/krasnokamen_models.rs`'s family table (husk -> zombie shells,
  piglin/zombified piglin -> their own, small stand -> `armor_stand_small_*`) is `da704d9b`'s code and
  a different subject; the pair only removes assets.
* (c) documentation — `docs/ENTITY_MODELS.md` ("there is no generic baby shell") in `dcbb8916`.

## Promotion-shaped receipts (`ledger probe --client`, HEAD `1e09e245af4f`)

Taken by `python3 -m tools.harness ledger probe MODEL-OPUS-N5 MODEL-OPUS-N6 MODEL-OPUS-N7 --client`
from this worktree on the clean candidate (`tree.head = 1e09e245af4f0eaf93de39eefb7d4c74a11f53fe`,
`tree.sha256 = e3b0c442…`, so the dirty diff is empty) with the ledger-registered server
`a892b2e8b774b0a9…` (`pins/1e09e245af4f-server`, registered in `.analysis/ledger-builds`). All three
receipts carry that same core fingerprint and server, and differ only in the pinned client:

| role | client | receipt | row assertions |
|---|---|---|---|
| restore | `a8d34e7d` | `.analysis/validation/20261128T165822-native-baby-armor-shells-m14trdbq/result.json` (passed) | all true |
| control (`N7 generic-rigs control`) | `c410861d` | `.analysis/validation/20261128T165934-native-baby-armor-shells-1rho4jqo/result.json` (failed) | ``baby_armor_family_shells_reachable`` false |

The probe's coarse row verdict is `red` on every row for either control (the scene fails as a whole);
the promotion reads the named assertion, which is false only on this row's own control receipt.

### Promote at this HEAD

Promote from HEAD `1e09e245af4f` with the tree otherwise clean — `docs/bugs` edits (these maps, the
row files) are excluded from `tree_fingerprint`, so do not commit them before the probe/promote.

## What the pair shows

Same scene and server pin (`253d8955…`, `964d7f628927-server`) as N5/N6; the frame is identical on
both halves (a baby drowned wearing all four slots, `ArmorCutoutNoCull` slice, 324 indices = the four
`armor_baby_drowned_*` shells' 54 quads), so this row is proven by the authored inventory, not pixels:

| half | client | generic shell files | family shell files | assertion | receipt |
|---|---|---|---|---|---|
| control | `c410861d` | `armor_baby_{head,chest,legs,feet}` all present | 20 | red: `baby_armor_family_shells_reachable` | `20261128T164506-native-baby-armor-shells-toilq9k8` |
| restore | `a8d34e7d` | none | 20 | green | `20261128T164540-native-baby-armor-shells-2r78q2a_` |

The client regression is red on the control at its own assertion
(`assertion failed: krasnokamen_models::authored(&format!("armor_baby_{part}")).is_none()`,
`receipts/ArmourBaby/logs/N7-control-c410861d.log`) and green on the restore
(`N7-restore-a8d34e7d.log`). The frame's 324 indices on the restore half are the runtime witness that
the four drowned family shells — not a generic fallback — are the geometry the client submits.
