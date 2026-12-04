"""Unit contracts for public profile receipts; no server launch."""
import argparse
import asyncio
import os
import shlex
import signal
import subprocess
import sys
import unittest
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
from unittest.mock import AsyncMock, patch

from tools.coreperf import profiles


class ProfilesTests(unittest.TestCase):
    def test_pen_clearance_gate_reads_the_summon_cells_it_will_check(self):
        recipe = {"regions": [{"commands": [
            "fill 0 63 0 3 63 3 minecraft:grass_block",
            "summon minecraft:chicken 10.5 64 20.5 {CustomName:'x',PersistenceRequired:1b}",
            "summon minecraft:cow 1.5 64 1.5 {}",
        ]}]}
        # feet cell and head cell of every summon, deduplicated, in recipe order
        self.assertEqual(profiles.cohort_cells(recipe),
                         [(10, 64, 20), (10, 65, 20), (1, 64, 1), (1, 65, 1)])

    def test_pen_clearance_gate_refuses_a_summon_cell_that_is_not_air(self):
        """Negative control: the gate fails a world where an animal stands in a block.

        The prober is faked here (no world, no server launch); the real-world control is
        receipts/Perf1M/evidence/intact-check: 90 of 250,000 cells were sand at y=64 in
        the preparation that lost a chicken to suffocation.
        """
        recipe = {"regions": [{"commands": [
            "summon minecraft:chicken 10.5 64 20.5 {CustomName:'x',PersistenceRequired:1b}"]}]}
        prober = """#!/bin/sh
out=""
blocks=""
while [ $# -gt 0 ]; do
  case "$1" in
    --receipt) out=$2; shift 2 ;;
    --block) blocks="$blocks $2"; shift 2 ;;
    *) shift ;;
  esac
done
if [ "$FAKE_PROBE" = "blocked" ]; then
  printf '%s' '{"status":"PASS","blocks":[{"x":10,"y":64,"z":20,"block":"minecraft:sand"}]}' > "$out"
  exit 0
fi
{ printf '%s' '{"status":"PASS","blocks":['; first=1
  for cell in $blocks; do
    x=${cell%%,*}; rest=${cell#*,}; y=${rest%%,*}; z=${rest#*,}
    [ $first -eq 1 ] || printf ','
    first=0
    printf '{"x":%s,"y":%s,"z":%s,"block":"minecraft:air"}' "$x" "$y" "$z"
  done
  printf ']}'; } > "$out"
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fake = root / "fake-native-prober"
            fake.write_text(prober)
            fake.chmod(0o755)
            args = argparse.Namespace(server_bin=fake)
            world = root / "world"
            world.mkdir()
            with patch.dict("os.environ", {"FAKE_PROBE": "blocked"}):
                with self.assertRaises(profiles.load.ClassifiedFailure) as refused:
                    profiles.verify_pen_clearance(
                        args, world, root / "server.toml", root / "receipts", recipe)
            self.assertIn("not air", str(refused.exception))
            with patch.dict("os.environ", {"FAKE_PROBE": "clear"}):
                passed = profiles.verify_pen_clearance(
                    args, world, root / "server.toml", root / "receipts", recipe)
            self.assertEqual(passed, {"cells": 2, "blocked": []})

    def test_items_layout_is_stationary_deterministic_and_inside_tracking_range(self):
        for items in (0, 1, 7, 10000, 30000, profiles.ITEMS_MAX):
            recipe = profiles.items_fixture(items)
            self.assertEqual(recipe, profiles.items_fixture(items))
            commands = [c for r in recipe["regions"] for c in r["commands"]]
            summons = [c for c in commands if c.startswith("summon minecraft:item ")]
            self.assertEqual(len(summons), items)
            self.assertEqual(recipe["items"]["requested"], items)
            self.assertEqual(sum(recipe["items"][k] for k in ("ground", "water", "pile_full", "pile_mixed")), items)
            self.assertEqual(recipe["expected"], {})
            self.assertEqual(recipe["observer_anchors"], [[0, 0]])
            for command in summons:
                x, y, z = (float(v) for v in command.split()[2:5])
                self.assertLessEqual(max(abs(x), abs(z)), profiles.ITEMS_RANGE)
                self.assertGreater(y, profiles.ITEMS_FLOOR_Y)
            self.assertFalse(any(c.startswith("summon") for c in recipe["regions"][0]["commands"]))
            # Loot dropped by the rules' kills would inflate the saved item count: cleared first.
            self.assertEqual(recipe["regions"][1]["commands"][0], "kill @e[type=minecraft:item]")
        with self.assertRaisesRegex(ValueError, "items must be within"):
            profiles.items_fixture(profiles.ITEMS_MAX + 1)

    def test_items_never_share_kind_with_an_overlapping_neighbour(self):
        # Merging would shrink the population; positions closer than .75 on x (and same z) must differ in kind.
        recipe = profiles.items_fixture(3000)
        rows = {}
        for command in recipe["regions"][1]["commands"][1:]:
            parts = command.split()  # summon minecraft:item X Y Z {Item:{id:'..',count:N}}
            rows.setdefault((float(parts[3]), float(parts[4])), []).append((float(parts[2]), parts[5]))
        for items in rows.values():
            ordered = sorted(items)
            for (xa, ka), (xb, kb) in zip(ordered, ordered[1:]):
                if xb - xa < .75 and xb != xa:
                    self.assertNotEqual(ka, kb)

    def test_observer_deck_covers_the_whole_platform_above_the_items(self):
        # The bots land on the highest surface with the longest runway: a deck over every quadrant keeps
        # them above the item pickup box (window d: without it they vacuumed 18.5% of N10k).
        recipe = profiles.items_fixture(10000)
        floor = profiles.ITEMS_FLOOR_Y
        deck = [c.split() for c in recipe["regions"][0]["commands"]
                if c.startswith("fill ") and c.split()[2] == str(floor + 8) and c.split()[5] == str(floor + 8)
                and c.endswith("minecraft:stone")]
        self.assertEqual(sorted((int(c[1]), int(c[4]), int(c[3]), int(c[6])) for c in deck),
                         [(-90, -1, -90, -1), (-90, -1, 0, 90), (0, 90, -90, -1), (0, 90, 0, 90)])
        for command in recipe["regions"][1]["commands"][1:]:
            self.assertLess(float(command.split()[3]), floor + 8 - 1)

    def test_platform_items_are_checked_against_the_saved_snapshot(self):
        recipe = profiles.items_fixture(100)
        def item(y):
            return {"final_position": [1.0, y, 2.0]}
        snapshot = {"entities": {"minecraft:item": {"active": 103, "samples": [item(200.1)] * 100 + [item(48.5)] * 3}}}
        self.assertEqual(profiles.items_census(recipe, snapshot), {"platform": 100, "off_platform": 3})
        short = {"entities": {"minecraft:item": {"active": 102, "samples": [item(200.1)] * 99 + [item(48.5)] * 3}}}
        with self.assertRaisesRegex(ValueError, "holds 99 item entities on the platform"):
            profiles.items_census(recipe, short)
        self.assertEqual(profiles.items_census(profiles.items_fixture(0), {"entities": {}}),
                         {"platform": 0, "off_platform": 0})

    def test_half_open_window_tps_and_server_only_memory(self):
        samples = [{"wall_start_unix_ns": at, "wall_us": wall} for at, wall in
                   ((999, 999999), (1000, 1000), (2000, 2000), (3000, 3000), (4000, 999999))]
        processes = [{"captured_unix_ns": at, "processes": {
            "server": {"rss_bytes": rss, "peak_rss_bytes": 100},
            "bots": {"rss_bytes": 1000, "peak_rss_bytes": 2000}},
            "stats": {"entities": {"total": 3}, "chunks": {"loaded_total": 4}}}
            for at, rss in ((999, 999999), (1000, 10), (2000, 20), (3000, 30), (4000, 999999))]
        result = profiles.summarize(samples, processes, 1000, 4000)
        self.assertEqual(result["ticks"], 3)
        self.assertEqual(result["tps"], 1000000)
        self.assertEqual(result["mspt"], {"p50": 2, "p95": 3, "p99": 3, "max": 3})
        self.assertEqual(result["rss"]["server"]["steady_median_bytes"], 20)
        self.assertEqual(result["rss"]["server"]["peak_lifetime_bytes"], 100)
        self.assertIsNone(result["chunk_generation_per_second"])
        with self.assertRaises(ValueError):
            profiles.summarize([], processes, 1000, 4000)

    def test_missing_reset_overrun_and_noncontiguous_ticks_fail(self):
        initial = {"schema_version": 1, "instance_started_unix_ns": 1, "source_skipped_ticks_total": 0}
        metric = dict(initial, samples=[{"tick": 11, "wall_start_unix_ns": 100, "wall_us": 20}])
        self.assertEqual(profiles.validate_metrics(metric, initial, 10), 11)
        for changes in ({"overrun": True}, {"instance_started_unix_ns": 2},
                        {"source_skipped_ticks_total": 1}, {"schema_version": 2},
                        {"samples": [{"tick": 12, "wall_start_unix_ns": 100, "wall_us": 20}]},
                        {"samples": [{"tick": 11, "wall_start_unix_ns": 100, "wall_us": -1}]}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                profiles.validate_metrics(dict(metric, **changes), initial, 10)

    def test_prepared_recipe_and_population_and_saved_identities_are_required(self):
        recipe = {"expected": {"minecraft:cow": 1}, "variant": "example"}
        cohort = {"counts": {"minecraft:cow": 1},
                  "identities": {"uuid": {"kind": "minecraft:cow"}}}
        prepared = {"recipe_sha256": profiles.load.digest(recipe), "cohort": cohort}
        profiles.validate_prepared(recipe, prepared)
        for bad in (
            dict(prepared, recipe_sha256="wrong"),
            dict(prepared, cohort={"counts": cohort["counts"], "identities": {}}),
            dict(prepared, cohort={"counts": {"minecraft:cow": 2}, "identities": cohort["identities"]}),
            dict(prepared, cohort={"counts": cohort["counts"]}),
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                profiles.validate_prepared(recipe, bad)
        with self.assertRaises(ValueError):
            profiles.validate_cohort(cohort, {"counts": cohort["counts"],
                                     "identities": {"other": {"kind": "minecraft:cow"}}},
                                     recipe["expected"])

    def test_remote_host_accepts_relocated_pin_and_checks_manifest_and_hash(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            store = root / "absent-owner-host" / "pins"
            pin = root / "remote-artifacts" / "pin"
            pin.mkdir(parents=True)
            binary = pin / "krasnokamen"
            binary.write_bytes(b"server")
            manifest = {"repo": "core", "kind": "server",
                        "binary": str(store / "original-pin" / binary.name),
                        "head": "abc", "diff_sha256": "def", "command": "cargo build --release",
                        "target": "test-target", "binary_sha256": profiles.load.scale.binary_sha256(binary)}
            receipt = pin / "manifest.json"
            receipt.write_text(json.dumps(manifest))
            with patch.object(profiles, "PIN_ROOT", store):
                try:
                    accepted = profiles.pinned_binary(binary, "server")
                except ValueError as error:
                    self.fail(f"valid relocated release pin was rejected: {error}")
                self.assertEqual(accepted, manifest)
                with self.assertRaises(ValueError):
                    profiles.pinned_binary(binary, "bots")
                for path in (str(store / "original-pin" / "other-binary"), None):
                    with self.subTest(path=path):
                        receipt.write_text(json.dumps(dict(manifest, binary=path)))
                        with self.assertRaises(ValueError):
                            profiles.pinned_binary(binary, "server")
                receipt.write_text(json.dumps(manifest))
                binary.write_bytes(b"other")
                with self.assertRaises(ValueError):
                    profiles.pinned_binary(binary, "server")

    def test_incremental_pin_is_refused_but_pre_field_and_full_pins_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            store = root / "absent-owner-host" / "pins"
            pin = root / "remote-artifacts" / "pin"
            pin.mkdir(parents=True)
            binary = pin / "krasnokamen"
            binary.write_bytes(b"server")
            manifest = {"repo": "core", "kind": "server", "binary": str(binary),
                        "head": "abc", "diff_sha256": "def", "command": "cargo build --release",
                        "target": "test-target", "binary_sha256": profiles.load.scale.binary_sha256(binary)}
            receipt = pin / "manifest.json"
            with patch.object(profiles, "PIN_ROOT", store):
                for recorded, accepted in ((None, True), (False, True), (True, False)):
                    with self.subTest(incremental=recorded):
                        receipt.write_text(json.dumps(manifest if recorded is None else dict(manifest, incremental=recorded)))
                        if accepted:
                            profiles.pinned_binary(binary, "server")
                        else:
                            with self.assertRaisesRegex(ValueError, "incremental"):
                                profiles.pinned_binary(binary, "server")

    def test_capacity_ladder_refuses_incremental_or_mismatched_pins_before_any_rung(self):
        import asyncio
        from tools.coreperf import capacity_ladder
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            store = root / "absent-owner-host" / "pins"
            def pin(kind, name, *, head="abc", **extra):
                folder = root / kind
                folder.mkdir()
                binary = folder / name
                binary.write_bytes(kind.encode())
                binary.chmod(0o755)
                (folder / "manifest.json").write_text(json.dumps(
                    {"repo": "core", "kind": kind, "binary": str(binary), "head": head, "diff_sha256": "def",
                     "command": "cargo build --release", "target": "t",
                     "binary_sha256": profiles.load.scale.binary_sha256(binary), **extra}))
                return binary
            server = pin("server", "krasnokamen")
            bots = pin("bots", "player-scale-bots")
            args = argparse.Namespace(out=root / "out", server_bin=server, bots_bin=bots)
            with patch.object(profiles, "PIN_ROOT", store), patch.object(capacity_ladder, "rung") as rung:
                (server.parent / "manifest.json").write_text(json.dumps(
                    dict(json.loads((server.parent / "manifest.json").read_text()), incremental=True)))
                args.out = root / "out1"
                with self.assertRaisesRegex(SystemExit, "incremental"):
                    asyncio.run(capacity_ladder.main_async(args))
                (server.parent / "manifest.json").write_text(json.dumps(
                    dict(json.loads((server.parent / "manifest.json").read_text()), incremental=False, head="other")))
                args.out = root / "out2"
                with self.assertRaisesRegex(SystemExit, "different source trees"):
                    asyncio.run(capacity_ladder.main_async(args))
                rung.assert_not_called()

    def test_unpinned_binary_without_manifest_passes_the_soft_check(self):
        with tempfile.TemporaryDirectory() as directory:
            binary = Path(directory) / "krasnokamen"
            binary.write_bytes(b"x")
            profiles.load.scale.refuse_incremental_pin(binary, "server")
            (Path(directory) / "manifest.json").write_text(json.dumps({"incremental": True}))
            with self.assertRaisesRegex(ValueError, "incremental"):
                profiles.load.scale.refuse_incremental_pin(binary, "server")

    def test_owner_host_requires_pin_store_and_exact_manifest_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            store = root / "owner-host" / "pins"
            runner = store.parent / "solaris" / "tools" / "dev" / "mem-run.sh"
            runner.parent.mkdir(parents=True)
            runner.touch()
            pin = store / "pin"
            pin.mkdir(parents=True)
            binary = pin / "krasnokamen"
            binary.write_bytes(b"server")
            manifest = {"repo": "core", "kind": "server", "binary": str(binary),
                        "head": "abc", "diff_sha256": "def", "command": "cargo build --release",
                        "target": "test-target", "binary_sha256": profiles.load.scale.binary_sha256(binary)}
            receipt = pin / "manifest.json"
            receipt.write_text(json.dumps(manifest))
            with patch.object(profiles, "PIN_ROOT", store):
                self.assertEqual(profiles.pinned_binary(binary, "server"), manifest)
                receipt.write_text(json.dumps(dict(manifest, binary=str(store / "other-pin" / binary.name))))
                with self.assertRaises(ValueError):
                    profiles.pinned_binary(binary, "server")
                outside = root / "outside-pin" / binary.name
                outside.parent.mkdir()
                outside.write_bytes(b"server")
                outside.with_name("manifest.json").write_text(json.dumps(dict(manifest, binary=str(outside))))
                with self.assertRaisesRegex(ValueError, "not in the pin-release store"):
                    profiles.pinned_binary(outside, "server")

    def test_missing_source_samples_fail(self):
        initial = {"schema_version": 1, "instance_started_unix_ns": 1,
                   "source_skipped_ticks_total": 0}
        with self.assertRaisesRegex(ValueError, "samples missing"):
            profiles.validate_metrics(initial, initial, 0)

    def test_scale_view_distance_is_a_measurement_control_on_one_fixture(self):
        """View distance changes what observers see, never who is observed.

        Residents are admitted by observer proximity, so this control must leave the
        observer count (one per pen) and the cohort untouched — otherwise pens go dormant
        and the admission invariant fails before any measurement starts.
        """
        recipe = profiles.scale_fixture(16384, "all-active")
        observers = sum(row["active"] for row in recipe["coverage"])
        self.assertEqual(observers, 16)
        six = argparse.Namespace(mobs=16384, villagers=0, seed=42, view_distance=6)
        eight = argparse.Namespace(mobs=16384, villagers=0, seed=42, view_distance=8)
        # the fixture cache key carries the view distance, so a control arm is its own world
        self.assertNotEqual(profiles.compare.fixture_cache_key(six, recipe, "registry"),
                            profiles.compare.fixture_cache_key(eight, recipe, "registry"))
        # and the recipe (cohort, pens, observers) is identical between the arms
        self.assertEqual(profiles.load.digest(recipe), profiles.load.digest(profiles.scale_fixture(16384, "all-active")))

    def test_arbitrary_scale_rung_is_exact_and_has_its_own_cache_key(self):
        """A non-ladder rung (8,192) is a first-class fixture, not a ladder alias.

        Two things break silently if the override is only wired into the ladder lookup:
        the cohort stops matching the requested population, or the fixture cache hands a
        rung the world built for a canonical one.
        """
        recipe = profiles.scale_fixture(8192, "all-active")
        self.assertEqual(sum(recipe["expected"].values()), 8192)
        self.assertEqual(set(recipe["expected"].values()), {1024})
        self.assertEqual(recipe["population"]["resident_requested"], 8192)
        self.assertEqual(recipe["variant"], "noncanonical-scale-8192-all-active")
        for kind, count in recipe["expected"].items():
            self.assertEqual(sum(command.startswith(f"summon {kind} ")
                                 for region in recipe["regions"] for command in region["commands"]), count)
        ladder = profiles.scale_fixture(100_000, "all-active")
        self.assertNotEqual(profiles.load.digest(recipe), profiles.load.digest(ladder))
        args = argparse.Namespace(mobs=8192, villagers=0, seed=42, view_distance=6)
        rung_key = profiles.compare.fixture_cache_key(args, recipe, "registry")
        ladder_key = profiles.compare.fixture_cache_key(
            argparse.Namespace(mobs=100_000, villagers=0, seed=42, view_distance=6), ladder, "registry")
        self.assertNotEqual(rung_key, ladder_key)

    def test_scale_spawn_bodies_clear_pen_walls_at_full_region_capacity(self):
        recipe = profiles.scale_fixture(8192, "all-active")
        for region in recipe["regions"]:
            x, z = (v - 32 for v in region["anchor"])
            summons = [command.split() for command in region["commands"] if command.startswith("summon ")]
            self.assertEqual(len(summons), 1024)
            for command in summons:
                # Spider is the widest cohort member at 1.4 blocks.
                self.assertGreaterEqual(float(command[2]) - x, 0.7)
                self.assertLessEqual(float(command[2]) - x, 64 - 0.7)
                self.assertGreaterEqual(float(command[4]) - z, 0.7)
                self.assertLessEqual(float(command[4]) - z, 64 - 0.7)

    def test_cold_forceload_centres_cover_pen_without_activating_it(self):
        recipe = profiles.scale_fixture(80, "sparse-active")
        for region, coverage in zip(recipe["regions"], recipe["coverage"]):
            if coverage["active"]:
                continue
            tickets = [c.split() for c in region["commands"] if c.startswith("forceload add ")]
            centres = [(int(c[2]) // 16, int(c[3]) // 16) for c in tickets]
            self.assertEqual(len(centres), 2)
            for x, z in coverage["chunks"]:
                self.assertNotIn((x, z), centres)
                self.assertTrue(any(max(abs(x-cx), abs(z-cz)) <= 2 for cx, cz in centres))

    def test_projectile_bank_uses_real_dispenser_owner_and_fixed_control_geometry(self):
        armed = profiles.scale_fixture(80, "all-active")
        control = profiles.scale_fixture(80, "all-active")
        profiles.add_projectile_fixture(armed, 2, smoke=True)
        profiles.add_projectile_fixture(control, 0, smoke=True)
        for recipe in (armed, control):
            commands = recipe["regions"][-1]["commands"]
            self.assertEqual(sum("minecraft:dispenser[" in c for c in commands), 4)
            self.assertEqual(recipe["stress"]["pulse_interval_ms"], 3000)
        self.assertEqual(sum("item replace block" in c for c in armed["regions"][-1]["commands"]), 2)
        self.assertFalse(any("item replace block" in c for c in control["regions"][-1]["commands"]))
        args = argparse.Namespace(profile="scale-100k-all-active", mobs=80, warmup_seconds=30, measure_seconds=120)
        plan = profiles.schedule(args, armed)
        self.assertEqual(plan["windows"][0]["commands"], plan["windows"][1]["commands"])
        rows = [{"region": i, "active_chunks": 16, "motion_admitted": row["resident"],
                 "motion_full": 0, "motion_resting": row["resident"], "projectile_candidates": 0}
                for i, row in enumerate(armed["coverage"])]
        rows[-1]["projectile_candidates"] = 2
        sample = {"tick": 3, "coreperf": {"tick": 3, "resident_entities": 90, "regions": rows}}
        self.assertEqual(profiles.validate_scale_sample(armed, sample)["projectiles"], 2)
        rows[-1]["projectile_candidates"] = True
        with self.assertRaisesRegex(ValueError, "projectile owner"):
            profiles.validate_scale_sample(armed, sample)
        del rows[-1]["projectile_candidates"]
        with self.assertRaisesRegex(ValueError, "projectile owner"):
            profiles.validate_scale_sample(armed, sample)

    def test_xp_bottles_observe_real_orb_owner_not_offered_commands(self):
        recipe = profiles.scale_fixture(80, "all-active")
        profiles.add_xp_fixture(recipe, 2, smoke=True)
        self.assertEqual(recipe["stress"]["kind"], "xp-orbs")
        self.assertEqual(sum("minecraft:experience_bottle 64" in c
                             for c in recipe["regions"][-1]["commands"]), 2)
        rows = [{"region": i, "active_chunks": 16, "motion_admitted": row["resident"],
                 "motion_full": 0, "motion_resting": row["resident"], "projectile_candidates": 0}
                for i, row in enumerate(recipe["coverage"])]
        sample = {"tick": 3, "coreperf": {"tick": 3, "resident_entities": 90,
                  "xp_orbs_processed": 9, "xp_orbs_by_region": {str(recipe["stress"]["regions"][0]): 7},
                  "xp_value_by_region": {str(recipe["stress"]["regions"][0]): 10},
                  "regions": rows}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["xp_orbs"], 7)
        del sample["coreperf"]["xp_orbs_processed"]
        with self.assertRaisesRegex(ValueError, "XP-orb owner"):
            profiles.validate_scale_sample(recipe, sample)

    def test_zero_xp_control_has_only_an_observer_region(self):
        recipe = profiles.scale_fixture(10, "all-active", active_override=0)
        before = len(recipe["regions"])
        profiles.add_xp_fixture(recipe, 0, smoke=False)
        self.assertEqual(len(recipe["regions"]), before + 1)
        self.assertEqual(recipe["stress"]["dispenser_capacity"], 0)
        self.assertEqual(recipe["stress"]["regions"], [])
        self.assertEqual(recipe["stress"]["commands"], [])
        self.assertFalse(recipe.get("expected_blocks"))
        index = recipe["stress"]["observer_region"]
        row = {"region": index, "active_chunks": 16, "motion_admitted": 0,
               "motion_full": 0, "motion_resting": 0}
        sample = {"tick": 1, "coreperf": {"tick": 1, "resident_entities": 11,
                  "regions": [row], "xp_orbs_processed": 0, "xp_orbs_by_region": {}, "xp_value_by_region": {}}}
        observed = profiles.validate_scale_sample(recipe, sample)
        self.assertEqual((observed["xp_orbs"], observed["active"]), (0, 0))
        row["active_chunks"] = 15
        with self.assertRaisesRegex(ValueError, "active chunk coverage"):
            profiles.validate_scale_sample(recipe, sample)
        row["active_chunks"] = 16
        sample["coreperf"]["xp_orbs_processed"] = 1
        with self.assertRaisesRegex(ValueError, "zero XP control"):
            profiles.validate_scale_sample(recipe, sample)
        del sample["coreperf"]["xp_orbs_by_region"]
        with self.assertRaisesRegex(ValueError, "XP-orb owner"):
            profiles.validate_scale_sample(recipe, sample)

    def test_brewing_fixture_uses_chests_and_public_item_placement(self):
        recipe = profiles.scale_fixture(80, "all-active")
        profiles.add_brewing_fixture(recipe, 6, stands=2)
        commands = recipe["regions"][-1]["commands"]
        self.assertEqual(sum("minecraft:chest" in c for c in commands), 6)
        self.assertEqual(sum("minecraft:brewing_stand" in c for c in commands), 2)
        self.assertEqual(sum("minecraft:nether_wart" in c for c in commands), 2)
        self.assertEqual(sum("minecraft:blaze_powder" in c for c in commands), 2)
        self.assertEqual(len(recipe["stress"]["commands"]), 2)
        self.assertTrue(all("minecraft:water" in c for c in recipe["stress"]["commands"]))
        rows = [{"region": i, "active_chunks": 16, "motion_admitted": row["resident"],
                 "motion_full": 0, "motion_resting": row["resident"], "projectile_candidates": 0}
                for i, row in enumerate(recipe["coverage"])]
        region = str(recipe["stress"]["regions"][0])
        sample = {"tick": 3, "coreperf": {"tick": 3, "resident_entities": 90, "regions": rows,
                  "brewing_discovery_by_region": {region: 8},
                  "brewing_active_by_region": {region: 2},
                  "brewing_progressing_by_region": {region: 2}}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["brewing_progressing"], 2)
        sample["coreperf"]["brewing_progressing_by_region"][region] = True
        with self.assertRaisesRegex(ValueError, "invalid brewing owner counters"):
            profiles.validate_scale_sample(recipe, sample)
        sample["coreperf"]["brewing_progressing_by_region"][region] = 2
        sample["coreperf"]["brewing_discovery_by_region"][region] = 7
        with self.assertRaisesRegex(ValueError, "below requested containers"):
            profiles.validate_scale_sample(recipe, sample)

    def test_mutating_workload_commands_are_fenced_after_passive_warmup(self):
        args = argparse.Namespace(profile="scale-100k-all-active", mobs=80,
                                  warmup_seconds=2, measure_seconds=5)
        for kind in ("brewing-containers", "churn"):
            recipe = {"stress": {"kind": kind, "pulse_interval_ms": 500, "commands": ["a", "b"]}}
            warmup, measured = profiles.schedule(args, recipe)["windows"]
            self.assertNotIn("commands", warmup)
            self.assertTrue(measured["command_fence"])
            self.assertEqual(measured["commands"], ["a", "b"])

    def test_churn_measurement_ends_after_a_complete_replacement_cycle(self):
        recipe = {"stress": {"kind": "churn", "pulse_interval_ms": 500,
                             "commands": ["summon-pig", "kill-cow", "summon-cow", "kill-pig"]}}
        for seconds in (5, 120):
            args = argparse.Namespace(profile="scale-100k-all-active", mobs=80,
                                      warmup_seconds=2, measure_seconds=seconds)
            window = profiles.schedule(args, recipe)["windows"][1]
            slots = (window["duration_ms"] - 1) // window["command_interval_ms"]
            self.assertGreater(slots, 0)
            self.assertEqual(slots % len(window["commands"]), 0)

    def test_productive_workers_require_real_distinct_farm_cell_changes(self):
        recipe = profiles.scale_fixture(78, "all-active")
        profiles.add_productive_fixture(recipe, 2, smoke=True)
        self.assertEqual(recipe["population"]["resident_requested"], 80)
        self.assertEqual(recipe["population"]["active_requested"], 80)
        self.assertEqual(recipe["expected"]["minecraft:villager"], 2)
        self.assertEqual(recipe["variant"], "noncanonical-scale-80-all-active")
        self.assertEqual(len(recipe["stress"]["worker_cells"]), 2)
        rows = [{"region": i, "active_chunks": 16,
                 "motion_admitted": 0 if row["kind"] == "minecraft:villager" else row["resident"],
                 "motion_full": 0,
                 "motion_resting": 0 if row["kind"] == "minecraft:villager" else row["resident"],
                 "projectile_candidates": 0} for i, row in enumerate(recipe["coverage"])]
        cell = recipe["stress"]["worker_cells"][0]
        region = str(recipe["stress"]["regions"][0])
        sample = {"tick": 3, "coreperf": {"tick": 3, "resident_entities": 90, "regions": rows,
                  "brain_candidates_by_region": {region: 2}, "brain_admitted_by_region": {region: 1},
                  "productive_harvested_cells": [cell]}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["harvested_cells"], [cell])
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["admitted"], 79)
        sample["coreperf"]["productive_harvested_cells"] = [[0, 0, 0]]
        with self.assertRaisesRegex(ValueError, "outside declared worker cells"):
            profiles.validate_scale_sample(recipe, sample)

    def test_damage_fixture_requires_accepted_distinct_owner_victims(self):
        recipe = profiles.scale_fixture(78, "all-active", excluded_kinds=("cow",))
        profiles.add_damage_fixture(recipe, 2, smoke=True)
        self.assertEqual(recipe["population"]["resident_requested"], 80)
        self.assertEqual(recipe["expected"]["minecraft:cow"], 2)
        self.assertTrue(all("execute as" in c and "nbt={CustomName:" in c
                            for c in recipe["stress"]["commands"]))
        rows = [{"region": i, "active_chunks": 16, "motion_admitted": row["resident"],
                 "motion_full": 0, "motion_resting": row["resident"], "projectile_candidates": 0}
                for i, row in enumerate(recipe["coverage"])]
        region = str(recipe["stress"]["regions"][0])
        sample = {"tick": 3, "coreperf": {"tick": 3, "resident_entities": 90, "regions": rows,
                  "damage_victims_by_region": {region: 2}, "damage_reactive_by_region": {}}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["damage_victims"], 2)
        del sample["coreperf"]["damage_victims_by_region"]
        with self.assertRaisesRegex(ValueError, "damage owner"):
            profiles.validate_scale_sample(recipe, sample)

    def test_map_frames_require_saved_item_and_real_map_record(self):
        recipe = profiles.scale_fixture(78, "all-active")
        profiles.add_map_frame_fixture(recipe, 2, smoke=True)
        self.assertEqual(recipe["population"]["resident_requested"], 80)
        self.assertEqual(len(recipe["regions"][-1]["frame_positions"]), 2)
        positions = recipe["regions"][-1]["frame_positions"]
        self.assertEqual(len({tuple(position) for position in positions}), 2)
        item = {"id": "minecraft:filled_map", "count": 1, "components": {"minecraft:map_id": 7}}
        rows = [{"uuid": str(i), "active": True,
                 "payload": {"CustomName": profiles.compare.COHORT_NAME, "Item": dict(item)}}
                for i in range(2)]
        snapshot = {"entities": {"minecraft:item_frame": {"samples": rows}},
                    "globals": {"map/7": {"version": 1, "payload": {"colors": [0]}}}}
        self.assertEqual(profiles.validate_map_frames(snapshot, 2), {"0": 7, "1": 7})
        snapshot["globals"]["map/7"] = {}
        with self.assertRaisesRegex(ValueError, "map record"):
            profiles.validate_map_frames(snapshot, 2)
        del snapshot["globals"]["map/7"]
        with self.assertRaisesRegex(ValueError, "map record"):
            profiles.validate_map_frames(snapshot, 2)

    def test_map_frames_keep_257_distinct_identities_across_real_map_batches(self):
        recipe = profiles.scale_fixture(10, "all-active")
        profiles.add_map_frame_fixture(recipe, 257, smoke=True)
        positions = recipe["regions"][-1]["frame_positions"]
        self.assertEqual(len(positions), 257)
        self.assertEqual(len({tuple(position) for position in positions}), 257)
        rows = [{"uuid": str(i), "active": True, "payload": {
            "CustomName": profiles.compare.COHORT_NAME, "Item": {
                "id": "minecraft:filled_map", "count": 1,
                "components": {"minecraft:map_id": 7 if i < 256 else 8}}}} for i in range(257)]
        snapshot = {"entities": {"minecraft:item_frame": {"samples": rows}},
                    "globals": {f"map/{i}": {"version": 1, "payload": {"colors": [0]}} for i in (7, 8)}}
        identities = profiles.validate_map_frames(snapshot, 257)
        self.assertEqual((identities["0"], identities["256"]), (7, 8))
        rows[-1]["payload"]["Item"]["components"]["minecraft:map_id"] = 7
        with self.assertRaisesRegex(ValueError, "more than 256"):
            profiles.validate_map_frames(snapshot, 257)
        rows[-1]["payload"]["Item"]["components"]["minecraft:map_id"] = 8
        rows[-1]["uuid"] = "0"
        with self.assertRaisesRegex(ValueError, "identity"):
            profiles.validate_map_frames(snapshot, 257)

    def test_scale_sample_rejects_missing_inactive_or_corrupt_coverage(self):
        recipe = profiles.scale_fixture(80, "sparse-active")
        active = next(i for i, row in enumerate(recipe["coverage"]) if row["active"])
        expected = recipe["coverage"][active]
        sample = {"tick": 42, "coreperf": {"tick": 42, "resident_entities": 81, "regions": [
            {"region": active, "active_chunks": len(expected["chunks"]),
             "motion_admitted": expected["resident"], "motion_full": 1,
             "motion_resting": expected["resident"] - 1}]}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["active"], 8)
        for bad in (
            {"tick": 42},
            {"tick": 42, "coreperf": {"tick": 41, "resident_entities": 81, "regions": sample["coreperf"]["regions"]}},
            {"tick": 42, "coreperf": {"tick": 42, "resident_entities": 79, "regions": sample["coreperf"]["regions"]}},
            {"tick": 42, "coreperf": {"tick": 42, "resident_entities": 81, "regions": []}},
            {"tick": 42, "coreperf": {"tick": 42, "resident_entities": 81, "regions": [
                dict(sample["coreperf"]["regions"][0], motion_admitted=7)]}},
            {"tick": 42, "coreperf": {"tick": 42, "resident_entities": 81, "regions": [
                dict(sample["coreperf"]["regions"][0], active_chunks=15)]}},
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                profiles.validate_scale_sample(recipe, bad)

    def test_motion_partition_requires_explicit_integer_full_and_resting(self):
        recipe = profiles.scale_fixture(80, "sparse-active")
        index = next(i for i, row in enumerate(recipe["coverage"]) if row["active"])
        expected = recipe["coverage"][index]
        row = {"region": index, "active_chunks": len(expected["chunks"]),
               "motion_admitted": expected["resident"], "motion_full": 3,
               "motion_resting": expected["resident"] - 3}
        sample = {"tick": 5, "coreperf": {"tick": 5, "resident_entities": 80, "regions": [row]}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["admitted"], expected["resident"])
        for key in ("motion_full", "motion_resting"):
            saved = row.pop(key)
            with self.subTest(missing=key), self.assertRaises(ValueError):
                profiles.validate_scale_sample(recipe, sample)
            row[key] = True
            with self.subTest(boolean=key), self.assertRaises(ValueError):
                profiles.validate_scale_sample(recipe, sample)
            row[key] = saved
        row["motion_resting"] -= 1
        with self.assertRaisesRegex(ValueError, "partition"):
            profiles.validate_scale_sample(recipe, sample)

    def test_million_resident_does_not_become_million_active(self):
        recipe = {"population": {"resident_requested": 1_000_000, "active_requested": 100_000},
                  "coverage": [{"resident": 100_000, "active": True, "chunks": [[0, 0]]},
                               {"resident": 900_000, "active": False, "chunks": [[2, 2]]}]}
        sample = {"tick": 10, "coreperf": {"tick": 10, "resident_entities": 1_000_100, "regions": [
            {"region": 0, "active_chunks": 1, "motion_admitted": 100_000,
             "motion_full": 50_000, "motion_resting": 50_000}]}}
        result = profiles.validate_scale_sample(recipe, sample)
        self.assertEqual(result["active"], 100_000)
        self.assertNotEqual(result["active"], 1_000_000)

    def test_visibility_requires_matching_measured_source_tick(self):
        samples = [{"tick": 8, "wall_start_unix_ns": 100},
                   {"tick": 9, "wall_start_unix_ns": 200}]
        rows = [{"stats": {"coreperf_visibility": {
            "source_tick": 8, "tracked_entity_viewer_pairs": 3}}}]
        visible = profiles.visibility_summary(samples, rows, 100, 200)
        self.assertEqual(visible["tracked_entity_viewer_pairs_min"], 3)
        self.assertEqual(visible["source_ticks"], [8])
        with self.assertRaises(ValueError):
            profiles.visibility_summary(samples, rows, 200, 300)


    def test_xp_players_and_locality_are_independent_of_cold_residents(self):
        for players in (1, 100, 1000):
            for locality in ("compact", "spread"):
                recipe = profiles.scale_fixture(80, "all-active", active_override=0)
                profiles.add_xp_fixture(recipe, 1, smoke=True, players=players, locality=locality)
                stress = recipe["stress"]
                self.assertEqual(len(stress["anchors"]), players)
                centers = {(x//16, z//16) for x, z in stress["anchors"]}
                self.assertEqual(len(centers), 1 if locality == "compact" else min(16, players))
                self.assertEqual(recipe["population"]["active_requested"], 0)
                self.assertEqual(len(stress["regions"]), 1)
                self.assertEqual(len(recipe["expected_blocks"]), 4)
                rows = []
                for x, z in stress["anchors"]:
                    center = [x//16, z//16]
                    rows.append({"initial_chunk_center": center, "final_chunk_center": center,
                                 "chunk_center_transitions": 0})
                proof = {"mechanics": {"players": rows}}
                self.assertEqual(profiles.validate_xp_observers(stress, proof)["players"], players)
                rows[0]["final_chunk_center"] = [999, 999]
                with self.assertRaisesRegex(ValueError, "observer"):
                    profiles.validate_xp_observers(stress, proof)
                rows.pop()
                with self.assertRaisesRegex(ValueError, "locality evidence"):
                    profiles.validate_xp_observers(stress, proof)

    def test_xp_zero_observers_requires_cold_zero_orb_control(self):
        recipe = profiles.scale_fixture(10, "all-active", active_override=0)
        profiles.add_xp_fixture(recipe, 0, smoke=True, players=0)
        self.assertFalse(any(row["active"] for row in recipe["coverage"]))
        self.assertEqual(recipe["stress"]["anchors"], [])
        sample = {"tick": 2, "coreperf": {"tick": 2, "resident_entities": 10,
                  "regions": [], "xp_orbs_processed": 0, "xp_orbs_by_region": {}, "xp_value_by_region": {}}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["active"], 0)
        with self.assertRaisesRegex(ValueError, "invalid XP workload"):
            profiles.add_xp_fixture(profiles.scale_fixture(10, "all-active", active_override=0),
                                    1, smoke=True, players=0)

    def test_full_xp_banks_are_compact_and_preserve_offered_counts(self):
        for count in (10000, 100000):
            recipe = profiles.scale_fixture(10, "all-active", active_override=0)
            profiles.add_xp_fixture(recipe, count, smoke=False)
            stress = recipe["stress"]
            self.assertEqual(stress["dispenser_capacity"], 100000)
            self.assertEqual(len(stress["regions"]), 1)
            self.assertEqual(len(stress["commands"]), 52)
            self.assertEqual(len(recipe["expected_blocks"]), 100000)
            self.assertEqual(sum(row["item"] == "minecraft:experience_bottle"
                                 for row in recipe["expected_blocks"]), count)
            positions = [tuple(row["position"]) for row in recipe["expected_blocks"]]
            self.assertEqual(len(set(positions)), 100000)
            self.assertLess(max(position[1] for position in positions), 320)
            self.assertEqual(sum("minecraft:experience_bottle 64" in command
                                 for command in recipe["regions"][-1]["commands"]), count)

    def test_exact_cohort_tick_rejects_missing_and_wrong_counts(self):
        samples = [{"tick": 10, "xp_orbs": 2}, {"tick": 11, "xp_orbs": 1}]
        self.assertEqual(profiles.exact_cohort_tick(samples, "xp_orbs", 1), 11)
        for bad, count in ((samples, 3), (samples, 0), ([], 0), ([{"tick": 1}], 0)):
            with self.subTest(bad=bad, count=count), self.assertRaises(ValueError):
                profiles.exact_cohort_tick(bad, "xp_orbs", count)
        self.assertEqual(profiles.exact_cohort_tick([{"tick": 12, "xp_orbs": 0}], "xp_orbs", 0), 12)

    def test_bottle_yield_uses_orb_value_and_count_not_bottle_count(self):
        samples = [{"tick": 1, "xp_orbs": 0, "xp_value": 0},
                   {"tick": 2, "xp_orbs": 2, "xp_value": 10}]
        self.assertEqual(profiles.xp_bottle_cohort_tick(samples, 1), 2)
        for sample in ({"tick": 1, "xp_orbs": 1, "xp_value": 2},
                       {"tick": 1, "xp_orbs": 4, "xp_value": 10},
                       {"tick": 1, "xp_orbs": 1, "xp_value": 12},
                       {"tick": 1, "xp_orbs": 1}):
            with self.subTest(sample=sample), self.assertRaises(ValueError):
                profiles.xp_bottle_cohort_tick([sample], 1)
        self.assertEqual(profiles.xp_bottle_cohort_tick([samples[0]], 0), 1)

    def test_saved_fixture_block_census_rejects_wrong_or_missing_blocks(self):
        recipe = {"expected_blocks": [{"position": [1, 2, 3], "block": "minecraft:chest"}]}
        snapshot = {"blocks": {"fixture-0": {"position": [1, 2, 3],
                    "final": {"name": "minecraft:chest"}}}}
        self.assertEqual(profiles.validate_fixture_blocks(recipe, snapshot),
                         {"blocks": {"minecraft:chest": 1}, "loaded_sources": {}})
        snapshot["blocks"]["fixture-0"]["final"]["name"] = "minecraft:stone"
        with self.assertRaisesRegex(ValueError, "differs"):
            profiles.validate_fixture_blocks(recipe, snapshot)
        snapshot["blocks"].clear()
        with self.assertRaisesRegex(ValueError, "count"):
            profiles.validate_fixture_blocks(recipe, snapshot)
        recipe["expected_blocks"].append(recipe["expected_blocks"][0])
        with self.assertRaisesRegex(ValueError, "duplicated"):
            profiles.fixture_block_spec(recipe)
        recipe = {"expected_blocks": [{"position": [1, 2, 3], "block": "minecraft:dispenser",
                                       "item": "minecraft:arrow", "count": 64}]}
        slots = [{"name": "minecraft:arrow", "count": 64}] + [{"name": "minecraft:air", "count": 0} for _ in range(8)]
        snapshot = {"blocks": {"fixture-0": {"position": [1, 2, 3], "final": {"name": "minecraft:dispenser"}}},
                    "containers": {"fixture-container-0": {"position": [1, 2, 3], "final": slots}}}
        self.assertEqual(profiles.validate_fixture_blocks(recipe, snapshot),
                         {"blocks": {"minecraft:dispenser": 1}, "loaded_sources": {"minecraft:arrow": 1}})
        slots[0]["count"] = 63
        with self.assertRaisesRegex(ValueError, "ammunition"):
            profiles.validate_fixture_blocks(recipe, snapshot)

    def test_saved_spawn_rule_state_rejects_missing_or_wrong_values(self):
        snapshot = {"globals": {"checkpoint": {"payload": {"gamerules": {
            "spawn_mobs": "true", "spawn_monsters": "false"}}}}}
        expected = {"spawn_mobs": True, "spawn_monsters": False}
        self.assertEqual(profiles.validate_spawn_rules(snapshot, expected), expected)
        snapshot["globals"]["checkpoint"]["payload"]["gamerules"]["spawn_mobs"] = "false"
        with self.assertRaisesRegex(ValueError, "differs"):
            profiles.validate_spawn_rules(snapshot, expected)
        del snapshot["globals"]["checkpoint"]["payload"]["gamerules"]
        with self.assertRaisesRegex(ValueError, "missing saved spawn-rule"):
            profiles.validate_spawn_rules(snapshot, expected)

    def test_natural_cohort_requires_saved_sheared_and_burning_states(self):
        for kind, animal, field, before in (("wool-sheep", "sheep", "Sheared", True),
                                             ("daylight-zombies", "zombie", "Fire", False)):
            stress = {"kind": kind, "requested_count": 1}
            row = {"active": True, "payload": {"CustomName": profiles.compare.COHORT_NAME, field: 1}}
            snapshot = {"entities": {f"minecraft:{animal}": {"samples": [row]}}}
            self.assertEqual(profiles.validate_natural_snapshot(stress, snapshot, before=before)["positive_state"], 1)
            row["payload"][field] = 0
            with self.assertRaisesRegex(ValueError, "state differs"):
                profiles.validate_natural_snapshot(stress, snapshot, before=before)
            row["active"] = False
            with self.assertRaisesRegex(ValueError, "count"):
                profiles.validate_natural_snapshot(stress, snapshot, before=before)

    def test_reactive_pairs_require_saved_thorns_and_source_tick_work(self):
        recipe = profiles.scale_fixture(10, "all-active", excluded_kinds=("sheep", "zombie"))
        profiles.add_reactive_fixture(recipe, 1)
        self.assertEqual(recipe["population"]["resident_requested"], 12)
        self.assertEqual(recipe["expected"]["minecraft:iron_golem"], 1)
        armor = {"id": "minecraft:diamond_chestplate", "components": {
            "minecraft:enchantments": {"minecraft:thorns": 10}}}
        row = {"active": True, "payload": {"CustomName": profiles.compare.COHORT_NAME,
               "equipment": {"chest": armor}}}
        snapshot = {"entities": {"minecraft:zombie": {"samples": [row]}}}
        self.assertEqual(profiles.validate_reactive_equipment(snapshot, 1), 1)
        self.assertEqual(profiles.validate_reactive_samples(recipe["stress"], [{"damage_reactive": 1}]), 1)
        rows = [{"region": i, "active_chunks": len(coverage["chunks"]),
                 "motion_admitted": coverage["resident"], "motion_full": coverage["resident"],
                 "motion_resting": 0, "projectile_candidates": 0}
                for i, coverage in enumerate(recipe["coverage"])]
        region = str(recipe["stress"]["regions"][0])
        sample = {"tick": 1, "coreperf": {"tick": 1, "resident_entities": 12, "regions": rows,
                  "damage_victims_by_region": {region: 1}, "damage_reactive_by_region": {region: 1}}}
        self.assertEqual(profiles.validate_scale_sample(recipe, sample)["damage_reactive"], 1)
        del sample["coreperf"]["damage_reactive_by_region"]
        with self.assertRaisesRegex(ValueError, "damage owner"):
            profiles.validate_scale_sample(recipe, sample)
        armor["components"]["minecraft:enchantments"]["minecraft:thorns"] = 0
        with self.assertRaisesRegex(ValueError, "thorns"):
            profiles.validate_reactive_equipment(snapshot, 1)
        with self.assertRaisesRegex(ValueError, "below"):
            profiles.validate_reactive_samples(recipe["stress"], [{"damage_reactive": 0}])
        with self.assertRaisesRegex(ValueError, "missing"):
            profiles.validate_reactive_samples(recipe["stress"], [])

    def test_churn_bounds_and_saved_identity_turnover(self):
        recipe = profiles.scale_fixture(99, "all-active", excluded_kinds=("cow", "pig"))
        profiles.add_churn_fixture(recipe, 1, 1)
        before = {"counts": recipe["expected"], "identities": {}}
        snapshot = {"entities": {}}
        for kind, count in recipe["expected"].items():
            for index in range(count):
                identity = f"{kind}-{index}"
                before["identities"][identity] = {"kind": kind}
                final_kind = "minecraft:pig" if kind == "minecraft:cow" else kind
                final_id = "replacement" if kind == "minecraft:cow" else identity
                snapshot["entities"].setdefault(final_kind, {"samples": []})["samples"].append({
                    "uuid": final_id, "active": True, "final_position": [0, 64, 0],
                    "payload": {"CustomName": profiles.compare.COHORT_NAME}})
        _, proof = profiles.validate_churn_cohort(recipe, before, snapshot)
        self.assertEqual(proof["replaced_min"], 1)
        snapshot["entities"]["minecraft:pig"]["samples"][0]["uuid"] = "minecraft:cow-0"
        with self.assertRaisesRegex(ValueError, "turn over"):
            profiles.validate_churn_cohort(recipe, before, snapshot)
        rows = [{"region": i, "active_chunks": len(row["chunks"]),
                 "motion_admitted": row["resident"], "motion_full": row["resident"],
                 "motion_resting": 0, "projectile_candidates": 0}
                for i, row in enumerate(recipe["coverage"])]
        rows[-1]["motion_admitted"] = rows[-1]["motion_full"] = 3
        with self.assertRaisesRegex(ValueError, "transition bounds"):
            profiles.validate_scale_sample(recipe, {"tick": 1, "coreperf": {
                "tick": 1, "resident_entities": 102, "regions": rows}})

    def test_control_server_disables_inherited_and_wrapper_region_attribution(self):
        key = "KRASNOKAMEN_COREPERF_REGIONS"
        region_file = Path("/tmp/regions with spaces.json")
        for wrapper in ("", f"env {key}=stale-wrapper"):
            for requested in (None, region_file):
                with self.subTest(wrapper=wrapper, requested=requested):
                    argv = shlex.split(profiles.server_wrapper_with_regions(wrapper, requested))
                    value = subprocess.check_output(
                        [*argv, sys.executable, "-c",
                         f"import os, json; print(json.dumps(os.environ.get({key!r})))"],
                        env={**os.environ, key: "stale-parent"}, text=True, timeout=5,
                    )
                    self.assertEqual(json.loads(value), None if requested is None else str(requested))


class InitialMetricsTests(unittest.IsolatedAsyncioTestCase):
    async def test_waits_for_first_pushed_tick_instead_of_sampling_an_empty_ring(self):
        class Session:
            async def http(self, url, timeout):
                self.url, self.timeout = url, timeout
                return {"schema_version": 1, "latest_tick": 75 if "wait=true" in url else None}

        session = Session()
        initial = await profiles.initial_metrics(session, "http://localhost")
        self.assertEqual(initial["latest_tick"], 75)
        self.assertEqual(session.url, "http://localhost/load-metrics?wait=true&min_samples=1")
        self.assertEqual(session.timeout, 12)

    async def test_missing_or_invalid_telemetry_still_fails_closed(self):
        class Session:
            async def http(self, _url, _timeout):
                return {"schema_version": 2, "latest_tick": None}

        with self.assertRaisesRegex(ValueError, "exact source tick telemetry unavailable"):
            await profiles.initial_metrics(Session(), "http://localhost")

    async def test_cold_visibility_proof_rejects_cap_and_counts_overlap_once(self):
        class Session:
            def __init__(self, unique):
                self.unique = unique
                self.args = argparse.Namespace(metrics_bearer_token="secret")

            async def http(self, url, timeout, *, bearer_token):
                return {"source_tick": 11, "viewers": 2,
                        "tracked_entity_viewer_pairs": 4 if self.unique is not None else 5,
                        "unique_tracked_entities": self.unique, "pair_limit": 4}

        session = Session(3)
        proof = await profiles.cold_visibility_proof(session, "http://localhost", 2, 10, 1)
        self.assertEqual(proof["unique_tracked_entities"], 3)
        with self.assertRaisesRegex(profiles.ColdVisibilityUnavailable, "requires 5 pair visits") as caught:
            await profiles.cold_visibility_proof(Session(None), "http://localhost", 2, 10, 1)
        self.assertIsNone(caught.exception.proof["unique_tracked_entities"])
        self.assertEqual(caught.exception.proof["tracked_entity_viewer_pairs"], 5)

    async def test_cold_visibility_capture_does_not_retry_stale_or_partial_proof(self):
        class Session:
            def __init__(self):
                self.requests = 0
                self.args = argparse.Namespace(metrics_bearer_token="secret")

            async def http(self, _url, _timeout, *, bearer_token):
                self.requests += 1
                return {"source_tick": 10, "viewers": 1}

        session = Session()
        with self.assertRaisesRegex(ValueError, "wrong source tick or incomplete viewers"):
            await profiles.cold_visibility_proof(session, "http://localhost", 2, 10, 1)
        self.assertEqual(session.requests, 1)

    async def test_productive_selector_rejected_before_preparation_including_zero(self):
        with tempfile.TemporaryDirectory() as directory:
            for count in (0, 1, 1000):
                args = argparse.Namespace(out=Path(directory) / str(count), profile="scale-100k-all-active",
                                          productive_npcs=count)
                with patch.object(profiles, "host_receipt", side_effect=AssertionError("must not prepare")):
                    self.assertEqual(await profiles.run(args), 1)
                result = json.loads((args.out / "result.json").read_text())
                self.assertEqual(result["status"], "failed")
                self.assertIn("productive-npcs unavailable", result["error"])


    async def test_public_prepare_receipt_rejects_wrong_saved_fixture_blocks(self):
        async def prepared(_args, _directory, recipe, _key, _hashes):
            identities = {f"{kind}-{i}": {"kind": kind} for kind, count in recipe["expected"].items()
                          for i in range(count)}
            return Path("/unused"), {"recipe_sha256": profiles.load.digest(recipe),
                "cohort": {"counts": recipe["expected"], "identities": identities},
                "fixture_cache": {"status": "disabled"},
                "snapshot": {"entities": {kind: {"active": count}
                                           for kind, count in recipe["expected"].items()}}}
        async def observed(_args, _directory, _world, _config, spec):
            if corrupt == "block":
                return {"blocks": {}}
            result = {"blocks": {row["name"]: {"position": row["position"],
                      "final": {"name": "minecraft:dispenser"}} for row in spec["blocks"]},
                      "containers": {row["name"]: {"position": row["position"],
                      "final": [{"name": "minecraft:air", "count": 0} for _ in range(9)]}
                      for row in spec["containers"]}}
            if corrupt == "ammo":
                result["containers"]["fixture-container-0"]["final"][0] = {"name": "minecraft:arrow", "count": 1}
            return result
        manifest = {"head": "base", "diff_sha256": "diff", "binary_sha256": "sha"}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for corrupt in ("none", "block", "ammo"):
                args = argparse.Namespace(out=root / str(corrupt), profile="scale-100k-all-active",
                    productive_npcs=None, server_bin=root / "server" / "krasnokamen",
                    bots_bin=root / "bots" / "player-scale-bots", build_receipt=root / "server" / "manifest.json",
                    vanilla_data_dir=root, mobs=10, villagers=0, damage_victims=None, map_frames=None,
                    churn_percent=None, daylight_zombies=None, wool_sheep=None, reactive_pairs=None, xp_orbs=None,
                    spawn_mobs=None, spawn_monsters=None,
                    xp_players=None, xp_locality=None, projectiles=0, containers=None, smoke=True,
                    prepare_only=True, readiness_seconds=1800)
                with patch.object(profiles, "host_receipt", return_value={}), \
                     patch.object(profiles, "pinned_binary", return_value=manifest), \
                     patch.object(profiles.load, "tree_hash", return_value={"sha256": "registry"}), \
                     patch.object(profiles.compare, "fixture_cache_key", return_value="fixture"), \
                     patch.object(profiles.compare, "prepare", new=prepared), \
                     patch.object(profiles, "verify_pen_clearance",
                                  return_value={"cells": 0, "blocked": []}), \
                     patch.object(profiles.load, "native_snapshot", new=observed):
                    status = await profiles.run(args)
                result = json.loads((args.out / "result.json").read_text())
                self.assertEqual(status, int(corrupt != "none"))
                self.assertEqual(result["status"], "prepared" if corrupt == "none" else "failed")
                if corrupt == "block":
                    self.assertIn("saved fixture block count", result["error"])
                if corrupt == "ammo":
                    self.assertIn("saved fixture ammunition", result["error"])


    async def test_require_cache_hit_refuses_to_prepare_a_replacement_world(self):
        manifest = {"head": "base", "diff_sha256": "diff", "binary_sha256": "sha"}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "cache").mkdir()
            args = argparse.Namespace(out=root / "out", profile="native-100", productive_npcs=None,
                server_bin=root / "server" / "krasnokamen", bots_bin=root / "bots" / "player-scale-bots",
                build_receipt=root / "server" / "manifest.json", vanilla_data_dir=root, mobs=100000,
                villagers=0, damage_victims=None, map_frames=None, churn_percent=None, daylight_zombies=None,
                wool_sheep=None, reactive_pairs=None, xp_orbs=None, spawn_mobs=None, spawn_monsters=None,
                xp_players=None, xp_locality=None, projectiles=None, containers=None, smoke=False,
                prepare_only=True, readiness_seconds=1800, fixture_cache=root / "cache",
                require_cache_hit=True, items=None, seed=42, view_distance=6)
            async def never(*_args):
                raise AssertionError("must not prepare")
            with patch.object(profiles, "host_receipt", return_value={}), \
                 patch.object(profiles, "pinned_binary", return_value=manifest), \
                 patch.object(profiles.load, "tree_hash", return_value={"sha256": "registry"}), \
                 patch.object(profiles.compare, "prepare", new=never):
                self.assertEqual(await profiles.run(args), 1)
            result = json.loads((args.out / "result.json").read_text())
            self.assertEqual(result["status"], "failed")
            self.assertIn("--require-cache-hit refuses to prepare", result["error"])
            self.assertNotIn("noncanonical", result)


    async def test_items_heavy_preparation_requires_the_requested_saved_item_count(self):
        manifest = {"head": "base", "diff_sha256": "diff", "binary_sha256": "sha"}
        async def prepared(_args, _directory, recipe, _key, _hashes):
            return Path("/unused"), {"recipe_sha256": profiles.load.digest(recipe),
                "cohort": {"counts": {}, "identities": {}}, "fixture_cache": {"status": "disabled"},
                "snapshot": {"entities": {"minecraft:item": {"active": saved,
                    "samples": [{"final_position": [0.5, 200.1, 0.5]}] * saved}}}}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for saved in (20, 19):
                args = argparse.Namespace(out=root / str(saved), profile="items-heavy", productive_npcs=None,
                    server_bin=root / "server" / "krasnokamen", bots_bin=root / "bots" / "player-scale-bots",
                    build_receipt=root / "server" / "manifest.json", vanilla_data_dir=root, mobs=0,
                    villagers=0, damage_victims=None, map_frames=None, churn_percent=None,
                    daylight_zombies=None, wool_sheep=None, reactive_pairs=None, xp_orbs=None,
                    spawn_mobs=None, spawn_monsters=None, xp_players=None, xp_locality=None,
                    projectiles=None, containers=None, smoke=True, prepare_only=True,
                    readiness_seconds=1800, items=20, seed=42, view_distance=8, fixture_cache=root / "cache")
                with patch.object(profiles, "host_receipt", return_value={}), \
                     patch.object(profiles, "pinned_binary", return_value=manifest), \
                     patch.object(profiles.load, "tree_hash", return_value={"sha256": "registry"}), \
                     patch.object(profiles.compare, "prepare", new=prepared), \
                     patch.object(profiles, "verify_pen_clearance",
                                  return_value={"cells": 0, "blocked": []}):
                    status = await profiles.run(args)
                result = json.loads((args.out / "result.json").read_text())
                self.assertEqual(status, int(saved != 20))
                self.assertTrue(result["noncanonical"])
                self.assertEqual(result["variant"], "items-heavy-sky-platform-20")
                if saved == 20:
                    self.assertEqual((result["status"], result["items_before"]),
                                     ("prepared", {"platform": 20, "off_platform": 0}))
                    self.assertFalse(result.get("publication_evidence", False))
                else:
                    self.assertIn("holds 19 item entities on the platform", result["error"])


class HostReceiptFieldsTests(unittest.TestCase):
    """The receipt must carry the host state that changes a run's meaning, not just lscpu.

    The three `receipt_records_*` tests are the registered refs: they call the production
    `host_receipt` on a temporary sysfs/cgroup tree and assert the values it records, so a
    reversal that drops the wiring fails them at that assertion (a helper-only unit test would
    merely stop importing, and a shape-only test would pass without any read)."""

    def receipt(self, directory, **roots):
        with patch.object(profiles.subprocess, 'check_output', return_value='{}'):
            return profiles.host_receipt(Path(directory), **roots)

    def cgroup_tree(self, directory, files):
        root = Path(directory)
        cgroup = root / 'krasnokamen-mem-run-test.scope'
        cgroup.mkdir()
        for name, text in files.items():
            (cgroup / name).write_text(text)
        procs = root / 'cgroup'
        procs.write_text(f'0::/{cgroup.name}\n')
        return root, procs

    def sysfs(self, root: Path, cpus: dict[str, dict[str, str]]) -> None:
        for name, fields in cpus.items():
            (root / name / 'cpufreq').mkdir(parents=True)
            for field, value in fields.items():
                (root / name / 'cpufreq' / field).write_text(value + '\n')

    def test_receipt_records_the_cpu_clock_state(self):
        # PERF-RECEIPT-OMITS-CPU-GOVERNOR-AND-FREQUENCY: the receipt carries the real sysfs read.
        policy = {'scaling_governor': 'powersave', 'energy_performance_preference': 'balance_power',
                  'scaling_min_freq': '800000', 'scaling_max_freq': '5390000'}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.sysfs(root, {'cpu0': {**policy, 'cpuinfo_cur_freq': '3100000'},
                              'cpu1': {**policy, 'cpuinfo_cur_freq': '4600000'}})
            receipt = self.receipt(directory, cpu_root=root)
        self.assertIn('cpu_scaling', receipt)
        self.assertEqual(receipt['cpu_scaling']['policies']['cpu0']['scaling_governor'], 'powersave')
        self.assertEqual(receipt['cpu_scaling']['policies']['cpu1']['energy_performance_preference'],
                         'balance_power')
        self.assertEqual(receipt['cpu_scaling']['distinct']['cpuinfo_cur_freq'], ['3100000', '4600000'])

    def test_receipt_records_cgroup_cpu_throttling(self):
        # PERF-RECEIPT-OMITS-CPU-SATURATION: nr_throttled/throttled_usec beside usage_usec.
        with tempfile.TemporaryDirectory() as directory:
            root, procs = self.cgroup_tree(directory, {'cpu.stat': (
                'usage_usec 123456\nuser_usec 100\nsystem_usec 50\nnr_periods 900\n'
                'nr_throttled 17\nthrottled_usec 4242\n')})
            receipt = self.receipt(directory, cgroup_root=root, procs=procs)
        self.assertIn('cgroup_cpu', receipt)
        self.assertEqual(receipt['cgroup_cpu'],
                         {'usage_usec': 123456, 'nr_periods': 900, 'nr_throttled': 17,
                          'throttled_usec': 4242})

    def test_receipt_records_memory_pressure(self):
        # PERF-RECEIPT-OMITS-MEMORY-PRESSURE: host and cgroup PSI for memory.
        with tempfile.TemporaryDirectory() as directory:
            root, procs = self.cgroup_tree(directory, {'memory.pressure': (
                'some avg10=0.45 avg60=0.10 avg300=0.02 total=987654\n'
                'full avg10=0.00 avg60=0.00 avg300=0.00 total=12345\n')})
            host = root / 'pressure.memory'
            host.write_text('some avg10=1.20 avg60=0.30 avg300=0.05 total=42\n'
                            'full avg10=0.10 avg60=0.01 avg300=0.00 total=7\n')
            receipt = self.receipt(directory, cgroup_root=root, procs=procs, host_pressure=host)
        self.assertIn('memory_pressure', receipt)
        self.assertEqual(receipt['memory_pressure']['cgroup']['some']['avg10'], 45)
        self.assertEqual(receipt['memory_pressure']['cgroup']['some']['total'], 987654)
        self.assertEqual(receipt['memory_pressure']['cgroup']['full']['total'], 12345)
        self.assertEqual(receipt['memory_pressure']['host']['some']['avg10'], 120)
        self.assertEqual(receipt['memory_pressure']['host']['full']['total'], 7)

    def test_cpu_scaling_records_governor_epp_limits_and_frequency_per_cpu(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.sysfs(root, {
                'cpu0': {'scaling_governor': 'powersave', 'energy_performance_preference': 'balance_power',
                         'scaling_min_freq': '800000', 'scaling_max_freq': '5390000', 'cpuinfo_cur_freq': '3100000'},
                'cpu1': {'scaling_governor': 'powersave', 'energy_performance_preference': 'balance_power',
                         'scaling_min_freq': '800000', 'scaling_max_freq': '5390000', 'cpuinfo_cur_freq': '4600000'},
            })
            (root / 'cpuidle').mkdir()  # a non-cpu entry is not a policy
            result = profiles.cpu_scaling(root)
        self.assertEqual(result['policies']['cpu0']['cpuinfo_cur_freq'], '3100000')
        self.assertEqual(result['policies']['cpu1']['cpuinfo_cur_freq'], '4600000')
        self.assertEqual(result['distinct']['scaling_governor'], ['powersave'])
        self.assertEqual(result['distinct']['cpuinfo_cur_freq'], ['3100000', '4600000'])
        self.assertNotIn('cpuidle', result['policies'])

    def test_cpu_scaling_without_cpufreq_reports_nothing_instead_of_a_guess(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'cpu0').mkdir()
            self.assertEqual(profiles.cpu_scaling(root), {'policies': {}, 'distinct': {
                field: [] for field in ('scaling_governor', 'energy_performance_preference',
                                        'scaling_min_freq', 'scaling_max_freq', 'cpuinfo_cur_freq')}})

    def test_cgroup_cpu_stat_carries_the_throttle_counters(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cgroup = root / 'krasnokamen-mem-run-test.scope'
            cgroup.mkdir()
            (cgroup / 'cpu.stat').write_text(
                'usage_usec 123456\nuser_usec 100\nsystem_usec 50\nnr_periods 900\n'
                'nr_throttled 17\nthrottled_usec 4242\n')
            procs = root / 'cgroup'
            procs.write_text(f'0::/{cgroup.name}\n')
            values = profiles.cgroup_cpu_stat(root, procs)
        self.assertEqual(values, {'usage_usec': 123456, 'nr_periods': 900,
                                  'nr_throttled': 17, 'throttled_usec': 4242})

    def test_cgroup_cpu_stat_without_a_stat_file_is_empty_not_zero(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            procs = root / 'cgroup'
            procs.write_text('0::/missing.scope\n')
            self.assertEqual(profiles.cgroup_cpu_stat(root, procs), {})

    def test_memory_pressure_reads_psi_for_this_cgroup_and_the_host(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cgroup = root / 'krasnokamen-mem-run-test.scope'
            cgroup.mkdir()
            (cgroup / 'memory.pressure').write_text(
                'some avg10=0.45 avg60=0.10 avg300=0.02 total=987654\n'
                'full avg10=0.00 avg60=0.00 avg300=0.00 total=12345\n')
            procs = root / 'cgroup'
            procs.write_text(f'0::/{cgroup.name}\n')
            host_pressure = root / 'pressure'
            host_pressure.write_text('some avg10=1.20 avg60=0.30 avg300=0.05 total=42\n'
                                     'full avg10=0.10 avg60=0.01 avg300=0.00 total=7\n')
            result = profiles.memory_pressure(root, procs, host_pressure)
        self.assertEqual(result['host']['some']['avg10'], 120)
        self.assertEqual(result['host']['some']['total'], 42)
        self.assertEqual(result['host']['full']['total'], 7)
        self.assertEqual(result['cgroup']['some']['avg10'], 45)
        self.assertEqual(result['cgroup']['some']['total'], 987654)
        self.assertEqual(result['cgroup']['full']['total'], 12345)

    def test_memory_pressure_without_pressure_files_is_empty(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            procs = root / 'cgroup'
            procs.write_text('0::/missing.scope\n')
            self.assertEqual(profiles.memory_pressure(root, procs, root / 'absent-pressure'),
                             {'host': {}, 'cgroup': {}})



class WindowReceiptFieldsTests(unittest.TestCase):
    """Window receipt contracts through the production summary or measurement writer."""

    def fixture(self):
        def state(entities, chunks, journal, network):
            return {"entities": {"total": entities}, "chunks": {"loaded_total": chunks},
                    "journal": journal, "network": network, "warnings": ["prune failed"]}

        def row(at, threads, journal, network):
            return {"captured_unix_ns": at, "threads": threads,
                    "processes": {"server": {"rss_bytes": 10, "peak_rss_bytes": 100}},
                    "stats": state(1, 2, journal, network)}

        samples = [{"wall_start_unix_ns": 1000, "wall_us": 1000},
                   {"wall_start_unix_ns": 1500, "wall_us": 1000},
                   {"wall_start_unix_ns": 2000, "wall_us": 1000}]
        rows = [
            row(1000,
                {"mc-core-tick": {"threads": 1, "cpu_seconds": 1.0, "run_queue_wait_ns": 1_000_000},
                 "mc-core-journal": {"threads": 1, "cpu_seconds": 0.5, "run_queue_wait_ns": 100_000}},
                {"append_bytes_total": 1000, "batch_bytes_last": 300, "file_fsyncs_total": 10,
                 "dir_fsyncs_total": 1, "fsync_nanos_total": 2_000_000, "fsync_nanos_max": 500_000},
                {"reliable_drops": 1, "input_drops": 2,
                 "close_causes": {"reliable-overflow": 1}}),
            row(2000,
                {"mc-core-tick": {"threads": 1, "cpu_seconds": 3.0, "run_queue_wait_ns": 9_000_000},
                 "mc-core-journal": {"threads": 1, "cpu_seconds": 0.9, "run_queue_wait_ns": 300_000}},
                {"append_bytes_total": 1500, "batch_bytes_last": 300, "file_fsyncs_total": 15,
                 "dir_fsyncs_total": 2, "fsync_nanos_total": 3_500_000, "fsync_nanos_max": 900_000},
                {"reliable_drops": 3, "input_drops": 5,
                 "close_causes": {"reliable-overflow": 2, "world-write-failed": 1}}),
        ]
        return samples, rows

    def test_receipt_records_the_tick_thread_run_queue_wait(self):
        # TICK-PHASE-LAPS-CANNOT-SEPARATE-RUN-QUEUE-WAIT: laps alone cannot split work from waiting.
        samples, rows = self.fixture()
        result = profiles.summarize(samples, rows, 1000, 3000)
        self.assertIn("threads", result)
        tick = result["threads"][profiles.TICK_THREAD]
        self.assertEqual(tick["cpu_seconds"], 2.0)
        self.assertEqual(tick["run_queue_wait_ms"], 8.0)
        self.assertEqual(tick["run_queue_wait_ms_per_tick"], 4.0)
        self.assertEqual(tick["cpu_ms_per_tick"], 1000.0)
        self.assertEqual(result["threads"]["mc-core-journal"]["run_queue_wait_ms"], 0.2)

    def test_a_laps_only_phase_receipt_is_refused(self):
        # The receipt must fail closed, not read as zero wait, when the tick thread was not sampled.
        with self.assertRaisesRegex(ValueError, "run-queue wait"):
            profiles.require_thread_wait({"mc-core-tick": {"cpu_seconds": 1.0}})
        with self.assertRaisesRegex(ValueError, "schedstat"):
            profiles.require_thread_wait({"status": "unavailable", "reason": "fewer than two samples"})
        samples, rows = self.fixture()
        self.assertEqual(
            profiles.require_thread_wait(profiles.summarize(samples, rows, 1000, 3000)["threads"]),
            {"threads": 1, "cpu_seconds": 2.0, "run_queue_wait_ms": 8.0,
             "cpu_ms_per_tick": 1000.0, "run_queue_wait_ms_per_tick": 4.0})

    def test_thread_usage_reads_schedstat_field_two_for_a_fixture_process(self):
        import os
        with tempfile.TemporaryDirectory() as directory:
            proc = Path(directory)
            for tid, name, utime, stime, wait in (("7", "mc-core-tick", 300, 100, 2_500_000),
                                                  ("8", "mc-core-tick", 20, 10, 500_000),
                                                  ("9", "server-console", 5, 0, 0)):
                task = proc / "4242" / "task" / tid
                task.mkdir(parents=True)
                (task / "stat").write_text(
                    f"{tid} ({name}) S 1 2 3 4 5 6 7 8 9 10 {utime} {stime} 0 0\n")
                (task / "schedstat").write_text(f"{utime * 10_000_000} {wait} 5\n")
            usage = profiles.thread_usage(4242, proc=proc)
            bad = proc / "4242" / "task" / "10"
            bad.mkdir()
            (bad / "stat").write_text("10 (broken) S 0\n")
            (bad / "schedstat").write_text("12\n")
            skipped = profiles.thread_usage(4242, proc=proc)
        ticks = os.sysconf("SC_CLK_TCK")
        self.assertEqual(usage["mc-core-tick"]["threads"], 2)
        self.assertEqual(usage["mc-core-tick"]["run_queue_wait_ns"], 3_000_000)
        self.assertAlmostEqual(usage["mc-core-tick"]["cpu_seconds"], 430 / ticks)
        self.assertEqual(skipped["mc-core-tick"]["threads"], 2, "a short schedstat line is skipped, not zero")
        self.assertEqual(profiles.schedstat_run_queue_wait_ns("100 2500 7\n"), 2500)
        with self.assertRaisesRegex(ValueError, "three integer fields"):
            profiles.schedstat_run_queue_wait_ns("100 2\n")

    def test_a_thread_missing_from_one_sample_is_unavailable(self):
        # A thread read in one sample only would report the whole process lifetime as its window:
        # named unavailable, and the tick thread refuses instead of reading a negative delta.
        samples, rows = self.fixture()
        rows[0]["threads"].pop(profiles.TICK_THREAD)
        threads = profiles.summarize(samples, rows, 1000, 3000)["threads"]
        self.assertEqual(threads.get(profiles.TICK_THREAD, {}).get("status"), "unavailable")
        with self.assertRaisesRegex(ValueError, "run-queue wait"):
            profiles.require_thread_wait(threads)

    def test_a_remote_session_reads_threads_over_its_connection(self):
        # A --remote-host session's pid is the MainPID on the remote host; reading the local
        # /proc for it samples nothing (or an unrelated process). The stat fields are in that
        # host's USER_HZ, not this one's.
        listing = ("@@TASK\n7 (mc-core-tick) S 1 2 3 4 5 6 7 8 9 10 300 100 0 0\n"
                   "@@SCHED\n0 2500000 5\n"
                   "@@TASK\n8 (server-console) S 1 2 3 4 5 6 7 8 9 10 5 0 0 0\n"
                   "@@SCHED\n0 0 1\n")

        class Remote:
            def __init__(self):
                self.pids = []
                self.probes = 0

            def thread_listing(self, pid):
                self.pids.append(pid)
                return listing

            def clk_tck(self):
                self.probes += 1
                return 250

        class Session:
            processes = {}
            pid = 4_194_303
            remote = Remote()

        rows = profiles.server_threads(Session())
        self.assertIn(profiles.TICK_THREAD, rows)
        self.assertEqual(Session.remote.pids, [4_194_303])
        self.assertEqual(Session.remote.probes, 1)
        self.assertEqual(rows[profiles.TICK_THREAD]["run_queue_wait_ns"], 2_500_000)
        self.assertEqual(rows[profiles.TICK_THREAD]["threads"], 1)
        self.assertAlmostEqual(rows[profiles.TICK_THREAD]["cpu_seconds"], 400 / 250,
                               msg="the remote host's USER_HZ, not the reader's")

    def test_a_wrapping_server_spawns_the_tick_thread_in_its_child(self):
        # `--server-wrapper "perf stat … --"` makes the sampled pid the wrapper, whose own task
        # list has no tick thread: the sample must come from the child that owns it
        # (TICK-PHASE-LAPS-CANNOT-SEPARATE-RUN-QUEUE-WAIT). A real wrapper/child pair, no sleep:
        # the thread prints `ready` *after* its rename, so the sample can never race it
        # (REVIEW-wave2-11 minor-7).
        child = ("import ctypes, sys, threading, time\n"
                 "def hold():\n"
                 "    ctypes.CDLL(None).prctl(15, b'mc-core-tick', 0, 0, 0)\n"
                 "    print('ready', flush=True)\n"
                 "    time.sleep(600)\n"
                 "threading.Thread(target=hold, daemon=True).start()\n"
                 "sys.stdin.read()\n")
        wrapper = ("import subprocess, sys\n"
                   "subprocess.run([sys.executable, '-c', sys.argv[1]])\n")
        process = subprocess.Popen([sys.executable, "-c", wrapper, child], stdin=subprocess.PIPE,
                                   stdout=subprocess.PIPE, text=True, start_new_session=True)

        def cleanup():
            try:
                process.stdin.close()
            except OSError:
                pass
            try:
                process.wait(timeout=30)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(os.getpgid(process.pid), signal.SIGTERM)
                except ProcessLookupError:
                    pass
                process.wait(timeout=30)
            if process.stdout is not None:
                process.stdout.close()

        self.addCleanup(cleanup)
        self.assertEqual(process.stdout.readline().strip(), "ready")

        class Process:
            pid = process.pid

        class Session:
            processes = {"server": Process()}
            pid = process.pid

        rows = profiles.server_threads(Session())
        self.assertIn(
            profiles.TICK_THREAD, rows,
            "the tick thread lives in the wrapper's child, not in the wrapper's own task list")
        self.assertEqual(rows[profiles.TICK_THREAD]["threads"], 1)

    def test_the_tick_thread_walker_reads_a_fixture_process_tree(self):
        # The walker itself, on a tree with an extra wrapper level. Not a promotion ref: before the
        # fix the function does not exist, so a reversal makes this level unrunnable, not red.
        with tempfile.TemporaryDirectory() as directory:
            proc = Path(directory)

            def task(pid, tid, name, utime, stime, wait, children=()):
                path = proc / str(pid) / "task" / str(tid)
                path.mkdir(parents=True)
                (path / "comm").write_text(name + "\n")
                (path / "stat").write_text(f"{tid} ({name}) S 1 2 3 4 5 6 7 8 9 10 {utime} {stime} 0 0\n")
                (path / "schedstat").write_text(f"{utime * 10_000_000} {wait} 5\n")
                (path / "children").write_text(" ".join(str(child) for child in children) + "\n")

            task(90, 9001, "perf", 1, 0, 0, children=(91,))
            task(91, 9101, "taskset", 0, 0, 0, children=(92,))
            task(92, 9201, "mc-core-tick", 300, 100, 2_500_000)
            task(92, 9202, "server-console", 5, 0, 0)

            class Process:
                pid = 90

            class Session:
                processes = {"server": Process()}
                pid = 90

            self.assertEqual(profiles.tick_thread_pid(90, proc=proc), 92)
            self.assertIsNone(profiles.tick_thread_pid(777, proc=proc))
            rows = profiles.server_threads(Session(), proc=proc)
            self.assertEqual(rows[profiles.TICK_THREAD]["run_queue_wait_ns"], 2_500_000)
            self.assertNotIn("perf", rows, "the wrapper's own threads are not the server")

    def test_receipt_records_wal_fsync_service_time_and_bytes(self):
        # WAL-FSYNC-LATENCY-AND-BYTES-UNMEASURED: service time, count and bytes per source tick.
        samples, rows = self.fixture()
        result = profiles.summarize(samples, rows, 1000, 3000)
        self.assertIn("journal", result)
        journal = result["journal"]
        self.assertEqual(journal["append_bytes"], 500)
        self.assertEqual(journal["file_fsyncs"], 5)
        self.assertEqual(journal["dir_fsyncs"], 1)
        # 1.5 ms over 5 file + 1 directory fsyncs: the mean divides by both counts.
        self.assertEqual(journal["fsync_ms_mean"], 0.25)
        self.assertEqual(journal["fsync_ms_max_since_start"], 0.9)
        self.assertNotIn("fsync_ms_max", journal)
        self.assertEqual(journal["batch_bytes_last"], 300)
        self.assertEqual(journal["append_bytes_per_tick"], 250.0)
        # A server without the counters yields the named gap, never a silent absence.
        self.assertEqual(profiles.journal_rollup([{"captured_unix_ns": 1000, "stats": {}},
                                                  {"captured_unix_ns": 2000, "stats": {}}],
                                                 1000, 3000, [1000, 2000])["status"], "unavailable")

    def test_receipt_records_the_error_rollup(self):
        # PERF-RECEIPT-HAS-NO-ERROR-COUNTER-ROLLUP: drops and short/stalled writes per window.
        samples, rows = self.fixture()
        result = profiles.summarize(samples, rows, 1000, 3000)
        self.assertIn("errors", result)
        errors = result["errors"]
        self.assertEqual(errors["reliable_drops"], 2)
        self.assertEqual(errors["input_drops"], 3)
        self.assertEqual(errors["close_causes"],
                         {"reliable-overflow": 1, "world-write-failed": 1})
        self.assertEqual(errors["warnings_last"], ["prune failed"])

    def test_client_tick_arrival_reports_each_window_distribution(self):
        # Feed an authored bot report through measure's real result.json writer, not a live run.
        # Only the external bot, dashboard, proc and native snapshot inputs are replayed.
        bots = {"success": True, "movements_sent": 60, "chunk_boundaries_crossed": 1,
                "open_loop": {"schedule_complete": True, "windows": [
                    {"name": "warmup"},
                    {"name": "measurement", "tick_arrival": {
                        "interval_us": {"samples": 60, "p50_us": 1_000_000,
                                        "p95_us": 1_200_000, "p99_us": 1_500_000,
                                        "max_us": 1_600_000},
                        "tick_period_us": {"p50_us": 50_000}}}]}}
        base = {"schema_version": 1, "instance_started_unix_ns": 1, "source_skipped_ticks_total": 0}
        epoch = 10**9
        start, end = epoch + 3 * 10**9, epoch + 6 * 10**9
        ticks, rows = self.fixture()
        stats = [{**row["stats"], "players": {"count": 3}} for row in (*rows, rows[-1])]
        responses = [{**base, "latest_tick": 0}]
        for i, (tick, stamp, dashboard) in enumerate(zip(ticks, (start, start + 50_000_000, end), stats), 1):
            responses += [{**base, "samples": [{**tick, "tick": i, "wall_start_unix_ns": stamp}]},
                          dashboard]
        events = asyncio.Queue()
        events.put_nowait({"event": "running", "open_loop": {"epoch_unix_ns": epoch}})
        stdin = SimpleNamespace(write=lambda _data: None, drain=AsyncMock())
        session = SimpleNamespace(
            start_server=AsyncMock(), wait_ready=AsyncMock(), spawn=AsyncMock(),
            ready=AsyncMock(return_value={"ready": 3}), alive=lambda _stage=None: None, events=events,
            http=AsyncMock(side_effect=responses), processes={"bots": SimpleNamespace(stdin=stdin)},
            process_samples=lambda: rows[0]["processes"], latest_bot={},
            shutdown={"server": {"forced": False, "returncode": 0}})
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            run = root / "run"

            async def stop():
                (run / "bots-report.json").write_text(json.dumps(bots))

            session.stop = stop
            args = argparse.Namespace(
                clients=3, mobs=0, profile="explore-3", smoke=True, readiness_seconds=1,
                warmup_seconds=3, measure_seconds=3, max_rss_mb=10, bot_cpus="0",
                bots_bin="test-bots", view_distance=2, seed=42, vanilla_data_dir=root)
            with (patch.object(profiles.compare, "CoreSession", return_value=session),
                  patch.object(profiles.compare, "snapshot", return_value={"entities": {}}),
                  patch.object(profiles, "server_threads",
                               side_effect=[rows[0]["threads"], rows[1]["threads"], rows[1]["threads"]]),
                  patch.object(profiles, "time", SimpleNamespace(
                      time_ns=iter((epoch, start, start + 50_000_000, end)).__next__,
                      monotonic=profiles.time.monotonic))):
                asyncio.run(profiles.measure(args, run, root / "world", {"expected": {}},
                                             {"cohort": {"counts": {}, "identities": {}}}))
            result = json.loads((run / "result.json").read_text())

        self.assertEqual(result["status"], "smoke")
        self.assertEqual(result["summary"]["mspt"]["p99"], 1.0)
        self.assertIn("client_tick_arrival", result, "completed result.json lacks client_tick_arrival")
        windows = result["client_tick_arrival"]["windows"]
        self.assertEqual(windows["measurement"],
                         {"samples": 60, "p50_us": 1_000_000, "p95_us": 1_200_000,
                          "p99_us": 1_500_000, "max_us": 1_600_000,
                          "tick_period_us": {"p50_us": 50_000}})
        self.assertEqual(windows["warmup"]["status"], "unavailable")

    def test_client_tick_arrival_names_an_absent_open_loop_report(self):
        self.assertEqual(profiles.client_tick_arrival({})["status"], "unavailable")


if __name__ == "__main__":
    unittest.main()

class PerfWindowTests(unittest.TestCase):
    """Counter and receipt guards only; they do not measure the cost of region attribution."""

    def test_counters_refuse_a_multiplexed_or_uncounted_event(self):
        # Host-verified line shape (perf-window-host-check.log:97): value,unit,event,run,percent,…
        text = ("11856655,,cycles,2426573,100.00,,\n"
                "<not counted>,,ls_dmnd_fills_from_sys.all,0,0.00,,\n"
                "123,,instructions,999,40.10,,\n"
                "nonsense line\n")
        with subprocess.Popen([sys.executable, "-c",
                               f"import sys; print({text!r}, end='', file=sys.stderr)"],
                              stderr=subprocess.PIPE, text=True) as started:
            receipt = profiles.finish_perf_window(started, {"resident_requested": 300}, 0, 10**9)
        counters = receipt["events"]
        self.assertIn("cycles", counters, receipt.get("reason"))
        self.assertEqual(counters["cycles"], {"count": 11856655, "running_percent": 100.0})
        self.assertEqual(counters["ls_dmnd_fills_from_sys.all"]["status"], "unavailable")
        self.assertIn("value", counters["ls_dmnd_fills_from_sys.all"]["reason"])
        self.assertEqual(counters["instructions"]["status"], "unavailable")
        self.assertIn("multiplexed", counters["instructions"]["reason"])
        self.assertNotIn("nonsense line", counters)
        self.assertNotIn("fills_per_resident", receipt)
        self.assertNotIn("fills_per_resident_per_second", receipt)

    def test_the_window_block_divides_fills_by_the_resident_population(self):
        with subprocess.Popen(
                [sys.executable, "-c",
                 "import sys; print('900,,ls_dmnd_fills_from_sys.all,1000,100.00,,', file=sys.stderr)"],
                stderr=subprocess.PIPE, text=True) as started:
            block = profiles.finish_perf_window(started, {"resident_requested": 300}, 0, 2 * 10**9)
        self.assertEqual(block["status"], "measured")
        self.assertEqual(block["window_seconds"], 2.0)
        self.assertEqual(block["fills_per_resident"], 3.0)
        self.assertEqual(block["fills_per_resident_per_second"], 1.5)

    def test_a_missing_perf_is_a_named_unavailable(self):
        started = profiles.start_perf_window(os.getpid(), 1.0, perf="perf-does-not-exist-xyz")
        self.assertEqual(started["status"], "unavailable")
        self.assertIn("could not start", started["reason"])
        self.assertEqual(profiles.finish_perf_window(None, {"resident_requested": 1}, 0, 1)["status"],
                         "unavailable")
