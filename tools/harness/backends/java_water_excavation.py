"""Default natural-water course. Stock witnesses geometry, not the new reach or rate."""
from __future__ import annotations

from . import java_water_channel as channel

SCENARIO = "java-water-excavation"
REACH_ASSERTION = "java_water_default_feed_reaches_wide_bends_drop_and_drain"
DRAIN_ASSERTION = "java_water_cutting_intake_drains_lower_course"
WIRE_ASSERTION = "java_water_excavation_live_delivery_and_rejoin_match_authority"

AIR, SOURCE, SAND, STONE = channel.AIR, channel.SOURCE, channel.SAND, channel.STONE
HEAD = (172, 144, 169)
INTAKE = (173, 144, 169)
INTAKE_FLOOR = (173, 143, 169)
SHOVEL, OPEN = channel.SHOVEL, channel.OPEN
CLOSE = (173.5, 145, 168.5, 0, 69)
VIEW = (177.5, 160, 165.5, -16, 63)

UPPER = tuple((x, 144, z) for x in range(174, 180) for z in range(168, 171))
FIRST_BEND = (176, 144, 171)
DROP = tuple((176, y, 172) for y in (144, 143, 142))
LOWER_LEG = tuple((176, 142, z) for z in range(173, 176))
LOWER_BOWL = tuple((x, 142, z) for x in range(176, 185) for z in range(176, 179))
THROAT = tuple((185, y, 177) for y in (142, 141, 140))
TAIL = tuple((x, 140, 177) for x in range(186, 189))
COURSE = (HEAD, INTAKE, *UPPER, FIRST_BEND, *DROP, *LOWER_LEG, *LOWER_BOWL, *THROAT, *TAIL)
POCKETS = ((181, 144, 170), (174, 142, 174), (180, 142, 174), (187, 140, 179))
CELLS = COURSE + POCKETS
SUPPORT = (
    INTAKE_FLOOR, (173, 144, 168), (173, 144, 170), (180, 144, 170), (175, 144, 171), (177, 144, 171),
    (176, 143, 171), (176, 141, 172), (176, 141, 175), (176, 141, 176), (180, 141, 177),
    (184, 141, 177), (185, 139, 177), (186, 139, 177), (188, 139, 177), (189, 140, 177))
STATIONS = {
    "west_chunk": (175, 144, 169), "east_chunk": (176, 144, 169),
    "bench_north": (176, 144, 168), "bench_south": (176, 144, 170), "first_bend": FIRST_BEND,
    "drop_foot": DROP[-1], "downhill_run": (176, 142, 175), "second_bend": (177, 142, 176),
    "bowl_inlet_side": (181, 142, 177), "drain_throat": THROAT[-1], "drain_outlet": TAIL[0],
}
DRAINS = tuple(STATIONS[name] for name in ("drop_foot", "downhill_run", "second_bend", "bowl_inlet_side",
                                           "drain_throat", "drain_outlet"))
# A finite observation window, not a rate/reach contract. Last two readings
# are separate checkpoints; no demand that every cell in the bowl be wet.
TICKS = (0, 1, 5, 10, 20, 40, 70, 100, 130, 160, 190, 220, 250)
FEED = tuple(f"fed-{t}" for t in TICKS)
CUT = tuple(f"cut-{t}" for t in TICKS)


class Excavation(channel.Arena):
    load_probes = (INTAKE, STATIONS["east_chunk"], TAIL[-1])

    def scan(self, positions):
        # Take two small boxes rather than asking Java to serialize the solid
        # volume between the sampled water layers. Both are read while frozen.
        upper = tuple(p for p in positions if p[1] >= 143)
        lower = tuple(p for p in positions if p[1] < 143)
        return {**(super().scan(upper) if upper else {}), **(super().scan(lower) if lower else {})}

    def run(self, scenario):
        self.setup(scenario, VIEW, slot=1)
        clock = self.clock()
        setup = self.snapshot("excavation-support", SUPPORT, clock)
        channel._require(setup["server"] == {channel._coord(p): STONE for p in SUPPORT},
                         "excavation floor, walls or drain support not built")
        self.snapshot("sealed", CELLS, clock, picture=VIEW)
        self.move("sand_intake_target", OPEN, hand=(1, SHOVEL, 1), hit=INTAKE)
        action = self.click("open", 1, 1)
        self.snapshot(FEED[0], CELLS, clock, age=0)
        clock = self.timeline("fed", clock, TICKS[1:], CELLS)
        self.end_action(action)
        self.move("excavation_fed_view", VIEW)
        self.snapshot("fed-view", CELLS, clock, picture=VIEW)
        self.rejoin("fed-rejoin", VIEW, CELLS, clock)

        self.p.call("minecraft_set_hotbar_slot", {"slot": 2})
        self.move("cut_intake_target", CLOSE, hand=(2, STONE, 2), hit=INTAKE_FLOOR)
        action = self.click("close", 2, 3)
        self.snapshot(CUT[0], CELLS, clock, age=0)
        clock = self.timeline("cut", clock, TICKS[1:], CELLS)
        self.end_action(action)
        self.move("excavation_cut_view", VIEW)
        self.snapshot("cut-view", CELLS, clock, picture=VIEW)
        self.rejoin("cut-rejoin", VIEW, CELLS, clock)


def _wet(state):
    return channel._level(state) is not None


def _course(samples):
    def state(label, pos):
        return samples[label]["server"][channel._coord(pos)]

    previous = samples["sealed"]["server"]
    dry_start = previous[channel._coord(HEAD)] == SOURCE and previous[channel._coord(INTAKE)] == SAND and all(
        previous[channel._coord(p)] == AIR for p in CELLS if p not in (HEAD, INTAKE))
    rows = {}
    for name, pos in STATIONS.items():
        feed = [state(label, pos) for label in FEED]
        cut = [state(label, pos) for label in CUT]
        first = next((TICKS[i] for i, value in enumerate(feed) if _wet(value)), None)
        last = next((TICKS[i] for i in range(len(cut)-1, -1, -1) if _wet(cut[i])), None)
        dry = next((TICKS[i] for i in range(len(cut)) if all(v == AIR for v in cut[i:])), None)
        rows[name] = {"pos": pos, "first_fed_wet_sample": first, "last_cut_wet_sample": last,
                      "dry_suffix_from_sample": dry, "fed": dict(zip(TICKS, feed)), "cut": dict(zip(TICKS, cut)),
                      "just_before_cut": state("fed-rejoin", pos)}
    guards = {channel._coord(p): [label for label in (*FEED, "fed-rejoin", *CUT, "cut-rejoin")
                                 if state(label, p) != AIR] for p in POCKETS}
    dry_tail = [p for p in CELLS if p not in (HEAD, INTAKE) and
                all(state(label, p) == AIR for label in (*CUT[-2:], "cut-rejoin"))]
    return {"starts_closed_and_dry": dry_start, "removed_intake": state(FEED[0], INTAKE) == AIR,
            "guards": {p: labels for p, labels in guards.items() if labels}, "stations": rows,
            "head_retained": all(_wet(state(label, HEAD)) for label in (*FEED, *CUT, "cut-rejoin")),
            "cut_retained": all(state(label, INTAKE) == STONE for label in (*CUT, "cut-rejoin")),
            "dry_end_cells": dry_tail,
            "same_on_rejoin": all(samples[f"{phase}-view"]["server"] == samples[f"{phase}-rejoin"]["server"]
                                  for phase in ("fed", "cut"))}


def _reach(course):
    # Wet at both late reads with a sustained upstream feed. This asks for a
    # path and wet bench width, not any particular level or a full bowl.
    return (course["starts_closed_and_dry"] and course["removed_intake"] and course["head_retained"]
            and not course["guards"] and all(all(_wet(row["fed"][t]) for t in TICKS[-2:])
                                            for row in course["stations"].values()))


def _drains(course):
    # A creek that never wet the lower route cannot pass by starting dry.
    rows = [row for row in course["stations"].values() if row["pos"] in DRAINS]
    return (course["cut_retained"] and course["head_retained"] and course["same_on_rejoin"] and
            all(_wet(row["just_before_cut"]) and row["pos"] in course["dry_end_cells"]
                for row in rows))


def _compare(stock, candidate):
    courses = {name: _course(arm["samples"]) for name, arm in (("stock", stock), ("solaris", candidate))}
    actions = {name: {"open": channel._action_ok(arm["actions"], arm["events"], "open", 1,
                                                (SHOVEL, 1), (SHOVEL, 1), target=INTAKE),
                      "close": channel._action_ok(arm["actions"], arm["events"], "close", 2,
                                                 (STONE, 2), (STONE, 1), target=INTAKE_FLOOR)}
               for name, arm in (("stock", stock), ("solaris", candidate))}
    args = (CELLS, (("sealed", *FEED, "fed-view"), ("fed-rejoin", *CUT, "cut-view")),
            (("fed-view", "fed-rejoin"), ("cut-view", "cut-rejoin")))
    transport = {name: channel._transport(arm, *args) for name, arm in (("stock", stock), ("solaris", candidate))}
    reference = courses["stock"]
    fed, cut = stock["samples"]["fed-view"]["server"], stock["samples"]["cut-view"]["server"]
    stock_spread = [p for p in COURSE if p not in (HEAD, INTAKE) and _wet(fed[channel._coord(p)])]
    channel._require(reference["starts_closed_and_dry"] and reference["removed_intake"] and
                     reference["cut_retained"] and reference["head_retained"] and reference["same_on_rejoin"] and
                     not reference["guards"] and stock_spread and any(cut[channel._coord(p)] == AIR for p in stock_spread) and
                     all(actions["stock"].values()) and not transport["stock"],
                     f"stock did not exercise ordinary contained feed and drainage in this geometry: {actions['stock']}, {transport['stock']}")
    core = courses["solaris"]
    return {"courses": courses, "physical_actions": actions, "wire_or_client_diffs": transport,
            "checks": {REACH_ASSERTION: actions["solaris"]["open"] and _reach(core),
                       DRAIN_ASSERTION: actions["solaris"]["close"] and _drains(core),
                       WIRE_ASSERTION: not transport["solaris"]}}


def run(ctx, scenario):
    return channel.run_pair(ctx, scenario, SCENARIO, Excavation, CELLS + SUPPORT, _compare, {
        "mechanism": "Default ordinary Overworld water, stone/sand fixture; physically mine and replace the sole intake.",
        "geometry": "Wide upper cut crosses x=175/176, turns south, drops two blocks, turns east and feeds a lower drain.",
        "differential": "Stock proves the same dry fixture, ordinary input, contained initial spread, and recession when cut."
                        " Its sampled rates, levels, extent and currents are not Solaris targets.",
        "clock_scope": "Exact sampled per-cell block levels and Java fluid amounts. First/last wet samples are not exact"
                       " transition ticks between samples.",
        "drain_scope": "Assert water reached the specified lower stations before cutoff and that they dry at two late samples"
                       " and after rejoin. Not whole-bowl fill, full-world no-leak, or indefinite retention.",
    })
