//! Active-chunk refresh, inhabited time and desired residency.

use super::*;

#[cfg(test)]
mod frontier_tests;

fn add_desired_ring(want: &mut HashMap<ChunkPos, i32>, center: ChunkPos, radius: i32) {
    for z in center.z - radius..=center.z + radius {
        for x in center.x - radius..=center.x + radius {
            let (dx, dz) = (x - center.x, z - center.z);
            let priority = dx * dx + dz * dz;
            want.entry(ChunkPos { x, z })
                .and_modify(|best| *best = (*best).min(priority))
                .or_insert(priority);
        }
    }
}

impl TickState {
    /// Enter at the simulation radius; retain the previous set one chunk
    /// farther out so crossing a chunk boundary does not flap simulation.
    pub(crate) fn refresh_active_chunks(&mut self, tick: u64) {
        self.refresh_active_chunks_with_clock(tick, self.tick_control.simulation_clock());
    }

    pub(crate) fn refresh_active_chunks_with_clock(&mut self, tick: u64, held: (u64, u64)) {
        self.world.set_simulation_clock(held.0, held.1);
        let radius = self.config_sim_distance.max(0);
        let entities = &self.entities;
        let centers = self.players.keys().filter_map(|id| {
            let pos = entities.pos(entities.slot_of(*id)?);
            Some(ChunkPos {
                x: (mc_physics::mth::floor_i32(pos[0])).div_euclid(16),
                z: (mc_physics::mth::floor_i32(pos[2])).div_euclid(16),
            })
        });
        if radius == self.active_sim_radius
            && centers
                .clone()
                .eq(self.active_player_centers.iter().copied())
            && self
                .ticket_areas()
                .map(|(center, _, blocks, entities)| (center, blocks, entities))
                .eq(self.active_ticket_ranges.iter().copied())
        {
            self.world.refresh_active_clock(tick);
            return;
        }
        self.active_player_centers.clear();
        self.active_player_centers.extend(centers);
        let ranges: Vec<_> = self
            .ticket_areas()
            .map(|(center, _, blocks, entities)| (center, blocks, entities))
            .collect();
        self.active_ticket_ranges = ranges;
        self.active_sim_radius = radius;
        let mut active = HashSet::default();
        for center in &self.active_player_centers {
            for z in center.z - radius..=center.z + radius {
                for x in center.x - radius..=center.x + radius {
                    active.insert(ChunkPos { x, z });
                }
            }
            // Hysteresis: previously active chunks one chunk beyond the
            // radius stay active. Probe only that outer ring (the inside is
            // already in `active`) instead of walking every previously
            // active chunk once per player, which cost players x set size.
            let outer = i64::from(radius) + 1;
            for dz in -outer..=outer {
                let step = if dz.abs() == outer { 1 } else { 2 * outer };
                let mut dx = -outer;
                while dx <= outer {
                    let chunk = ChunkPos {
                        x: (i64::from(center.x) + dx) as i32,
                        z: (i64::from(center.z) + dz) as i32,
                    };
                    if self.world.was_entity_active(chunk) {
                        active.insert(chunk);
                    }
                    dx += step;
                }
            }
        }
        let mut block_only = HashSet::default();
        for (center, _, blocks, entities) in self.ticket_areas() {
            for z in center.z - blocks..=center.z + blocks {
                for x in center.x - blocks..=center.x + blocks {
                    block_only.insert(ChunkPos { x, z });
                }
            }
            for z in center.z - entities..=center.z + entities {
                for x in center.x - entities..=center.x + entities {
                    active.insert(ChunkPos { x, z });
                }
            }
        }
        block_only.retain(|chunk| !active.contains(chunk));
        self.world.set_block_only_chunks(block_only);
        self.world.set_active_chunks(active, tick);
    }

    /// Vanilla's spawning/ticking chunks: resident simulation chunks whose
    /// centres are less than 128 blocks from a non-spectator player.
    pub(super) fn accumulate_inhabited_time(&mut self) {
        // Accumulation precedes commit's tick increment; interval boundaries
        // must use the output/WAL tick, including the first tick after recovery.
        let tick = self.tick + 1;
        // Forced chunks within the spawning sphere count too, independently
        // of the player's configured simulation radius.
        let (players, entities, world) = (&self.players, &self.entities, &mut self.world);
        world.accumulate_inhabited_time(
            players.iter().filter_map(|(id, player)| {
                if player.spectator() {
                    return None;
                }
                let slot = entities.slot_of(*id)?;
                let pos = entities.pos(slot);
                Some([pos[0], pos[2]])
            }),
            tick,
        );
        world.finish_inhabited_tick(tick);
    }

    /// The sole residency demand: per-player effective view (negotiated client
    /// radius, capped at the configured view, floored by the simulation
    /// radius) plus one chunk of margin, active chunks, explicit/respawn
    /// tickets and unacknowledged dirty pins. Unnegotiated players use the
    /// configured view. Load priorities prefer the nearest player/ticket
    /// centre; demands union across players.
    pub fn desired_chunks(&self) -> HashMap<ChunkPos, i32> {
        self.union_demand(&self.residency_sources(), self.pending_egg_chunks(), |_| {})
    }

    /// Share an immutable priority image through admission, eviction and
    /// gameplay. Compare the actual sources *after* inputs and player actions;
    /// the activity refresh is earlier and has different membership rules.
    pub(super) fn tick_demand(&mut self) -> Arc<HashMap<ChunkPos, i32>> {
        let sources = self.residency_sources();
        let eggs: Vec<_> = self.pending_egg_chunks().collect();
        if let Some(want) = self.world.matching_demand(&sources, &eggs) {
            return want;
        }
        let mut pins = Vec::new();
        let want = self.union_demand(&sources, eggs.iter().copied(), |pos| pins.push(pos));
        if !eggs.is_empty() {
            pins.retain(|pos| want[pos] == i32::MAX);
        }
        self.world.remember_demand(sources, eggs, pins, want)
    }

    fn residency_sources(&self) -> Vec<(ChunkPos, i32)> {
        let mut sources: Vec<(ChunkPos, i32)> = Vec::with_capacity(
            self.dimension_globals.respawn_centers.len() + self.players.len() + 16,
        );
        for &center in &self.dimension_globals.respawn_centers {
            sources.push((center, 1));
        }
        for (id, player) in &self.players {
            let Some(slot) = self.entities.slot_of_any(*id) else {
                continue;
            };
            let pos = self.entities.pos(slot);
            let center = ChunkPos {
                x: (mc_physics::mth::floor_i32(pos[0])).div_euclid(16),
                z: (mc_physics::mth::floor_i32(pos[2])).div_euclid(16),
            };
            sources.push((center, self.residency_radius_for(*id)));
            if !self.entities.body(slot).alive {
                let destination = player
                    .respawn_point
                    .map_or(crate::dimensions::Dimension::Overworld, |_| {
                        player.respawn_dimension
                    });
                if destination == self.dimension {
                    for center in crate::sleep::respawn_centers(
                        self.world.world_spawn(),
                        player.respawn_point,
                    ) {
                        sources.push((center, 1));
                    }
                }
            }
        }
        for (centre, load, _, _) in self.ticket_areas() {
            sources.push((centre, load));
        }
        sources
    }

    fn union_demand(
        &self,
        sources: &[(ChunkPos, i32)],
        eggs: impl Iterator<Item = ChunkPos>,
        mut outside_pin: impl FnMut(ChunkPos),
    ) -> HashMap<ChunkPos, i32> {
        let mut want: HashMap<ChunkPos, i32> = HashMap::with_capacity_and_hasher(
            self.world.resident_count() + 256,
            Default::default(),
        );
        let mut min_x = i64::MAX;
        let mut max_x = i64::MIN;
        let mut min_z = i64::MAX;
        let mut max_z = i64::MIN;
        let mut cells = 0_i64;
        let mut dense = !sources.is_empty();
        for &(center, radius) in sources {
            if !(0..=4096).contains(&radius) {
                dense = false;
                break;
            }
            let radius = i64::from(radius);
            let x = i64::from(center.x);
            let z = i64::from(center.z);
            min_x = min_x.min(x - radius);
            max_x = max_x.max(x + radius);
            min_z = min_z.min(z - radius);
            max_z = max_z.max(z + radius);
            let side = 2 * radius + 1;
            cells = cells.saturating_add(side.saturating_mul(side));
        }
        let width = max_x.saturating_sub(min_x).saturating_add(1);
        let height = max_z.saturating_sub(min_z).saturating_add(1);
        let mut built = false;
        if dense
            && width > 0
            && height > 0
            && let Some(area) = width.checked_mul(height)
            && area <= 16_384
            && cells > area.saturating_mul(2)
            && let (Ok(base_x), Ok(base_z)) = (i32::try_from(min_x), i32::try_from(min_z))
        {
            let width = width as usize;
            let mut grid = vec![i32::MAX; area as usize];
            for &(center, radius) in sources {
                let cx = center.x - base_x;
                let cz = center.z - base_z;
                for dz in -radius..=radius {
                    let row = (cz + dz) as usize * width;
                    let dz2 = dz * dz;
                    for dx in -radius..=radius {
                        let priority = dx * dx + dz2;
                        let cell = &mut grid[row + (cx + dx) as usize];
                        if priority < *cell {
                            *cell = priority;
                        }
                    }
                }
            }
            for (row, chunk) in grid.chunks_exact(width).enumerate() {
                for (col, &priority) in chunk.iter().enumerate() {
                    if priority != i32::MAX {
                        want.insert(
                            ChunkPos {
                                x: base_x + col as i32,
                                z: base_z + row as i32,
                            },
                            priority,
                        );
                    }
                }
            }
            built = true;
        }
        if !built {
            for &(center, radius) in sources {
                add_desired_ring(&mut want, center, radius);
            }
        }
        for chunk in self.world.active_positions().chain(self.world.dirty_pins()) {
            if *want.entry(chunk).or_insert(i32::MAX) == i32::MAX {
                outside_pin(chunk);
            }
        }
        // A sampled egg target overrides even a storage-only pin.
        for chunk in eggs {
            want.entry(chunk).and_modify(|best| *best = 0).or_insert(0);
        }
        want
    }

    /// Effective residency radius for one joined player: negotiated client
    /// view capped at the configured view, floored by the configured
    /// simulation radius, plus one chunk of margin. Unnegotiated players
    /// use the configured view (so `max` keeps at least simulation).
    pub(super) fn residency_radius_for(&self, id: EntityId) -> i32 {
        let negotiated = self
            .connections
            .entity_connection(id)
            .and_then(|connection| self.connections.view_distance_of(connection))
            .map(i32::from);
        let effective_view = match negotiated {
            Some(view) => view.min(self.config_view_distance.max(0)),
            None => self.config_view_distance.max(0),
        }
        .max(self.config_sim_distance.max(0));
        effective_view.saturating_add(1)
    }
}
