//! First-open loot resolves on the existing locate worker; only tick completion
//! can publish maps and inventory. No map ids are allocated by pending requests.
use crate::boundary::PlayerInput;
use crate::command_locate::SubmitError;
use crate::dimensions::Dimension;
use crate::redstone::containers::deposit::Deposit;
use crate::tick::{BlockEntityState, TickState};
use mc_data::loot::chest_26_1_2::{ChestLootContext, ChestRng, ExplorationMap};
use mc_data::{Identifier, ItemStack};
use mc_domain::ConnectionId;
use mc_world::{BlockPos, ChunkPos};
use std::sync::Arc;

type Key = (Dimension, [i32; 3]);
pub(crate) struct WaitingOpen {
    actor: mc_domain::EntityId,
    key: Key,
    revision: u64,
    input: PlayerInput,
}

#[derive(Debug)]
pub(crate) struct Pending {
    revision: u64,
    table: Identifier,
    seed: i64,
    bytes: Vec<u8>,
    specs: Vec<ExplorationMap>,
    hits: Vec<Option<BlockPos>>,
    openers: Vec<(ConnectionId, PlayerInput)>,
    deposits: Vec<Deposit>,
    transferred: bool,
}

#[derive(Clone, Copy)]
enum Access<'a> {
    Open(ConnectionId, &'a PlayerInput),
    Insert(Deposit),
}

impl Pending {
    fn attach(&mut self, access: Access<'_>) {
        match access {
            Access::Open(connection, input) => {
                if !self.openers.iter().any(|(id, _)| *id == connection) {
                    self.openers.push((connection, input.clone()));
                }
            }
            Access::Insert(deposit) => {
                if !self.deposits.contains(&deposit) {
                    self.deposits.push(deposit);
                }
            }
        }
    }

    // Capacity is transient. Keep the last click per session, without polling
    // the worker or taking anything from the source device.
    fn refused(self, state: &mut TickState, key: Key, busy: bool) {
        // Never move an intent into another dimension's device map.
        if key.0 == state.dimension {
            for deposit in self.deposits {
                deposit.defer(state, position(key));
            }
        }
        for (connection, input) in self.openers {
            let Some(actor) = state.connections.entity_of(connection) else {
                continue;
            };
            if busy {
                state.locate.waiting_opens.insert(
                    connection,
                    WaitingOpen {
                        actor,
                        key,
                        revision: self.revision,
                        input,
                    },
                );
            } else {
                state.push_player(
                    connection,
                    crate::boundary::PlayerChange::Chat {
                        message: "Cannot open container: loot lookup failed".into(),
                    },
                );
            }
        }
    }
}
/// Re-enter the normal interaction preflight; a disconnected owner or a
/// replaced chest must not receive a late lookup's contents.
pub(crate) fn slot_released(state: &mut TickState) {
    while let Some((connection, waiting)) = state.locate.next_waiting_open() {
        if state.connections.entity_of(connection) != Some(waiting.actor) {
            continue;
        }
        let pos = position(waiting.key);
        if state
            .world
            .chunk_revision(pos.x.div_euclid(16), pos.z.div_euclid(16))
            != waiting.revision
            || source(state, waiting.key).is_none()
        {
            state.push_player(
                connection,
                crate::boundary::PlayerChange::Chat {
                    message: "Container changed while waiting for loot".into(),
                },
            );
            continue;
        }
        state.deferred_uses.push(waiting.input);
        break;
    }
    crate::redstone::containers::deposit::slot_released(state);
}
fn position(key: Key) -> BlockPos {
    let [x, y, z] = key.1;
    BlockPos { x, y, z }
}
fn source(state: &TickState, key: Key) -> Option<(Identifier, i64, Option<&[u8]>)> {
    if state.dimension != key.0 {
        return None;
    }
    let pos = position(key);
    let chunk = state.world.chunk(ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    })?;
    let chest = chunk.chests.get(&pos)?;
    if state.block_entities.contains_key(&(pos.x, pos.y, pos.z)) {
        return None;
    }
    Some((
        chest.loot_table.clone()?,
        chest.loot_seed,
        chunk.block_entities.get(&pos).map(Vec::as_slice),
    ))
}
fn current(state: &TickState, key: Key, pending: &Pending) -> bool {
    let pos = position(key);
    state
        .world
        .chunk_revision(pos.x.div_euclid(16), pos.z.div_euclid(16))
        == pending.revision
        && source(state, key).is_some_and(|(table, seed, bytes)| {
            table == pending.table
                && seed == pending.seed
                && bytes.is_none_or(|bytes| bytes == pending.bytes)
        })
}
/// Returns true when opening must wait or loot planning failed.
pub(crate) fn before_open(
    state: &mut TickState,
    connection: ConnectionId,
    input: &PlayerInput,
    cells: &[(i32, i32, i32)],
) -> bool {
    state.locate.waiting_opens.remove(&connection);
    before_access(state, Access::Open(connection, input), cells)
}

/// True stops the operation before debit, even on a terminal refusal.
pub(crate) fn before_insert(state: &mut TickState, pos: BlockPos, deposit: Deposit) -> bool {
    before_access(state, Access::Insert(deposit), &[(pos.x, pos.y, pos.z)])
}

fn before_access(state: &mut TickState, access: Access<'_>, cells: &[(i32, i32, i32)]) -> bool {
    let mut waiting = false;
    for &(x, y, z) in cells {
        let key = (state.dimension, [x, y, z]);
        if let Some(pending) = state.maps.pending_loot.get_mut(&key) {
            pending.attach(access);
            waiting = true;
            continue;
        }
        let Some((table, seed, bytes)) = source(state, key) else {
            continue;
        };
        let bytes = match bytes {
            Some(bytes) => bytes.to_vec(),
            None => {
                let tag = mc_nbt::Tag::Compound(vec![
                    ("id".into(), mc_nbt::Tag::String("minecraft:chest".into())),
                    ("x".into(), mc_nbt::Tag::Int(x)),
                    ("y".into(), mc_nbt::Tag::Int(y)),
                    ("z".into(), mc_nbt::Tag::Int(z)),
                    ("LootTable".into(), mc_nbt::Tag::String(table.to_string())),
                    ("LootTableSeed".into(), mc_nbt::Tag::Long(seed)),
                ]);
                let mut bytes = Vec::new();
                mc_nbt::write_network(&mut bytes, &tag).expect("generated chest metadata");
                bytes
            }
        };
        let mut pending = Pending {
            revision: state
                .world
                .chunk_revision(x.div_euclid(16), z.div_euclid(16)),
            seed,
            bytes,
            specs: state
                .registry
                .chest_loot
                .get(&table)
                .map_or_else(Vec::new, |compiled| compiled.exploration_maps().to_vec()),
            table,
            hits: Vec::new(),
            openers: Vec::new(),
            deposits: Vec::new(),
            transferred: false,
        };
        if pending.specs.is_empty() {
            if let Err(error) = resolve(state, key, &mut pending) {
                pending.attach(access);
                pending.refused(state, key, false);
                tracing::warn!(%error, x, y, z, "Container loot roll refused; unresolved table retained");
                waiting = true;
            }
        } else {
            pending.attach(access);
            submit(state, key, pending);
            waiting = true;
        }
    }
    waiting
}
fn submit(state: &mut TickState, key: Key, pending: Pending) {
    let spec = &pending.specs[pending.hits.len()];
    let referenced = state
        .maps
        .records
        .values()
        .filter(|map| map.dimension == key.0)
        .filter_map(|map| map.destination.map(|[x, y, z]| BlockPos { x, y, z }))
        .collect();
    let result = crate::command_locate::submit_structure_lookup(
        state,
        crate::command_locate::StructureLookupRequest {
            // Deposits without a player share the server's bounded locate allowance.
            connection: pending
                .openers
                .first()
                .map_or(crate::command_console::CONNECTION, |entry| entry.0),
            origin: (key.1[0], key.1[1], key.1[2]),
            destination: spec.destination.clone(),
            search_radius_rings: spec.search_radius_rings,
            skip_existing_chunks: spec.skip_existing_chunks,
            referenced,
            reply: Box::new(move |state, hit| completed(state, key, hit)),
            on_failure: Some(Box::new(move |state, cause| {
                let Some(mut pending) = state.maps.pending_loot.remove(&key) else {
                    return;
                };
                // A lost lane never produced a result. Transfer the original
                // click or unpaid pulse once, never loop on loss or bad data.
                if cause == crate::command_locate::LookupFailure::WorkerLost
                    && !pending.transferred
                    && current(state, key, &pending)
                {
                    pending.deposits.retain(|d| d.current(state, position(key)));
                    pending
                        .openers
                        .retain(|(id, _)| state.connections.entity_of(*id).is_some());
                    if !pending.deposits.is_empty() || !pending.openers.is_empty() {
                        pending.transferred = true;
                        submit(state, key, pending);
                        return;
                    }
                }
                pending.refused(state, key, false);
            })),
        },
    );
    match result {
        Ok(()) => {
            state.maps.pending_loot.insert(key, pending);
        }
        Err(SubmitError::Busy) => pending.refused(state, key, true),
        Err(SubmitError::Unavailable) => {
            pending.refused(state, key, false);
            tracing::warn!(
                ?key,
                "Container lookup unavailable; unresolved table retained"
            );
        }
    }
}
fn completed(state: &mut TickState, key: Key, hit: Option<BlockPos>) {
    let Some(mut pending) = state.maps.pending_loot.remove(&key) else {
        return;
    };
    let pos = position(key);
    pending
        .deposits
        .retain(|deposit| deposit.current(state, pos));
    if pending.openers.is_empty() && pending.deposits.is_empty() {
        return;
    }
    if !current(state, key, &pending) {
        // A neighbouring edit invalidates a column search. Re-evaluate the
        // original device, never publish a map using the stale result.
        for deposit in pending.deposits {
            deposit.resume(state);
        }
        return;
    }
    if pending.specs[pending.hits.len()].skip_existing_chunks
        && hit.is_some_and(|pos| {
            state
                .maps
                .records
                .values()
                .any(|map| map.dimension == key.0 && map.destination == Some([pos.x, pos.y, pos.z]))
        })
    {
        submit(state, key, pending);
        return;
    }
    pending.hits.push(hit);
    if pending.hits.len() < pending.specs.len() {
        submit(state, key, pending);
        return;
    }
    if let Err(error) = resolve(state, key, &mut pending) {
        pending.refused(state, key, false);
        tracing::warn!(%error, ?pos, "Container loot roll refused; unresolved table retained");
    }
}
fn resolve(state: &mut TickState, key: Key, pending: &mut Pending) -> Result<(), String> {
    if !current(state, key, pending) {
        return Err("stale unopened container".into());
    }
    let registry = Arc::clone(&state.registry);
    let mut maps = Vec::new();
    let base = state.maps.next_id;
    let mut resolver = |spec: &ExplorationMap| -> Result<Option<ItemStack>, String> {
        let index = pending
            .specs
            .iter()
            .position(|known| known == spec)
            .ok_or("unplanned exploration map")?;
        let Some(pos) = pending.hits[index] else {
            return Ok(None);
        };
        let map = super::exploration(
            [pos.x, pos.y, pos.z],
            key.0,
            spec.decoration.as_str(),
            spec.zoom,
        )?;
        let id = i32::try_from(base + maps.len() as i64).map_err(|_| "map ids exhausted")?;
        let mut stack = super::filled_map(state, id)?;
        super::attach_decorations(&mut stack, &map);
        maps.push(map);
        Ok(Some(stack))
    };
    let mut rng = ChestRng::new(pending.seed as u64);
    let stacks = match registry.chest_loot.get(&pending.table) {
        Some(table) => table
            .roll_with_context(
                &mut rng,
                &registry.items,
                &mut ChestLootContext {
                    luck: 0.0,
                    exploration_map: Some(&mut resolver),
                },
            )
            .map_err(|e| e.to_string())?,
        None => {
            // Vanilla's reloadable lookup returns LootTable.EMPTY; unpacking
            // still consumes the saved reference, including after pack removal.
            tracing::warn!(table = %pending.table, "Missing container loot table; resolving as empty");
            Vec::new()
        }
    };
    let mut slots = vec![ItemStack::EMPTY; 27];
    let mut available: Vec<usize> = (0..27).collect();
    for stack in stacks {
        if available.is_empty() {
            break;
        }
        let index = rng.next_bounded(available.len() as u64) as usize;
        slots[available.swap_remove(index)] = stack;
    }
    let mut tag = mc_nbt::read_network(&mut pending.bytes.as_slice()).map_err(|e| e.to_string())?;
    let mc_nbt::Tag::Compound(fields) = &mut tag else {
        return Err("container compound expected".into());
    };
    fields.retain(|(key, _)| key != "LootTable" && key != "LootTableSeed");
    let mut bytes = Vec::new();
    mc_nbt::write_network(&mut bytes, &tag).map_err(|e| e.to_string())?;
    // All fallible planning has finished. These postimages share this tick WAL.
    for map in maps {
        state
            .maps
            .allocate(map)
            .expect("preflighted map allocation");
    }
    let pos = position(key);
    state.block_entities.insert(
        (pos.x, pos.y, pos.z),
        BlockEntityState {
            slots,
            furnace: None,
        },
    );
    state
        .world
        .set_opaque_block_entity(pos, Some(bytes.clone()));
    state.opaque_changes.push((
        crate::boundary::BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        Some(bytes),
    ));
    crate::redstone::containers::inventory_changed(&mut state.redstone_containers, pos);
    for deposit in pending.deposits.drain(..) {
        deposit.resume(state);
    }
    for (connection, input) in pending.openers.drain(..) {
        if state.connections.entity_of(connection).is_some() {
            state.deferred_uses.push(input);
        }
    }
    Ok(())
}
