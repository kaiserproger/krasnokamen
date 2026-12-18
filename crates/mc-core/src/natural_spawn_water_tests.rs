//! Compare natural admissions before motion with the first published entity views.
use super::*;
use crate::boundary::{ChunkPos, PlayerInput};
use crate::tick::run_tick;
use mc_domain::ConnectionId;
use uuid::Uuid;

fn joined(biome: &'static str, y: i32) -> (TickState, EntityId, [f64; 3]) {
    static REGISTRY: std::sync::LazyLock<Arc<crate::registry::CoreRegistry>> =
        std::sync::LazyLock::new(|| {
            let root =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla/26.3");
            Arc::new(crate::registry::CoreRegistry::load(Some(&root)).unwrap())
        });
    let mut state = flat_with_registry(biome, y, Arc::clone(&REGISTRY));
    state.gamerules.insert("respawn_radius".into(), "0".into());
    let connection = ConnectionId(1);
    let (output, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: Uuid::from_u128(1),
            name: "observer".into(),
            permission_level: 0,
        }],
    );
    let player = state.connections.entity_of(connection).unwrap();
    let pos = output.snapshot.entities.get(player).unwrap().position;
    census(&mut state, &[pos]);
    (state, player, pos)
}

fn first_view(state: &mut TickState, player: EntityId, id: EntityId, name: &str) -> [f64; 3] {
    let slot = state.entities.slot_of(id).unwrap();
    let uuid = state.entities.row(slot).uuid;
    let pos = state.entities.pos(slot);
    let type_id = state.registry.entity_type_id(name).unwrap();
    assert!(
        state.entities.mob_slots(type_id).any(|mob| mob == slot),
        "{name}"
    );
    let [bx, by, bz] = pos.map(|v| v.floor() as i32);
    let feet = state.world.block_at(bx, by, bz).unwrap();
    // Commit the actual admission before any autonomous step can move the body.
    state.tick_control.set_frozen(true);
    let (output, _, _) = run_tick(state, &[]);
    state.tick_control.set_frozen(false);
    let snapshot = &output.snapshot;
    let (px, pz) = chunk_of(snapshot.entities.get(player).unwrap().position);
    let (x, z) = chunk_of(pos);
    assert!((x - px).abs().max((z - pz).abs()) <= state.config_view_distance);
    let chunk = ChunkPos { x, z };
    let resident = snapshot
        .chunks
        .iter()
        .find(|entry| entry.pos == chunk)
        .unwrap();
    let block = resident
        .chunk
        .get_block(bx.rem_euclid(16) as u8, by, bz.rem_euclid(16) as u8);
    assert_eq!(block, Some(mc_world::BlockStateId(feet)));
    let seen = snapshot
        .entities
        .in_chunk(chunk)
        .find(|view| view.id == id)
        .unwrap();
    assert_eq!(
        (seen.uuid, seen.type_id, seen.position),
        (uuid, type_id, pos)
    );
    eprintln!("{name} admitted and published: {id:?} {uuid} {pos:?} feet={feet} chunk={chunk:?}");
    pos
}

#[test]
fn land_packs_reject_wet_bodies_but_can_enter_water_after_publication() {
    // Stock 26.3 plains draws: each first member lands in the centre, and
    // the rest of the possible pack positions are underwater in every arm.
    for (name, category, seed) in [
        ("minecraft:cow", MobCategory::Creature, 616),
        ("minecraft:creeper", MobCategory::Monster, 616),
        ("minecraft:zombie", MobCategory::Monster, 10985),
        ("minecraft:skeleton", MobCategory::Monster, 1193),
    ] {
        let (mut state, player, pos) = joined("minecraft:plains", 65);
        if category == MobCategory::Creature {
            state.day_time = 6_000;
        }
        let air = state.registry.states.air;
        let water = state.registry.states.water;
        let flow = state.registry.states.water_levels[1];
        let stem = crate::portals::state_id(&state, "minecraft:kelp_plant", &[]);
        let kelp = crate::portals::state_id(&state, "minecraft:kelp", &[]);
        let fan = |wet| {
            crate::portals::state_id(
                &state,
                "minecraft:dead_tube_coral_wall_fan",
                &[("waterlogged", wet)],
            )
        };
        let (wet_fan, dry_fan) = (fan("true"), fan("false"));
        for x in 29..=35 {
            for z in -3..=3 {
                state.world.set_block(x, 65, z, water);
                state.world.set_block(x, 66, z, water);
            }
        }
        // Back the north-facing fan; it has no solid collision in either state.
        state
            .world
            .set_block(32, 66, 1, state.registry.states.stone);
        let mut attempt = |habitat: &str, lower, upper| {
            state.world.set_block(32, 65, 0, lower);
            state.world.set_block(32, 66, 0, upper);
            let cells = [65, 66].map(|y| state.world.block_at(32, y, 0).unwrap());
            assert_eq!(cells, [lower, upper]);
            let mut changes = ChangeSet::default();
            spawn_group_at(
                &mut state,
                &[pos],
                [32, 65, 0],
                category,
                1,
                &mut Rng(seed),
                &mut changes,
            );
            let ids = changes.entities_spawned;
            eprintln!("{name} {habitat} at [32,65,0] cells={cells:?}: {ids:?}");
            ids
        };
        for (habitat, lower, upper) in [
            ("source", water, water),
            ("flowing", flow, air),
            ("kelp", stem, kelp),
            ("waterlogged head only", air, wet_fan),
        ] {
            let ids = attempt(habitat, lower, upper);
            assert!(ids.is_empty(), "{name} admitted in {habitat}: {ids:?}");
        }
        let dry = attempt("dry beside water", air, dry_fan);
        assert_eq!(dry.len(), 1, "missing dry {name}");
        let id = dry[0];
        let at = first_view(&mut state, player, id, name);
        assert_eq!(at, [32.5, 65.0, 0.5]);
        assert!(!crate::fluids::water_at_point(&state, at));

        // A subsequent horizontal impulse, not a teleport or a new spawn.
        let slot = state.entities.slot_of(id).unwrap();
        let uuid = state.entities.row(slot).uuid;
        state.entities.set_vel(slot, [20.0, 0.0, 0.0]);
        state.entities.set_horizontal_impulse(slot, [20.0, 0.0]);
        let (next, _, _) = run_tick(&mut state, &[]);
        let moved = next.snapshot.entities.get(id).unwrap();
        assert_eq!(moved.uuid, uuid);
        assert!(!next.changes.entities_spawned.contains(&id));
        assert!(
            moved.position[0] >= 33.0 && crate::fluids::water_at_point(&state, moved.position),
            "{name}: {:?}",
            moved.position
        );
        eprintln!("{name} later entry: {id:?} {uuid} {:?}", moved.position);
    }
}

#[test]
fn ocean_pack_publishes_a_cod_in_water() {
    let (mut state, player, pos) = joined("minecraft:ocean", 55);
    for y in 54..=56 {
        state.world.set_block(32, y, 0, state.registry.states.water);
    }
    let mut changes = ChangeSet::default();
    spawn_group_at(
        &mut state,
        &[pos],
        [32, 55, 0],
        MobCategory::WaterAmbient,
        1,
        &mut Rng(616),
        &mut changes,
    );
    let id = changes.entities_spawned[0];
    let at = first_view(&mut state, player, id, "minecraft:cod");
    assert_eq!(at, [32.5, 55.0, 0.5]);
    assert!(crate::fluids::water_at_point(&state, at));
}

#[test]
fn patrol_rejects_a_submerged_captain() {
    let attempt = |kelp_at: Option<[f64; 3]>| {
        let (mut state, player, pos) = joined("minecraft:plains", 65);
        state.day_time = 126_000;
        if let Some(at) = kelp_at {
            let [x, y, z] = at.map(|v| v.floor() as i32);
            for (level, plant) in [(y, "minecraft:kelp_plant"), (y + 1, "minecraft:kelp")] {
                let block = crate::portals::state_id(&state, plant, &[]);
                state.world.set_block(x, level, z, block);
            }
            assert!(crate::fluids::water_at_point(&state, at));
        }
        let mut changes = ChangeSet::default();
        patrols::run(&mut state, &[(player, pos)], &mut Rng(31), &mut changes);
        changes
            .entities_spawned
            .first()
            .map(|&id| first_view(&mut state, player, id, "minecraft:pillager"))
    };
    let dry = attempt(None).expect("dry patrol captain");
    assert!(
        attempt(Some(dry)).is_none(),
        "patrol admitted through kelp at {dry:?}"
    );
}

#[test]
fn phantom_rejects_water_crossing_only_the_side_of_its_body() {
    for wet in [false, true] {
        let (mut state, player, pos) = joined("minecraft:plains", 65);
        state
            .players
            .get_mut(&player)
            .unwrap()
            .statistics
            .set_custom(mc_data::statistics::CustomStat::TimeSinceRest, 240_000);
        // The integer spawn centre straddles x=-8 and x=-7. Keep the anchor dry.
        let x = if wet { -8 } else { -9 };
        state
            .world
            .set_block(x, 89, -4, state.registry.states.water);
        let mut changes = ChangeSet::default();
        phantoms::run(&mut state, &[(player, pos)], &mut Rng(7), &mut changes);
        let at = changes
            .entities_spawned
            .first()
            .map(|&id| first_view(&mut state, player, id, "minecraft:phantom"));
        if wet {
            assert!(at.is_none(), "phantom admitted overlapping water: {at:?}");
        } else {
            assert_eq!(at, Some([-7.0, 89.0, -4.0]));
        }
    }
}
