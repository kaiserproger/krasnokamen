# Army

See [barracks](construction.md), [menus](menus.md) and [resident jobs](jobs.md).

## Recruitment and equipment

- Certified barracks L1/L2/L3 provide 2/4/6 slots. Recruit idle adult residents
  without profession, job site or production/caravan reservation. They start on patrol.
- Unowned towns require an active anchor chunk and share one recruitment
  attempt per 100 ticks. Owned towns recruit manually; dismissal lasts until
  explicit recruitment. Recruitment and combat never load inactive chunks.
- Empty slots receive the highest-ranked available sword or axe and armor
  atomically from storage. Existing gear stays. Empty stock does not prevent
  recruitment. Armor affects damage but vanilla villagers do not display it.

Soldiers use native melee. Catalog entries below do not guarantee selection.

| Catalog item | Profile |
| --- | --- |
| Arming sword | One-handed melee |
| Longsword | Two-handed melee |
| Spear | Two-handed melee |
| War bow | Projectile weapon using arrows |
| Mail hauberk | Chest armor |
| Pavise | Deployable shield |

## Commands and orders

Use the Army dialog or local commands. The founder, accepted co-owners and
managers, and operators can issue army orders.

```text
/settlement army list
/settlement army recruit
/settlement army dismiss <uuid>
/settlement army order <all|uuid> <follow|guard|patrol|return>
```

- **Follow:** follow the issuing player; if unavailable, use the settlement anchor as the goal.
- **Guard:** hold the issuing player's current block inside the settlement and return to it after combat.
- **Patrol:** walk local goals around the settlement anchor.
- **Return:** go to the barracks without engaging enemies.

Follow, Guard and Patrol target nearby hostile mobs within the settlement radius. Orders persist across restart.

## Supply delivery

[Hire a porter and load one stack](../SETTLEMENTS_GUIDE.md#found-a-village-with-a-colonist).
To dispatch your own porter you must be the founder, an accepted co-owner
or a manager. Operator access alone does not grant that right. Select a
soldier in **Army** and choose **Send supplies**. The porter walks
to the soldier, even if the soldier changes posts or you log out. Keep the
route active and clear. A porter remains a civilian and returns to you after
handoff. Dispatch costs nothing extra.

Use **Recall porter** on the same soldier's page to bring back the stack.
A **Return** order, dismissal of the soldier or loss of management rights
also cancels the trip. If the soldier cannot fit the entire stack, the porter
keeps it. Check the destination with `/settlement charter`.

## Dismissal and relocation

Dismiss before unbinding or relocating a household (checked across dimensions).
Gear returns to storage atomically; inaccessible gear or insufficient space
leaves everything unchanged. Relocation clears foreign enlistment without
deleting gear. Removing a settlement clears membership and orders, not worn gear.
