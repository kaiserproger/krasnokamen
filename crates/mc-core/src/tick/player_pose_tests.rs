use super::{TickState, flat_player_fixture, run_tick};
use crate::boundary::{BlockPos, PlayerChange, PlayerInput};
use crate::farming_tests::block;
use mc_domain::{ConnectionId, EntityId, Hand};

fn toggle(position: BlockPos, sequence: i32) -> PlayerInput {
    PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        position,
        hand: Hand::Main,
        face: 1,
        cursor: [0.5, 0.5, 0.5],
        sequence,
    }
}

fn walk(position: [f64; 3]) -> PlayerInput {
    PlayerInput::Move {
        connection: ConnectionId(1),
        position,
        yaw: 90.0,
        pitch: 0.0,
        on_ground: true,
    }
}

fn open_lid() -> (TickState, EntityId, [f64; 3], BlockPos) {
    let (mut state, player, pos) = flat_player_fixture();
    let [x, y, z] = pos.map(|v| v.floor() as i32);
    let lid = BlockPos { x, y: y + 1, z };
    let trapdoor = block(
        &state,
        "oak_trapdoor",
        &[
            ("facing", "west"),
            ("half", "bottom"),
            ("open", "true"),
            ("powered", "false"),
            ("waterlogged", "false"),
        ],
    );
    let bedrock = block(&state, "bedrock", &[]);
    state.world.set_block(x, lid.y, z, trapdoor);
    state.world.set_block(x - 1, lid.y, z, bedrock);
    let (out, _, _) = run_tick(&mut state, &[]);
    assert_eq!(
        out.snapshot.entities.get(player).unwrap().appearance.pose,
        0
    );
    assert_eq!(state.world.block_at(x, lid.y, z), Some(trapdoor));
    (state, player, pos, lid)
}

#[test]
fn dry_crawl_passes_the_upper_block_but_not_a_wall_and_stands_on_exit() {
    let (mut state, player, [x, y, z], lid) = open_lid();
    state
        .world
        .set_block(lid.x - 2, lid.y - 1, lid.z, state.registry.states.stone);
    run_tick(&mut state, &[toggle(lid, 1)]);
    let slot = state.entities.slot_of(player).unwrap();
    // Cross the face where a standing body stops, then leave the lid entirely.
    for dx in [0.24, 1.0] {
        let target = [x - dx, y, z];
        let (out, messages, _) = run_tick(&mut state, &[walk(target)]);
        let view = out.snapshot.entities.get(player).unwrap();
        assert_eq!(view.position, target, "one-block-high bedrock passage");
        assert!(
            !messages
                .iter()
                .flat_map(|(_, m)| m)
                .any(|change| { matches!(change, PlayerChange::PositionCorrected { .. }) })
        );
        assert_eq!(view.appearance.pose, 3);
        assert_eq!(view.appearance.shared_flags & 0x1a, 0);
        assert_eq!(state.entities.body(slot).height, f64::from(0.6_f32));
    }
    run_tick(&mut state, &[walk([x - 2.0, y, z])]);
    let face = f64::from(lid.x - 1) + state.entities.body(slot).half_width;
    assert_eq!(state.entities.pos(slot), [face, y, z]);
    let teleport_id = state.players[&player].awaiting_teleport.unwrap();
    let target = [x + 1.0, y, z];
    let (out, _, _) = run_tick(
        &mut state,
        &[
            PlayerInput::ConfirmTeleport {
                connection: ConnectionId(1),
                teleport_id,
            },
            walk(target),
        ],
    );
    let view = out.snapshot.entities.get(player).unwrap();
    assert_eq!(view.position, target);
    assert_eq!(view.appearance.pose, 0);
    assert_eq!(
        state.entities.body(slot).height,
        mc_blueprint::PLAYER_BODY.height
    );
}

#[test]
fn dry_crawl_throws_a_pearl_under_the_bedrock_from_the_lowered_eye() {
    let (mut state, player, [x, y, z], lid) = open_lid();
    run_tick(&mut state, &[toggle(lid, 1)]);
    let pearl = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:ender_pearl").unwrap())
        .unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::new(pearl, 2);
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::UseItem {
            connection: ConnectionId(1),
            hand: Hand::Main,
            yaw: 90.0,
            pitch: 10.0,
            sequence: 2,
        }],
    );
    assert_eq!(state.players[&player].inventory.slots[0].count, 1);
    let view = out.snapshot.entities.get(player).unwrap();
    assert_eq!(view.position, [x, y, z], "no hit on the upper bedrock face");
    assert_eq!(crate::tick::player_eye_height(view.appearance.pose), 0.4);
    let shot = state.entities.slots().find(|&slot| {
        state
            .entities
            .row(slot)
            .projectile
            .as_ref()
            .is_some_and(|p| p.kind == crate::projectiles::ProjectileKind::EnderPearl)
    });
    assert!(shot.is_some_and(|slot| {
        let [px, py, _] = state.entities.pos(slot);
        px < x - 0.5 && (y..y + 0.4).contains(&py)
    }));
}

#[test]
fn dry_crawl_tracks_toggle_sneak_and_removal_without_a_move_packet() {
    let (mut state, player, _, lid) = open_lid();
    let slot = state.entities.slot_of(player).unwrap();
    let open = state.world.block_at(lid.x, lid.y, lid.z);
    let (closed, _, _) = run_tick(&mut state, &[toggle(lid, 1)]);
    assert_ne!(state.world.block_at(lid.x, lid.y, lid.z), open);
    let view = closed.snapshot.entities.get(player).unwrap();
    assert_eq!(view.appearance.pose, 3, "publish the pose with the lid");
    assert_eq!(view.appearance.shared_flags & 0x1a, 0);
    assert!(closed.changes.entities_appearance_changed.contains(&player));
    let (idle, _, _) = run_tick(&mut state, &[]);
    assert!(!idle.changes.entities_appearance_changed.contains(&player));
    let sneak = |sneaking| PlayerInput::Sneak {
        connection: ConnectionId(1),
        sneaking,
    };
    let (held, _, _) = run_tick(&mut state, &[sneak(true)]);
    let view = held.snapshot.entities.get(player).unwrap();
    assert_eq!(view.appearance.pose, 3);
    assert_eq!(view.appearance.shared_flags & 0x1a, 2);
    let (opened, _, _) = run_tick(&mut state, &[toggle(lid, 2)]);
    assert_eq!(state.world.block_at(lid.x, lid.y, lid.z), open);
    assert_eq!(
        opened
            .snapshot
            .entities
            .get(player)
            .unwrap()
            .appearance
            .pose,
        5
    );
    assert_eq!(state.entities.body(slot).height, 1.5);
    let (closed, _, _) = run_tick(&mut state, &[sneak(false), toggle(lid, 3)]);
    assert_eq!(
        closed
            .snapshot
            .entities
            .get(player)
            .unwrap()
            .appearance
            .pose,
        3
    );
    let (removed, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Command {
            connection: ConnectionId(1),
            command: format!("setblock {} {} {} air", lid.x, lid.y, lid.z),
            permission_level: 2,
        }],
    );
    assert_eq!(
        state.world.block_at(lid.x, lid.y, lid.z),
        Some(state.registry.states.air)
    );
    let view = removed.snapshot.entities.get(player).unwrap();
    assert_eq!(view.appearance.pose, 0);
    assert_eq!(view.appearance.shared_flags & 0x1a, 0);
    assert_eq!(
        state.entities.body(slot).height,
        mc_blueprint::PLAYER_BODY.height
    );
}

#[test]
fn a_closing_lid_cannot_force_a_short_body_into_half_a_block() {
    let (mut state, player, [x, y, z], lid) = open_lid();
    let slab = block(
        &state,
        "stone_slab",
        &[("type", "bottom"), ("waterlogged", "false")],
    );
    state.world.set_block(lid.x, lid.y - 1, lid.z, slab);
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [x, y + 0.5, z]);
    let open = state.world.block_at(lid.x, lid.y, lid.z);
    let (out, _, _) = run_tick(&mut state, &[toggle(lid, 1)]);
    assert_ne!(state.world.block_at(lid.x, lid.y, lid.z), open);
    assert_eq!(
        out.snapshot.entities.get(player).unwrap().appearance.pose,
        0
    );
    assert_eq!(
        state.entities.body(slot).height,
        mc_blueprint::PLAYER_BODY.height
    );
}
