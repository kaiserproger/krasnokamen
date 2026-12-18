//! Creeper-style explosions (vanilla `ServerExplosion`, ADR 0013).
//!
//! [`apply`] runs at merge for an [`IntentKind::Explode`](crate::intent::IntentKind):
//! damage is planned first (distance falloff times the share of the victim's
//! body in sight of the centre), then the blast rays decide which blocks
//! break. Blocks break through the ordinary block pipeline (merge writes,
//! unsupported-block pops, fluid scheduling); their loot uses the vanilla
//! block tables with explosion decay (each drop survives with `1 / power`).

use std::collections::BTreeSet;

use rustc_hash::{FxHashMap, FxHashSet};

use mc_physics::BlockMaterial;
use mc_world::BlockStateId;

use crate::boundary::{BlockPos, ExplosionEvent};
use crate::entities::EntityKind;
use crate::hostile::{Special, sight_clear, special_of};
use crate::natural_spawn::Rng;
use crate::registry::CoreRegistry;
use crate::tick::TickState;
use mc_domain::EntityId;
use mc_survival::DamageKind;

/// Blast resistance of unbreakable blocks (bedrock).
const IMMUNE: f32 = 3_600_000.0;
/// Without the vanilla table: obsidian-class blocks.
const OBSIDIAN: f32 = 1200.0;
/// Without the vanilla table: water and lava.
const FLUID: f32 = 100.0;
/// Without the vanilla table: any other solid block (stone-ish).
const SOLID: f32 = 3.0;
/// Eye height of a player (knockback direction).
const PLAYER_EYE: f64 = 1.62;

/// Tick-local exposure results. The ray grid depends only on the explosion
/// centre and victim bounds while the merge world is unchanged.
#[derive(Default)]
pub(crate) struct ExposureCache {
    tick: u64,
    values: FxHashMap<ExposureKey, f32>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct ExposureKey {
    center: [u64; 3],
    min: [u64; 3],
    max: [u64; 3],
}

impl ExposureKey {
    fn new(min: [f64; 3], max: [f64; 3], center: [f64; 3]) -> Self {
        Self {
            center: center.map(f64::to_bits),
            min: min.map(f64::to_bits),
            max: max.map(f64::to_bits),
        }
    }
}

/// Blast resistance of a block state; `None` for air (rays pass freely).
/// Vanilla values from `reports/block_explosion.json` when the registry
/// loaded them; otherwise bedrock-class blocks are immune, obsidian-class
/// ones 1200, fluids 100 and every other solid block 3.
#[must_use]
pub fn blast_resistance(registry: &CoreRegistry, state: u32) -> Option<f32> {
    let block = &registry.blocks.by_id(BlockStateId(state))?.block;
    let path = block.id.path();
    if matches!(path, "air" | "cave_air" | "void_air") {
        return None;
    }
    if let Some(table) = &registry.explosion {
        return table.resistance(state);
    }
    Some(match registry.materials.classify(state) {
        BlockMaterial::Air => 0.0,
        BlockMaterial::Water | BlockMaterial::Lava => FLUID,
        BlockMaterial::Solid => match path {
            "bedrock"
            | "barrier"
            | "end_portal"
            | "end_portal_frame"
            | "end_gateway"
            | "command_block"
            | "chain_command_block"
            | "repeating_command_block"
            | "structure_block"
            | "jigsaw" => IMMUNE,
            "obsidian" | "crying_obsidian" | "respawn_anchor" => OBSIDIAN,
            _ => SOLID,
        },
    })
}

/// Apply one blast: stage entity damage, block removal, drops and the
/// client event.
pub(crate) fn apply(
    state: &mut TickState,
    source: Option<EntityId>,
    center: [f64; 3],
    power: f32,
    mob_grief: Option<crate::command_rules::MobGrief>,
    kill_credit: Option<(EntityId, u32)>,
) {
    let mut rng = Rng((state.world.seed() as u64)
        ^ state.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (source.map_or(0, |id| id.0) as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    // Vanilla hurts entities before the blocks go (cover still counts).
    let removed = pending_removals(state);
    let knockback = hurt_entities(state, source, center, power, kill_credit, &removed);
    let breaks_blocks =
        mob_grief.is_none_or(|grief| crate::command_rules::mob_griefing(state, grief));
    let mut blocks = if breaks_blocks {
        destroyed_blocks(state, center, power, &mut rng, &removed)
    } else {
        BTreeSet::new()
    };
    // A protected zone's blocks survive every blast, whoever lit it.
    blocks.retain(|&(x, y, z)| !crate::plugin_player::protects_cell(state, BlockPos { x, y, z }));
    let air = state.registry.states.air;
    let mut spawned: Vec<EntityId> = Vec::new();
    let decay = crate::command_rules::boolean(
        state,
        if mob_grief.is_some() {
            crate::command_rules::BoolRule::MOB_EXPLOSION_DROP_DECAY
        } else {
            crate::command_rules::BoolRule::TNT_EXPLOSION_DROP_DECAY
        },
    );
    for &(x, y, z) in &blocks {
        let pos = BlockPos { x, y, z };
        let Some(old) = state.world.block_at(x, y, z) else {
            continue;
        };
        // TNT is a chain fuse, never explosion loot. A disabled TNT rule
        // suppresses priming but the blast still destroys it without a drop.
        if crate::tnt::is_tnt(&state.registry, old) {
            let fuse = crate::tnt::DEFAULT_FUSE / 8
                + (rng.next() % u64::from(crate::tnt::DEFAULT_FUSE / 4)) as u32;
            if crate::tnt::prime_block(state, pos, fuse).is_none() {
                crate::plugin_inventories::invalidate_block(state, pos);
                state.write_block(pos, air);
            }
            // Priming removes TNT from the live world before the normal block
            // phase. Later same-tick blasts must ray-cast that new occlusion.
            state.explosion_exposure.values.clear();
            continue;
        }
        let rolled =
            if crate::command_rules::boolean(state, crate::command_rules::BoolRule::BLOCK_DROPS) {
                crate::block_drop_context::explosion_drops(
                    state,
                    pos,
                    old,
                    decay.then_some(power),
                    rng.next(),
                )
            } else {
                Ok(Vec::new())
            };
        let Some(drops) = crate::block_drop_context::admit(state, pos, rolled) else {
            continue;
        };
        state.stage_container_removal(pos, !crate::block_drop_context::retains_contents(&drops));
        state.merge_block_writes.push((pos, air));
        state.spawn_block_loot(pos, drops, rng.next(), &mut spawned);
    }
    state.hostile.spawned.append(&mut spawned);
    state.hostile.explosions.push(ExplosionEvent {
        center,
        radius: power,
        blocks: blocks.len() as u32,
        knockback,
    });
}

/// Vanilla ExplosionInteraction.NONE: entity damage and packets, no block loot.
pub(crate) fn apply_no_blocks(
    state: &mut TickState,
    center: [f64; 3],
    power: f32,
    excluded: &[EntityId],
) {
    let pending = state.merge_damage.len();
    let removed = pending_removals(state);
    let mut knockback = hurt_entities(state, None, center, power, None, &removed);
    let mut index = 0;
    state.merge_damage.retain(|(slot, _)| {
        index += 1;
        index <= pending || !excluded.contains(&state.entities.body(*slot).id)
    });
    knockback.retain(|(id, _)| !excluded.contains(id));
    state.hostile.explosions.push(ExplosionEvent {
        center,
        radius: power,
        blocks: 0,
        knockback,
    });
}

fn pending_removals(state: &TickState) -> FxHashSet<BlockPos> {
    // An earlier blast in this merge has already breached its blocks, even
    // though the block phase has not committed the removals to the world.
    let air = state.registry.states.air;
    let mut removed = FxHashSet::default();
    for &(pos, block) in &state.merge_block_writes {
        if block == air {
            removed.insert(pos);
        } else {
            removed.remove(&pos);
        }
    }
    removed
}

/// Vanilla `ServerExplosion.calculateExplodedPositions`: rays from the
/// centre through the faces of a 16x16x16 grid lose strength to each block's
/// resistance; every non-air, non-fluid block they still hit with strength
/// left breaks.
fn destroyed_blocks(
    state: &TickState,
    center: [f64; 3],
    power: f32,
    rng: &mut Rng,
    removed: &FxHashSet<BlockPos>,
) -> BTreeSet<(i32, i32, i32)> {
    let mut out = BTreeSet::new();
    for gx in 0..16 {
        for gy in 0..16 {
            for gz in 0..16 {
                if gx != 0 && gx != 15 && gy != 0 && gy != 15 && gz != 0 && gz != 15 {
                    continue;
                }
                let axis = |g: i32| f64::from(g as f32 / 15.0 * 2.0 - 1.0);
                let mut direction = [axis(gx), axis(gy), axis(gz)];
                let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
                direction = direction.map(|v| v / length);
                let mut strength = power * (0.7 + rng.unit() as f32 * 0.6);
                let mut at = center;
                while strength > 0.0 {
                    let [x, y, z] = at.map(|v| v.floor() as i32);
                    if !removed.contains(&BlockPos { x, y, z }) {
                        let Some(block) = state.world.block_at(x, y, z) else {
                            break;
                        };
                        if let Some(resistance) = blast_resistance(&state.registry, block) {
                            strength -= (resistance + 0.3) * 0.3;
                            if strength > 0.0
                                && !state.registry.materials.classify(block).is_fluid()
                            {
                                out.insert((x, y, z));
                            }
                        }
                    }
                    for (v, d) in at.iter_mut().zip(direction) {
                        *v += d * 0.3;
                    }
                    strength -= 0.225;
                }
            }
        }
    }
    out
}

/// Vanilla `hurtEntities`: damage `((i^2 + i) / 2 * 7 * 2p + 1)` with impact
/// `i = (1 - distance / 2p) * exposure`. Only player damage is scaled by
/// difficulty. Returns the knockback of hit players (blocks/tick).
fn hurt_entities(
    state: &mut TickState,
    source: Option<EntityId>,
    center: [f64; 3],
    power: f32,
    kill_credit: Option<(EntityId, u32)>,
    removed: &FxHashSet<BlockPos>,
) -> Vec<(EntityId, [f64; 3])> {
    let reach = f64::from(power) * 2.0;
    let mut hits = Vec::new();
    let mut knockback = Vec::new();
    for index in 0..state.entities.len() {
        let slot = crate::entities::EntitySlot(index as u32);
        let (body, has_tnt, has_falling) = {
            let row = state.entities.row(slot);
            (
                *state.entities.body(slot),
                row.tnt.is_some(),
                row.falling.is_some(),
            )
        };
        if Some(body.id) == source || !body.alive || has_tnt || has_falling {
            continue;
        }
        let is_player = match body.kind {
            EntityKind::Player { .. } => {
                if state
                    .players
                    .get(&body.id)
                    .is_none_or(|player| player.creative() || player.spectator())
                    || state.entity_session_locked(body.id)
                {
                    continue;
                }
                true
            }
            EntityKind::Mob { type_id } => {
                if state
                    .registry
                    .blueprint(type_id)
                    .is_none_or(|blueprint| special_of(blueprint) == Some(Special::Projectile))
                {
                    continue;
                }
                false
            }
            EntityKind::Item { .. } | EntityKind::ExperienceOrb { .. } => continue,
        };
        let pos = state.entities.pos(slot);
        let distance = pos
            .iter()
            .zip(center)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt()
            / reach;
        if distance > 1.0 {
            continue;
        }
        let min = [pos[0] - body.half_width, pos[1], pos[2] - body.half_width];
        let max = [
            pos[0] + body.half_width,
            pos[1] + body.height,
            pos[2] + body.half_width,
        ];
        let exposure = if removed.is_empty() {
            cached_seen_percent(state, min, max, center)
        } else {
            // Bounds and centre no longer identify the cached occlusion.
            sample_exposure(min, max, |from| {
                crate::hostile::ray_clear(from, center, |x, y, z| {
                    removed.contains(&BlockPos { x, y, z })
                        || state.world.block_at(x, y, z).is_some_and(|id| {
                            state.registry.materials.classify(id) != BlockMaterial::Solid
                        })
                })
            })
        };
        let impact = (1.0 - distance) * f64::from(exposure);
        let damage = ((impact * impact + impact) / 2.0 * 7.0 * reach + 1.0) as f32;
        hits.push((
            slot,
            if is_player {
                state.difficulty.scale_mob_damage(damage)
            } else {
                damage
            },
        ));
        if is_player {
            let eye = [pos[0], pos[1] + PLAYER_EYE, pos[2]];
            let away: [f64; 3] = std::array::from_fn(|axis| eye[axis] - center[axis]);
            let length = away.iter().map(|v| v * v).sum::<f64>().sqrt();
            if length > 0.0 {
                knockback.push((body.id, away.map(|v| v / length * impact)));
            }
        }
    }
    for (slot, amount) in hits {
        state.merge_damage.push((
            slot,
            crate::tick::DamagePiece {
                physical: None,
                custom_armor: false,
                amount,
                kind: DamageKind::Explosion,
                source: Some(crate::intent::DamageSource::Explosion {
                    source,
                    position: center,
                    kill_credit,
                }),
            },
        ));
    }
    knockback
}

/// Vanilla `getSeenPercent`: the share of a grid of points over the body
/// box with a clear line to the centre.
pub(crate) fn seen_percent(
    state: &TickState,
    min: [f64; 3],
    max: [f64; 3],
    center: [f64; 3],
) -> f32 {
    sample_exposure(min, max, |from| sight_clear(state, from, center))
}

fn sample_exposure(min: [f64; 3], max: [f64; 3], visible: impl Fn([f64; 3]) -> bool) -> f32 {
    let step: [f64; 3] = std::array::from_fn(|axis| 1.0 / ((max[axis] - min[axis]) * 2.0 + 1.0));
    let offset = |axis: usize| (1.0 - (1.0 / step[axis]).floor() * step[axis]) / 2.0;
    let (x_offset, z_offset) = (offset(0), offset(2));
    let (mut clear, mut total) = (0_u32, 0_u32);
    let mut fx = 0.0;
    while fx <= 1.0 {
        let mut fy = 0.0;
        while fy <= 1.0 {
            let mut fz = 0.0;
            while fz <= 1.0 {
                let from = [
                    min[0] + (max[0] - min[0]) * fx + x_offset,
                    min[1] + (max[1] - min[1]) * fy,
                    min[2] + (max[2] - min[2]) * fz + z_offset,
                ];
                if visible(from) {
                    clear += 1;
                }
                total += 1;
                fz += step[2];
            }
            fy += step[1];
        }
        fx += step[0];
    }
    clear as f32 / total as f32
}

fn cached_seen_percent(
    state: &mut TickState,
    min: [f64; 3],
    max: [f64; 3],
    center: [f64; 3],
) -> f32 {
    if state.explosion_exposure.tick != state.tick {
        state.explosion_exposure.tick = state.tick;
        state.explosion_exposure.values.clear();
    }
    let key = ExposureKey::new(min, max, center);
    if let Some(&exposure) = state.explosion_exposure.values.get(&key) {
        return exposure;
    }
    let exposure = seen_percent(state, min, max, center);
    state.explosion_exposure.values.insert(key, exposure);
    exposure
}

#[cfg(test)]
#[path = "explosion_block_tests.rs"]
mod block_tests;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{cached_seen_percent, seen_percent};
    use crate::registry::CoreRegistry;
    use crate::tick::TickState;

    fn state() -> TickState {
        let registry = Arc::new(CoreRegistry::load(None).expect("registry"));
        let world = crate::horde_bench::flat_world(&registry);
        TickState::new(registry, world, 2, 512)
    }

    #[test]
    fn explosion_creeper_original_tamed_wolf_scenario() {
        use crate::mounts::tests::{hold, slot, spawn, use_entity};
        use crate::tick::run_tick;
        use mc_survival::Difficulty;

        for difficulty in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
            let (mut state, player, pos) = crate::hostile_tests::setup(0.0);
            state.day_time = 18_000;
            state.difficulty = difficulty;
            state.gamerules.insert("spawn_mobs".into(), "false".into());
            state.players.get_mut(&player).unwrap().vitals.food = 17;
            let wolf = spawn(&mut state, "wolf", [pos[0] + 1.0, pos[1], pos[2]]);
            hold(&mut state, player, "bone", 1);
            run_tick(&mut state, &[use_entity(wolf)]);
            assert!(state.entities.row(slot(&state, wolf)).entity_life.tamed);
            state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::EMPTY;
            let wolf_slot = slot(&state, wolf);
            let player_slot = slot(&state, player);
            state
                .entities
                .set_pos(wolf_slot, [pos[0] + 2.5, pos[1], pos[2]]);
            state.entities.set_ground(wolf_slot, true);
            state
                .entities
                .set_pos(player_slot, [pos[0] - 2.5, pos[1], pos[2]]);
            state.entities.set_ground(player_slot, true);
            let creeper = spawn(&mut state, "creeper", pos);
            let mut exploded = false;
            for tick in 1..=36 {
                let (out, _, _) = run_tick(&mut state, &[]);
                if let Some(blast) = out.changes.explosions.first() {
                    assert_eq!(blast.center, pos);
                    assert_eq!(blast.radius, 3.0);
                    assert_eq!(
                        state.entities.pos(slot(&state, wolf)),
                        [pos[0] + 2.5, pos[1], pos[2]]
                    );
                    let wolf_hp = state.entities.row(slot(&state, wolf)).health;
                    let player_hp = state.players[&player].vitals.health;
                    println!(
                        "BLAST_HP {difficulty:?} t={tick} dog=40->{wolf_hp} player=20->{player_hp}"
                    );
                    assert!((40.0 - wolf_hp - 20.395_834).abs() < 0.001);
                    let expected_player_hp = match difficulty {
                        Difficulty::Easy => 20.0 - (20.395_834 / 2.0 + 1.0),
                        _ => 0.0,
                    };
                    assert!((player_hp - expected_player_hp).abs() < 0.001);
                    exploded = true;
                    break;
                }
                assert!(state.entities.slot_of(creeper).is_some());
            }
            assert!(exploded, "{difficulty:?}: creeper did not explode");
        }
    }

    #[test]
    fn explosion_health_matches_vanilla_for_wolf_and_player_by_difficulty() {
        use crate::boundary::PlayerInput;
        use mc_domain::ConnectionId;
        use mc_survival::Difficulty;

        for (difficulty, expected_player_damage) in [
            (Difficulty::Peaceful, 0.0_f32),
            (Difficulty::Easy, 6.166_667),
            (Difficulty::Normal, 10.333_333),
            (Difficulty::Hard, 15.5),
        ] {
            let mut state = state();
            state.world.ensure_blocking(
                &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
                    .into_iter()
                    .collect(),
            );
            crate::tick::run_tick(
                &mut state,
                &[PlayerInput::Join {
                    connection: ConnectionId(7),
                    uuid: uuid::Uuid::from_u128(7),
                    name: "blast_target".into(),
                    permission_level: 0,
                }],
            );
            state.difficulty = difficulty;
            let player = state.connections.entity_of(ConnectionId(7)).unwrap();
            let player_slot = state.entities.slot_of(player).unwrap();
            state.entities.set_pos(player_slot, [12.0, 64.0, 8.0]);
            state.entities.row_mut(player_slot).protected_until = 0;
            let wolf_type = state
                .registry
                .entity_type_id("minecraft:wolf")
                .expect("wolf type");
            let wolf = state.spawn_mob(wolf_type, [10.5, 64.0, 8.0], 100.0);
            let wolf_slot = state.entities.slot_of(wolf).unwrap();

            super::apply_no_blocks(&mut state, [8.0, 64.0, 8.0], 3.0, &[]);
            state.commit_merge_effects();

            let wolf_damage = 100.0 - state.entities.row(wolf_slot).health;
            let player_damage = 20.0 - state.players[&player].vitals.health;
            assert!(
                (wolf_damage - 20.395_834).abs() < 0.0001,
                "{difficulty:?}: wolf damage {wolf_damage}"
            );
            assert!(
                (player_damage - expected_player_damage).abs() < 0.0001,
                "{difficulty:?}: player damage {player_damage}, expected {expected_player_damage}"
            );
        }
    }

    #[test]
    fn exposure_cache_reuses_identical_bounds_only_within_one_tick() {
        let mut state = state();
        let min = [0.2, 64.0, 0.2];
        let max = [0.8, 65.8, 0.8];
        let center = [2.5, 65.0, 2.5];
        let direct = seen_percent(&state, min, max, center);

        assert_eq!(
            cached_seen_percent(&mut state, min, max, center).to_bits(),
            direct.to_bits()
        );
        assert_eq!(state.explosion_exposure.values.len(), 1);
        assert_eq!(
            cached_seen_percent(&mut state, min, max, center).to_bits(),
            direct.to_bits()
        );
        assert_eq!(state.explosion_exposure.values.len(), 1);

        state.tick += 1;
        assert_eq!(
            cached_seen_percent(&mut state, min, max, center).to_bits(),
            direct.to_bits()
        );
        assert_eq!(state.explosion_exposure.values.len(), 1);
    }

    #[test]
    fn same_tick_tnt_explosions_keep_separate_events_while_reusing_exposure() {
        let mut state = state();
        let husk = state
            .registry
            .entity_types
            .id_of(&mc_data::Identifier::parse("minecraft:husk").expect("husk id"))
            .expect("husk type");
        state.spawn_mob(husk, [0.5, 64.0, 0.5], 20.0);
        let center = [0.5, 64.0, 0.5];

        super::apply(&mut state, None, center, 4.0, None, None);
        super::apply(&mut state, None, center, 4.0, None, None);

        assert_eq!(state.hostile.explosions.len(), 2);
        assert!(
            state
                .hostile
                .explosions
                .iter()
                .all(|event| event.center == center)
        );
        assert_eq!(state.explosion_exposure.values.len(), 1);
    }

    #[test]
    fn tnt_occluder_invalidation_matches_uncached_second_blast_damage() {
        let mut state = state();
        // Blast rays only travel through resident chunks.
        state.world.ensure_blocking(
            &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
                .into_iter()
                .collect(),
        );
        let husk = state
            .registry
            .entity_types
            .id_of(&mc_data::Identifier::parse("minecraft:husk").expect("husk id"))
            .expect("husk type");
        let target = state.spawn_mob(husk, [2.5, 64.0, 0.5], 20.0);
        let slot = state.entities.slot_of(target).expect("husk slot");
        let body = *state.entities.body(slot);
        let pos = state.entities.pos(slot);
        let min = [pos[0] - body.half_width, pos[1], pos[2] - body.half_width];
        let max = [
            pos[0] + body.half_width,
            pos[1] + body.height,
            pos[2] + body.half_width,
        ];
        let center = [0.5, 64.0, 0.5];
        let tnt = state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse("minecraft:tnt").expect("TNT id"))
            .expect("TNT block")
            .default
            .0;
        state.world.set_block(1, 64, 0, tnt);
        state.world.fold_overlay();

        let before = seen_percent(&state, min, max, center);
        let _ = cached_seen_percent(&mut state, min, max, center);
        assert_eq!(state.explosion_exposure.values.len(), 1);
        super::apply(&mut state, None, center, 4.0, None, None);
        assert_eq!(state.explosion_exposure.values.len(), 0);
        assert_eq!(
            state.world.block_at(1, 64, 0),
            Some(state.registry.states.air)
        );

        let after = seen_percent(&state, min, max, center);
        assert_ne!(
            before.to_bits(),
            after.to_bits(),
            "TNT must occlude exposure"
        );
        let cached_after = cached_seen_percent(&mut state, min, max, center);
        assert_eq!(cached_after.to_bits(), after.to_bits());
        super::apply(&mut state, None, center, 4.0, None, None);
        let reach = 8.0;
        let distance = ((pos[0] - center[0]).powi(2)
            + (pos[1] - center[1]).powi(2)
            + (pos[2] - center[2]).powi(2))
        .sqrt()
            / reach;
        let impact = (1.0 - distance) * f64::from(after);
        let expected = ((impact * impact + impact) / 2.0 * 7.0 * reach + 1.0) as f32;
        let actual = state
            .merge_damage
            .last()
            .expect("second blast damage")
            .1
            .amount;
        assert_eq!(actual.to_bits(), expected.to_bits());
    }
}
