//! Ephemeral global player roster and reliable broadcasts across local worlds.
use super::Dimension;
use crate::boundary::{PlayerChange, TickOutput};
use crate::commands::Weather;
use crate::tick::TickState;
use mc_domain::{ConnectionId, EntityId};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterPlayer {
    pub connection: ConnectionId,
    pub entity: EntityId,
    pub uuid: uuid::Uuid,
    pub name: String,
    pub game_mode: u8,
}

#[derive(Debug)]
pub(crate) enum Broadcast {
    Chat(mc_nbt::Tag),
    /// Command-block output shown to operators only (vanilla `broadcastToAdmins`).
    AdminChat(mc_nbt::Tag),
    TeamChat {
        members: std::collections::BTreeSet<String>,
        content: mc_nbt::Tag,
    },
    Scoreboard(Arc<[crate::scoreboard::ScoreboardEvent]>),
    BossBar {
        players: Vec<uuid::Uuid>,
        id: uuid::Uuid,
        change: crate::boundary::BossBarChange,
    },
    Difficulty(u8),
    TickingState {
        rate: f32,
        frozen: bool,
    },
    TickingStep {
        steps: i32,
    },
    Weather(Weather, Option<i64>),
    /// Another player's chat (public chat, `/say`, `/me`): only clients whose
    /// chat setting is `Full` receive it, unlike the system text of `Chat`.
    PlayerChat(mc_nbt::Tag),
    /// A datapack reload's registry, for every other world to adopt.
    Registry(Arc<crate::registry::CoreRegistry>),
}

/// Connections are not durable gameplay state; rebuilding this cache on join
/// does not create another session owner or another persistent authority.
#[derive(Debug, Default)]
pub(crate) struct Globals {
    pub active: bool,
    pub roster: Arc<[RosterPlayer]>,
    /// Dimension-local load demand derived from this tick's deferred remote
    /// respawns. No simulation, durable tickets or player custody here.
    pub respawn_centers: std::collections::HashSet<mc_world::ChunkPos>,
    /// Tick-local UUID custody, moved between worlds with the shared authorities.
    pub reserved_uuids: std::collections::HashSet<uuid::Uuid>,
    /// Household composition across every world this tick, counted once before
    /// the coordinator takes the sibling dimensions: (living members, adults).
    /// Cleared for a single-dimension tick, where every member is local.
    pub household_composition: std::collections::BTreeMap<String, (usize, usize)>,
    pub broadcasts: Vec<Broadcast>,
}

fn game_mode(world: &TickState, entity: EntityId) -> Option<u8> {
    world
        .players
        .get(&entity)
        .map(|player| player.game_mode.id())
}

fn queue_each(world: &mut TickState, mut change: impl FnMut() -> PlayerChange) {
    // Collected first: `push_player` reads the connections' chat settings.
    let connections: Vec<_> = world.connections.all_connections().collect();
    for connection in connections {
        world.push_player(connection, change());
    }
}

fn relay(world: &mut TickState, event: &Broadcast) {
    match event {
        Broadcast::Chat(content) => queue_each(world, || PlayerChange::StyledChat {
            content: content.clone(),
        }),
        Broadcast::PlayerChat(content) => {
            let recipients: Vec<_> = world
                .connections
                .all_connections()
                .filter(|connection| world.accepts_chat(*connection))
                .collect();
            for connection in recipients {
                world.push_player(
                    connection,
                    PlayerChange::StyledChat {
                        content: content.clone(),
                    },
                );
            }
        }
        Broadcast::AdminChat(content) => {
            let operators: Vec<_> = world
                .connections
                .all_connections()
                .filter(|connection| world.plugin_players.is_operator(*connection))
                .collect();
            for connection in operators {
                world.push_player(
                    connection,
                    PlayerChange::StyledChat {
                        content: content.clone(),
                    },
                );
            }
        }
        Broadcast::TeamChat { members, content } => {
            let recipients: Vec<_> = world
                .connections
                .all_connections()
                .filter(|connection| !world.session_locked(*connection))
                .filter(|connection| {
                    world
                        .connections
                        .entity_of(*connection)
                        .and_then(|entity| world.connections.name_of(entity))
                        .is_some_and(|name| members.contains(name))
                })
                .filter(|connection| world.accepts_chat(*connection))
                .collect();
            for connection in recipients {
                world.push_player(
                    connection,
                    PlayerChange::StyledChat {
                        content: content.clone(),
                    },
                );
            }
        }
        Broadcast::Scoreboard(events) => queue_each(world, || PlayerChange::Scoreboard {
            events: events.clone(),
        }),
        Broadcast::BossBar {
            players,
            id,
            change,
        } => {
            for player in players {
                let connection = world
                    .connections
                    .all_connections()
                    .find(|connection| world.connections.uuid_of(*connection) == Some(*player));
                if let Some(connection) = connection {
                    world.push_player(
                        connection,
                        PlayerChange::BossBar {
                            id: *id,
                            change: change.clone(),
                        },
                    );
                }
            }
        }
        Broadcast::Difficulty(difficulty) => {
            queue_each(world, || PlayerChange::DifficultyChanged {
                difficulty: *difficulty,
            })
        }
        Broadcast::TickingState { rate, frozen } => {
            queue_each(world, || PlayerChange::TickingState {
                rate: *rate,
                frozen: *frozen,
            })
        }
        Broadcast::TickingStep { steps } => {
            queue_each(world, || PlayerChange::TickingStep { steps: *steps })
        }
        Broadcast::Registry(registry) => {
            crate::datapacks::adopt_registry(world, Arc::clone(registry));
        }
        Broadcast::Weather(..) => unreachable!("weather belongs to the overworld"),
    }
}

fn broadcasts(state: &mut TickState, source: Dimension, pending: &mut Vec<Broadcast>) {
    for event in pending.drain(..) {
        if let Broadcast::Weather(weather, duration) = event {
            crate::weather::set_command(state, weather, duration);
            let raining = weather != Weather::Clear;
            let rain_level = state.rain_level;
            let thunder_level = state.thunder_level;
            queue_each(state, || PlayerChange::WeatherChanged {
                raining,
                rain_level,
                thunder_level,
            });
            continue;
        }
        if state.dimension != source {
            relay(state, &event);
        }
        for (&dimension, world) in &mut state.other_dimensions {
            if dimension != source {
                relay(world, &event);
            }
        }
    }
}

pub(super) fn roster(state: &mut TickState) {
    let worlds =
        || std::iter::once(&*state).chain(state.other_dimensions.values().map(|world| &**world));
    let count: usize = worlds()
        .map(|world| {
            world
                .connections
                .all_connections()
                .filter(|connection| !world.session_locked(*connection))
                .count()
        })
        .sum();
    let changed = count != state.dimension_globals.roster.len()
        || state.dimension_globals.roster.iter().any(|player| {
            !worlds().any(|world| {
                world.connections.entity_of(player.connection) == Some(player.entity)
                    && !world.session_locked(player.connection)
                    && world.connections.uuid_of(player.connection) == Some(player.uuid)
                    && world.connections.name_of(player.entity) == Some(player.name.as_str())
                    && game_mode(world, player.entity) == Some(player.game_mode)
            })
        });
    if !changed {
        return;
    }
    let mut players = Vec::with_capacity(count);
    for world in worlds() {
        for connection in world.connections.all_connections() {
            if world.session_locked(connection) {
                continue;
            }
            let entity = world
                .connections
                .entity_of(connection)
                .expect("joined entity");
            players.push(RosterPlayer {
                connection,
                entity,
                uuid: world.connections.uuid_of(connection).expect("joined UUID"),
                name: world
                    .connections
                    .name_of(entity)
                    .expect("joined name")
                    .to_owned(),
                game_mode: game_mode(world, entity).expect("joined player"),
            });
        }
    }
    players.sort_unstable_by_key(|player| player.connection);
    let removed: Arc<[uuid::Uuid]> = state
        .dimension_globals
        .roster
        .iter()
        .filter(|old| !players.iter().any(|player| player.uuid == old.uuid))
        .map(|player| player.uuid)
        .collect();
    let players: Arc<[RosterPlayer]> = players.into();
    state.dimension_globals.roster = Arc::clone(&players);
    queue_each(state, || PlayerChange::Roster {
        players: Arc::clone(&players),
        removed: Arc::clone(&removed),
    });
    for world in state.other_dimensions.values_mut() {
        world.dimension_globals.roster = Arc::clone(&players);
        queue_each(world, || PlayerChange::Roster {
            players: Arc::clone(&players),
            removed: Arc::clone(&removed),
        });
    }
}

pub(crate) fn finish(
    state: &mut TickState,
    output: &mut TickOutput,
    drains: &mut Vec<(ConnectionId, Vec<PlayerChange>)>,
) {
    let mut pending = std::mem::take(&mut state.dimension_globals.broadcasts);
    broadcasts(state, state.dimension, &mut pending);
    state.dimension_globals.broadcasts = pending;
    for dimension in Dimension::ALL {
        let Some(world) = state.other_dimensions.get_mut(&dimension) else {
            continue;
        };
        let mut pending = std::mem::take(&mut world.dimension_globals.broadcasts);
        broadcasts(state, dimension, &mut pending);
        state
            .other_dimensions
            .get_mut(&dimension)
            .expect("broadcast world")
            .dimension_globals
            .broadcasts = pending;
    }
    // The root owns the default game mode: a command in a child world reaches the root through
    // `swap_globals`, which leaves that child with the previous value, so every idle world is
    // re-aligned here instead of being told by a broadcast that skips its source world.
    let default_game_mode = state.default_game_mode;
    for world in state.other_dimensions.values_mut() {
        world.default_game_mode = default_game_mode;
    }
    roster(state);
    let snapshot = Arc::get_mut(&mut output.snapshot).expect("unpublished root snapshot");
    snapshot.player_roster = Arc::clone(&state.dimension_globals.roster);
    // A command may have changed the rule after the root's local tick.
    // Only the root holds global rules once the coordinator returns them.
    if state.gamerules_dirty {
        snapshot.day_time_rate = crate::tick_control::day_time_rate(state);
    }
    for child in snapshot.dimensions.values_mut() {
        let local = Arc::get_mut(&mut child.snapshot).expect("unpublished child snapshot");
        local.player_roster = Arc::clone(&state.dimension_globals.roster);
        local.day_time_rate = snapshot.day_time_rate;
    }
    snapshot.raining = state.weather.0 != Weather::Clear;
    snapshot.rain_level = state.rain_level;
    snapshot.thunder_level = state.thunder_level;
    drain(state, drains);
    for world in state.other_dimensions.values_mut() {
        drain(world, drains);
    }
}

fn drain(world: &mut TickState, drains: &mut Vec<(ConnectionId, Vec<PlayerChange>)>) {
    for (connection, queue) in std::mem::take(&mut world.outbox) {
        if !queue.is_empty() {
            drains.push((connection, queue));
        }
    }
}
