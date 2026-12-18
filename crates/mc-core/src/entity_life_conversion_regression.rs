use std::sync::Arc;

use crate::bees::tests::{item, mob, place, state};
use crate::boundary::BlockPos;

#[test]
fn submerged_zombie_converts_once_with_equipment_through_native_ticks() {
    let mut state = state(None);
    state.day_time = 18000;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    place(
        &mut state,
        BlockPos { x: 4, y: 200, z: 4 },
        "minecraft:stone",
    );
    let stone = state.registry.states.stone;
    for y in 201..=204 {
        state.world.set_block(4, y, 4, state.registry.states.water);
        for (x, z) in [(3, 4), (5, 4), (4, 3), (4, 5)] {
            state.world.set_block(x, y, z, stone);
        }
    }
    state.world.set_block(4, 205, 4, stone);
    let zombie = mob(&mut state, "minecraft:zombie", [4.5, 201.0, 4.5]);
    let slot = state.entities.slot_of(zombie).unwrap();
    let original_uuid = state.entities.row(slot).uuid;
    let sword = item(&state, "minecraft:golden_sword", 1);
    {
        let row = state.entities.row_mut(slot);
        row.persistent = true;
        row.controls.no_gravity = true;
        row.speed = 0.0;
        Arc::make_mut(&mut row.appearance).equipment[0] = Some(sword.clone());
    }
    for _ in 0..900 {
        let slot = state.entities.slot_of(zombie).unwrap();
        let body = state.entities.body(slot);
        let eye = crate::contact_hazards::eye_height(
            body.kind,
            state.entities.row(slot).appearance.pose,
            body.height,
        );
        let pos = state.entities.pos(slot);
        assert!(
            crate::fluids::water_at_point(&state, [pos[0], pos[1] + eye, pos[2]]),
            "zombie left the water at {pos:?}"
        );
        crate::tick::run_tick(&mut state, &[]);
    }
    assert!(state.entities.slot_of(zombie).is_some());
    crate::tick::run_tick(&mut state, &[]);
    assert!(
        state.entities.slot_of(zombie).is_none(),
        "zombie still exists after stock's 901 wet ticks"
    );
    let target = state.registry.entity_type_id("minecraft:drowned").unwrap();
    let mut drowned = state.entities.mob_slots(target);
    let successor = drowned.next().expect("one drowned successor");
    assert!(
        drowned.next().is_none(),
        "conversion created multiple successors"
    );
    let row = state.entities.row(successor);
    assert_ne!(row.uuid, original_uuid);
    assert_eq!(row.appearance.equipment[0], Some(sword));
}
