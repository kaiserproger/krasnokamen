# Settlements

Manage a village without a client mod. Villagers build, mine, cut wood, trade
and serve as soldiers. Jobs persist overnight. Physical work needs loaded,
simulated chunks and real materials, tools, food and equipment. Settlements
tick in `mc-core`, not a plugin ([architecture](architecture/settlements.md)).

## Quick start

1. Start with `/settlement guide` or `/help settlement`.
2. **Claim or found.** [Generated villages](settlements/jobs.md#autonomous-villages)
   become ownerless when the bell loads. Inside one, run `/settlement claim` or
   confirm **Claim charter** («Принять грамоту») in `/settlement`. First claim
   saves your UUID and blocks other claims. Or run `/settlement create <name> [radius]`
   (1–256, default 48) for immediate creation. To earn a charter from scratch,
   [buy a plot and escort your first resident](#found-a-village-with-a-colonist).
3. **Stock storage.** Generated villages have a saved bootstrap container.
   A town founded with `/settlement create` gets an empty chest near the center if safe and your
   lifetime grants are below your current town count (including this town).
   A second simultaneous town can qualify; refounding does not reset grants.
   No safe spot spends no grant; console towns get none. Alternatively certify
   storage. Shift-click stacks in **Storage** to deposit.
4. **Build.** Inside a room choose **Buildings → Certify**, its type and
   **Check here** («Проверить здесь»). The server finds bounds, floor, walls and
   roof without marks, coordinates or height inputs. Follow the ✔/✘ counts and
   repair tips, recheck and **Certify**. For [blueprints](settlements/construction.md#blueprint-files)
   use **Construction** or `/settlement build <blueprint>`.
5. **Assign jobs.** Instant creation or claiming binds eligible unbound villagers in
   range. Use `/settlement bind <name>` beside a later arrival. In **Residents**
   choose a villager and eligible workplace. [Assignment](settlements/jobs.md#allocating-jobs)
   records the job, not arrival.

`/settlement layout` prints the local [street plan](settlements/construction.md#planning-and-streets).
At 10 residents, stock about 630 cobblestone and four oak doors. Builders
automatically add [walls, gates and a well](settlements/construction.md#perimeter-gates-and-well)
25 blocks from the bell for the wall, with gatehouses at the four main roads
and the well on a plaza corner.

## Population and migration

Free roofed beds, food, jobs, safety and development attract residents. Once
per game day a simulated town can receive outside adults or exchange a household
with a more attractive town. Newcomers have no household. Breeding can start one:
an unaffiliated parent, a partner from a family of three or more and their child
form a new family, keeping small families available to found outposts.

Nearby reachable moves change membership first. Longer moves walk to the
simulation edge (possibly inside town), travel offscreen with identities and
possessions intact and walk back in when the destination is simulated. Leaving
for the outside world requires empty inventory and equipment.

Homeless arrivals seek free certified housing through normal routes and bed
claims without teleporting or interrupting work. Blocked routes back off.
`/settlement info [name]` shows attractiveness, inputs, last decision and
traveling households. Online owners see arrivals, departures and cancellations in chat.

## Found a village with a colonist

You need no other village. Use `/settlement charter` in the Overworld to see
your current step. The plot and the village are different: the plot reserves
a name and land but cannot issue orders or employ workers.

**Choose a person first.** Sneak and right-click a free adult resident.
Offer eight plain emeralds to travel as a colonist or to carry supplies.
A refusal costs nothing. After acceptance the same person follows you;
ordinary right-click still trades. You can have one contract at a time.

- **Colonist:** buy the plot and register the house as in steps 1–2 below,
  then escort the colonist there. Do not hire or pay a second time. Before
  the village actually forms, dismiss the colonist in person or with
  `/settlement charter cancel`. Even after inspection, this ends the contract
  without refund and keeps the plot and any registered house.
- **Supply porter:** choose **Hire supply porter** («Нанять носильщиком»).
  Select a hotbar stack, sneak and right-click the porter, then choose **Hand
  over stack** («Передать стопку»). The porter carries one stack. Collect it
  in person or [send it to a soldier](settlements/army.md#supply-delivery)
  at no extra charge. The contract and cargo survive a restart. Unload before
  dismissal; the hiring fee is not refunded.

**Or start with land:**

1. Stand on free land and use `/settlement charter buy Oak`. The radius is 24
   blocks. One pending plot per player; the fee is 16 plain emeralds. Before
   hiring, `/settlement charter cancel` releases the plot without a refund.
2. Build a house entirely inside the plot with a door, roof and bed. Stand
   where the colonist should arrive and use `/settlement charter house`.
3. Approach an independent adult outside the house, within eight blocks of
   you. Use `/settlement charter hire [UUID]` to offer eight emeralds. With no
   free adult on the plot, stand there and use `/settlement charter outside`
   to offer 16 instead. Acceptance is 50%. A refusal costs nothing; repeating
   the same offer within the same game minute does not reroll the decision.
4. Escort the colonist. Keep the path loaded and clear. If the house is
   damaged, repair it and run `/settlement charter house` again without paying
   twice. The village starts when the colonist arrives at a valid house.
   The plot, payments and journey survive a restart. If the colonist dies,
   the plot remains yours but you need to hire another resident.

## Permissions

- Anyone can found a settlement and read lists, info, layout, certificates and dialogs.
- The founder can invite an online player from the roster or with
  `/settlement invite Oak Alex member`. Replace `member` with `manager` (the
  default) or `co-owner`. Only the founder grants or revokes co-ownership.
- Use `/settlement menu mine` to find your villages and invitations, even
  inside another village. Accept or decline on the dashboard or use
  `/settlement accept Oak` or `/settlement decline Oak`. Rights start on
  acceptance, follow your player identity across reconnects and apply only
  in Oak. To give up a role, use `/settlement leave Oak`.
- Members can contribute their own unreserved items to storage but cannot
  withdraw stock or direct work. Managers can also withdraw, rename the
  village, direct construction and command soldiers. Co-owners can also
  invite or revoke managers and members. No role grants operator privileges
  or allows spending someone else's personal stock or dissolving the village.
- The founder can use `/settlement demote Oak Alex` to make an active manager
  or co-owner a member. `/settlement revoke Oak Alex` cancels the invitation
  or access immediately, including in open menus.
- `relocate` requires management rights in both settlements.
- `transit depart` and `transit list` are restricted to operators (level 2+) and the console, including their readbacks.
- Autonomous settlements refuse ordinary player management until claimed; operator transit commands are a separate custody-control path.

The full command table with who can run each command is in [dialogs and commands](settlements/menus.md#commands).

## Menus

Right-click the anchor bell for the dashboard, army and paged help; other bells
only ring. `/settlement` or `/settlement menu [main|mine|buildings|map|certify|residents|storage|production|army|projects|settings]`
selects the local settlement, otherwise yours or a village that invited you. `ru*` clients see Russian;
others see English. **Back** restores the previous screen, list or map viewport.

- **Dashboard:** visitors can inspect icons. Management rechecks authority and player mode.
- **Map:** pan, zoom or return to overview. Open the separate legend or click a
  cell for buildings, streets and sites. Overlaps list every feature across pages.
- **Buildings:** certificate changes do not order physical construction.
  Confirm the target level and queue intent. Review again if either changes,
  not just because simulation progressed.
- **Certification:** House, Barracks and Tower need an enclosed head-height room.
  Even open doors separate beds and stations. Storage and work areas can use
  nearby matching blocks in the open. Wall and Gate always use line/frame
  searches. Missing roofs fail inspection; missing relevant blocks, unloaded
  terrain, conflicts or exceeded [bounds](settlements/construction.md#position-based-bounds)
  refuse discovery. Rechecking preserves the certificate ID.
- **Projects:** inspect phase, worker and work units. Select a shortage for its
  cause and storage link. Counts remain exact even when icon overlays cap them.
- **Residents:** inspect jobs and households or assign eligible workplaces.
  Home certificates claim bounds, not a bed or family.
- **Resources and storage:** compare total, reserved and free stock by distinct
  stack components. Partial reads are marked; actual transfers recheck storage.
- **Production:** review recipe, alternate/tag inputs, output, duration per craft,
  quantity and worker or automation. Pause, resume and cancel retain permission checks.
- **Help:** the fief checklist shows only available civil state.

Refresh or reopen cards for new snapshots. Missing data means unknown, not zero
or completion. See [dialogs and commands](settlements/menus.md).

## Reference pages

| Page | What it covers |
|---|---|
| [Dialogs and commands](settlements/menus.md) | Every screen, permissions, the chat command table. |
| [Construction and buildings](settlements/construction.md) | Blueprint files, planner and streets, Builders, owner orders, certification, natural zones, radius growth. |
| [Villages and jobs](settlements/jobs.md) | Village adoption and claiming, job allocation, rest and routes, miners, lumberjacks. |
| [Production and economy](settlements/production.md) | Production orders, autocraft, delivery, economy commands, recipes. |
| [Breeding and food](settlements/breeding.md) | Villager breeding, farmers, wool. |
| [Army](settlements/army.md) | Recruitment, equipment, orders. |
| [Acceptance gates](settlements/acceptance-gates.md) | What the real-client settlement profiles prove. |
| [War, mount and equipment decisions](settlements/OWNER_DECISIONS.md) | Owner-approved values for mechanics not yet implemented. |

Related: [village generation](VILLAGE_GENERATION.md), [server-driven dialogs](DIALOGS.md).
