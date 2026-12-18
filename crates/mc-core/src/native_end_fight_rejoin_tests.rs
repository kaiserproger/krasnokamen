//! Resume the last two frames of a real death animation in a cold native End.
use super::*;
use crate::crafter::tests::{block, stack};
use crate::dimensions::Dimension::{End, Overworld};
use crate::native_checkpoint::{dimension_id, recovery_registry};
use mc_world::native::NativeCheckpointReader;
use mc_world::{BlockStateId, ChestBlockEntity, Chunk, ChunkPos, FurnaceSlot};
use std::collections::BTreeSet;
use std::time::Duration;

const CENTER: ChunkPos = ChunkPos { x: 0, z: 0 };
const RETURN: ConnectionId = ConnectionId(2);
const LIMIT: Duration = Duration::from_secs(30);

fn join(connection: ConnectionId) -> PlayerInput {
    PlayerInput::Join {
        connection,
        uuid: PLAYER,
        name: "Visitor".into(),
        permission_level: 0,
    }
}

// Use the serving selection (including the world's pinned generators), not a
// separately constructed End generator or a new clock on each dimension.
fn open(config: &CoreConfig, registry: &Arc<CoreRegistry>) -> Drill {
    let store = fixture_store(config).unwrap();
    store.verify_marker(&config.world_dir).unwrap();
    let (state, manifest, minted) =
        recover_tick_state(config, registry, &store, false, None, None).unwrap();
    assert_eq!(state.tick, manifest.tick);
    assert!(!minted || state.tick == 0);
    let identity = drill_identity(config, &state);
    let writer = JournalWriter::open_recovered(
        &config.world_dir,
        config.journal_fsync_every_batches,
        manifest.tick,
        state.tick,
        identity,
    )
    .unwrap();
    Drill {
        state,
        manifest,
        writer: Some(writer),
        config: config.clone(),
    }
}

fn step(drill: &mut Drill, inputs: &[PlayerInput]) {
    let game = drill.state.tick_control.game_ticks(drill.state.tick);
    let batch = drill.capture_tick(inputs);
    assert_eq!(
        drill.state.tick_control.game_ticks(drill.state.tick),
        game + 1
    );
    while let Some(bases) = crate::dimensions::checkpoint::take_generated(&mut drill.state) {
        bases.fill_generated().unwrap();
    }
    drill.append(&batch).unwrap();
}

fn enter(drill: &mut Drill) -> [f64; 3] {
    // Only the Overworld entrance is a fixture. Every End chunk comes through
    // normal generation and admission, including the chest's entire column.
    let r = &drill.state.registry;
    let mut entry = Chunk::empty_with_geometry(
        CENTER,
        BlockStateId(r.states.air),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
        Overworld.geometry(),
    );
    let portal = BlockStateId(block(&drill.state, "end_portal", &[]));
    for x in 7..=9 {
        for z in 7..=9 {
            entry.set_block(x, 79, z, BlockStateId(r.states.stone));
            entry.set_block(x, 80, z, portal);
        }
    }
    fixture_store(&drill.config)
        .unwrap()
        .import_chunk(dimension_id(Overworld), &entry, &r.blocks, &r.items)
        .unwrap();
    drill.state.world.set_world_spawn([8, 80, 8], [0.0; 2]);
    drill
        .state
        .gamerules
        .insert("spawn_mobs".into(), "false".into());
    step(drill, &[join(ConnectionId(1))]);
    assert!(drill.state.desired_chunks().contains_key(&CENTER));
    drill
        .state
        .world
        .ensure_blocking(&[(CENTER, 0)].into_iter().collect());
    step(drill, &[]);
    let end = drill.state.other_dimensions.get_mut(&End).unwrap();
    let arrival = end.desired_chunks();
    assert!(!arrival.is_empty(), "no arrival ticket from portal contact");
    end.world.ensure_blocking(&arrival);
    step(drill, &[]);
    let end = &drill.state.other_dimensions[&End];
    let id = end
        .connections
        .entity_of(ConnectionId(1))
        .expect("Survival portal transfer");
    let pos = end.entities.pos(end.entities.slot_of(id).unwrap());
    let [x, y, z] = pos.map(|v| v.floor() as i32);
    assert_eq!(
        end.world.block_at(x, y - 1, z),
        Some(block(end, "obsidian", &[]))
    );
    step(drill, &[]); // The fight owner issues its own arena ticket.
    let end = drill.state.other_dimensions.get_mut(&End).unwrap();
    let arena = end.desired_chunks();
    assert!(arena.contains_key(&CENTER));
    end.world.ensure_blocking(&arena);
    step(drill, &[]);
    assert!(drill.state.other_dimensions[&End].end_fight.initialized);
    pos
}

struct Arena {
    center: [i32; 3],
    basin: Vec<BlockPos>,
    chest: BlockPos,
    contents: ChestBlockEntity,
    chest_id: u32,
    portal: u32,
    arrival: [f64; 3],
}

fn place_chest(drill: &mut Drill, arrival: [f64; 3]) -> Arena {
    let end = &drill.state.other_dimensions[&End];
    let center = end.end_fight.exit_portal;
    let [cx, cy, cz] = center;
    let bedrock = block(end, "bedrock", &[]);
    assert_eq!(end.world.block_at(cx, cy, cz), Some(bedrock));
    // Measure the inactive basin over its bedrock floor, inside the bedrock
    // rim. Neither the altitude nor an arbitrary probe block is the oracle.
    let mut basin = Vec::new();
    for x in cx - 8..=cx + 8 {
        for z in cz - 8..=cz + 8 {
            if end.world.block_at(x, cy - 1, z) == Some(bedrock)
                && end.world.block_at(x, cy, z) == Some(end.registry.states.air)
            {
                basin.push(BlockPos { x, y: cy, z });
            }
        }
    }
    assert!(basin.iter().any(|p| column(*p) == CENTER));
    assert!(
        basin.iter().any(|p| p.x < cx)
            && basin.iter().any(|p| p.x > cx)
            && basin.iter().any(|p| p.z < cz)
            && basin.iter().any(|p| p.z > cz)
    );
    for &BlockPos { x, y, z } in &basin {
        for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            let adjacent = BlockPos {
                x: x + dx,
                y,
                z: z + dz,
            };
            assert!(
                basin.contains(&adjacent)
                    || end.world.block_at(adjacent.x, y, adjacent.z) == Some(bedrock),
                "open rim at {adjacent:?}"
            );
        }
    }
    let chest = (1..15)
        .flat_map(|x| (1..15).map(move |z| (x, z)))
        .filter(|&(x, z)| (x - cx).abs().max((z - cz).abs()) > 8)
        .find_map(|(x, z)| {
            let y = crate::natural_spawn::spawn_floor(
                end,
                x,
                z,
                mc_data::entity_types::MobCategory::Misc,
            )?;
            (end.world.block_at(x, y, z) == Some(end.registry.states.air)
                && end.world.block_at(x, y + 1, z) == Some(end.registry.states.air))
            .then_some(BlockPos { x, y, z })
        })
        .expect("dry supported spot away from the podium in its own column");
    let mut contents = ChestBlockEntity::default();
    for (slot, item, count) in [(2, "diamond", 7), (26, "gold_ingot", 19)] {
        contents.slots[slot] = FurnaceSlot {
            item_id: stack(end, item, count).item_id,
            count,
            custom_name: Some(format!("End {item}")),
            ..FurnaceSlot::EMPTY
        };
    }
    let chest_id = block(end, "chest", &[]);
    let portal = block(end, "end_portal", &[]);
    let BlockPos { x, y, z } = chest;
    let items = r#"{Items:[{Slot:2b,id:"minecraft:diamond",count:7,components:{"minecraft:custom_name":"End diamond"}},{Slot:26b,id:"minecraft:gold_ingot",count:19,components:{"minecraft:custom_name":"End gold_ingot"}}]}"#;
    let (command, mut done) = crate::command_console::ConsoleCommand::new(format!(
        "execute in the_end run setblock {x} {y} {z} minecraft:chest{items}"
    ));
    step(drill, &[PlayerInput::ConsoleCommand(command)]);
    assert!(done.try_recv().is_ok());
    let end = &drill.state.other_dimensions[&End];
    assert_eq!(end.world.block_at(x, y, z), Some(chest_id));
    let live = &end.block_entities[&(x, y, z)].slots;
    assert_eq!(live.len(), contents.slots.len());
    for (slot, expected) in live.iter().zip(&mut contents.slots) {
        assert_eq!(
            (slot.item_id, slot.count, slot.custom_name.as_deref()),
            (
                expected.item_id,
                expected.count,
                expected.custom_name.as_deref()
            )
        );
        // SNBT string names carry the original component in addition to the
        // typed projection. Freeze it before any checkpoint so loss is visible.
        if expected.count > 0 {
            assert!(!slot.extended().preserved_components.is_empty());
            expected.components = slot.components.clone();
        }
    }
    Arena {
        center,
        basin,
        chest,
        contents,
        arrival,
        chest_id,
        portal,
    }
}

fn column(pos: BlockPos) -> ChunkPos {
    ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    }
}

fn cell(chunk: &Chunk, p: BlockPos) -> u32 {
    assert_eq!(chunk.pos, column(p));
    chunk
        .get_block(p.x.rem_euclid(16) as u8, p.y, p.z.rem_euclid(16) as u8)
        .unwrap()
        .0
}

impl Arena {
    fn intact(&self, chunk: &Chunk) -> bool {
        assert_eq!(cell(chunk, self.chest), self.chest_id);
        let actual = chunk.chests.get(&self.chest);
        if actual == Some(&self.contents) {
            return true;
        }
        eprintln!(
            "chest={:?} differing slots={:?}",
            self.chest,
            actual.map(|chest| chest
                .slots
                .iter()
                .zip(&self.contents.slots)
                .enumerate()
                .filter(|(_, (live, expected))| live != expected)
                .collect::<Vec<_>>())
        );
        false
    }

    fn disk(&self, reader: &NativeCheckpointReader, registry: &CoreRegistry, active: bool) -> bool {
        let mut intact = None;
        let columns: BTreeSet<_> = self
            .basin
            .iter()
            .map(|p| (column(*p).x, column(*p).z))
            .collect();
        for (x, z) in columns {
            let pos = ChunkPos { x, z };
            let chunk = reader
                .read_chunk(
                    dimension_id(End),
                    pos,
                    &registry.blocks,
                    &registry.items,
                    &registry.chest_loot,
                )
                .unwrap()
                .expect("persisted podium column");
            if pos == CENTER {
                intact = Some(self.intact(&chunk));
            }
            for &p in self.basin.iter().filter(|p| column(**p) == pos) {
                assert_eq!(
                    cell(&chunk, p),
                    if active {
                        self.portal
                    } else {
                        registry.states.air
                    },
                    "basin {p:?} active={active}"
                );
            }
        }
        intact.expect("no central basin column")
    }
}

fn prepare(config: &CoreConfig, registry: &Arc<CoreRegistry>, death: u16) -> Arena {
    let mut drill = open(config, registry);
    let arrival = enter(&mut drill);
    let arena = place_chest(&mut drill, arrival);
    let end = drill.state.other_dimensions.get_mut(&End).unwrap();
    let dragon = end
        .entities
        .slot_of_uuid(end.end_fight.dragon_uuid.unwrap())
        .unwrap();
    assert!(crate::end_fight::begin_death(end, dragon));
    for frame in 1..=death {
        step(&mut drill, &[]);
        assert_eq!(
            drill.state.other_dimensions[&End].end_fight.death_ticks,
            frame
        );
    }
    step(
        &mut drill,
        &[PlayerInput::Leave {
            connection: ConnectionId(1),
        }],
    );
    let end = &drill.state.other_dimensions[&End];
    assert!(end.players.is_empty() && end.tickets.is_empty());
    assert_eq!(end.end_fight.death_ticks, death);
    drill.checkpoint();
    assert_pruned(config, drill.manifest.tick);
    drop(drill);
    assert!(!crate::native_checkpoint::tests::store_open(config));
    arena
}

#[path = "native_end_rejoin_owner_tests.rs"]
mod owner;

#[test]
fn survival_rejoin_at_198_opens_only_on_next_tick() {
    owner::check(198);
}

#[test]
fn survival_rejoin_at_199_opens_on_cold_join() {
    owner::check(199);
}
