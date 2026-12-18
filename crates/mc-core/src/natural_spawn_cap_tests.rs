//! Natural population at a reduced Overworld monster limit.
use super::*;
use crate::dimensions::Dimension;
use crate::natural_spawn::{census, run};

fn configure(state: &mut TickState, limit: u8) {
    state.overworld_monster_cap = limit.try_into().unwrap();
}

#[test]
fn ordinary_packs_respect_local_limits_without_changing_other_dimensions_or_creatures() {
    for (dimension, category, limit, expected) in [
        (Dimension::Overworld, MobCategory::Monster, 1, 1),
        (Dimension::Overworld, MobCategory::Monster, 48, 48),
        (Dimension::Nether, MobCategory::Monster, 48, 70),
        (Dimension::End, MobCategory::Monster, 48, 70),
        (Dimension::Overworld, MobCategory::Creature, 1, 10),
    ] {
        let mut state = habitat(category);
        state.dimension = dimension;
        configure(&mut state, limit);
        let players = [[0.5, 65.0, 0.5]; 2];
        census(&mut state, &players);
        let mut changes = ChangeSet::default();
        // Give packs ample global room so that only the local check can stop them.
        for seed in 0..16_384 {
            spawn_group(
                &mut state,
                &players,
                players[0],
                category,
                100,
                &mut Rng(seed),
                &mut changes,
            );
            if changes.entities_spawned.len() > expected {
                break;
            }
        }
        eprintln!(
            "local {dimension:?} {category:?}: limit={limit} new={}",
            changes.entities_spawned.len()
        );
        assert_eq!(
            changes.entities_spawned.len(),
            expected,
            "{dimension:?} {category:?}"
        );
        assert_eq!(count(&state, category), expected);
    }
}

fn fill(state: &mut TickState, passes: u64) -> usize {
    let mut changes = ChangeSet::default();
    for _ in 0..passes {
        state.tick += 1;
        run(state, &mut changes);
    }
    assert!(changes.entities_removed.is_empty());
    changes.entities_spawned.len()
}

#[test]
fn area_limits_count_shared_chunks_once_and_never_remove_existing_monsters() {
    for (limit, radius, expected) in [(70, 8, 70), (48, 8, 48), (48, 6, 28)] {
        let mut state = habitat(MobCategory::Monster);
        configure(&mut state, limit);
        state.gamerules.insert("spawn_mobs".into(), "false".into());
        let origin = join(&mut state);
        let _ = run_tick(
            &mut state,
            &[PlayerInput::Join {
                connection: ConnectionId(2),
                uuid: uuid::Uuid::from_u128(2),
                name: "shared".into(),
                permission_level: 0,
            }],
        );
        let observer = state.connections.entity_of(ConnectionId(2)).unwrap();
        state
            .entities
            .set_pos(state.entities.slot_of(observer).unwrap(), origin);
        // Join may land on either side of the world-spawn chunk boundary.
        let center = mc_world::ChunkPos {
            x: (origin[0].floor() as i32).div_euclid(16),
            z: (origin[2].floor() as i32).div_euclid(16),
        };
        let cells = crate::world::chunks_in_radius(center, radius);
        let wanted = cells.iter().map(|p| (*p, 0)).collect();
        state.world.ensure_blocking(&wanted);
        state
            .world
            .set_active_chunks(cells.into_iter().collect(), state.tick);
        state.gamerules.insert("spawn_mobs".into(), "true".into());
        let spawned = fill(&mut state, 80);
        eprintln!(
            "shared observers: origin={origin:?} center={center:?} limit={limit} radius={radius} new={spawned}"
        );
        assert_eq!(spawned, expected);
        assert_eq!(count(&state, MobCategory::Monster), expected);
        if limit == 48 && radius == 8 {
            let kind = state.registry.entity_type_id("minecraft:skeleton").unwrap();
            for i in 0..12 {
                state.spawn_mob(
                    kind,
                    [origin[0] + 1.0 + f64::from(i), origin[1], origin[2]],
                    20.0,
                );
            }
            let before: Vec<_> = state
                .entities
                .slots()
                .map(|s| state.entities.body(s).id)
                .collect();
            assert_eq!(fill(&mut state, 40), 0);
            let retained = count(&state, MobCategory::Monster);
            eprintln!("existing: limit={limit} retained={retained}");
            assert_eq!(retained, 60);
            assert!(
                before
                    .iter()
                    .all(|id| state.entities.slot_of(*id).is_some())
            );
        }
    }
}

#[test]
fn a_seventh_active_chunk_opens_the_first_slot_at_48_but_not_a_second_slot() {
    for (limit, eligible, expected) in [(48, 6, 0), (48, 7, 1), (70, 4, 0), (70, 5, 1)] {
        let mut state = habitat(MobCategory::Monster);
        state.gamerules.insert("spawn_mobs".into(), "false".into());
        join(&mut state);
        configure(&mut state, limit);
        state.gamerules.insert("spawn_mobs".into(), "true".into());
        state.world.set_active_chunks(
            (0..eligible)
                .map(|x| mc_world::ChunkPos { x: x - 3, z: 3 })
                .collect(),
            state.tick,
        );
        let spawned = fill(&mut state, 256);
        eprintln!("boundary: limit={limit} eligible={eligible} new={spawned}");
        assert_eq!(spawned, expected, "{limit} in {eligible} chunks");
    }
}

#[test]
fn separated_observers_add_only_their_own_eligible_area() {
    let mut state = habitat(MobCategory::Monster);
    configure(&mut state, 48);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let origin = join(&mut state);
    let _ = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: uuid::Uuid::from_u128(2),
            name: "second".into(),
            permission_level: 0,
        }],
    );
    let second = state.connections.entity_of(ConnectionId(2)).unwrap();
    state.entities.set_pos(
        state.entities.slot_of(second).unwrap(),
        [origin[0] + 320.0, origin[1], origin[2]],
    );
    let cells: Vec<_> = [0, 20]
        .into_iter()
        .flat_map(|x| crate::world::chunks_in_radius(mc_world::ChunkPos { x, z: 0 }, 4))
        .collect();
    let wanted = cells.iter().map(|p| (*p, 0)).collect();
    state.world.ensure_blocking(&wanted);
    state
        .world
        .set_active_chunks(cells.into_iter().collect(), state.tick);
    state.gamerules.insert("spawn_mobs".into(), "true".into());
    // Two 9x9 squares: floor(162 * 48 / 289) = 26, not the per-player 48.
    assert_eq!(fill(&mut state, 80), 26);
    assert_eq!(count(&state, MobCategory::Monster), 26);
    let western = state
        .entities
        .slots()
        .filter(|s| {
            matches!(state.entities.body(*s).kind, EntityKind::Mob { .. })
                && state.entities.pos(*s)[0] < 160.0
        })
        .count();
    eprintln!("separate observers: west={western} east={}", 26 - western);
    assert!((1..26).contains(&western));
}
