"""One named real-client assertion per open civilization ledger row.

`civilization-seed-qa` already records, once per sprint, the settlement's own dialogs and
the client's received entities: Construction status and material cards, storage totals,
the building list and the resident census. Each function
here turns those records into the verdict a row registers as
`harness:civilization-seed-qa:<signal name>`.

The rules are pure functions of the recorded sprints, so the same code the live gate runs
can be driven with a recorded pre-fix observation (the row's own numbers) and with the fixed
one: `test_civ_row_signals` watches every signal go red on the row's symptom and green on
the recovery. A signal answers `None` when its surface was not observed, which the ledger
reads as "not evidence" and never as red.

False is therefore only ever the row's documented symptom, never "no progress yet":
every stall rule needs a full game day of unchanged observation (`DAY` ticks) *and* the
row's own qualifier (a funded house waiting on logs, a Farm naming 0 wheat seeds, a
prepared project whose revision never moves, a worker past the simulated boundary, ...).
"""

from __future__ import annotations

import re
from typing import Any

# One complete day/night cycle: a settlement that has not moved in this long is stalled,
# not merely between work shifts (the scenario's own STALL_TICKS).
DAY = 24000
# The client's simulation-boundary proxy: entities past this horizontal distance are
# outside every loaded/simulated window the gate observes.
SIMULATED_RADIUS = 64

# Food/seed/wool/log item prefixes the signals read from the storage totals.
LOG_ITEM = re.compile(r"(?:^|:)(?:\w+_)?log$")
WOOD_SPECIES = re.compile(r"(?:^|:)(\w+)_log$")

STREET_BLUEPRINTS = frozenset({"road", "lamp", "meadow"})
HOUSE_BLUEPRINTS = frozenset({"house", "storage"})


def _sprints(observation: dict[str, Any]) -> list[dict[str, Any]]:
    rows = observation.get("sprints") if isinstance(observation, dict) else None
    return [row for row in rows or [] if isinstance(row, dict)]


def _ticks(row: dict[str, Any]) -> int | None:
    value = row.get("ticks")
    return value if isinstance(value, int) else None


def _days(rows: list[dict[str, Any]]) -> list[list[dict[str, Any]]]:
    """Every maximal run of sprints that spans at least one game day, in order.

    A run is maximal so a stall interrupted by an observation gap is judged on the
    samples that exist; the caller's predicate must hold on every sample.
    """
    out = []
    start = None
    for index, row in enumerate(rows):
        ticks = _ticks(row)
        if ticks is None:
            continue
        if start is None:
            start = index
            continue
        first = _ticks(rows[start])
        if first is not None and ticks - first >= DAY:
            out.append(rows[start:index + 1])
    return out


def _storage(row: dict[str, Any]) -> dict[str, int]:
    totals = row.get("storage")
    if not isinstance(totals, dict):
        return {}
    return {str(item): int(count) for item, count in totals.items()
            if isinstance(count, int)}


def _count(storage: dict[str, int], pattern: re.Pattern[str]) -> int:
    return sum(count for item, count in storage.items() if pattern.search(item))


def _logs(storage: dict[str, int]) -> int:
    return _count(storage, LOG_ITEM)


def _projects(row: dict[str, Any]) -> list[dict[str, Any]]:
    projects = row.get("projects")
    return [project for project in projects or [] if isinstance(project, dict)]


def _waiting(row: dict[str, Any]) -> str:
    """The Construction status body the client received, lower-cased for token checks."""
    body = row.get("dialog")
    if isinstance(body, str):
        return body.lower()
    if isinstance(body, list):
        return "\n".join(str(line) for line in body).lower()
    return ""


def _blueprint(project: dict[str, Any]) -> str:
    return str(project.get("blueprint") or "")


def _done(project: dict[str, Any]) -> int:
    value = project.get("done")
    return value if isinstance(value, int) else 0


def _total(project: dict[str, Any]) -> int:
    value = project.get("total")
    return value if isinstance(value, int) else 0


def _phase(project: dict[str, Any]) -> str:
    return str(project.get("phase") or "").lower()


def _complete(project: dict[str, Any]) -> bool:
    total = _total(project)
    return total > 0 and _done(project) >= total


def _resident_positions(row: dict[str, Any]) -> list[tuple[float, float, float]]:
    out = []
    for entity in row.get("entities") or []:
        if not isinstance(entity, dict) or entity.get("entity_type") != "minecraft:villager":
            continue
        try:
            out.append((float(entity["x"]), float(entity["y"]), float(entity["z"])))
        except (KeyError, TypeError, ValueError):
            continue
    return out


def _anchor(row: dict[str, Any]) -> tuple[float, float, float] | None:
    value = row.get("anchor")
    if isinstance(value, (list, tuple)) and len(value) == 3:
        try:
            return (float(value[0]), float(value[1]), float(value[2]))
        except (TypeError, ValueError):
            return None
    return None


def _logs_flat_over_a_day(rows: list[dict[str, Any]], *, require_project: bool = True) -> bool:
    """The row's lumber stall: a funded house/storage project waits a full day with no
    delivered log beyond the founding deposit."""
    for run in _days(rows):
        if require_project and not any(
                _blueprint(project) in HOUSE_BLUEPRINTS and not _complete(project)
                for row in run for project in _projects(row)):
            continue
        baseline = _logs(_storage(run[0]))
        if baseline <= 0:
            continue
        if all(_logs(_storage(row)) <= baseline for row in run):
            return True
    return False


# --- the signals -------------------------------------------------------------------

def lumberjack_delivers_logs_within_a_day(rows: list[dict[str, Any]]) -> bool | None:
    """CIV-SEED24-CROSS-VILLAGE-TREE-SWEEP: a lumberjack's tree reaches the settlement's
    storage. Red: a funded house/storage project waits a full day while storage never
    gains a log past the founding deposit (the sweep walked 85 blocks past a tree 5.5
    blocks away and carried the load until the shift ended)."""
    if not rows:
        return None
    baseline = _logs(_storage(rows[0]))
    if any(_logs(_storage(row)) > baseline for row in rows[1:]):
        return True
    if _logs_flat_over_a_day(rows):
        return False
    return None


_FIRST_FARM_SEEDS = 12
_SEED_CARD = re.compile(r"(?m)^Wheat Seeds ×([1-9][0-9]*)\n(needs a farm|awaiting production)$")


def first_farm_gets_seeds_from_cleared_ground(rows: list[dict[str, Any]]) -> bool | None:
    """The first Farm's 12 seeds come from clearing plants, not from another farm."""
    start = None
    observed_card = False
    seed_peak = 0
    farm_seen = False
    for row in rows:
        tick = _ticks(row)
        if tick is None or row.get("no_farm_at_claim") is not True:
            start = None
            continue
        storage = row.get("storage")
        seeds = storage.get("minecraft:wheat_seeds", 0) if isinstance(storage, dict) else None
        farm_certified = row.get("farm_certified")
        if not farm_seen and farm_certified is False and seeds is not None:
            seed_peak = max(seed_peak, seeds)
            card = _SEED_CARD.search(row.get("farm_seed_card") or "")
            if card is not None and int(card[1]) <= _FIRST_FARM_SEEDS:
                observed_card = True
                if seeds == 0 and int(card[1]) == _FIRST_FARM_SEEDS and card[2] == "needs a farm":
                    start = tick if start is None else start
                    if tick - start >= DAY:
                        return False
                    continue
        start = None
        if farm_certified is True:
            farm_seen = True
            farm = row.get("authored_farm")
            # A completed authored Farm plus 12 seeds in the bank before any Farm,
            # or all 12 seed-consuming wheat cells received at the authored site.
            if observed_card and farm and (seed_peak >= _FIRST_FARM_SEEDS
                                           or len(farm["wheat"]) == _FIRST_FARM_SEEDS):
                return True
    return None


def wool_reaches_a_wool_bill_without_a_shepherd(rows: list[dict[str, Any]]) -> bool | None:
    """Detect a day-long wool shortage. Stock alone cannot identify who sheared it."""
    if not rows:
        return None

    def not_a_shepherd(row: dict[str, Any]) -> bool:
        return not any("shepherd" in str(entity.get("profession") or "").lower()
                       for entity in row.get("entities") or []
                       if isinstance(entity, dict) and entity.get("entity_type") == "minecraft:villager")

    for run in _days(rows):
        stalled = all(
            re.search(r"(?:^|\s)wool\b.*\b0/", _waiting(row))
            and _count(_storage(row), re.compile(r"(?:^|:)(?:\w+_)?wool$")) == 0
            and not_a_shepherd(row)
            for row in run)
        if stalled:
            return False
    return None


def funded_project_advances_within_a_day(rows: list[dict[str, Any]]) -> bool | None:
    """A funded non-street project moves from zero work within one game day."""
    from .village_autonomy_qa import _project_key

    waiting = {}
    advanced = False
    for row in rows:
        previous, waiting = waiting, {}
        tick, revision = _ticks(row), row.get("revision")
        if tick is None:
            continue
        for project in _projects(row):
            if (_blueprint(project) in STREET_BLUEPRINTS
                    or _phase(project) not in ("prepared", "building")):
                continue
            key = (_project_key(project), _total(project))
            since, unchanged_since, previous_revision = previous.get(key, (tick, tick, revision))
            if _done(project) > 0:
                # The structure ledger can advance without changing the town revision.
                advanced |= 0 < tick - since <= DAY
                continue
            if revision is None or revision != previous_revision:
                unchanged_since = tick
            elif tick - unchanged_since >= DAY:
                return False
            waiting[key] = (since, unchanged_since, revision)
    return True if advanced else None


def no_worker_stranded_past_the_simulated_boundary(rows: list[dict[str, Any]]) -> bool | None:
    """CIVILIZATION-INACTIVE-SHEEP-TARGET: nobody walks to a sheep beyond the simulation
    distance. Red: for a full day a resident stands more than 64 blocks from the anchor
    while no wool arrives (the row's worker stranded at the inactive boundary)."""
    if not rows:
        return None

    def stranded(row: dict[str, Any]) -> bool:
        anchor = _anchor(row)
        if anchor is None:
            return False
        return any(((x - anchor[0]) ** 2 + (z - anchor[2]) ** 2) ** 0.5 > SIMULATED_RADIUS
                   for x, _, z in _resident_positions(row))

    for run in _days(rows):
        stalled = all(
            stranded(row)
            and _count(_storage(row), re.compile(r"(?:^|:)(?:\w+_)?wool$")) == 0
            for row in run)
        if stalled:
            return False
    if any(_count(_storage(row), re.compile(r"(?:^|:)(?:\w+_)?wool$")) > 0 for row in rows):
        return True
    return None


_MIXED_LOG_HAUL = re.compile(
    r"\bsettlement_audit:\s+settlement_mixed_log_haul_deposited settlement=(\d+) "
    r"worker=([0-9a-f-]{36}) logs=(\d+) tick=(\d+)\b"
)


def mixed_log_haul_audit(line: str) -> dict[str, Any] | None:
    """A single worker's completed transfer from carry to registered storage."""
    match = _MIXED_LOG_HAUL.search(line)
    if not match or int(match[3]) < 64:
        return None
    return {"settlement": int(match[1]), "worker": match[2], "logs": int(match[3]),
            "tick": int(match[4])}


def mixed_wood_load_reaches_storage(rows: list[dict[str, Any]]) -> bool | None:
    """Storage totals cannot distinguish a mixed haul from separate deliveries."""
    def species(row: dict[str, Any]) -> set[str]:
        return {match[1] for item, count in _storage(row).items()
                if count > 0 and (match := WOOD_SPECIES.search(item))}

    for run in _days(rows):
        waiting = any(_blueprint(project) in HOUSE_BLUEPRINTS and not _complete(project)
                      for row in run for project in _projects(row))
        if waiting and all(isinstance(row.get("storage"), dict) and len(species(row)) <= 1
                           and not row.get("mixed_log_hauls") for row in run):
            return False
    return True if any(row.get("mixed_log_hauls") for row in rows) else None


def natural_forest_site_is_felled_and_housing_grows(rows: list[dict[str, Any]]) -> bool | None:
    """CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION: a natural forest lot is felled into
    storage and a house then rises. Red: a queued House order waits a full day with no
    house project and no log delivered past the founding deposit (185 lots, none free)."""
    if not rows:
        return None
    for run in _days(rows):
        pending_house = all("pending" in _waiting(row) and "house" in _waiting(row)
                            for row in run)
        no_house = all(not any(_blueprint(project) in HOUSE_BLUEPRINTS
                               for project in _projects(row)) for row in run)
        baseline = _logs(_storage(run[0]))
        flat = all(_logs(_storage(row)) <= baseline for row in run)
        if pending_house and no_house and flat:
            return False
    for row in rows:
        if (_logs(_storage(row)) > _logs(_storage(rows[0]))
                and any(_blueprint(project) in HOUSE_BLUEPRINTS and _done(project) > 0
                        for project in _projects(row))):
            return True
    return None


_STREET_COMPLETION = re.compile(
    r"\bsettlement_audit:\s+settlement_infra_completed "
    r"settlement=(\d+) structure=(\S+) blueprint=(\S+) "
    r"origin=\[(-?\d+), (-?\d+), (-?\d+)\] "
    r"builder=(None|Some\([0-9a-f-]{36}\)) "
    r"role=(None|Some\([A-Za-z]+\)) tick=(\d+) game_time=(\d+)\b"
)
_ROLE_LABELS = {
    "None": "безработный", "Armorer": "бронник", "Butcher": "мясник",
    "Cartographer": "картограф", "Cleric": "священник", "Farmer": "фермер",
    "Fisherman": "рыбак", "Fletcher": "лучник", "Leatherworker": "кожевник",
    "Librarian": "библиотекарь", "Mason": "каменщик", "Nitwit": "простак",
    "Shepherd": "пастух", "Toolsmith": "инструментальщик", "Weaponsmith": "оружейник",
    "Miner": "шахтёр", "Lumberjack": "лесоруб", "Builder": "строитель",
    "Soldier": "солдат",
}
_ACTIVITIES = frozenset({"работа", "отдых", "встреча", "прогулка", "игра", "паника", "сон"})


def street_completion_audit(line: str) -> dict[str, Any] | None:
    """Decode only the server's committed infrastructure-completion event."""
    match = _STREET_COMPLETION.search(line)
    if not match:
        return None
    builder, role = match[7], match[8]
    return {
        "settlement": int(match[1]), "structure": match[2], "blueprint": match[3],
        "origin": [int(match[4]), int(match[5]), int(match[6])],
        "builder": None if builder == "None" else builder[5:-1],
        "role": None if role == "None" else role[5:-1],
        "tick": int(match[9]), "game_time": int(match[10]),
    }


def _visible_street_role(row: dict[str, Any], builder: str) -> tuple[str, str] | None:
    """A received generated nameplate for exactly one matching resident."""
    matches = [entity for entity in row.get("entities") or []
               if isinstance(entity, dict) and entity.get("entity_uuid") == builder]
    if len(matches) != 1:
        return None
    metadata = matches[0].get("received_metadata") or {}
    name = (metadata.get("2") or {}).get("value")
    parts = name.split(" · ") if isinstance(name, str) else []
    if len(parts) != 3 or not parts[0] or parts[1] not in _ROLE_LABELS.values() or parts[2] not in _ACTIVITIES:
        return None
    return parts[0], parts[1]


def street_completion_releases_the_builder(rows: list[dict[str, Any]]) -> bool | None:
    """Observe this builder's terminal role and subsequent received role change."""
    from .village_autonomy_qa import _project_key

    def work(row: dict[str, Any]) -> dict[tuple[Any, ...], int]:
        return {(_project_key(project), _total(project)): _done(project)
                for project in _projects(row) if _blueprint(project) not in STREET_BLUEPRINTS}

    if any(event.get("blueprint") in STREET_BLUEPRINTS and event.get("builder")
           and event.get("role") == "Builder"
           for row in rows for event in row.get("street_completions") or []):
        return False

    wool = re.compile(r"(?:^|:)(?:\w+_)?wool$")
    for index, row in enumerate(rows):
        for event in row.get("street_completions") or []:
            if event.get("blueprint") not in STREET_BLUEPRINTS:
                continue
            builder, role = event.get("builder"), event.get("role")
            if not builder or role not in _ROLE_LABELS:
                continue
            before = next((visible for prior in range(index, -1, -1)
                           if isinstance(_ticks(rows[prior]), int)
                           and _ticks(rows[prior]) < event.get("game_time", -1)
                           and (visible := _visible_street_role(rows[prior], builder)) is not None), None)
            if before is None or before[1] != _ROLE_LABELS["Builder"]:
                continue
            previous, stock = work(row), row.get("storage")
            flat_stock = isinstance(stock, dict)
            start = event.get("game_time")
            if not isinstance(start, int):
                continue
            changed = moved = furnace_seen = False
            for later_index in range(index, len(rows)):
                later = rows[later_index]
                tick = _ticks(later)
                if tick is None:
                    break
                if tick <= start:
                    if later_index == index:
                        continue
                    break
                within_day = tick - start <= DAY
                fence = later.get("census_server_tick")
                if within_day and isinstance(fence, int) and start < fence:
                    visible = _visible_street_role(later, builder)
                    role_matches = visible == (before[0], _ROLE_LABELS[role])
                    changed |= role_matches
                    furnace_done = any(
                        other.get("settlement") == event.get("settlement")
                        and other.get("builder") == builder
                        and other.get("blueprint") == "furnace"
                        and isinstance(other.get("structure"), str)
                        and other["structure"] not in ("", event.get("structure"))
                        and isinstance(other.get("origin"), list)
                        and len(other["origin"]) == 3
                        and all(isinstance(coord, int) for coord in other["origin"])
                        and isinstance(other.get("game_time"), int)
                        and start < other["game_time"] < min(fence, start + DAY)
                        for observed_row in rows[index:later_index + 1]
                        for other in observed_row.get("street_completions") or []
                    )
                    furnace_seen |= furnace_done
                    if role_matches and furnace_done:
                        return True
                current = work(later)
                if later_index != index:
                    moved |= any(key in previous and done > previous[key] for key, done in current.items())
                if within_day and changed and moved:
                    return True
                if later_index == index:
                    continue
                observed = later.get("storage")
                flat_stock = (flat_stock and isinstance(observed, dict)
                              and _logs(observed) <= _logs(stock)
                              and _count(observed, wool) <= _count(stock, wool))
                if tick - start >= DAY:
                    if changed and not moved and not furnace_seen and flat_stock:
                        return False
                    break
                previous = current
    return None


SIGNALS: dict[str, Any] = {
    "lumberjack_delivers_logs_within_a_day": lumberjack_delivers_logs_within_a_day,
    "first_farm_gets_seeds_from_cleared_ground": first_farm_gets_seeds_from_cleared_ground,
    "wool_reaches_a_wool_bill_without_a_shepherd": wool_reaches_a_wool_bill_without_a_shepherd,
    "funded_project_advances_within_a_day": funded_project_advances_within_a_day,
    "no_worker_stranded_past_the_simulated_boundary": no_worker_stranded_past_the_simulated_boundary,
    "mixed_wood_load_reaches_storage": mixed_wood_load_reaches_storage,
    "natural_forest_site_is_felled_and_housing_grows": natural_forest_site_is_felled_and_housing_grows,
    "street_completion_releases_the_builder": street_completion_releases_the_builder,
}

# The rows each signal is registered for; `test_civ_row_signals` and the ledger row files
# name the same pairs.
ROWS: dict[str, str] = {
    "lumberjack_delivers_logs_within_a_day": "CIV-SEED24-CROSS-VILLAGE-TREE-SWEEP",
    "first_farm_gets_seeds_from_cleared_ground": "CIV-SEED24-FARM-SEEDS-NEED-A-FARM",
    "wool_reaches_a_wool_bill_without_a_shepherd": "CIVILIZATION-EMPLOYED-SHEARING",
    "funded_project_advances_within_a_day": "CIVILIZATION-FUNDED-PLANNER-IDLE",
    "no_worker_stranded_past_the_simulated_boundary": "CIVILIZATION-INACTIVE-SHEEP-TARGET",
    "mixed_wood_load_reaches_storage": "CIVILIZATION-MIXED-LOG-HAUL-STARVATION",
    "natural_forest_site_is_felled_and_housing_grows": "CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION",
    "street_completion_releases_the_builder": "CIVILIZATION-STREET-BUILDER-RETENTION",
}


def evaluate(observation: dict[str, Any]) -> dict[str, bool | None]:
    """Every signal's verdict for one run's recorded observation (None = not observed)."""
    rows = _sprints(observation)
    return {name: signal(rows) for name, signal in SIGNALS.items()}


def observation_from_run(detail: dict[str, Any]) -> dict[str, Any]:
    """The observation contract `evaluate` reads, built from a civilization run's detail.

    The scenario appends one sprint row per observation; a sprint whose dialog could not
    be read keeps the run's last readable body so a failed read is not counted as a stall
    sample (it is dropped here when the sprint has no `ticks`).
    """
    return {"sprints": [row for row in detail.get("row_signals") or []
                        if isinstance(row, dict) and isinstance(row.get("ticks"), int)]}
