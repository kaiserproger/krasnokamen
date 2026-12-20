//! A survey is not a reservation. Only complete stacks touching real masonry
//! can extend a front. An unbuilt, held or unaffordable run is never a bridge.
use super::*;

fn shifted([x, z]: [i32; 2], [dx, dz]: [i32; 2], n: i32) -> [i32; 2] {
    [x + n * dx, z + n * dz]
}

fn direction(span: Span) -> [i32; 2] {
    if span.min[0] == span.max[0] {
        [0, 1]
    } else {
        [1, 0]
    }
}

/// How far outward a wall detour may reach around occupied ground. A builder
/// works from the interior ring stand, so its reach bounds a usable bend.
const BYPASS_DEPTH: i32 = 10;

fn on_side(anchor: [i32; 3], along: [i32; 2], start: [i32; 2], at: [i32; 2]) -> bool {
    if along[0] == 0 {
        at[0] == start[0] && (at[1] - anchor[2]).abs() <= RING
    } else {
        at[1] == start[1] && (at[0] - anchor[0]).abs() <= RING
    }
}

fn outward(anchor: [i32; 3], along: [i32; 2], at: [i32; 2], depth: i32) -> [i32; 2] {
    if along[0] == 0 {
        let side = (at[0] - anchor[0]).signum();
        [at[0] + side * depth, at[1]]
    } else {
        let side = (at[1] - anchor[2]).signum();
        [at[0], at[1] + side * depth]
    }
}

fn line_span(min: [i32; 2], max: [i32; 2]) -> Span {
    Span {
        kind: PERIMETER,
        min: [min[0].min(max[0]), min[1].min(max[1])],
        max: [min[0].max(max[0]), min[1].max(max[1])],
    }
}

fn in_span(span: Span, at: [i32; 2]) -> bool {
    (0..2).all(|axis| (span.min[axis]..=span.max[axis]).contains(&at[axis]))
}

type Columns = HashMap<[i32; 2], Profile>;

/// One outward detour around every blocked column: the columns before and
/// after the gap plus the bend past `depth` blocks. Its own reservation covers
/// only the bend; the blocked ground between stays untouched.
fn detour(
    network: &Network<'_>,
    sites: &[ScriptWorldBounds],
    wall: &Columns,
    before: [i32; 2],
    after: [i32; 2],
    along: [i32; 2],
    depth: i32,
) -> Option<Vec<([i32; 2], Grade)>> {
    let (state, record) = (network.state, network.record);
    let anchor = record.anchor;
    let span = Span {
        kind: PERIMETER,
        min: before,
        max: after,
    };
    let steps = if along[0] == 0 {
        (after[1] - before[1]).abs()
    } else {
        (after[0] - before[0]).abs()
    };
    let mut points = Vec::with_capacity((steps + 1) as usize + 2 * (depth as usize - 1));
    for n in 0..=steps {
        points.push(outward(anchor, along, shifted(before, along, n), depth));
    }
    for k in 1..depth {
        points.push(outward(anchor, along, before, k));
        points.push(outward(anchor, along, after, k));
    }
    let mut bend = Vec::with_capacity(points.len());
    for at in points {
        if wall.contains_key(&at) || cell(anchor, at[0], at[1]) != Cell::Lot {
            return None;
        }
        let g = grade(network, sites, span, at)?;
        let [rx, rz] = foot(anchor, at);
        if [rx, rz] != before && [rx, rz] != after {
            let y = g.stand.cell[1] - 1;
            let block = state.world.physics_block_at(rx, y, rz)?;
            let sheltered = building_buffer(record, [rx, rz], [rx, rz])
                || (g.ground + 1..=g.level + WALL_HEIGHT).any(|y| {
                    state
                        .world
                        .physics_block_at(rx, y, rz)
                        .is_some_and(|block| {
                            state
                                .registry
                                .blocks
                                .by_id(mc_world::BlockStateId(block))
                                .is_some_and(|definition| {
                                    !definition.has_fluid()
                                        && !construction::clearable(state, block)
                                        && block != state.registry.states.cobblestone
                                        && !matches!(
                                            block_path(state, block),
                                            Some("dirt_path" | "farmland")
                                        )
                                })
                        })
                });
            if (!sheltered && matches!(block_path(state, block), Some("dirt_path" | "farmland")))
                || sites.iter().any(|site| {
                    (site.min[0]..=site.max[0]).contains(&rx)
                        && (site.min[2]..=site.max[2]).contains(&rz)
                })
            {
                return None;
            }
        }
        bend.push((at, g));
    }
    Some(bend)
}

/// Bend one course outwards around blocked columns. Both ends overlap the
/// straight line by a face, not a diagonal. The arc gets its own narrow
/// reservation: the intervening water, container or path never does. A
/// building wider or deeper than three columns is enclosed by stepping as
/// many blocks outward as needed, each arm one column thick and clear of the
/// one-column building buffer.
fn bypass(
    network: &Network<'_>,
    sites: &[ScriptWorldBounds],
    wall: &mut Columns,
    grades: &mut HashMap<[i32; 2], Grade>,
    start: [i32; 2],
    along: [i32; 2],
) -> Option<Vec<Span>> {
    let (state, record) = (network.state, network.record);
    let anchor = record.anchor;
    let before = shifted(start, along, -1);
    let after = (1..=2 * RING)
        .map(|n| shifted(start, along, n))
        .take_while(|&at| on_side(anchor, along, start, at))
        .find(|at| wall.contains_key(at))?;
    for depth in 1..=BYPASS_DEPTH {
        let Some(bend) = detour(network, sites, wall, before, after, along, depth) else {
            continue;
        };
        for &(at, g) in &bend {
            grades.insert(at, g);
        }
        let line = Span {
            kind: PERIMETER,
            min: before,
            max: after,
        };
        // A raised return may change the height of either straight end.
        // Compute every joint before publishing any part of this detour.
        let mut profiles = Vec::with_capacity(bend.len() + 2);
        let mut failed = false;
        for at in [before, after]
            .into_iter()
            .chain(bend.iter().map(|&(at, _)| at))
        {
            let mut segment = line;
            if (at[0] - anchor[0]).abs().min((at[1] - anchor[2]).abs()) <= GATE_HALF {
                segment.kind = GATE;
            }
            let Some(p) = profile(state, record, grades, segment, at) else {
                failed = true;
                break;
            };
            profiles.push((at, p));
        }
        if failed {
            for &(at, _) in &bend {
                grades.remove(&at);
            }
            continue;
        }
        wall.extend(profiles);
        let mut spans = Vec::with_capacity(if depth == 1 { 1 } else { 3 });
        if depth > 1 {
            spans.push(line_span(
                outward(anchor, along, before, 1),
                outward(anchor, along, before, depth - 1),
            ));
        }
        spans.push(line_span(
            outward(anchor, along, before, depth),
            outward(anchor, along, after, depth),
        ));
        if depth > 1 {
            spans.push(line_span(
                outward(anchor, along, after, 1),
                outward(anchor, along, after, depth - 1),
            ));
        }
        return Some(spans);
    }
    None
}

fn routes(
    network: &Network<'_>,
    sites: &[ScriptWorldBounds],
    spans: &mut Vec<Span>,
    wall: &mut Columns,
    grades: &mut HashMap<[i32; 2], Grade>,
) {
    let straight = spans.len();
    for i in 0..straight {
        let span = spans[i];
        if span.kind != PERIMETER {
            continue;
        }
        let along = direction(span);
        for at in span_columns(span) {
            if wall.contains_key(&at) || !wall.contains_key(&shifted(at, along, -1)) {
                continue;
            }
            if let Some(bend) = bypass(network, sites, wall, grades, at, along) {
                spans.extend(bend);
            }
        }
    }
}

/// An arch is one project, even when it touches a wall from the far end.
/// If no gate can be funded, one three-column abutment can start the first
/// front. It leaves the doorway and the other jamb outside its reservation.
fn pier(span: Span) -> Span {
    Span {
        kind: PERIMETER,
        min: span.min,
        max: shifted(span.min, direction(span), GATE_HALF - 1),
    }
}

fn standing(wall: &Columns, span: Span) -> bool {
    span_columns(span).all(|at| wall.get(&at).is_some_and(|p| p.phase == Phase::Standing))
}

fn join(wall: &mut Columns, spans: &[Span], pending: bool) -> bool {
    let mut frontier = Vec::new();
    let mut abutment = None;
    for &gate in spans {
        if gate.kind != GATE || !wall.contains_key(&gate.min) {
            continue;
        }
        if standing(wall, gate) {
            frontier.push(gate.min);
        } else if !pending && abutment.is_none() && standing(wall, pier(gate)) {
            abutment = Some(gate.min);
        }
    }
    // Never use a partially built gate's first columns as a second job's
    // foundation. Only a finished abutment can carry the stone-only start.
    if frontier.is_empty() {
        frontier.extend(abutment);
    }
    let rooted = !frontier.is_empty();
    while let Some(at) = frontier.pop() {
        if let Some(p) = wall.get_mut(&at)
            && p.phase == Phase::Standing
        {
            p.phase = Phase::Joined;
            frontier.extend(neighbours(at));
        }
    }
    rooted
}

/// At most two outward fronts on a fresh ring. Old saves can have more;
/// rediscover each from the physical blocks, not from project handles.
pub(super) struct Survey {
    spans: Vec<Span>,
    wall: Columns,
    start: bool,
}

impl Survey {
    pub(super) fn new(state: &TickState, record: &SettlementRecord) -> Self {
        if record.radius < RING as u32 {
            return Self {
                spans: Vec::new(),
                wall: Columns::new(),
                start: false,
            };
        }
        let mut spans = perimeter_spans(record.anchor);
        let network = Network::build(state, record, Walk::Interior, None);
        let sites = executor::other_sites(state, record.id, "");
        let mut grades = HashMap::with_capacity(8 * RING as usize);
        for &span in &spans {
            for at in span_columns(span) {
                if let Some(g) = grade(&network, &sites, span, at) {
                    grades.insert(at, g);
                }
            }
        }
        let mut wall = HashMap::with_capacity(grades.len());
        for &span in &spans {
            for at in span_columns(span) {
                if let Some(p) = profile(state, record, &grades, span, at) {
                    wall.insert(at, p);
                }
            }
            if span.kind == GATE && !span_columns(span).all(|at| wall.contains_key(&at)) {
                for at in span_columns(span) {
                    wall.remove(&at);
                }
            }
        }
        routes(&network, &sites, &mut spans, &mut wall, &mut grades);
        let pending = construction::projects(record)
            .any(|p| matches!(p.blueprint.as_str(), GATE | PERIMETER));
        let start = !join(&mut wall, &spans, pending) && !pending;
        // If an old town has no intact gate, finish a damaged entrance
        // before founding a second, independent front on bare ground.
        if start {
            spans.sort_by_key(|span| {
                !(span.kind == GATE
                    && span_columns(*span)
                        .any(|at| wall.get(&at).is_some_and(|p| p.phase == Phase::Standing)))
            });
        }
        Self { spans, wall, start }
    }

    fn joined(&self, at: [i32; 2]) -> bool {
        self.wall.get(&at).is_some_and(|p| p.phase == Phase::Joined)
    }

    fn touches(&self, at: [i32; 2]) -> bool {
        self.joined(at) || neighbours(at).into_iter().any(|n| self.joined(n))
    }

    fn run(
        &self,
        state: &TickState,
        anchor: [i32; 3],
        span: Span,
        first: [i32; 2],
        sign: i32,
    ) -> Option<Work> {
        let mut cells = Vec::new();
        let mut at = first;
        let mut entrance = None;
        while in_span(span, at) {
            let Some(&p) = self.wall.get(&at) else { break };
            // Keep intact columns between holes in the survey. They cost
            // nothing, and a single historic manifest can cover both gaps.
            if let Some(exit) = p.exit {
                entrance = Some((at, exit));
            }
            append(state, at, p, &mut cells)?;
            at = shifted(at, direction(span), sign);
        }
        if let Some((at, exit)) = entrance {
            append_door(state, anchor, at, exit, &mut cells)?;
        }
        work_of(cells)
    }

    fn candidate(
        &self,
        state: &TickState,
        anchor: [i32; 3],
        span: Span,
        at: [i32; 2],
    ) -> Option<Work> {
        if span.kind == GATE {
            if at != span.min
                || !span_columns(span)
                    .any(|n| self.wall.get(&n).is_some_and(|p| p.phase == Phase::Missing))
            {
                return None;
            }
            // A usable door of an old gate may have lost either flank.
            // Repair it even if another entrance was the first intact root.
            let centre = shifted(span.min, direction(span), GATE_HALF);
            let crossing = self
                .wall
                .get(&centre)
                .is_some_and(|p| p.phase != Phase::Missing);
            return if self.start || self.touches(span.min) || crossing {
                self.run(state, anchor, span, span.min, 1)
            } else if self.touches(span.max) {
                self.run(state, anchor, span, span.max, -1)
            } else {
                None
            };
        }
        if self.wall.get(&at)?.phase != Phase::Missing || !self.touches(at) {
            return None;
        }
        let next = shifted(at, direction(span), 1);
        let forward = in_span(span, next) && !self.joined(next) && self.wall.contains_key(&next);
        self.run(state, anchor, span, at, if forward { 1 } else { -1 })
    }

    pub(super) fn work<'a>(
        mut self,
        state: &'a TickState,
        anchor: [i32; 3],
    ) -> impl Iterator<Item = (&'static str, Work)> + 'a {
        let mut spans = std::mem::take(&mut self.spans);
        let normal = spans.len();
        if self.start {
            // Exhaust every complete gate option before offering bare stone.
            for i in 0..normal {
                let gate = spans[i];
                if gate.kind == GATE
                    && span_columns(pier(gate)).all(|at| {
                        self.wall
                            .get(&at)
                            .is_some_and(|p| p.phase == Phase::Missing)
                    })
                {
                    spans.push(pier(gate));
                }
            }
        }
        spans
            .into_iter()
            .enumerate()
            .flat_map(|(i, span)| span_columns(span).map(move |at| (i, span, at)))
            .filter_map(move |(i, span, at)| {
                let work = if i < normal {
                    self.candidate(state, anchor, span, at)?
                } else if at == span.min {
                    self.run(state, anchor, span, at, 1)?
                } else {
                    return None;
                };
                Some((span.kind, work))
            })
    }
}
