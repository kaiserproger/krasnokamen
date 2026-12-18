"""The per-row civilization signals: each goes red on its row's symptom and green on the fix.

Every case feeds the *same* function the live `civilization-seed-qa` gate feeds, with the
observation the row's own report documents (its `source`: a sprint series of the client's
dialog body, storage totals or resident census). The ref that a row registers
is then read through the ledger's own path: `regressions.is_graphical_ref` must accept
`harness:civilization-seed-qa:<signal>` and `regressions._profile_verdict` must reject a
False verdict and accept a True one.
"""

from __future__ import annotations

import unittest

from tools.harness import regressions
from tools.harness.backends import civ_row_signals as signals

DAY = signals.DAY
ANCHOR = [132, 76, -215]


def sprint(ticks: int, *, storage: dict[str, int] | None = None, projects: list[dict] | None = None,
           dialog: list[str] | None = None, entities: list[dict] | None = None,
           revision: int = 15) -> dict:
    return {"ticks": ticks, "census_server_tick": ticks, "revision": revision, "storage": storage or {},
            "projects": projects or [], "dialog": dialog or [],
            "entities": entities or [], "anchor": ANCHOR}


def villagers(*offsets: tuple[float, float, float]) -> list[dict]:
    return [{"entity_type": "minecraft:villager", "x": ANCHOR[0] + dx,
             "y": ANCHOR[1], "z": ANCHOR[2] + dz, "profession": "minecraft:none"}
            for dx, _, dz in offsets]


def house(done: int = 0, total: int = 60, phase: str = "Prepared") -> dict:
    return {"blueprint": "house", "level": 1, "phase": phase, "done": done, "total": total,
            "origin": [140, 76, -215]}


class RowSignalTest(unittest.TestCase):
    """One pre-fix symptom and one fixed observation per row."""

    def assert_red_green(self, name: str, red: list[dict], green: list[dict]) -> None:
        self.assertIn(name, signals.SIGNALS)
        self.assertTrue(signals.ROWS[name].isupper(), name)
        self.assertIs(signals.SIGNALS[name](red), False, f"{name}: the row's symptom must read False")
        self.assertIs(signals.SIGNALS[name](green), True, f"{name}: the fix must read True")

    def test_lumberjack_delivers_logs_within_a_day(self):
        """CIV-SEED24-CROSS-VILLAGE-TREE-SWEEP: 62 logs carried, 0 delivered for a day."""
        red = [sprint(0, storage={"minecraft:oak_log": 32}, projects=[house()]),
               sprint(DAY // 2, storage={"minecraft:oak_log": 32}, projects=[house()]),
               sprint(DAY, storage={"minecraft:oak_log": 32}, projects=[house()])]
        green = [*red[:2], sprint(DAY, storage={"minecraft:oak_log": 44}, projects=[house(done=6)])]
        self.assert_red_green("lumberjack_delivers_logs_within_a_day", red, green)

    def test_first_farm_gets_seeds_from_cleared_ground(self):
        """The real card—not the Status summary—supplies the full-day Farm stall."""
        waiting = ["Active projects: 0/8", "Pending orders: 1/8", "Head: Farm L1",
                   "Pending #1: Farm L1 · not enough: minecraft:wheat_seeds x12"]
        pending = {"no_farm_at_claim": True, "farm_certified": False, "dialog": waiting}
        red = [{**sprint(tick), **pending, "farm_seed_card": "Wheat Seeds ×12\nneeds a farm"}
               for tick in (0, DAY // 2, DAY)]
        funded = {**sprint(DAY, storage={"minecraft:wheat_seeds": 12}), **pending}
        completed = {**sprint(DAY + 300), **pending, "farm_certified": True,
                     "authored_farm": {"wheat": []}}
        green = [*red[:-1], funded, completed]
        self.assert_red_green("first_farm_gets_seeds_from_cleared_ground", red, green)
        observe = signals.first_farm_gets_seeds_from_cleared_ground
        self.assertIsNone(observe(green[:-1]), "funded, but still no resident-built Farm")
        for reason in ("waiting for a meadow search", "no suitable meadow found; bring seeds to storage",
                       "meadow clearing needs a free builder", "meadow clearing needs a free project slot",
                       "collecting seeds by clearing grass"):
            with self.subTest(reason=reason):
                observations = [{**row, "farm_seed_card": "Wheat Seeds ×12\n" + reason} for row in red]
                self.assertIsNone(observe(observations), "no circular source reported")
                self.assertIsNone(observe([*observations, funded]), "funding is not certification")
                self.assertIs(observe([*observations[:2], funded, completed]), True)
                partial = {**observations[0], "storage": {"minecraft:wheat_seeds": 3},
                           "farm_seed_card": "Wheat Seeds ×9\n" + reason}
                self.assertIs(observe([partial, funded, completed]), True)
        self.assertIsNone(observe([*green[:-2], {**funded, "storage": {"minecraft:wheat_seeds": 11}},
                                   completed]), "11 seeds cannot pay the bill")
        self.assertIsNone(observe([*green[:-2], {**completed, "storage": funded["storage"]}]),
                          "stock after certification cannot fund the first Farm")
        planted = {**completed, "authored_farm": {"wheat": [(x, 76, -215) for x in range(12)]}}
        self.assertIs(observe([*red[:-1], planted]), True, "all 12 authored wheat cells paid the bill")
        self.assertIsNone(observe([*red[:-1], {**red[-1], "storage": None}]))
        self.assertIsNone(observe([{**row, "no_farm_at_claim": False} for row in green]),
                          "an adopted farm can supply seeds")
        for missing in (None, "Wheat Seeds ×12"):
            with self.subTest(card=missing):
                gap = {**red[1], "farm_seed_card": missing}
                self.assertIsNone(observe([red[0], gap, red[2]]), "a missing node breaks the stall")
                self.assertIsNone(observe([{**red[0], "farm_seed_card": missing}, funded, planted]),
                                  "an unobserved shortage cannot turn green")
        self.assertIsNone(observe([{"tick": 0, "seeds_shortage": {"body": red[0]["farm_seed_card"]}},
                                   {"tick": DAY, "authored_farm": planted["authored_farm"]}]),
                          "the focused diagnostic is not a canonical observation")

    def test_wool_shortage_stays_red_from_the_recorded_day(self):
        waiting = ["House L1 · Waiting for materials", "White Wool 0/4 — awaiting production"]
        rows = [sprint(tick, dialog=waiting, entities=villagers((1, 0, 0), (2, 0, 1)))
                for tick in (0, DAY // 2, DAY)]
        self.assertIs(signals.wool_reaches_a_wool_bill_without_a_shepherd(rows), False)

    def test_wool_stock_without_worker_custody_does_not_prove_shearing(self):
        name = "wool_reaches_a_wool_bill_without_a_shepherd"
        waiting = ["House L1 · Waiting for materials", "White Wool 0/4 — awaiting production"]
        stock = {"minecraft:white_wool": 4}
        miner = {**villagers((1, 0, 0))[0], "profession": "minecraft:mason"}
        for label, rows in {
            "preexisting stock and no bill": [sprint(0, storage=stock)],
            "bill with only unemployed residents": [
                sprint(0, dialog=waiting, entities=villagers((1, 0, 0))),
                sprint(DAY, dialog=waiting, storage=stock, entities=villagers((1, 0, 0))),
            ],
            "later stock with an unrelated employed resident": [
                sprint(0, dialog=waiting, entities=[miner]),
                sprint(DAY, dialog=waiting, storage=stock, entities=[miner]),
            ],
        }.items():
            with self.subTest(label=label):
                verdict = signals.evaluate({"sprints": rows})[name]
                with self.assertRaises(regressions.VerdictNotMet) as missing:
                    regressions._profile_verdict({"details": {"verdicts": {name: verdict}}},
                                                 "civilization-seed-qa", name)
                self.assertIsNone(missing.exception.value)

    def test_funded_project_advances_within_a_day(self):
        """CIVILIZATION-FUNDED-PLANNER-IDLE: revision 15, cursor 0 through the funded interval."""
        red = [sprint(0, projects=[house()], revision=15),
               sprint(DAY // 2, projects=[house()], revision=15),
               sprint(DAY, projects=[house()], revision=15)]
        green = [*red[:2], sprint(DAY, projects=[house(done=5, phase="Building")], revision=16)]
        self.assert_red_green("funded_project_advances_within_a_day", red, green)
        observe = signals.funded_project_advances_within_a_day
        progressed = house(done=5, phase="Building")
        self.assertIs(observe([*red[:2], sprint(DAY, projects=[progressed], revision=15)]), True)
        other_lot = {**progressed, "origin": [141, 76, -215]}
        other_level = {**progressed, "level": 2}
        road = {**house(), "blueprint": "road"}
        cases = {
            "already worked": [sprint(0, projects=[progressed], revision=16),
                               sprint(300, projects=[progressed], revision=17)],
            "other lot": [red[0], sprint(300, projects=[other_lot], revision=16)],
            "other level": [red[0], sprint(300, projects=[other_level], revision=16)],
            "street work": [sprint(0, projects=[road]),
                            sprint(300, projects=[{**road, "done": 5}], revision=16)],
            "disappeared": [red[0], sprint(DAY // 2), red[-1]],
            "after deadline": [red[0], sprint(DAY + 1, projects=[progressed], revision=16)],
        }
        for case, rows in cases.items():
            with self.subTest(case=case):
                self.assertIsNone(observe(rows))

    def test_no_worker_stranded_past_the_simulated_boundary(self):
        """CIVILIZATION-INACTIVE-SHEEP-TARGET: a resident 70 blocks out, no wool, for a day."""
        far = villagers((70, 0, 0))
        red = [sprint(0, entities=far), sprint(DAY // 2, entities=far), sprint(DAY, entities=far)]
        green = [*red[:2], sprint(DAY, storage={"minecraft:white_wool": 2},
                                  entities=villagers((3, 0, 0)))]
        self.assert_red_green("no_worker_stranded_past_the_simulated_boundary", red, green)

    def test_mixed_wood_load_reaches_storage(self):
        """CIVILIZATION-MIXED-LOG-HAUL-STARVATION: only founding oak for a day; 61 birch carried."""
        red = [sprint(0, storage={"minecraft:oak_log": 32}, projects=[house()]),
               sprint(DAY // 2, storage={"minecraft:oak_log": 32}, projects=[house()]),
               sprint(DAY, storage={"minecraft:oak_log": 32}, projects=[house()])]
        line = ("INFO settlement_audit: settlement_mixed_log_haul_deposited settlement=1 "
                "worker=63c408b1-cd3f-7e58-72ae-41317235751d logs=67 tick=24000")
        event = signals.mixed_log_haul_audit(line)
        self.assertEqual(event, {"settlement": 1, "worker": "63c408b1-cd3f-7e58-72ae-41317235751d",
                                 "logs": 67, "tick": DAY})
        self.assertIsNone(signals.mixed_log_haul_audit(line.replace("logs=67", "logs=22")))
        green = [*red[:2], {**sprint(DAY, storage={"minecraft:oak_log": 38, "minecraft:birch_log": 61},
                                     projects=[house(done=2)]), "mixed_log_hauls": [event]}]
        self.assert_red_green("mixed_wood_load_reaches_storage", red, green)

    def test_mixed_wood_stock_without_a_mixed_delivery_is_not_proof(self):
        name = "mixed_wood_load_reaches_storage"
        oak = {"minecraft:oak_log": 32}
        mixed = {"minecraft:oak_log": 38, "minecraft:birch_log": 61}
        for label, rows in {
            "two independent jobs": [sprint(0, storage=oak, projects=[house()]),
                                     sprint(DAY, storage=mixed, projects=[house(done=2)])],
            "pre-existing stock": [sprint(0, storage=mixed, projects=[house()])],
            "unobserved bank": [sprint(0, storage=oak, projects=[house()]),
                               {**sprint(DAY, projects=[house()]), "storage": None}],
        }.items():
            with self.subTest(label=label):
                verdict = signals.evaluate({"sprints": rows})[name]
                with self.assertRaises(regressions.VerdictNotMet) as missing:
                    regressions._profile_verdict({"details": {"verdicts": {name: verdict}}},
                                                 "civilization-seed-qa", name)
                self.assertIsNone(missing.exception.value)

    def test_natural_forest_site_is_felled_and_housing_grows(self):
        """CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION: a House order waits; 185 lots, none free."""
        waiting = ["Active projects: 0/8", "Pending orders: 1/8", "Head: House L1",
                   "Pending #1: House L1 · not enough"]
        red = [sprint(0, dialog=waiting, storage={"minecraft:oak_log": 32}),
               sprint(DAY // 2, dialog=waiting, storage={"minecraft:oak_log": 32}),
               sprint(DAY, dialog=waiting, storage={"minecraft:oak_log": 32})]
        self.assertIs(signals.natural_forest_site_is_felled_and_housing_grows(red), False)

    def test_housing_and_logs_without_same_lot_felling_are_not_proof(self):
        name = "natural_forest_site_is_felled_and_housing_grows"
        waiting = ["Active projects: 0/8", "Pending orders: 1/8",
                   "Head: House L1", "Pending #1: House L1 · not enough"]
        bank = {"minecraft:oak_log": 32}
        rich = {"minecraft:oak_log": 48}
        queued = sprint(0, dialog=waiting, storage=bank)
        admitted = sprint(DAY // 2, storage=bank, projects=[house()])
        worked = sprint(DAY, storage=bank, projects=[house(done=4, phase="Building")])
        for label, rows in {
            "existing house and unrelated logs": [sprint(0, storage=bank, projects=[house()]),
                                                  {**worked, "storage": rich}],
            "unrelated storage project": [queued, sprint(DAY // 2, storage=rich, projects=[
                {**house(done=4), "blueprint": "storage"}])],
            "logs arrive after construction": [queued, admitted, worked,
                                               {**worked, "ticks": DAY + 3000, "storage": rich}],
            "logs arrive in time but source is unobserved": [
                queued, {**admitted, "storage": rich}, {**worked, "storage": rich}],
        }.items():
            with self.subTest(label=label):
                verdict = signals.evaluate({"sprints": rows})[name]
                with self.assertRaises(regressions.VerdictNotMet) as missing:
                    regressions._profile_verdict({"details": {"verdicts": {name: verdict}}},
                                                 "civilization-seed-qa", name)
                self.assertIsNone(missing.exception.value)

    def test_street_completion_releases_the_builder(self):
        """A committed road must release its own builder and later work must advance."""
        builder = "63c408b1-cd3f-7e58-72ae-41317235751d"
        def entity(role, uuid=builder):
            return {"entity_uuid": uuid, "received_metadata": {
                "2": {"kind": "optional_component", "value": f"Ирина · {role} · работа"}}}
        def completion(role, uuid=builder):
            return {"settlement": 1, "structure": "settlement-1-42", "blueprint": "road",
                    "origin": [132, 76, -215], "builder": uuid, "role": role,
                    "tick": 1, "game_time": 1}
        bank = {"minecraft:oak_log": 32}
        stalled = house(done=0)
        before = sprint(0, entities=[entity("строитель")], storage=bank)
        cut = {**sprint(1, projects=[stalled], storage=bank),
               "street_completions": [completion("None")]}
        changed = sprint(DAY // 2, projects=[stalled], storage=bank,
                         entities=[entity("безработный")])
        advanced = sprint(DAY, projects=[{**stalled, "done": 3, "phase": "Building"}],
                          storage=bank, entities=[entity("безработный")])
        red = [before, {**cut, "street_completions": [completion("Builder")]}]
        green = [before, cut, changed, advanced]
        self.assert_red_green("street_completion_releases_the_builder", red, green)
        observe = signals.street_completion_releases_the_builder
        with self.subTest(case="old work is flat"):
            self.assertIs(observe([before, red[1], changed, sprint(DAY, projects=[stalled],
                          storage=bank, entities=[entity("безработный")])]), False)
        with self.subTest(case="released builder but full-day flat work and stock"):
            self.assertIs(observe([before, cut, changed,
                          sprint(DAY + 1, projects=[stalled], storage=bank,
                                 entities=[entity("безработный")])]), False)
        cases = {
            "other lot": sprint(DAY, projects=[{**stalled, "done": 3, "origin": [141, 76, -215]}],
                                storage=bank, entities=[entity("безработный")]),
            "other level": sprint(DAY, projects=[{**stalled, "done": 3, "level": 2}],
                                  storage=bank, entities=[entity("безработный")]),
            "stock only": sprint(DAY, projects=[stalled], storage={"minecraft:oak_log": 33},
                                 entities=[entity("безработный")]),
            "bank not observed": {**sprint(DAY, projects=[stalled],
                                           entities=[entity("безработный")]), "storage": None},
            "unchanged label": sprint(DAY, projects=[{**stalled, "done": 3}],
                                      storage=bank, entities=[entity("строитель")]),
            "different resident": sprint(DAY, projects=[{**stalled, "done": 3}], storage=bank,
                                         entities=[entity("безработный", "other")]),
        }
        for case, row in cases.items():
            with self.subTest(case=case):
                self.assertIsNone(observe([before, cut, row]))
        for event in (completion(None), completion("None", None)):
            with self.subTest(event=event):
                self.assertIsNone(observe([before, {**cut, "street_completions": [event]}, advanced]))

    def test_released_builder_without_continuously_observed_work_is_not_a_stall(self):
        """Seed 24: Elena was released; no nonstreet work was observed during the alleged stall."""
        builder = "12939df5-e2f9-8f90-58e3-633b775db4b9"
        bank = {"minecraft:oak_log": 32}

        def resident(role):
            return {"entity_uuid": builder, "received_metadata": {
                "2": {"kind": "optional_component", "value": f"Елена · {role} · работа"}}}

        before = sprint(1764, entities=[resident("строитель")], storage=bank)
        event = {"settlement": 1, "structure": "settlement-1-2", "blueprint": "road",
                 "origin": [130, 76, -218], "builder": builder, "role": "None",
                 "tick": 2208, "game_time": 2208}
        for case, projects in {
            "only street work": ([{**house(), "blueprint": "road"}], [], []),
            "work first observed later": ([], [house()], [house()]),
            "work missing midway": ([house()], [], [house()]),
            "different lot midway": ([house()], [{**house(), "origin": [141, 76, -215]}], [house()]),
        }.items():
            with self.subTest(case=case):
                cut = {**sprint(2270, projects=projects[0], storage=bank,
                                entities=[resident("безработный")]),
                       "street_completions": [event]}
                middle = sprint(10155, projects=projects[1], storage=bank)
                end = sprint(26315, projects=projects[2], storage=bank)
                self.assertIsNone(signals.street_completion_releases_the_builder([before, cut, middle, end]))

    def test_committed_furnace_after_the_street_is_nonstreet_progress(self):
        uuid = "63c408b1-cd3f-7e58-72ae-41317235751d"
        def villager(role):
            return {"entity_uuid": uuid, "received_metadata": {
                "2": {"kind": "optional_component", "value": f"Ирина · {role} · работа"}}}
        street = {"settlement": 1, "structure": "settlement-1-42", "blueprint": "road",
                  "origin": [132, 76, -215], "builder": uuid, "role": "None",
                  "tick": 10, "game_time": 10}
        furnace = {"settlement": 1, "structure": "settlement-1-43", "blueprint": "furnace",
                   "origin": [133, 76, -215], "builder": uuid, "role": "None",
                   "tick": 12, "game_time": 12}
        before = sprint(5, entities=[villager("строитель")])
        cut = {**sprint(11), "street_completions": [street]}
        later = {**sprint(20, entities=[villager("безработный")]), "street_completions": [furnace]}
        observe = signals.street_completion_releases_the_builder
        self.assertIs(observe([before, cut, later]), True)
        with self.subTest(case="completion and fresh client role in the same sample"):
            combined = {**sprint(20, entities=[villager("безработный")]),
                        "street_completions": [street, furnace]}
            self.assertIs(observe([before, combined]), True)
        with self.subTest(case="event after pre-census fence"):
            self.assertIsNone(observe([before, {**combined, "census_server_tick": 9}]))
        with self.subTest(case="missing pre-census fence"):
            self.assertIsNone(observe([before, {**combined, "census_server_tick": None}]))
        for fence in (11, 12):
            with self.subTest(case=f"furnace at or after census fence {fence}"):
                self.assertIsNone(observe([before, {**combined, "census_server_tick": fence}]))
        first_changed = sprint(11, entities=[villager("безработный")])
        for later_role in ([], [villager("строитель")]):
            with self.subTest(case="later furnace without matching role", entities=later_role):
                delayed = {**sprint(20, entities=later_role), "street_completions": [furnace]}
                self.assertIsNone(observe([before, cut, first_changed, delayed]))
                end = sprint(DAY + 11, entities=later_role)
                self.assertIsNone(observe([before, cut, first_changed, delayed, end]))
        for name, bad in {
            "old": {**furnace, "game_time": 9},
            "same tick": {**furnace, "game_time": 10},
            "other settlement": {**furnace, "settlement": 2},
            "foreign builder": {**furnace, "builder": "12939df5-e2f9-8f90-58e3-633b775db4b9"},
            "same structure": {**furnace, "structure": street["structure"]},
            "missing structure": {**furnace, "structure": ""},
            "missing origin": {**furnace, "origin": None},
            "exact day": {**furnace, "game_time": 10 + DAY},
            "after day": {**furnace, "game_time": 11 + DAY},
            "street completion": {**furnace, "blueprint": "road"},
        }.items():
            with self.subTest(case=name):
                self.assertIsNone(observe([before, cut, {**later, "street_completions": [bad]}]))

    def test_street_completion_audit_distinguishes_unknown_from_unemployed(self):
        uuid = "63c408b1-cd3f-7e58-72ae-41317235751d"
        line = ("INFO settlement_audit: settlement_infra_completed settlement=1 "
                "structure=settlement-1-42 blueprint=road origin=[132, 76, -215] "
                f"builder=Some({uuid}) role=Some(None) tick=42 game_time=41")
        event = signals.street_completion_audit(line)
        self.assertEqual(event["builder"], uuid)
        self.assertEqual(event["role"], "None")
        self.assertIsNone(signals.street_completion_audit(
            line.replace("settlement_infra_completed", "settlement_site_withdrawn")))
        self.assertIsNone(signals.street_completion_audit(line.replace("builder=Some(", "builder=(")))
        self.assertIsNone(signals.street_completion_audit(line.replace("role=Some(None)", "role=unknown")))
        self.assertIsNone(signals.street_completion_audit(line.replace("tick=42", "tick=bad")))

    def test_unobserved_is_not_evidence(self):
        """A surface the run never recorded answers None, never red."""
        for name in signals.SIGNALS:
            self.assertIsNone(signals.SIGNALS[name]([]), name)


class RegisteredRefTest(unittest.TestCase):
    """The ledger reads a row's `harness:civilization-seed-qa:<signal>` exactly this way."""

    def test_every_signal_is_a_graphical_profile_ref(self):
        for name in signals.SIGNALS:
            ref = f"harness:civilization-seed-qa:{name}"
            self.assertTrue(regressions.is_graphical_ref(ref), ref)

    def test_a_false_verdict_is_red_and_a_true_one_passes(self):
        for name in signals.SIGNALS:
            red = {"details": {"verdicts": {name: False}}}
            with self.assertRaises(regressions.VerdictNotMet) as caught:
                regressions._profile_verdict(red, "civilization-seed-qa", name)
            self.assertIs(caught.exception.value, False, name)
            regressions._profile_verdict({"details": {"verdicts": {name: True}}},
                                         "civilization-seed-qa", name)
            # None (never observed) is "not evidence", never red.
            with self.assertRaises(regressions.VerdictNotMet) as missing:
                regressions._profile_verdict({"details": {"verdicts": {name: None}}},
                                             "civilization-seed-qa", name)
            self.assertIsNone(missing.exception.value, name)

    def test_unknown_signal_is_refused(self):
        with self.assertRaises(ValueError):
            regressions._profile_command("civilization-seed-qa", "not_a_row_signal")


if __name__ == "__main__":
    unittest.main()
