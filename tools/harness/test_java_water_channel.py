"""False-green controls for the Java water differential and the default excavation gate."""
import unittest

from tools.harness import wire
from tools.harness.backends import java_water_channel as channel, java_water_excavation as excavation


class StrictWaterEvidenceTests(unittest.TestCase):
    def test_equal_wet_count_does_not_hide_shifted_front_or_wrong_level(self):
        stock = {"175 144 169": "minecraft:water[level=3]", "176 144 169": "minecraft:water[level=4]",
                 "177 144 169": channel.AIR}
        core = {"175 144 169": "minecraft:water[level=5]", "176 144 169": channel.AIR,
                "177 144 169": "minecraft:water[level=4]"}
        a, b = ({"samples": {"feed-20": {"age": 20, "server": cells}}} for cells in (stock, core))
        self.assertEqual(channel._series_diff(a, b, ("feed-20",)), {"feed-20": {
            "175 144 169": [stock["175 144 169"], core["175 144 169"]],
            "176 144 169": [stock["176 144 169"], channel.AIR],
            "177 144 169": [channel.AIR, core["177 144 169"]],
        }})

    def test_real_state_change_needs_same_cell_delta_on_same_connection(self):
        seam, adjacent = "176 144 169", "175 144 169"
        state = "minecraft:water[level=4]"
        before = {"server": {seam: channel.AIR}, "mark": 4, "conn": 0}
        after = {"server": {seam: state}, "mark": 8, "conn": 0}
        events = [{"conn": 0, "index": 4, "packet": "level_chunk_with_light", "cells": {seam: state}},
                  {"conn": 0, "index": 5, "packet": "block_update", "applied": {adjacent: state}},
                  {"conn": 1, "index": 6, "packet": "section_blocks_update", "applied": {seam: state}},
                  {"conn": 0, "index": 8, "packet": "block_update", "applied": {seam: state}}]
        self.assertEqual(channel._changes_published(before, after, events), {seam: state})
        events.insert(3, {"conn": 0, "index": 7, "packet": "section_blocks_update", "applied": {seam: state}})
        self.assertEqual(channel._changes_published(before, after, events), {})

    def test_rejoin_does_not_let_a_delta_erase_a_stale_first_chunk(self):
        seam = "176 144 169"
        chunk = (11, 10)
        before = {"conn": 0}
        after = {"conn": 1, "mark": 5, "server": {seam: channel.SOURCE}}
        events = [{"conn": 0, "index": 0, "packet": "level_chunk_with_light", "chunk": chunk,
                   "cells": {seam: channel.SOURCE}},
                  {"conn": 1, "index": 2, "packet": "level_chunk_with_light", "chunk": chunk,
                   "cells": {seam: channel.AIR}},
                  {"conn": 1, "index": 3, "packet": "block_update", "applied": {seam: channel.SOURCE}}]
        self.assertEqual(channel._rejoin_missing(before, after, events, {chunk: (seam,)}), [seam])
        events[1]["cells"][seam] = channel.SOURCE
        self.assertEqual(channel._rejoin_missing(before, after, events, {chunk: (seam,)}), [])

    def test_one_bucket_click_allows_solid_then_fluid_ray_but_not_second_use(self):
        hit = wire.pack_block_position((170, 143, 168)).hex()
        solid = {"conn": 0, "index": 0, "packet": "use_item_on", "hand": 0, "hit": hit,
                 "face": 1, "sequence": 3}
        fluid = {"conn": 0, "index": 1, "packet": "use_item", "hand": 0, "sequence": 4,
                 "yaw": 0, "pitch": 59}
        ack = {"conn": 0, "index": 2, "packet": "block_changed_ack", "sequence": 4}
        self.assertTrue(channel._one_action([solid, fluid, ack], 0, 5, 0, "scoop", solid_hit=hit))
        self.assertFalse(channel._one_action([solid, fluid, ack | {"sequence": 3}], 0, 5, 0, "scoop", solid_hit=hit))
        self.assertFalse(channel._one_action([solid, fluid, ack, fluid | {"index": 3, "sequence": 5}],
                                             0, 5, 0, "scoop", solid_hit=hit))

    def test_java_fluid_amount_is_checked_even_if_block_id_and_level_match(self):
        state = "minecraft:water[level=4]"
        row = {"state": state, "fluid": {"fluid_id": "minecraft:flowing_water", "empty": False,
                                         "amount": 4, "source": False}}
        self.assertTrue(channel._client_matches(row, state))
        self.assertFalse(channel._client_matches(row | {"fluid": row["fluid"] | {"amount": 8, "source": True}}, state))

    def test_stripe_after_stabilization_is_detected_even_when_rejoin_repairs_it(self):
        wet = {"hole": 1, "west_edge": 0, "east_edge": -1}
        stock = {"bucket-before": wet, "bucket-after": wet | {"hole": -58},
                 "bucket-settled": wet | {"east_edge": 2}, "bucket-rejoin": wet}
        candidate = stock | {"bucket-settled": wet | {"east_edge": -34}}
        self.assertTrue(channel._surface(stock, candidate)["observable"])
        report = channel._surface(stock, candidate)
        self.assertFalse(report["matches"])
        self.assertGreater(report["excess"]["bucket-settled"]["east_edge"], report["tolerance"])
        self.assertEqual(report["excess"]["bucket-rejoin"]["east_edge"], 0)

    def test_animated_stock_water_without_visible_hole_is_not_a_visual_oracle(self):
        before = {"hole": 1, "west_edge": 1, "east_edge": -1}
        frames = {"bucket-before": before, "bucket-after": before | {"hole": -3},
                  "bucket-settled": before | {"west_edge": -2}, "bucket-rejoin": before | {"east_edge": 2}}
        self.assertFalse(channel._surface(frames, frames)["observable"])


class DefaultWaterEvidenceTests(unittest.TestCase):
    def course(self):
        air, wet, source = channel.AIR, "minecraft:water[level=2]", channel.SOURCE
        positions = tuple(map(channel._coord, excavation.CELLS))
        head, intake = map(channel._coord, (excavation.HEAD, excavation.INTAKE))
        initial = dict.fromkeys(positions, air) | {head: source, intake: channel.SAND}
        # Only an asserted route wets; the many other cells need not fill.
        path = dict.fromkeys(map(channel._coord, excavation.STATIONS.values()), wet)
        fed = initial | {intake: air} | path
        cut = fed | {intake: channel.STONE}
        dry = initial | {intake: channel.STONE}
        samples = {label: {"server": (fed if t >= 20 else initial | {intake: air})}
                   for label, t in zip(excavation.FEED, excavation.TICKS)}
        samples.update({label: {"server": (dry if t >= 70 else cut)}
                        for label, t in zip(excavation.CUT, excavation.TICKS)})
        samples.update({"sealed": {"server": initial}, "fed-view": {"server": fed}, "fed-rejoin": {"server": fed},
                        "cut-view": {"server": dry}, "cut-rejoin": {"server": dry}})
        return samples

    def test_wetting_the_wrong_cells_does_not_prove_second_bend_or_outlet(self):
        samples = self.course()
        self.assertTrue(excavation._reach(excavation._course(samples)))
        bend = channel._coord(excavation.STATIONS["second_bend"])
        outlet = channel._coord(excavation.STATIONS["drain_outlet"])
        for label in excavation.FEED[-2:]:
            cells = samples[label]["server"]
            samples[label]["server"] = cells | {bend: channel.AIR, outlet: channel.AIR,
                                                "184 142 178": cells[bend], "188 140 177": cells[outlet]}
        self.assertFalse(excavation._reach(excavation._course(samples)))

    def test_dry_outlet_without_prior_flow_is_not_a_drain_proof(self):
        samples = self.course()
        self.assertTrue(excavation._drains(excavation._course(samples)))
        outlet = channel._coord(excavation.STATIONS["drain_outlet"])
        for label in (*excavation.FEED, "fed-view", "fed-rejoin", excavation.CUT[0]):
            samples[label]["server"] = samples[label]["server"] | {outlet: channel.AIR}
        self.assertFalse(excavation._drains(excavation._course(samples)))

    def test_outlet_that_refills_on_rejoin_is_not_drained(self):
        samples = self.course()
        outlet = channel._coord(excavation.STATIONS["drain_outlet"])
        samples["cut-rejoin"]["server"] = samples["cut-rejoin"]["server"] | {outlet: "minecraft:water[level=3]"}
        course = excavation._course(samples)
        self.assertFalse(excavation._drains(course))
        self.assertNotIn(excavation.STATIONS["drain_outlet"], course["dry_end_cells"])

    def test_water_beyond_wall_is_evidence_even_when_the_route_reaches_both_drains(self):
        samples = self.course()
        guard = channel._coord(excavation.POCKETS[-1])
        term = excavation.FEED[-1]
        samples[term]["server"] = samples[term]["server"] | {guard: "minecraft:water[level=6]"}
        course = excavation._course(samples)
        self.assertEqual(course["guards"], {guard: [term]})
        self.assertFalse(excavation._reach(course))
