//! Multiple client packets form one authoritative server tick, not one tick per packet.
use super::mount_saddle_tests::packets;
use super::*;
use crate::plan::{ChunkPacketCache, ViewerState, plan_viewer};
use mc_core::boundary::PlayerChange;
use mc_protocol::packets::play::{
    AddEntity, ConfirmTeleportation, MovePlayerFlags, PlayerCommandAction,
    ServerboundClientTickEnd, ServerboundMovePlayerPos, ServerboundMovePlayerPosRot,
    ServerboundMovePlayerRot, ServerboundPlayerCommand, ServerboundPlayerInput,
};

pub(super) fn full_data_fixture() -> (TickState, EntityId) {
    static REGISTRY: LazyLock<Arc<CoreRegistry>> = LazyLock::new(|| {
        let directory =
            std::env::temp_dir().join(format!("item-use-stream-registry-{}", uuid::Uuid::new_v4()));
        let mut config = CoreConfig::new(directory.clone(), 42);
        config.view_distance = 0;
        config.simulation_distance = 0;
        config.checkpoint_every_ticks = u64::MAX;
        config.vanilla_data_dir =
            Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
        let core = mc_core::Core::open(config).unwrap();
        let registry = Arc::clone(core.registry());
        core.shutdown();
        drop(core);
        std::fs::remove_dir_all(directory).unwrap();
        registry
    });
    fixture_with_registry(Arc::clone(&REGISTRY))
}

fn append<P: Packet>(inputs: &mut Vec<PlayerInput>, packet: P) {
    let mut body = Vec::new();
    packet.encode(&mut body).unwrap();
    super::super::decode_play_frame(CONNECTION, P::ID, &body, inputs).unwrap();
}

fn client_tick(
    state: &mut TickState,
    actor: EntityId,
    begin: bool,
    end: bool,
    repeat: bool,
) -> TickOutput {
    let mut inputs = Vec::new();
    append(
        &mut inputs,
        ServerboundPlayerInput {
            input: Default::default(),
        },
    );
    let position = state.entities.pos(entity_slot(state, actor));
    append(
        &mut inputs,
        ServerboundMovePlayerPosRot {
            x: position[0],
            y: position[1],
            z: position[2],
            yaw: 0.0,
            pitch: 0.0,
            flags: MovePlayerFlags::new(true, false),
        },
    );
    // Resending an unchanged selected slot must not cancel use either.
    append(
        &mut inputs,
        ServerboundSetCarriedItem {
            slot: i16::from(state.players[&actor].inventory.selected),
        },
    );
    append(
        &mut inputs,
        ServerboundPlayerCommand {
            entity_id: actor.0,
            action: PlayerCommandAction::StopSprinting,
            data: 0,
        },
    );
    if begin || repeat {
        append(
            &mut inputs,
            ServerboundUseItem {
                hand: InteractionHand::MainHand,
                sequence: state.tick as i32 + 1,
                y_rot: 0.0,
                x_rot: 0.0,
            },
        );
    }
    if end {
        append(
            &mut inputs,
            ServerboundPlayerAction {
                action: PlayerActionKind::ReleaseUseItem,
                position: pack_block_pos(0, 0, 0),
                direction: Direction::Down,
                sequence: 0,
            },
        );
    }
    append(&mut inputs, ServerboundClientTickEnd);
    run_tick(state, &inputs).0
}

fn command(state: &mut TickState, text: &str) {
    run_tick(
        state,
        &[PlayerInput::Command {
            connection: CONNECTION,
            permission_level: 4,
            command: text.into(),
        }],
    );
}

const ORIGIN: [f64; 3] = [8.5, 201.0, 8.5];

fn drawn(weapon: &str, y_rot: f32, x_rot: f32) -> (TickState, EntityId) {
    let (mut state, actor) = fixture();
    packet(
        &mut state,
        ConfirmTeleportation {
            teleport_id: 1,
            position: ORIGIN,
            yaw: 0.0,
            pitch: 0.0,
        },
    );
    equip(&mut state, actor, weapon);
    packet(
        &mut state,
        ServerboundUseItem {
            hand: InteractionHand::MainHand,
            sequence: 1,
            y_rot,
            x_rot,
        },
    );
    hold(&mut state, 26);
    (state, actor)
}

fn release_packet() -> ServerboundPlayerAction {
    ServerboundPlayerAction {
        action: PlayerActionKind::ReleaseUseItem,
        position: pack_block_pos(0, 0, 0),
        direction: Direction::Down,
        sequence: 0,
    }
}

fn look(yaw: f32, pitch: f32) -> ServerboundMovePlayerRot {
    ServerboundMovePlayerRot {
        yaw,
        pitch,
        flags: MovePlayerFlags::new(true, false),
    }
}

fn assert_upward_arrow(state: &TickState, actor: EntityId, output: &TickOutput) {
    let arrows = owned(state, actor, ProjectileKind::Arrow);
    assert_eq!(arrows.len(), 1);
    let mut viewer = ViewerState::new(CONNECTION, actor, ORIGIN);
    let wire = plan_viewer(output, &mut viewer, 1, &ChunkPacketCache::new());
    let arrow = packets::<AddEntity>(&wire)
        .find(|spawn| spawn.entity_id == arrows[0].0)
        .unwrap();
    // Yaw -90, pitch -45: upward along +X, not level along the original +Z.
    assert!(
        arrow.movement.x > 1.9
            && arrow.movement.y > 1.9
            && arrow.movement.z.abs() < 0.1
            && (85.0..95.0).contains(&arrow.yaw)
            && (40.0..50.0).contains(&arrow.pitch),
        "first arrow frame: {arrow:?}"
    );
}

fn bow_aim(pending_sync: bool, grouped: bool) {
    let (mut state, actor) = drawn("minecraft:bow", 0.0, 0.0);
    let mut inputs = Vec::new();
    if pending_sync {
        // An unpredicted floor clips the descent. The following client ticks
        // are already in flight when the server sends its position sync.
        append(
            &mut inputs,
            ServerboundMovePlayerPos {
                x: ORIGIN[0],
                y: ORIGIN[1] - 0.08,
                z: ORIGIN[2],
                flags: MovePlayerFlags::new(false, false),
            },
        );
        append(&mut inputs, ServerboundClientTickEnd);
        let (_, drains, _) = run_tick(&mut state, &inputs);
        assert!(drains.iter().flat_map(|(_, changes)| changes).any(|change| {
            matches!(change, PlayerChange::PositionCorrected { position, .. } if *position == ORIGIN)
        }));
        inputs.clear();
    }
    if grouped {
        append(
            &mut inputs,
            ServerboundMovePlayerPosRot {
                x: ORIGIN[0] + 0.05,
                y: ORIGIN[1],
                z: ORIGIN[2],
                yaw: -90.0,
                pitch: -45.0,
                flags: MovePlayerFlags::new(true, false),
            },
        );
    } else {
        append(&mut inputs, look(-90.0, -45.0));
    }
    append(&mut inputs, ServerboundClientTickEnd);
    if !grouped {
        run_tick(&mut state, &inputs);
        inputs.clear();
    }
    // 26.3 handles key release before LocalPlayer.sendPosition for that tick.
    append(&mut inputs, release_packet());
    append(&mut inputs, look(0.0, 0.0));
    append(&mut inputs, ServerboundClientTickEnd);
    let output = run_tick(&mut state, &inputs).0;
    if pending_sync {
        assert_eq!(
            output.snapshot.entities.get(actor).unwrap().position,
            ORIGIN
        );
    }
    assert_upward_arrow(&state, actor, &output);
}

#[test]
fn arrow_aim_uses_the_last_look_before_release() {
    for grouped in [false, true] {
        bow_aim(false, grouped);
    }
}

#[test]
fn arrow_aim_rotation_before_release_survives_pending_correction() {
    bow_aim(true, false);
}

#[test]
fn arrow_aim_grouped_position_and_look_before_release_keep_position_fenced() {
    bow_aim(true, true);
}

#[test]
fn arrow_aim_position_only_keeps_the_use_packet_look() {
    let (mut state, actor) = drawn("minecraft:bow", -90.0, -45.0);
    let step = ServerboundMovePlayerPos {
        x: ORIGIN[0] + 0.125,
        y: ORIGIN[1],
        z: ORIGIN[2],
        flags: MovePlayerFlags::new(true, false),
    };
    packet(&mut state, step);
    let output = release(&mut state);
    assert_eq!(
        output.snapshot.entities.get(actor).unwrap().position,
        [step.x, step.y, step.z]
    );
    assert_upward_arrow(&state, actor, &output);
}

#[test]
fn arrow_aim_ack_applies_its_echo_once_and_ignores_late_duplicates() {
    let (mut state, actor) = drawn("minecraft:bow", 0.0, 0.0);
    command(&mut state, "tp @s 8.75 201 8.5 -90 -45");
    packet(&mut state, look(30.0, 20.0));
    let confirmed = [8.75, 201.0, 8.5];
    packet(
        &mut state,
        ConfirmTeleportation {
            teleport_id: 2,
            position: confirmed,
            yaw: -90.0,
            pitch: -45.0,
        },
    );
    let slot = entity_slot(&state, actor);
    assert_eq!(state.entities.rot(slot), [-90.0, -45.0, -90.0]);
    packet(
        &mut state,
        ConfirmTeleportation {
            teleport_id: 1,
            position: ORIGIN,
            yaw: 0.0,
            pitch: 0.0,
        },
    );
    let output = release(&mut state);
    assert_eq!(
        output.snapshot.entities.get(actor).unwrap().position,
        confirmed
    );
    assert_upward_arrow(&state, actor, &output);
}

#[test]
fn arrow_aim_crossbow_uses_the_firing_click_not_the_charge() {
    for grouped in [false, true] {
        let (mut state, actor) = drawn("minecraft:crossbow", 0.0, 0.0);
        let mut inputs = Vec::new();
        append(&mut inputs, release_packet());
        append(&mut inputs, ServerboundClientTickEnd);
        if !grouped {
            run_tick(&mut state, &inputs);
            inputs.clear();
        }
        append(
            &mut inputs,
            ServerboundUseItem {
                hand: InteractionHand::MainHand,
                sequence: 2,
                y_rot: -90.0,
                x_rot: -45.0,
            },
        );
        append(&mut inputs, look(0.0, 0.0));
        append(&mut inputs, ServerboundClientTickEnd);
        let output = run_tick(&mut state, &inputs).0;
        assert_upward_arrow(&state, actor, &output);
    }
}

fn bow_stream(full_data: bool, repeated: bool) {
    let (mut state, actor) = if full_data {
        full_data_fixture()
    } else {
        fixture()
    };
    command(&mut state, "debug give minecraft:bow 1 0");
    command(&mut state, "debug give minecraft:arrow 4 1");
    client_tick(&mut state, actor, true, false, false);
    for _ in 0..30 {
        client_tick(&mut state, actor, false, false, repeated);
    }
    client_tick(&mut state, actor, false, true, false);
    let arrows = owned(&state, actor, ProjectileKind::Arrow);
    assert_eq!(arrows.len(), 1);
    full_power_arrow(&state, arrows[0]);
    assert_eq!(state.players[&actor].inventory.slots[1].count, 3);
    assert_eq!(state.players[&actor].inventory.slots[0].damage, Some(1));
}

#[test]
fn decoded_stream_embedded_bow_single_start_survives_movement_and_tick_end() {
    bow_stream(false, false);
}
#[test]
fn decoded_stream_full_data_bow_single_start_survives_movement_and_tick_end() {
    bow_stream(true, false);
}
#[test]
fn decoded_stream_full_data_bow_repeated_starts_preserve_full_draw() {
    bow_stream(true, true);
}

#[test]
fn decoded_stream_full_data_golden_apple_given_by_debug_completes_at_full_hunger() {
    let (mut state, actor) = full_data_fixture();
    command(&mut state, "debug give minecraft:golden_apple 2 0");
    assert_eq!(state.players[&actor].vitals.food, 20);
    client_tick(&mut state, actor, true, false, false);
    for _ in 0..39 {
        client_tick(&mut state, actor, false, false, false);
    }
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    assert_eq!(
        state.players[&actor]
            .active_effects
            .get(EffectId::Regeneration)
            .unwrap()
            .amplifier,
        1
    );
    assert!(
        state.players[&actor]
            .active_effects
            .has(EffectId::Absorption)
    );
}

#[test]
fn decoded_stream_full_data_milk_given_by_debug_completes_with_bucket() {
    let (mut state, actor) = full_data_fixture();
    command(&mut state, "debug give minecraft:milk_bucket 1 0");
    state
        .players
        .get_mut(&actor)
        .unwrap()
        .active_effects
        .add(ActiveEffect::new(EffectId::Speed, 200, 0));
    client_tick(&mut state, actor, true, false, false);
    for _ in 0..39 {
        client_tick(&mut state, actor, false, false, false);
    }
    assert_eq!(
        state.players[&actor].inventory.slots[0],
        stack(&state, "minecraft:bucket", 1)
    );
    assert!(!state.players[&actor].active_effects.has(EffectId::Speed));
}

#[test]
fn decoded_stream_vanilla_elytra_command_starts_glide_then_boosts() {
    use mc_protocol::codec::WriteMc;
    let (mut state, actor) = fixture();
    run_tick(
        &mut state,
        &[PlayerInput::ConfirmTeleport {
            connection: CONNECTION,
            teleport_id: 1,
        }],
    );
    let elytra = stack(&state, "minecraft:elytra", 1);
    let rockets = stack(&state, "minecraft:firework_rocket", 2);
    let player = state.players.get_mut(&actor).unwrap();
    player.inventory.slots[38] = elytra;
    player.inventory.slots[0] = rockets;
    let slot = entity_slot(&state, actor);
    state.entities.set_pos(slot, [8.5, 241.0, 8.5]);
    state.entities.set_ground(slot, false);

    // Frozen 26.1.2 action ordinal, not our own enum encoder.
    let mut wire = Vec::new();
    wire.write_varint(actor.0);
    wire.extend([6, 0]);
    let inputs = super::super::decode_play_frame_for(CONNECTION, 0x2A, &wire).unwrap();
    run_tick(&mut state, &inputs);
    assert_eq!(state.entities.row(slot).appearance.pose, 1);
    assert_eq!(
        state.entities.row(slot).appearance.shared_flags & 0x80,
        0x80
    );

    let mut inputs = Vec::new();
    append(
        &mut inputs,
        ServerboundUseItem {
            hand: InteractionHand::MainHand,
            sequence: 1,
            y_rot: 0.0,
            x_rot: 0.0,
        },
    );
    run_tick(&mut state, &inputs);
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    let spawned = owned(&state, actor, ProjectileKind::Firework);
    assert_eq!(spawned.len(), 1);
    let rocket = state
        .entities
        .row(entity_slot(&state, spawned[0]))
        .projectile
        .as_ref()
        .unwrap();
    assert_eq!(rocket.attached_to, Some(state.entities.row(slot).uuid));
}
