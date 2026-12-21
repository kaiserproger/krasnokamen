//! Java-style hostile attempts: one per eligible chunk per tick, including
//! unsuccessful vertical samples. Habitat checks do not retry failed candidates.
use super::*;

pub(super) fn run(
    state: &mut TickState,
    players: &[[f64; 3]],
    rng: &mut Rng,
    changes: &mut ChangeSet,
) {
    let category = MobCategory::Monster;
    let cap = natural_cap(state, category);
    let global_cap = cap * state.spawn_census.eligible.len() / 289;
    if state.spawn_census.global[0] >= global_cap {
        return;
    }
    debug_assert_eq!(state.spawn_census.tick, Some(state.tick));
    debug_assert_eq!(state.spawn_census.local_counts.len(), players.len());
    let edits = overlay_columns(state);
    // One registry clone and biome-table cache for the whole pass: spawning
    // entities never replaces the registry or its biome spawn rules.
    let registry = std::sync::Arc::clone(&state.registry);
    let registry_ref: &crate::registry::CoreRegistry = &registry;
    let mut biome_spawns: FxHashMap<mc_data::Identifier, BiomeSpawnCache<'_>> =
        FxHashMap::default();
    // Stable player/chunk order. A chunk inside an earlier observer's square
    // was visited there (eligibility and the 128-block check do not depend on
    // the observer), so a visited set replaces re-testing every earlier player
    // for each of the 289 chunks of every observer.
    // One observer visits every column at most once, so skip the set then.
    let mut visited: Option<FxHashSet<(i32, i32)>> = (players.len() > 1).then(FxHashSet::default);
    if let Some(visited) = visited.as_mut() {
        visited.reserve(state.spawn_census.eligible.len());
    }
    for player in players {
        let cell = chunk_of(*player);
        for x in cell.0 - 8..=cell.0 + 8 {
            for z in cell.1 - 8..=cell.1 + 8 {
                let room = global_cap.saturating_sub(state.spawn_census.global[0]);
                if room == 0 {
                    return;
                }
                if !state.spawn_census.eligible.contains(&(x, z))
                    || visited
                        .as_mut()
                        .is_some_and(|visited| !visited.insert((x, z)))
                    || !players.iter().any(|p| {
                        (p[0] - f64::from(x * 16 + 8)).powi(2)
                            + (p[2] - f64::from(z * 16 + 8)).powi(2)
                            < SPAWN_MAX * SPAWN_MAX
                    })
                {
                    continue;
                }
                let resolved = {
                    let chunk = state.world.chunk(mc_world::ChunkPos { x, z });
                    let geometry = chunk.map(|chunk| chunk.geometry());
                    let x = x * 16 + rng.below(16) as i32;
                    let z = z * 16 + rng.below(16) as i32;
                    let mask = edits.get(&(x, z)).copied().unwrap_or(0);
                    let lookup =
                        height_with_edits_resolved(state, chunk, geometry, x, z, mask, rng)
                            .and_then(|height| {
                                resolve_origin_entries(
                                    state,
                                    registry_ref,
                                    chunk,
                                    geometry,
                                    [x, height, z],
                                    category,
                                    &mut biome_spawns,
                                )
                                .map(|(entries, support)| (height, entries, support))
                            });
                    (x, z, lookup)
                };
                let (x, z, Some((y, entries, support))) = resolved else {
                    continue;
                };
                spawn_group_at_resolved(
                    state,
                    registry_ref,
                    entries,
                    support,
                    players,
                    [x, y, z],
                    category,
                    room,
                    rng,
                    changes,
                );
            }
        }
    }
}

/// A pack pass changes entities, never blocks. Index its pending writes once,
/// including removals and edits retained across a fold for absent chunks.
pub(super) fn overlay_columns(state: &TickState) -> FxHashMap<(i32, i32), u32> {
    let mut columns = FxHashMap::default();
    let geometry = state.dimension.geometry();
    let entries = state.world.overlay_entries();
    columns.reserve(entries.size_hint().0);
    for ((x, y, z), _) in entries {
        if let Some((index, _)) = geometry.world_y_to_section(y) {
            *columns.entry((x, z)).or_default() |= 1 << index;
        }
    }
    columns
}

/// Skip air-only palettes except in the exact 16-cell spans with edits.
/// There, `block_at` takes precedence even over a missing resident chunk:
/// an overlay can supply the very top, but a gap ends the walk.
#[cfg(test)]
pub(super) fn column_top(state: &TickState, x: i32, z: i32, max_y: i32, edits: u32) -> Option<i32> {
    let chunk = state.world.chunk(mc_world::ChunkPos {
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    });
    let geometry = chunk.map(|chunk| chunk.geometry());
    column_top_resolved(state, chunk, geometry, x, z, max_y, edits)
}

struct BiomeSpawnCache<'a> {
    entries: &'a [mc_data::biomes::BiomeSpawnEntry],
    supported: (u64, usize),
}

fn column_top_resolved(
    state: &TickState,
    chunk: Option<&mc_world::Chunk>,
    geometry: Option<mc_world::ChunkGeometry>,
    x: i32,
    z: i32,
    max_y: i32,
    edits: u32,
) -> Option<i32> {
    let materials = &state.registry.materials;
    let is_air = |id: u32| materials.classify(id) == BlockMaterial::Air;
    let min_y = state.dimension.geometry().min_y();
    let mut top = max_y - 1;
    let (lx, lz) = (x.rem_euclid(16) as u8, z.rem_euclid(16) as u8);
    while top >= min_y {
        let base = top - top.rem_euclid(16);
        if edits & (1 << ((base - min_y) / 16)) != 0 {
            for y in (base..=top).rev() {
                if !is_air(state.world.block_at(x, y, z)?) {
                    return Some(y);
                }
            }
        } else {
            let chunk = chunk?;
            let (index, _) = geometry?.world_y_to_section(top)?;
            let section = &chunk.sections[index];
            let all_air = section.palette().map_or_else(
                || is_air(section.get(0, 0, 0).0),
                |palette| palette.iter().all(|state| is_air(state.0)),
            );
            if !all_air {
                for y in (base..=top).rev() {
                    if !is_air(section.get(lx, (y - base) as u8, lz).0) {
                        return Some(y);
                    }
                }
            }
        }
        top = base - 1;
    }
    None
}

fn biome_in_chunk(
    chunk: &mc_world::Chunk,
    geometry: mc_world::ChunkGeometry,
    x: i32,
    y: i32,
    z: i32,
) -> Option<&mc_data::Identifier> {
    if !(geometry.min_y()..geometry.max_y()).contains(&y) {
        return None;
    }
    let section = ((y - geometry.min_y()) / 16) as usize;
    Some(chunk.biomes.get(section)?.get(
        (x.rem_euclid(16) / 4) as u8,
        (y.rem_euclid(16) / 4) as u8,
        (z.rem_euclid(16) / 4) as u8,
    ))
}

fn resolve_origin_entries<'a>(
    state: &TickState,
    registry: &'a crate::registry::CoreRegistry,
    chunk: Option<&mc_world::Chunk>,
    geometry: Option<mc_world::ChunkGeometry>,
    origin: [i32; 3],
    category: MobCategory,
    cache: &mut FxHashMap<mc_data::Identifier, BiomeSpawnCache<'a>>,
) -> Option<(PackEntries<'a>, (u64, usize))> {
    let [x, y, z] = origin;
    let chunk = chunk?;
    let biome = biome_in_chunk(chunk, geometry?, x, y, z)?;
    let (list, support) = if category == MobCategory::Monster
        && state.dimension == crate::dimensions::Dimension::Nether
    {
        let entries = entries_at_biome(state, registry, biome, x, y, z, category);
        let support = supported_total(registry, entries.list);
        return Some((entries, support));
    } else if let Some(cached) = cache.get(biome.as_str()) {
        (cached.entries, cached.supported)
    } else {
        let list = registry
            .biome_spawns
            .exact_entries(biome, category_key(category));
        let support = supported_total(registry, list);
        cache.insert(
            biome.clone(),
            BiomeSpawnCache {
                entries: list,
                supported: support,
            },
        );
        (list, support)
    };
    Some((
        PackEntries {
            list,
            fortress: false,
        },
        support,
    ))
}

pub(super) fn height(state: &TickState, x: i32, z: i32, rng: &mut Rng) -> Option<i32> {
    // Standalone pack: no pass index to build or retain for a single sample.
    let geometry = state.dimension.geometry();
    let mut edits = 0;
    for ((bx, y, bz), _) in state.world.overlay_entries() {
        if (bx, bz) == (x, z)
            && let Some((index, _)) = geometry.world_y_to_section(y)
        {
            edits |= 1 << index;
        }
    }
    height_with_edits(state, x, z, edits, rng)
}

pub(super) fn height_with_edits(
    state: &TickState,
    x: i32,
    z: i32,
    edits: u32,
    rng: &mut Rng,
) -> Option<i32> {
    let chunk = state.world.chunk(mc_world::ChunkPos {
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    });
    let geometry = chunk.map(|chunk| chunk.geometry());
    height_with_edits_resolved(state, chunk, geometry, x, z, edits, rng)
}

fn height_with_edits_resolved(
    state: &TickState,
    chunk: Option<&mc_world::Chunk>,
    chunk_geometry: Option<mc_world::ChunkGeometry>,
    x: i32,
    z: i32,
    edits: u32,
    rng: &mut Rng,
) -> Option<i32> {
    let geometry = state.dimension.geometry();
    // Include solid blocks and unsupported air in the sample space, rather than
    // reservoir-sampling only successful floors (which floods exposed surfaces).
    let max_y = if state.dimension == crate::dimensions::Dimension::Nether {
        128
    } else {
        geometry.max_y()
    };
    let top = column_top_resolved(state, chunk, chunk_geometry, x, z, max_y, edits)?;
    let ceiling = (top + 1).min(max_y - 1);
    Some(geometry.min_y() + rng.below((ceiling - geometry.min_y() + 1) as u64) as i32)
}

/// Natural Drowned require water at and below their feet, not at their head.
pub(super) fn drowned_habitat(
    state: &TickState,
    blueprint: &mc_blueprint::MobBlueprint,
    [x, y, z]: [i32; 3],
) -> bool {
    let registry = &state.registry;
    // The centered Drowned fits within one column. Include the block below
    // its feet: a waterlogged fence still protrudes into the spawn AABB.
    let min = 0.5 - blueprint.half_width;
    let max = 0.5 + blueprint.half_width;
    let top = y + mc_physics::mth::ceil_i32(blueprint.height);
    (y - 1..top).all(|by| {
        let Some(id) = state.world.physics_block_at(x, by, z) else {
            return false;
        };
        if by <= y
            && !registry
                .blocks
                .by_id(mc_world::BlockStateId(id))
                .is_some_and(|block| block.has_fluid() && block.block.id.path() != "lava")
        {
            return false;
        }
        let feet = f64::from(y - by);
        let body = [min, feet, min, max, feet + blueprint.height, max];
        !registry.collision_boxes[id as usize].iter().any(|shape| {
            mc_physics::aabb_intersects_deflated_obstacle(body, shape.as_blocks(), 0.0)
        })
    })
}

/// Java 26.3's per-candidate predicate, separate from biome weights/counts.
pub(super) fn drowned_roll(state: &TickState, [x, y, z]: [i32; 3], rng: &mut Rng) -> bool {
    use mc_worldgen::vanilla_features::BiomeTagIndex;

    static FREQUENT: std::sync::LazyLock<mc_data::Identifier> = std::sync::LazyLock::new(|| {
        mc_data::Identifier::parse("minecraft:more_frequent_drowned_spawns")
            .expect("vanilla biome tag")
    });
    let frequent = state.registry.worldgen_tags.as_ref().is_some_and(|tags| {
        state
            .world
            .biome_at(x, y, z)
            .is_some_and(|biome| tags.biome_in_tag(&FREQUENT, biome))
    });
    if frequent {
        rng.below(15) == 0
    } else {
        y < state.dimension.sea_level() - 5 && rng.below(40) == 0
    }
}

fn slime_chunk(seed: i64, x: i32, z: i32) -> bool {
    let seed = seed
        .wrapping_add(i64::from(x.wrapping_mul(x).wrapping_mul(0x4c1906)))
        .wrapping_add(i64::from(x.wrapping_mul(0x5ac0db)))
        .wrapping_add(i64::from(z.wrapping_mul(z)).wrapping_mul(0x4307a7))
        .wrapping_add(i64::from(z.wrapping_mul(0x5f24f)))
        ^ 0x3ad8025f;
    mc_inventory::enchanting::LegacyRandom::new(seed).next_int(10) == 0
}

pub(super) fn slime_allowed(
    state: &TickState,
    pos: [i32; 3],
    brightness: u8,
    rng: &mut Rng,
) -> bool {
    let [x, y, z] = pos;
    if y < 40 && slime_chunk(state.world.seed(), x.div_euclid(16), z.div_euclid(16)) {
        return rng.below(10) == 0;
    }
    if !(51..=69).contains(&y)
        || !state.world.biome_at(x, y, z).is_some_and(|biome| {
            matches!(
                biome.as_str(),
                "minecraft:swamp" | "minecraft:mangrove_swamp"
            )
        })
    {
        return false;
    }
    const MOON: [f64; 8] = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75];
    let moon = MOON[state.day_time.div_euclid(24_000).rem_euclid(8) as usize];
    rng.below(2) == 0 && rng.unit() < moon && u64::from(brightness) <= rng.below(8)
}
