# Production and economy

See [menus](menus.md), [workshops](construction.md) and [jobs](jobs.md).

## Production orders

1. Open **Production orders → New order**. Select a crafting table in a
   certified workshop, recipe, quantity and free resident. The list shows
   progress and **Pause**, **Resume**, **Cancel** for unfinished jobs.
2. Leave **Craft missing ingredients** unchecked for a single supplied job.
   Workers use carry and equipment, physically fetch missing inputs from
   storage and return to the station to craft.
3. Enable it to recursively plan shortfalls against carry, equipment and
   unreserved stock (count double chests once). Prefer recipe IDs starting
   with the product name over by-products. Reworking one's input does not
   produce it. Planning neither moves nor reserves items; later loss can stall work.

Each dialog refreshes worker choices. Refusals reserve nobody; former street
Builders may become eligible. Use worker UUID, not a nonunique name, to identify
the selected resident across all admitted steps.

Intermediate jobs (`ui-1-1`, `ui-1-2`) precede the final `ui-1`. Each shows
`waiting for {job}` until its predecessor finishes. Intermediate outputs
feed later steps; surplus can be stored and fetched. Cancelling any step,
even completed, cancels unfinished steps but keeps receipts.

Unknown recipes, missing raw materials or held tools, cycles (e.g. hay/wheat
without stock), unavailable stations, oversized plans and reused IDs refuse
the entire plan with a reason.

## Delivery and carry protection

- Standalone and final jobs owe each portion's exact authored output components,
  not remainders such as buckets. Deliver before crafting again. Intermediate
  jobs have no such debt. Before debt, workers may store surplus to free space.
- Only committed transfers pay, and only for units moved. Keep pre-existing
  matching units, food, tools and other cargo. Never drop goods. No capacity:
  `no output storage`; unreachable: `awaiting output storage reach`. A stand
  alone proves no route.
- Protect next-portion inputs from deposit, eating, sharing and bread conversion.
  Surplus stays available. Pause releases ordinary inputs, not worker ownership
  or owed output. Protect the entire mixed matching pool until delivery.
- Even on pause, defer pickups, crop/net-seed harvest and autonomous baking
  that would add to owed output. Other items remain eligible. Unexplained
  loss, substitution or gain yields `delivery cargo changed; cancel required`.
  Cancellation releases protection but leaves unpaid debt, without refund or fulfillment.

`done` and `completed` count crafts. Pending delivery keeps a job unfinished.
Restart recomputes supply navigation ([persistence](../architecture/settlements.md)).

## Production commands

The following use `/settlement production <name>` as the prefix. `status` is public; the other operations, including readbacks, require management rights. Coordinates are single comma-separated `x,y,z` tokens.

```text
/settlement production <name> status
/settlement production <name> start <job> <worker-UUID> <recipe> <count> <building> <station-x,y,z> <stand-at-x,y,z>
/settlement production <name> pause <job>
/settlement production <name> resume <job>
/settlement production <name> cancel <job>
```

`start` admits one bound worker at a matching live station inside the building
with a valid adjacent stand. District certificates take precedence over native
production buildings (`/settlement building list`).

Death or disappearance pauses as `missing worker`. Reassign all unfinished
steps to the nearest eligible bound resident to the stand without unfinished
jobs; otherwise stay paused. `resume` on a held job does the same. Lost owed
cargo is not replaced: cancel on changed cargo.

Core also handles these commands, **not advertised** in the vanilla client tree:

```text
/settlement production <name> order <job> <worker-UUID> <recipe> <count> <building> <station-x,y,z> <stand-at-x,y,z>
/settlement production <name> carry <worker-UUID>
/settlement production <name> job <job>
```

`order` plans the autocraft chain and returns `Autocraft order <job> planned: ...` or `Autocraft refused: <reason>`; native admission errors use the normal action refusal. `carry` returns the worker, tick, inventory fence and physical slots as JSON. `job` returns recipe, worker, progress, pause/cancel state, receipts, chain `order` and `after`, delivery obligation and transfer sequence, and `delivery_complete`. Neither readback transfers items. `delivery: null` means untracked, not proof that historical output was delivered.

## Startup work recipes

These are the recipes defined in the startup settlement recipe catalog; all use a crafting table. Counts and durations are per craft. Tool outputs have authored components; the repair and salvage recipes require the specific component state in the catalog.

| Recipe ID suffix (`krasnokamen-settlements:`) | Inputs → output | Ticks |
| --- | --- | ---: |
| `oak_planks` | 1 oak log → 4 oak planks; requires a wooden axe, 1 wear | 200 |
| `stick` | 2 oak planks → 4 sticks | 80 |
| `wooden_pickaxe` | 3 oak planks + 2 sticks → 1 wooden pickaxe | 240 |
| `wooden_hoe` | 2 oak planks + 2 sticks → 1 wooden hoe | 240 |
| `wooden_axe` | 3 oak planks + 2 sticks → 1 wooden axe | 240 |
| `stone_pickaxe` | 3 cobblestone + 2 sticks → 1 stone pickaxe | 320 |
| `bread` | 3 wheat → 1 bread | 120 |
| `sugar` | 1 sugar cane → 1 sugar | 80 |
| `cake` | 3 milk buckets + 2 sugar + 1 egg + 3 wheat → 1 cake; returns 3 buckets | 320 |
| `repair_wooden_pickaxe` | 1 damaged wooden pickaxe + 1 oak plank → 1 repaired wooden pickaxe | 240 |
| `salvage_wooden_pickaxe` | 1 wooden pickaxe → 1 stick | 120 |
| `saddle` | 3 leather + 1 iron ingot → 1 saddle | 240 |
| `hay_block` | 9 wheat → 1 hay block | 80 |
| `open_hay` | 1 hay block → 9 wheat | 40 |

## Economy domains and worker ownership

Each domain uses `/settlement <domain> <name> <action> ...`. `status` is public; other actions require management rights. `/help settlement <domain> <name>` shows the advertised action syntax. Delegated managers cannot use a player inventory or act on a contract that draws on one.

| Domain | Actions | Purpose |
| --- | --- | --- |
| `production` | `status`, `start`, `pause`, `resume`, `cancel` | Physical worker recipes; core also handles `order`, `carry`, `job` as described above. |
| `commerce` | `status`, `quote`, `accept`, `cancel`, `reserve`, `payout` | Trades and delivery escrow. |
| `payroll` | `status`, `employ`, `stop`, `dismiss`, `pay` | Funded worker contracts. |
| `caravan` | `status`, `open`, `pickup`, `unload`, `cancel`, `block` | Physical container-to-container transport. |

Production and caravan worker ownership is indexed separately from navigation and persists across manual pause. Competing production, builder assignment and work, soldier recruitment and orders, and caravan admission and transfers respect this ownership. The indexes are derived and rebuilt during recovery and policy updates; they are not inventory or reservation authority.

A loaded, blocked caravan can be cancelled explicitly. Its carried items, cargo, history, fences and blocked reason remain unchanged; cancellation releases the worker without creating a delivery or refund.
