# MOB-ZOMBIE-HORSE-SECONDARY-MENU-MISSING — fix-hunk map

Original fix `3fc2d3f8c204d3fb3cc4d9442d240afe8ce2be42`; frozen candidate
`b821ec7734716c29bdd8ed8184b650f291ad334b`. The [companion patch](MOB-ZOMBIE-HORSE-SECONDARY-MENU-MISSING.patch)
reverses only `crates/mc-core/src/mounts/menus.rs`, with non-test digest
`578d8da27b57a887668feb6b957d81d42b17ad42189d13c788fac6cd6dd28036`.

| Original hunk | Candidate control equivalent |
| --- | --- |
| `kind`: old armor arms replaced by the equine group including zombie horse | Restores the horse, llama and non-armor arms from the parent. Retains the later skeleton horse in the non-armor group (a). Zombie horse is again not a menu kind. |
| `open`: restriction on a non-rider opening an occupied zombie horse | Removes the zombie branch of the current condition. Retains the later skeleton horse restriction (a). |
| `open`: cached actor slot used for item-drop position | Retains the existing slot lookup and reuse, as required by the surviving skeleton restriction (a). |

The later Camel availability predicate is unchanged. The control is the Git
parent's menu behavior plus those surviving Camel and skeleton changes, not
an invented refusal. The exact parent, mechanical merge conflicts and
parent-to-control diff are preserved in
`receipts/D83ZombieMenuScene/control-preimage.DAxWOTq1/MENU-TRUE-CONTROL.sha256`.
All retained test code stays unchanged; the inventory count is 11,326 on each
side with no removals, newly ignored tests or additions.

The [historical promotion receipt](MOB-ZOMBIE-HORSE-SECONDARY-MENU-MISSING.json)
records four Rust menu failures and their green restore (`mounts_tests.rs`:
305, 562, 699, 783). Native control `w2cmjq0m` received a main-hand packet
with `secondary=true` for the tracked tamed horse before
`zombie_secondary_opens_inventory` failed. Exact restore `3pnep34u` passed
26 checks, including unchanged custody on first open and the same saddle in
slot 0 after equip, mount and dismount. These are canonical controls; the
independent breaker verdict remains separate.
