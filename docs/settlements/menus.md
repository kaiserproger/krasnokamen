# Settlement screens and commands

[Commands](#commands) · [Construction](construction.md) · [Jobs](jobs.md) ·
[Production](production.md) · [Army](army.md)

## Open and permissions

Right-click the anchor bell to ring it and open the hub. Other bells only ring.
`/settlement` or `/settlement menu [main|buildings|map|certify|residents|storage|production|army|projects|settings]`
chooses the nearest settlement containing you, then one you own, then one that invited you.
Lists and storage use 9×6 chest menus; forms, reviews, help and map use
[dialogs](../DIALOGS.md).

Anyone may inspect. Every click checks current rights in that village.
Use the roster to invite, revoke or demote a player under the
[role rules](../SETTLEMENTS_GUIDE.md#permissions). Select **My villages**
to choose a different village or view invitations.
The invited player accepts on the dashboard. Up to 64 invitations and grants fit in each village.
Claim autonomous towns from inside first, even as operator.

`ru*` locales use Russian, others English. Materials use client translations;
workshops use localized professions. Lists, cards and maps share localized
blueprints including Spanish variants. Unknowns show “Unknown blueprint”,
not internal IDs. Authored town names stay unchanged.

## Main

The hub offers **Management**, **Next step**, **Army** and paged **Help**.
Management opens buildings, construction, residents, resources, storage and
production. Without storage, Next step leads to certification. Unclaimed towns
offer claim review first.

**Back** restores the opener, even across chest/dialog boundaries and map
viewports. Refresh and paging replace the view. History holds 16 previous
screens per connection and clears on disconnect or settlement change.
Dialogs restore snapshots; actions recheck live state and authority. Chests reread the world.

## Map

Open **Map** from dashboard, building card or `/settlement menu map`.
Pan, zoom or return to overview on a north-up 13×13 grid. Scale gives blocks
per square. **Refresh** redraws; **Buildings** opens the list; **Legend** is separate.

- Green: territory; dark grey: outside; orange: active site; magenta: you if
  visible. Buildings use type colors. Underneath, grey means paved road,
  pale means planned road and light blue means planned lamp.
- Hover buildings for type, number, level and corners. Click for a card,
  site status or street details. Overlaps list every feature in a paged
  chooser, even if the hover is shorter. **Back** restores the opener.

## Buildings

Filter the paged certificate list. Empty lists explain construction and
certification. Cards show levels, requirements, workplaces, missing stations
and staffing. Free slots open resident selection; stores link to **Storage**.
Review certification and physical construction separately before confirming.

**Certify new building:** choose a type, stand inside and press **Check here**
(«Проверить здесь»). Open work/storage areas use nearby stations/containers.
Stand beside walls or gate doors. No marks, coordinates, walking links or
height slider. Each requirement shows ✔/✘, counts and repair tips. Fix,
recheck and **Certify** when ready. Success links to residents/jobs and the
next level. See [construction](construction.md).

## Residents & jobs

Filter residents. Cards show profession, workplace and home claims. Open either
location on the map or select a certified workplace. A free building slot also
opens the resident chooser. See [jobs](jobs.md).

## Storage

**Storage** shows combined founding and certified storage as item icons, with stored and reserved amounts. Members may deposit their own unreserved items. Only players with management
rights may withdraw. Transfers move real items:

- Left-click an item to take up to a stack onto an empty cursor; right-click takes half, rounded up. Shift-click sends up to a stack to your inventory.
- Shift-click your own stack to deposit it, or click the storage grid with a held stack; right-click deposits one item.
- Production and construction reservations cannot be withdrawn. Your own reserved inventory items cannot be picked up, thrown or stored below their reservation floor.
- A transfer can be partial when space is limited. If nothing fits, the transfer is refused; spectators can browse but inventory moves only resync.

## Assign residents

Select resident and free live certified workstation in either order. This
records a job, not arrival. Refuse missing records, duplicate assignments,
buildings without vacancies or jobs, children, nitwits, soldiers, builders
outside builder huts, production workers and traded residents changing craft.
Dismiss soldiers via [Army](army.md) first. Traded residents can move within their craft.

## Production orders

View and manage orders from **Production orders**; see [production](production.md).

## Army

Manage the roster and orders from **Army**; see [army](army.md).
With a loaded porter, select a soldier in `/settlement menu army` to
**Send supplies** («Отправить припасы») or **Recall porter** («Отозвать
носильщика»). Check the [delivery](army.md#supply-delivery) with
`/settlement charter`.

## Construction

Inspect projects and orders or choose a blueprint. Estimates use translated
items and actual stock. New reviews never show another order's bill.
Success lists up to three shortages with quantities and counts remaining kinds.
**Storage** / **Status** / **Back** fit one row at 720p. Status shows the full
translated deficit; recipe-funded orders show none. Stock the founding chest
or certify storage; [orders](construction.md#owner-build-requests) create no supplies.

### Construction text contract (D8)

Up to eight projects build concurrently and up to eight owner orders wait in
entry order (`MAX_PROJECTS = 8`, `MAX_ORDERS = 8`). An unfunded head order keeps
autonomous admission waiting, but a funded later owner order can start. A
site-refused order stays at its original position while later funded orders
are tried. Materials already needed by active sites are not available twice.

English chat replies (blueprint identifiers, not display names):

- Started: `Started house construction.` (unchanged).
- Queued: `Queued house: <reason>` (unchanged; reason describes this request,
  not another order at the head).
- Full: `Construction queue is full: MAX_ORDERS=8.`
- `/settlement build cancel [index]` cancels one pending order, using the
  one-based index shown on screen; omitted index means 1 (the head).
  Success remains `Cancelled pending construction order.` No pending order:
  `No pending construction order.` Invalid index:
  `No pending construction order #<index>.`

The **Construction** screen and its status dialog list **all** active projects
and pending orders, never just the first. The status body starts with
`Active projects: <count>/8` and `Pending orders: <count>/8`, followed by
`Head: <display name> L<level>` or `Head: none`. Each active project has these
four consecutive lines (the corner is its stable site identity):

```text
Storage L1 · Building
5/100
-12 70 24
Builder: <resident name or unbound>
```

Use live preparation/build phase and ledger completed/total cells. List
`Pending #<index>: <display name> L<level> · <reason>` for indices 1..count.
Review and status retain translated shortage items and counts. Localize
waiting categories, not English command diagnostics.

- **Map:** keep only the grid above navigation at 720p. Hover shows phase,
  blueprint, level and corners for every site. **Legend** lists each phase,
  `Construction: <display name> L<level>` and `<x> <y> <z> .. <x> <y> <z>`.
  Offer overlaps separately. A click resolves only that site's stable handle;
  report removal, never substitute a neighbor.
- **Construction chest:** one icon per active site for its facts and one per
  pending order to review cancellation of that indexed intent. Visitors may
  inspect, not cancel. Status and clock show all projects; map has its own
  icon. Page materials below the lists. Back restores the exact chest page,
  chooser or viewport.

The [`village-owner-order-qa` gate](acceptance-gates.md#owner-order) observes this contract in a real client.

## Settings

**Settings** shows the name, radius and revision. With management rights you can
**Rename** the village and review a proposed [expansion](construction.md#natural-zones-and-radius).

## Commands

Names contain 1–64 ASCII letters, digits, `_` or `-`. Management rights belong to the owner, accepted managers and operators. An autonomous settlement must first be claimed. Operator-only transit commands are a separate custody-control path. Additional action-specific requirements still apply.

| Command | Purpose | Who can run |
|---|---|---|
| `/settlement guide` | In-game tutorial. | Anyone |
| `/help settlement` | Command help. | Anyone |
| `/settlement create <name> [radius]` | Found at your position; radius 1–256 blocks, default 48. | Any authenticated player |
| `/settlement claim` | Claim the autonomous settlement containing you. | Any player standing inside it |
| `/settlement charter` | [Buy land, check the house and hire a colonist](../SETTLEMENTS_GUIDE.md#found-a-village-with-a-colonist); show progress. | Living non-spectator in the Overworld |
| `/settlement invite <name> <player> [role]` | Invite an online player as `manager` (default), `member` or `co-owner`. | Founder; co-owners may invite managers and members |
| `/settlement menu mine` | Browse your villages and pending invitations. | Anyone |
| `/settlement accept <name>` or `decline <name>` | Answer an invitation. | Invited player |
| `/settlement leave <name>` | Give up your accepted role. | Role holder |
| `/settlement demote <name> <player>` | Make a manager or co-owner a member. | Founder |
| `/settlement revoke <name> <player>` | Withdraw one invitation or grant by name or UUID. | Founder; co-owners may revoke managers and members |
| `/settlement list` | List settlement names. | Anyone |
| `/settlement info [name]` | Settlement details, migration attractiveness/components, last decision and inbound/outbound transit; without a name, selects the first record. | Anyone |
| `/settlement layout` | Show the street plan of the settlement containing you. | Anyone |
| `/settlement rename <name> <new-name>` | Rename. | Management rights |
| `/settlement remove <name>` | Dissolve and release membership. | Owner or operator |
| `/settlement bind <name> [villager-uuid]` | Bind a resident. | Management rights of the target settlement |
| `/settlement unbind [villager-uuid]` | Release a resident. | Management rights of the resident's settlement |
| `/settlement relocate <source> <household> <destination>` | Move a household; housing claims are reacquired. | Management rights in both settlements |
| `/settlement transit depart <source> <household> <destination>` | Put the household in durable transit from its current position; members must be together and free of construction/economic reservations. Arrival waits for the destination's simulated edge. | Operator (level 2+) or console |
| `/settlement transit list` | Read this dimension's transit records, member counts, status and departure/arrival game times. | Operator (level 2+) or console |
| `/settlement` or `/settlement menu [page]` | Open the screens above. | Anyone; mutations require the rights described above |
| `/settlement building list` | List certificates in the settlement containing you. | Anyone |
| `/settlement building certify <kind>` | Discover and certify the building/work area at your position. | Management rights |
| `/settlement building certify <kind> <x1> <y1> <z1> <x2> <y2> <z2>` | Explicit-bounds administration/fixture tool, absent from non-operator completion and the in-game guide. | Operator (level 2+) only |
| `/settlement building upgrade <id>` | Upgrade a certificate. | Management rights |
| `/settlement build <blueprint>` or `/settlement build upgrade <id>` | Request construction or a native-built upgrade in the settlement containing you. | Management rights |
| `/settlement build cancel [index]` | Cancel the pending order at the one-based index (default: head). | Management rights |
| `/settlement army list` | List soldiers in the settlement containing you. | Anyone |
| `/settlement army recruit`, `/settlement army dismiss <uuid>`, `/settlement army order <all\|uuid> <follow\|guard\|patrol\|return>` | Manage soldiers. | Management rights |
| `/settlement production <name> status`, `/settlement commerce <name> status`, `/settlement payroll <name> status`, `/settlement caravan <name> status` | Read economy status. | Anyone |
| `/settlement production\|commerce\|payroll\|caravan <name> <operation> ...` | Other economy operations; see [production and economy](production.md). | Management rights, including production readbacks other than `status`; managers cannot act on player inventories or agreements using them |

Without a UUID, `bind` and `unbind` select the nearest living eligible villager within 8 blocks. Supplying a native UUID selects that entity explicitly instead of using the proximity search.
