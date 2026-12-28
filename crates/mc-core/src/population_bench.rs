//! Mass population benchmark scene with natural spawning enabled.
//!
//! One flat 32x32-chunk arena, a grid of survival players that covers every
//! block within the no-despawn radius, and a non-persistent mixed mob
//! population. `spawn_mobs=true` keeps the census/observer path active while
//! `spawn_monsters=false` prevents new hostile groups; creature caps are full,
//! so the scene population stays fixed. Surface grass keeps ordinary farming
//! random ticks active. This is the synthetic mass scene for the census and
//! random-tick paths, not a replacement for a field fixture.

use std::sync::Arc;

use crate::boundary::{ChunkPos, PlayerInput, TickTimes};
use crate::config::CoreError;
use crate::registry::CoreRegistry;
use crate::tick::{TickState, run_tick};
use mc_domain::{ConnectionId, EntityId};

/// Memory-only populated census/farming owner; never starts the paced thread.
#[doc(hidden)]
pub struct PopulationBench {
    state: TickState,
    players: Vec<EntityId>,
    /// Seeded `(zombies, villagers, cows)`.
    counts: (usize, usize, usize),
    loaded_chunks: usize,
}

impl PopulationBench {
    pub const SIDE: i32 = 512;

    pub fn new(
        players: usize,
        zombies: usize,
        villagers: usize,
        cows: usize,
        vanilla_data_dir: &std::path::Path,
    ) -> Result<Self, CoreError> {
        assert!(
            players >= 16,
            "population scene needs a covering player grid"
        );
        let total_mobs = zombies
            .checked_add(villagers)
            .and_then(|n| n.checked_add(cows))
            .expect("population size");
        let registry = Arc::new(CoreRegistry::load(Some(vanilla_data_dir))?);
        let world = crate::horde_bench::flat_world(&registry);
        let mut state = TickState::new(Arc::clone(&registry), world, 2, 512);
        state.gamerules.insert("spawn_mobs".into(), "true".into());
        state
            .gamerules
            .insert("spawn_monsters".into(), "false".into());
        state
            .gamerules
            .insert("random_tick_speed".into(), "3".into());
        state.day_time = 14_000;
        for x in 0..Self::SIDE / 16 {
            for z in 0..Self::SIDE / 16 {
                state
                    .tickets
                    .insert(format!("population-{x}-{z}"), (ChunkPos { x, z }, 0));
            }
        }
        let joins: Vec<_> = (1..=players as u64)
            .map(|connection| PlayerInput::Join {
                connection: ConnectionId(connection),
                uuid: uuid::Uuid::from_u128(u128::from(connection)),
                name: format!("population{connection}"),
                permission_level: 0,
            })
            .collect();
        run_tick(&mut state, &joins);
        let player_ids: Vec<EntityId> = (1..=players as u64)
            .map(|connection| {
                state
                    .connections
                    .entity_of(ConnectionId(connection))
                    .expect("population player joined")
            })
            .collect();
        // A square grid with spacing <= 32 keeps every mob inside the
        // no-despawn radius from its nearest player, including corners.
        let columns = (players as f64).sqrt().ceil() as i32;
        for (index, id) in player_ids.iter().enumerate() {
            let gx = index as i32 % columns;
            let gz = index as i32 / columns;
            let x = (f64::from(gx) + 0.5) * f64::from(Self::SIDE) / f64::from(columns);
            let z = (f64::from(gz) + 0.5) * f64::from(Self::SIDE) / f64::from(columns);
            let slot = state.entities.slot_of(*id).expect("population player slot");
            state.entities.set_pos(slot, [x, 64.0, z]);
            state.entities.row_mut(slot).protected_until = u64::MAX;
        }
        let want = state.desired_chunks();
        state.world.ensure_blocking(&want);
        if let Some(error) = state.world.load_errors().next() {
            return Err(CoreError::Storage(error.to_string()));
        }
        let type_id = |name: &str| {
            registry
                .entity_types
                .id_of(&mc_data::Identifier::parse(name).expect("population entity identifier"))
                .expect("population entity type")
        };
        let zombie_type = type_id("minecraft:zombie");
        let villager_type = type_id("minecraft:villager");
        let cow_type = type_id("minecraft:cow");
        let health = |type_id| match type_id {
            id if id == zombie_type => 20.0,
            id if id == villager_type => 1.0e9,
            _ => 10.0,
        };
        let mut layout = Layout(0x504F_5055_4C41_5445);
        for index in 0..total_mobs {
            let kind = if index < zombies {
                zombie_type
            } else if index < zombies + villagers {
                villager_type
            } else {
                cow_type
            };
            let at = layout.position();
            let id = state.spawn_mob(kind, at, health(kind));
            let slot = state.entities.slot_of(id).expect("population mob slot");
            // Protected, not persistent: census still counts the real category.
            state.entities.row_mut(slot).protected_until = u64::MAX;
        }
        let loaded_chunks = state.world.chunks().count();
        let bench = Self {
            state,
            players: player_ids,
            counts: (zombies, villagers, cows),
            loaded_chunks,
        };
        bench.assert_population();
        Ok(bench)
    }

    /// Measures the real dimension-coordinated `run_tick` with natural spawning
    /// and random ticks enabled, including publication.
    pub fn tick(&mut self) -> TickTimes {
        let start = std::time::Instant::now();
        let (_output, _drains, mut times) = run_tick(&mut self.state, &[]);
        times.total_us = start.elapsed().as_micros() as u64;
        times
    }

    pub fn loaded_chunks(&self) -> usize {
        self.loaded_chunks
    }

    pub fn mobs(&self) -> usize {
        self.counts.0 + self.counts.1 + self.counts.2
    }

    /// Exact population fence; a new birth, drop or despawn invalidates the scene.
    pub fn assert_population(&self) {
        let (mut zombies, mut villagers, mut cows) = (0, 0, 0);
        let mut alive = 0usize;
        for slot in self.state.entities.slots() {
            let body = self.state.entities.body(slot);
            if !body.alive {
                continue;
            }
            alive += 1;
            if let crate::entities::EntityKind::Mob { type_id } = body.kind {
                match crate::piglin::name(type_id) {
                    "minecraft:zombie" => zombies += 1,
                    "minecraft:villager" => villagers += 1,
                    "minecraft:cow" => cows += 1,
                    _ => {}
                }
            }
        }
        assert_eq!(zombies, self.counts.0, "zombies must be unchanged");
        assert_eq!(villagers, self.counts.1, "villagers must be unchanged");
        assert_eq!(cows, self.counts.2, "cows must be unchanged");
        assert_eq!(self.state.players.len(), self.players.len());
        assert_eq!(
            alive,
            self.players.len() + self.mobs(),
            "scene spawned or lost an entity"
        );
    }
}

/// Deterministic uniform arena layout; splitmix64 gives a pure function of seed.
struct Layout(u64);

impl Layout {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn position(&mut self) -> [f64; 3] {
        let unit = |value: u64| (value >> 11) as f64 / (1u64 << 53) as f64;
        [
            unit(self.next()) * f64::from(PopulationBench::SIDE),
            64.0,
            unit(self.next()) * f64::from(PopulationBench::SIDE),
        ]
    }
}
