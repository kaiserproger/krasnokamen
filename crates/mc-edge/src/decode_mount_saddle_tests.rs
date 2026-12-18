//! Stock Interact packets, real mount custody, and the resulting viewer packets.
use super::{CONNECTION, decode_play_frame_for, entity_slot, fixture, packet, stack};
use crate::plan::{ChunkPacketCache, PlannedPacket, ViewerState, plan_player_changes, plan_viewer};
use mc_core::boundary::PlayerInput;
use mc_core::tick::{TickState, run_tick};
use mc_domain::{ConnectionId, EntityId, Hand};
use mc_inventory::OFF_HAND;
use mc_protocol::frame::{Compression, try_decode_frame};
use mc_protocol::packets::Packet;
use mc_protocol::packets::play::{
    AddEntity, ClientboundContainerSetContent, ClientboundMountScreenOpen,
    ClientboundSetEntityEquipment, ClientboundSetPassengers, ContainerInput, EntityPositionSync,
    EntityVec3, EquipmentSlot, HashedStack, HashedStackComponentHashes, InteractionHand,
    MoveEntityPosRot, MoveEntityRot, RotateHead, ServerboundContainerClick, ServerboundInteract,
    ServerboundMoveVehicle,
};

const OBSERVER: ConnectionId = ConnectionId(78);
const OBSERVER_POS: [f64; 3] = [8.5, 201.0, 9.5];

fn interact(target: EntityId, hand: InteractionHand, secondary: bool) -> ServerboundInteract {
    ServerboundInteract {
        entity_id: target.0,
        hand,
        location: EntityVec3 {
            x: -0.45,
            y: 0.65,
            z: 0.0,
        },
        using_secondary_action: secondary,
    }
}

pub(super) fn packets<P: Packet + 'static>(
    planned: &[PlannedPacket],
) -> impl Iterator<Item = P> + '_ {
    planned.iter().filter(|p| p.id == P::ID).map(|packet| {
        let mut frame = bytes::BytesMut::from(packet.data.as_ref());
        let mut body = try_decode_frame(&mut frame, Compression::Threshold(256))
            .unwrap()
            .unwrap()
            .body;
        assert!(frame.is_empty());
        let packet = P::decode(&mut body).unwrap();
        assert!(body.is_empty());
        packet
    })
}

fn summon(state: &mut TickState, kind: &str, nbt: &str) -> EntityId {
    let (output, _, _) = run_tick(
        state,
        &[PlayerInput::Command {
            connection: CONNECTION,
            permission_level: 4,
            command: format!("summon {kind} 10 201 8.5 {nbt}"),
        }],
    );
    let [target] = output.changes.entities_spawned.as_slice() else {
        panic!("summon {kind} did not create one mount");
    };
    let view = output.snapshot.entities.get(*target).unwrap();
    assert!(view.appearance.saddle.is_none());
    assert!(
        state.registry.tags.contains_raw_id(
            "minecraft:entity_type",
            "minecraft:can_equip_saddle",
            view.type_id as i32,
        ),
        "stock client saddle predicate excludes {kind}"
    );
    *target
}

#[test]
fn horse_look_reaches_an_existing_client_as_independent_head_and_pitch() {
    let (mut state, _, actor) = fixture();
    let actor_slot = entity_slot(&state, actor);
    let horse = summon(&mut state, "horse", "{}");
    let horse_slot = entity_slot(&state, horse);
    let standing = [9.75, 201.0, 8.5];
    state.entities.set_pos(horse_slot, standing);
    state.entities.set_rot(horse_slot, 0.0, 0.0);
    state.entities.set_vel(horse_slot, [0.0; 3]);
    state.entities.set_ground(horse_slot, true);
    let stone = state.world.block_at(8, 200, 8).unwrap();
    state.world.set_block(8, 201, 8, stone);
    state.world.set_block(8, 202, 8, stone);
    // Both target positions are strictly inside the stop radius. Start
    // straight ahead so wandering cannot move or turn the horse before spawn.
    let ahead = [9.75, 201.0, 10.0];
    state.entities.set_pos(actor_slot, ahead);
    let carrot = stack(&state, "minecraft:golden_carrot", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = carrot;
    let mut viewer = ViewerState::new(CONNECTION, actor, ahead);
    let cache = ChunkPacketCache::new();
    let initial = run_tick(&mut state, &[]).0;
    let spawn = plan_viewer(&initial, &mut viewer, 1, &cache);
    let spawn = packets::<AddEntity>(&spawn)
        .find(|packet| packet.entity_id == horse.0)
        .expect("client tracks the horse before the target moves uphill");
    assert_eq!([spawn.x, spawn.y, spawn.z], standing);
    assert_eq!(spawn.yaw, 0.0);

    let signed = |degrees: f32| (degrees + 180.0).rem_euclid(360.0) - 180.0;
    let unpack = |packed: u8| f32::from(packed as i8) * (360.0 / 256.0);
    let mut delivered = [
        signed(spawn.yaw),
        signed(spawn.pitch),
        signed(spawn.head_yaw),
    ];
    let mut tick_to_client = |state: &mut TickState, stationary| {
        let output = run_tick(state, &[]).0;
        if stationary {
            assert_eq!(
                output.snapshot.entities.get(horse).unwrap().position,
                standing
            );
        }
        let updates = plan_viewer(&output, &mut viewer, 1, &cache);
        assert!(packets::<AddEntity>(&updates).all(|packet| packet.entity_id != horse.0));
        for p in packets::<MoveEntityRot>(&updates).filter(|p| p.entity_id == horse.0) {
            [delivered[0], delivered[1]] = [unpack(p.yaw), unpack(p.pitch)];
        }
        for p in packets::<MoveEntityPosRot>(&updates).filter(|p| p.entity_id == horse.0) {
            [delivered[0], delivered[1]] = [unpack(p.yaw), unpack(p.pitch)];
        }
        for p in packets::<EntityPositionSync>(&updates).filter(|p| p.entity_id == horse.0) {
            [delivered[0], delivered[1]] = [signed(p.yaw), signed(p.pitch)];
        }
        for p in packets::<RotateHead>(&updates).filter(|p| p.entity_id == horse.0) {
            delivered[2] = signed(p.head_yaw);
        }
        delivered
    };

    state.entities.set_pos(actor_slot, [8.5, 203.0, 8.5]);
    let mut looking = [0.0; 3];
    for _ in 0..12 {
        looking = tick_to_client(&mut state, true);
    }
    let [yaw, pitch, head] = looking;
    eprintln!("decoded pose targeting: yaw={yaw}, pitch={pitch}, head={head}");
    assert!(
        signed(yaw - spawn.yaw).abs() < 1.5
            && (-42.0..=-39.0).contains(&pitch)
            && (head - 90.0).abs() < 1.5,
        "stationary uphill look must decouple the head without accumulating pitch"
    );

    state.entities.set_pos(actor_slot, [0.5, 201.0, 0.5]);
    let mut released = looking;
    for _ in 0..24 {
        released = tick_to_client(&mut state, false);
    }
    let [yaw, pitch, head] = released;
    eprintln!("decoded pose after exit: yaw={yaw}, pitch={pitch}, head={head}");
    assert!(
        pitch.abs() < 0.01,
        "client retained the expired upward look"
    );
}

fn join_observer(state: &mut TickState) -> EntityId {
    run_tick(
        state,
        &[PlayerInput::Join {
            connection: OBSERVER,
            uuid: uuid::Uuid::from_u128(78),
            name: "saddle-observer".into(),
            permission_level: 0,
        }],
    );
    let player = state.connections.entity_of(OBSERVER).unwrap();
    let slot = entity_slot(state, player);
    state.entities.set_pos(slot, OBSERVER_POS);
    player
}

#[test]
fn naturally_generated_horses_pair_with_their_own_variant_health_speed_and_jump() {
    use mc_protocol::packets::play::{
        ClientboundSetEntityData, ClientboundUpdateEntityAttributes, EntityDataValue,
    };
    use mc_world::{BlockStateId, ChunkPos};
    use std::sync::Arc;

    // One of the actual herds covered by the native restart test. Keep the
    // terrain, spawn table, generated identities and temperament unmodified.
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let registry = mc_core::registry::CoreRegistry::load(Some(&data)).unwrap();
    let pos = ChunkPos { x: -150, z: 3 };
    let mut terrain = mc_worldgen::TerrainGenerator::new(42, Arc::clone(&registry.blocks));
    terrain.load_vanilla_worldgen(&data).unwrap();
    let (x, z) = (pos.x * 16 + 8, pos.z * 16 + 8);
    let spawn = [x, terrain.surface_height(x, z) + 1, z];
    let mut world = mc_core::world::ChunkWorld::new(
        42,
        Arc::new(terrain),
        &registry,
        BlockStateId(registry.states.air),
        spawn,
        mc_world::OVERWORLD_GEOMETRY,
    );
    world.ensure_blocking(&[(pos, 0)].into_iter().collect());
    let mut state = TickState::new(Arc::new(registry), world, 0, 512);
    let (output, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: CONNECTION,
            uuid: uuid::Uuid::from_u128(77),
            name: "horse-viewer".into(),
            permission_level: 0,
        }],
    );
    let actor = state.connections.entity_of(CONNECTION).unwrap();
    let eye = state.entities.pos(entity_slot(&state, actor));
    let mut viewer = ViewerState::new(CONNECTION, actor, eye);
    let initial = plan_viewer(&output, &mut viewer, 1, &ChunkPacketCache::new());
    let horses: Vec<_> = output
        .changes
        .entities_spawned
        .iter()
        .copied()
        .filter(|id| *id != actor)
        .collect();
    assert!(horses.len() >= 2);
    let mut speeds = std::collections::BTreeSet::new();
    let mut jumps = std::collections::BTreeSet::new();
    let mut leader_jump = None;
    let horse_type = state.registry.entity_type_id("minecraft:horse").unwrap() as i32;
    for &id in &horses {
        let row = state.entities.row(entity_slot(&state, id));
        assert!(
            packets::<AddEntity>(&initial).any(|p| p.entity_id == id.0
                && p.entity_type_id == horse_type
                && p.uuid == row.uuid)
        );
        let data = packets::<ClientboundSetEntityData>(&initial)
            .find(|p| p.entity_id == id.0)
            .unwrap();
        let packed = data.values.iter().find_map(|value| match value {
            EntityDataValue::Int { index: 19, value } => Some(*value),
            _ => None,
        });
        assert!(row.appearance.extra.contains(&(
            19,
            mc_data::entity_data_value::EntityDataValue::VarInt(packed.expect("horse variant")),
        )));
        let update = packets::<ClientboundUpdateEntityAttributes>(&initial)
            .find(|p| p.entity_id == id.0)
            .expect("client must know this horse's attributes before mounting");
        let base = |key| {
            update
                .attributes
                .iter()
                .find(|a| a.attribute_id.raw() == key)
                .unwrap()
                .base
        };
        assert_eq!(base(23), f64::from(row.health));
        assert_eq!((base(26) * 10.0) as f32, row.speed);
        let jump = row
            .loot
            .attributes
            .iter()
            .find(|a| a.id == "minecraft:jump_strength")
            .unwrap();
        assert_eq!(base(19), jump.base);
        leader_jump.get_or_insert(base(19) as f32);
        speeds.insert(base(26).to_bits());
        jumps.insert(base(19).to_bits());
    }
    assert!(speeds.len() > 1 && jumps.len() > 1);
    tame_generated_horse(
        &mut state,
        actor,
        horses[0],
        &mut viewer,
        leader_jump.unwrap(),
    );
}

fn tame_generated_horse(
    state: &mut TickState,
    actor: EntityId,
    horse: EntityId,
    viewer: &mut ViewerState,
    jump: f32,
) {
    use mc_protocol::packets::play::{
        EntityEvent, PlayerCommandAction, ServerboundMoveVehicle, ServerboundPlayerCommand,
        ServerboundPlayerInput, ServerboundSetCarriedItem,
    };

    let h = entity_slot(state, horse);
    let player = entity_slot(state, actor);
    let life = &state.entities.row(h).entity_life;
    assert!(!life.tamed && life.taming.owner.is_none() && life.taming.temper == 0);
    assert!(!state.entities.row(h).appearance.baby);
    assert_eq!(
        state.players[&actor].game_mode,
        mc_core::commands::GameMode::Survival
    );
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    let saddle = stack(state, "minecraft:saddle", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[1] = saddle.clone();
    let [x, y, z] = state.entities.pos(h);
    state.entities.set_pos(player, [x - 1.5, y, z]);

    let mut decoder = super::DecodeState::default();
    let mut body = Vec::new();
    interact(horse, InteractionHand::MainHand, false)
        .encode(&mut body)
        .unwrap();
    let mut bucks = 0;
    for _ in 0..250 {
        let boarding = state.entities.row(h).appearance.passengers.is_empty();
        let inputs = if boarding {
            decode_play_frame_for(CONNECTION, ServerboundInteract::ID, &body, &mut decoder).unwrap()
        } else {
            Vec::new()
        };
        let (output, drains, _) = run_tick(state, &inputs);
        let appearance = &output.snapshot.entities.get(horse).unwrap().appearance;
        let event = drains
            .iter()
            .filter(|(connection, _)| *connection == CONNECTION)
            .find_map(|(_, changes)| {
                let planned = plan_player_changes(changes, viewer);
                packets::<EntityEvent>(&planned)
                    .find(|p| p.entity_id == horse.0)
                    .map(|p| p.event_id)
            });
        let life = &state.entities.row(h).entity_life;
        if event == Some(6) {
            bucks += 1;
            assert!(appearance.passengers.is_empty());
            assert!(!life.tamed && life.taming.owner.is_none());
            assert_eq!(life.taming.temper, bucks * 5);
            continue;
        }
        assert_eq!(appearance.passengers, [actor], "empty-hand boarding failed");
        if event == Some(7) {
            assert!(bucks > 0 && life.tamed);
            assert_eq!(life.taming.owner, Some(state.entities.row(player).uuid));
            assert!(
                appearance
                    .extra
                    .contains(&(18, mc_data::entity_data_value::EntityDataValue::Byte(2)))
            );
            assert!(appearance.saddle.is_none());
            eprintln!(
                "wild horse: {bucks} buck(s), tame hearts, owner seated on tick {}",
                output.tick
            );
            break;
        }
        assert!(!life.tamed, "owner changed without the tame hearts event");
    }
    assert!(state.entities.row(h).entity_life.tamed, "no tame event");
    for shift in [true, false] {
        packet(
            state,
            &mut decoder,
            ServerboundPlayerInput {
                input: mc_protocol::packets::play::PlayerInput {
                    shift,
                    ..Default::default()
                },
            },
        );
    }
    assert!(state.entities.row(h).appearance.passengers.is_empty());
    packet(state, &mut decoder, ServerboundSetCarriedItem { slot: 1 });
    let equipped = packet(
        state,
        &mut decoder,
        interact(horse, InteractionHand::MainHand, false),
    );
    let view = &equipped.snapshot.entities.get(horse).unwrap().appearance;
    assert_eq!(view.saddle.as_ref(), Some(&saddle));
    assert!(view.passengers.is_empty());
    assert!(state.players[&actor].inventory.slots[1].is_empty());
    let ride = packet(
        state,
        &mut decoder,
        interact(horse, InteractionHand::MainHand, false),
    );
    let view = ride.snapshot.entities.get(horse).unwrap();
    assert_eq!(view.appearance.passengers, [actor]);

    // A standing full-charge jump: the local rider sends the takeoff it
    // predicts from the paired attribute, not the generic horse default.
    packet(
        state,
        &mut decoder,
        ServerboundPlayerCommand {
            entity_id: actor.0,
            action: PlayerCommandAction::StartRidingJump,
            data: 90,
        },
    );
    let [x, y, z] = state.entities.pos(h);
    let y = y + f64::from(jump);
    let airborne = packet(
        state,
        &mut decoder,
        ServerboundMoveVehicle {
            x,
            y,
            z,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
        },
    );
    let view = airborne.snapshot.entities.get(horse).unwrap();
    assert_eq!(view.position, [x, y, z]);
    assert!(!view.on_ground);
    assert_eq!(view.appearance.passengers, [actor]);
}

#[test]
fn wolf_tail_receives_the_tamed_maximum_on_change_and_repairing() {
    use mc_protocol::packets::play::{
        AttributeModifierOperation, ClientboundSetEntityData, ClientboundUpdateEntityAttributes,
        EntityDataValue,
    };

    let (mut state, _, actor) = fixture();
    let cache = ChunkPacketCache::new();
    let viewer = || ViewerState::new(CONNECTION, actor, [8.5, 201.0, 8.5]);
    let mut paired = viewer();
    let command = |state: &mut TickState, text: &str| {
        run_tick(
            state,
            &[PlayerInput::Command {
                connection: CONNECTION,
                permission_level: 4,
                command: text.into(),
            }],
        )
        .0
    };
    let wild = command(&mut state, "summon wolf 10 201 8.5 {NoAI:1b}");
    let [wolf] = wild.changes.entities_spawned.as_slice() else {
        panic!("expected a single wolf");
    };
    let initial = plan_viewer(&wild, &mut paired, 1, &cache);
    assert!(packets::<AddEntity>(&initial).any(|p| p.entity_id == wolf.0));
    let maximum = |planned: &[PlannedPacket]| {
        let update = packets::<ClientboundUpdateEntityAttributes>(planned)
            .find(|p| p.entity_id == wolf.0)
            .expect("Java would keep the wild maximum for this tamed wolf");
        let [health] = update.attributes.as_slice() else {
            panic!("only the wolf's maximum health should be synchronized");
        };
        assert_eq!(health.attribute_id.raw(), 23);
        assert_eq!(health.base, 40.0);
        update.attributes.into_iter().next().unwrap().modifiers
    };
    let wounded = command(
        &mut state,
        "data merge entity @e[type=minecraft:wolf,limit=1] {Owner:[I;0,0,0,77],Sitting:1b,Health:22f}",
    );
    let delta = plan_viewer(&wounded, &mut paired, 1, &cache);
    assert!(packets::<AddEntity>(&delta).all(|p| p.entity_id != wolf.0));
    let metadata = packets::<ClientboundSetEntityData>(&delta)
        .find(|p| p.entity_id == wolf.0)
        .unwrap();
    assert!(metadata.values.contains(&EntityDataValue::Byte {
        index: 18,
        value: 5,
    }));
    assert!(metadata.values.contains(&EntityDataValue::Float {
        index: 9,
        value: 22.0,
    }));
    assert!(maximum(&delta).is_empty());

    let boosted = command(
        &mut state,
        "attribute @e[type=minecraft:wolf,limit=1] minecraft:max_health modifier add test:bonus 4 add_value",
    );
    let update = plan_viewer(&boosted, &mut paired, 1, &cache);
    let rejoin = plan_viewer(&boosted, &mut viewer(), 1, &cache);
    assert!(packets::<AddEntity>(&rejoin).any(|p| p.entity_id == wolf.0));
    for planned in [&update, &rejoin] {
        let modifiers = maximum(planned);
        let [bonus] = modifiers.as_slice() else {
            panic!("missing wolf maximum health modifier");
        };
        assert_eq!(bonus.id.as_str(), "test:bonus");
        assert_eq!(bonus.amount, 4.0);
        assert_eq!(bonus.operation, AttributeModifierOperation::AddValue);
    }
    assert_eq!(state.entities.row(entity_slot(&state, *wolf)).health, 22.0);
}

#[test]
fn horse_attribute_changes_reach_a_paired_viewer_without_flattening_modifiers() {
    use mc_protocol::packets::play::{
        AttributeModifierOperation, ClientboundUpdateEntityAttributes,
    };
    let (mut state, _, actor) = fixture();
    let horse = summon(&mut state, "horse", "{Tame:1b,NoAI:1b}");
    let cache = ChunkPacketCache::new();
    let mut viewer = ViewerState::new(CONNECTION, actor, [8.5, 201.0, 8.5]);
    let initial = plan_viewer(&run_tick(&mut state, &[]).0, &mut viewer, 1, &cache);
    assert!(packets::<AddEntity>(&initial).any(|p| p.entity_id == horse.0));
    let command = |change: &str| PlayerInput::Command {
        connection: CONNECTION,
        permission_level: 4,
        command: format!("attribute @e[type=minecraft:horse,limit=1] minecraft:{change}"),
    };
    let output = run_tick(
        &mut state,
        &[
            command("jump_strength base set 0.875"),
            command("movement_speed base set 0.25"),
            command("movement_speed modifier add test:boots 0.125 add_value"),
            command("max_health base set 37"),
        ],
    )
    .0;
    let delta = plan_viewer(&output, &mut viewer, 1, &cache);
    assert!(packets::<AddEntity>(&delta).all(|p| p.entity_id != horse.0));
    let update = packets::<ClientboundUpdateEntityAttributes>(&delta)
        .find(|p| p.entity_id == horse.0)
        .expect("paired observer gets changed attributes");
    let attribute = |id| {
        update
            .attributes
            .iter()
            .find(|a| a.attribute_id.raw() == id)
            .unwrap()
    };
    assert_eq!(attribute(19).base, 0.875);
    assert_eq!(attribute(23).base, 37.0);
    assert_eq!(attribute(26).base, 0.25);
    let [modifier] = attribute(26).modifiers.as_slice() else {
        panic!("expected the retained speed modifier")
    };
    assert_eq!(modifier.id.as_str(), "test:boots");
    assert_eq!(modifier.amount, 0.125);
    assert_eq!(modifier.operation, AttributeModifierOperation::AddValue);
    assert_eq!(state.entities.row(entity_slot(&state, horse)).speed, 3.75);
    let steady = plan_viewer(&run_tick(&mut state, &[]).0, &mut viewer, 1, &cache);
    assert!(packets::<ClientboundUpdateEntityAttributes>(&steady).all(|p| p.entity_id != horse.0));
}

#[test]
fn horse_look_leaves_a_saddled_horse_under_rider_control() {
    let (mut state, mut decoder, actor) = fixture();
    let observer = join_observer(&mut state);
    let horse = summon(&mut state, "horse", "{Tame:1b}");
    let saddle = stack(&state, "minecraft:saddle", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = saddle;
    packet(
        &mut state,
        &mut decoder,
        interact(horse, InteractionHand::MainHand, false),
    );
    let boarded = packet(
        &mut state,
        &mut decoder,
        interact(horse, InteractionHand::MainHand, false),
    );
    let view = boarded.snapshot.entities.get(horse).unwrap();
    assert_eq!(view.appearance.passengers, [actor]);
    assert!(view.appearance.saddle.is_some());

    let carrot = stack(&state, "minecraft:golden_carrot", 1);
    state.players.get_mut(&observer).unwrap().inventory.slots[0] = carrot;
    let [x, y, z] = view.position;
    let moved = packet(
        &mut state,
        &mut decoder,
        ServerboundMoveVehicle {
            x: x + 0.25,
            y,
            z,
            yaw: 45.0,
            pitch: 15.0,
            on_ground: true,
        },
    );
    let mount = moved.snapshot.entities.get(horse).unwrap();
    let rider = moved.snapshot.entities.get(actor).unwrap();
    assert!((mount.position[0] - (x + 0.25)).abs() < 0.001);
    assert_eq!(mount.appearance.passengers, [actor]);
    assert_eq!([mount.yaw, mount.pitch, mount.head_yaw], [45.0, 15.0, 45.0]);
    assert_eq!(
        [rider.position[0], rider.position[2]],
        [mount.position[0], mount.position[2]]
    );
}

#[test]
fn both_boat_riders_receive_ordered_passenger_updates() {
    let (mut state, mut driver_decoder, driver) = fixture();
    let rear = join_observer(&mut state);
    let kind = state.registry.entity_type_id("minecraft:oak_boat").unwrap();
    let boat = state.spawn_mob(kind, [10.0, 201.0, 8.5], 4.0);
    let mut viewers = [
        ViewerState::new(CONNECTION, driver, [8.5, 201.0, 8.5]),
        ViewerState::new(OBSERVER, rear, OBSERVER_POS),
    ];
    let cache = ChunkPacketCache::new();
    let initial = run_tick(&mut state, &[]).0;
    for viewer in &mut viewers {
        let packets_out = plan_viewer(&initial, viewer, 1, &cache);
        assert!(packets::<AddEntity>(&packets_out).any(|p| p.entity_id == boat.0));
    }
    let mut publish = |tick: &mc_core::boundary::TickOutput, expected: &[i32]| {
        for viewer in &mut viewers {
            let updates = plan_viewer(tick, viewer, 1, &cache);
            assert!(packets::<AddEntity>(&updates).all(|p| p.entity_id != boat.0));
            assert!(
                packets::<ClientboundSetPassengers>(&updates)
                    .any(|p| p.vehicle_id == boat.0 && p.passenger_ids == expected),
                "missing passenger update {expected:?}"
            );
        }
    };

    let mut board = interact(boat, InteractionHand::MainHand, false);
    board.location.y = 0.3;
    let mut body = Vec::new();
    board.encode(&mut body).unwrap();
    let mut rear_decoder = super::DecodeState::default();
    for (connection, decoder, expected) in [
        (CONNECTION, &mut driver_decoder, &[driver.0][..]),
        (OBSERVER, &mut rear_decoder, &[driver.0, rear.0][..]),
    ] {
        let inputs =
            decode_play_frame_for(connection, ServerboundInteract::ID, &body, decoder).unwrap();
        publish(&run_tick(&mut state, &inputs).0, expected);
    }
    for (connection, expected) in [(CONNECTION, &[rear.0][..]), (OBSERVER, &[][..])] {
        let leave = PlayerInput::Sneak {
            connection,
            sneaking: true,
        };
        publish(&run_tick(&mut state, &[leave]).0, expected);
    }
}

#[test]
fn horse_and_pig_saddles_from_each_native_hand_reach_an_existing_observer() {
    for (kind, nbt) in [("horse", "{Tame:1b,NoAI:1b}"), ("pig", "{NoAI:1b}")] {
        for (hand, index) in [
            (InteractionHand::MainHand, 0),
            (InteractionHand::OffHand, OFF_HAND),
        ] {
            let (mut state, mut decoder, actor) = fixture();
            let observer = join_observer(&mut state);
            let target = summon(&mut state, kind, nbt);
            let saddle = stack(&state, "minecraft:saddle", 1);
            let facts = state
                .registry
                .item_facts
                .facts_for_stack(&saddle, &state.registry.items)
                .unwrap();
            assert_eq!(facts.equippable_slot.as_deref(), Some("saddle"));
            assert_eq!(facts.max_stack_size, Some(1));
            let slots = &mut state.players.get_mut(&actor).unwrap().inventory.slots;
            slots[index] = saddle.clone();
            slots[8] = saddle.clone();
            let mut inventory = slots.clone();

            // Stock tries main hand first. On a free horse the empty main hand
            // boards it; an already occupied horse passes and allows off-hand
            // equip through Player.interactOn's item fallback.
            let riders = if kind == "horse" && index == OFF_HAND {
                run_tick(
                    &mut state,
                    &[PlayerInput::InteractEntity {
                        connection: OBSERVER,
                        target,
                        hand: Hand::Main,
                        location: [-0.45, 0.65, 0.0],
                    }],
                );
                vec![observer]
            } else {
                Vec::new()
            };
            let initial = run_tick(&mut state, &[]).0;
            let initial_view = initial.snapshot.entities.get(target).unwrap();
            assert_eq!(initial_view.appearance.passengers, riders);
            let cache = ChunkPacketCache::new();
            let mut viewer = ViewerState::new(OBSERVER, observer, OBSERVER_POS);
            let initial_packets = plan_viewer(&initial, &mut viewer, 1, &cache);
            assert!(packets::<AddEntity>(&initial_packets).any(|p| p.entity_id == target.0));
            if index == OFF_HAND {
                let main = packet(
                    &mut state,
                    &mut decoder,
                    interact(target, InteractionHand::MainHand, false),
                );
                let view = &main.snapshot.entities.get(target).unwrap().appearance;
                assert_eq!(view.passengers, riders);
                assert!(view.saddle.is_none());
                assert_eq!(state.players[&actor].inventory.slots, inventory);
            }

            let equipped = packet(&mut state, &mut decoder, interact(target, hand, false));
            inventory[index] = mc_data::ItemStack::EMPTY;
            assert_eq!(
                state.players[&actor].inventory.slots, inventory,
                "{kind} {hand:?}"
            );
            assert_eq!(
                equipped
                    .snapshot
                    .entities
                    .get(target)
                    .unwrap()
                    .appearance
                    .passengers,
                riders
            );
            let updates = plan_viewer(&equipped, &mut viewer, 1, &cache);
            assert!(packets::<AddEntity>(&updates).all(|p| p.entity_id != target.0));
            let mut equipment = packets::<ClientboundSetEntityEquipment>(&updates)
                .filter(|packet| packet.entity_id == target.0);
            let received = equipment
                .next()
                .expect("existing observer receives saddle delta");
            assert!(equipment.next().is_none());
            let mut nonempty = received
                .equipment
                .iter()
                .filter(|entry| !entry.item.is_empty());
            let entry = nonempty.next().expect("saddle delta is not empty");
            assert_eq!(entry.slot, EquipmentSlot::Saddle);
            assert_eq!(entry.item, saddle);
            assert!(nonempty.next().is_none());

            if riders.is_empty() {
                let boarded = packet(
                    &mut state,
                    &mut decoder,
                    interact(target, InteractionHand::MainHand, false),
                );
                let updates = plan_viewer(&boarded, &mut viewer, 1, &cache);
                assert!(
                    packets::<ClientboundSetPassengers>(&updates)
                        .any(|p| { p.vehicle_id == target.0 && p.passenger_ids == [actor.0] })
                );
                assert_eq!(state.players[&actor].inventory.slots, inventory);
            }
        }
    }
}

#[test]
fn sneak_use_opens_stock_horse_menu_and_shift_click_equips_its_saddle_slot() {
    let (mut state, mut decoder, actor) = fixture();
    let horse = summon(&mut state, "horse", "{Tame:1b,NoAI:1b}");
    let saddle = stack(&state, "minecraft:saddle", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = saddle.clone();
    let mut body = Vec::new();
    interact(horse, InteractionHand::MainHand, true)
        .encode(&mut body)
        .unwrap();
    let input =
        decode_play_frame_for(CONNECTION, ServerboundInteract::ID, &body, &mut decoder).unwrap();
    let (_, outbox, _) = run_tick(&mut state, &input);
    let mut viewer = ViewerState::new(CONNECTION, actor, [8.5, 201.0, 8.5]);
    let (_, changes) = outbox
        .iter()
        .find(|(connection, _)| *connection == CONNECTION)
        .unwrap();
    let planned = plan_player_changes(changes, &mut viewer);
    let opened = packets::<ClientboundMountScreenOpen>(&planned)
        .next()
        .unwrap();
    assert_eq!((opened.entity_id, opened.columns), (horse.0, 0));
    let contents = packets::<ClientboundContainerSetContent>(&planned)
        .find(|p| p.container_id == opened.container_id)
        .unwrap();
    assert_eq!(contents.items.len(), 38);
    assert!(contents.items[0].is_empty());
    assert_eq!(contents.items[29], saddle);
    assert!(contents.carried_item.is_empty());

    let clicked = packet(
        &mut state,
        &mut decoder,
        ServerboundContainerClick {
            container_id: opened.container_id,
            state_id: contents.state_id,
            slot_num: 29,
            button_num: 0,
            container_input: ContainerInput::QuickMove,
            changed_slots: vec![
                (
                    0,
                    HashedStack::Actual {
                        item_id: saddle.item_id,
                        count: 1,
                        components: HashedStackComponentHashes::empty(),
                    },
                ),
                (29, HashedStack::Empty),
            ],
            carried_item: HashedStack::Empty,
        },
    );
    let horse = &clicked.snapshot.entities.get(horse).unwrap().appearance;
    assert_eq!(horse.saddle.as_ref(), Some(&saddle));
    assert!(horse.passengers.is_empty());
    assert!(state.players[&actor].inventory.slots[0].is_empty());
}
