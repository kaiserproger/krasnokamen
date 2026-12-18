//! Cross-world custody moves occur at the shared commit boundary and WAL batch.
use super::Dimension;
use crate::boundary::{ChangeSet, PlayerChange, TickOutput, TravelRotation};
use crate::commands::{Command, Destination, Target};
use crate::entities::EntitySlot;
use crate::tick::TickState;
use mc_domain::{ConnectionId, EntityId};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) struct Request {
    pub connection: ConnectionId,
    pub executor: EntityId,
    pub dimension: Dimension,
    pub command: Command,
}

pub(crate) fn world(state: &TickState, dimension: Dimension) -> Option<&TickState> {
    if state.dimension == dimension {
        Some(state)
    } else {
        state.other_dimensions.get(&dimension).map(|world| &**world)
    }
}

pub(crate) fn locate(state: &TickState, id: EntityId) -> Option<(Dimension, EntitySlot)> {
    if let Some(slot) = state.entities.slot_of_any(id) {
        return Some((state.dimension, slot));
    }
    state
        .other_dimensions
        .iter()
        .find_map(|(&dimension, world)| {
            world.entities.slot_of_any(id).map(|slot| (dimension, slot))
        })
}

pub fn locate_uuid(state: &TickState, uuid: uuid::Uuid) -> Option<(Dimension, EntityId)> {
    std::iter::once(state)
        .chain(state.other_dimensions.values().map(|world| &**world))
        .find_map(|world| {
            world
                .entities
                .slot_of_uuid(uuid)
                .map(|slot| (world.dimension, world.entities.body(slot).id))
        })
}

fn targets(
    state: &TickState,
    request: &Request,
    target: &Target,
    origin: [f64; 3],
) -> Result<Vec<EntityId>, String> {
    if matches!(target, Target::Executor) {
        return Ok(locate(state, request.executor)
            .map(|_| vec![request.executor])
            .unwrap_or_default());
    }
    if super::commands::global_target(target) {
        return super::commands::resolve(state, request, target, origin);
    }
    let Some(world) = world(state, request.dimension) else {
        return Err("Unknown dimension".into());
    };
    let target = match target {
        Target::Nearest => Target::Selector(Box::new(crate::commands::Selector {
            kind: crate::commands::SelectorKind::Nearest,
            entity_types: Vec::new(),
            names: Vec::new(),
            scores: Vec::new(),
            tags: Vec::new(),
            team: None,
            level: None,
            gamemode: None,
            pitch: None,
            yaw: None,
            nbt: Vec::new(),
            predicates: Vec::new(),
            advancements: Vec::new(),
            distance: None,
            position: origin.map(Some),
            extent: [None; 3],
            limit: None,
            sort: None,
        })),
        Target::Selector(selector) => {
            let mut selector = selector.clone();
            for (axis, coordinate) in selector.position.iter_mut().enumerate() {
                if coordinate.is_none() {
                    *coordinate = Some(origin[axis]);
                }
            }
            Target::Selector(selector)
        }
        other => other.clone(),
    };
    match &target {
        Target::Selector(selector) => crate::command_execution::selector(
            world,
            request.executor,
            selector,
            state.datapacks.packs(),
        ),
        target => crate::command_execution::resolve_target(world, request.executor, target),
    }
}

pub(crate) fn context_targets(
    state: &TickState,
    context: crate::command_context::Context,
    target: &Target,
) -> Result<Vec<EntityId>, String> {
    let request = Request {
        connection: context.connection,
        executor: context.executor,
        dimension: context.dimension,
        command: Command::Kill {
            target: Target::Executor,
        },
    };
    targets(state, &request, target, context.position)
}

/// Swap `dimension` into the active slot of `state` under the shared authority.
/// Returns the displaced source dimension, or `None` when the state does not
/// hold that world. Pair every success with [`restore_world`].
fn select_world(state: &mut TickState, dimension: Dimension) -> Option<Dimension> {
    sync_wire_ids(state);
    let source = state.dimension;
    let mut destination = state.other_dimensions.remove(&dimension)?;
    std::mem::swap(&mut state.command_context, &mut destination.command_context);
    std::mem::swap(&mut state.datapacks, &mut destination.datapacks);
    crate::command_debug::swap_runtime(state, &mut destination);
    super::runtime::swap_globals(state, &mut destination);
    std::mem::swap(
        &mut state.other_dimensions,
        &mut destination.other_dimensions,
    );
    std::mem::swap(state, &mut destination);
    state.other_dimensions.insert(source, destination);
    Some(source)
}

/// Reverse [`select_world`]: make `source` active again and park the temporary
/// world back under `dimension`.
fn restore_world(state: &mut TickState, source: Dimension, dimension: Dimension) {
    let mut original = state
        .other_dimensions
        .remove(&source)
        .expect("source retained by execution authority");
    std::mem::swap(state, &mut original);
    std::mem::swap(&mut state.other_dimensions, &mut original.other_dimensions);
    std::mem::swap(&mut state.command_context, &mut original.command_context);
    std::mem::swap(&mut state.datapacks, &mut original.datapacks);
    crate::command_debug::swap_runtime(state, &mut original);
    super::runtime::swap_globals(state, &mut original);
    state.other_dimensions.insert(dimension, original);
}

/// Temporarily select another native world under the shared authority. No entity
/// custody moves occur: /execute in changes a source, unlike /teleport.
pub(crate) fn execute_context(
    state: &mut TickState,
    text: &str,
    context: crate::command_context::Context,
    require_result: bool,
) -> Result<crate::command_execution::CommandResult, String> {
    if !state.command_context.shared {
        return Err("Cross-world execution requires the shared tick boundary".into());
    }
    let Some(source) = select_world(state, context.dimension) else {
        return Err("Execute dimension unavailable".into());
    };
    let mut changes = state
        .command_context
        .changes
        .remove(&context.dimension)
        .unwrap_or_default();
    let result = crate::command_context::native(state, text, context, &mut changes, require_result);
    sync_wire_ids(state);
    append_changes(
        state
            .command_context
            .changes
            .entry(context.dimension)
            .or_default(),
        changes,
    );
    restore_world(state, source, context.dimension);
    result
}
pub(crate) fn execute_block_chain(
    state: &mut TickState,
    dimension: Dimension,
    invocation: crate::command_blocks::Invocation,
    changes: &mut ChangeSet,
) {
    if dimension == state.dimension {
        crate::command_blocks::invoke(state, changes, invocation);
        return;
    }
    let Some(source) = select_world(state, dimension) else {
        return;
    };
    let mut local = state
        .command_context
        .changes
        .remove(&dimension)
        .unwrap_or_default();
    crate::command_blocks::invoke(state, &mut local, invocation);
    sync_wire_ids(state);
    append_changes(
        state.command_context.changes.entry(dimension).or_default(),
        local,
    );
    restore_world(state, source, dimension);
}

fn append_changes(target: &mut ChangeSet, mut source: ChangeSet) {
    target.blocks.append(&mut source.blocks);
    target.chunks_loaded.append(&mut source.chunks_loaded);
    target.chunks_unloaded.append(&mut source.chunks_unloaded);
    target.entities_spawned.append(&mut source.entities_spawned);
    target
        .entities_appearance_changed
        .append(&mut source.entities_appearance_changed);
    target.entities_removed.append(&mut source.entities_removed);
    target.entity_events.append(&mut source.entity_events);
    target.mining_effects.append(&mut source.mining_effects);
    target.explosions.append(&mut source.explosions);
}

/// Only live travel replaces the client here. The respawn owner commits
/// the new life in the same publication as the admitted transfer.
fn move_between(
    source: &mut TickState,
    destination: &mut TickState,
    id: EntityId,
    position: [f64; 3],
    rotation: TravelRotation,
    changes: &mut ChangeSet,
) {
    let slot = source
        .entities
        .slot_of_any(id)
        .expect("transfer source exists");
    let connection = source.connections.entity_connection(id);
    let alive = source.entities.body(slot).alive;
    if let Some(villager) = &mut source.entities.row_mut(slot).villager {
        villager.navigation_target = None;
        villager.navigation_path.clear();
        villager.navigation_chunks.clear();
        villager.navigation_repath_at = 0;
        villager.sleeping = false;
    }
    source.allay_targets.remove(&id);
    crate::sleep::wake(source, id);
    crate::mounts::dismount(source, id);
    crate::mounts::eject(source, slot);
    crate::leash::detach(source, slot);
    if let Some(connection) = connection {
        crate::tick::mining::cancel(source, id, true);
        source.sign_editors.remove(&connection);
    }
    if source.open_containers.remove(&id).is_some() {
        crate::copper_golem::finish_container_interaction(source, id);
    }
    let target_slot =
        source
            .entities
            .transfer_to(slot, &mut destination.entities, position, rotation.angles());
    if let Some(mut player) = source.players.remove(&id) {
        player.fall_distance = 0.0;
        // DimensionChanged reissues the mode-default abilities, without creative flight.
        player.creative_flying = false;
        destination.players.insert(id, player);
    }
    source.journaled_players.remove(&id);
    source.journaled_villagers.remove(&id);
    source.journaled_entity_state.remove(&id);
    if let Some(connection) = connection {
        if source.locked_sessions.remove(&connection) {
            destination.locked_sessions.insert(connection);
        }
        source
            .connections
            .transfer_to(connection, &mut destination.connections);
        // A seal also survives a local drain, when no queue remains to move.
        if let Some(index) = source
            .disconnects
            .iter()
            .position(|&(id, _)| id == connection)
        {
            destination
                .disconnects
                .push(source.disconnects.swap_remove(index));
        }
        if let Some(mut queue) = source.outbox.remove(&connection) {
            destination
                .outbox
                .entry(connection)
                .or_default()
                .append(&mut queue);
        }
        if alive {
            let portal_cooldown = destination
                .entities
                .row(target_slot)
                .entity_life
                .portal
                .cooldown;
            let player = destination
                .players
                .get_mut(&id)
                .expect("transferred player");
            let game_mode = player.game_mode as u8;
            let teleport_id = player.begin_teleport();
            let (attributes, clamped) = player.reset_attributes(
                &destination.registry.item_rules(),
                &destination.entities.row(target_slot).loot.attributes,
            );
            if let Some(health) = clamped {
                destination.sync_living_health(target_slot, health);
            }
            destination.push_player(
                connection,
                PlayerChange::DimensionChanged {
                    teleport_id,
                    dimension: destination.dimension,
                    position,
                    rotation,
                    game_mode,
                    portal_cooldown,
                },
            );
            // Respawn creates a fresh local player and window zero. Seed the
            // selected hand before the menu, after source cursor/grid returns.
            let player = &destination.players[&id];
            for change in [
                player.held_slot_change(),
                player.inventory_contents(),
                player.experience_change(),
                attributes,
                player.health_change(),
                player.air_change(),
            ] {
                destination.push_player(connection, change);
            }
            crate::bossbar::sync_dimension(destination, connection);
        }
    }
    if alive && destination.players.contains_key(&id) {
        crate::advancements::trigger(
            destination,
            id,
            "minecraft:changed_dimension",
            serde_json::json!({
                "from": source.dimension.name(),
                "to": destination.dimension.name(),
            }),
        );
    }
    changes.entities_removed.push(id);
    // Leads held by a departing player also release in this same committed tick.
    crate::leash::tick(source, changes);
    crate::entity_life::commit_drops(source, &mut changes.entities_spawned);
    changes
        .entities_appearance_changed
        .append(&mut source.appearance_changed);
}

/// Commit the selected world and orientation after admission.
pub(crate) fn change_dimension(
    state: &mut TickState,
    id: EntityId,
    dimension: Dimension,
    position: [f64; 3],
    rotation: TravelRotation,
    changes: &mut BTreeMap<Dimension, ChangeSet>,
) -> Result<(), String> {
    let (source, slot) = locate(state, id).ok_or_else(|| "Entity not found".to_owned())?;
    // Authentication presentations have no world-travel custody. Refuse
    // before touching mounts, cameras, windows or either world's changes.
    if world(state, source)
        .expect("source world")
        .entity_session_locked(id)
    {
        return Err("argument.entity.notfound.entity".to_owned());
    }
    if world(state, dimension).is_none() {
        return Err(format!("Dimension {} unavailable", dimension.name()));
    }
    let angles = rotation.angles();
    if !position.iter().all(|value| value.is_finite())
        || !angles.iter().all(|value| value.is_finite())
        || position[0].abs() >= 30_000_000.0
        || position[2].abs() >= 30_000_000.0
        || position[1].abs() > 20_000_000.0
    {
        return Err("Invalid teleport position".to_owned());
    }
    let displaced_frame =
        world(state, source).and_then(|world| crate::maps::frame_map_marker(&world.entities, slot));
    let evict_displaced_marker = |state: &mut TickState| {
        if let Some((map_id, marker)) = displaced_frame {
            let entities = if source == state.dimension {
                &state.entities
            } else {
                &state.other_dimensions[&source].entities
            };
            crate::maps::evict_frame_marker(
                source,
                entities,
                &mut state.maps,
                map_id,
                marker,
                None,
            );
        }
    };
    if source == dimension {
        let world = if source == state.dimension {
            &mut *state
        } else {
            state
                .other_dimensions
                .get_mut(&source)
                .expect("source world")
        };
        crate::mounts::dismount(world, id);
        crate::sleep::wake(world, id);
        world.entities.set_pos(slot, position);
        world.entities.set_rot(slot, angles[0], angles[1]);
        world.entities.set_ground(slot, false);
        if let Some(player) = world.players.get_mut(&id) {
            player.fall_distance = 0.0;
        }
        if let Some(connection) = world.connections.entity_connection(id) {
            world.correct_position(connection, position, angles[0], angles[1]);
        }
        evict_displaced_marker(state);
        changes
            .entry(source)
            .or_default()
            .entities_appearance_changed
            .push(id);
        return Ok(());
    }
    let followers = if source == state.dimension {
        if let Some(connection) = state.connections.entity_connection(id) {
            crate::tick::close_player_menu(state, connection);
        }
        crate::tick::spectator::transfer::detach_for_transfer(state, id)
    } else {
        let origin = state
            .other_dimensions
            .get_mut(&source)
            .expect("source world");
        if let Some(connection) = origin.connections.entity_connection(id) {
            // The plugin menu registry follows the active command world,
            // while the native menu and any overflow belong to the source.
            std::mem::swap(&mut state.plugin_players, &mut origin.plugin_players);
            crate::tick::close_player_menu(origin, connection);
            std::mem::swap(&mut state.plugin_players, &mut origin.plugin_players);
        }
        crate::tick::spectator::transfer::detach_for_transfer(origin, id)
    };
    if source == state.dimension {
        let mut target = state
            .other_dimensions
            .remove(&dimension)
            .expect("target world");
        move_between(
            state,
            &mut target,
            id,
            position,
            rotation,
            changes.entry(source).or_default(),
        );
        state.other_dimensions.insert(dimension, target);
    } else {
        let mut origin = state
            .other_dimensions
            .remove(&source)
            .expect("source world");
        if dimension == state.dimension {
            move_between(
                &mut origin,
                state,
                id,
                position,
                rotation,
                changes.entry(source).or_default(),
            );
        } else {
            let target = state
                .other_dimensions
                .get_mut(&dimension)
                .expect("target world");
            move_between(
                &mut origin,
                target,
                id,
                position,
                rotation,
                changes.entry(source).or_default(),
            );
        }
        state.other_dimensions.insert(source, origin);
    }
    evict_displaced_marker(state);
    changes
        .entry(dimension)
        .or_default()
        .entities_spawned
        .push(id);
    sync_wire_ids(state);
    for viewer in followers {
        change_dimension(
            state,
            viewer,
            dimension,
            position,
            TravelRotation::Absolute(angles),
            changes,
        )?;
    }
    Ok(())
}

pub(super) fn sync_wire_ids(state: &mut TickState) {
    let high_water = std::iter::once(&*state)
        .chain(state.other_dimensions.values().map(|world| &**world))
        .map(|world| world.entities.wire_id_high_water())
        .max()
        .unwrap_or(0);
    state.entities.set_next_wire_id(high_water);
    for world in state.other_dimensions.values_mut() {
        world.entities.set_next_wire_id(high_water);
    }
}

pub(crate) fn execute(
    state: &mut TickState,
    request: Request,
    changes: &mut BTreeMap<Dimension, ChangeSet>,
) -> Result<crate::command_execution::CommandResult, String> {
    if matches!(request.command, Command::Spectate { .. }) {
        return crate::tick::spectator::transfer::execute(state, request, changes);
    }
    if !matches!(request.command, Command::Teleport { .. }) {
        return super::commands::execute(state, request, changes);
    }
    let source_dimension = locate(state, request.executor)
        .map(|(dimension, _)| dimension)
        .unwrap_or(state.dimension);
    let source = world(state, source_dimension).expect("executor world");
    let (origin, rotation) = if let Some(context) = state.command_context.current {
        (context.position, context.rotation)
    } else {
        let (mut origin, rotation) = crate::command_console::pose(source, request.executor)
            .ok_or_else(|| "argument.entity.notfound.entity".to_owned())?;
        let scale = source_dimension.coordinate_scale() / request.dimension.coordinate_scale();
        origin[0] *= scale;
        origin[2] *= scale;
        (origin, rotation)
    };
    let Command::Teleport {
        target,
        destination,
        rotation: facing,
    } = &request.command
    else {
        return Err("Unsupported dimension command".to_owned());
    };
    let teleport_targets = |target| -> Result<Vec<EntityId>, String> {
        let mut ids = targets(state, &request, target, origin)?;
        ids.retain(|&id| {
            locate(state, id)
                .and_then(|(dimension, _)| world(state, dimension))
                .is_some_and(|source| !source.entity_session_locked(id))
        });
        Ok(ids)
    };
    let selected = teleport_targets(target)?;
    if selected.is_empty() {
        return Err("argument.entity.notfound.entity".to_owned());
    }
    let text =
        |value: String| mc_nbt::Tag::Compound(vec![("text".into(), mc_nbt::Tag::String(value))]);
    let label = if selected.len() == 1 {
        let (dimension, _) = locate(state, selected[0]).expect("selected entity");
        crate::command_execution::entity_name(
            world(state, dimension).expect("selected world"),
            selected[0],
        )
    } else {
        text(selected.len().to_string())
    };
    let (dimension, position, destination_rotation, destination_name) = match destination {
        Destination::Position(coords) => (
            request.dimension,
            crate::command_context::resolve_coords(state, *coords, origin, rotation),
            None,
            None,
        ),
        Destination::Entity(target) => {
            let ids = teleport_targets(target)?;
            if ids.len() != 1 {
                return Err(if ids.is_empty() {
                    "argument.entity.notfound.entity"
                } else {
                    "argument.entity.toomany"
                }
                .to_owned());
            }
            let (dimension, slot) = locate(state, ids[0]).expect("destination entity");
            let world = world(state, dimension).expect("destination world");
            let [yaw, pitch, _] = world.entities.rot(slot);
            (
                dimension,
                world.entities.pos(slot),
                Some([yaw, pitch]),
                Some(crate::command_execution::entity_name(world, ids[0])),
            )
        }
    };
    for &entity in &selected {
        let (dimension_before, slot) = locate(state, entity).expect("selected entity");
        let rot = world(state, dimension_before)
            .expect("selected world")
            .entities
            .rot(slot);
        let mut rot = destination_rotation.unwrap_or([rot[0], rot[1]]);
        if let Some(facing) = facing {
            rot = [
                facing[0].resolve(f64::from(rotation[0])) as f32,
                facing[1].resolve(f64::from(rotation[1])) as f32,
            ];
        }
        let wrap = |angle: f32| (angle + 180.0).rem_euclid(360.0) - 180.0;
        rot = [wrap(rot[0]), wrap(rot[1]).clamp(-90.0, 90.0)];
        change_dimension(
            state,
            entity,
            dimension,
            position,
            TravelRotation::Absolute(rot),
            changes,
        )
        .map_err(|_| "commands.teleport.invalidPosition".to_owned())?;
        // Explicit /teleport releases the moved player's camera even when
        // custody stays in this dimension. Invalid destinations leave it intact.
        let destination = if dimension == state.dimension {
            &mut *state
        } else {
            state
                .other_dimensions
                .get_mut(&dimension)
                .expect("destination world")
        };
        crate::tick::spectator::stop(destination, entity);
    }
    let suffix = if selected.len() == 1 {
        "single"
    } else {
        "multiple"
    };
    let mut args = vec![label];
    let kind = if let Some(name) = destination_name {
        args.push(name);
        "entity"
    } else {
        args.extend(position.map(|coordinate| text(coordinate.to_string())));
        "location"
    };
    // The console executor is not an entity: its feedback stays in the current world.
    let dimension =
        locate(state, request.executor).map_or(state.dimension, |(dimension, _)| dimension);
    let world = if dimension == state.dimension {
        state
    } else {
        state
            .other_dimensions
            .get_mut(&dimension)
            .expect("executor world")
    };
    crate::command_execution::success_feedback(
        world,
        request.connection,
        &format!("commands.teleport.success.{kind}.{suffix}"),
        args,
    );
    Ok(crate::command_execution::CommandResult::Success(
        selected.len() as i32,
    ))
}

fn refresh(
    world: &mut TickState,
    output: &mut TickOutput,
    mut changes: ChangeSet,
    held: (u64, u64),
) {
    Arc::get_mut(&mut output.snapshot)
        .expect("unpublished dimensional snapshot")
        .cameras = Arc::clone(&world.cameras);
    let entity_changes = !changes.entities_spawned.is_empty()
        || !changes.entities_removed.is_empty()
        || !changes.entities_appearance_changed.is_empty()
        || !changes.entity_events.is_empty();
    if !entity_changes
        && changes.blocks.is_empty()
        && changes.chunks_loaded.is_empty()
        && changes.chunks_unloaded.is_empty()
        && changes.mining_effects.is_empty()
        && changes.explosions.is_empty()
    {
        let snapshot =
            Arc::get_mut(&mut output.snapshot).expect("unpublished dimensional snapshot");
        snapshot.day_time = world.day_time;
        snapshot.border = world.border;
        snapshot.raining = world.weather.0 != crate::commands::Weather::Clear;
        snapshot.rain_level = world.rain_level;
        snapshot.thunder_level = world.thunder_level;
        return;
    }
    let phase_start = std::env::var_os("MC_CORE_PHASE_LOG")
        .is_some()
        .then(std::time::Instant::now);
    world.refresh_active_chunks_with_clock(output.tick, held);
    let want = world.desired_chunks();
    let desired_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    changes
        .chunks_loaded
        .extend(world.world.ensure_for_snapshot(&want));
    world.refresh_active_chunks_with_clock(output.tick, held);
    crate::weather::rain::admit(world, &mut changes);
    let ensure_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    let snapshot = Arc::get_mut(&mut output.snapshot).expect("unpublished dimensional snapshot");
    snapshot.day_time = world.day_time;
    snapshot.border = world.border;
    snapshot.raining = world.weather.0 != crate::commands::Weather::Clear;
    snapshot.rain_level = world.rain_level;
    snapshot.thunder_level = world.thunder_level;
    // Coordinator writers (a respawn consuming an anchor charge, a command
    // placing a block directly) leave their post-images in the overlay. Fold
    // them so every block change appended below ships in this chunk image and
    // revision: the edge explains a later revision by that tick's own block
    // and light changes, so a fold left to the next tick is never resent.
    world.world.fold_overlay();
    snapshot.chunks = world.world.snapshot();
    let chunks_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    // Local projection precedes travel. A death can clear armor while the
    // row is dead; later command jobs can also edit a live arrival's gear.
    // Reconcile only final resident arrivals, never reset their view twice.
    for &id in &changes.entities_spawned {
        let Some(player) = world.players.get_mut(&id) else {
            continue;
        };
        let Some(slot) = world.entities.slot_of(id) else {
            continue;
        };
        if player.project_equipment(&mut world.entities, slot) {
            changes.entities_appearance_changed.push(id);
        }
        let connection = player.connection;
        if let Some((delta, clamped)) = player.refresh_attributes(
            &world.registry.item_rules(),
            &world.entities.row(slot).loot.attributes,
        ) {
            world.push_player(connection, delta);
            if let Some(health) = clamped {
                world.sync_living_health(slot, health);
                world.push_player(connection, world.players[&id].health_change());
            }
        }
    }
    changes
        .entities_appearance_changed
        .append(&mut world.appearance_changed);
    crate::taming::reconcile_companion_sitting(world, &mut changes.entities_appearance_changed);
    if entity_changes || !changes.entities_appearance_changed.is_empty() {
        snapshot.entities = crate::battle::drain_entity_views(world);
    }
    let views_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    let output_changes =
        Arc::get_mut(&mut output.changes).expect("unpublished dimensional changes");
    output_changes.blocks.append(&mut changes.blocks);
    output_changes
        .entity_events
        .append(&mut changes.entity_events);
    output_changes
        .mining_effects
        .append(&mut changes.mining_effects);
    output_changes.explosions.append(&mut changes.explosions);
    output_changes
        .chunks_unloaded
        .append(&mut changes.chunks_unloaded);
    output_changes
        .entities_spawned
        .append(&mut changes.entities_spawned);
    output_changes
        .entities_removed
        .append(&mut changes.entities_removed);
    output_changes
        .entities_appearance_changed
        .append(&mut changes.entities_appearance_changed);
    output_changes
        .chunks_loaded
        .append(&mut changes.chunks_loaded);
    if let Some(start) = phase_start {
        let total = start.elapsed();
        eprintln!(
            "dimension refresh ms: tick={} dimension={} desired={:.2} ensure={:.2} chunks={:.2} views={:.2} append={:.2} total={:.2} wanted={} loaded={}",
            world.tick,
            world.dimension.name(),
            desired_done.as_secs_f64() * 1000.0,
            ensure_done.saturating_sub(desired_done).as_secs_f64() * 1000.0,
            chunks_done.saturating_sub(ensure_done).as_secs_f64() * 1000.0,
            views_done.saturating_sub(chunks_done).as_secs_f64() * 1000.0,
            total.saturating_sub(views_done).as_secs_f64() * 1000.0,
            total.as_secs_f64() * 1000.0,
            want.len(),
            output_changes.chunks_loaded.len(),
        );
    }
}

pub(crate) fn finish(
    state: &mut TickState,
    output: &mut TickOutput,
    drains: &mut Vec<(ConnectionId, Vec<PlayerChange>)>,
) {
    let phase_start = std::env::var_os("MC_CORE_PHASE_LOG")
        .is_some()
        .then(std::time::Instant::now);
    let mut requests = std::mem::take(&mut state.dimension_requests);
    let mut respawns = std::mem::take(&mut state.dimension_respawns);
    state.dimension_globals.respawn_centers.clear();
    for world in state.other_dimensions.values_mut() {
        world.dimension_globals.respawn_centers.clear();
        requests.append(&mut world.dimension_requests);
        respawns.append(&mut world.dimension_respawns);
    }
    let mut jobs = std::mem::take(&mut state.command_context.jobs);
    for world in state.other_dimensions.values_mut() {
        jobs.append(&mut world.command_context.jobs);
    }
    if !requests.is_empty()
        || !respawns.is_empty()
        || !jobs.is_empty()
        || state.command_context.waiting()
    {
        super::globals::roster(state);
    }
    let mut changes = BTreeMap::new();
    for request in requests.drain(..) {
        let connection = request.connection;
        let executor = request.executor;
        if let Err(message) = execute(state, request, &mut changes)
            && let Some((dimension, _)) = locate(state, executor)
        {
            let world = if dimension == state.dimension {
                &mut *state
            } else {
                state
                    .other_dimensions
                    .get_mut(&dimension)
                    .expect("executor world")
            };
            crate::command_execution::feedback(world, connection, &message, Vec::new());
        }
    }
    state.command_context.shared = true;
    if state.command_context.waiting() || state.datapacks.pending_work() {
        let dimension = state.dimension;
        let mut local = changes.remove(&dimension).unwrap_or_default();
        state.command_context.changes = changes;
        crate::datapacks::poll_worker(state);
        crate::command_context::resume(state, &mut local);
        changes = std::mem::take(&mut state.command_context.changes);
        append_changes(changes.entry(dimension).or_default(), local);
    }
    let mut executed = 0;
    while executed < jobs.len() && !state.command_context.waiting() {
        let job = &jobs[executed];
        let dimension = state.dimension;
        let mut local = changes.remove(&dimension).unwrap_or_default();
        state.command_context.changes = changes;
        crate::command_context::execute_job(state, job, &mut local);
        changes = std::mem::take(&mut state.command_context.changes);
        append_changes(changes.entry(dimension).or_default(), local);
        executed += 1;
    }
    jobs.drain(..executed);
    jobs.append(&mut state.command_context.jobs);
    if !changes.is_empty() {
        sync_wire_ids(state);
    }
    state.command_context.shared = false;
    state.command_context.jobs = jobs;
    state.dimension_requests = requests;
    let requests_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    finish_respawns(state, &mut changes, &mut respawns);
    state.dimension_respawns = respawns;
    let respawns_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    crate::portals::travel::finish(state, &mut changes);
    let portals_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    let held = state.tick_control.simulation_clock();
    if let Some(changes) = changes.remove(&state.dimension) {
        refresh(state, output, changes, held);
    }
    for (dimension, changes) in changes {
        let world = state
            .other_dimensions
            .get_mut(&dimension)
            .expect("changed world");
        let snapshot = Arc::get_mut(&mut output.snapshot).expect("unpublished root snapshot");
        refresh(
            world,
            snapshot
                .dimensions
                .get_mut(&dimension)
                .expect("published world"),
            changes,
            held,
        );
    }
    let refresh_done = phase_start.map(|start| start.elapsed()).unwrap_or_default();
    // Project the final mining overlays after local inputs and world travel.
    crate::tick::mining::publish_cracks(state);
    for (connection, queue) in std::mem::take(&mut state.outbox) {
        if !queue.is_empty() {
            drains.push((connection, queue));
        }
    }
    for world in state.other_dimensions.values_mut() {
        crate::tick::mining::publish_cracks(world);
        for (connection, queue) in std::mem::take(&mut world.outbox) {
            if !queue.is_empty() {
                drains.push((connection, queue));
            }
        }
    }
    if let Some(start) = phase_start {
        let total = start.elapsed();
        eprintln!(
            "dimension travel ms: tick={} requests={:.2} respawns={:.2} portals={:.2} refresh={:.2} drain={:.2} total={:.2}",
            state.tick,
            requests_done.as_secs_f64() * 1000.0,
            respawns_done.saturating_sub(requests_done).as_secs_f64() * 1000.0,
            portals_done.saturating_sub(respawns_done).as_secs_f64() * 1000.0,
            refresh_done.saturating_sub(portals_done).as_secs_f64() * 1000.0,
            total.saturating_sub(refresh_done).as_secs_f64() * 1000.0,
            total.as_secs_f64() * 1000.0,
        );
    }
}

fn respawn_world_mut(state: &mut TickState, dimension: Dimension) -> &mut TickState {
    if dimension == state.dimension {
        state
    } else {
        state
            .other_dimensions
            .get_mut(&dimension)
            .expect("respawn world")
    }
}

fn finish_respawns(
    state: &mut TickState,
    changes: &mut BTreeMap<Dimension, ChangeSet>,
    respawns: &mut Vec<EntityId>,
) {
    respawns.sort_unstable_by(|a, b| b.cmp(a));
    respawns.dedup();
    while let Some(id) = respawns.pop() {
        let Some((source, slot)) = locate(state, id) else {
            continue;
        };
        let origin = world(state, source).expect("respawn source");
        if origin.entities.body(slot).alive || origin.entity_session_locked(id) {
            continue;
        }
        let Some(player) = origin.players.get(&id) else {
            continue;
        };
        let connection = player.connection;
        let destination = if player.respawn_point.is_some() {
            player.respawn_dimension
        } else {
            Dimension::Overworld
        };
        if source != destination {
            let target = world(state, destination).expect("all vanilla dimensions loaded");
            let spawn = target.world.world_spawn();
            let personal = player.respawn_point;
            if !crate::sleep::respawn_area_loaded(target, personal) {
                // Keep the death and its sole retry in the source. Transferring
                // even a dead row makes it visible to destination trackers.
                respawn_world_mut(state, destination)
                    .dimension_globals
                    .respawn_centers
                    .extend(crate::sleep::respawn_centers(spawn, personal));
                respawn_world_mut(state, source)
                    .deferred_uses
                    .push(crate::boundary::PlayerInput::Respawn { connection });
                continue;
            }
            // Resolve in commit order: an earlier player may just have used
            // the last charge. Never visit the invalid world on the way home.
            if destination != Dimension::Overworld
                && crate::sleep::respawn_position_for(target, player).is_none()
            {
                crate::sleep::clear_invalid_spawn(respawn_world_mut(state, source), id);
                respawns.push(id);
                continue;
            }
            let [x, y, z] = personal.unwrap_or(spawn);
            let position = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
            let rotation = TravelRotation::Absolute([player.respawn_yaw, player.respawn_pitch]);
            change_dimension(state, id, destination, position, rotation, changes)
                .expect("validated durable respawn dimension and position");
        }
        let target = respawn_world_mut(state, destination);
        if !crate::tick::respawn_player(target, connection, changes.entry(destination).or_default())
        {
            target
                .deferred_uses
                .push(crate::boundary::PlayerInput::Respawn { connection });
        } else if source == destination
            && let Some(slot) = target.entities.slot_of(id)
        {
            // A fallback in the death world has no arrival spawn to project.
            // Respawn already marked this appearance changed.
            target.players[&id].project_equipment(&mut target.entities, slot);
        }
        changes
            .entry(destination)
            .or_default()
            .entities_appearance_changed
            .append(&mut target.appearance_changed);
        respawns.append(&mut target.dimension_respawns);
    }
}
