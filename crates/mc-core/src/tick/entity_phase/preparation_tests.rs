use super::*;

#[test]
fn sparse_ranges_rebuild_targets_and_breeding_indices_after_owner_decisions() {
    let (mut state, resting) = resting_cow();
    let player = join_zombie_target(&mut state, [8.5, 101.0, 8.5]);
    let viewer = state.entities.slot_of(player).unwrap();
    state.entities.set_rot(viewer, -90.0, 0.0);
    let target = state.entities.row(viewer).uuid;
    let cow = state.registry.cow_type_id;
    let mut periods = vec![0; 3 * PREP_CHUNK + 32];
    periods[resting.0 as usize] = MOB_FAR_PERIOD as u8;
    let mut breeders = Vec::new();
    while state.entities.len() < 3 * PREP_CHUNK {
        let index = state.entities.len();
        let id = state.spawn_mob(cow, [9.5, 101.0, 8.5], 10.0);
        if index % PREP_CHUNK == 7 && index / PREP_CHUNK != 1 {
            let slot = state.entities.slot_of(id).unwrap();
            state.entities.row_mut(slot).love = 600;
            periods[index] = 1;
            breeders.push(id);
        }
    }
    let mut spawn = |name: &str| {
        let kind = crate::piglin::type_id_of(name).unwrap();
        let id = state.spawn_mob(kind, [12.5, 101.0, 8.5], 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        periods[slot.0 as usize] = 1;
        slot
    };
    let angry = spawn("minecraft:enderman");
    let frozen = spawn("minecraft:creaking");
    let piglin = spawn("minecraft:piglin");
    let npc = spawn("minecraft:villager");
    let last = spawn("minecraft:cow");
    spawn("minecraft:creeper");
    state.entities.row_mut(last).love = 600;
    state.entities.set_pos(last, [9.5, 101.0, 8.5]);
    breeders.push(state.entities.body(last).id);
    state
        .entities
        .row_mut(angry)
        .set_special_mob(crate::special_mobs::Retained::Enderman {
            target,
            until: state.tick + 1,
        });
    state.entities.set_horizontal_impulse(frozen, [0.5, 0.0]);
    let row = state.entities.row_mut(npc);
    row.controls.no_ai = true;
    row.persistent = true;
    row.villager = Some(Box::new(crate::villager::VillagerState {
        navigation_path: vec![crate::boundary::BlockPos {
            x: 14,
            y: 101,
            z: 8,
        }],
        ..Default::default()
    }));
    let gold = crate::crafter::tests::stack(&state, "gold_ingot", 1);
    let item = crate::tick::spawn_item_entity(&mut state, [13.5, 101.0, 8.5], gold);
    let item = state.entities.slot_of(item).unwrap();
    state.entities.body_mut(item).pickup_delay = 0;
    state.entities.prepare_motion_hints(&state.registry);
    let mut parallel = PrepChunk::default();
    for changed in [false, true] {
        if changed {
            state.tick += 1;
            state.entities.set_rot(viewer, 90.0, 0.0);
            state.entities.body_mut(item).pickup_delay = 4;
            state
                .world
                .set_block(8, 101, 8, state.registry.states.water);
            assert!(!state.world.overlay_is_empty());
            parallel.rows.clear();
            parallel.specials.clear();
            parallel.resting.clear();
        }
        let env = PrepEnv {
            targets_empty: false,
            villagers_empty: false,
            unchanged_since: state.entity_phase_revision,
            rest_proofs: None,
            passive: None,
        };
        let mut serial = PrepChunk::default();
        prepare_rows(&state, &periods, &env, false, &mut serial);
        prepare_rows(&state, &periods, &env, true, &mut parallel);
        assert_eq!(format!("{:?}", parallel.rows), format!("{:?}", serial.rows));
        assert_eq!(parallel.summary, serial.summary);
        assert_eq!(parallel.specials, serial.specials);
        assert!(!serial.specials.is_empty());
        assert_eq!(parallel.resting, serial.resting);
        assert_eq!(serial.resting.contains(&resting), !changed);
        assert!(serial.rare.is_empty() && parallel.rare.is_empty());
        let row = |slot| parallel.rows.iter().find(|row| row.slot == slot).unwrap();
        assert_eq!(row(angry).chaser, !changed);
        assert_eq!(row(angry).enderman_target, (!changed).then_some(player));
        assert_eq!(row(frozen).standing, !changed);
        assert_eq!(
            row(frozen).horizontal_impulse[0],
            if changed { 0.5 } else { 0.0 }
        );
        assert_eq!(
            matches!(row(piglin).rare_motion, RareMotion::Gold(_)),
            !changed
        );
        assert!(matches!(row(npc).rare_motion, RareMotion::Plugin(_)));
        let cell = &parallel.summary.cow_cells[&(2, 2)];
        assert_eq!(
            cell.iter()
                .map(|&i| parallel.rows[i].id)
                .collect::<Vec<_>>(),
            breeders
        );
    }
}
