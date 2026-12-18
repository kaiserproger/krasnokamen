use super::*;

const PLAYER: ConnectionId = ConnectionId(1);
const UUID: uuid::Uuid = uuid::Uuid::from_u128(1);
const LEAVE: PlayerInput = PlayerInput::Leave { connection: PLAYER };

fn equip(state: &mut TickState, id: EntityId, slot: usize, name: &str) {
    let item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap();
    state.players.get_mut(&id).unwrap().inventory.slots[slot] = mc_data::ItemStack::new(item, 1);
}

fn grounded(position: [f64; 3]) -> PlayerInput {
    PlayerInput::Move {
        connection: PLAYER,
        position,
        yaw: 0.0,
        pitch: 0.0,
        on_ground: true,
    }
}

fn outcome(state: &TickState, id: EntityId, leave: bool) -> (Dimension, f32, u32) {
    if leave {
        assert_eq!(identity_count(state, id), 0);
        let record = &state.offline_players[&UUID];
        (record.dimension, record.health, record.burn_ticks)
    } else {
        let (dimension, slot) = dimensions_travel::locate(state, id).unwrap();
        let world = dimensions_travel::world(state, dimension).unwrap();
        (
            dimension,
            world.players[&id].vitals.health,
            world.entities.body(slot).burn_ticks,
        )
    }
}

#[test]
fn taking_off_chestplate_before_lava_and_leave_is_lethal() {
    let (mut state, id) = entry([8.5, 74.0, 8.5], true);
    equip(&mut state, id, 38, "minecraft:diamond_chestplate");
    run_tick(&mut state, &[]);
    assert_eq!(state.players[&id].effective_attribute("armor"), Some(8.0));
    state.players.get_mut(&id).unwrap().vitals.health = 3.0;
    block(&mut state, [8, 73, 8], "minecraft:lava");
    let remove = PlayerInput::ContainerClick {
        connection: PLAYER,
        window: 0,
        state_id: state.players[&id].inventory_menu.state_id,
        slot: 6,
        button: 0,
        mode: mc_inventory::ClickMode::Pickup,
    };
    let (output, _, _) = run_tick(&mut state, &[remove, movement([8.5, 69.5, 8.5]), LEAVE]);
    let record = &state.offline_players[&UUID];
    assert!(record.inventory[38].is_empty());
    assert_eq!(record.health, 0.0, "the chestplate is no longer worn");
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let replay =
        crate::journal::replay_batches(Default::default(), &[(output.tick, output.tick, entries)]);
    assert_eq!(replay.players[&UUID.to_string()].health, 0.0);
}

#[test]
fn health_cap_changes_before_departing_damage() {
    use mc_data::item_components::{CustomItemDefinition, ItemAttributeModifier, ItemFacts};

    // A native main-hand bonus can be removed during input. A slash
    // command would be deferred to the shared boundary, after Leave.
    let mut registry = crate::registry::CoreRegistry::load(None).unwrap();
    let model = mc_data::Identifier::parse("test:health_bonus").unwrap();
    let carrier = mc_data::Identifier::parse("minecraft:stick").unwrap();
    let stack = mc_data::ItemStack::new(registry.items.id_of(&carrier).unwrap(), 1)
        .with_item_model(model.clone());
    let bonus = CustomItemDefinition {
        id: model,
        carrier,
        name: "Health bonus".into(),
        crafting_ingredient: None,
        facts: ItemFacts {
            max_stack_size: Some(1),
            attribute_modifiers: vec![ItemAttributeModifier {
                id: "test:health_bonus".into(),
                kind: "minecraft:max_health".into(),
                operation: "add_value".into(),
                amount: 4.0,
                slot: Some("mainhand".into()),
            }],
            ..Default::default()
        },
    };
    registry.item_facts = std::mem::take(&mut registry.item_facts)
        .with_custom_items([bonus], &registry.items)
        .unwrap();
    let (mut state, id) = prepare_entry(
        worlds_with_registry(Arc::new(registry)),
        [8.5, 74.0, 8.5],
        true,
    );
    state.players.get_mut(&id).unwrap().inventory.slots[0] = stack;
    run_tick(&mut state, &[]);
    let player = state.players.get_mut(&id).unwrap();
    assert_eq!(player.effective_attribute("max_health"), Some(24.0));
    player.vitals.health = 24.0;
    block(&mut state, [8, 73, 8], "minecraft:lava");
    let deselect = PlayerInput::SelectSlot {
        connection: PLAYER,
        slot: 1,
    };
    run_tick(&mut state, &[deselect, movement([8.5, 69.5, 8.5]), LEAVE]);
    assert_eq!(state.offline_players[&UUID].selected, 1);
    assert_eq!(outcome(&state, id, true), (Dimension::Overworld, 16.0, 300));
}

fn body_landing(leave: bool, support: bool) {
    let (mut state, id) = entry([6.5, 74.0, 8.5], true);
    if support {
        block(&mut state, [6, 69, 8], "minecraft:stone");
    }
    block(&mut state, [12, 69, 8], "minecraft:stone");
    block(&mut state, [9, 70, 8], "minecraft:stone_slab");
    let cow = crate::mounts::tests::spawn(&mut state, "cow", [11.5, 70.0, 8.5]);
    let cow_slot = state.entities.slot_of(cow).unwrap();
    state.entities.row_mut(cow_slot).controls.no_ai = true;
    let mut moves = vec![grounded([12.5, 69.5, 8.5])];
    if leave {
        moves.push(LEAVE);
    }
    let (_, drains, _) = run_tick(&mut state, &moves);
    let (dimension, health, fire) = outcome(&state, id, leave);
    assert_eq!(
        dimension,
        if leave {
            Dimension::Overworld
        } else {
            Dimension::End
        }
    );
    let landing = if leave {
        state.offline_players[&UUID].pos
    } else {
        drains
            .iter()
            .flat_map(|(_, q)| q)
            .find_map(|c| match c {
                PlayerChange::PositionCorrected { position, .. } => Some(*position),
                _ => None,
            })
            .expect("source crossing correction")
    };
    assert!(
        (landing[0] - 7.7).abs() < 0.001 && landing[1] == 70.0,
        "{landing:?}"
    );
    assert_eq!(
        (health, fire),
        (if support { 19.0 } else { 20.0 }, 0),
        "supported={support} at {landing:?}"
    );
}

#[test]
fn body_resweep_lands_on_old_footprint_before_transfer() {
    body_landing(false, true);
}
#[test]
fn body_resweep_lands_on_old_footprint_before_leave() {
    body_landing(true, true);
}
#[test]
fn body_resweep_does_not_copy_support_from_unreached_floor() {
    body_landing(false, false);
}

fn glide_after_ack(remove: bool) {
    let (mut state, id) = entry([8.5, 68.0, 8.5], false);
    block(&mut state, [8, 69, 8], "minecraft:air");
    equip(&mut state, id, 38, "minecraft:elytra");
    run_tick(&mut state, &[movement([8.5, 71.0, 8.5])]);
    let slot = state.entities.slot_of(id).unwrap();
    let stop = state.entities.pos(slot);
    assert!(stop[1] + state.entities.body(slot).height > 70.375);
    let ticket = format!("krasnokamen:portal:{}", id.0);
    assert!(
        state.other_dimensions[&Dimension::End]
            .tickets
            .contains_key(&ticket)
    );
    if remove {
        block(&mut state, [8, 70, 8], "minecraft:air");
    }
    let ack = confirm(&state, id);
    run_tick(
        &mut state,
        &[
            ack,
            PlayerInput::StartFallFlying { connection: PLAYER },
            movement([8.5, 66.5, 8.5]),
        ],
    );
    assert!(state.players[&id].fall_flying);
    assert!(stop[1] + state.entities.body(slot).height + mc_physics::STEP_HEIGHT < 70.0);
    if remove {
        assert_eq!(state.entities.pos(slot), [8.5, 66.5, 8.5]);
        assert_eq!(state.entities.row(slot).entity_life.portal.elapsed, 0);
        let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
        assert!(!end.tickets.contains_key(&ticket));
        // Finish drops the ticket immediately. The destination's active
        // chunks are refreshed next tick, even if loading finishes meanwhile.
        end.world.ensure_blocking(&end.desired_chunks());
        run_tick(&mut state, &[]);
        assert_eq!(state.entities.pos(slot), [8.5, 66.5, 8.5]);
        assert_eq!(identity_count(&state, id), 1);
        assert!(
            !state.other_dimensions[&Dimension::End]
                .desired_chunks()
                .contains_key(&mc_world::ChunkPos { x: 6, z: 0 })
        );
        return;
    }
    assert_eq!(
        state.entities.pos(slot),
        stop,
        "the new hull misses the old head contact"
    );
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    assert!(end.tickets.contains_key(&ticket));
    let want = end.desired_chunks();
    assert!(want.contains_key(&mc_world::ChunkPos { x: 6, z: 0 }));
    end.world.ensure_blocking(&want);
    run_tick(&mut state, &[]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
}

#[test]
fn upward_gate_keeps_accepted_pose_after_ack_and_elytra_shrink() {
    glide_after_ack(false);
}

#[test]
fn elytra_after_ack_can_leave_a_removed_gate() {
    glide_after_ack(true);
}

fn armored_fall() -> (TickState, EntityId) {
    let (mut state, id) = entry([6.5, 74.0, 8.5], true);
    for (slot, name) in [
        (36, "minecraft:diamond_boots"),
        (37, "minecraft:diamond_leggings"),
        (38, "minecraft:diamond_chestplate"),
        (39, "minecraft:diamond_helmet"),
    ] {
        equip(&mut state, id, slot, name);
    }
    run_tick(&mut state, &[]);
    let player = state.players.get_mut(&id).unwrap();
    assert_eq!(player.effective_attribute("armor"), Some(20.0));
    assert_eq!(player.effective_attribute("armor_toughness"), Some(8.0));
    player.vitals.health = 1.5;
    block(&mut state, [6, 69, 8], "minecraft:stone");
    (state, id)
}

fn ordered_hits(leave: bool, lava_first: bool, separate: bool) {
    let (mut state, id) = armored_fall();
    block(
        &mut state,
        if lava_first { [6, 73, 8] } else { [7, 70, 8] },
        "minecraft:lava",
    );
    let mut moves = Vec::new();
    if separate {
        moves.push(grounded([6.5, 70.0, 8.5]));
        moves.push(movement([10.5, 70.0, 8.5]));
    } else {
        moves.push(movement([10.5, 69.5, 8.5]));
    }
    if leave {
        moves.push(LEAVE);
    }
    run_tick(&mut state, &moves);
    let (dimension, health, fire) = outcome(&state, id, leave);
    // A first 4 HP hit (20 armor, 8 toughness) costs 0.96 and suppresses
    // the smaller fall. Reverse order costs 1 + 0.69 and is lethal.
    assert!(
        (health - if lava_first { 0.54 } else { 0.0 }).abs() < 1e-5,
        "lava_first={lava_first}, separate={separate}, leave={leave}: {dimension:?}, {health} HP, fire={fire}"
    );
    assert_eq!(
        dimension,
        if lava_first && !leave {
            Dimension::End
        } else {
            Dimension::Overworld
        }
    );
    if lava_first {
        assert_eq!(fire, 300);
    }
}

#[test]
fn lava_before_fall_determines_survival_on_transfer() {
    ordered_hits(false, true, false);
}
#[test]
fn lava_before_fall_determines_survival_on_leave() {
    ordered_hits(true, true, false);
}
#[test]
fn lava_in_earlier_move_still_precedes_landing() {
    ordered_hits(false, true, true);
    ordered_hits(true, true, true);
}
#[test]
fn lava_already_cleared_before_landing_packet_still_precedes_the_fall() {
    let (mut state, id) = armored_fall();
    block(&mut state, [6, 73, 8], "minecraft:lava");
    run_tick(
        &mut state,
        &[
            movement([6.5, 71.0, 8.5]),
            grounded([6.5, 70.0, 8.5]),
            movement([10.5, 70.0, 8.5]),
        ],
    );
    let (hp, fire, burning) = health_and_fire(arrived(&state, id), id);
    assert!((hp - 0.54).abs() < 1e-5, "{hp}");
    assert_eq!((fire, burning), (300, 1));
}

#[test]
fn later_lava_cannot_borrow_an_earlier_fires_place_before_the_fall() {
    let (mut state, id) = armored_fall();
    block(&mut state, [6, 73, 8], "minecraft:fire");
    block(&mut state, [7, 70, 8], "minecraft:lava");
    run_tick(&mut state, &[movement([10.5, 69.5, 8.5]), LEAVE]);
    assert_eq!(outcome(&state, id, true), (Dimension::Overworld, 0.0, 300));
}

#[test]
fn lava_after_landing_does_not_gain_priority() {
    for leave in [false, true] {
        for separate in [false, true] {
            ordered_hits(leave, false, separate);
        }
    }
}
