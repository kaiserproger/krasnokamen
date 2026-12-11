# MOB-ZOMBIE-HORSE-SECONDARY-MENU-MISSING — fix-hunk map

Original fix `3fc2d3f8c204d3fb3cc4d9442d240afe8ce2be42`; frozen candidate
`3114eb0aa9532d61ef99706c05a0edc985206c46`. The [companion patch](MOB-ZOMBIE-HORSE-SECONDARY-MENU-MISSING.patch)
reverses only `crates/mc-core/src/mounts/menus.rs`, with non-test digest
`578d8da27b57a887668feb6b957d81d42b17ad42189d13c788fac6cd6dd28036`.
The menu source and patch are byte-identical to the earlier `b821ec773471`
control inputs below.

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
All retained test code stays unchanged; the default and CI test inventories
match on the candidate and its reversal.

The [3114 promotion receipt](MOB-ZOMBIE-HORSE-SECONDARY-MENU-MISSING.json)
records four Rust menu failures and their green restore. Stock Xvfb Native
control `yjz1qqyp` received a main-hand secondary packet for the tracked
tamed horse before `zombie_secondary_opens_inventory` failed. Exact restore
`4g4zvx_0` used the same Native binary on a private GNOME/Xwayland display and
passed 26 checks: first open preserved custody, and the same saddle was in
slot 0 after equip, mount and dismount. The earlier `b821ec773471` pair
(`w2cmjq0m`/`3pnep34u`) remains separate. Neither pair is a breaker verdict.
