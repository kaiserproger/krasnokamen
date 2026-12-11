#!/usr/bin/env python3
"""Discoverable catalog of *existing* executable scenarios.

The catalog is data, not a second runner: every entry names an existing harness
profile plus the exact selector (or the profile's own scenario id), so
``explain`` can answer "what would run and why" without side effects and
``run scenario <id>`` dispatches through the one shared run path in
``__main__.cmd_run`` (same artifact directory, bounded scope, receipt writer).

Assertions stay in the executable tests. An entry records only where to find
them, what they prove, and what they do not prove.

Rules for entries:

* no ``eval``, shell fragments, arbitrary plugin commands or a private DSL;
* no success condition duplicated from the test into this file;
* a native entry lists the exact test paths it requires, so a selector that
  silently matches nothing (or fewer tests than expected) fails closed.
"""

from __future__ import annotations

import re
import subprocess
from dataclasses import dataclass
from pathlib import Path

from .runtime import REPO_ROOT, sibling_root

# Evidence kinds. A graphical or client entry never falls back to TCP evidence.
EVIDENCE_KINDS = (
    "pure",
    "native",
    "persistence",
    "component",
    "tcp",
    "graphical",
    "performance",
)

# Prerequisite tokens resolved by `missing_prerequisites`.
PREREQUISITES = (
    "sibling:solaris-default-plugins",
    "sibling:solaris-loader",
    "client-token",
    "xvfb",
)


@dataclass(frozen=True)
class Scenario:
    """One existing check, its exact selector, and the limits of its evidence."""

    id: str
    summary: str
    owner: str
    evidence: str
    profile: str
    selector: tuple[str, ...] = ()
    tests: tuple[str, ...] = ()
    requires: tuple[str, ...] = ()
    scenario_id: str | None = None
    manifest: str | None = None
    seed: str | None = None
    fixture: str | None = None
    sources: tuple[str, ...] = ()
    proves: str = ""
    limits: str = ""
    # The client a runnable scene needs. The ledger's `run scenario` command derives it from the id
    # when this is None (`native-*` ids are the native client, the rest Java); a scene whose fixture
    # is the native client's own tool surface declares it here instead of renaming its registered id.
    client: str | None = None

    def __post_init__(self) -> None:
        if self.evidence not in EVIDENCE_KINDS:
            raise ValueError(f"{self.id}: unknown evidence kind {self.evidence!r}")
        for token in self.requires:
            if token not in PREREQUISITES:
                raise ValueError(f"{self.id}: unknown prerequisite {token!r}")
        if self.evidence == "native" and self.tests and not self.selector:
            raise ValueError(f"{self.id}: a native entry needs an exact selector")
        if self.manifest is not None and self.scenario_id is None:
            raise ValueError(f"{self.id}: a manifest needs the scenario_id it belongs to")
        if self.client not in (None, "native", "java"):
            raise ValueError(f"{self.id}: unknown client {self.client!r}")


def _entry(**kwargs: object) -> Scenario:
    return Scenario(**kwargs)  # type: ignore[arg-type]


SCENARIOS: dict[str, Scenario] = {
    "native-v2-survival-path": _entry(
        id="native-v2-survival-path", summary="Make paths from grass and dirt with a shovel",
        owner="core:gameplay", evidence="graphical", profile="entities", scenario_id="native-v2-survival-path",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_survival_loot.py"),
        proves="Grass and dirt become paths through main-hand use, with one shovel damage per transformation.",
        limits="Does not cover offhand, denied transformations or same-tick tool changes.",
    ),
    "native-v2-survival-gravel": _entry(
        id="native-v2-survival-gravel", summary="Mine gravel with Fortune III",
        owner="core:gameplay", evidence="graphical", profile="entities", scenario_id="native-v2-survival-gravel",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_survival_loot.py"),
        proves="One gravel block mined with Fortune III gives one flint in the inventory or on the ground.",
        limits="Does not cover ordinary gravel, Silk Touch or lower Fortune levels.",
    ),
    "native-v2-survival-wheat": _entry(
        id="native-v2-survival-wheat", summary="Harvest mature wheat without Fortune",
        owner="core:gameplay", evidence="graphical", profile="entities", scenario_id="native-v2-survival-wheat",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_survival_loot.py"),
        proves="Eight mature wheat crops broken without Fortune yield eight grain and more than eight seeds.",
        limits="Does not cover young crops or compare Fortune yields.",
    ),
    "fauna-float": _entry(
        id="fauna-float", summary="Land animals rise and bob in deep water but not in a shallow flow",
        owner="core:gameplay", evidence="graphical", profile="fauna-float", scenario_id="fauna-float",
        requires=("xvfb",), sources=("tools/harness/backends/fauna_float.py",),
        fixture="Private pond, shallow flow trough and three dry-centre diagonal banks",
        proves="Java and Horizon receive the same fixture animals; chicken, cow and sheep bob in deep water, and cows lift at a dry-centre diagonal bank",
        limits="Diagonals are four-tick server measurements with client spawn witnesses; no drowned conversion, routing, or waterlogged-shape claim",
    ),
    "drowned-conversion": _entry(
        id="drowned-conversion", summary="A submerged zombie becomes a drowned with its equipment",
        owner="core:gameplay", evidence="graphical", profile="fauna-float", scenario_id="drowned-conversion",
        requires=("xvfb",), sources=("tools/harness/backends/fauna_float.py",
                                    "tools/harness/backends/fauna_drowning.py"),
        seed="81", fixture="Private water cells with wet, drained and NoAI zombies, witnessed by Java and Horizon",
        proves="Timed conversion replaces the wet zombie and transfers equipment; drained and NoAI controls remain zombies",
        limits="Isolated fixture, not natural spawning; restart custody is a separate checkpoint and client run",
    ),


    "creeper-footsteps": _entry(
        id="creeper-footsteps", summary="Creeper plays the supporting block's footsteps",
        owner="core:gameplay", evidence="graphical", profile="mob-footsteps", scenario_id="creeper-footsteps",
        requires=("xvfb",), sources=("tools/harness/backends/mob_footsteps.py",),
        proves="Horizon receives minecraft:block.stone.step from the approaching creeper and plays it on a private sink",
        limits="One hostile mob on a level stone floor; no general support-shape or cadence claim",
    ),
    "cave-spider-footsteps": _entry(
        id="cave-spider-footsteps", summary="Cave spider plays inherited spider footsteps",
        owner="core:gameplay", evidence="graphical", profile="mob-footsteps", scenario_id="cave-spider-footsteps",
        requires=("xvfb",), sources=("tools/harness/backends/mob_footsteps.py",),
        proves="Horizon receives minecraft:entity.spider.step from the approaching cave spider and plays it on a private sink",
        limits="One hostile mob on a level stone floor; no climbing or jumping claim",
    ),
    "horizon-mining-actor": _entry(
        id="horizon-mining-actor", summary="Hear stone hits while holding the break button",
        owner="core:gameplay", evidence="graphical", profile="actor-mining-audio", scenario_id="horizon-mining-actor",
        requires=("xvfb",), sources=("tools/harness/backends/actor_mining_audio.py",
                                     "tools/harness/backends/mob_footsteps.py"),
        fixture="One Horizon actor, isolated stone target, copper shovel and copper pickaxe, private audio sink",
        proves="Target hit events, named playback and several PCM bursts while one physical press advances mining; release stops hits, finishing with the pickaxe destroys the target once and costs one durability",
        limits="Core and Horizon only on one fixture; original cave and stock Java comparisons are separate evidence",
    ),

    "native-v2-ledger-painting": _entry(
        id="native-v2-ledger-painting", summary="Place a painting and remove its support",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-ledger-painting",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One painting on a fixture wall; privileged support removal.",
    ),

    "native-v2-ledger-axe": _entry(
        id="native-v2-ledger-axe", summary="Use an axe to strip, scrape and unwax blocks",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-ledger-axe",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One log orientation and two copper states; fixture-supplied axe.",
    ),

    "native-v2-ledger-sponge": _entry(
        id="native-v2-ledger-sponge", summary="Place a sponge beside a water source and observe absorption",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-ledger-sponge",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One adjacent source; not the full absorption radius.",
    ),

    "native-v2-ledger-setblock-snbt": _entry(
        id="native-v2-ledger-setblock-snbt", summary="Open a chest populated by setblock SNBT and withdraw its contents",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-ledger-setblock-snbt",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One chest with seven diamonds in slot zero; privileged setup.",
    ),
    "native-v2-summon-nbt": _entry(
        id="native-v2-summon-nbt", summary="Summon tnt {fuse} and falling_block {BlockState} with their vanilla NBT",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-summon-nbt",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        fixture="operator pad; one primed TNT with an authored 1000-tick fuse and one NoGravity falling sand with an authored BlockState",
        proves="both summons are accepted, both entities appear, the returned fuse is the authored 1000-tick fuse still counting down (the vanilla default 80 is excluded) and the returned BlockState is the authored sand",
        limits="tnt fuse and falling_block BlockState only; no explosion or landing claim; the fuse is read after it has ticked, so its exact authored value is bounded (500 < fuse <= 1000), not equal to 1000",
    ),
    "native-v2-ledger-crafting-pickup": _entry(
        id="native-v2-ledger-crafting-pickup", summary="Crafting table remains open on the first inventory pickup",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-ledger-crafting-pickup",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One first pickup from 16 fixture-supplied planks; not the disconnect path.",
    ),

    "native-v2-ledger-spawn-protection": _entry(
        id="native-v2-ledger-spawn-protection",
        summary="A non-operator's break and place inside the spawn radius are refused while an operator's break succeeds",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-spawn-protection",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One break and one place refusal at the world-spawn radius; the radius edge itself is not probed.",
    ),

    "native-v2-ledger-dragon-egg": _entry(
        id="native-v2-ledger-dragon-egg",
        summary="Using a dragon egg teleports it exactly once out of the clicked cell",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-dragon-egg",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One teleport inside the vanilla sample range; the falling-block path is not probed.",
    ),

    "native-v2-ledger-brush": _entry(
        id="native-v2-ledger-brush",
        summary="Held brushing of suspicious sand completes to sand and drops the loot item",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-brush",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One desert-pyramid suspicious sand with a fixed loot seed; the dropped item is seen, not identified.",
    ),

    "native-v2-ledger-infiniburn": _entry(
        id="native-v2-ledger-infiniburn",
        summary="Age-15 fire survives on netherrack while the same fire expires on stone",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-infiniburn",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="Netherrack infiniburn against a stone control; magma and End bedrock are covered by the cargo test.",
    ),

    "native-v2-ledger-pot-shelf": _entry(
        id="native-v2-ledger-pot-shelf",
        summary="A decorated pot stores one held item and a shelf stores a held book, both read from the block entity",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-pot-shelf",
        requires=("xvfb",), sources=("tools/harness/backends/native_v2.py",),
        limits="One insertion per block, proven by data get block; extraction and restart persistence are not probed.",
    ),

    "native-v2-ledger-tag-refusals": _entry(
        id="native-v2-ledger-tag-refusals",
        summary="Invalid Tags: element types and an oversized tag list are refused in the player's own chat",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-tag-refusals",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_tags.py"),
        fixture="operator pad; every command is the player's own chat command and every answer is the "
                "player's own received chat line",
        proves="a non-string list element answers `Invalid Tags: every list element must be a string` on "
               "the mob and the experience-orb spawn paths and creates no entity, while a well-formed tag "
               "list is accepted without a refusal and its body exists",
        limits="The client chat tool caps a message at 256 characters, so the 1025-element count list and "
               "the 70000-Modified-UTF-8-byte string cannot be typed from a client and rest on the Cargo "
               "ref; one mob and one experience-orb spawn path; the accepted list needs "
               "`send_command_feedback` on (the fixture sets it), while refusals are errors.",
    ),

    "native-v2-ledger-lectern": _entry(
        id="native-v2-ledger-lectern",
        summary="A held book is inserted onto a lectern, the lectern menu opens and the book is taken back",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-lectern",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_lectern.py"),
        fixture="operator pad; one fixture lectern and one written book",
        proves="the client's own block read turns has_book true, a second use receives LecternMenu with "
               "one slot holding the book, the take-book button returns the same book to the inventory "
               "and has_book turns false",
        limits="One written book; page turning is a menu property the client does not expose, so only "
               "insert/open/take are asserted.",
    ),

    "native-v2-ledger-op-selector": _entry(
        id="native-v2-ledger-op-selector",
        summary="A player's own `/deop @s` removes the operator level; an empty selector is no player",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-op-selector",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_op_selector.py"),
        fixture="operator pad; the probe player is made an operator by the fixture and is deopped by its own chat command",
        proves="`/gamemode adventure` answers `Set own game mode to Adventure Mode` while the player is an "
               "operator, `/deop @a[name=Missing]` answers `No player was found`, `/deop @s` answers its "
               "completion and `/gamemode creative` is then refused (`Unknown or incomplete command`)",
        limits="One operator and the self selector; the answer text is the evidence because the harness "
               "observation exposes no game mode; quoting and multi-target forms rest on the mc-edge "
               "profile-command refs.",
    ),

    "native-v2-ledger-hopper-vehicle": _entry(
        id="native-v2-ledger-hopper-vehicle",
        summary="A hopper pulling from a chest minecart refreshes its already-open menu",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-hopper-vehicle",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_hopper_vehicle.py"),
        fixture="operator pad; one hopper with its own menu open and one chest minecart summoned above "
                "it carrying a single diamond as vanilla `Items` cargo",
        proves="the open HopperMenu receives the pulled diamond as a menu-slot update while the screen "
               "stays open, and closing and reopening the menu then shows the same diamond, so the "
               "transfer itself is not what the assertion measures",
        limits="One chest minecart over one hopper, one diamond, one open menu; no chains, "
               "hopper-to-chest push, restart or offline export. The verdict is an assertion on the open "
               "menu after a bounded client-tick wait, never the wait's own expiry.",
    ),

    "native-v2-ledger-sculk-downward": _entry(
        id="native-v2-ledger-sculk-downward",
        summary="A sculk sensor chain latches the copper bulbs one block below its dust",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-sculk-downward",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_sculk_downward.py"),
        fixture="operator pad; one sculk sensor, one east-facing comparator, two dust cells and "
                "two copper bulbs one block below them; a note block is played by a fixture "
                "redstone block",
        proves="the client reads dust power above zero after the note-block vibration, both "
               "downward bulbs latch `lit` true, and they keep the latch after the trigger is "
               "removed",
        limits="One sensor chain with fixture-driven ingress; no calibrated sensor, amethyst "
               "retransmission, cooldown ordering or player-caused vibration.",
    ),

    "native-v2-ledger-gravity-tick": _entry(
        id="native-v2-ledger-gravity-tick",
        summary="An imported due gravity tick starts the fall without a nearby write",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-gravity-tick",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_gravity_tick.py",
                 "tools/harness/backends/anvil_scheduled_tick.py",
                 "tools/harness/backends/anvil_corrupt.py",
                 "tools/harness/backends/native_promotion_custody.py"),
        fixture="operator pad; a sand block on a stone support with a second stone cell under it; a "
                "clean stop, export-anvil, a fixture edit that clears the lower cell and appends the "
                "sand's due `block_ticks` entry to the exported chunk, then import-anvil",
        proves="the imported world's saved `block_ticks` entry makes the sand leave its position and "
               "land one block down after the restart, with no command writing near it",
        limits="One saved sand tick and one conversion round trip; no gravel, no other falling kind "
               "and no second saved tick.",
    ),

    "native-v2-ledger-mob-attack": _entry(
        id="native-v2-ledger-mob-attack",
        summary="A daylight zombie reaches a survival player's authoritative health",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-mob-attack",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_mob_attack.py"),
        fixture="operator pad at day, clear weather, normal difficulty; one survival player and a "
                "zombie summoned two blocks away",
        proves="the client's own health observation falls within twelve twenty-tick steps, so the "
               "zombie acquired and meleed instead of fleeing its daylight fire",
        limits="One zombie, daylight, two blocks away; no eight-block acquisition distance and no "
               "knockback, damage-number or animation coverage (the core ref keeps that claim).",
    ),

    "native-v2-ledger-map-pocket": _entry(
        id="native-v2-ledger-map-pocket",
        summary="A map carried in a pocket never explores terrain",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-map-pocket",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_map_pocket.py"),
        fixture="operator pad; one filled scale-zero map moved to inventory slot 20 with the "
                "client's own drag; the player then walks six short legs",
        proves="the client's own `maps` observation reports zero explored pixels for that record "
               "through the whole walk, so no carried-copy exploration happened",
        limits="One map in one pocket slot and one walk; no wall map, no clone, no cartography "
               "table and no deposit.",
    ),

    "native-v2-ledger-daylight-detector": _entry(
        id="native-v2-ledger-daylight-detector",
        summary="A daylight detector placed under settled thunder does not report full power",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-daylight-detector",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_daylight_detector.py"),
        fixture="operator pad; `/tick freeze`; `/weather thunder` advanced 200 ticks to a settled "
                "ramp; one `daylight_detector` placed with `/setblock` and advanced one tick",
        proves="the client reads the detector's `power` property as something other than 15 after a "
               "single tick, and the same value after a second tick",
        limits="One frozen world, one settled thunder ramp and one detector; no clear-sky "
               "comparison, no sensor chain and no live ramp.",
    ),

    "native-v2-ledger-summon-horse-cargo": _entry(
        id="native-v2-ledger-summon-horse-cargo",
        summary="A summoned chested mount carries its vanilla Items cargo",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-summon-horse-cargo",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_summon_horse_cargo.py"),
        fixture="operator pad; one `summon` chested donkey carrying three diamonds in storage "
                "slot 0 and one apple in slot 14",
        proves="the client's own sneak+use opens the 53-slot horse cargo menu and it holds the "
               "authored three diamonds and one apple in their slots",
        limits="One donkey with two authored cargo slots, read through the menu; no chest attach, "
               "no deposit/withdraw, no mule or llama column check and no export/reimport.",
    ),

    "native-v2-ledger-forceload-ring": _entry(
        id="native-v2-ledger-forceload-ring",
        summary="A forced far chunk's ring ticks blocks but freezes entities",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-forceload-ring",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_forceload_ring.py"),
        fixture="operator pad; two `/forceload add` tickets 96 chunks from the player (one forced "
                "chunk plus its adjacent ring chunk); one NoGravity item entity in the ring chunk",
        proves="the client's own `/data get entity <uuid> Age` answers do not advance across "
               "eighty ticks, so the ring entity is not simulated",
        limits="One forced chunk and one adjacent ring chunk, one item entity read through two "
               "chat answers; no block half (forceload_tests.rs:305 keeps it), no unload/reload "
               "boundary and no second ticket.",
    ),

    "native-v2-ledger-freeze-export": _entry(
        id="native-v2-ledger-freeze-export",
        summary="A world exported while frozen imports playable, with no quarantined chunk",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-freeze-export",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_freeze_export.py",
                 "tools/harness/backends/client_probes.py",
                 "tools/harness/backends/native_promotion_custody.py"),
        fixture="operator pad; `/tick freeze`, then a floating sand block held one block above its "
                "fixture support, `save-all`, clean stop; the harness runs the real "
                "`world export-anvil`/`world import-anvil` on the stopped private world and "
                "restarts the server on the imported store",
        proves="the reconnected client enters play, the restarted server's log holds no `stored "
               "chunk unavailable` or quarantined-chunk line, the server's own `/time query "
               "gametime` answer after the reimport continues the frozen age instead of jumping "
               "by the dropped held prefix, and the held sand lands one block once the "
               "session-only freeze is gone",
        limits="One freeze, one anchored chunk column and one export/import; not a second round "
               "trip, a re-export of the imported store, or a blast-furnace tick under freeze. "
               "The held falling block and the placement are not client-observable while frozen "
               "(the landing and the gametime answer carry them). An export written before the "
               "held-tick witness existed, or re-saved by vanilla without it, keeps a zero prefix "
               "and its anchored chunk makes `import-anvil` refuse the conversion (fail closed, "
               "naming the missing witness) rather than publish a store that quarantines it.",
    ),

    "native-v2-ledger-datapack-hover": _entry(
        id="native-v2-ledger-datapack-hover",
        summary="A `/datapack list` entry carries its pack description on hover",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-datapack-hover",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_datapack_hover.py"),
        fixture="operator pad; one `/datapack list` answer naming the built-in vanilla pack",
        proves="the entry line still names the pack and its projected component carries a "
               "`show_text` hover whose rendered payload is the pack description",
        limits="One list answer for the built-in pack; no enabled file pack, no scrolling and no "
               "click event.",
    ),

    "native-v2-ledger-potion-custom": _entry(
        id="native-v2-ledger-potion-custom",
        summary="A lingering potion's cloud applies its authored custom effect",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-potion-custom",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_potion_custom.py"),
        fixture="operator pad; a survival player holding a lingering potion whose only payload is "
                "one authored custom levitation effect and no base potion",
        proves="the thrown cloud applies the authored custom effect: the client's own position rises "
               "after a bounded client-tick wait, which an ignored custom payload cannot produce",
        limits="One lingering potion with one authored custom effect and no base potion, thrown straight "
               "down; the custom impact colour is a level-event value no observation exposes and rests "
               "on the row's cargo ref. No amplifier mixture, splash form or second cloud.",
    ),

    "native-v2-ledger-donkey-cargo": _entry(
        id="native-v2-ledger-donkey-cargo",
        summary="A chested donkey's cargo menu opens, takes seven diamonds and gives them back",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-donkey-cargo",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_donkey_cargo.py"),
        fixture="operator pad; one tamed NoAI donkey, one chest in hand, seven diamonds given to the player",
        proves="the client's own interaction attaches the chest and debits it, sneak+use receives "
               "HorseInventoryMenu with 53 slots, and a quick move puts exactly seven diamonds in the first "
               "cargo slot and brings them back",
        limits="One tamed NoAI donkey and one chest; mule comparison, death drop and llama columns rest on "
               "the cargo test. No offline export/reimport here: that half belongs to "
               "native-v2-custody-mount-export, which does run (its export/reimport hook is supplied by "
               "tools/harness/backends/client_probes.py), and it costs two world conversions.",
    ),

    "native-v2-ledger-copper-chest-open": _entry(
        id="native-v2-ledger-copper-chest-open",
        summary="An open copper chest does not weather until its menu closes",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-copper-chest-open",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_copper_chest.py"),
        fixture="operator pad; one opened and two unopened unwaxed copper chests, randomTickSpeed raised so "
                "the oxidation sampler rolls",
        proves="the opened chest keeps its placed stage and its 63-slot ChestMenu until both unopened "
               "controls reach oxidized, then advances itself after the menu closes",
        limits="One opened and two unopened single chests on one pad, stages 0..3; no double chest, waxed "
               "neighbour, death/respawn opener release or restart. A guard-free tree can pass when the "
               "opened chest's own draws lag all six control advances, so this variable gate needs repeats.",
    ),

    "native-v2-ledger-tag-duplicates": _entry(
        id="native-v2-ledger-tag-duplicates",
        summary="Entity tags are a set: one removal clears a duplicated summon tag",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-ledger-tag-duplicates",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_ledger_tag_duplicates.py"),
        fixture="operator pad; one NoAI cow summoned with Tags:['dupx','dupx']",
        proves="the duplicated element list still selects the cow, one /tag remove answers "
               "`Updated tags on 1 entities`, and an `execute unless entity @e[tag=dupx]` branch then prints "
               "its marker, so no duplicate entry survived",
        limits="One cow, one duplicated element and one removal; the remaining entry is observed through a "
               "selector because `tag <uuid> list` and `data get` answers do not reach the client chat. No "
               "/reload, WAL or export path here; those rest on the cargo refs.",
    ),

    "native-world-first-start-interrupted": _entry(
        id="native-world-first-start-interrupted",
        summary="Recover a singleplayer world interrupted during its first start",
        owner="core:harness", evidence="graphical", profile="singleplayer-regressions",
        scenario_id="native-world-first-start-interrupted", requires=("xvfb",),
        sources=("tools/harness/backends/singleplayer_regressions.py",),
        proves="A fresh world enters Play after its server is killed with its first-start marker and database present.",
        limits="One Linux native singleplayer first-start interruption.",
    ),
    "native-sp-relaunch-lease-race": _entry(
        id="native-sp-relaunch-lease-race",
        summary="Relaunch singleplayer while the prior server holds the world lease",
        owner="core:harness", evidence="graphical", profile="singleplayer-regressions",
        scenario_id="native-sp-relaunch-lease-race", requires=("xvfb",),
        sources=("tools/harness/backends/singleplayer_regressions.py",),
        proves="A relaunched client enters after a logged lease wait and the previous holder exits.",
        limits="One Linux native singleplayer held-lease release; not the timeout branch.",
    ),
    "native-sp-rotation-reopen": _entry(
        id="native-sp-rotation-reopen",
        summary="A clean singleplayer quit and reopen keeps the camera rotation",
        owner="core:harness", evidence="graphical", profile="singleplayer-regressions",
        scenario_id="native-sp-rotation-reopen", requires=("xvfb",),
        sources=("tools/harness/backends/singleplayer_regressions.py",),
        proves="A player who looks 90/20, saves and quits to title, then reopens the world is back at 90/20 (vanilla persists Rotation), not 0/0.",
        limits="One Linux native singleplayer reopen; one look direction.",
    ),
    "native-sp-slow-machine": _entry(
        id="native-sp-slow-machine",
        summary="Start a fresh singleplayer world with a CPU-limited server and software renderer",
        owner="core:harness", evidence="graphical", profile="singleplayer-regressions",
        scenario_id="native-sp-slow-machine", requires=("xvfb",),
        sources=("tools/harness/backends/singleplayer_regressions.py",
                 "tools/harness/backends/singleplayer_slow.py"),
        proves="A software-rendered native client enters a fresh world after its release server takes more than 180 seconds at 1% CPU, clears loading, and accepts ordinary look input.",
        limits="Linux lavapipe; artificial server throttling is a startup regression, not the four-CPU laptop benchmark.",
    ),
    "native-sp-weak-hardware": _entry(
        id="native-sp-weak-hardware",
        summary="Fresh singleplayer Play-to-control under software Vulkan",
        owner="core:harness", evidence="graphical", profile="singleplayer-regressions",
        scenario_id="native-sp-weak-hardware", requires=("xvfb",),
        sources=("tools/harness/backends/singleplayer_regressions.py",
                 "tools/harness/backends/singleplayer_slow.py"),
        proves="A software-rendered native client enters a fresh world, clears loading, and accepts ordinary look input; records Play-to-control and RSS.",
        limits="Run in the documented four-logical-CPU combined client/server memory envelope; not a physical weak-GPU measurement.",
    ),
    "native-weak-first-view": _entry(
        id="native-weak-first-view",
        summary="Fresh one-CPU, 2G dedicated server to an actual playable view",
        owner="core:harness", evidence="graphical", profile="weak-first-view",
        requires=("xvfb",),
        sources=("tools/harness/backends/weak_first_view.py",),
        proves="A fresh dedicated server limited to one logical CPU and 2G produces a GPU-confirmed native view with loading cleared.",
        limits="The observer uses the remaining affinity CPUs (shared on a one-CPU host); this measures startup, not sustained capacity.",
    ),
    "native-startup-first-map": _entry(
        id="native-startup-first-map", summary="The native title window is painted promptly after mapping",
        owner="core:harness", evidence="graphical", profile="title-connect",
        scenario_id="native-startup-first-map", requires=("xvfb",),
        sources=("tools/harness/backends/title_connect.py", "tools/harness/backends/startup_map_observer.py"),
        fixture="a private Xvfb observes the native title window at its first MapNotify",
        proves="a varied title frame is observed within two seconds of X11 MapNotify",
        limits="X11 under Xvfb; does not measure a physical Windows compositor",
    ),
    "native-v2-map-frame-waypoint": _entry(
        id="native-v2-map-frame-waypoint", summary="Distant framed home waypoint remains on the traveler's held clone",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-frame-waypoint",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py", "tools/harness/backends/native_promotion_wire.py"),
        limits="Scale-zero map and fixture geometry; recorded visual review required.",
    ),
    "native-v2-map-framed-render": _entry(
        id="native-v2-map-framed-render", summary="A received map is drawn in an item frame",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-framed-render",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py",
                 "tools/harness/backends/native_promotion_wire.py"),
        fixture="a filled scale-zero map received before insertion into an item frame",
        proves="the captured native frame shows the received map rather than a baked item icon",
        limits="one map, orientation, and camera",
    ),
    "native-v2-map-banner-removal": _entry(
        id="native-v2-map-banner-removal", summary="Revisiting a destroyed banner removes its marker while terrain refreshes",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-banner-removal",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py", "tools/harness/backends/native_promotion_wire.py"),
        limits="One scale-zero banner waypoint; recorded visual review required.",
    ),
    "native-v2-map-locked-banners": _entry(
        id="native-v2-map-locked-banners", summary="Locked map toggles banner waypoints without changing its terrain pixels",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-locked-banners",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py", "tools/harness/backends/native_promotion_wire.py"),
        limits="Ordinary cartography lock and banner use; recorded visual review required.",
    ),
    "native-v2-map-pumpkin-hiding": _entry(
        id="native-v2-map-pumpkin-hiding", summary="Ordinary carved-pumpkin equipment hides the other clone carrier's map marker",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-pumpkin-hiding",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py", "tools/harness/backends/native_promotion_wire.py"),
        limits="Two actual native clients; recorded visual review required.",
    ),
    "native-v2-map-terrain-shading": _entry(
        id="native-v2-map-terrain-shading", summary="Received and drawn map pixels distinguish water depth and height contours",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-terrain-shading",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py", "tools/harness/backends/native_promotion_wire.py"),
        limits="Scale-zero fixture columns; recorded visual review required.",
    ),
    "native-v2-map-nether-terrain": _entry(
        id="native-v2-map-nether-terrain", summary="Nether map ceiling noise ignores a physical roof and its replacement",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-nether-terrain",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py", "tools/harness/backends/native_promotion_wire.py"),
        limits="One ceiling-dimension map; recorded visual review required.",
    ),
    "native-v2-map-inventory-player-markers": _entry(
        id="native-v2-map-inventory-player-markers", summary="A non-held inventory clone carrier remains visible on the observer's map",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-map-inventory-player-markers",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py", "tools/harness/backends/native_promotion_wire.py"),
        limits="Two native players and two distinct map ids of one item type; recorded visual review required.",
    ),
    "native-v2-banner-placement": _entry(
        id="native-v2-banner-placement", summary="Patterned and named banner components survive ordinary placement",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-banner-placement",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_items.py",
                 "tools/harness/backends/native_promotion_wire.py", "tools/harness/backends/client_probes.py"),
        fixture="patterned and plain named banners; ordinary use on the prepared floor",
        proves="each banner is debited and its exact patterns/name arrive in the matching placed block-entity packet",
        limits="banner screenshots require recorded review; head/profile and pot-decoration gaps have separate open ledger rows",
    ),
    "native-v2-snow-golem-shear": _entry(
        id="native-v2-snow-golem-shear", summary="Ordinary shears remove the snow-golem pumpkin and yield its pickup",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-snow-golem-shear",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_mobs.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private snow golem and survival shears",
        proves="same golem changes received pumpkin flag after ordinary shears use; player collects a carved pumpkin",
        limits="face/removed-pumpkin screenshots require recorded review; no persistence or global drop count claim",
    ),
    "native-v2-peaceful-removal": _entry(
        id="native-v2-peaceful-removal", summary="Peaceful removes an existing zombie but retains a cow",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-peaceful-removal",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_mobs.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="a visible zombie and cow with natural spawning disabled",
        proves="after the peaceful command the same zombie disappears and the same cow remains visible",
        limits="one zombie and cow; no claim about other hostile categories",
    ),
    "native-v2-command-score-store": _entry(
        id="native-v2-command-score-store", summary="Damage, death protection, writable counters and execute-store",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-command-score-store",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_commands.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="operator player with empty inventory and fresh scoreboard",
        proves="generic damage changes health; held totem and custom protection are consumed; counters, swaps and stored give/clear outcomes work",
        limits="single player and main hand; a passing receipt and negative control are required",
    ),
    "native-v2-summon-age": _entry(
        id="native-v2-summon-age", summary="Age:-24000 and IsBaby summons sync as babies",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-summon-age",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="water/horse families summoned with Age:-24000 and zombie/piglin/zoglin with IsBaby:1b",
        proves="every summoned row reports received_baby and the squid's Age reads -24000",
        limits="seven representative kinds; NoAI fixtures; no persistence claim",
    ),
    "native-v2-data-query": _entry(
        id="native-v2-data-query", summary="data get entity/block paths return live values and absent paths error",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-data-query",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="operator with one stone and a placed chest",
        proves="Health/Inventory/block id queries return live values and an absent path is a chat error, not empty custody",
        limits="four query shapes only",
    ),
    "native-v2-death-messages": _entry(
        id="native-v2-death-messages", summary="/kill delivers the Died change (death screen) to the victim despite show_death_messages false",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-death-messages",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="show_death_messages false, then /kill @s",
        proves="the dying player receives the Died change and the death screen (victim_gets_death_screen_despite_show_death_messages_false); the ordered chat receipt and identity are recorded",
        limits="single client is the victim; the observer broadcast gating is proven by damage_scoreboard_tests.rs:80-90, not here; team packets excluded (pinned client parses set_player_team with pre-26.3 field order; TEAM-DEATH-VISIBILITY blocked separately)",
    ),
    "native-v2-score-food": _entry(
        id="native-v2-score-food", summary="food criterion is creatable and auto-updates when hunger drains",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-score-food",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="fresh scoreboard, hunger objective",
        proves="objective creation succeeds, score reads 20, then drops below 20 under the hunger effect without an explicit set",
        limits="one player, one objective",
    ),
    "native-v2-spawner-egg": _entry(
        id="native-v2-spawner-egg", summary="Cow egg on a spawner configures SpawnData and the spawner spawns the cow on peaceful",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-spawner-egg",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="placed spawner, day, peaceful difficulty",
        proves="SpawnData.entity.id reads minecraft:cow after egg use, no adjacent mob appears on use, and the spawner later spawns the cow",
        limits="one spawner, one egg, one spawned cow",
    ),
    "native-v2-golem": _entry(
        id="native-v2-golem", summary="Villager detects a diagonal AABB golem, ingot repairs +25 without overheal, melee damage scales with difficulty",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-golem",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="one villager, two iron golems (NoAI repair target, AI fighter), survival player",
        proves="golem_detected_recently memory set at diagonal 15/15, golem heals 40->65 exactly, player melee drop strictly increases easy<normal<hard",
        limits="single golem per check; no persistence claim",
    ),
    "native-v2-command-persist": _entry(
        id="native-v2-command-persist", summary="/defaultgamemode survives a server restart for a fresh client; /loot give rolls a block loot table",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-command-persist",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_command_persist.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="operator player, clean server restart, one late non-operator headless client",
        proves="after /defaultgamemode creative and a restart a client without a saved record joins in creative; /loot give @s loot minecraft:blocks/stone gives cobblestone",
        limits="clean restart only (the WAL-only crash path is a cargo test); other loot tables (fishing, entity, trial) are not covered",
    ),
    "native-v2-command-rows": _entry(
        id="native-v2-command-rows", summary="Command-block source name and admin broadcast, translated command failures, /defaultgamemode for a fresh client, tellraw with a bare string",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-command-rows",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_command_rows.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="operator player, command blocks enabled, one late non-operator headless client",
        proves="a setblock auto command block says as [@] and informs the operator as [@: ...] only while commandBlockOutput is on; kill/tp failures show translated text; a client joining after /defaultgamemode creative is creative; tellraw @s \"text\" reaches chat",
        limits="admin broadcast checked for command-block sources only; default game mode not checked across restart",
    ),
    "native-v2-axolotl-play-dead": _entry(
        id="native-v2-axolotl-play-dead", summary="Sourced melee on a hurt water axolotl sets play-dead metadata and Regeneration",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-axolotl-play-dead",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="axolotl in a water pool hurt to 6 of 14 health",
        proves="received metadata index 19 becomes true and active_effects lists minecraft:regeneration",
        limits="chance-based roll, repeated attacks; one axolotl",
    ),
    "native-v2-dolphin-treasure": _entry(
        id="native-v2-dolphin-treasure", summary="GotFish dolphin swims toward the treasure chest",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-dolphin-treasure",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="a fed dolphin in a water channel beside the nearest real #minecraft:dolphin_located structure (`/locate structure` at run start), no player chest anywhere",
        proves="after being fed a raw cod the dolphin's horizontal distance to the located ocean ruin or shipwreck shrinks by more than 6 blocks, i.e. the goal steers to a real structure site and never to a placed container",
        limits="one natural structure site per world seed; the channel is built at sea level beside it, so the descent to the site's own depth is not measured",
    ),
    "native-v2-goat-ram": _entry(
        id="native-v2-goat-ram", summary="A natural goat rams a nearby stationary armor stand",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-goat-ram",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="AI goat next to a NoAI armor stand, day, creative observer (not a ram target)",
        proves="the armor stand's received health drops below max (or it is destroyed) while the goat remains",
        limits="natural ram cadence, single pair; horn loss on block ram is cargo-covered",
    ),
    "native-v2-golem-gossip": _entry(
        id="native-v2-golem-gossip", summary="Five recently-slept villagers gossip-summon an iron golem",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-golem-gossip",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_wave1.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="bell plus five villagers with last_slept/last_gossip brain data merged near the current gametime, frozen day",
        proves="an iron golem appears within 32 blocks",
        limits="single summon attempt; brain NBT merged via data merge",
    ),
    "native-v2-cursor-close": _entry(
        id="native-v2-cursor-close", summary="Three-apple cursor closes and reopens inventory and crafting without a phantom",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-cursor-close",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_items.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private pad, crafting table and three apples; ordinary pickup, close, reopen",
        proves="before any repair click, reopened inventory and crafting cursor is empty and exactly three apples remain",
        limits="original three-apple repro only; no full-inventory overflow or disconnect branch",
    ),
    "native-v2-happy-ghast-harness": _entry(
        id="native-v2-happy-ghast-harness", summary="Harness custody and four distinct native happy-ghast riders",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-happy-ghast-harness",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_happy_ghast.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private ghast, one survival harness, graphical rider and four independent headless peers",
        proves="bare-ghast refusal, harness debit, four distinct passenger ids, fifth refusal and independent dismount",
        limits="the checkpoint codec round trip is covered by the focused core regression, not a restart; screenshots require recorded review",
    ),
    "native-v2-camel-saddle-attachment": _entry(
        id="native-v2-camel-saddle-attachment", summary="The standing camel saddle meets the first real rider",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-camel-saddle-attachment", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_camel_saddle.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="one tamed adult camel, a headless rider and a separate windowed observer",
        proves="saddle equip, observed passenger identity, presented saddle height, movement and dismount",
        limits="one standing adult camel and first passenger; no sitting, second seat or Java pixel parity",
    ),
    "native-v2-donkey-saddle-seat": _entry(
        id="native-v2-donkey-saddle-seat", summary="A donkey retains its saddle after its rider dismounts",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-donkey-saddle-seat", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_equine_seat.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="one tame adult donkey, a headless rider and a separate windowed observer",
        proves="the saddle slot retains its saddle; received bounds check rider attachment and submitted skin geometry changes pose on dismount",
        limits="one standing tame donkey; no saddle rig, zombie-horse admission, movement, or reload parity",
    ),
    "native-v2-mob-metadata-spot": _entry(
        id="native-v2-mob-metadata-spot", summary="Frog, strider, camel and sniffer entity data decode in one native client",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-mob-metadata-spot",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_mob_metadata.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private obsidian pad, one dirt cell, one each of frog, strider, camel, sniffer and one small slime",
        proves="the client stays in play through the sniffer state, strider cold, frog tongue target and the unchanged camel accessors, and its log has no decode failure",
        limits="the camel dash flag needs a mounted jump and is covered by the focused core test and wire test, not this spot-check; screenshots require recorded review",
    ),
    "native-v2-custody-mount-export": _entry(
        id="native-v2-custody-mount-export", summary="Imported chested donkey withdrawal and deposit survive native export and reimport",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-custody-mount-export",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_custody.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private tamed donkey; ordinary chest attachment and seven-diamond cargo; shipping CLI export/import before and after real menu custody edits",
        proves="imported UUID receives seven diamonds, player withdraws all and deposits five emeralds, fresh reimport has exact new cargo with no resurrected diamonds",
        limits="donkey representative only, no mule/llama species coverage or vanilla Java save",
    ),
    "native-v2-p2-optional-pack": _entry(
        id="native-v2-p2-optional-pack", summary="Native client accepts an optional pack; a failed download does not prevent graphical Play",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-p2-optional-pack",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_custody.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private offline server with optional loopback resource-pack URL; unmodified wire observer",
        proves="actual Configuration offer, matching Accepted then FailedDownload, subsequent Play login, ordered chat and graphical frame",
        limits="the loopback URL is unavailable; no successful installation, required-pack or Play-phase pack-offer claim",
    ),
    "native-v2-console-shutdown": _entry(
        id="native-v2-console-shutdown", summary="Console stop logs orderly shutdown and preserves a graphical session across restart",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-console-shutdown",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_world.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private native server with console stdin and a graphical native player",
        proves="console stop exits cleanly, commits a checkpoint without ERROR, and the same player reconnects",
        limits="no injected storage failure; separate unit regression covers journal failure",
    ),
    "native-v2-lease-navigation": _entry(
        id="native-v2-lease-navigation",
        summary="Native writer lifetime, cancellation handoff, edge and open-door navigation",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-lease-navigation",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_lease_navigation.py",
                 "tools/harness/backends/native_client.py", "tools/harness/backends/client_probes.py"),
        fixture="private operator platform, airborne stand, two MCP sessions with a client handoff timing seam, support edge and open-door corridor",
        proves="bounded 120-second action retains writer; cancelled old writer leaves replacement and its held input; grounded edge and open-door routes arrive",
        limits="single Linux native fixture; private opt-in orders the real cancellation cleanup, replacement input and late owner reply",
    ),
    "native-v2-end-restart": _entry(
        id="native-v2-end-restart", summary="Live peaceful End dragon survives clean checkpoint and graphical reconnect",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-end-restart",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_world.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private peaceful End world, creative observer and landing pad, clean owned server restart",
        proves="same player returns to the same End world and receives the exact retained live dragon UUID",
        limits="live peaceful fight only, not dead fight or repair of old corrupt checkpoints",
    ),
    "native-v2-entity-gallery": _entry(
        id="native-v2-entity-gallery", summary="Mixed frozen entity/projectile gallery survives unfreeze and row compaction",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-entity-gallery",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_world.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private pad; cow, floor-impact snowball, flying arrow, final armor stand while frozen",
        proves="snowball removal followed by live ordered echo and exact survivor UUIDs without core panic",
        limits="minimal compaction trigger, not every entity type or model visual parity",
    ),
    "native-v2-destroyed-chest": _entry(
        id="native-v2-destroyed-chest", summary="Destroyed open chest closes before ordinary commit, with exact extraction/deposit custody",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-destroyed-chest",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_custody.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private world; declared chest/diamond and tick freeze, command destruction with the menu open",
        proves="authoritative menu closes while simulation remains frozen, cursor is empty and exactly one diamond remains in ground/inventory for both extraction and insertion branches",
        limits="stale click prevented by menu closure; no crash/reconnect or physical mining claim",
    ),
    "native-v2-destroyed-chest-race": _entry(
        id="native-v2-destroyed-chest-race", summary="Stale container click sent right behind the destroying command: no duplicated or discarded item",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-destroyed-chest-race",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_custody.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private world; a second headless client populates the Nether (shared command execution); declared chest/diamond and tick freeze; six rounds per branch issue the extraction or deposit click before the client has seen the menu close",
        proves="in every round the one diamond remains exactly once in inventory or on the ground (extraction never duplicates it, deposit never discards it) and the menu is closed; at least one round per branch really sent the click",
        limits="which of command and click the server handles first depends on the tick boundary, so rounds repeat; an unfixed server loses custody only when the click lands after the command",
    ),
    "native-v2-duplicate-login": _entry(
        id="native-v2-duplicate-login", summary="A second native client of the same account replaces the first session, both ways, without duplicating the inventory",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-duplicate-login",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_duplicate_login.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private world; one declared diamond; second headless native client with the same username",
        proves="the second login enters Play with the same player and exactly one diamond, the first session leaves Play, the first client's re-login replaces the second in turn, and a third kick while the incumbent is in the Nether leaves the server's reason on the kicked client instead of its own failed-write error",
        limits="offline-mode identity (same name, same UUID); no online-auth or plugin-login claimant; the Nether kick is the row's own reported race, so a single run is one sample of it",
    ),
    "native-v2-auth-budget": _entry(
        id="native-v2-auth-budget", summary="krasnokamen-auth /register and /login complete on a native client behind the native login gate",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-auth-budget",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_auth_budget.py", "tools/harness/backends/client_probes.py"),
        fixture="private world with the sibling checkout's shipping krasnokamen-auth package and [auth] require_plugin_login = true",
        proves="the locked session accepts ordinary chat only after /register, and again after a reconnect and /login, i.e. the plugin survives its Argon2 host-import callbacks",
        limits="depends on host hashing time exceeding the retired 100 ms allowance; the negative control is a server whose epoch allowance is the legacy four ticks",
    ),
    "native-v2-corrupt-block-entities": _entry(
        id="native-v2-corrupt-block-entities",
        summary="Imported world with undecodable jukebox and shrieker records, plus a forged WAL batch with undecodable crafter and shelf records: those chunks are refused, the server keeps ticking and checkpointing; an odd beacon record keeps running",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-corrupt-block-entities",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_corrupt_block_entities.py",
                 "tools/harness/backends/anvil_corrupt.py", "tools/harness/backends/native_promotion_custody.py",
                 "tools/harness/backends/wal_forge.py", "tools/harness/backends/client_probes.py",
                 "tools/harness/wal_frame.py"),
        fixture="private world; jukebox, sculk shrieker and beacon, each alone in its own chunk two chunks from the player, saved, exported to Anvil, one field of each record corrupted, imported again; the same player rejoins beside them. Then a crafter and an oak shelf, each alone in its own chunk, and a clean stop whose shutdown checkpoint a forged tick-WAL batch overrides with undecodable opaque images of those two blocks; the player rejoins again",
        proves="the server refuses exactly the two undecodable imported chunks (one error each naming the record), never panics, keeps advancing game time past the beacon's 80-tick pass, serves ordered chat and keeps the player's own chunk; the checkpoint after the refusal and the shutdown checkpoint both commit, one error lists every refused chunk with its counts, and a restarted server refuses the same chunks again; the decodable beacon record is not refused; after the WAL replay the server refuses the crafter and shelf chunks once each, never panics and keeps advancing game time",
        limits="a beacon record is decodable by construction, so its fixture is the runtime-path control, not a refusal; crafter and shelf records are validated by the importer through their block (mc-world test) and an imported record is keyed by its own position, so crafter and shelf records reach the server only as forged WAL images under a foreign record id that replay's id-based validator does not check; no conduit fixture exists, because replay validation and `validate_loaded` refuse a forged conduit record at start and imports validate it; byte identity of a refused record is a Cargo check; whether checkpoints decline beside the WAL-refused chunks is not asserted; the native client keeps its loading screen until the chunks within about 12 blocks of the camera are known, so fixtures keep two chunks away (see native-v2-corrupt-chunk-near-camera)",
    ),
    "native-v2-corrupt-chunk-near-camera": _entry(
        id="native-v2-corrupt-chunk-near-camera",
        summary="Known-red client repro: a refused chunk under the spawn keeps the native client on its loading screen",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-corrupt-chunk-near-camera",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_corrupt_block_entities.py",
                 "tools/harness/backends/anvil_corrupt.py", "tools/harness/backends/native_promotion_custody.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private world; one jukebox in the player's own chunk, six blocks from the player, record corrupted through an Anvil export and imported again; the same player rejoins",
        proves="when green: the client reaches in_play with a refused chunk beside the camera, stands on the delivered floor beside it (restart_player_grounded), and a forward step toward the refused column makes no server correction and stops at the column's face",
        limits="a repro of the client's loading/prediction gates, not a visual review: no frame is compared; the walk leg runs only on a grounded player (a run that never grounded is already red on restart_player_grounded); whether the refused column blocks an entering body and grounds one standing on it is asserted by the client unit tests, not here",
    ),
    "native-command-feedback": _entry(
        id="native-command-feedback",
        summary="Player command feedback obeys the gamerule",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-command-feedback", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/command_feedback_scene.json"),
        fixture="private native client, operator commands and ordered chat fences",
        proves="disabled success messages are absent, failure and chat remain visible, enabled success is visible",
        limits="native player command path; console behavior is covered separately by a Rust regression",
    ),
    "native-death-tilt": _entry(
        id="native-death-tilt",
        summary="A dying zombie turns about its feet on vanilla's deathTime curve",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-death-tilt", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/backends/death_tilt_oracle.py",
                 "tools/harness/death_tilt_scene.json"),
        fixture="private native client, one NoAI zombie killed under /tick freeze and stepped through its death against a plain backdrop",
        proves="the silhouette's top row and tipping-side column at each stepped deathTime match the Java 26.3 frames within the measured tolerance",
        limits="one zombie pose and camera on one rasterizer; needs a server that keeps the dead body for its 20 dead ticks",
    ),
    "native-frozen-game-age": _entry(
        id="native-frozen-game-age",
        summary="Frozen simulated age stays fixed across teleport and local input",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-frozen-game-age", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/frozen_game_age_scene.json"),
        fixture="private native client, operator freeze and teleport, local input",
        proves="received game age stays constant across held frames and teleport",
        limits="one native client; does not cover restart",
    ),
    "java-matrix-system-chat": _entry(
        id="java-matrix-system-chat",
        summary="Real loader system-chat receipts reach the Java matrix adapter",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="java-matrix-system-chat", requires=("xvfb",),
        sources=("tools/harness/backends/java_system_chat.py", "tools/harness/java_matrix_system_chat_scene.json"),
        fixture="one Java join and one unique server system-chat message",
        proves="the loader's received packet journal reaches matrix snapshot events",
        limits="one message; does not prove journal capacity or multi-message ordering",
    ),
    "java-matrix-console-fence": _entry(
        id="java-matrix-console-fence",
        summary="Matrix console acknowledgments stay out of player chat",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="java-matrix-console-fence", requires=("xvfb",),
        sources=("tools/harness/backends/java_console_fence.py",
                 "tools/harness/java_matrix_console_fence_scene.json"),
        fixture="one Java join, a real matrix console query and an ordered public chat sentinel",
        proves="the client receives public console chat but no internal marker before it",
        limits="one connected client; does not prove command success generally",
    ),
    "java-food-held-use": _entry(
        id="java-food-held-use",
        summary="Holding use continues eating while hunger allows it",
        owner="core:player", evidence="graphical", profile="entities",
        scenario_id="java-food-held-use", requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_food_held_use.py", "tools/harness/backends/client_probes.py"),
        fixture="two private plain Java 26.3 clients; an eating actor and an independent metadata observer",
        proves="held apples and dried kelp continue across item completion; release/repress and full hunger agree with server custody",
        limits="one vanilla Java version and food only; no shield animation or blocking claim",
    ),
    "java-bow-death": _entry(
        id="java-bow-death",
        summary="Dying during a bow draw clears the draw before the same bow returns",
        owner="core:player", evidence="graphical", profile="entities",
        scenario_id="java-bow-death", requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_bow_death.py", "tools/harness/backends/java_sprint_swim.py"),
        fixture="one Java 26.3 survivor and one Horizon observer, physical right mouse and keepInventory",
        proves="the peer receives no active draw after death and respawn; the same bow and ammo can shoot only after a new press",
        limits="covers the keepInventory form; an original saved-game grave recovery is separate evidence",
    ),
    "java-mounted-riptide": _entry(
        id="java-mounted-riptide",
        summary="A mounted Riptide release keeps the trident undamaged",
        owner="core:player", evidence="graphical", profile="entities",
        scenario_id="java-mounted-riptide", requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_mounted_riptide.py",),
        fixture="one Java 26.3 Survival rider, one ordinary boat, physical use and dismount in rain",
        proves="a seated release leaves the same boat and undamaged trident; the on-foot release launches and wears the trident once",
        limits="one boat and one client; not a general mount or Riptide trajectory parity check",
    ),
    "java-airborne-fall-rise": _entry(
        id="java-airborne-fall-rise",
        summary="A rise starts a new fall before the next stone landing",
        owner="core:player", evidence="graphical", profile="entities",
        scenario_id="java-airborne-fall-rise", requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_airborne_fall_rise.py",),
        fixture="one Java 26.3 Survival player physically releases Riptide while descending in rain; separate dry stone fall",
        proves="landing damage matches only the observed flight after the rise; the dry six-block drop still hurts",
        limits="one supported stone landing course; the owner's original repeated-jump route is separate",
    ),
    "mob-skeleton-bow": _entry(
        id="mob-skeleton-bow",
        summary="A skeleton aims before shooting and stops shooting when disarmed",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="mob-skeleton-bow", requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/mob_skeleton_bow.py", "tools/harness/backends/java_sprint_swim.py",
                 "tools/harness/backends/fauna_float.py"),
        fixture="one normally equipped skeleton, a survival Java 26.3 target and a creative Horizon witness",
        proves="both clients receive the same shooter and its arrow; draw precedes launch; the disarmed actor does not shoot",
        limits="single skeleton; inspect the frozen Horizon idle, pre-arrow draw and disarm frames separately",
    ),
    "java-stair-descent": _entry(
        id="java-stair-descent",
        summary="Real Java stair sprint preserves health while a six-block fall still hurts",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="java-stair-descent", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/java_stair_descent_scene.json"),
        fixture="one survival Java client, an eight-step oak descent and a separate six-block stone drop",
        proves="the server witnesses both arrivals; client health stays at 20 on the stairs and reaches 17 on the drop",
        limits="one straight stair shape and one Java client; mixed-client terrace comparison is separate",
    ),
    "java-fall-surface-damage": _entry(
        id="java-fall-surface-damage",
        summary="Dry stone and bed landings charge whole damage after surface effects",
        owner="core:player", evidence="graphical", profile="scene-shot",
        scenario_id="java-fall-surface-damage", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/java_fall_surface_damage_scene.json"),
        fixture="one Survival Java client, a full-block and a bottom-slab runway, one red bed",
        proves="6 and 4.5 blocks onto stone cost 3 and 1 HP; 6 and 8 blocks onto a bed cost 0 and 1 HP",
        limits="one client version and one bed; the owner field route and airborne relaunch are separate",
    ),
    "java-fractional-fall-damage": _entry(
        id="java-fractional-fall-damage",
        summary="A fractional dry stone drop costs one health point",
        owner="core:player", evidence="graphical", profile="scene-shot",
        scenario_id="java-fractional-fall-damage", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/java_fall_surface_damage_scene.json"),
        fixture="the full stone and bed landing fixture, with the slab before the bed",
        proves="six dry blocks cost 3 HP and a 4.5-block dry drop costs 1 HP before the bed checks",
        limits="this isolated stone runway does not represent the owner's repeated-jump route",
    ),
    "native-unloaded-eye": _entry(
        id="native-unloaded-eye",
        summary="A far teleport with not-yet-loaded eye terrain keeps the native session alive",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-unloaded-eye", requires=("xvfb",),
        sources=("tools/harness/backends/unloaded_eye.py", "tools/harness/unloaded_eye_scene.json"),
        fixture="unmodified real-server packet stream paused after the destination teleport until a window capture",
        proves="session survives unloaded eye, unknown medium stays null, actual-window frames advance and arriving water is observed",
        limits="one causal teleport on a private world; no packet fabrication, no full movement or rendering parity claim",
    ),
    "native-low-roof-house": _entry(
        id="native-low-roof-house",
        summary="Certify a house with an ordinary bed under a low roof",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-low-roof-house", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/low_roof_house_scene.json"),
        fixture="private world with a two-block-high enclosed house and paired bed",
        proves="the native player receives house certification despite absent breeding headroom",
        limits="certification only; villager sleep and breeding are not checked",
    ),
    "native-263-entity-rigs": _entry(
        id="native-263-entity-rigs", summary="26.3 sulfur cube, cushion, poplar boat and poplar chest boat render in the native client",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-263-entity-rigs", requires=("xvfb",),
        sources=("tools/harness/entity_263_rigs_scene.json",),
        fixture="private native client on the scene's own fixture world, windowed capture",
        proves="checks all four received entity types are submitted for rendering and visibly change their framed shot regions",
        limits="one fixture and one camera per shot; the visual review of each frame stays with the operator",
    ),
    "native-shelf-clock": _entry(
        id="native-shelf-clock", summary="A shelf clock shows its dial and hands in the native client",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-shelf-clock", requires=("xvfb",),
        sources=("tools/harness/shelf_clock_scene.json",),
        fixture="private native client on the scene's own fixture world, windowed capture",
        proves="checks the clock dial renders with the expected face and hands in the captured frame",
        limits="one fixture and one camera per shot; the visual review of each frame stays with the operator",
    ),
    "native-entity-visuals": _entry(
        id="native-entity-visuals", summary="Entity visuals (held items, name tags, fire, leash, mob poses) match 26.3 in the native client",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-visuals", requires=("xvfb",),
        sources=("tools/harness/entity_visuals_scene.json",),
        fixture="private native client on the scene's own fixture world, windowed capture",
        proves="checks the received entity metadata and the framed shots for the 26.3 visual layout",
        limits="one fixture and one camera per shot; the visual review of each frame stays with the operator",
    ),
    "native-crowd-stream": _entry(
        id="native-crowd-stream", summary="A 1300-mob overhead crowd renders under Entity Distance 500% and stays inside the dynamic stream",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-crowd-stream", requires=("xvfb",),
        sources=("tools/harness/crowd_stream_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, 1300 NoAI cows on a 0.75-block grid at y=100 with a spectator camera 75 blocks above them, render distance 8, server view distance 10, graphics preset low, Entity Distance 500%",
        proves="entity culling honours `Entity.setViewScale` (`crowd_entities_rendered`: 1300 mobs past the un-scaled AABB.getSize * 64 reach are eligible and submitted) and the entity pass stops at its share of the dynamic stream (`crowd_stream_bounded`: `entity_extraction.dropped_over_budget` above 0) with the frame completed (`crowd_client_survived`)",
        limits="one overhead camera and one crowd size; which bodies fall past the share is the pass's choice, and the pre-fix crash itself is the pinned hz-compare receipt on the row, not this scene",
    ),
    "native-item-bars": _entry(
        id="native-item-bars", summary="Item durability bars and item counts render on the hotbar",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-item-bars", requires=("xvfb",),
        sources=("tools/harness/item_bars_scene.json",),
        fixture="private native client on the scene's own fixture world, windowed capture",
        proves="checks the received hotbar/durability observation and the framed shot",
        limits="one fixture and one camera per shot; the visual review of each frame stays with the operator",
    ),
    "native-entity-fire": _entry(
        id="native-entity-fire", summary="A burning entity's fire layer carries the vanilla flame bands",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-fire", requires=("xvfb",),
        sources=("tools/harness/entity_fire_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary pig at a fixed pad and camera, burning and then plain, HUD default",
        proves="two rows on one scene: `fire_layer_present` (MODEL-ENTITY-FIRE) - the burning frame submits one `EntityFire` slice only when the client dispatches the overlay, proven by the committed dispatch-deletion pair (control client:6608f21c, restore client:07d879cd, 3+3 takes) - and `fire_band_span` (MODEL-ENTITY-FIRE-BANDS) - 2.331 blocks for the 26.3 bands against the pre-image's 1.827, asserted as |span - 2.331| <= 0.01 with `fire_bands_start_at_the_feet` pinning the lowest fire vertex on the body's own bbox bottom within 0.002, both read from `entity_extraction.entity_layer_geometry` without pixels",
        limits="one entity (a pig, two bands) and the layer geometry only; the sprite parity, the u mirroring, the camera-facing rotation, the light-15 emission and the exact texel parity stay unit-covered (`fire_bands_follow_the_vanilla_flame_feature_numbers`), and the dispatch pair is recorded in docs/bugs/promotions/MODEL-ENTITY-FIRE.hunks.md",
    ),
    "native-entity-tnt": _entry(
        id="native-entity-tnt", summary="A primed TNT submits its block in the entity pass",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-tnt", requires=("xvfb",),
        sources=("tools/harness/entity_tnt_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary primed TNT with a 1000-tick fuse at a fixed pad and camera, HUD default",
        proves="the frame's own submitted block layer (`entity_extraction.entity_layer_geometry`, CM-4): exactly one 36-index (six-quad) block layer - `ItemCutout`, or `EntityCutout` while the five-tick white-flash phase is on - spanning 1.000 blocks on every axis, which is the vanilla `TntRenderer` at scale 1 while `fuseRemaining >= 10` (the swell `1 + 0.3 * clamp(1 - r/10, 0, 1)^4` applies only below 10, so a 1000-tick fuse is exactly 1.0), against an empty frame with no such layer",
        limits="the draw call and the unswelled block only; the swell and white-flash formulas stay unit-covered (`world_fx_tests`), the falling block has its own scene (`native-entity-falling-block`) and the lightning bolt its own (`native-entity-lightning`), and the swell/flash scene is still to be written",
    ),
    "native-entity-falling-block": _entry(
        id="native-entity-falling-block", summary="A falling block submits its received block in the entity pass",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-falling-block", requires=("xvfb",),
        sources=("tools/harness/entity_falling_block_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one NoGravity `minecraft:falling_block` carrying the authored `{BlockState:{Name:\"minecraft:stone\"}}` at a fixed pad and camera, HUD default",
        proves="the frame's own submitted block layer (`entity_extraction.entity_layer_geometry`, CM-4): exactly one 36-index (six-quad) block layer - `ItemCutout`, or `EntityCutout` if the state draws on the entity pass - spanning 1.000 blocks on every axis, which is the received `BlockState`'s cube at scale 1 (a falling block has no fuse, so no swell and no white-flash phase), against an empty frame with no such layer; `entity_extraction.eligible >= 1` and the `falling-block-entities` operator dump listing `minecraft:falling_block` prove the summoned entity reached the client, so a refused summon cannot read as the deleted dispatch",
        limits="the draw call and the received state's cube only; the state's texels and the module's own geometry stay unit-covered (`world_fx_tests`), and the dispatch pair is recorded in docs/bugs/promotions/MODEL-ENTITY-FALLING-BLOCK-DRAW.hunks.md",
    ),
    "native-entity-lightning": _entry(
        id="native-entity-lightning", summary="A lightning bolt submits its bolt tubes in the entity pass",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-lightning", requires=("xvfb",),
        sources=("tools/harness/entity_lightning_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one summoned `minecraft:lightning_bolt` at a fixed pad and camera, killed and summoned again for eight attempts, HUD default",
        proves="at least one frame's own `Lightning` layer (`entity_extraction.entity_layer_geometry`, CM-4) with the 1008 indices `world_fx::append_lightning` derives (13 spine segments plus two 4-segment branches, each an inner 0.09 and an outer 0.28 tube, four quads of six indices per tube) and the 128-block spine height; the `empty` frame carries no `Lightning` layer and the `bolt-entities` dump lists `minecraft:lightning_bolt`, so a failed summon cannot read as the deleted dispatch",
        limits="the dispatch and the tube numbers only; the bolt's texels, the flash cadence (`lightning_life`/`lightning_flashes`) and the side branches' shape stay unit-covered (`world_fx_tests`), and the dispatch pair is recorded in docs/bugs/promotions/MODEL-ENTITY-LIGHTNING-DRAW.hunks.md",
    ),
    "native-baby-armor": _entry(
        id="native-baby-armor", summary="A baby humanoid's armour shells carry the jar's own depths",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-baby-armor", requires=("xvfb",),
        sources=("tools/harness/baby_armor_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one baby drowned (`IsBaby:1b`, NoAI, `Rotation:[0f,0f]`) wearing a diamond helmet and chestplate at a fixed pad and camera, HUD default; a drowned rather than a zombie because `crowd::KINDS` draws zombies through the GPU crowd renderer, which reports no layer geometry",
        proves="the armour layer's own bbox (`entity_extraction.entity_layer_geometry`, CM-4, the largest `Armor*` slice) as the scale-free ratio depth/width (`armour_z_over_x_in_range` 1.00..1.15): measured on the pair's own pinned clients before the ledger pair, the jar's `createBabyArmorMeshSet` shells span 9.02 x 12.86 x 9.66 px, ratio 1.071, against the hand-fitted pre-image's 16.38 x 16.13 x 10.50, ratio 0.641; `baby_armor_cpu_path` holds the fixture on the CPU path and the yaw-0 summon keeps x and z apart",
        limits="the drowned family's shells' own bounding depths only; the shoulder texels (the see-through row), the legging band under the boots and the generic `armor_baby_*` reachability stay with MODEL-OPUS-N5/N7 and their own witnesses, and the pair is recorded in docs/bugs/promotions/MODEL-OPUS-N1.hunks.md",
    ),
    "native-baby-armor-shells": _entry(
        id="native-baby-armor-shells", summary="Baby armour shells at the jar's texel density, bands and reachability",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-baby-armor-shells", requires=("xvfb",),
        sources=("tools/harness/baby_armor_shells_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one baby drowned (`IsBaby:1b`, NoAI, `Rotation:[0f,0f]`) wearing a diamond helmet and chestplate, golden leggings and iron boots at a fixed pad and camera, HUD default; the run names the pinned client tree in `KRASNOKAMEN_CLIENT_ROOT`, whose root the receipt records as `details.root`",
        proves="three rows on one summoned wearer, from the pinned client's own authored rigs plus the frame: MODEL-OPUS-N6 `baby_armor_shell_faces_sample_the_jar_rects` - every one of the 20 shells' 270 faces has `HumanoidModel.createBabyArmorMesh`'s box grown by the slot's `BABY_*_ARMOR_DEFORMATION` (the piglins' 0.7/0.6) at the jar's texOffs, so its texture rectangle is the jar's and its texel density is `rect / (size + 2 * grow)`, vanilla's own (0.42..1.15 here, tightest on the piglins' 1-px boot band, never 1:1); MODEL-OPUS-N5 `baby_leggings_band_is_the_jars` - the visible band (boot top minus chestplate bottom) is 1.9 px for zombie/husk/drowned/zombie villager and 1.5 px for the piglins, the jar's numbers, against the hand-fitted pre-image's 1.0/1.5/1.0; MODEL-OPUS-N7 `baby_armor_family_shells_reachable` - the 20 family shell files exist, `armor_baby_{head,chest,legs,feet}` do not, and the frame's `Armor*` slices carry exactly the four drowned shells' 54 quads (324 indices), so the resolver's family shells are what the client submits",
        limits="the drowned family on the frame; the other five wearers' numbers are authored-file checks, not frames. The shoulder texels stay MODEL-OPUS-N1's `native-baby-armor`, and the shapes of the baby bodies stay unit-covered. The authored files are read from `KRASNOKAMEN_CLIENT_ROOT`, so a run without that pin fails `baby_armor_client_root_pinned` instead of reading another tree.",
    ),
    "native-zombie-limb-uv": _entry(
        id="native-zombie-limb-uv", summary="A zombie submits its authored limb UVs",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-zombie-limb-uv", requires=("xvfb",),
        sources=("tools/harness/zombie_limb_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, a stationary glowing zombie and husk at a fixed pad and camera; glowing routes both visible bodies to the CPU path, then the zombie is removed for a husk-only capture",
        proves="the shared 432-index body layer has the authored UV digest including the zombie left arm and left leg, and the husk-only frame retains its independent digest",
        limits="two subjects share one texture atlas layer, so the first digest covers both rigs rather than isolating each bone; giant asset texels remain unit-covered",
    ),
    "native-giant-limb-uv": _entry(
        id="native-giant-limb-uv", summary="A giant submits its authored limb UVs in its own frame",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-giant-limb-uv", requires=("xvfb",),
        sources=("tools/harness/zombie_limb_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, the same pad and run as the zombie scene: after the zombie and husk captures both are removed and one stationary glowing giant is summoned at the same feet and face, then the camera pulls back to hold its 12-block body",
        proves="the giant is the frame's only submitted entity, so the 216-index body layer's authored UV digest names the giant rig alone (its left arm and left leg), independent of the zombie and husk digests",
        limits="the giant's own rig only; it shares the zombie texture atlas layer, so this frame is what separates its UVs from the other two rigs",
    ),
    "native-cminor-chick": _entry(
        id="native-cminor-chick", summary="A baby chicken draws the child assembly, not the adult-style stack",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-cminor-chick", requires=("xvfb",),
        sources=("tools/harness/cminor_models_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one CPU-path baby chicken per shot at a fixed pad and camera, HUD default: a temperate chick (`IsBaby:1b`, NoAI) and a `variant:'minecraft:cold'` chick, `Rotation:[0f,0f]`",
        proves="`entity_extraction.entities` names `chicken_baby` / `cold_chicken_baby` and the largest `EntityCutout` layer's world bounds give the child silhouette: height/width 0.80..1.50, where the pre-image's adult-style stack measures 1.83 (6 px wide, 11 tall against the child's 6x6), with the feet on the pad top",
        limits="one camera and one frame per climate; the beak/toe texels stay unit-covered (krasnokamen_models::tests), and the frames still need a visual review",
    ),
    "native-cminor-cows": _entry(
        id="native-cminor-cows", summary="The cold and warm cow and calf draw their climate rigs",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-cminor-cows", requires=("xvfb",),
        sources=("tools/harness/cminor_models_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one cow per shot at a fixed pad and camera, HUD default: the cold and warm adult and calf (`variant:'minecraft:cold'`/`'minecraft:warm'`, `IsBaby:1b` for the calves), each NoAI with `Rotation:[0f,0f]`",
        proves="the frame's `entities` record names `cold_cow`, `cold_cow_baby`, `warm_cow` and `warm_cow_baby` - the rig `presentation::rig` selects from the variant's `model` only when the client ships it, so the temperate fallback (`cow`) is the pre-image's red - and the layer's bounds put each rig on the pad top",
        limits="one camera and one frame per animal; the stub horn shape and the pink muzzle island stay unit-covered, and the frames still need a visual review",
    ),
    "native-cminor-nautilus": _entry(
        id="native-cminor-nautilus", summary="The warm zombie nautilus draws its authored shell down to its feet",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-cminor-nautilus", requires=("xvfb",),
        sources=("tools/harness/cminor_models_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one `minecraft:zombie_nautilus` with `variant:'minecraft:warm'`, NoAI, at a fixed pad and camera, HUD default; the nautilus is not a `crowd::KINDS` member, so it reports its own layer",
        proves="the frame's `entities` record names `warm_zombie_nautilus` (the pre-image ships no such rig, so the warm variant cannot resolve and no warm shell draws) and the layer's lowest geometry sits on the pad top, so the shell reaches the feet instead of floating",
        limits="one camera and one frame; the face's heading and the fan/tentacle texels stay unit-covered, and the frame still needs a visual review",
    ),
    "native-cminor-holy-chest": _entry(
        id="native-cminor-holy-chest", summary="The holy battle chest draws armour cubes, not static effect planes",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-cminor-holy-chest", requires=("xvfb",),
        sources=("tools/harness/cminor_models_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one `minecraft:armor_stand` at a fixed pad and camera with `equipment:{chest:{id:'minecraft:iron_chestplate',components:{'minecraft:equippable':{slot:'chest',asset_id:'krasnokamen_battle:holy'}}}}` (the equippable asset plus slot 4 selects `minecraft:battle_holy_chest#main`), HUD default; an armour stand is not a `crowd::KINDS` member, so its armour layer is reported",
        proves="the armour layer's own slice is the authored 20-cube set: 720 indices and a 0.995-block height, against the pre-image's twelve effect planes (1152 indices, 1.937 blocks tall), both measured on the pair's own pinned clients",
        limits="one camera and one frame; the armour texels stay unit-covered (`holy_chest_omits_static_effect_planes_but_keeps_armor`), and the frame still needs a visual review",
    ),
    "native-entity-bogged": _entry(
        id="native-entity-bogged", summary="A bogged submits the 26.3 rig's own cube layer",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-bogged", requires=("xvfb",),
        sources=("tools/harness/bogged_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one NoAI `minecraft:bogged` at a fixed pad and camera, HUD default; a bogged is not a `crowd::KINDS` member, so its layers are reported",
        proves="the frame's own largest `EntityCutout` slice (`entity_extraction.entity_layer_geometry`, CM-4) is the rig's single texture layer with 468 indices and 78 quads (`rig_layer_indices`), the vanilla 26.3 cube list `b40b8d63` authors, against the pre-image's 216 indices and 36 quads; the `empty` frame carries no such layer and the `bogged-entities` dump lists `minecraft:bogged`",
        limits="one rig's cube layer only; the mirror flags' UV winding (which has no count or bounds effect) stays unit-covered (`left_side_mirror_flags_follow_the_26_3_layers`), and the pair is recorded in docs/bugs/promotions/MODEL-OPUS-N8.hunks.md",
    ),
    "native-entity-stray": _entry(
        id="native-entity-stray", summary="A stray submits the 26.3 rig's hat cube layer",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-stray", requires=("xvfb",),
        sources=("tools/harness/stray_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one NoAI `minecraft:stray` at a fixed pad and camera, HUD default; the stray (not a skeleton: `crowd::KINDS` draws skeletons through the GPU crowd renderer, which reports no layer geometry at all) stays on the CPU path, which `rig_cpu_path` asserts",
        proves="the frame's own largest `EntityCutout` slice (`entity_extraction.entity_layer_geometry`, CM-4) is the rig's single texture layer with 252 indices and 42 quads (`rig_layer_indices`), the vanilla 26.3 hat cube `6d4540e3` authors, against the pre-image's 216 and 36; the `empty` frame carries no such layer and the `stray-entities` dump lists `minecraft:stray`",
        limits="the hat cube's addition only; the cow/mooshroom horn mirror and the glow-squid tentacle yaw are UV/offset effects with no count or bounds change and stay unit-covered (`cow_horn_cube_and_humanoid_hat_follow_the_26_3_layers`), and the pair is recorded in docs/bugs/promotions/MODEL-OPUS-N10.hunks.md",
    ),
    "native-wither-skull": _entry(
        id="native-wither-skull", summary="A wither skull's binding reports the texture its state selected",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-wither-skull", requires=("xvfb",),
        sources=("tools/harness/wither_skull_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one NoAI `minecraft:wither_skull` at a fixed pad and camera, HUD default",
        proves="the captured frame's per-entity selection report (`entity_extraction.entities`) names the texture the skull's binding chose: `entity/wither/wither.png` for a normal skull (`wither_skull_texture_selected`); the pre-image has no wither-skull material branch, so the binding cannot resolve and the entity is `unrendered` with no record at all - the row's own symptom. The `empty` frame carries no record and the `wither-skull-entities` dump lists `minecraft:wither_skull`",
        limits="the selected texture name only; the `DATA_DANGEROUS` branch's invulnerable texture needs a skull the server marks dangerous, which no scene fixture can set yet, so it stays unit-covered (`entity_selection_coverage_wither_skull_material_tracks_received_dangerous_flag`)",
    ),
    "native-pufferfish": _entry(
        id="native-pufferfish", summary="A pufferfish submits the vanilla UV window on its one layer",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-pufferfish", requires=("xvfb",),
        sources=("tools/harness/pufferfish_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one `minecraft:pufferfish` at a fixed pad and camera, HUD default; the fish stays on the CPU path (not a `crowd::KINDS` member) and reports one `EntityCutout` layer of 216 indices",
        proves="the layer's quantized UV digest (`entity_extraction.entity_layer_geometry[].uv_digest`, computed from the submitted vertices) equals the window the 26.3 lookup authors, `6516760699778354735`; with `35df28a0` reverted the same 216 indices sample the warped pre-fix window and the digest is `11239401158979007999`, so the assertion flips on the fix alone (`pufferfish_layer_uv_digest`)",
        limits="one state's layer only; the medium and big states, the boat hulls of the same commit and the zero-UV-face rows keep their own witnesses, and the pair is recorded in docs/bugs/promotions/MODEL-OPUS-9.hunks.md",
    ),
    "native-item-pose": _entry(
        id="native-item-pose", summary="A dropped copper-golem statue item renders the pose its state names",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-item-pose", requires=("xvfb",),
        sources=("tools/harness/item_pose_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, two dropped `minecraft:item` stacks of one statue (block_state copper_golem_pose standing, then star) at a fixed pad and camera, one shot each, `Age:-32768s` so neither despawns",
        proves="the single `ItemCutout` layer's x-span follows the item's pose: the star frame spans 1.60x its standing frame with the fix, while the re-landing reverted (control) differs by 3% (0.97x) because both frames are the standing rig under the item root's rotation (`statue_pose_widens_the_item_layer`); the `item-pose-entities` dump lists `minecraft:item`",
        limits="the dropped-item path only (the item path reports no per-entity selection record, so no rig name is asserted); the held-item display contexts, the seven spear `swap_animation_scale` items and the statue's other two poses keep their own witnesses, and the pair is recorded in docs/bugs/promotions/MODEL-ITEM-POSE.hunks.md",
    ),
    "native-rig-guardian": _entry(
        id="native-rig-guardian", summary="The guardian and baby bee submit exactly the vanilla layer's cubes",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-rig-guardian", requires=("xvfb",),
        sources=("tools/harness/rig_guardian_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary mob per shot at a fixed pad and camera (guardian, baby bee), HUD default",
        proves="the two rigs' own entity-pass index counts (CM-4 `entity_indices_by_material`, cloud-free) equal the vanilla 26.1.2 layer dump: guardian 792 (22 cubes x 6 faces x 6 indices), baby bee 324 (9), against the pre-image 612 and 468, and the guardian's own cutout height is 1.4912 blocks +-0.04 - the dump's twelve spikes reach 27.89 px above and 4.03 px below, where the pre-image reads 1.3761 and a spike-less rig 1.0 (all in `guardian_spikes_and_bee_legs_submitted`)",
        limits="cube counts and the cutout's bounding height, one species per shot and a fixed camera; the spikes' pivot placement and the parts' exact shapes stay with the client's model regression tests",
    ),
    "native-rig-allay": _entry(
        id="native-rig-allay", summary="The allay submits the vanilla rig and holds the game's wing pose",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-rig-allay", requires=("xvfb",),
        sources=("tools/harness/rig_allay_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary allay at a fixed pad and camera, HUD default",
        proves="the allay's own `EntityCutout` slice (CM-4, cloud-free) inside the derived flap envelope 0.68..1.03 (`allay_wing_span_within_wings`): the pre-image's baked-spread wings read 1.122, the vanilla rig with AllayModel.setupAnim sweeps 0.7014..1.0135 over the flap, and both bounds are computed from the dump before the pair",
        limits="one entity and one bbox: the envelope cannot separate a rig without the pose from one with it (0.6937 rest pose), which the client unit test allay_wings_take_the_vanilla_setup_anim_pose pins instead",
    ),
    "native-rig-hoglin": _entry(
        id="native-rig-hoglin", summary="The hoglin submits the vanilla 26.3 layer's ears, horns and mane",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-rig-hoglin", requires=("xvfb",),
        sources=("tools/harness/rig_hoglin_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary `minecraft:hoglin` at a fixed pad and camera, HUD default; a hoglin is not a `crowd::KINDS` member, so its layer is reported",
        proves="the frame's own `EntityCutout` slice (CM-4, cloud-free) is the vanilla 26.3 `HoglinModel.createBodyLayer` cube list: 396 indices / 66 quads (11 cubes), against the pre-image's 540 / 90 (15 cubes: the tusks as their own bones, two-cube legs), and its bbox reads the dump's authored extents - the ears' 1.4049-block span and the mane's 1.9376-block height against 1.0521 / 1.4000 on the pre-image (`hoglin_ears_and_tusks_are_the_vanilla_layer`); the `empty` frame carries no rig layer and the `hoglin-entities` dump lists `minecraft:hoglin`",
        limits="one rig's cube list and rest-pose bbox at one camera; the horns' front reach (2.5157 blocks) is reported, not asserted, and the texel placement inside the vanilla UV windows stays unit-covered (`post_rc4_reauthored_rigs_keep_their_reference_silhouettes`)",
    ),
    "native-rig-strider": _entry(
        id="native-rig-strider", summary="The strider submits the vanilla 26.3 body, bristle fans and legs",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-rig-strider", requires=("xvfb",),
        sources=("tools/harness/rig_strider_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary `minecraft:strider` at a fixed pad and camera, HUD default; no earlier scene summoned a strider, and a strider is not a `crowd::KINDS` member",
        proves="the frame's own `EntityCutout` slice (CM-4, cloud-free) is the vanilla 26.3 `AdultStriderModel.createBodyLayer` cube list: 324 indices / 54 quads (9 cubes: the 16x14x16 body with no head bone, six flat bristle fans, two legs), against the pre-image's 756 / 126 (21 cubes: a head cube carrying six three-bone bristle chains), and its bbox reads the dump's authored extents - the fans' 1.9642-block span and the body's 1.0000-block depth against 1.2317 / 0.8750 (`strider_bristles_and_proportions_are_the_vanilla_layer`); the `empty` frame carries no rig layer and the `strider-entities` dump lists `minecraft:strider`",
        limits="one rig's cube list and rest-pose bbox at one camera; the height (1.8125 blocks) is reported, not asserted, and the bristle-fan UV overrides stay unit-covered (`post_rc4_reauthored_rigs_keep_their_reference_silhouettes`)",
    ),
    "native-rig-fauna": _entry(
        id="native-rig-fauna", summary="Four small mob rigs render at the vanilla layer dump's extents",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-rig-fauna", requires=("xvfb",),
        sources=("tools/harness/rig_fauna_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary NoAI mob per shot at a fixed pad and camera (rabbit, fox, panda, vex), HUD default",
        proves="each framed rig's own `EntityCutout` slice (CM-4, cloud-free) is the vanilla layer: the cube count is the dump's (rabbit 9, fox 10, panda 9, vex 7 cubes; six faces each, so 324/360/324/252 indices) and every per-axis span in blocks equals the authored dump extents (`<species>_rig_cube_count`, `<species>_rig_spans_are_vanilla`, tolerance 0.06 = the client's own idle pose, up to 0.041 block between runs of one binary, plus rounding), which a count alone cannot do for the vex: its pre-image bakes the wings spread (14.3 px against 5.8 px across) at the same 42 quads",
        limits="one species per shot, the layer's cube count and bounding spans only; which face carries which texels, and the parts' pivots under each species' own animation, stay with the client's model regression tests",
    ),
    "native-rig-horses": _entry(
        id="native-rig-horses", summary="The five equine rigs render at the vanilla layer dump's extents",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-rig-horses", requires=("xvfb",),
        sources=("tools/harness/rig_horses_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client with `KRASNOKAMEN_CLIENT_CROWD=0`, one stationary NoAI mob per shot at a fixed pad and camera (horse, donkey, mule, skeleton_horse, zombie_horse), HUD default",
        proves="each framed rig's own `EntityCutout` slice (CM-4, cloud-free) is the vanilla layer: the dump's cube count (horse 12, donkey 14, mule 14, skeleton_horse 12, zombie_horse 12) and every per-axis span in blocks equal the authored extents (`<species>_rig_cube_count`, `<species>_rig_spans_are_vanilla`, tolerance 0.06 = the client's own idle pose, up to 0.041 block between runs of one binary, plus rounding) - the horse keeps 12 cubes on both trees, so only the spans separate the invented 10.1 x 33.747 x 41.026 px rig from the vanilla 11.11 x 37.122 x 45.129 px one",
        limits="one species per shot; the crowd renderer is switched off for the fixture, so the assertion reads the CPU pass the crowd composite is built from rather than the instanced draw, and the saddle/horse-armour overlay rigs are not equipped here (unit-covered)",
    ),
    "native-zombie-horse-saddle": _entry(
        id="native-zombie-horse-saddle", summary="A Survival saddle transfers only to a tamed zombie horse",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-zombie-horse-saddle", requires=("xvfb",),
        sources=("tools/harness/zombie_horse_saddle_scene.json", "tools/harness/backends/zombie_horse_saddle.py"),
        fixture="private Native Survival actor and two separately summoned adults on the same side-view pad",
        proves="ordinary main-hand use transfers the one saddle to the same tamed horse without mounting; the owned but untamed adult keeps the saddle in the player's hand and admits no rider",
        limits="one Linux Native client; crowd draws off to read the rendered saddle layer; not natural taming or all mounts",
    ),
    "native-zombie-horse-inventory": _entry(
        id="native-zombie-horse-inventory", summary="A tamed zombie horse opens its inventory on Survival sneak-use",
        owner="core:gameplay", evidence="graphical", profile="scene-shot",
        scenario_id="native-zombie-horse-inventory", requires=("xvfb",),
        sources=("tools/harness/zombie_horse_saddle_scene.json", "tools/harness/backends/zombie_horse_saddle.py"),
        fixture="one Native Survival player and a summoned adult zombie horse on the equine pad",
        proves="one secondary main-hand interaction reaches the server for the same horse; the empty saddle slot opens without debit or mounting, then exposes the saddle equipped by ordinary use after mounting and dismounting",
        limits="summoned adult and one player; does not cover another actor, armor or persistence",
    ),
    "native-skeleton-horse-tame-interaction": _entry(
        id="native-skeleton-horse-tame-interaction",
        summary="A tamed skeleton horse opens its inventory on Survival sneak-use without taking the saddle",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-skeleton-horse-tame-interaction", requires=("xvfb",),
        sources=("tools/harness/zombie_horse_saddle_scene.json",
                 "tools/harness/backends/skeleton_horse_tame_interaction.py"),
        fixture="private Native Survival actor on the original equine pad with separately summoned adults",
        proves="same tamed adult opens the horse menu without taking the saddle or mounting; ordinary use then transfers it, and bare or owner-only wild adults decline empty-hand use",
        limits="one Linux Native client; summoned adults only, no trap, network peer or armor test",
    ),
    "java-camel-mounted-inventory": _entry(
        id="java-camel-mounted-inventory", summary="A rider opens the inventory of a fresh adult camel",
        owner="core:gameplay", evidence="graphical", profile="scene-shot",
        scenario_id="java-camel-mounted-inventory", requires=("xvfb",),
        sources=("tools/harness/camel_mounted_inventory_scene.json", "tools/harness/backends/camel_mounted_inventory.py"),
        fixture="private Java Survival client, a fresh adult camel with no authored Tame flag",
        proves="the physical inventory key opens the horse menu while the same player stays mounted on the same camel",
        limits="rider access only; occupied-camel observer access is a separate two-client check",
    ),
    "native-rig-parity": _entry(
        id="native-rig-parity", summary="A re-authored rig submits the vanilla layer's own parts",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-rig-parity", requires=("xvfb",),
        sources=("tools/harness/rig_parity_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary mob per shot at a fixed pad and camera (hoglin, guardian, allay, vex, baby bee), HUD default",
        proves="each framed rig's own entity-pass `EntityCutout` count (CM-4, cloud-free) as evidence only: MODEL-OPUS-10 promotes on `native-rig-guardian` now, and the allay horizontal span is asserted as a derived envelope 0.68..1.03 (`allay_wing_span_within_wings`): with the vanilla `AllayModel.setupAnim` pose applied the flap sweeps the span over 0.7014..1.0135, the pre-image's baked-spread wings read 1.122, and the envelope does not witness the pose itself (see MODEL-OPUS-11)",
        limits="one species per shot, counts only and no promotion: the rig is the `EntityCutout` slice of CM-4's cloud-free per-material pass, each frame must hold exactly one entity, and the parts' exact vanilla shapes plus the rigs whose count did not change (rabbit, fox, panda, vex, crowd-rendered horse family) stay unit-covered",
    ),
    "native-shield-gui": _entry(
        id="native-shield-gui", summary="The shield's GUI icon is the vanilla 26.3 plate size",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-shield-gui", requires=("xvfb",),
        sources=("tools/harness/shield_gui_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, empty hotbar then a shield in slot 0 and paper in slot 1, fixed camera and GUI scale",
        proves="the shield icon's own height in the first hotbar cell (`shield_icon_height_is_vanilla_plate`), so the cell draws the 12x22 vanilla plate (46x25 px here) instead of the earlier 10x16 one (34x21 px); the width is reported, not asserted",
        limits="one item model and the icon's plate height only; the held/first-person shield poses and the banner-pattern overlay stay unit-covered",
    ),
    "native-pane-gui": _entry(
        id="native-pane-gui", summary="A stained-glass-pane GUI icon blends one facing quad",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-pane-gui", requires=("xvfb",),
        sources=("tools/harness/pane_gui_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, empty hotbar then a red stained-glass pane in slot 0, red wool in slot 1 and paper in slot 2, fixed camera and GUI scale",
        proves="the pane icon's effective opacity read from its own pixels against the same-dye opaque wool icon (`pane_icon_single_facing_quad`): measured 0.7012 with the cull and 1.0606 without it (1.512x, the audit's ~1.5x too opaque), ceiling 0.86",
        limits="one dye's pane and wool icons at GUI scale 3; the 15-icon audit grid, held-pose and block-item transparency stay unit-covered",
    ),
    "native-entity-camel-husk": _entry(
        id="native-entity-camel-husk", summary="A camel_husk submits the vanilla 26.3 camel rig",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-camel-husk", requires=("xvfb",),
        sources=("tools/harness/camel_husk_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one NoAI camel_husk at a fixed pad and camera, HUD default",
        proves="the framed rig's own entity-pass `EntityCutout` count (`rig_layer_indices`): the invented camel the pre-image copied is 72 quads (432 indices), the vanilla camel the fix authors is 30 quads (180 indices)",
        limits="one stationary camel_husk and counts only; the seat test and the camel/camel_husk byte identity stay unit-covered",
    ),
    "native-toast": _entry(
        id="native-toast", summary="The join-time unsecure-server toast is drawn and then clears",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-toast", requires=("xvfb",),
        sources=("tools/harness/toast_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client joining a remote (non-local) server, two seconds after Play and eighteen seconds later",
        proves="the top-right toast panel is drawn two seconds after Play (dark pixels in the panel's own rectangle) and gone eighteen seconds later",
        limits="join-time system toast only; native-gameplay-toasts covers the advancement and recipe panels",
    ),
    "native-gameplay-toasts": _entry(
        id="native-gameplay-toasts", summary="Picking up cobblestone shows advancement and recipe toasts",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-gameplay-toasts", requires=("xvfb",),
        sources=("tools/harness/gameplay_toasts_scene.json", "tools/harness/backends/gameplay_toasts.py"),
        fixture="fresh windowed native client on a fixed pad, one cobblestone picked up after the join warning clears",
        proves="the recipe book gains displays and the distinct advancement and recipe panels with their title ink appear and clear",
        limits="one survival pickup on one private server; no pixel-perfect Java layout claim",
    ),
    "native-cape": _entry(
        id="native-cape", summary="A published profile cape is drawn on the third-person avatar",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-cape", requires=("xvfb",),
        sources=("tools/harness/cape_scene.json", "tools/harness/backends/scene_shot_checks.py",
                 "tools/harness/backends/velocity_forwarder.py"),
        fixture="private native client logged in through a Velocity modern-forwarding stand-in carrying jeb_'s real"
                " Mojang-signed textures property (SKIN and CAPE); one bare-chested player in third person",
        proves="the entity pass carries exactly one `ArmorCutoutNoCull` slice of 36 indices / 6 quads with the cape"
               " cube's authored 0.625 x-span (`cape_layer_indices`, `cape_layer_x_span`), i.e. `minecraft:cape#main`"
               " drawn from the published cape region; an elytra replaces it",
        limits="one profile and one camera; the cape's sway and the texture's own pixels are reported, not asserted",
    ),
    "native-placed-head-listed": _entry(
        id="native-placed-head-listed", summary="A listed, published profile skins the placed player head",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-placed-head-listed", requires=("xvfb",),
        sources=("tools/harness/player_head_listed_scene.json", "tools/harness/backends/scene_shot_checks.py",
                 "tools/harness/backends/velocity_forwarder.py"),
        fixture="private native client logged in through a Velocity modern-forwarding stand-in carrying deadmau5's"
                " real signed textures property; one placed head at one block: an unlisted name, then the listed name",
        proves="the listed frame's head ROI is the published skin (white/blue palette and a large pixel change against"
               " the unlisted default-skin frame), so the listed PlayerInfo property reaches the placed head; the"
               " head+hat shells stay unit-covered",
        limits="one profile and one camera; the hat cube is the same 12-quad rig in both frames and is transparent in"
               " parts of the published overlay, so it is not pixel-asserted here",
    ),
    "native-player-head-item-listed": _entry(
        id="native-player-head-item-listed", summary="A held head item uses its listed profile skin",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-player-head-item-listed", requires=("xvfb",),
        sources=("tools/harness/player_head_item_listed_scene.json", "tools/harness/backends/scene_shot_checks.py",
                 "tools/harness/backends/velocity_forwarder.py"),
        fixture="native client with deadmau5's signed profile, holding an unlisted then a listed head item",
        proves="the held item changes from the default skin to the listed profile's blue hood",
        limits="one profile and the held-item surface; other item surfaces are not asserted",
    ),
    "native-battle-pack-push": _entry(
        id="native-battle-pack-push", summary="A server-offered battle pack is applied by the native client",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-battle-pack-push", requires=("xvfb",),
        sources=("tools/harness/battle_pack_push_scene.json", "tools/harness/backends/battle_pack_fixture.py",
                 "tools/harness/backends/native_promotion_custody.py", "tools/harness/backends/scene_shot_checks.py"),
        fixture="a private server offers the checked-in battle pack over loopback HTTP without a local pack folder",
        proves="the client applies the offered pack and draws the longsword's gold guard and holy armour's gold shoulders",
        limits="one configuration-phase offer",
    ),
    "native-potion-impact": _entry(
        id="native-potion-impact", summary="A splash potion impact produces its received particles",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-potion-impact", requires=("xvfb",),
        sources=("tools/harness/potion_impact_scene.json", "tools/harness/backends/scene_shot_checks.py",
                 "tools/harness/backends/potion_impact_wire.py"),
        fixture="a summoned splash potion falls onto a stone pad in a windowed native viewer",
        proves="the unmodified viewer wire carries a 2002 event and a blue particle burst appears at impact",
        limits="one normal splash event and fixed camera; instant-effect 2007 and custom colors remain unit-covered",
    ),
    "native-placed-head": _entry(
        id="native-placed-head", summary="An unresolved placed player head keeps the default skin instead of drawing nothing",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-placed-head", requires=("xvfb",),
        sources=("tools/harness/player_head_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client with the authored hat skin pack; an offline name setblock head in a fixed frame",
        proves="the placed head changes its frame region and carries the authored hat layer, i.e. the default skin is drawn",
        limits="one fixture and one camera; the listed-profile online skin path stays unit-covered",
    ),
    "native-player-head-registry": _entry(
        id="native-player-head-registry", summary="261 malformed head profiles do not deny a newly demanded valid one",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-player-head-registry", requires=("xvfb",),
        sources=("tools/harness/player_head_registry_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client; 261 distinct malformed hotbar properties, then two worn heads (an offline name and the public Notch texture property) in one fixed third-person frame",
        proves="the worn head carrying the valid profile changes the frame region against the offline default-skin head worn in the same frame after the flood",
        limits="one fixture and one camera per shot; the network fetch of the public texture is a real fetch, and a mismatched Notch appearance is not asserted",
    ),
    "native-player-head-unlisted": _entry(
        id="native-player-head-unlisted", summary="An embedded unsigned head profile reaches inventory, placed and worn rendering",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-player-head-unlisted", requires=("xvfb",),
        sources=("tools/harness/player_head_unlisted_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="one windowed native client uses an offline-name head and the original unsigned Notch property",
        proves="the survival inventory icon, placed block and worn head each change from the default skin",
        limits="one public skin and one fixed camera per surface; requires the public skin origin on a cache miss",
    ),
    "native-elytra": _entry(
        id="native-elytra", summary="A worn elytra draws its wings on the third-person avatar's back",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-elytra", requires=("xvfb",),
        sources=("tools/harness/elytra_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one player in third person with an elytra, a netherite chestplate and a bare chest",
        proves="the elytra frame changes the avatar's upper back against the bare frame while the bare frame stays unchanged",
        limits="one fixture and one camera; proves a back layer was drawn, not the vanilla wing shape",
    ),
    "native-shade-override": _entry(
        id="native-shade-override", summary="A block shade override reproduces the 26.3 tint",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-shade-override", requires=("xvfb",),
        sources=("tools/harness/shade_override_scene.json",),
        fixture="private native client, one torch on a stone floor seen from its north and its east face",
        proves="the torch's two identically textured side faces read the same luminance, so the model's up override replaced both face weights",
        limits="one block model and one camera per face; the vanilla pixel parity and other override directions stay unproven",
    ),
    "native-decorated-pot": _entry(
        id="native-decorated-pot", summary="A placed decorated pot draws its received sherd sides",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-decorated-pot", requires=("xvfb",),
        sources=("tools/harness/decorated_pot_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one decorated pot set twice at a fixed position and camera: plain, then with the angler sherd on all four sides in the bare-id form the server forwards",
        proves="the pot's side band changes when the block entity carries bare-id sherds, so the renderer accepts the component shape 26.3 sends",
        limits="one pot, one camera, the block surface only; the item/pot-in-hand surface is unit-covered by decorated_pot_item_bakes_all_sides_and_received_sherds, and the exact vanilla pattern placement is not asserted",
    ),
    "native-banner-height": _entry(
        id="native-banner-height", summary="Standing and wall banners use full-height flag rigs",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-banner-height", requires=("xvfb",),
        sources=("tools/harness/banner_height_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one standing banner then one wall banner at a fixed camera",
        proves="both banner block entities draw and each pinned flag cube has the full 40-pixel height and UV origin",
        limits="one banner per mount; this checks embedded rig geometry, not pixel parity",
    ),
    "native-decorated-pot-neck": _entry(
        id="native-decorated-pot-neck", summary="A decorated pot neck stands above its body",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-decorated-pot-neck", requires=("xvfb",),
        sources=("tools/harness/decorated_pot_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one decorated pot at a fixed position and camera",
        proves="terracotta neck pixels are visible above the pot body in the captured frame",
        limits="one placed pot and one camera; the neck's exact shape and other surfaces are not asserted",
    ),
    "native-pig-silhouette": _entry(
        id="native-pig-silhouette", summary="A side-on pig's head rises above its torso",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-pig-silhouette", requires=("xvfb",),
        sources=("tools/harness/pig_silhouette_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary pig seen side-on at a fixed position and camera",
        proves="the drawn head reaches above the torso in the fixed view",
        limits="one pig and camera; exact body proportions and animation are not asserted",
    ),
    "native-shulker-box-uv": _entry(
        id="native-shulker-box-uv", summary="A shulker box base draws its lower shell texture",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-shulker-box-uv", requires=("xvfb",),
        sources=("tools/harness/shulker_box_uv_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one placed shulker box at a fixed position and camera",
        proves="the base has its dark lower border rather than repeating the lid texture",
        limits="one closed uncoloured shulker box and one camera; the floor UV and open lid are not asserted",
    ),
    "native-double-chest-lid": _entry(
        id="native-double-chest-lid", summary="Both double chest lid halves draw their outer plank texture",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-double-chest-lid", requires=("xvfb",),
        sources=("tools/harness/double_chest_lid_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, a closed double chest seen from above at a fixed camera",
        proves="both lid tops draw the bright outer planks rather than the dark underside",
        limits="one double chest orientation and camera; open-lid underside and other chest types are not asserted",
    ),
    "native-bed-shipped-assets": _entry(
        id="native-bed-shipped-assets", summary="The running client ships the 26.3 bed resource graph",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-bed-shipped-assets", requires=("xvfb",),
        sources=("tools/harness/bed_assets_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client with a red bed placed and held, plus the pinned client binary and resource root",
        proves="the running pin does not embed obsolete bed entity rigs and the red bed item references both resource-model halves",
        limits="the assertion inspects the pin, source asset inventory and installed resource graph; the screenshot is not a pixel parity assertion",
    ),
    "native-slime-face-geometry": _entry(
        id="native-slime-face-geometry", summary="A drawn slime uses the authored face and shell geometry",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-slime-face-geometry", requires=("xvfb",),
        sources=("tools/harness/slime_face_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary size-three slime seen from a fixed front camera",
        proves="the captured slime draws a cutout face and a separate translucent shell, and the pinned face and shell geometry match",
        limits="one stationary size-three slime; no animation or full pixel-parity claim",
    ),
    "native-magma-eye-geometry": _entry(
        id="native-magma-eye-geometry", summary="A drawn magma cube uses the authored eye layers",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-magma-eye-geometry", requires=("xvfb",),
        sources=("tools/harness/magma_eye_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one stationary size-three magma cube seen from a fixed front camera",
        proves="the captured cube draws its eyes and the pin embeds eight one-pixel layers and the four-pixel core",
        limits="the exploratory control also draws eyes; the row assertion checks pinned layer geometry, not a missing-eye claim",
    ),
    "native-bell-wall-uv": _entry(
        id="native-bell-wall-uv", summary="A drawn bell uses the corrected wall UV orientation",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-bell-wall-uv", requires=("xvfb",),
        sources=("tools/harness/bell_wall_uv_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one placed bell at a fixed position and camera",
        proves="the pin embeds the bell rig whose body and rim side UV rectangles have the specified V orientation",
        limits="the assertion is a pinned-rig UV observation, not a native-versus-Java pixel parity check",
    ),
    "native-element-emission": _entry(
        id="native-element-emission", summary="A model element's light_emission draws full-bright at night",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-element-emission", requires=("xvfb",),
        sources=("tools/harness/element_emission_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one firefly bush in a roofed stone cell at midnight, fixed camera, HUD hidden",
        proves="the bush's emissive overlay keeps near-white texels at night, so the element emission replaced the sampled light",
        limits="one emissive cross model and one camera; eyeblossom and potted variants and the daytime frame stay unproven. The fixture proves the section's block-light layer arrived (a torch lit behind the camera and read back through the bush cell) and remeshes the section after it, so a load-delayed light packet cannot leave an unknown-light sample in the asserted frame",
    ),
    "native-use-pose": _entry(
        id="native-use-pose", summary="Third-person item-use poses differ per item and a drawn bow is two-handed",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-use-pose", requires=("xvfb",),
        sources=("tools/harness/use_pose_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, own avatar in third person on a stone pad at noon: a bow, a spyglass and a trident held idle and then with the use action held",
        proves="the trident's use pose raises the arm overhead (`trident_use_pose_raised`), the drawn-bow and using-spyglass frames differ (`use_poses_differ_by_item`), and the held trident submits the indices of its five authored cuboids (`trident_held_authored_face_count`)",
        limits="one avatar, one camera and three items; the remaining actions (crossbow charge/hold, spear, horn, brush) and the rideable variants stay unit-covered by the animation tests",
    ),
    "native-crossbow-pose": _entry(
        id="native-crossbow-pose", summary="A held crossbow rises and swings forward while charging",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-crossbow-pose", requires=("xvfb",),
        sources=("tools/harness/crossbow_pose_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, own avatar in third person on a stone pad at noon holding a crossbow in the main hand: one idle shot, then the use action held for twelve ticks",
        proves="the charge pose is applied: the drawn crossbow's own world AABB rises (`crossbow_charge_arm_rises`, floor 0.145 blocks against the hand's authored 0.290) and advances (`crossbow_charge_arm_advances`, floor 0.19 against the authored 0.388), where a tree without the charge arms reads 0.000 and 0.001. The exact authored angle is the model-space assertion in `animation_tests::animation_crossbow_charge_hold_release_and_identity_reset`, not this frame number",
        limits="one avatar, one camera and one item; the charged crossbow hold, the illagers' SPELLCASTING pose and the piglin's charge stay unit-covered by the animation tests, which assert the evaluated arm matrices against the source radians",
    ),
    "native-structure-box": _entry(
        id="native-structure-box", summary="A spectator's structure block draws its received wire box",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-structure-box", requires=("xvfb",),
        sources=("tools/harness/structure_box_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client in spectator mode, one structure block set twice at a fixed cell and camera in LOAD mode: `showboundingbox` off (block model only), then on (block model plus the received 4x3x3 box)",
        proves="the structure block's overlay wireframe appears only when the received block entity asks for it (`structure_box_changed`), so a static block-entity scene draws the spectator-only overlay geometry",
        limits="one block entity, one camera and the wireframe only; the test-instance box and error markers, the `showair` block silhouettes and the box's exact vanilla colour stay unit-covered",
    ),
    "native-test-instance-box": _entry(
        id="native-test-instance-box", summary="A test-instance block draws its box and error marker",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-test-instance-box", requires=("xvfb",),
        sources=("tools/harness/test_instance_box_scene.json", "tools/harness/backends/test_instance_scene_checks.py"),
        fixture="private native spectator viewing the same test-instance block with an empty box, a visible box and then a test error",
        proves="the box and error marker submit distinct geometry and appear in the rendered frame",
        limits="one position and orientation; the test does not execute the in-game test runner",
    ),
    "native-worn-head": _entry(
        id="native-worn-head", summary="A worn piglin head's ears angle down, not sideways",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-worn-head", requires=("xvfb",),
        sources=("tools/harness/worn_head_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, two stationary zombies in separate shots at a fixed pad and camera: one wearing a dragon head (dragon frame, evidence) and one wearing a piglin head (the row's frame), HUD hidden",
        proves="the piglin head's ear flaps reach below the head's mid-line into the air beside it (`worn_piglin_ears_angle_down`), so the worn rig carries the 26.3 downward-angled ear geometry instead of two horizontal ear boxes",
        limits="one species of wearer (zombie), one camera per head and the ear direction only; the dragon head's band counts are reported as evidence (WORN-DRAGON-HEAD-GEOMETRY needs its own angle), and the vanilla texel parity stays unit-covered",
    ),
    "native-pig-saddle": _entry(
        id="native-pig-saddle", summary="A saddled pig draws its saddle layer",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-pig-saddle", requires=("xvfb",),
        sources=("tools/harness/pig_saddle_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client, one pig summoned at a fixed position and camera, replaced by the same pig carrying a saddle in equipment slot 7",
        proves="the saddled pig changes the frame region the plain pig occupies, so the animal overlay table resolves the pig's mount slot",
        limits="one species, one camera and the saddle only; saddles/carpets/harnesses on the other species and the saddle's exact vanilla shape stay unit-covered",
    ),
    "native-gait-spider": _entry(
        id="native-gait-spider", summary="The gait spider capture is not occluded by the dying zombie",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-gait-spider", requires=("xvfb",),
        sources=("tools/harness/gait_phase_scene.json", "tools/harness/backends/scene_shot.py"),
        proves="same-frame walk phase, visible dark spider body and no death-tinted zombie pixels in its camera ROI",
        limits="fixed native gait fixture, night vision and camera; not arbitrary entity occlusion",
    ),
    "native-entity-relative-trajectory": _entry(
        id="native-entity-relative-trajectory",
        summary="A closed +/-0.01 entity trajectory leaves the native client on the server's endpoint",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-entity-relative-trajectory", requires=("xvfb",),
        sources=("tools/harness/entity_relative_trajectory_scene.json",
                 "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client on seed 100; one gravity-free armour stand on a stone pad, "
                "driven 192 times up +0.01 and back to the same y by console tp, each endpoint held "
                "four client ticks so it is its own relative move",
        proves="the client's own received entity y after the closed trajectory is within 0.02 blocks "
               "of the y the server last set; flooring the raw displacement instead loses 1/4096 per "
               "cycle (0.047 blocks here, 0.25 at the cargo oracle's 1024)",
        limits="one entity type, one axis, no rotation-only trajectory; the drift is read from the "
               "client's entity list, not from its rendered frame",
    ),
    "native-mob-yaw-knockback": _entry(
        id="native-mob-yaw-knockback", summary="A pushed mob without a target keeps its body yaw",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-mob-yaw-knockback", requires=("xvfb",),
        sources=("tools/harness/mob_yaw_knockback_scene.json", "tools/harness/backends/rotation_scene_checks.py"),
        fixture="private windowed native client and one NoAI cow; a sourced damage command knocks it east",
        proves="the same cow moves sideways without turning its received body yaw toward the knockback",
        limits="one no-look-target push; yaw comes from the client's entity snapshots, not a pixel comparison",
    ),
    "native-battle-held-slot-reversal": _entry(
        id="native-battle-held-slot-reversal", summary="An archer at a blocked held slot does not reverse its detour",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-battle-held-slot-reversal", requires=("xvfb",),
        sources=("tools/harness/battle_held_slot_reversal_scene.json",
                 "tools/harness/backends/rotation_scene_checks.py"),
        fixture="private windowed native client at a held archer; move it off its nominal slot and block the detour",
        proves="the same archer stands still while blocked, then advances when the obstruction is removed",
        limits="received positions for one held slot only; not rig rendering or other infantry reversal classes",
    ),
    "owner-battle-pack-timeout": _entry(
        id="owner-battle-pack-timeout", summary="A delayed required battle pack survives Configuration",
        owner="core:harness", evidence="graphical", profile="scene-shot", client="native",
        scenario_id="owner-battle-pack-timeout", requires=("xvfb",),
        sources=("tools/harness/battle_owner_scene.json", "tools/harness/battle_owner_acceptance.py"),
        proves="a pinned offscreen Horizon client enters Play after one complete, held canonical pack response",
        limits="private loopback and one fixed response delay; needs Main GO and exact pinned inputs",
    ),
    "owner-battle-shutdown": _entry(
        id="owner-battle-shutdown", summary="A loaded unpublished WAL backlog drains before shutdown completes",
        owner="core:harness", evidence="graphical", profile="scene-shot", client="native",
        scenario_id="owner-battle-shutdown", requires=("xvfb",),
        sources=("tools/harness/battle_owner_scene.json", "tools/harness/battle_owner_acceptance.py",
                 "tools/harness/battle_shutdown_witness.py"),
        proves="the held-pack Horizon client enters Play, at least 128 WAL ticks are unpublished under same-device fsync load held up to 90 seconds, and server and client stop gracefully",
        limits="private loopback, one fixed pack delay and bounded 12-writer load; measures this shutdown path, not general storage throughput",
    ),
    "owner-battle-shutdown-order": _entry(
        id="owner-battle-shutdown-order", summary="A held real WAL fsync exposes idle shutdown grouping",
        owner="core:harness", evidence="graphical", profile="scene-shot", client="native",
        scenario_id="owner-battle-shutdown-order", requires=("xvfb",),
        sources=("tools/harness/battle_owner_scene.json", "tools/harness/battle_owner_acceptance.py",
                 "tools/harness/battle_shutdown_witness.py", "tools/harness/battle_shutdown_order.py",
                 "tools/harness/battle_shutdown_fsync.c"),
        proves="after one real fsync is held, 16 producer ticks complete and the tick stream closes; idle ticks drain in grouped frames and the final checkpoint is durable",
        limits="one controlled fsync pause/release proves ordering, not device contention or a 60-second stall; pinned Horizon and exact ACK reversal required",
    ),
    "owner-battle-surcoats": _entry(
        id="owner-battle-surcoats", summary="Six standard battle chest accents render in Horizon",
        owner="core:harness", evidence="graphical", profile="scene-shot", client="native",
        scenario_id="owner-battle-surcoats", requires=("xvfb",),
        sources=("tools/harness/battle_owner_scene.json", "tools/harness/battle_owner_acceptance.py"),
        proves="faction colors on six actual roster chests, front and rear, versus a legacy private chest marker",
        limits="pinned Horizon, canonical pack and this battle; ordinary equipment occlusion, no stock-client claim",
    ),
    "owner-battle-archer": _entry(
        id="owner-battle-archer", summary="Spent archers advance and fight with swords",
        owner="core:harness", evidence="graphical", profile="scene-shot", client="native",
        scenario_id="owner-battle-archer", requires=("xvfb",),
        sources=("tools/harness/battle_owner_scene.json", "tools/harness/battle_owner_witness.py"),
        proves="one stopped dry Hold regiment advances on server and matched client; a dry fighter completes Windup/Recover against a live opponent",
        limits="attack transition may miss; checkpoint, WAL, server equipment and matched Horizon presence/movement; no hit, damage, client-rendered weapon, renderer-phase or FPS claim",
    ),
    "owner-battle-cavalry": _entry(
        id="owner-battle-cavalry", summary="A rallied rider advances with its horse",
        owner="core:harness", evidence="graphical", profile="scene-shot", client="native",
        scenario_id="owner-battle-cavalry", requires=("xvfb",),
        sources=("tools/harness/battle_owner_scene.json", "tools/harness/battle_owner_witness.py"),
        proves="the same mounted rallied rider's horse moves toward the opposing front",
        limits="one rider/horse pair on the stopped owner fixture; no intact control or render proof",
    ),
    "java-gait-sidecar": _entry(
        id="java-gait-sidecar", summary="Java gait screenshots retain the rendered zombie and spider phases",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="java-gait-sidecar", requires=("xvfb", "sibling:solaris-loader"),
        sources=("tools/harness/gait_phase_scene.json", "tools/harness/backends/scene_shot.py"),
        proves="both captured sidecars contain the same observed entity and requested walk phase",
        limits="plain Java 26.3, fixed gait fixture; not native/Java animation parity",
    ),
    "java-blocking-attack": _entry(
        id="java-blocking-attack", summary="MCP attack respects the Java client's raised shield",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="java-blocking-attack", requires=("xvfb", "sibling:solaris-loader"),
        sources=("tools/harness/backends/java_blocking_attack.py",),
        fixture="isolated operator fixture, Java client and three ordinary inputs on fresh cows",
        proves="native click and MCP attack do not damage the cow while blocking; MCP attack damages a fresh cow after release",
        limits="one shield, iron sword and client platform; fixture-supplied equipment",
    ),
    "java-battle-end-camera": _entry(
        id="java-battle-end-camera", summary="Java battle end capture completes before the runner shuts down",
        owner="core:harness", evidence="graphical", profile="java-battle-functional",
        scenario_id="java-battle-end-camera", requires=("xvfb", "sibling:solaris-loader"),
        sources=("tools/harness/profiles.py", "tools/battle/run-battle.py"),
        proves="completion.ready precedes the screenshot of the selected guard blocking in frame; "
        "the runner stays alive until completion.done",
        limits="NeoForge 26.1.2 seed 46 battle; requires battle world, pack and recorder inputs",
    ),
    "battle-kit-census": _entry(
        id="battle-kit-census", summary="A dropped battle kit piece is never issued twice across SIGKILL, death and reconnect",
        owner="core:harness", evidence="graphical", profile="battle-crash-recovery",
        scenario_id="battle-kit-census", requires=("xvfb",),
        sources=("tools/harness/backends/battle_recovery.py", "tools/battle/run-battle.py",
                 "tools/harness/wal_frame.py"),
        fixture="field-1k 1500/side on KRASNOKAMEN_BATTLE_WORLD, real Horizon PovRed holder and CamSpec spectator, "
                "battle runner with --crash-handoff, actual SIGKILL",
        proves="full crash census at issue, drop, the stopped SIGKILL image (verdict recorded before reopen), "
               "rejoin, respawn, reconnect and the stopped world: kit units in every durable custody "
               "(players incl. offline, item entities of every dimension, containers, non-soldier entities) "
               "never exceed the issued kit; every lost piece has an ordered WAL removal; a removal control "
               "on a derived census copy is caught",
        limits="one kit and one dropped spear; Horizon clients only; wear is reported, not asserted; "
               "live clear and radius-64 counts are auxiliary",
    ),
    "battle-rearm-recovery": _entry(
        id="battle-rearm-recovery",
        summary="Repeated battle rearm survives SIGKILL, clean checkpoint, restart and export",
        owner="core:harness", evidence="graphical", profile="battle-crash-recovery",
        scenario_id="battle-rearm-recovery", requires=("xvfb",),
        sources=("tools/harness/backends/battle_recovery.py", "tools/battle/run-battle.py",
                 "tools/harness/wal_frame.py"),
        fixture="field-1k 1500/side, real Horizon holder and spectator; drop spear, rearm twice, freeze, "
                "kill a horse extra targeted by an observed fresh soldier windup, checkpoint, SIGKILL",
        proves="a published windup targets the horse extra, which departs before impact; the resulting "
               "checkpoint reopens and exports, and the issued, dropped, rearm, crash, rejoin, respawn, "
               "reconnect and clean-stop custody censuses reconcile",
        limits="one kit and one dropped spear; custody exports share an entity-restore projection",
    ),
    "battle-live-respawn-line-contact": _entry(
        id="battle-live-respawn-line-contact",
        summary="A battle holder whose line is gone respawns at another line's contact, not at the far centre",
        owner="core:harness", evidence="graphical", profile="battle-live",
        scenario_id="battle-live-respawn-line-contact", requires=("xvfb",),
        sources=("tools/harness/backends/battle_live.py", "tools/harness/backends/battle_recovery.py",
                 "tools/harness/backends/battle_fixture.py", "tools/battle/run-battle.py"),
        fixture="field-1k with 200 a side; freeze the opening, remove PovRed's original line and stage "
                "one living red file beside a blue melee opponent before the real client respawns",
        proves="the holder is back in play, near where he fell and within 20 blocks of an enemy, "
               "measured from his client position against the published battle image",
        limits="one holder and one regiment-gone fallback on the configured battle world",
    ),
    "battle-live-dismounted-rider-walk": _entry(
        id="battle-live-dismounted-rider-walk",
        summary="A rider whose horse is killed mid-charge walks afterwards instead of keeping a charge-sized drive",
        owner="core:harness", evidence="graphical", profile="battle-dismount",
        scenario_id="battle-live-dismounted-rider-walk", requires=("xvfb",),
        sources=("tools/harness/backends/battle_dismount.py", "tools/harness/backends/battle_recovery.py",
                 "tools/harness/backends/battle_fixture.py", "tools/battle/run-battle.py"),
        fixture="field-1k with 1500 a side; kill the horse of a steady, untargeted rider once its army's "
                "foot line closes and its mounted regiment sweeps the flank",
        proves="the exposure log attests the dismounted rider still had a sweep opportunity; "
               "100 published ticks of positions measure whether he keeps walking speed",
        limits="one rider and one horse; no sweep exposure makes the scene incomplete",
    ),
    "native-battle-cavalry-yaw": _entry(
        id="native-battle-cavalry-yaw", summary="Galloping battle horses do not alternate large body-yaw turns",
        owner="core:harness", evidence="graphical", profile="battle-cavalry-yaw", client="native",
        scenario_id="native-battle-cavalry-yaw", requires=("xvfb",),
        sources=("tools/harness/backends/battle_cavalry_yaw.py",
                 "tools/harness/backends/battle_cavalry_wire.py", "tools/battle/run-battle.py"),
        fixture="240-second field-1k on the stopped natural seed-935 world, windowed native spectator and recorder",
        proves="the recorder's received yaw has no four alternating >=45-degree turns while a mounted horse "
               "gallops on a continuing path",
        limits="one matched field; packet angles, not renderer interpolation or internal requested drive",
    ),
    "native-battle-foot-steering": _entry(
        id="native-battle-foot-steering", summary="Infantry do not repeatedly undo their preceding steps",
        owner="core:harness", evidence="graphical", profile="battle-foot-steering", client="native",
        scenario_id="native-battle-foot-steering", requires=("xvfb",),
        sources=("tools/harness/backends/battle_foot_steering.py",
                 "tools/harness/backends/battle_foot_wire.py", "tools/battle/run-battle.py"),
        fixture="field-1k on the stopped natural seed-935 world, windowed native spectator, recorder, "
                "and 1,450 or more post-start steering samples",
        proves="received same-body foot position sequences have no four consecutive >120-degree reversals; "
               "verified trace joins expose far, moving-goal, clear-way and first-gap cohorts and reachable slots advance",
        limits="one natural field; position packets, not interpolation or a claim that every turn is a steering defect",
    ),
    "battle-live-spectator-follows-respawn": _entry(
        id="battle-live-spectator-follows-respawn",
        summary="A spectator bound to a battle holder keeps his camera on him across death and respawn",
        owner="core:harness", evidence="graphical", profile="battle-live", client="native",
        scenario_id="battle-live-spectator-follows-respawn", requires=("xvfb",),
        sources=("tools/harness/backends/battle_live.py", "tools/harness/backends/battle_recovery.py",
                 "tools/battle/run-battle.py"),
        fixture="a 12-chunk recorder view covers the full staged roster before CamSpec binds to PovRed; "
                "the holder is killed and respawns at contact before moving and reconnecting",
        proves="the camera releases on death and binds to the same holder after respawn and displacement "
               "and to his replacement identity after reconnect, within eight blocks at each sample",
        limits="one spectator and one holder; camera identity and position from Horizon state, not a pixel view",
    ),
    "battle-live-holder-cave-route": _entry(
        id="battle-live-holder-cave-route",
        summary="Reproduce the staged front-rank holder's fall into the natural seed-935 shaft",
        owner="core:harness", evidence="graphical", profile="battle-holder-cave", client="native",
        scenario_id="battle-live-holder-cave-route", requires=("xvfb",),
        sources=("tools/harness/backends/battle_holder_cave.py", "tools/battle/run-battle.py"),
        fixture="stopped natural seed-935 field, same survival holder placed at the surveyed valley approach "
                "once before backing west with ordinary client input",
        proves="a position trace into the natural cavity and matching client and server death of the original holder",
        limits="diagnostic reproduction, not a site-safety proof or the entire original retreat",
    ),
    "battle-crash-handoff": _entry(
        id="battle-crash-handoff",
        summary="The battle runner keeps the crash handoff for pre-stage, staged and exporter-first SIGKILLs",
        owner="core:harness", evidence="graphical", profile="battle-crash-recovery",
        scenario_id="battle-crash-handoff", requires=("xvfb",),
        sources=("tools/harness/backends/battle_recovery.py", "tools/battle/run-battle.py",
                 "tools/harness/wal_frame.py"),
        fixture="three runner sessions (SIGKILL before battle setup; SIGKILL staged before start; a stalled server "
                "whose exporter times out first and is SIGKILLed inside the runner's crash decision), real Horizon clients",
        proves="the runner exits 0 with crash-handoff.json, the crash copy and a clean WAL archive; recovery starts "
               "from them, the clients rejoin, the staged battle resumes with both roles and strikes; on the "
               "stalled cut the exporter's own deadline passed before the SIGKILL, so a tree that samples "
               "`poll()` instead of waiting loses the handoff deterministically",
        limits="the two plain-SIGKILL cuts keep the runner race timing-dependent: one green run does not prove "
               "every interleaving; the stalled cut is deterministic",
    ),
    "battle-crash-handoff-stalled": _entry(
        id="battle-crash-handoff-stalled",
        summary="An exporter-first SIGKILL preserves the stopped battle world before recovery",
        owner="core:harness", evidence="graphical", profile="battle-crash-recovery",
        scenario_id="battle-crash-handoff-stalled", requires=("xvfb",),
        sources=("tools/harness/backends/battle_recovery.py", "tools/battle/run-battle.py"),
        fixture="the exporter-first cut from battle-crash-handoff, with real Horizon clients",
        proves="the stopped server times out telemetry, then the runner records the SIGKILL and copies the world "
               "before reopening it; the recovered world has no staged battle and stops cleanly",
        limits="the separate battle-crash-handoff drill also tests pre-stage and staged recovery with client rejoin",
    ),
    "battle-resume-first-tick-target-retention": _entry(
        id="battle-resume-first-tick-target-retention",
        summary="A running battle keeps valid target pairs across the first recovered tick",
        owner="core:harness", evidence="graphical", profile="battle-crash-recovery",
        scenario_id="battle-resume-first-tick-target-retention", requires=("xvfb",),
        sources=("tools/harness/backends/battle_recovery.py", "tools/battle/run-battle.py",
                 "tools/harness/wal_frame.py"),
        fixture="field-1k with 1500 a side, seed 42 on the seed-935 world; real Horizon holder and spectator; "
                "SIGKILL after ordinary melee begins and reconnect without re-staging",
        proves="same actor-to-target pairs across the contiguous WAL recovery boundary, compared with the "
               "ten ordinary steps immediately before the cut; the live clients rejoin and melee continues",
        limits="one SIGKILL at contact; measures durable targeting, not camera pixels or full replay parity",
    ),
    **{
        id: _entry(
            id=id, summary=f"Reject a {branch.replace('-', ' ')} on the first recovered battle tick",
            owner="core:harness", evidence="graphical", profile="battle-crash-recovery",
            scenario_id=id, requires=("xvfb",),
            sources=("tools/harness/backends/battle_restart_branches.py", "tools/harness/backends/battle_fixture.py",
                     "tools/harness/backends/battle_recovery.py", "tools/battle/run-battle.py"),
            fixture="real Horizon holder and spectator in staged foot melee; frozen, UUID-addressed "
                    "operator ingress, then SIGKILL and spectator-first reconnect",
            proves="same durable cut contains the invalidation and stale pair; the contiguous first "
                   "recovered battle tick no longer selects that UUID-bound wire target",
            limits="incomplete if public ingress cannot produce the durable boundary; not a synthetic WAL test",
        )
        for branch in ("removed-target", "dead-target", "out-of-range-target")
        for id in (f"battle-resume-first-tick-{branch}",)
    },
    "battle-restore-only-custody-control": _entry(
        id="battle-restore-only-custody-control",
        summary="Detect kit lost only during production hydration of a retained crash image",
        owner="core:harness", evidence="persistence", profile="battle-crash-recovery",
        scenario_id="battle-restore-only-custody-control",
        sources=("tools/harness/backends/battle_restore_control.py", "tools/harness/backends/battle_recovery.py"),
        fixture="two nonincremental server pins with hash-verified copies of one retained real-client crash",
        proves="independent custody disagrees with the mutated live reopen, and ordered G1 reconciliation "
               "cannot pass even if the same loss is presented in both exports",
        limits="one retained non-soldier item holder, no player reconnect in this control",
    ),
    "transit-crash": _entry(
        id="transit-crash", summary="Migration transit custody survives SIGKILL at departure, in transit and arrival",
        owner="core:settlements", evidence="persistence", profile="transit-crash",
        sources=("tools/harness/transit_crash.py", "tools/harness/crash_wal.py", "tools/harness/wal_frame.py",
                 "crates/mc-core/src/settlements/transit.rs",
                 "crates/mc-world-conversion/src/custody_census.rs"),
        fixture="pinned release server (KRASNOKAMEN_SERVER_BINARY), fresh seed-2311 world, no players or plugins; "
                "console-built platforms, two settlements, a native birth forms the departing household",
        proves="at each cut the custody census of the crash copy (checkpoint rows plus published WAL, before any "
               "entity is restored) holds every member UUID exactly once where the cut implies; the frozen "
               "recovery starts at the durable tick and its clean-stop census agrees; with --control "
               "forged-duplicate a body beside its record turns the census FAIL and recovery refuses",
        limits="one household of three per cut; one run per invocation, timing-dependent interleavings need "
               "at least three runs per cut; no player or real client is involved",
    ),
    "battle-auth-hydration": _entry(
        id="battle-auth-hydration", summary="Auth-locked battle roles hydrate only after /login, once",
        owner="core:harness", evidence="graphical", profile="battle-crash-recovery",
        scenario_id="battle-auth-hydration", requires=("xvfb", "sibling:solaris-default-plugins"),
        sources=("tools/harness/backends/battle_recovery.py", "tools/harness/wal_frame.py"),
        fixture="krasnokamen-auth deployed via [plugins].directory, generated passwords, field-1k 1500/side, "
                "real Horizon holder and spectator, actual SIGKILL mid-battle",
        proves="after recovery both rejoin locked: no kit, camera unbound, the durable battle image keeps the "
               "hold and saved camera; the real client's /login re-arms the holder exactly once and binds the "
               "camera; a re-entry issues nothing twice; full crash census; passwords never in any artifact",
        limits="one holder and one spectator; no wrong-password or timeout-kick coverage",
    ),
    "native-player-head": _entry(
        id="native-player-head", summary="The player head (third- and first-person) renders with correct skin and hat layers",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-player-head", requires=("xvfb",),
        sources=("tools/harness/player_head_scene.json",),
        fixture="private native client on the scene's own fixture world, windowed capture",
        proves="checks the received player-head pose and the framed shots",
        limits="one fixture and one camera per shot; the visual review of each frame stays with the operator",
    ),
    "native-dynamic-context": _entry(
        id="native-dynamic-context", summary="The dynamic render context (fog/light/sky) matches 26.3 in the native client",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-dynamic-context", requires=("xvfb",),
        sources=("tools/harness/dynamic_context_scene.json",),
        fixture="private native client on the scene's own fixture world, windowed capture",
        proves="checks the captured frames against the expected context",
        limits="one fixture and one camera per shot; the visual review of each frame stays with the operator",
    ),
    "scene-shot-requires-subject": _entry(
        id="scene-shot-requires-subject",
        summary="A scene refuses to take a frame when a required subject is absent",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="scene-shot-requires-subject", requires=("xvfb",), client="native",
        sources=("tools/harness/issue1_01_villager_leg_scene.json",
                 "tools/harness/backends/scene_shot_scenario.py"),
        fixture="try a real window capture with an absent giant, then summon and capture the fixture villager",
        proves="a missing-subject assertion aborts before capture; the same guard allows the present villager",
        limits="tests one absent and one present entity type; not a pixel-orientation oracle",
    ),
    "issue1-01-villager-leg": _entry(
        id="issue1-01-villager-leg", summary="A villager's legs are opaque in the native client (ISSUE-1-01)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-01-villager-leg", requires=("xvfb",),
        sources=("tools/harness/issue1_01_villager_leg_scene.json",),
        fixture="private native client on a frozen-day fixture with one spawned villager, front camera",
        proves="a pixel window over the villager's boots/hem band counts the vanilla leg region's grey, so the arm-region (skin) legs of the pre-fix model fail; the window and its threshold come from measured frames on both pins (candidate 756 px, pre-image 242 px)",
        limits="one villager, one camera angle; the box is the grey boot band of the vanilla leg texture, so a lighting change that darkens the band below the threshold needs re-measurement",
        client="native",
    ),
    "issue1-02-held-tool": _entry(
        id="issue1-02-held-tool", summary="The first-person held tool is perfectly still at rest (ISSUE-1-02)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-02-held-tool", requires=("xvfb",),
        sources=("tools/harness/held_tool_rest_scene.json", "tools/harness/backends/scene_shot_checks.py"),
        fixture="private native client standing still with a diamond pickaxe on a frozen-tick stone pad, three frames 40 ticks apart",
        proves="the camera is unchanged and the hand region (right half above the hotbar) keeps the same pixels across three frames; the pre-fix idle sway moves it",
        limits="one tool, one still pose, one rasterizer; a zero/2-pixel threshold is calibrated on the fixed and pre-fix clients",
        client="native",
    ),
    "issue1-03-drawn-index": _entry(
        id="issue1-03-drawn-index", summary="The drawn-index count stays bounded while the camera turns (ISSUE-1-03)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-03-drawn-index", requires=("xvfb",),
        sources=("tools/harness/issue1_03_drawn_index_scene.json", "tools/harness/backends/scene_shot_steps.py",
                 "tools/harness/backends/scene_shot_execute.py"),
        fixture="private native client on a stone pad with the day clock held (`gamerule advance_time false`; the tick rate is not frozen), F3 shown, eight yaws sampled, yaw 0 sampled twice and returned to, then the horizon sampled, the camera put 60 degrees down and returned to the horizon",
        proves="render_drawn_index_bounded over every render_draw_sample: each count is non-zero, under the absolute bound and within max_growth of the first sample, and render_repeat_view_stable keeps the same (yaw, pitch) view's counts from growing; every sample must report the requested pitch and a submitted_frame_id newer than the previous sample, so a frozen renderer cannot pass; the dropped per-frame FrameStats reset accumulates indices and fails",
        limits="one small scene at low preset; the bounds are calibrated on the fixed and reversal clients; the down look is geometry (fewer sections), not an accumulation",
        client="native",
    ),
    "issue1-21-tool-clip": _entry(
        id="issue1-21-tool-clip", summary="The first-person tool clips through a wall when it should not (ISSUE-1-21)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-21-tool-clip", requires=("xvfb",),
        sources=("tools/harness/tool_clipping_scene.json", "tools/harness/backends/scene_shot_execute.py"),
        fixture="private native client facing an obsidian wall with a diamond pickaxe, far (2.5 blocks) and close held frames",
        proves="tool_hand_visible: the tool is visible 2.5 blocks away, as the pre-image that draws the hand in world geometry renders it; tool_wall_visible: at 0.6 blocks the received target, selected tool and eye distance are the fixture's, the close frame shows a dark wall behind the turquoise tool, and the tool pixels stay in front of the wall, which the world-geometry control draws behind it",
        limits="one wall, one tool, far and close frames (attack frames are captured, not asserted); the colour window comes from the fixed frames",
        client="native",
    ),
    "native-datapack-hover": _entry(
        id="native-datapack-hover", summary="A listed datapack's chat link carries its pack.mcmeta description on hover (DATAPACK-LIST-HOVER)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-datapack-hover", requires=("xvfb",),
        sources=("tools/harness/datapack_hover_scene.json", "tools/harness/backends/scene_shot_execute.py"),
        fixture="private native client and operator world: `datapack create hoverprobe HoverProbeDescription`, then `datapack list available`",
        proves="hover_chat_component opens the chat screen and moves the client pointer over the painted `hoverprobe` link through the ordinary pointer path: the tooltip the client then shows, and the `component/hover/text` UI node, must carry the pack.mcmeta description, and the tooltip frame is kept. assert_chat_components also reads the link's show_text event. The pre-fix listing prints joined plain ids, so the line exists but carries neither a tooltip nor a hover event",
        limits="one created directory pack with a plain description; not a zipped pack, not a translated or compound description",
    ),
    "issue1-23-held-items": _entry(
        id="issue1-23-held-items", summary="A villager and a witch render the item in their crossed arms (ISSUE-1-23)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-23-held-items", requires=("xvfb",),
        sources=("tools/harness/issue1_23_held_item_scene.json", "tools/harness/backends/scene_shot_execute.py"),
        fixture="private native client on a grass platform with the day clock held, one NoAI villager with an emerald and one NoAI witch with redstone in the main hand through /item replace entity, then the witch's hand replaced with a potion for the nose frame",
        proves="emerald_held_pixels, redstone_held_pixels and potion_nose_pixels require the item colours inside the fixed crossed-arms and witch-nose windows of received frames; a rig with no crossed-arms/nose role finds no attachment bone and draws nothing, so the pre-image control fails at emerald_held_pixels",
        limits="one villager and one witch facing the camera; the potion-at-the-nose assertion also runs on both pins as its own scenario (issue1-23-witch-potion) because the control aborts at the earlier emerald window",
        client="native",
    ),
    "issue1-23-witch-potion": _entry(
        id="issue1-23-witch-potion", summary="A witch holding a potion draws it at the nose (ISSUE-1-23, the original complaint)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-23-witch-potion", requires=("xvfb",),
        sources=("tools/harness/issue1_23_witch_potion_scene.json", "tools/harness/backends/scene_shot_execute.py"),
        fixture="private native client on a grass platform with the day clock held, one NoAI witch facing the camera with `minecraft:potion` in the main hand through /item replace entity",
        proves="potion_nose_pixels requires the potion's liquid colour inside the fixed nose window of a received frame: the witch's potion goes through WitchItemLayer at the nose, so a rig without the `nose` role (the row's original complaint, a witch holding a potion with nothing drawn) has no attachment bone and fails it",
        limits="one witch, one water potion, one frame; the window is calibrated on the fixed and pre-image clients",
        client="native",
    ),
    "issue1-18-sheep-goat": _entry(
        id="issue1-18-sheep-goat", summary="Goat horns and sheep wyther rigs render upright and aligned (ISSUE-1-18)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-18-sheep-goat", requires=("xvfb",),
        sources=("tools/harness/issue1_18_sheep_goat_scene.json",),
        fixture="private native client on a frozen-day fixture with a spawned goat and sheep, side and front camera",
        proves="the goat-horn oracle (upright, body aligned, ear coverage, side horn) passes on the received frames and `sheep_in_play` sees the sheep rendered (in play only: no sheep hunk is claimed — SHEEP-MODEL-UNPROVEN)",
        limits="one goat and one sheep per shot; other horned mobs are not covered",
        client="native",
    ),
    "command-selector-permission": _entry(
        id="command-selector-permission",
        summary="The client carries the permission level the server granted (COMMAND-SELECTOR-PERMISSION-SYNC)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="command-selector-permission", requires=("xvfb",),
        sources=("tools/harness/command_selector_permission_scene.json",),
        fixture="private native client joined to the scene server as an operator, no world fixture",
        proves="the client observation's `command.permission_level` is 4 while the player is an "
               "operator and 0 within 40 ticks of `deop @s`, so `@s` selector completion can be "
               "asserted from what the server actually granted (never inferred from the local menu)",
        limits="one permission change per run; the suggestion list itself is not asserted because the "
               "client has no command-suggestion machinery to observe",
        client="native",
    ),
    "issue1-19-hostile-motion": _entry(
        id="issue1-19-hostile-motion", summary="A zombie chases at the Java 26.3 pace and the fixture kinds move (ISSUE-1-19)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="issue1-19-hostile-motion", requires=("xvfb",),
        sources=("tools/harness/issue1_19_hostile_motion_scene.json",),
        fixture="private native client on a grass pad, frozen day, one NoAI zombie and one NoAI spider stepped by fixture teleports, then a chasing zombie with AI after the player drops to survival, side camera on the first zombie",
        proves="each fixture kind moves more than 0.1 blocks and every segment's client-visible rate sits inside its declared blocks-per-client-tick range; a pixel window over the zombie's raised-arm anchor counts the rendered sleeve; and `mob_chase` reads one rate over a 60+ client-tick AI chase — `chase_speed_zombie` inside 0.105..0.128 blocks per client tick, `chase_approach_zombie` closing at least 3 blocks on the player, `chase_aggressive_zombie` on the received mob-flags bit and `chase_identity_zombie` on one entity — so a frozen animation, a fixture teleport, a wanderer or the historical 3.8 chase speed fails",
        limits="the fixture windows step NoAI mobs with teleports (they measure the teleport, not an AI walk); the chase is one straight 20-block approach over a flat pad with one band per run; the spider's AI pace and the pose formulas have no real-client control here (SPIDER-GAIT-AND-ANIMATION-UNPROVEN)",
        client="native",
    ),
    "native-village-idle-stroll": _entry(
        id="native-village-idle-stroll", summary="Idle residents stay bound to the village and swim up out of deep water",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-idle-stroll", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_idle_stroll_scene.json"),
        fixture="private native client; frozen day, sky platform, a bell, six jobless residents of a created settlement dropped 40 blocks east of it, two villagers dropped into a 4-deep pond",
        proves="after 3000 game ticks every received resident stands within 32 blocks of the bell; 100 ticks after the drop both pond villagers float in the top block of the water",
        limits="one settlement, jobless residents, daytime; no zombies, no routes over terrain",
    ),
    "native-village-night-door": _entry(
        id="native-village-night-door", summary="A door a player left open is closed after the residents walk through it at night",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-night-door", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_night_door_scene.json"),
        fixture="private native client; certified house with a spruce door the player opens by hand, two residents outside, time set to night",
        proves="both residents lie asleep in their beds (received sleeping pose) and the server's door reads open=false 1500 ticks into the night",
        limits="one wooden door and two residents; doors villagers open themselves are not distinguished",
    ),
    "native-village-late-job": _entry(
        id="native-village-late-job", summary="A jobless villager takes a free workstation after work hours",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-late-job", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_late_job_scene.json"),
        fixture="private native client; frozen day tick 10000; one unbound villager beside a new lectern, one bound resident standing in a workshop its settlement certifies for a librarian",
        proves="within 1200 game ticks both received villagers show the librarian profession",
        limits="one profession; the morning control is not part of the gate",
    ),
    "native-village-distant-job": _entry(
        id="native-village-distant-job", summary="A jobless resident claims a free workstation 72 blocks away",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-distant-job", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_distant_job_scene.json"),
        fixture="private native client; frozen day tick 3000; one resident of a radius-64 settlement, a certified librarian workshop 72 blocks away on a flat platform",
        proves="within 1200 game ticks the received villager shows the librarian profession",
        limits="flat platform route; one resident, one profession",
    ),
    "native-village-deep-water": _entry(
        id="native-village-deep-water", summary="Residents dropped onto the floor of 2- and 5-deep ponds swim to the bank and go home at night",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-deep-water", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_deep_water_scene.json"),
        fixture="private native client; frozen day tick 11000 then night, a certified house with three residents, a 2-deep and a 5-deep 5x5 pond whose banks are level with the water and none touches the centre; two residents dropped onto the pond floors",
        proves="after 700 Idle and 900 night game ticks no villager stands in a pond and all three lie asleep (received sleeping pose) in the house",
        limits="two pond depths, flat pad; no current, no zombies, no terrain routes",
    ),
    "native-village-baby-water": _entry(
        id="native-village-baby-water", summary="A bound baby villager does not route onto a two-deep pond floor",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-baby-water", requires=("xvfb",),
        sources=("tools/harness/village_baby_water_scene.json", "tools/harness/backends/village_baby_water.py"),
        fixture="private native client; one bound resident with a certified home, aged to a baby; "
                "the single dry path home is then flooded to two blocks under a low roof",
        proves="the received baby reaches its bed at night over the dry path but does not enter "
               "the flooded floor route from the same dry start; the client verifies both water rows, "
               "then departs and returns across a server eviction and re-admission of the baby's chunk",
        limits="one baby with a home, no alternate route or zombie; measures received positions, not swim animation",
    ),
    "native-village-baby-water-reload": _entry(
        id="native-village-baby-water-reload", summary="A submerged baby is visible on frozen restart and survives unfreeze",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-baby-water-reload", requires=("xvfb",),
        sources=("tools/harness/village_baby_water_scene.json", "tools/harness/backends/village_baby_water.py"),
        fixture="private native client; the bound baby from the pond route is placed in two-deep water under "
                "a tick freeze; clean stop, read-only world probe and a fresh client after a frozen restart",
        proves="checkpoint holds the same live baby at the pond floor and both cells are water; its baby rig "
               "is drawn at those coordinates before simulation advances; the same baby survives resumed ticks",
        limits="operator placement is only the reload fixture; not evidence that the baby can path into water",
    ),
    "native-village-mob-doors": _entry(
        id="native-village-mob-doors", summary="Residents open and close poplar and copper doors; an iron door keeps its resident in",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-mob-doors", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_mob_doors_scene.json"),
        fixture="private native client; four certified one-bed houses with a closed poplar, copper, waxed oxidized copper and iron door, one resident in each, a bell outside, night then meeting time then night",
        proves="at the meeting time the three residents behind poplar and copper doors stand at the bell and the iron-door resident stays inside; the server reads all three doors shut after they passed, and again at night with those three residents asleep inside",
        limits="one resident per house; doors the player opened are covered by native-village-night-door",
    ),
    "native-village-after-hours-job": _entry(
        id="native-village-after-hours-job", summary="A bound jobless resident walks to a workshop certified after work hours and is employed",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-after-hours-job", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_after_hours_job_scene.json"),
        fixture="private native client; frozen day tick 11000 (Idle), three jobless residents of a radius-64 settlement, a farmer workshop with one composter certified 44 blocks from their house",
        proves="within 1000 game ticks exactly one received villager shows the farmer profession",
        limits="one profession; flat platform; the morning control is not part of the gate",
    ),
    "native-village-moved-workstation": _entry(
        id="native-village-moved-workstation", summary="A resident reclaims a workstation moved inside its certified workshop",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-moved-workstation", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_moved_workstation_scene.json"),
        fixture="one farmer in a certified single-composter workshop; remove the station, observe job loss, replace it two blocks over",
        proves="received profession changes farmer to none to farmer during the same work period",
        limits="one novice farmer and one certified slot on a flat platform",
    ),
    "native-village-occupied-bed": _entry(
        id="native-village-occupied-bed", summary="One use of a villager-occupied bed wakes the villager without sleeping the player",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-occupied-bed", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_occupied_bed_scene.json"),
        fixture="a roofed bed; positive vacant-bed use, daylight wake, then a sleeping villager and the same one-tick use input",
        proves="received player sleeping metadata is false after occupied use, villager wakes and later sleeps again, and the "
               "server's own block predicate reads occupied=true on both bed halves while the resident sleeps and "
               "occupied=false after the wake",
        limits="one bed, one unbound villager; the predicate is the server's state and the resident's own brain drove the "
               "sleep, not a scripted flag",
    ),
    "native-bed-occupied-state": _entry(
        id="native-bed-occupied-state",
        summary="A sleeper's bed reads occupied on both halves while he lies and free after the day wakes him",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-bed-occupied-state", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/bed_occupied_state_scene.json"),
        fixture="a bare flat platform at night, a two-half red bed, one use of the vacant bed, then daylight",
        proves="the player really lies down (received sleeping metadata), and the server's own block predicate "
               "matches occupied=true on the head and the foot while he lies and occupied=false after the wake, "
               "with the client's read_block receipts beside each step",
        limits="one bed and one sleeper on a private world; the predicate is the server's state, the client's own "
               "read_block is recorded evidence, not a rendering-parity claim",
    ),
    "native-v2-spear-jab-decode": _entry(
        id="native-v2-spear-jab-decode",
        summary="A charged iron-spear jab on a real native client reaches the server and deals its damage",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-v2-spear-jab-decode", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/spear_jab_scene.json"),
        fixture="a bare platform, a survival player given one iron spear in a cleared inventory, and one "
                "NoAI cow in ordinary reach",
        proves="the client dispatches the jab and the server confirms authoritative damage (a health drop or "
               "removal) instead of dropping the STAB action at decode, with a framed shot of the swing",
        limits="one cow and one swing; the swing is the captured frame, not a pixel oracle; the pre-fix "
               "control is a reversed server pin with the same client",
    ),
    "native-village-open-air-home": _entry(
        id="native-village-open-air-home", summary="A resident leaves an outdoor bed for an unbound villager that claims and uses it",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-open-air-home", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_open_air_home_scene.json"),
        fixture="a bound homeless resident searches first; an unbound villager arrives later; finally add a certified roofed house",
        proves="live data queries show no bound outdoor claim and both later home claims; received sleeping poses show each claimed bed used",
        limits="one resident, one unbound villager, one outdoor and one roofed bed; no breeding or reload coverage",
    ),
    "native-village-stair-penetration": _entry(
        id="native-village-stair-penetration",
        summary="A resting resident seated on a bottom oak stair stands on its top step, never inside the stair's collision",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-stair-penetration", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_stair_penetration_scene.json"),
        fixture="private native client; frozen night on a sealed glass-fronted 3-cell room with one bottom oak stair and an unbound villager beside it; no bed, so the resting seat path runs",
        proves="the received villager's feet are at the stair-top standing position (stair y + 1) and never inside the stair block's volume across two samples",
        limits="one villager and one stair on a flat pad; does not assert the visual seat anchor or dismount",
    ),
    "native-village-received-seat": _entry(
        id="native-village-received-seat", summary="A native client draws a seated resident on the stair, not above it",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-received-seat", requires=("xvfb",),
        sources=("tools/harness/village_stair_penetration_scene.json", "tools/harness/backends/resident_seat.py"),
        fixture="one resident seats itself on an indoor bottom oak stair; the operator removes the stair to release it",
        proves="a received marker carries the same resident whose body remains half a block higher; its submitted mesh follows the marker, then returns to the body after dismount",
        limits="one adult and one stair seat; other mounts and reconnects are not covered",
    ),
    "native-village-exit-foliage": _entry(
        id="native-village-exit-foliage",
        summary="A generated seed-24 village house keeps clear headroom outside its door after decoration",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-exit-foliage", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/backends/scene_shot_scenario.py",
                 "tools/harness/village_exit_foliage_scene.json"),
        fixture="private native client beside the entrance at (123,72,-276) in a fresh seed-24 world with simulation frozen from server start",
        proves="the client's own block reads show the authored oak door and entrance stair retained, both outside-door headroom cells air, and the adjacent trunk still an oak log outside the clearance",
        limits="one generated village house on seed 24; decoration beyond the door plane is not inspected; no resident walk-out",
    ),
    "native-village-doorway-bed": _entry(
        id="native-village-doorway-bed",
        summary="An adult outside the generated seed-24 doorway reaches an original bed at night",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-doorway-bed", requires=("xvfb",),
        sources=("tools/harness/village_doorway_bed_scene.json",),
        fixture="private frozen seed-24 world; the player opens the original door at (123,72,-276), then one adult starts on the original path outside",
        proves="the client observes the adult outside, then sleeping in the original house after the bounded night sprint",
        limits="one generated house and one isolated adult; not population or birth acceptance",
    ),
    "native-allay-sample-pickup": _entry(
        id="native-allay-sample-pickup",
        summary="A survival player's sampled Allay collects and returns the matching dropped item",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-allay-sample-pickup", requires=("xvfb",),
        sources=("tools/harness/allay_pickup_scene.json", "tools/harness/backends/allay_pickup_scene.py"),
        fixture="private native survival actor, one Allay per case, fixture-supplied items and console observations",
        proves="the original matching dropped UUID enters the Allay inventory and returns to the same player's stack; wrong and absent samples retain the original drop",
        limits="three isolated sample cases in one private world; tick samples are lower bounds, not exact pickup times",
    ),
    "native-v2-dimension-switch-knockback": _entry(
        id="native-v2-dimension-switch-knockback",
        summary="A live Nether portal return during a TNT hit preserves the player's connection",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-v2-dimension-switch-knockback", requires=("xvfb",),
        sources=("tools/harness/dimension_switch_knockback_scene.json",
                 "tools/harness/backends/dimension_switch_knockback.py"),
        fixture="one native player, prewarmed portal pair, and a frozen tick batch matching the Survival contact window to the TNT fuse",
        proves="the same injured player enters Overworld Play through the portal and receives a fresh chat reply without reconnecting",
        limits="one local native player, one Nether return, one TNT hit; no lagged-writer or Java claim",
    ),
    "native-nether-return-survival-delay": _entry(
        id="native-nether-return-survival-delay",
        summary="A zero Survival portal delay applies to the return from the Nether",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-nether-return-survival-delay", requires=("xvfb",),
        sources=("tools/harness/dimension_switch_knockback_scene.json",
                 "tools/harness/backends/dimension_switch_knockback.py"),
        fixture="a private frozen portal pair with a prewarmed Overworld destination; no TNT",
        proves="a player who sets the Survival delay to zero in the Nether enters Overworld Play on the same connection",
        limits="a bounded client window after one simulated tick, not an exact contact count",
    ),
    "native-nether-return-creative-delay": _entry(
        id="native-nether-return-creative-delay",
        summary="A nonzero Creative portal delay applies to the return from the Nether",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-nether-return-creative-delay", requires=("xvfb",),
        sources=("tools/harness/dimension_switch_knockback_scene.json",
                 "tools/harness/backends/dimension_switch_knockback.py"),
        fixture="a private frozen portal pair with a prewarmed Overworld destination; no TNT",
        proves="the player stays at the lit Nether portal after one step, then returns to Overworld Play without reconnecting",
        limits="Creative delay 240 in a bounded client window, not an exact contact count",
    ),
    "native-mining-observer": _entry(
        id="native-mining-observer",
        summary="An observer sees real mining cracks and loses stale progress after missing an abort",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-mining-observer", requires=("xvfb",),
        sources=("tools/harness/mining_observer_scene.json",
                 "tools/harness/backends/mining_observer.py"),
        fixture="private Java miner and windowed native spectator; an intact obsidian block retained across the 32-block delivery boundary",
        proves="the spectator sees real stages, misses the out-of-range clear, and redraws the intact block without cracks after the world-clock expiry",
        limits="native stale-crack expiry; not the server's in-range clear, mining sound or block completion",
    ),
    "native-mining-observer-clear": _entry(
        id="native-mining-observer-clear",
        summary="A nearby observer sees mining progress and the server clears it when mining stops",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-mining-observer-clear", requires=("xvfb",),
        sources=("tools/harness/mining_observer_scene.json",
                 "tools/harness/backends/mining_observer.py"),
        fixture="private Survival Java miner and windowed native spectator who stays near an obsidian block",
        proves="the observer receives and renders real crack stages and an explicit abort clear without breaking the block",
        limits="server mining overlay delivery only; does not require the native missed-clear expiry fix",
    ),
    "native-kelp-ocean-floor": _entry(
        id="native-kelp-ocean-floor",
        summary="Water flowing beside and above kelp keeps the plant and drops no item",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-kelp-ocean-floor", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/kelp_ocean_floor_scene.json"),
        fixture="private native client; a walled 3x3x3 water source pool with one kelp block at the floor centre and sources beside and above it",
        proves="the client's block read still returns minecraft:kelp at the plant cell and the received entity list holds no item entity in the pool volume, twice",
        limits="one kelp block in a still walled pool; kelp growth, seagrass and natural ocean currents are not exercised",
    ),
    "native-village-breeding": _entry(
        id="native-village-breeding", summary="Two bound residents with stored bread raise a baby villager in a spare bed",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-village-breeding", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/village_breeding_scene.json"),
        fixture="private native client; frozen day tick 3000; radius-32 settlement on a flat pad with a certified house (three beds under a one-block-high ceiling, two for the two bound adult villagers, one spare) and a certified storage holding 16 bread",
        proves="the client starts with two adult villagers and no baby, and within 3000 game ticks receives a baby villager (DATA_BABY_ID) while both parents are still adults",
        limits="one household, ration from storage (not a farm), daytime, flat pad; spare bed has no headroom by design (vanilla takeVacantBed); no growth to adult, no second birth",
    ),
    "native-f1-terrain-reach": _entry(
        id="native-f1-terrain-reach",
        summary="A paid storehouse order fills a twenty-block trench",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-f1-terrain-reach", requires=("xvfb",),
        sources=("tools/harness/backends/spain_construction_observation.py",
                 "tools/harness/spain_terrain_reach_scene.json"),
        fixture="One lot with deep fill, one resident and a stocked starter chest in a private world.",
        proves="The client reads air before the order and dirt at both tested trench depths after the builder works.",
        limits="One accessible trench and one order; cut reach, refusal order and terrain-work debit are Cargo refs.",
    ),
    "native-f2-daughter-outpost": _entry(
        id="native-f2-daughter-outpost",
        summary="A large household founds an independent daughter outpost",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-f2-daughter-outpost", requires=("xvfb",),
        sources=("tools/harness/backends/spain_construction_observation.py",
                 "tools/harness/backends/spain_daughter_outpost.py",
                 "tools/harness/spain_daughter_outpost_scene.json"),
        fixture="Sealed D68 pre-admission checkpoint via KRASNOKAMEN_F2_SCENE_WORLD, with a neighboring legal lot and the parent bank stocked through fixture commands.",
        proves="Without an operator founding command, the client reads the new daughter at the lateral site and its two members.",
        limits="One parent household and prepared route; survey and replay edge cases are Cargo refs.",
    ),
    "native-f5-released-carry": _entry(
        id="native-f5-released-carry",
        summary="A paid storehouse uses a released worker's fences",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-f5-released-carry", requires=("xvfb",),
        sources=("tools/harness/backends/spain_construction_observation.py",
                 "tools/harness/spain_released_carry_scene.json"),
        fixture="A paid storehouse, a full starter chest and two builders. The first leaves the job with the four fences and personal stock.",
        proves="The client observes the owed stock leaving the donor, the personal stock remaining, and a new fence in the paid build.",
        limits="One handoff, seeded with operator inventory and role setup; exact debtor identity and WAL cuts are Cargo refs.",
    ),
    "native-f3-construction-supply": _entry(
        id="native-f3-construction-supply",
        summary="An active fortress bill causes the town to smelt stone",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-f3-construction-supply", requires=("xvfb",),
        sources=("tools/harness/backends/f3_construction_supply.py",
                 "tools/harness/f3_construction_supply_scene.json"),
        fixture="Private copy of the hash-checked run-2 checkpoint 309939, supplied by KRASNOKAMEN_F3_SCENE_WORLD; the owner views its active Spanish fortress and initially empty owned furnace. Day time is set to 3000 and the server sprints 3000 ticks.",
        proves="The client sees the unfinished fortress project and a newly recorded minecraft:stone recipe on the previously empty furnace, after autonomous residents tend it.",
        limits="One retained world and furnace, accelerated ticks and a chosen work shift; does not independently prove fuel reservation, builder admission, or construction completion.",
    ),
    "native-basin-builder": _entry(
        id="native-basin-builder",
        summary="A Builder escapes a roofed water basin and advances its assigned project",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-basin-builder", requires=("xvfb",),
        sources=("tools/harness/backends/basin_builder.py", "tools/harness/basin_builder_scene.json"),
        fixture="Fresh flat settlement with one bound Builder and funded House project; the Builder is placed in a trial-4-shaped basin.",
        proves="The same Builder leaves the basin, reaches a changed construction cell, and its project progresses.",
        limits="Reconstructed basin; not a replay of the incompatible trial-4 native store.",
    ),
    "native-settlement-radius-growth": _entry(
        id="native-settlement-radius-growth",
        summary="A settlement's radius grows with its residents (4 blocks per resident)",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-settlement-radius-growth", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/settlement_radius_scene.json"),
        fixture="private world; flat stone pad; six villagers within 7 blocks, `/settlement create radiusqa 8`, then a seventh villager bound with `/settlement bind`",
        proves="the native player reads `radius=24 members=6` from `/settlement info` right after founding at creation radius 8, and `radius=28 members=7` after one more resident joins",
        limits="the command reply, not the Settings dialog or the map territory; growth only (shrinking is a Rust test); no generated-village adoption radius",
    ),
    "native-settlement-buildings-upgrade": _entry(
        id="native-settlement-buildings-upgrade",
        summary="Separate certified buildings (wall, tower, barracks, workshop) and upgrades",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-settlement-buildings-upgrade", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/settlement_buildings_scene.json"),
        fixture="private world; flat stone pad; hand-built stone wall, tower, barracks with two beds and a farmer workshop with composters inside `/settlement create buildqa 32`",
        proves="the native player receives a certificate for each of the four kinds (fortification, military, production) and the upgrade replies `Upgraded building #<id> to level 2.` for the expanded wall and the farmer workshop given a second composter",
        limits="chat commands, not the Buildings dialog Upgrade button (army-qa presses that); does not build with Builders (buildings-qa) or cover level 3, gates or other workshop kinds",
    ),
    "native-falling-block-prediction": _entry(
        id="native-falling-block-prediction",
        summary="A received falling sand block renders and moves between server updates",
        owner="core:harness", evidence="graphical", profile="scene-shot",
        scenario_id="native-falling-block-prediction", requires=("xvfb",),
        sources=("tools/harness/backends/scene_shot.py", "tools/harness/falling_block_scene.json"),
        fixture="private windowed client; sand dropped in front of a dark backdrop",
        proves="the same rendered falling block moves downward between received movement updates",
        limits="one sand block in air over solid terrain; no landing, restart or TNT coverage",
    ),
    "native-v2-chest-drag-disconnect": _entry(
        id="native-v2-chest-drag-disconnect",
        summary="Physical chest drag then disconnect with an item on the cursor",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-chest-drag-disconnect", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_chest_drag_disconnect.py",
                 "tools/harness/backends/client_probes.py",
                 "tools/harness/backends/menu_observer.py"),
        fixture="private world, empty chest and one operator-granted oak log",
        proves="server cursor survives drag and disconnect returns exactly one log on rejoin",
        limits="single log, one chest and native client; no full-inventory overflow branch",
    ),
    "native-v2-input-pick": _entry(
        id="native-v2-input-pick", summary="Physical middle-click block/entity and gameplay F custody",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-input-pick", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_player_input.py"),
        fixture="diamond block, no-AI cow and declared inventory in survival and creative",
        proves="physical pick selects a matching stack, creative creates one, survival creates none, F swaps hands",
        limits="ordinary block and cow spawn egg; no control-pick block entity data",
    ),
    "native-v2-input-sand": _entry(
        id="native-v2-input-sand", summary="Setblock sand becomes a descending rendered entity and lands",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-input-sand", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_player_input.py"),
        fixture="sand 30 blocks above a private obsidian pad; stepped at one tick per second, then running world",
        proves="frozen server holds the falling block between steps; falling entity predicts vanilla gravity and is presented at its current predicted tick between position updates, source clears, sand lands; retained airborne/descent/landing frames",
        limits="frames require visual review; not Windows/VNC transport",
    ),
    "native-v2-frozen-witness": _entry(
        id="native-v2-frozen-witness", summary="Under a frozen world a stepped entity is drawn at its current tick",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-frozen-witness", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_frozen_witness.py"),
        fixture="admin tick freeze; declared summoned item and falling-block witnesses with fixed UUIDs",
        proves="presented_position equals the received position after one stepped tick under freeze",
        limits="needs a quiet host (load15 < 12); a failed bounded capture makes the run inconclusive",
    ),
    "native-v2-map-markers": _entry(
        id="native-v2-map-markers", summary="The held map draws the frame marker the server decorated, in its own region",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-map-markers", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_promotion_maps.py",
                 "tools/harness/backends/native_map_marker_region.py", "tools/harness/backends/native_promotion_wire.py"),
        fixture="one locked scale-zero map, a placed empty item frame, declared cloned-item geometry",
        proves="one compact marker blob appears inside the held-map window when the frame decoration arrives",
        limits="native X11; recorded visual review of the two retained frames",
    ),
    "native-v2-control-q-stack": _entry(
        id="native-v2-control-q-stack", summary="Ctrl+Q drops the whole selected stack and a plain Q drops one item",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-control-q-stack", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_control_q.py"),
        fixture="debug-given diamond stacks on the private pad, no screen open",
        proves="one plain press drops one item; Ctrl held sends the stack as one ground entity of N",
        limits="native X11; key path through the native keyboard callback",
    ),
    "native-v2-mount-beside-refused-column": _entry(
        id="native-v2-mount-beside-refused-column",
        summary="A boat beside the quarantined column predicts its step instead of aborting on the unheld scan cell",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-mount-beside-refused-column", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_mount_refused_column.py",
                 "tools/harness/backends/native_corrupt_block_entities.py",
                 "tools/harness/backends/anvil_corrupt.py", "tools/harness/backends/native_p4.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private world; one corrupt jukebox record in the chunk column beside the player's own, corrupted through an Anvil export and imported again; the player rejoins, walks to the column's face, summons and boards a boat there and drives it toward the column",
        proves="the mounted prediction keeps `movement_blocked` null, makes a predicted step toward the refused column (`mount_beside_refused_column_step_predicted`) with no server correction, instead of aborting on `unloaded_mount_*`/`unloaded_boat_*`",
        limits="one boat on land beside one refused column; the boat's own water/ground scans are the sample, and a client whose refused column is not adjacent to the boat is not covered (the fixture chooses the adjacent column)",
    ),
    "native-v2-input-menus": _entry(
        id="native-v2-input-menus", summary="Physical number/offhand/drop keys and short clicks in ordinary and creative inventory",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-input-menus", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_player_input.py"),
        fixture="declared diamond/emerald stacks in survival and creative menus on a private pad",
        proves="physical 1-9, F, Q, Ctrl+Q, short press/release, cursor pixels, the swap-while-carrying guard and authoritative move after reopen",
        limits="native X11; not Windows/VNC transport",
    ),
    "native-v2-input-camera": _entry(
        id="native-v2-input-camera", summary="Frozen teleport camera, live client waits and F1 HUD pixels",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-input-camera", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_player_input.py"),
        fixture="private pad, frozen server and local teleport",
        proves="camera follows teleport while frozen, client tick wait completes, F1 hides and restores hotbar pixels",
        limits="native X11; not server tick-control parity",
    ),
    "native-v2-shift-double-click": _entry(
        id="native-v2-shift-double-click",
        summary="Physical Shift-double-click player and chest inventory matrix",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-shift-double-click", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py",
                 "tools/harness/backends/native_shift_double_click.py",
                 "tools/harness/backends/shift_matrix.py",
                 "tools/harness/backends/shift_correction_wire.py",
                 "tools/harness/backends/client_probes.py",
                 "tools/harness/backends/menu_observer.py"),
        fixture="private world with operator-granted stone stacks and a chest",
        proves="physical shift clicks with component, timing, empty source, chest, correction and close checks against ordered server snapshots",
        limits="bounded inventory cases; frames require visual review; Java runtime is separate",
    ),
    "native-v2-shift-components": _entry(
        id="native-v2-shift-components",
        summary="Physical Shift-double-click with nonmatching item components",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-shift-components", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/shift_matrix.py",
                 "tools/harness/backends/menu_observer.py"),
        fixture="private world with named and unnamed stone stacks",
        proves="matching stacks move and differently named stacks remain; ordered server conservation",
        limits="one native GUI case; frames require visual review",
    ),
    "native-v2-shift-chest-correction": _entry(
        id="native-v2-shift-chest-correction",
        summary="Physical chest Shift-double-click with a received server correction",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="native-v2-shift-chest-correction", requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/shift_matrix.py",
                 "tools/harness/backends/shift_correction_wire.py",
                 "tools/harness/backends/menu_observer.py"),
        fixture="private chest and operator-granted stone stacks",
        proves="server slot update is received between physical clicks; matching chest stacks move and stone is conserved",
        limits="one native chest case; fixture removes a declared amount; frames require visual review",
    ),
    "native-v2-craft-drag": _entry(
        id="native-v2-craft-drag", summary="Native graphical inventory press-drag-release and rejected output placement",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-craft-drag",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_craft_drag.py",
                 "tools/harness/backends/client_probes.py"),
        fixture="private fresh world, declared operator clear/fill and one oak log plus one diamond",
        proves="initial drag keeps the cursor; a separate click places the grid item and yields recipe output; rejected output preserves custody",
        limits="requires pre-fix negative control and independent screenshot review; no generic in-flight reconciliation or vanilla parity claim",
    ),
    "native-v2-craft-drag-paced": _entry(
        id="native-v2-craft-drag-paced", summary="Frame-paced native player-inventory craft drag",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-craft-drag-paced",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_craft_drag_paced.py",
                 "tools/harness/backends/native_craft_drag.py", "tools/harness/backends/client_probes.py",
                 "tools/harness/backends/menu_observer.py", "tools/harness/backends/drag_variants.py"),
        fixture="operator-granted oak logs in the private player inventory",
        proves="ordered authoritative snapshots conserve custody during left, right and outside-release drags",
        limits="frame captures require visual review; vanilla comparison is separate",
    ),
    "native-v2-settlement-storage": _entry(
        id="native-v2-settlement-storage", summary="Settlement storage, Assign crafts and building icon menus driven by physical input",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-settlement-storage",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_settlement_storage.py",
                 "tools/harness/backends/native_craft_drag.py", "tools/harness/backends/client_probes.py"),
        fixture="private fresh world, declared operator pad/settlement/chest/composter/give/summon/bind/tp/time fixtures; second composter observed before refresh; non-operator windowed StorageGuest holds X focus only for its own legs",
        proves="owner XTest Shift/left/right/grid/Escape storage moves with 70+5 conservation against physical chests, full-inventory and view-only refusals, menu assignment, refused and accepted upgrade, hire into the new place, vanilla job acquisition at day 2000",
        limits="guest clicks use the MCP executor; map-cell click runs only with VillageMap dialog link nodes, else listed unsupported; screenshots need independent review; no vanilla Java parity claim",
    ),
    "loader-v2-settlements-smoke": _entry(
        id="loader-v2-settlements-smoke", summary="Frozen v2 server C-key settlement overview through Fabric Loader",
        owner="core:harness", evidence="graphical", profile="loader-live", scenario_id="loader-v2-settlements-smoke",
        requires=("sibling:solaris-loader", "client-token", "xvfb"),
        sources=("tools/harness/loader.py", "tools/harness/loader_settlements.py"),
        fixture="explicit --server-bin and --plugins-dir; isolated Loader permission/cache; no settlements package deployed",
        proves="Loader connection, core-owned C binding opens the native settlement dialog, and native settlement create/list/info",
        limits="minimal native settlement smoke, not plugin production/war coverage; visual review required",
    ),
    "loader-fabric-mixed-interaction": _entry(
        id="loader-fabric-mixed-interaction",
        summary="Two real Fabric versions exchange chat and an item",
        owner="core:harness", evidence="graphical", profile="loader-live",
        scenario_id="loader-fabric-mixed-interaction",
        requires=("sibling:solaris-loader", "client-token", "xvfb"),
        sources=("tools/harness/mixed_interaction.py",),
        fixture="release server with Fabric 26.3 and 26.1.2 in one fresh world",
        proves="bidirectional chat, UUID-fenced visibility, and inventory-observed item handoff",
        limits="screenshots need visual review; no 26.2 gameplay claim",
    ),
    "loader-fabric-mixed-version-build": _entry(
        id="loader-fabric-mixed-version-build",
        summary="Keep Fabric 26.3 live while Fabric/SVC 26.1.2 builds and starts",
        owner="core:harness", evidence="graphical", profile="loader-live",
        scenario_id="loader-fabric-mixed-version-build",
        requires=("sibling:solaris-loader", "client-token", "xvfb"),
        sources=("tools/harness/loader_mixed_version.py",),
        fixture="release server, empty plugins, Fabric 26.3 in Play before building Fabric/SVC 26.1.2",
        proves="the first endpoint remains in Play with unchanged class bytes after the second endpoint builds and reaches its title screen",
        limits="26.3 and 26.1.2 Fabric only; second endpoint startup, not second-client gameplay or audio",
    ),
    "loader-fabric-screen-admission": _entry(
        id="loader-fabric-screen-admission",
        summary="Release server starts the krasnokamen:screen service for a real Fabric Loader session",
        owner="core:harness", evidence="graphical", profile="loader-live",
        scenario_id="loader-fabric-screen-admission",
        requires=("sibling:solaris-loader", "client-token", "xvfb"),
        sources=("tools/harness/loader.py", "tools/harness/loader_screen_admission.py"),
        fixture="explicit --server-bin and --plugins-dir; real Krasnokamen Loader Fabric client joins; assertion reads the server log",
        proves="the server log records 'screen service started for admitted loader session' with platform=Fabric for the joined session",
        limits="admission of the screen service only; no H264 frame flow or viewer-side rendering is asserted",
    ),
    "native-composter-chance": _entry(
        id="native-composter-chance",
        summary="Graphical hopper-fed wheat seed compost probability",
        owner="core:harness", evidence="graphical", profile="composter-chance",
        requires=("xvfb",),
        sources=("tools/harness/backends/composter_chance.py",),
        fixture="seed 81 isolated world; operator builds locked hopper and level-1 composters, grants one seed per sample",
        proves="16 player menu deposits, independent hopper debits and client-observed resulting levels; rejects sixteen successes",
        limits="statistical Java 26.3 data and bytecode oracle, 0.3**16 false-rejection probability; screenshot review required",
    ),
    "native-chat-visibility": _entry(
        id="native-chat-visibility",
        summary="A client that asked for commands-only or hidden chat is sent only what that setting allows, also when it joins into the Nether",
        owner="core:harness", evidence="graphical", profile="chat-visibility",
        requires=("xvfb",),
        sources=("tools/harness/backends/chat_visibility.py",),
        fixture="seed 83 isolated world; a TCP proxy rewrites the chat-mode byte of the native client's own ClientInformation packets; operator /say, /tellraw and give fences",
        proves="the client shows chat and system text in full mode, only system text in commands-only mode and neither in hidden mode, including after a hidden player leaves and rejoins in the Nether; a hidden client gets no text line at all (join tip, /help, unknown command); /list obeys send_command_feedback",
        limits="the native client has no chat setting, so the proxy stands in for it; a vanilla Java client also filters locally and cannot prove server filtering",
    ),
    "native-screen-share-leave": _entry(
        id="native-screen-share-leave",
        summary="F8 before the screen owner answers withdraws the viewing request: the owner's later Allow grants nothing; an allowed request streams and F8 stops it",
        owner="core:harness", evidence="graphical", profile="screen-share",
        requires=("xvfb",),
        sources=("tools/harness/backends/screen_share.py",),
        fixture="seed 100 isolated world; the shared pack's computer plugin staged with the native loader; two windowed native clients (owner shares the Test pattern via right-click and Return); client_screen_share request/answer/leave run the right-click, consent dialog and F8 paths",
        proves="after the viewer's F8 the server delivers no permission answer and no frame for the cancelled request (ledger P4); an answered request delivers decoded frames; F8 stops them",
        limits="the owner's consent dialog is not withdrawn by the server (the owner still answers it); requests and answers use the automation verb, not X input",
    ),
    "native-atm-structures": _entry(
        id="native-atm-structures",
        summary="Generate selected local ATM structure data and photograph it with a real client",
        owner="core:harness", evidence="graphical", profile="atm-structures",
        requires=("xvfb",),
        sources=("tools/harness/backends/atm_structures.py", "tools/harness/atm_evidence.py"),
        seed="20261115",
        fixture="fresh native world; hash-pinned local converted packs from KRASNOKAMEN_ATM_MANIFEST",
        proves="persisted exact-ID generated starts and template-palette block samples match the real client's received blocks; actual-window screenshots retain coordinates",
        limits="not full-mod or NeoForge compatibility; screenshots need visual inspection; requires integrated worldgen support, immutable binaries and a separate pack-absent negative run",
    ),
    "horizon-atm-full": _entry(
        id="horizon-atm-full",
        summary="Generate and visit the full selected MVS Overworld and Nether definitions",
        owner="core:harness", evidence="graphical", profile="atm-full",
        requires=("xvfb",),
        sources=("tools/harness/atm_full.py", "tools/harness/atm_horizon.py"),
        seed="20261115",
        fixture="same-seed pack-present and pack-absent worlds; full hash-pinned MVS pack; dimension teleport",
        proves="each located exact-ID start has persistent non-natural template-palette differences, Horizon visits and restart evidence",
        limits="not exact piece attribution, NeoForge compatibility or full template fidelity; screenshots require visual inspection; non-generating definitions remain findings",
    ),
    "native-datapack-reload": _entry(
        id="native-datapack-reload",
        summary="Live datapack changes affect crafted output, and invalid worldgen is skipped or refused",
        owner="core:harness", evidence="graphical", profile="datapack-reload",
        requires=("xvfb",),
        sources=("tools/harness/backends/datapack_reload.py",),
        fixture="seed 82 isolated world; a pack replacing the bone meal recipe is written into the running server's world",
        proves="the client's craft reflects directory and ZIP recipe changes after enable/disable; live list, predicate, debug, and storage commands answer; reload and restart skip and name the invalid new worldgen pack and the client rejoins; enabling an unsupported worldgen pack is refused with every unsupported entry named in the client's reply",
        limits="the recipe book MCP read exposes display ids, not recipe contents; chat hover text is not readable through the MCP; block loot tables are covered by Rust tests",
    ),
    "dh-baseline": _entry(
        id="dh-baseline", summary="Real Java DH baseline: MC 26.1.2 + DH 3.3.3 protocol 16",
        owner="core:harness", evidence="graphical", profile="dh-gate",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/dh_gate.py",),
        fixture="MC 26.1.2 + DH 3.3.3 on --platform fabric|neoforge; isolated world and independent control/enabled caches",
        proves="actual Java DH handshake, never-visited distant data versus disabled control, edit/reconnect/dimension/reset isolation and vanilla packet bounds",
        limits="26.1.2 baseline only; 26.2/26.3 await profile integration; screenshots require visual review; no performance claim",
    ),
    "native-v2-p5-humanoid-armor": _entry(
        id="native-v2-p5-humanoid-armor", summary="One native graphical observer views a headless actor's worn armor and unchanged stand",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-p5-humanoid-armor",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p5.py"),
        fixture="one graphical native observer and one headless actor; given magenta and crafted cyan leather; summoned mob equipment",
        proves="same-player iron/diamond/dyed armor; dyed player and stand custody; iron zombie and diamond skeleton captures",
        limits="visual review required; requires dyed_color, dye crafting and summon equipment support; no plain-leather fallback",
    ),
    "native-v2-light-seam": _entry(
        id="native-v2-light-seam", summary="Native windowed chunk-admission lighting: shadowed roof/tunnel seam whose second chunk is admitted after the first, in both orders",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-light-seam",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_light.py",
                 "tools/harness/backends/light_seam_model.py", "tools/harness/backends/light_wire.py"),
        fixture="floating obsidian platform with stone roof, tunnel and two torches across a chunk border plus far standing pads; creative operator; two save-all + same-world server restarts",
        proves="after a settled first-chunk admission (server residency = simulation_distance square, second chunk outside it) a one-chunk teleport admits the neighbour; geometry_ready with zero pending sections; received client light equals the server's wire light and an analytic oracle at every open cell of a 24x7x16 border region (A then B, B then A, plus a near close-up); no fully dark admitted chunk; retained screenshots",
        limits="server light is its own chunk/light packet stream, not a live light query; separate admission is proved by residency construction plus wire order, not a server admission log; operator-built terrain, not earned; visual review of screenshots still required",
    ),
    "native-v2-radius-full-view": _entry(
        id="native-v2-radius-full-view", summary="G5 radius split: stationary native viewer at view 8 / sim 4 holds the full 17x17 square",
        owner="core:edge", evidence="graphical", profile="entities", scenario_id="native-v2-radius-full-view",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_radius.py",
                 "tools/harness/backends/light_wire.py", "tools/harness/backends/client_probes.py"),
        fixture="server view_distance=8 simulation_distance=4 (LoginPlay 8/4); live client render_distance=8 required; shared _prepare stationary pad, no broad fills; per-chunk client cell at the pad level",
        proves="live minecraft_observe.client_settings.render_distance is 8; all 289 view-square chunks client-readable via minecraft_read_block at unique per-chunk cells (unheld chunks raise, fail-closed); no ForgetLevelChunk for a square member on the wire",
        limits="stationary readability only, not gameplay activity at the square edge or visual fidelity of every distant chunk mesh",
    ),
    "java-cat-sitting": _entry(
        id="java-cat-sitting", summary="An ordered cat stops sitting while swimming and sits again on dry ground",
        owner="core:gameplay", evidence="graphical", profile="entities", scenario_id="java-cat-sitting",
        requires=("xvfb",),
        sources=("tools/harness/backends/java_cat_sitting.py", "tools/harness/backends/client_probes.py"),
        seed="81", fixture="two tamed cats and separate flood basins; one real stock Java 26.3 observer",
        proves="the same ordered cat rises in the flood, stops showing the sitting pose, and sits after drainage without losing its order; the standing cat never sits",
        limits="settled dry/flooded/drained samples; no first-tick AI, wolves or restart claim",
    ),
    "java-sprint-swim": _entry(
        id="java-sprint-swim", summary="Physical sprint swimming with Horizon and a Java peer",
        owner="core:gameplay", evidence="graphical", profile="entities", scenario_id="java-sprint-swim",
        requires=("xvfb",),
        sources=("tools/harness/backends/java_sprint_swim.py", "tools/harness/backends/client_probes.py"),
        fixture="private water course, real Horizon and stock Java clients",
        proves="wading, submerged sprint pose and flags, speed, eye height, peer body and dry exit",
        limits="one 26.3 water course; no spectator, creative flight, respawn or terrain parity",
    ),
    "java-dry-respawn-sprint": _entry(
        id="java-dry-respawn-sprint", summary="Physical sprint-swim, death and dry respawn metadata",
        owner="core:gameplay", evidence="graphical", profile="entities", scenario_id="java-dry-respawn-sprint",
        requires=("xvfb",),
        sources=("tools/harness/backends/java_dry_respawn.py", "tools/harness/backends/java_sprint_swim.py",
                 "tools/harness/backends/client_probes.py"),
        seed="81", fixture="private water course, real Horizon actor and stock Java observer, real Respawn",
        proves="no sprint bit in either viewer's reset-bounded metadata through a dry living sample and ten ticks later; living dry actor stopped and new Java entity standing and not sprinting",
        limits="one natural dry spawn; proxy timestamps precede delivery, client snapshots are not simultaneous, absent post-reset flags and pose are unknown; Horizon local swimming is not exposed",
    ),
    "java-parrot-jukebox": _entry(
        id="java-parrot-jukebox", summary="Vanilla Java parrot dances on actual jukebox events",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="java-parrot-jukebox",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_parrot.py", "tools/harness/backends/client_probes.py"),
        fixture="one Java client, a no-AI parrot and a jukebox on a prepared pad",
        proves="Java's local parrot dance state starts on a record, ends on stop and ends beyond the jukebox radius",
        limits="one vanilla Java version; no hostile-sound imitation or native-client coverage",
    ),
    "java-v2-p5-parity": _entry(
        id="java-v2-p5-parity", summary="Vanilla Java P4 surfaces, persistence and post-teleport walking on v2",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="java-v2-p5-parity",
        requires=("sibling:solaris-loader", "xvfb"),
        fixture="one real Java client; declared operator fixtures and clean same-world server restarts",
        proves="ordinary mining/crafting, vanilla screens, stand nameplate, damage, Q hopper custody and teleport movement",
        limits="visual screenshot review required; no native replacement or load coverage",
    ),
    "java-v2-p5-towns": _entry(
        id="java-v2-p5-towns", summary="Sequential non-op Java town leader and guest, protected builds and restart",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="java-v2-p5-towns",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_p5.py", "tools/harness/backends/client_probes.py"),
        fixture="server plugin deployment; spawn protection disabled; temporary fixture op grants revoked before all tested player actions",
        proves="non-op leader creates/claims/builds and may open the claim chest, light fire and hurt a cow; a non-member guest's builds are corrected without item loss and cannot open the chest, light fire or hurt the cow; after the leader trusts the guest by UUID the guest can do all of it; town/claim survive restart",
        limits="one graphical process at a time; build, container, ignition and animal-damage protection, not PvP, explosions or every plugin command (unit-tested natively)",
    ),
    "java-v2-p5-cursor": _entry(
        id="java-v2-p5-cursor", summary="Bounded vanilla Java cursor split, swap, merge and carried-close custody",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="java-v2-p5-cursor",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_p5.py", "tools/harness/backends/client_probes.py"),
        fixture="one real Java client with eight apples and three diamonds in an ordinary crafting menu",
        proves="primary pickup, secondary placement, different-item swap, merge, quick move and carried-close conservation",
        limits="bounded cursor/inventory click coverage; screenshots require independent visual review",
    ),
    "java-v2-p5-shift-double-click": _entry(
        id="java-v2-p5-shift-double-click",
        summary="Vanilla Java physical Shift-double-click matrix",
        owner="core:harness", evidence="graphical", profile="entities",
        scenario_id="java-v2-p5-shift-double-click",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/shift_matrix.py",
                 "tools/harness/backends/native_shift_double_click.py",
                 "tools/harness/backends/shift_correction_wire.py",
                 "tools/harness/backends/java_p5.py",
                 "tools/harness/backends/menu_observer.py"),
        fixture="private world with operator-granted stone stacks and chest",
        proves="physical clicks and ordered server inventory conservation",
        limits="bounded GUI-scale-2 scenarios; captures require independent visual review",
    ),
    "java-v2-p5-craft-drag": _entry(
        id="java-v2-p5-craft-drag", summary="Vanilla Java physical player-inventory craft drag",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="java-v2-p5-craft-drag",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_craft_drag.py", "tools/harness/backends/java_p5.py",
                 "tools/harness/backends/client_probes.py", "tools/harness/backends/native_craft_drag.py",
                 "tools/harness/backends/menu_observer.py", "tools/harness/backends/drag_variants.py"),
        fixture="operator-granted oak logs in the private player inventory",
        proves="an unfenced Java drag retains the cursor; instrumented left, right and outside-release drags record server custody",
        limits="one GUI-scale-2 vanilla Java client; captures require visual review; no native-client coverage",
    ),
    "java-v2-p5-craft-drag-paced": _entry(
        id="java-v2-p5-craft-drag-paced", summary="Frame-paced vanilla Java player-inventory craft drag",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="java-v2-p5-craft-drag-paced",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_craft_drag.py", "tools/harness/backends/java_p5.py",
                 "tools/harness/backends/client_probes.py", "tools/harness/backends/native_craft_drag.py",
                 "tools/harness/backends/menu_observer.py", "tools/harness/backends/drag_variants.py"),
        fixture="operator-granted oak logs in the private player inventory",
        proves="records Java cursor retention and authoritative custody for frame-paced left, right and outside-release drags",
        limits="one GUI-scale-2 Java client; visual frame review required; no native coverage",
    ),
    "inventory-client": _entry(
        id="inventory-client",
        summary="Inventory path in a real client: crafting, cursor round-trip and held-item selection",
        owner="core:harness",
        evidence="tcp",
        profile="inventory",
        scenario_id="m94-03a-inventory-oak-log-to-planks",
        fixture="fresh isolated offline operator fixture; item setup declared in receipt",
        sources=(
            "tools/harness/backends/client_probes.py",
            "tools/harness/compatibility.py",
            "tools/harness/backends/probe_steps.py",
        ),
        proves="ordinary slot clicks consume one oak log and create four planks, conserve two apples across cursor pickup/return, and select the crafted stack",
        limits="focused inventory probe only; native state/protocol evidence is not rendering/GUI preservation; bare Java inventory retains its broader compatibility gates",
    ),
    "java-protocol-pot-creative-echo": _entry(
        id="java-protocol-pot-creative-echo",
        summary="Older creative client returns a lossy decorated pot without replacing canonical components",
        owner="edge:protocol", evidence="graphical", profile="inventory",
        scenario_id="java-protocol-pot-creative-echo",
        requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_protocol_pot.py", "tools/harness/backends/client_probes.py"),
        fixture="creative 26.1.2 Java client; one named pot with three absent sides and a named three-brick template",
        proves="physical creative-screen pickup and return to another hotbar slot preserve exact server-authoritative components twice",
        limits="one lossy pot projection through the current chain; not arbitrary creative edits or component parity",
    ),
    "java-respawn-keep-inventory": _entry(
        id="java-respawn-keep-inventory",
        summary="Java shows retained items immediately after death-screen respawn",
        owner="core:player", evidence="graphical", profile="inventory",
        scenario_id="java-respawn-keep-inventory", requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_respawn_inventory.py", "tools/harness/backends/client_probes.py"),
        fixture="fresh isolated plain Java 26.3 survival client; Keep Inventory enabled; seven diamonds in slot 0",
        proves="a death-screen respawn preserves the same UUID and both inventories without a reconnect or inventory interaction",
        limits="bed persistence, observer visibility, and other client versions",
    ),
    "java-peer-respawn": _entry(
        id="java-peer-respawn",
        summary="A Java observer receives a fresh peer entity after a real death-screen respawn",
        owner="core:player", evidence="graphical", profile="inventory",
        scenario_id="java-peer-respawn", requires=("sibling:solaris-loader", "xvfb"),
        sources=("tools/harness/backends/java_peer_respawn.py", "tools/harness/backends/client_probes.py"),
        fixture="two isolated vanilla Java 26.3 clients; a Survival death-screen respawn with retained inventory",
        proves="the same living player returns through an ordered remove/add replacement after its observed death",
        limits="Java 26.3 only; frame inspection establishes render posture, not a pixel classifier",
    ),
    "core-replay-seed-81": _entry(
        id="core-replay-seed-81",
        summary="Core replay seed-81 actions in a real client",
        owner="loader:real-client-regression",
        evidence="graphical",
        profile="replay",
        scenario_id="core-actions-seed-81",
        manifest="docs/real-client-regression/manifests/core-replay-seed-81.json",
        seed="81",
        requires=("sibling:solaris-loader", "client-token", "xvfb"),
        fixture="fresh per-run world; the manifest names the seed-81 action sequence",
        sources=("docs/real-client-regression/manifests/core-replay-seed-81.json",),
        proves="the recorded seed-81 action sequence still runs against the current server",
        limits="deferred_by_owner until CP-096",
    ),
    "native-v2-redstone": _entry(
        id="native-v2-redstone", summary="Native lever-wire-repeater-lamp on/off and reversible second cycle",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-redstone",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit isolated operator pad and unpowered circuit",
        proves="ordinary lever use yields exact received wire power, repeater power and lamp lit states in both directions",
        limits="not piston/hopper/comparator coverage; graphical only with --windowed",
    ),
    "native-v2-stations": _entry(
        id="native-v2-stations", summary="Native station menus, netherite smithing and chest/copper-chest conservation",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-stations",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit operator pad, stations and exactly one of each smithing input",
        proves="received station menu shapes; exact netherite result/debits; chest and copper-chest reopen/return without duplicate",
        limits="anvil/enchanting/crafter menu admission only; no operation parity or earned input claim",
    ),
    "native-v2-brewing": _entry(
        id="native-v2-brewing", summary="Native water/wart/fuel insertion produces one received awkward potion",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-brewing",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit operator stand, water bottle, nether wart and blaze powder",
        proves="ordinary menu clicks transform received water component to awkward and conserve the returned bottle/input debits",
        limits="no progress/fuel HUD predicate; graphical only with --windowed",
    ),
    "native-v2-jukebox": _entry(
        id="native-v2-jukebox", summary="Native jukebox record insertion, inventory debit and ejection",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-jukebox",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit operator empty jukebox and one music disc",
        proves="ordinary use changes received has_record false/true/false, debits one disc and ejects the exact UUID-fenced disc stack",
        limits="no audible playback claim",
    ),
    "native-v2-tnt-fire-light": _entry(
        id="native-v2-tnt-fire-light", summary="Native torch light, fire ignition and TNT priming/blast",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-tnt-fire-light",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit obsidian escape lane, torch/flint supply and TNT/dirt fixtures",
        proves="ordinary torch placement increases received block light; ignition produces fire and UUID-fenced TNT removes dirt",
        limits="no fire-spread/extinguishing or sky-light parity; graphical only with --windowed",
    ),
    "native-v2-dimensions": _entry(
        id="native-v2-dimensions", summary="Native command travel to Nether/End and cross-dimension death/respawn",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-dimensions",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit operator creative, dimension-qualified teleport and kill",
        proves="received dimension transitions, own chat in each world and UUID-preserving live overworld respawn",
        limits="command travel only; not portal entry, earned exploration, dragon combat or rendered dimension parity",
    ),
    "native-v2-ranged": _entry(
        id="native-v2-ranged", summary="Native bow/crossbow/trident shots debit ammunition and damage one fenced target",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-ranged",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit isolated range, NoAI iron golem and one weapon/ammunition per shot",
        proves="ordinary use/release yields a new projectile, exact ammunition debit and received damage to the same UUID",
        limits="no arrow pickup, Loyalty, weapon enchantment or full flight presentation claim",
    ),
    "native-v2-automation-storage": _entry(
        id="native-v2-automation-storage", summary="Native crafter pulse, shelf swap and sculk vibration cycle",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-automation-storage",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; explicit crafter/log, shelf/one diamond/one emerald, lever/sensor fixtures",
        proves="one ordinary pulse yields four planks without held-power duplicate; shelf swap/withdraw conserves both items; sensor active then inactive follows ordinary use",
        limits="no powered shelf chains, disabled crafter slots, calibrated filtering, shrieker/warden or visual model parity",
    ),
    "native-v2-storage-adversarial": _entry(
        id="native-v2-storage-adversarial", summary="Native bounded chest cursor-close and occupied-slot swap adversarial pass",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-storage-adversarial",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/client_probes.py"),
        fixture="native v2 only; isolated chest and exactly one diamond/emerald",
        proves="close with carried item returns once, occupied-slot swap preserves both owners, reopen and withdrawal conserve both items",
        limits="no crash/reconnect or full-inventory overflow; graphical only with --windowed",
    ),
    "native-v2-p1-armor-stand": _entry(
        id="native-v2-p1-armor-stand", summary="Native armor stand placement, equip/take, name and two-punch drops",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p1-armor-stand",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; isolated pad, one stand/chestplate/named tag",
        proves="ordinary placement, exact armor custody, name-tag debit, stand/equipment drops and pickup",
        limits="rendered equipment/name require retained windowed screenshot review",
    ),
    "native-v2-p1-signs": _entry(
        id="native-v2-p1-signs", summary="Native sign text/color/glow/wax, edit refusal and empty replacement editor",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p1-signs",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; isolated sign and one dye/glow ink/honeycomb",
        proves="ordinary sign edit/decorations, wax refusal, break/pickup and empty editor at the same replacement position",
        limits="text/color/glow require retained windowed screenshot review",
    ),
    "native-v2-p1-piglin": _entry(
        id="native-v2-p1-piglin", summary="Native piglin gold barter and no unpaid second payout",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p1-piglin",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; isolated overworld piglin and one gold ingot",
        proves="ordinary gold interaction/debit and newly received non-gold loot UUID",
        limits="admire pose requires retained windowed screenshot review; no gold-armor neutrality claim",
    ),
    "native-v2-p1-trader": _entry(
        id="native-v2-p1-trader", summary="Native wandering trader merchant admission and close/reopen",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p1-trader",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; isolated NoAI wandering trader",
        proves="ordinary interaction receives merchant menu twice with no inventory credit",
        limits="nonempty offers require retained windowed screenshot review; no purchase/restock claim",
    ),
    "native-v2-p1-leaves": _entry(
        id="native-v2-p1-leaves", summary="Native log mining, leaf distance/decay/drops and persistent control",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p1-leaves",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; natural canopy, two trunk logs, persistent leaf, randomTickSpeed 4096 after mining",
        proves="player log removal, received distance seven then air, leaf drops and surviving persistent control",
        limits="bounded fixture canopy; not terrain-generated tree/restart/chunk-seam coverage",
    ),
    "native-v2-p1-helmet-equip": _entry(
        id="native-v2-p1-helmet-equip", summary="Native air-use helmet equip, occupied-slot swap and exact custody",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p1-helmet-equip",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; one gold and one iron helmet, empty head slot and air raycast",
        proves="ordinary right-click equips and swaps the head slot; empty repeat use creates no items",
        limits="head-slot swap only; no full inventory, other armor slots or enchants",
    ),
    "native-v2-p1-player-observer": _entry(
        id="native-v2-p1-player-observer", summary="Two windowed native clients receive and render a player holding a sword",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p1-player-observer",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; one actor and one observer on the same server/Xvfb, ordinary held sword",
        proves="observer receives actor UUID as minecraft:player with held equipment; slot change clears held equipment",
        limits="one observer and one held item; no remote skins, armor layers, reconnect or movement claim",
    ),
    "native-v2-p4-nameplates": _entry(
        id="native-v2-p4-nameplates", summary="Native explicit/hidden armor-stand labels, targeted pig and server restart",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p4-nameplates",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="native v2; explicit CustomNameVisible stand, default-hidden named stand and NoAI named pig",
        proves="actual crosshair targets and same stand UUIDs after owned server restart",
        limits="visible/absent label pixels require retained windowed screenshot review",
    ),
    "native-v2-p4-advancements": _entry(
        id="native-v2-p4-advancements", summary="Native story advancements, earned stone pickaxe and restart",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p4-advancements",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="fresh native player; declared wood/table/cobble/stick supply, ordinary table crafting",
        proves="actual earned pickaxe, advancement screen and recipes before/after real server restart",
        limits="story labels/completion/chat and no toast flood require screenshot/transcript review",
    ),
    "native-v2-p4-damage": _entry(
        id="native-v2-p4-damage", summary="Native zombie hit and retained before/hit/after frames",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-p4-damage",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="native v2; nighttime zombie beside healthy survival player",
        proves="received health loss and live client/input after the hit",
        limits="hurt tilt/direction requires hit-frame visual review; health loss alone is not presentation",
    ),
    "native-v2-p4-identities": _entry(
        id="native-v2-p4-identities", summary="Named damage identities and an angered warden sonic attack",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-p4-identities",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="seven explicit damage types on a healthy survival player, then lever-provoked warden behind a wall",
        proves="received command damage identities and health loss; real warden sonic cause, death screen and respawn",
        limits="command cases prove identities, not freeze/cramming/wall collision mechanics; no complete damage or rendering parity",
    ),
    "native-v2-p4-death-protection": _entry(
        id="native-v2-p4-death-protection", summary="Custom held death protection consumes authored effects",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-p4-death-protection",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="held stick with clear-all and speed actions, followed by lethal generic damage",
        proves="survival at one health, one item consumed, authored speed without default totem effects",
        limits="clear/apply actions only; remove, probability, sound and codec variants have separate Cargo regressions",
    ),
    "native-v2-p4-totem": _entry(
        id="native-v2-p4-totem", summary="Default held totem rescues a lethal generic hit; the same hit kills without one",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-p4-totem",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="held totem of undying, one lethal generic damage command, then the same hit after the rescue effects lapse",
        proves="survival at one health with the vanilla regeneration/absorption/fire-resistance effects and one consumed totem; death screen and respawn without a totem",
        limits="default totem only; one generic lethal hit per half; not every death type, offhand-only or inventory-search custody",
    ),
    "native-v2-team-deaths": _entry(
        id="native-v2-team-deaths", summary="Two native clients in different teams read each other's death messages",
        owner="core:harness", evidence="graphical", profile="entities", scenario_id="native-v2-team-deaths",
        requires=("xvfb",),
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_team_deaths.py"),
        fixture="victim in team red, second windowed client in team blue; /kill, a zombie kill and each deathMessageVisibility value",
        proves="each client's rendered chat shows generic_kill and mob death texts, honours always/never/hideForOtherTeams/hideForOwnTeam, and stays in play through the 26.3 SetPlayerTeam parameters (client_in_play_after_team_packet, team_fixture_commands_accepted)",
        limits="chat text of the received components and the death-screen class; no teammate peer, spectator or dimension-global roster",
    ),
    "native-v2-p4-hopper": _entry(
        id="native-v2-p4-hopper", summary="Native Q drop enters nearby hopper, exact withdrawal and no duplicate",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p4-hopper",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="native v2; adjacent hopper over solid pad and exactly one diamond",
        proves="ordinary Q debit, exact hopper menu receipt rather than player re-pickup, withdrawal/reopen custody",
        limits="single hopper/drop; no chains, powered state or unloaded boundary",
    ),
    "native-v2-p4-statistics": _entry(
        id="native-v2-p4-statistics", summary="Native earned statistics, tabs, restart and repeated authoritative requests",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p4-statistics",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p4.py"),
        fixture="native v2; ordinary walking/jump and stone/dirt mining/pickup, native Statistics request UI",
        proves="received plausible movement and exact mining/pickup counters survive restart and repeated requests",
        limits="one player and bounded actions; no synthetic request or inferred AwardStats receipt",
    ),
    "native-v2-p2-slime": _entry(
        id="native-v2-p2-slime", summary="Native medium slime kill, small children and no recursive split",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p2-slime",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; one Size:1 NoAI slime and ordinary diamond sword",
        proves="UUID-fenced medium death yields 2-4 distinct small live children; a small child does not split",
        limits="one isolated split family; no magma cube, restart or natural spawning claim",
    ),
    "native-v2-p2-enderman": _entry(
        id="native-v2-p2-enderman", summary="Native arrow reverses and Enderman teleports without damage",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p2-enderman",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2 release; dry clear teleport pad, NoAI Enderman, bow and one arrow",
        proves="ordinary shot debits arrow; new arrow reverses, same Enderman UUID teleports and retains health",
        limits="no water/stare anger/block carrying or teleport persistence coverage",
    ),
    "native-v2-p2-fishing": _entry(
        id="native-v2-p2-fishing", summary="Native open-water cast, real bite, reel, caught inventory and early-reel refusal",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p2-fishing",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2 release; source-water pool and one ordinary rod; unmodified hook metadata trace",
        proves="real native cast/reel after hook biting yields received inventory item; early reel does not award another",
        limits="canonical native bite projection missing; forwarded wire metadata is supplemental wait evidence",
    ),
    "native-v2-p2-creaking": _entry(
        id="native-v2-p2-creaking", summary="Native Creaking freezes under gaze, walks away and refreezes",
        owner="core:harness", evidence="tcp", profile="entities", scenario_id="native-v2-p2-creaking",
        sources=("tools/harness/backends/native_v2.py", "tools/harness/backends/native_p1.py"),
        fixture="native v2; ordinary unbound Creaking on a clear pad, survival observer",
        proves="same UUID remains still during first gaze, moves on look-away and freezes on second gaze",
        limits="no heart linkage, pumpkin, occlusion or multiple observers coverage",
    ),
    "protocol-random-break-seed-4": _entry(
        id="protocol-random-break-seed-4", summary="Seeded protocol-bot survival break of a declared dirt block (random:4)",
        owner="core:harness", evidence="tcp", profile="matrix-random",
        selector=("--script", "tools/harness/matrix_scripts/random-break-seed-4.json", "--vanilla-data", "data/vanilla"),
        sources=("tools/harness/matrix_scripts/random-break-seed-4.json", "tools/harness/matrix_domains/random.py",
                 "tools/harness/protocol_input_verbs.py", "tools/harness/wal_frame.py"),
        fixture="release server named by --server-bin (default KRASNOKAMEN_SERVER_BINARY); two protocol bots, one declared dirt block at Y80, survival",
        proves="the bot's StartDestroy+Finish PlayerAction pair (26.3 ordinals) makes the server remove the block, received as a block update",
        limits="TCP protocol bots, not a native or Java client; one block, no tool-speed or drop-parity coverage",
    ),
    "protocol-mob-attack-cow": _entry(
        id="protocol-mob-attack-cow", summary="Protocol-bot survival attack on a summoned cow (adapter-probe:mobs.cow)",
        owner="core:harness", evidence="tcp", profile="protocol-matrix",
        selector=("--subject", "mobs.cow", "--vanilla-data", "data/vanilla"),
        sources=("tools/harness/matrix_domains/mobs.py", "tools/harness/protocol_matrix_client.py"),
        fixture="release server named by --server-bin (default KRASNOKAMEN_SERVER_BINARY); one protocol bot, normal difficulty, survival, exact 26.1.2 loot data",
        proves="an attack packet at standard reach changes the cow's received health or removes it, then its loot is received once",
        limits="TCP protocol bot, not a native or Java client; one species, no knockback, damage-number or animation coverage",
    ),
}


def verify_native_evidence(log_text: str, tests: tuple[str, ...]) -> list[str]:
    """Return the expected test paths that are not reported as passed.

    ``cargo test`` prints one ``test <path> ... ok`` line per executed test; a
    selector that matches nothing prints ``running 0 tests`` and no such line,
    so a zero-selected run can never be mistaken for a pass.
    """
    missing = [name for name in tests if f"test {name} ... ok" not in log_text]
    if "test result: FAILED" in log_text:
        missing.append("<a test in this selector failed>")
    return missing


_CARGO_SUMMARY = re.compile(
    r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored"
    r"(?:; (\d+) measured)?(?:; (\d+) filtered out)?"
)


def cargo_counts(log_text: str) -> dict[str, int] | None:
    """Summarize the ``test result:`` lines of one cargo run, or None when absent.

    ``selected`` is every test the selector matched (executed + ignored) and
    ``executed`` is passed + failed; ``filtered_out`` is what cargo itself
    reports as excluded. ``None`` means the engine reported no counts, which is
    not evidence of a pass either; the caller fails closed on it.
    """
    totals = {
        "selected": 0,
        "executed": 0,
        "passed": 0,
        "failed": 0,
        "ignored": 0,
        "filtered_out": 0,
    }
    seen = False
    for match in _CARGO_SUMMARY.finditer(log_text):
        seen = True
        passed, failed, ignored = (int(match.group(index)) for index in (2, 3, 4))
        totals["passed"] += passed
        totals["failed"] += failed
        totals["ignored"] += ignored
        totals["executed"] += passed + failed
        totals["selected"] += passed + failed + ignored
        totals["filtered_out"] += int(match.group(6) or 0)
    return totals if seen else None


def count_failures(counts: dict[str, int] | None) -> list[str]:
    """Reasons the engine counts alone forbid a pass."""
    if counts is None:
        return ["the engine reported no test counts"]
    reasons: list[str] = []
    if counts["failed"]:
        reasons.append(f"{counts['failed']} test(s) failed")
    if counts["executed"] == 0:
        reasons.append(
            f"no test was executed; {counts['ignored']} selected ignored"
            if counts["ignored"]
            else "no test was selected and executed"
        )
    return reasons


def log_text(ctx: object) -> str:
    """Concatenate every log the run already recorded."""
    parts: list[str] = []
    for relative in getattr(ctx, "logs", []):
        path = Path(relative)
        if not path.is_absolute():
            path = REPO_ROOT / path
        try:
            parts.append(path.read_text(errors="replace"))
        except OSError:
            continue
    return "\n".join(parts)


def repo_revisions() -> dict[str, str]:
    """Best-effort revisions of the repos a named run may involve.

    Never fatal: a missing checkout or git reports ``unavailable`` instead of
    turning a run into a failure.
    """
    repos = {
        "krasnokamen": REPO_ROOT,
        "krasnokamen-default-plugins": sibling_root("plugins"),
        "krasnokamen-loader": sibling_root("loader"),
    }
    revisions: dict[str, str] = {}
    for name, path in repos.items():
        try:
            completed = subprocess.run(
                ["git", "-C", str(path), "rev-parse", "HEAD"],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            revision = completed.stdout.strip()
            revisions[name] = revision if completed.returncode == 0 and revision else "unavailable"
        except (OSError, subprocess.SubprocessError):
            revisions[name] = "unavailable"
    return revisions


def describe(scenario: Scenario) -> str:
    """Resolved, side-effect-free description for ``explain``."""
    lines = [
        f"scenario: {scenario.id}",
        f"summary: {scenario.summary}",
        f"owner: {scenario.owner}",
        f"evidence: {scenario.evidence}",
        f"profile: {scenario.profile}",
    ]
    if scenario.selector:
        lines.append("selector: " + ("cargo test " if scenario.tests else "") + " ".join(scenario.selector))
    if scenario.scenario_id:
        lines.append(f"scenario id: {scenario.scenario_id} (bound for this run)")
    if scenario.manifest:
        lines.append(f"manifest: {scenario.manifest} (bound for this run)")
    if scenario.seed:
        lines.append(f"seed: {scenario.seed}")
    if scenario.fixture:
        lines.append(f"fixture: {scenario.fixture}")
    if scenario.tests:
        lines.append("required tests:")
        lines.extend(f"  {name}" for name in scenario.tests)
    if scenario.requires:
        lines.append(
            "declared prerequisites (enforced by the owning profile/backend, not here): "
            + ", ".join(scenario.requires)
        )
    if scenario.sources:
        lines.append("sources:")
        lines.extend(f"  {path}" for path in scenario.sources)
    lines.append(f"proves: {scenario.proves}")
    lines.append(f"does not prove: {scenario.limits}")
    lines.append("receipt: .analysis/validation/<stamp>-<profile>-<id>/result.json (status from the profile)")
    return "\n".join(lines)
