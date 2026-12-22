use super::*;
use crate::settlements::allocator::tests::join_route_player;
use crate::settlements::migration::return_tests::{fixture, resident, town};
use crate::villager::return_home;

fn street() -> (TickState, EntitySlot, EntitySlot) {
    let mut state = test_state();
    let player = join_route_player(&mut state);
    let (mut state, _, slot) = crate::settlements::construction::tests::fixture_in(state);
    state.entities.set_pos(slot, [4.5, 201.0, 8.5]);
    state.entities.set_ground(slot, true);
    begin_brain_tick(&mut state);
    (state, slot, player)
}

#[test]
fn player_leaving_the_window_reopens_a_cached_miss_without_a_block_edit() {
    let (mut state, slot, player) = street();
    let mut cache = PoiCache::default();
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    let goal = at([8.5, 201.0, 8.5]);
    state.entities.set_pos(player, centre(goal));
    let revision = state.world.revision_now();
    move_to(&mut state, &mut cache, slot, &mut v, Some(goal), true);
    assert!(v.navigation_search_failed && v.navigation_path.is_empty());
    assert!(matches!(
        v.motion_geometry.standing,
        Some(motion::StandingProbe::Blocked { .. })
    ));
    assert_eq!(state.entities.pos(slot), [4.5, 201.0, 8.5]);
    state.tick = v.navigation_repath_at;
    begin_brain_tick(&mut state);
    state.entities.set_pos(player, [200.5, 201.0, 8.5]);
    assert_eq!(state.world.revision_now(), revision);
    move_to(&mut state, &mut cache, slot, &mut v, Some(goal), true);
    assert_eq!(v.navigation_path.first(), Some(&goal));
    assert!(state.entities.pos(slot)[0] > 4.5);
}

#[test]
fn shelter_and_ration_search_recheck_the_departure_in_the_same_tick() {
    let (mut state, slot, player) = street();
    let start = state.entities.pos(slot);
    bed(&mut state, 10, 8);
    let stone = state.registry.states.stone;
    for x in 9..=11 {
        state.world.set_block(x, 205, 8, stone);
    }
    let bread = item(&state, "minecraft:bread");
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] = ItemStack::new(bread, 6);
    state.world.fold_overlay();
    let mut cache = PoiCache::default();
    for _ in 0..state
        .world
        .chunks()
        .count()
        .div_ceil(POI_REFRESH_CHUNKS_PER_TICK)
    {
        cache.refresh(&state);
    }
    let food = std::mem::take(&mut cache.food);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    for blocked in [true, false] {
        state
            .entities
            .set_pos(player, if blocked { start } else { [200.5, 201.0, 8.5] });
        let target = night_shelter(&mut state, &mut cache, slot, &mut v, start).0;
        assert_eq!(target.is_some(), !blocked);
        assert_eq!(v.navigation_path.first().copied(), target);
        let chest = provision_food(&mut state, &mut cache, slot, &food, &mut v);
        assert_eq!(chest, (!blocked).then_some(BlockPos { x: 1, y: 201, z: 1 }));
        assert_eq!(state.block_entities[&(1, 201, 1)].slots[0].count, 6);
    }
}

#[test]
fn homeless_return_takes_a_detour_around_a_player_beyond_forty_eight_blocks() {
    let mut state = fixture();
    let player = join_route_player(&mut state);
    let settlement = town(&mut state, "Return", 8, 32);
    let id = resident(&mut state, settlement, 8.5);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.set_pos(slot, [100.5, 64.0, 8.5]);
    let occupied = [45.5, 64.0, 8.5];
    state.entities.set_pos(player, occupied);
    for _ in 0..state
        .world
        .chunks()
        .count()
        .div_ceil(POI_REFRESH_CHUNKS_PER_TICK)
        + 20
    {
        state.tick_budget.reset(state.tick);
        allocator::tick(&mut state, &mut ChangeSet::default());
        state.tick += 1;
        if state.villager_pois.home_search.contains_key(&id) {
            break;
        }
    }
    let mut cache = std::mem::take(&mut state.villager_pois);
    assert!(cache.home_search[&id].no_candidates);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    for _ in 0..2 {
        begin_brain_tick(&mut state);
        assert!(return_home::step(
            &mut state, &mut cache, slot, &mut v, false
        ));
        state.tick += 40;
    }
    assert_eq!(v.navigation_path.first(), Some(&at([38.5, 64.0, 8.5])));
    assert!(!v.navigation_path.contains(&at(occupied)));
    assert!(v.navigation_path.iter().any(|p| p.x == 45 && p.z != 8));
}
