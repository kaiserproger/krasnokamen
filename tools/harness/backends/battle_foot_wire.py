"""Join received foot motion to tick-matched server steering stages.

The trace position is the pre-step pose. A wire marker labels the preceding
step's result; positions, not merely the marker offset, certify that join.
"""
from collections import Counter
from itertools import groupby
import math
import re

COHORTS = ('far_unreached', 'moving_goal', 'clear_way', 'first_gap')
MIN_STEP = 0.01
WIRE_EPSILON = 2 / 4096
TRACE = 'foot steering step'
FIELDS = ('x', 'z', 'goal_x', 'goal_z', 'raw_x', 'raw_z', 'gap_x', 'gap_z',
          'terrain_x', 'terrain_z', 'final_x', 'final_z')
VALUES = re.compile(r'\b(\w+)=([-+\d.eE]+)')


def _trace_rows(text):
    for line in text:
        if TRACE not in line:
            continue
        fields = dict(VALUES.findall(line))
        values = tuple(float(fields[k]) for k in FIELDS)
        if not all(map(math.isfinite, values)):
            raise ValueError(f'non-finite foot trace: {line.rstrip()}')
        yield int(fields['tick']), int(fields['actor']), values


def _direction_apart(a, b, cosine):
    length = math.hypot(*a) * math.hypot(*b)
    return length > 1e-12 and a[0] * b[0] + a[1] * b[1] < cosine * length


def _stages(rows):
    clear = all(row[6:8] == row[8:10] for row in rows[:-1])
    far = all(math.dist(row[:2], row[2:4]) > 2 for row in rows)
    moving = any(math.dist(a[2:4], b[2:4]) > WIRE_EPSILON for a, b in zip(rows, rows[1:]))
    first_gap = any(math.dist(row[4:6], row[6:8]) > 1e-6 for row in rows[:-1])
    return clear, far, moving, first_gap


def _stage_steps(rows):
    # Compare stages across the same multi-tick intervals as the received
    # displacements. The last row is the endpoint, not another drive.
    return tuple(tuple(sum(row[i] for row in rows[:-1]) for i in (j, j + 1))
                 for j in (4, 6, 8, 10))


class FootWitness:
    def __init__(self, log):
        self.chunks = groupby(_trace_rows(log), key=lambda row: row[0])
        self.pending = None
        self.stages = {}
        self.latest = None
        self.wire_reversals = 0
        self.previous = {}
        self.coverage = Counter()
        self.reversals = Counter()
        self.first_reversing_stage = Counter()
        self.moving_pairs = 0
        self.unjoined_pairs = 0
        self.reachable_progress = 0
        self.windows = 0
        self.witnesses = {}

    def _through(self, tick):
        if self.pending is None:
            self.pending = next(self.chunks, None)
        while self.pending is not None and self.pending[0] <= tick:
            at, rows = self.pending
            group = {}
            for _, actor, values in rows:
                if actor in group:
                    raise ValueError(f'duplicate foot trace at tick {at}, actor {actor}')
                group[actor] = values
            if self.latest is not None and at <= self.latest:
                raise ValueError(f'out-of-order foot trace at tick {at}')
            self.latest = at
            self.stages[at] = group
            self.pending = next(self.chunks, None)
        for at in tuple(self.stages):
            if at < tick - 3:
                del self.stages[at]

    def forget(self, actor):
        self.previous.pop(actor, None)

    def sample(self, tick, actor, x, z):
        self._through(tick)
        pose = (x / 4096, z / 4096)
        prev = self.previous.get(actor)
        self.previous[actor] = (tick, pose, None, 0, None)
        if prev is None or not 1 <= tick - prev[0] <= 3:
            return
        start, before, last, streak, last_stages = prev
        delta = (pose[0] - before[0], pose[1] - before[1])
        if math.hypot(*delta) < MIN_STEP:
            return
        reversing = last is not None and _direction_apart(last, delta, -0.5)
        streak = streak + 1 if reversing else 0
        self.previous[actor] = (tick, pose, delta, streak, None)
        self.windows += streak >= 4
        self.wire_reversals += reversing
        if last is not None:
            self.moving_pairs += 1
        rows = [self.stages.get(at, {}).get(actor) for at in range(start, tick + 1)]
        if (any(row is None for row in rows)
                or math.dist(before, rows[0][:2]) > WIRE_EPSILON
                or math.dist(pose, rows[-1][:2]) > WIRE_EPSILON):
            self.unjoined_pairs += last is not None
            return
        stages = _stage_steps(rows)
        self.previous[actor] = (tick, pose, delta, streak, stages)
        if reversing and last_stages is not None:
            stage = next((name for name, a, b in
                          zip(('requested', 'first_gap', 'terrain', 'second_gap'), last_stages, stages)
                          if _direction_apart(a, b, -0.5)), 'resolved_motion')
            self.first_reversing_stage[stage] += 1
        clear, far, moving, first_gap = _stages(rows)
        if clear and not moving:
            distance_before = math.dist(before, rows[0][2:4])
            distance_after = math.dist(pose, rows[-1][2:4])
            self.reachable_progress += 0.10 <= distance_before <= 2 and distance_after <= 0.05
        if last is None:
            return
        for name, present in zip(COHORTS, (far, moving, clear, first_gap)):
            if present:
                self.coverage[name] += 1
                if reversing:
                    self.reversals[name] += 1
                    self.witnesses.setdefault(name, {'actor': actor, 'ticks': [start, tick],
                                                     'wire_before': before, 'wire_after': pose, 'stages': rows})

    def report(self):
        return {'moving_pairs': self.moving_pairs, 'wire_reversals': self.wire_reversals,
                'unjoined_pairs': self.unjoined_pairs,
                'coverage': {key: self.coverage[key] for key in COHORTS},
                'reversals': {key: self.reversals[key] for key in COHORTS},
                'first_reversing_stage': dict(self.first_reversing_stage),
                'repeating_windows': self.windows, 'reachable_progress': self.reachable_progress,
                'witnesses': self.witnesses, 'trace_fields': FIELDS}
