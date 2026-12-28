use super::*;
use crate::registry::CoreRegistry;
use std::sync::Arc;

#[test]
fn local_motion_preserves_zero_bits_and_interleaves_first_marks() {
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = crate::tick::TickState::new(registry, world, 0, 512);
    let ids = std::array::from_fn::<_, 4, _>(|_| {
        state.spawn_mob(state.registry.cow_type_id, [0., 64., 0.], 10.)
    });
    let store = &mut state.entities;
    let [still, timer, marked, moving] = ids.map(|id| store.slot_of(id).unwrap());
    store.body_mut(timer).attack_cooldown = 2;
    store.prepare_motion_hints(&state.registry);
    let previous = store.views();
    store.take_touched();
    store.checkpoint_captured(5);
    store.checkpoint_acknowledged(5);
    store.set_brain_impulse(marked, [1., 0.]);
    store.set_vel(marked, [2., 0., 0.]);
    store.projection_revision = u64::MAX;
    let zero = MotionResult {
        pos: [-0., 64., -0.],
        vel: [-0.; 3],
        yaw: -0.,
        pitch: -0.,
        head_yaw: -0.,
        ground: false,
        horizontal_impulse: [-0.; 2],
        air_supply: store.body(still).air_supply,
        attack_cooldown: None,
    };
    let mut marks = MotionMarks::default();
    {
        let mut range = store.motion_range();
        for slot in [still, timer, marked] {
            assert!(range.try_apply(slot, &zero, &mut marks));
        }
        assert!(range.try_apply(
            moving,
            &MotionResult {
                pos: [1., 64., 0.],
                ..zero
            },
            &mut marks
        ));
    }
    marks.publish(store, marks.cut());
    assert_eq!(store.pos(still).map(f64::to_bits), [0, 64_f64.to_bits(), 0]);
    assert_eq!(store.vel(still).map(f64::to_bits), [0; 3]);
    assert_eq!(store.rot(still).map(f32::to_bits), [0; 3]);
    assert_eq!(store.horizontal_impulse(still).map(f64::to_bits), [0; 2]);
    assert_eq!(store.body(timer).attack_cooldown, 1);
    assert_eq!(store.dirty_ids, [ids[2], ids[1]]);
    assert_eq!(store.wire_pending, [(ids[2], marked), (ids[3], moving)]);
    assert_eq!(store.projection_revision(), 1);
    assert_eq!(
        store.checkpoint_changed_slots().collect::<Vec<_>>(),
        [timer, marked, moving]
    );
    assert!(store.touched_ids().is_empty());
    assert_eq!(previous.get(ids[3]).unwrap().position[0], 0.);
    assert_eq!(store.views().get(ids[3]).unwrap().position[0], 1.);
}
