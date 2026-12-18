//! The lure and the chase share a real, sunken one-block ford. A dry bridge
//! costs four extra steps. Mirror it without moving either the mob or its goal.
use super::livestock_tests::{hold, sample};
use super::*;

fn channel(name: &str, bridge: Option<i32>) -> (TickState, EntitySlot) {
    let (mut state, mob) = resting_mob(name);
    state.day_time = 14_000;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let stone = state.registry.states.stone;
    for x in 2..=17 {
        for z in 1..=15 {
            state.world.set_block(x, 142, z, stone);
            let wet = (7..11).contains(&x) && (2..15).contains(&z) && Some(z) != bridge;
            let floor = if wet {
                state.registry.states.water
            } else {
                stone
            };
            state.world.set_block(x, 143, z, floor);
            if z == 1 || z == 15 {
                for y in 144..=146 {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    state.world.fold_overlay();
    (state, mob)
}

fn cross(name: &str, bridge: Option<i32>, start_wet: bool) {
    let (mut state, mob) = channel(name, bridge);
    let start = if start_wet {
        [8.5, 143.0, 8.5]
    } else {
        [5.5, 144.0, 8.5]
    };
    let goal = [14.5, 144.0, 8.5];
    state.entities.set_pos(mob, start);
    let player = join_zombie_target(&mut state, goal);
    let health = state.players[&player].vitals.health;
    let cow = name == "minecraft:cow";
    if cow {
        hold(&mut state, player, "minecraft:wheat");
    }
    let mut crossed = false;
    let mut wet = false;
    let mut arrived = false;
    for _ in 0..240 {
        let (pos @ [x, y, z], _) = sample(&mut state, mob);
        wet |= y < 144.0;
        if (7.0..11.0).contains(&x) {
            crossed = true;
            if let Some(lane) = bridge {
                assert!(
                    z.floor() as i32 == lane && !wet,
                    "{name} entered the ford at {pos:?} despite bridge z={lane}"
                );
            }
        }
        arrived = if cow {
            mc_target_grid::distance(pos, goal) <= 2.5
        } else {
            state.players[&player].vitals.health < health
        };
        if arrived {
            break;
        }
    }
    let pos = state.entities.pos(mob);
    assert!(
        crossed && arrived && pos[0] >= 11.0 && pos[1] == 144.0 && wet == bridge.is_none(),
        "{name} bridge={bridge:?} start={start:?} end={pos:?} wet={wet} arrived={arrived}"
    );
}

#[test]
fn tempted_cow_takes_either_dry_bridge_to_wheat() {
    for lane in [6, 10] {
        cross("minecraft:cow", Some(lane), false);
    }
}

#[test]
fn pursuing_zombie_takes_either_dry_bridge_and_hits_player() {
    for lane in [6, 10] {
        cross("minecraft:zombie", Some(lane), false);
    }
}

#[test]
fn sole_ford_stays_traversable_and_wet_mobs_climb_out() {
    for name in ["minecraft:cow", "minecraft:zombie"] {
        for start_wet in [false, true] {
            cross(name, None, start_wet);
        }
    }
}

#[test]
fn swimmer_follows_food_along_the_same_channel() {
    let (mut state, mob) = channel("minecraft:nautilus", None);
    assert_eq!(
        state.entities.body(mob).movement,
        mc_blueprint::MovementClass::Swimmer
    );
    state.entities.set_pos(mob, [8.5, 143.0, 4.5]);
    state.entities.set_ground(mob, false);
    let goal = [8.5, 143.0, 12.5];
    let player = join_zombie_target(&mut state, goal);
    hold(&mut state, player, "minecraft:pufferfish");
    for _ in 0..200 {
        let (pos @ [x, y, z], _) = sample(&mut state, mob);
        assert!(
            (7.0..11.0).contains(&x) && (143.0..144.0).contains(&y),
            "{pos:?}"
        );
        if z >= 10.0 && mc_target_grid::distance(pos, goal) <= 2.5 {
            return;
        }
    }
    panic!("swimmer stopped short at {:?}", state.entities.pos(mob));
}
