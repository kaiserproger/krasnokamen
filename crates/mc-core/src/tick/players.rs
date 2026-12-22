//! Player input application, reach checks, respawn and per-tick player upkeep.
//! Moved verbatim from `tick.rs`.

use super::*;

const SPRINTING_FLAG: u8 = 0x08;
const SWIMMING_FLAG: u8 = 0x10;
const SWIMMING_POSE: u8 = 3;
// Stock 26.3 Avatar uses the 0.6F-high short body for swimming.
const SWIMMING_HEIGHT: f64 = 0.6_f32 as f64;

pub(super) struct PlayerPose {
    pose: u8,
    flags: u8,
}

impl PlayerPose {
    pub(super) fn apply(self, entities: &mut EntityStore, slot: EntitySlot) {
        let (body, row) = entities.parts_mut(slot);
        body.height = match self.pose {
            SWIMMING_POSE => SWIMMING_HEIGHT,
            CROUCHING_POSE => mc_blueprint::PLAYER_CROUCHING_HEIGHT,
            _ => mc_blueprint::PLAYER_BODY.height,
        };
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance.shared_flags = self.flags;
        appearance.pose = self.pose;
    }
}

/// All three boxes have the same feet and width. The lowest overlapping
/// underside determines which fit, even when the lid just moved *into* the
/// current box (a movement sweep ignores an initial penetration).
fn fitted_pose(state: &TickState, slot: EntitySlot, desired: u8, current: u8) -> u8 {
    const EPS: f64 = 1e-7;
    let [x, y, z] = state.entities.pos(slot);
    let half = state.entities.body(slot).half_width;
    let height = if desired == CROUCHING_POSE {
        mc_blueprint::PLAYER_CROUCHING_HEIGHT
    } else {
        mc_blueprint::PLAYER_BODY.height
    };
    let mut clearance = height;
    // Only cells reaching above the shortest hull can force a lower pose.
    // A player in open air needs just the local state IDs, not a motion scan.
    let bottom = (y + SWIMMING_HEIGHT - f64::from(state.registry.max_collision_box_y) / 16.0)
        .floor() as i32
        + 1;
    for bx in (x - half + EPS).floor() as i32..(x + half - EPS).ceil() as i32 {
        for bz in (z - half + EPS).floor() as i32..(z + half - EPS).ceil() as i32 {
            for by in bottom..(y + height - EPS).ceil() as i32 {
                let Some(id) = state.world.physics_block_at(bx, by, bz) else {
                    return current;
                };
                if id == state.registry.states.air {
                    continue;
                }
                let Some(shapes) = state.registry.collision_boxes.get(id as usize) else {
                    return current;
                };
                // As in movement, a scaffold platform is not a ceiling from below.
                if shapes.is_empty()
                    || state
                        .registry
                        .blocks
                        .by_id(mc_world::BlockStateId(id))
                        .is_some_and(|block| block.block.id.path() == "scaffolding")
                {
                    continue;
                }
                let [dx, dy, dz] = [x - f64::from(bx), y - f64::from(by), z - f64::from(bz)];
                let body = [dx - half, dy, dz - half, dx + half, dy + height, dz + half];
                for shape in shapes {
                    let bounds = shape.as_blocks();
                    if mc_physics::aabb_intersects_deflated_obstacle(body, bounds, EPS) {
                        clearance = clearance.min(bounds[1] - dy);
                        if clearance + EPS < SWIMMING_HEIGHT {
                            return current;
                        }
                    }
                }
            }
        }
    }
    if clearance + EPS < mc_blueprint::PLAYER_CROUCHING_HEIGHT {
        SWIMMING_POSE
    } else if clearance + EPS < mc_blueprint::PLAYER_BODY.height {
        CROUCHING_POSE
    } else {
        0
    }
}

/// A server relocation can put the player under an existing roof. Otherwise
/// only edited columns under the footprint can invalidate a standing hull.
pub(super) fn pose_after_blocks(
    state: &TickState,
    slot: EntitySlot,
    since: u64,
    awaiting_teleport: bool,
) -> Option<PlayerPose> {
    let appearance = &state.entities.row(slot).appearance;
    if appearance.pose == 0 && state.world.overlay_is_empty() && awaiting_teleport {
        if state.world.revision_now() == since {
            return None;
        }
        let body = state.entities.body(slot);
        let [x, _, z] = state.entities.pos(slot);
        let columns = |v: f64| {
            ((v - body.half_width).floor() as i32).div_euclid(16)
                ..=((v + body.half_width).floor() as i32).div_euclid(16)
        };
        if columns(x).all(|cx| columns(z).all(|cz| state.world.chunk_revision(cx, cz) <= since)) {
            return None;
        }
    }
    player_pose_change(state, slot, appearance.shared_flags)
}

/// The swimming flag describes active water travel. Dry crawling shares
/// only the pose, dimensions and eye height, never the water or sprint bits.
fn player_pose_change(state: &TickState, slot: EntitySlot, flags: u8) -> Option<PlayerPose> {
    let body = state.entities.body(slot);
    let appearance = &state.entities.row(slot).appearance;
    let current = appearance.pose;
    if !body.alive || !matches!(current, 0 | CROUCHING_POSE | SWIMMING_POSE) {
        return None;
    }
    let pose = if flags & SWIMMING_FLAG != 0 {
        SWIMMING_POSE
    } else if state.players[&body.id].spectator()
        || crate::mounts::vehicle(state, body.id).is_some()
    {
        0
    } else {
        let desired = if flags & SNEAKING_FLAG != 0 {
            CROUCHING_POSE
        } else {
            0
        };
        fitted_pose(state, slot, desired, current)
    };
    (pose != current || flags != appearance.shared_flags).then_some(PlayerPose { pose, flags })
}

fn update_player_swimming(state: &mut TickState, entity: EntityId, slot: EntitySlot) {
    let row = state.entities.row(slot);
    let old_pose = row.appearance.pose;
    let old_flags = row.appearance.shared_flags;
    let player = &state.players[&entity];
    let sprinting = player.sprinting && !player.vitals.is_dead() && !player.spectator();
    if !sprinting && old_flags & (SPRINTING_FLAG | SWIMMING_FLAG) == 0 {
        return;
    }
    let [x, y, z] = state.entities.pos(slot);
    // Stock 26.3 starts with eyes and feet immersed, but a swimmer can
    // continue at the surface until leaving the water or releasing sprint.
    let swimming = sprinting
        && !player.creative_flying
        && crate::mounts::vehicle(state, entity).is_none()
        && crate::fluids::water_at_point(state, [x, y, z])
        && (old_flags & SWIMMING_FLAG != 0
            || crate::fluids::water_at_point(state, [x, y + player_eye_height(old_pose), z]));
    let flags = (old_flags & !(SPRINTING_FLAG | SWIMMING_FLAG))
        | if sprinting { SPRINTING_FLAG } else { 0 }
        | if swimming { SWIMMING_FLAG } else { 0 };
    if flags != old_flags
        && let Some(change) = player_pose_change(state, slot, flags)
    {
        change.apply(&mut state.entities, slot);
        state.appearance_changed.push(entity);
    }
}

/// Keep the key-down flag distinct from crouching forced by a low ceiling.
pub(super) fn update_player_crouching(
    state: &mut TickState,
    entity: EntityId,
    slot: EntitySlot,
    sneaking: bool,
) {
    if state.sleepers.contains_key(&entity) {
        return;
    }
    let appearance = &state.entities.row(slot).appearance;
    let flags =
        (appearance.shared_flags & !SNEAKING_FLAG) | if sneaking { SNEAKING_FLAG } else { 0 };
    // A move already passed collision with the current hull. Only a key
    // transition or a shortened body can require resizing after that move.
    if (flags != appearance.shared_flags || appearance.pose != 0)
        && let Some(change) = player_pose_change(state, slot, flags)
    {
        change.apply(&mut state.entities, slot);
        state.appearance_changed.push(entity);
    }
}

/// Eye heights for vanilla player poses, independent of the sneak key.
pub(crate) fn player_eye_height(pose: u8) -> f64 {
    match pose {
        2 => 0.2,         // sleeping
        1 | 3 | 4 => 0.4, // fall flying, swimming, spin attack
        5 => 1.27,        // crouching (including forced crouch)
        _ => 1.62,
    }
}

/// Vanilla's block interaction gate measures eye distance to the block AABB,
/// with the server packet handlers allowing a one-block prediction buffer.
pub(crate) fn within_block_reach(state: &TickState, entity: EntityId, target: BlockPos) -> bool {
    let Some(slot) = state.entities.slot_of(entity) else {
        return false;
    };
    let Some(player) = state.players.get(&entity) else {
        return false;
    };
    let position = state.entities.pos(slot);
    let eye_height = player_eye_height(state.entities.row(slot).appearance.pose);
    let eye = [position[0], position[1] + eye_height, position[2]];
    let minimum = [
        f64::from(target.x),
        f64::from(target.y),
        f64::from(target.z),
    ];
    let distance_squared: f64 = eye
        .into_iter()
        .zip(minimum)
        .map(|(coordinate, minimum)| {
            let delta = coordinate - coordinate.clamp(minimum, minimum + 1.0);
            delta * delta
        })
        .sum();
    let range = player
        .effective_attribute("block_interaction_range")
        .unwrap_or(4.5)
        + 1.0;
    distance_squared < range * range
}

/// Vanilla entity interaction range (3, or 5 in creative), plus the packet
/// handler's three-block prediction buffer, measured eye-to-target AABB.
pub(super) fn within_entity_reach(state: &TickState, entity: EntityId, target: EntityId) -> bool {
    let (Some(actor_slot), Some(target_slot), Some(player)) = (
        state.entities.slot_of(entity),
        state
            .entities
            .slot_of(crate::end_fight::attack_target(state, target).0),
        state.players.get(&entity),
    ) else {
        return false;
    };
    let position = state.entities.pos(actor_slot);
    let eye = [
        position[0],
        position[1] + player_eye_height(state.entities.row(actor_slot).appearance.pose),
        position[2],
    ];
    let position = state.entities.pos(target_slot);
    let body = state.entities.body(target_slot);
    let (minimum, maximum) = crate::end_fight::part_bounds(state, target).unwrap_or((
        [
            position[0] - body.half_width,
            position[1],
            position[2] - body.half_width,
        ],
        [
            position[0] + body.half_width,
            position[1] + body.height,
            position[2] + body.half_width,
        ],
    ));
    let distance_squared: f64 = eye
        .into_iter()
        .zip(minimum.into_iter().zip(maximum))
        .map(|(coordinate, (minimum, maximum))| {
            let delta = coordinate - coordinate.clamp(minimum, maximum);
            delta * delta
        })
        .sum();
    let range = player
        .effective_attribute("entity_interaction_range")
        .unwrap_or(3.0)
        + 3.0;
    distance_squared < range * range
}

/// Server-initiated `ContainerClose`, including plugin and settlement owners.
/// Native overflow joins the ordinary life-drop merge queue.
pub(crate) fn close_player_menu(state: &mut TickState, connection: ConnectionId) {
    let Some(entity) = state.connections.entity_of(connection) else {
        return;
    };
    let window = state
        .players
        .get(&entity)
        .and_then(|player| player.open.as_ref())
        .map(|menu| menu.window);
    let close = PlayerInput::ContainerClose {
        connection,
        window: window.unwrap_or(0),
    };
    if crate::plugin_player::menu_input(state, &close).0 {
        return;
    }
    if let Some(window) = window {
        state.push_player(connection, PlayerChange::MenuClosed { window });
    }
    if crate::settlements::ui::menus::input(state, &close) {
        return;
    }
    if let Some((entity, effects)) = input::inventory::close_container(state, connection) {
        for change in effects.changes {
            state.push_player(connection, change);
        }
        if !effects.dropped.is_empty() {
            let position = state
                .entities
                .pos(state.entities.slot_of(entity).expect("native menu owner"));
            state
                .merge_life_drops
                .extend(effects.dropped.into_iter().map(|stack| (position, stack)));
        }
    }
}

/// Dig/place/attack/breed emit intents; the rest apply directly.
pub(super) fn apply_inputs<'a>(
    state: &mut TickState,
    inputs: impl IntoIterator<Item = &'a PlayerInput>,
    intents: &mut Vec<Intent>,
    changes: &mut ChangeSet,
) {
    let mut placements = input::interact::PlacementBatch::default();
    let mut inputs = inputs.into_iter().fuse();
    while let Some(input) = placements.next(state, &mut inputs, intents) {
        if let PlayerInput::BuildPreviewFence { fence } = input {
            input::interact::build_preview_fence(fence);
            continue;
        }
        if auth::refuse_input(state, input) {
            continue;
        }
        if input.is_communication()
            && !input::social::admit_communication(state, input.connection())
        {
            continue;
        }
        if let PlayerInput::AuthorizedBuild { authorization } = input {
            crate::build_precommit::apply_authorized(state, authorization, intents);
            continue;
        }
        if let PlayerInput::BuildResync { request } = input {
            crate::build_precommit::apply_resync(state, request);
            continue;
        }
        if crate::build_precommit::requires_approval(state, input) {
            crate::build_precommit::resync_input(state, input);
            continue;
        }
        crate::plugin::observe_input(state, input);
        let (handled, event) = crate::plugin_player::menu_input(state, input);
        // Menu clicks are durable plugin events too: past the backlog limit drop
        // the click (the menu was redrawn above) so a stalled plugin cannot fill
        // the queue and halt the world.
        let event = event.filter(|_| {
            state
                .plugin_runtime
                .as_ref()
                .is_none_or(|runtime| runtime.backlog_len() < crate::plugin::COMMAND_BACKLOG_LIMIT)
        });
        crate::plugin::enqueue_result(state, event);
        if handled {
            continue;
        }
        if crate::settlements::ui::menus::input(state, input) {
            continue;
        }
        if let PlayerInput::PluginClientReady { connection } = input {
            input::session::plugin_client_ready(state, connection);
            continue;
        }
        if let PlayerInput::LoaderViewRequest {
            connection,
            owner,
            request_kind,
        } = input
        {
            crate::plugin_player::loader_view_request(
                state,
                *connection,
                owner,
                request_kind.clone(),
            );
            continue;
        }
        match input {
            PlayerInput::BuildPreviewFence { .. }
            | PlayerInput::AuthorizedBuild { .. }
            | PlayerInput::BuildResync { .. } => {}
            PlayerInput::SeenAdvancements { connection, tab } => {
                input::social::seen_advancements(state, (connection, tab))
            }
            PlayerInput::PluginClientReady { .. } => {}
            PlayerInput::LoaderViewRequest { .. } => {}
            PlayerInput::PermissionLevel { connection, level } => {
                input::session::permission_level(state, (connection, level))
            }
            PlayerInput::SpawnProtectionOperators { operators } => {
                state.spawn_operators = operators.iter().copied().collect();
            }
            PlayerInput::SetViewDistance {
                connection,
                view_distance,
            } => input::session::set_view_distance(state, (connection, view_distance)),
            PlayerInput::SetLocale { connection, locale } => {
                input::session::set_locale(state, (connection, locale))
            }
            PlayerInput::SetChatVisibility {
                connection,
                visibility,
            } => input::session::set_chat_visibility(state, (connection, visibility)),
            PlayerInput::Join {
                connection,
                uuid,
                name,
                permission_level,
            } => input::session::join(state, (connection, uuid, name, permission_level), changes),
            PlayerInput::Leave { connection } => {
                input::session::leave(state, connection, intents, changes)
            }
            PlayerInput::ProfileLogin { connection, uuid } => {
                input::session::profile_login(state, (connection, uuid), intents, changes)
            }
            PlayerInput::RequestStats { connection } => {
                input::social::request_stats(state, connection)
            }
            PlayerInput::ConfirmTeleport {
                connection,
                teleport_id,
            } => {
                input::session::confirm_teleport(state, (connection, teleport_id));
            }
            PlayerInput::ConfirmTeleportWithPose { connection, .. }
            | PlayerInput::Move { connection, .. }
            | PlayerInput::MovePosition { connection, .. }
            | PlayerInput::MoveRotation { connection, .. }
            | PlayerInput::MoveStatus { connection, .. } => {
                input::movement::move_input(state, connection, input, intents)
            }
            PlayerInput::SelectSlot { connection, slot } => {
                input::inventory::select_slot(state, (connection, slot))
            }
            PlayerInput::SelectBundleItem {
                connection,
                slot,
                selected_index,
            } => input::inventory::select_bundle_item(state, (*connection, *slot, *selected_index)),
            PlayerInput::PickItemFromBlock {
                connection,
                position,
            } => input::inventory::pick_item_from_block(state, (connection, position), changes),
            PlayerInput::PickItemFromEntity { connection, target } => {
                input::inventory::pick_item_from_entity(state, (connection, target), changes)
            }
            PlayerInput::Dig {
                connection,
                position,
                action,
                face,
                sequence,
            } => input::interact::dig(
                state,
                (connection, position, action, face, sequence),
                intents,
                changes,
            ),
            PlayerInput::ChangeDigFace {
                connection,
                position,
                face,
            } => mining::change_face(state, *connection, *position, *face),
            PlayerInput::UseItemOn { .. } => {
                input::interact::use_item_on(state, input, intents, changes, &mut placements)
            }
            PlayerInput::Attack { connection, target } => {
                input::combat::attack(state, (connection, target), intents, changes)
            }
            PlayerInput::Punch { connection } => input::combat::swing(
                state,
                *connection,
                input::combat::SwingInput::Punch,
                changes,
            ),
            PlayerInput::LegacySwing { connection, hand } => input::combat::swing(
                state,
                *connection,
                input::combat::SwingInput::Legacy(*hand),
                changes,
            ),
            PlayerInput::Stab { connection } => {
                input::combat::stab(state, connection, intents, changes)
            }
            PlayerInput::InteractEntity {
                connection,
                target,
                hand,
                location,
            }
            | PlayerInput::InteractEntitySecondary {
                connection,
                target,
                location,
                hand,
            } => input::interact::interact_entity(
                state,
                (connection, target, hand, location),
                input,
                intents,
                changes,
            ),
            PlayerInput::ContainerClick {
                connection,
                window,
                state_id,
                slot,
                button,
                mode,
            } => input::inventory::container_click(
                state,
                (connection, window, state_id, slot, button, mode),
                changes,
            ),
            PlayerInput::SelectTrade { connection, offer } => {
                input::inventory::select_trade(state, (connection, offer), changes)
            }
            PlayerInput::ContainerSlotState {
                connection,
                window,
                slot,
                enabled,
            } => input::inventory::container_slot_state(state, (connection, window, slot, enabled)),
            PlayerInput::ContainerButton {
                connection,
                window,
                button,
            } => input::inventory::container_button(state, (connection, window, button), changes),
            PlayerInput::SetBeacon {
                connection,
                primary,
                secondary,
            } => crate::beacon::configure(state, *connection, *primary, *secondary),
            PlayerInput::RenameItem { connection, name } => {
                input::inventory::rename_item(state, (connection, name), changes)
            }
            PlayerInput::ContainerClose { connection, .. } => {
                input::inventory::container_close(state, connection, changes)
            }
            PlayerInput::PlaceRecipe {
                connection,
                window,
                recipe,
                make_all,
            } => input::inventory::place_recipe(
                state,
                (connection, window, recipe, make_all),
                changes,
            ),
            PlayerInput::SwapHands { connection } => {
                input::inventory::swap_hands(state, connection, changes)
            }
            PlayerInput::CreativeSlot {
                connection,
                slot,
                stack,
            } => input::inventory::creative_slot(state, (connection, slot, stack), changes),
            PlayerInput::Sneak {
                connection,
                sneaking,
            } => input::movement::sneak(state, (connection, sneaking)),
            PlayerInput::VehicleInput { connection, flags } => {
                input::movement::vehicle_input(state, (connection, flags))
            }
            PlayerInput::RidingJump { connection, power } => {
                crate::mounts::riding_jump(state, *connection, *power)
            }
            PlayerInput::MoveVehicle {
                connection,
                position,
                yaw,
                pitch,
                on_ground,
            } => {
                input::movement::move_vehicle(state, (connection, position, yaw, pitch, on_ground))
            }
            PlayerInput::Sprint {
                connection,
                sprinting,
            } => input::movement::sprint(state, (connection, sprinting)),
            PlayerInput::SetCreativeFlight { connection, flying } => {
                if let Some(entity) = state.connections.entity_of(*connection)
                    && let Some(player) = state.players.get_mut(&entity)
                    && player.creative()
                    && !player.vitals.is_dead()
                {
                    player.creative_flying = *flying;
                }
            }
            PlayerInput::StartFallFlying { connection } => elytra::start(state, *connection),
            PlayerInput::EditBook {
                connection,
                slot,
                pages,
                title,
            } => {
                super::book_actions::edit(state, *connection, *slot, pages, title.as_deref());
            }
            PlayerInput::SignUpdate {
                connection,
                position,
                front,
                lines,
            } => input::social::sign_update(state, (connection, position, front, lines)),
            PlayerInput::DropSelected {
                connection,
                whole_stack,
            } => input::inventory::drop_selected(state, (connection, whole_stack), changes),
            PlayerInput::UseItem {
                connection,
                hand,
                yaw,
                pitch,
                sequence,
            } => {
                let Some(entity) = state.connections.entity_of(*connection) else {
                    continue;
                };
                let Some((yaw, pitch)) = input::movement::checked_rotation(*yaw, *pitch) else {
                    continue;
                };
                let first = intents.len();
                if !placements.paired_cauldron(entity, *hand, *sequence) {
                    input::interact::use_item(
                        state,
                        entity,
                        (connection, hand, &yaw, &pitch),
                        intents,
                        changes,
                    );
                }
                placements.finish_use(state, input, intents, first);
            }
            PlayerInput::ReleaseUseItem { connection } => {
                input::interact::release_use_item(state, connection)
            }
            PlayerInput::Chat {
                connection,
                message,
            } => input::social::chat(state, (connection, message)),
            PlayerInput::DialogClick {
                connection,
                id,
                payload,
            } => crate::dialog::route_click(state, *connection, id, payload.as_ref(), changes),
            PlayerInput::Command {
                connection,
                command,
                permission_level,
            } => {
                crate::command_console::execute(
                    state,
                    *connection,
                    command,
                    *permission_level,
                    changes,
                );
            }
            PlayerInput::ConsoleCommand(command) => {
                command.execute(state, changes);
            }
            #[cfg(test)]
            PlayerInput::TestGive {
                connection,
                slot,
                stack,
            } => input::inventory::test_give(state, (connection, slot, stack), changes),
            PlayerInput::Respawn { connection } => {
                input::session::respawn(state, connection, changes)
            }
            PlayerInput::LeaveBed { connection } => input::movement::leave_bed(state, connection),
            PlayerInput::OpenMountInventory { connection } => {
                if let Some(actor) = state.connections.entity_of(*connection)
                    && let Some(vehicle) = crate::mounts::vehicle(state, actor)
                {
                    let target = state.entities.body(vehicle).id;
                    crate::mounts::interact(
                        state,
                        actor,
                        target,
                        mc_domain::Hand::Main,
                        true,
                        intents,
                    );
                }
            }
        }
    }
}

/// Shared manual/immediate respawn transition; live rows cannot respawn twice.
pub(crate) fn respawn_player(
    state: &mut TickState,
    connection: ConnectionId,
    changes: &mut ChangeSet,
) -> bool {
    let Some(entity) = state.connections.by_connection.get(&connection).copied() else {
        return true;
    };
    let Some(slot) = state.entities.slot_of_any(entity) else {
        return true;
    };
    if state.entities.body(slot).alive || state.session_locked(connection) {
        return true;
    }
    let Some(player) = state.players.get(&entity) else {
        return true;
    };
    let destination = if player.respawn_point.is_some() {
        player.respawn_dimension
    } else {
        crate::dimensions::Dimension::Overworld
    };
    crate::mounts::reset_player(state, entity);
    if destination != state.dimension {
        state.dimension_respawns.push(entity);
        return true;
    }
    if !crate::sleep::respawn_chunks_loaded(state, entity) {
        return false;
    }
    let personal = crate::sleep::respawn_position(state, entity);
    if personal.is_none() {
        crate::sleep::clear_invalid_spawn(state, entity);
        if state.dimension != crate::dimensions::Dimension::Overworld {
            state.dimension_respawns.push(entity);
            return true;
        }
    }
    let [yaw, pitch] = crate::sleep::respawn_rotation(state, entity);
    if personal.is_some()
        && let Some([x, y, z]) = state
            .players
            .get(&entity)
            .and_then(|player| player.respawn_point)
        && let Some(current) = state.world.block_at(x, y, z)
        && let Some(charges) = crate::dimensions::rules::anchor_charge(state, current)
        && charges > 0
        && let Some(next) = crate::dimensions::rules::anchor_state(state, current, charges - 1)
    {
        let position = BlockPos { x, y, z };
        state.world.set_block(x, y, z, next);
        changes.blocks.push(crate::boundary::BlockChange {
            position,
            state: next,
        });
        for cell in mc_plants::neighbors::neighbours(position) {
            crate::redstone::schedule_cell(state, cell, 1, 0);
        }
    }
    crate::sleep::wake(state, entity);
    let position = personal.unwrap_or_else(|| {
        crate::natural_spawn::player_spawn(state, u64::from(entity.0 as u32) ^ state.tick)
    });
    let (body, row) = state.entities.parts_mut(slot);
    let player = state.players.get_mut(&entity).expect("respawning player");
    let effects = player.respawn(
        position,
        yaw,
        pitch,
        state.dimension,
        &state.registry.item_rules(),
        &row.loot.attributes,
    );
    body.alive = true;
    body.burn_ticks = 0;
    row.health = player.vitals.health;
    row.protected_until = state.tick + crate::entities::SPAWN_INVULNERABLE_TICKS;
    row.embedded_projectile_timers = [0; 2];
    let appearance = Arc::make_mut(&mut row.appearance);
    appearance.health = row.health;
    appearance.respawn_count = appearance.respawn_count.wrapping_add(1);
    appearance.arrow_count = 0;
    appearance.stinger_count = 0;
    appearance.shared_flags &= !1;
    state.appearance_changed.push(entity);
    state.entities.set_pos(slot, position);
    state.entities.set_rot(slot, yaw, pitch);
    state.entities.set_vel(slot, [0.0; 3]);
    update_player_swimming(state, entity, slot);
    apply_player_effects(state, connection, entity, effects, changes);
    crate::bossbar::sync_dimension(state, connection);
    true
}

/// Live player bodies in dense-slot order. A player-kind row without a
/// `players` entry has no tick work, so enumerate the entries instead of
/// reading every resident row; stale entries fail the kind/alive gate.
pub(crate) fn live_players(state: &TickState) -> Vec<(EntitySlot, EntityId, ConnectionId)> {
    let mut found: Vec<(EntitySlot, EntityId, ConnectionId)> = state
        .players
        .keys()
        .filter_map(|id| {
            let slot = state.entities.slot_of(*id)?;
            let body = state.entities.body(slot);
            match body.kind {
                EntityKind::Player { connection } if body.alive => {
                    Some((slot, body.id, connection))
                }
                _ => None,
            }
        })
        .collect();
    found.sort_unstable_by_key(|(slot, ..)| slot.0);
    found
}

/// Publish the player use hand in the living metadata byte without disturbing
/// the independent spin-attack bit. Missing metadata is vanilla's zero.
pub(super) fn set_player_active_hand(state: &mut TickState, slot: EntitySlot, hand: Option<Hand>) {
    use mc_data::entity_data_value::EntityDataValue;
    let flags = state
        .entities
        .row(slot)
        .appearance
        .extra
        .iter()
        .find_map(|(index, value)| match (*index, value) {
            (crate::battle::LIVING_FLAGS, EntityDataValue::Byte(flags)) => Some(*flags),
            _ => None,
        })
        .unwrap_or(0);
    let next = match hand {
        Some(Hand::Main) => (flags | 1) & !2,
        Some(Hand::Off) => flags | 3,
        None => flags & !1,
    };
    if crate::hostile::set_extra(
        state,
        slot,
        crate::battle::LIVING_FLAGS,
        EntityDataValue::Byte(0),
        EntityDataValue::Byte(next),
    ) {
        state.appearance_changed.push(state.entities.body(slot).id);
    }
}

fn sync_player_active_hand(state: &mut TickState, slot: EntitySlot, entity: EntityId) {
    if let Some(hand) = state
        .players
        .get(&entity)
        .and_then(|player| player.active_use_hand())
    {
        set_player_active_hand(state, slot, Some(hand));
        return;
    }
    // Projectile charge owns the same metadata byte and clears it on release.
    if state.projectiles.using.contains_key(&entity) {
        return;
    }
    let using = state.entities.row(slot).appearance.extra.iter().any(|(index, value)| {
        *index == crate::battle::LIVING_FLAGS
            && matches!(value, mc_data::entity_data_value::EntityDataValue::Byte(flags) if flags & 1 != 0)
    });
    if !using {
        return;
    }
    // Physical-profile shields have their own custody and activation owner.
    let hand = (state.entities.body(slot).alive
        && state.registry.item_facts.has_physical_profiles())
    .then(|| crate::physical_defense::item_use(state, slot))
    .flatten()
    .and_then(|use_control| match use_control.equipment_slot {
        Some(0) => Some(Hand::Main),
        Some(1) => Some(Hand::Off),
        _ => None,
    });
    set_player_active_hand(state, slot, hand);
}

/// Start each player's body step once. Carry the same roster to food settlement.
pub(super) fn tick_players(
    state: &mut TickState,
    changes: &mut ChangeSet,
    intents: &mut Vec<Intent>,
) -> Vec<(EntitySlot, EntityId, ConnectionId)> {
    state.entities.player_step_at = Some(state.tick);
    crate::statistics::tick(state, state.tick + 1);
    let mut players = live_players(state);
    if state.require_plugin_login {
        players.retain(|&(_, _, connection)| !state.session_locked(connection));
    }
    for &(_, entity, connection) in &players {
        let Some(slot) = state.entities.slot_of(entity) else {
            continue;
        };
        let riding = crate::mounts::vehicle(state, entity).is_some();
        if let Some(player) = state.players.get_mut(&entity) {
            // Vanilla LivingEntity.rideTick resets a passenger's fall distance every tick.
            if riding {
                player.fall_distance = 0.0;
            }
            let (pending, dy) = player.tick_travel(
                state.entities.ground(slot),
                riding,
                state.entities.vel(slot) != [0.0; 3],
            );
            if dy != 0.0 {
                input::movement::travel_fire(state, slot, dy);
            }
            if let Some(vy) = pending {
                state.push_player(
                    connection,
                    PlayerChange::Motion {
                        entity,
                        velocity: [0.0, vy, 0.0],
                    },
                );
            }
        }
        elytra::tick(state, entity, slot);
        update_player_swimming(state, entity, slot);
        // Vanilla LivingEntity.tick calls updateUsingItem after movement and
        // before item-use countdown; the kinetic contact snapshot sees the
        // pre-decrement remaining ticks.
        let kinetic_use = {
            let rules = state.registry.item_rules();
            state
                .players
                .get(&entity)
                .and_then(|player| player.kinetic_use(&rules))
        };
        if let Some((hand, ticks_using)) = kinetic_use {
            crate::tick::kinetic::damage_entities(
                state,
                connection,
                entity,
                hand,
                ticks_using,
                changes,
                intents,
            );
        }
        // Kinetic wear can break or replace the held stack; consumable debit and
        // event must observe the post-contact inventory.
        let (bundle_in_use, consumable_debit, consumable_event) = {
            let rules = state.registry.item_rules();
            state
                .players
                .get(&entity)
                .map_or((false, None, None), |player| {
                    (
                        player.using_bundle(&rules),
                        player.finishing_consumable_debit(),
                        player.finishing_consumable_event(&rules),
                    )
                })
        };
        // Eating progress.
        let consumable_refused = !bundle_in_use
            && consumable_debit.is_some_and(|debit| {
                crate::plugin_inventories::below_player_debit_floors(state, entity, &[debit], None)
            });
        let consumable_event = if consumable_refused {
            None
        } else {
            consumable_event
        };
        let effects = if consumable_refused {
            crate::player::PlayerEffects::default()
        } else {
            let rules = state.registry.item_rules();
            state
                .players
                .get_mut(&entity)
                .map(|player| player.tick_item_use(&rules))
                .unwrap_or_default()
        };
        if let Some(event) = consumable_event {
            let pos = state.entities.pos(slot);
            crate::vibration::emit(state, pos, event, Some(entity));
        }
        if let Some(item) = &effects.consumed_item {
            if !state.players[&entity].creative() && crate::bottles::water(state, item) {
                state
                    .world
                    .hydro
                    .evaporate(u64::from(crate::fluids::hydro::BOTTLE));
            }
            // ServerPlayer.completeUsingItem sends the owner finish-use before the slot update.
            state.push_player(connection, PlayerChange::EntityStatus { entity, event: 9 });
            let item = crate::advancements::item_snapshot(state, item);
            crate::advancements::trigger(
                state,
                entity,
                "minecraft:consume_item",
                serde_json::json!({"item":item}),
            );
            crate::effects::sync_appearance(state, entity);
        }
        sync_player_active_hand(state, slot, entity);
        // Apply eating effects inline (drops spawn immediately).
        if effects.chorus_consumed {
            crate::consumables::finish_chorus(state, entity);
        }
        for change in effects.changes {
            state.push_player(connection, change);
        }
        let pos = state.entities.pos(slot);
        for stack in effects.dropped {
            let id = spawn_item_entity(state, pos, stack);
            if bundle_in_use {
                crate::item_motion::throw_selected(state, entity, std::slice::from_ref(&id));
            }
            changes.entities_spawned.push(id);
        }
        // Eye-in-water for drowning.
        let pose = state.entities.row(slot).appearance.pose;
        let eye_in_water = crate::fluids::water_at_point(
            state,
            [pos[0], pos[1] + player_eye_height(pose), pos[2]],
        );
        let vitals_tick = state
            .players
            .get_mut(&entity)
            .map(|player| {
                let can_drown = !player.creative()
                    && !player.spectator()
                    && !player
                        .active_effects
                        .has(crate::effects::EffectId::WaterBreathing)
                    && !player
                        .active_effects
                        .has(crate::effects::EffectId::ConduitPower)
                    && !player
                        .active_effects
                        .has(crate::effects::EffectId::BreathOfTheNautilus);
                let consume_air = !eye_in_water
                    || !can_drown
                    || crate::enchantments::consumes_air(
                        &player.inventory.slots[39],
                        &mut player.enchantment_seed,
                    );
                let mut air = mc_survival::VitalsTick::default();
                player
                    .vitals
                    .tick_air(eye_in_water, can_drown, consume_air, &mut air);
                air
            })
            .unwrap_or_default();
        if vitals_tick.air_changed
            && let Some(player) = state.players.get(&entity)
        {
            let change = player.air_change();
            state.push_player(connection, change);
        }
        push_vitals_damage(state, entity, vitals_tick, intents);
    }
    players
}

pub(super) fn push_vitals_damage(
    state: &mut TickState,
    entity: EntityId,
    vitals: mc_survival::VitalsTick,
    intents: &mut Vec<Intent>,
) {
    for (kind, amount) in vitals.damage {
        intents.push(Intent {
            actor: entity,
            seq: state.next_seq(entity),
            kind: IntentKind::DamageEntity {
                target: entity,
                amount,
                kind,
                source: None,
            },
            footprint: Footprint {
                entity_reads: vec![entity],
                entity_writes: vec![entity],
                ..Default::default()
            },
        });
    }
}
