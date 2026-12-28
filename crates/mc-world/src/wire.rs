//! Chunk → wire-payload conversion for the `LevelChunkWithLight`
//! packet. Lives in `mc-world` (and not `mc-protocol`) because the
//! conversion needs `Chunk` / `ChunkSection` / `BiomeSection`
//! internals; in exchange, the protocol crate stays unaware of the
//! world model.
//!
//! Two outputs:
//!
//! - [`encode_chunk_data`] — the section-by-section paletted-
//!   container blob that fills `LevelChunkWithLight.data`.
//! - [`client_heightmaps`] — the `(type_id, long[])` pairs that
//!   make up `LevelChunkWithLight.heightmaps`.
//!
//! Wire layout (per
//! `net.minecraft.world.level.chunk.LevelChunkSection.write`,
//! `javap` evidence under decision C2 of `DECISIONS.md`):
//!
//! ```text
//! for each of 24 sections, concatenated:
//!     i16  non_air_block_count    (vanilla's `nonEmptyBlockCount`)
//!     i16  fluid_count            (states with non-empty fluid state)
//!     PalettedContainer<BlockState>:
//!         u8       bits_per_entry
//!         Palette  (see below)
//!         i64[N]   raw packed entries, no length prefix
//!                  (`writeFixedSizeLongArray`)
//!     PalettedContainer<Biome>:    same shape, smaller bpe range
//! ```
//!
//! Vanilla's palette dispatch by `bits_per_entry` (verified via
//! `Strategy.getConfigurationForBitCount`):
//!
//! ```text
//!  bpe   block strategy            biome strategy
//!  0     SingleValuePalette        SingleValuePalette
//!  1..3  (blocks pad to 4)         LinearPalette (1 / 2 / 3 bits)
//!  4     LinearPalette             — (uses direct above 3)
//!  5..8  HashMapPalette            — (uses direct above 3)
//!  ≥ 9   GlobalPalette (direct)    GlobalPalette (direct, ≥ 4 for biomes)
//! ```
//!
//! Wire shapes per palette kind:
//!
//! ```text
//! SingleValuePalette : VarInt single_entry
//! LinearPalette      : VarInt size, VarInt[size] entries
//! HashMapPalette     : VarInt size, VarInt[size] entries
//! GlobalPalette      : (nothing — entries are raw global ids
//!                       in the long[])
//! ```
//!
//! The network storage is vanilla `SimpleBitStorage`: entries do not
//! cross `i64` boundaries, so each word may have unused high bits when
//! `64 % bits_per_entry != 0`.

use std::io::Cursor;

use mc_data::{Identifier, Registry};
use mc_nbt::Tag;
use thiserror::Error;

use crate::block::{BlockRegistry, BlockStateId};
use crate::chunk::{
    BIOME_VOLUME, BiomeSection, BlockPos, Chunk, HEIGHTMAP_LEN, LightSection, SECTION_COUNT,
};
use crate::light::{ChunkLight, LightLayer};
use crate::section::SECTION_DIM;
use crate::section::{ChunkSection, PackedBitArray, SECTION_VOLUME};

/// Above this bit-width the wire switches from the LinearPalette /
/// HashMapPalette indirect formats to GlobalPalette (direct). Matches
/// vanilla's threshold (`Strategy.getConfigurationForBitCount`).
const DIRECT_BITS_THRESHOLD: u8 = 9;
const BIOME_DIRECT_BITS_THRESHOLD: u8 = 4;

/// Heightmap type ids — the ordinals of `Heightmap$Types` in the
/// vanilla source, verified via `javap -p -c` (decision C2 of
/// `DECISIONS.md`). Only the three entries with `Usage.CLIENT` are sent on the wire.
pub mod heightmap_type {
    pub const WORLD_SURFACE: i32 = 1;
    pub const MOTION_BLOCKING: i32 = 4;
    pub const MOTION_BLOCKING_NO_LEAVES: i32 = 5;
}

/// Things that can go wrong producing a `LevelChunkWithLight` body.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum WireError {
    /// A biome identifier in the chunk's biome palette is not in the
    /// supplied registry. Indicates a registry / world mismatch (e.g.
    /// the world was generated against a newer datapack); we surface
    /// it instead of silently substituting.
    #[error("biome {0} not present in the supplied registry")]
    UnknownBiome(Identifier),
    #[error("chunk heightmaps require the minecraft:blocks_motion_in_heightmap block tag")]
    MissingMotionBlockingTag,
}

/// One heightmap entry ready for `LevelChunkWithLight.heightmaps`.
/// Mirrors the structure of `mc_protocol::packets::play::ChunkHeightmap`
/// without depending on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeightmapEntry {
    pub type_id: i32,
    pub data: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntityWireRecord {
    pub pos: BlockPos,
    pub type_name: Identifier,
    pub nbt: Tag,
}

fn project_opaque_block_entity(
    chunk: &Chunk,
    registry: &BlockRegistry,
    pos: BlockPos,
    bytes: &[u8],
) -> Option<BlockEntityWireRecord> {
    let mut cur = Cursor::new(bytes);
    let mut tag = mc_nbt::read_network(&mut cur).ok()?;
    let type_name = block_entity_type_name(&tag)?;
    if type_name.as_str() == "minecraft:decorated_pot"
        && let Tag::Compound(fields) = &mut tag
        && let Some((_, sherds)) = fields.iter_mut().find(|(key, _)| key == "sherds")
        && mc_data::item_nbt::upgrade_pot_decorations(sherds).is_err()
    {
        return None;
    }
    let nbt = match type_name.as_str() {
        "minecraft:decorated_pot" => {
            let Tag::Compound(mut fields) = tag else {
                return None;
            };
            // Unlike vanilla, do not disclose pot contents or unopened loot to clients.
            fields.retain(|(key, _)| key == "sherds");
            Tag::Compound(fields)
        }
        "minecraft:mob_spawner" => spawner_client_update_tag(tag),
        "minecraft:brushable_block" => {
            let revealed = chunk
                .get_block(
                    pos.x.rem_euclid(16) as u8,
                    pos.y,
                    pos.z.rem_euclid(16) as u8,
                )
                .and_then(|id| registry.by_id(id))
                .is_some_and(|state| {
                    state
                        .properties
                        .iter()
                        .any(|(key, value)| key == "dusted" && value != "0")
                });
            if revealed {
                brushable_update_tag(tag)
            } else {
                Tag::Compound(Vec::new())
            }
        }
        "minecraft:trial_spawner" => {
            let active = chunk
                .get_block(
                    pos.x.rem_euclid(16) as u8,
                    pos.y,
                    pos.z.rem_euclid(16) as u8,
                )
                .and_then(|id| registry.by_id(id))
                .is_some_and(|state| {
                    state
                        .properties
                        .iter()
                        .any(|(key, value)| key == "trial_spawner_state" && value == "active")
                });
            let Tag::Compound(fields) = tag else {
                return None;
            };
            trial_spawner_update_tag(&fields, active)
        }
        "minecraft:vault" => vault_client_update_tag(tag),
        _ => public_block_entity_update_tag(type_name.as_str(), tag),
    };
    Some(BlockEntityWireRecord {
        pos,
        type_name,
        nbt,
    })
}

/// Project vault data using `VaultSharedData`'s client codec fields.
#[must_use]
pub fn vault_client_update_tag(tag: Tag) -> Tag {
    let Tag::Compound(fields) = tag else {
        return Tag::Compound(Vec::new());
    };
    let shared = fields
        .into_iter()
        .find(|(key, _)| key == "shared_data")
        .map_or_else(|| Tag::Compound(Vec::new()), |(_, value)| value);
    let Tag::Compound(mut shared) = shared else {
        return Tag::Compound(Vec::new());
    };
    shared.retain(|(key, _)| {
        matches!(
            key.as_str(),
            "display_item" | "connected_players" | "connected_particles_range"
        )
    });
    Tag::Compound(vec![("shared_data".into(), Tag::Compound(shared))])
}

/// Project block-entity fields saved by vanilla's `saveCustomOnly` update tags.
#[must_use]
pub fn public_block_entity_update_tag(kind: &str, tag: Tag) -> Tag {
    let allowed: &[&str] = match kind {
        "minecraft:sign" | "minecraft:hanging_sign" => {
            &["allow_op_features", "front_text", "back_text", "is_waxed"]
        }
        "minecraft:beacon" => &["primary_effect", "secondary_effect", "Levels", "CustomName"],
        "minecraft:banner" => &["patterns", "CustomName", "components"],
        "minecraft:conduit" => &["Target"],
        "minecraft:creaking_heart" => &["creaking"],
        "minecraft:skull" => &["profile", "note_block_sound", "custom_name"],
        "minecraft:structure_block" => &[
            "name",
            "author",
            "metadata",
            "posX",
            "posY",
            "posZ",
            "sizeX",
            "sizeY",
            "sizeZ",
            "rotation",
            "mirror",
            "mode",
            "ignoreEntities",
            "strict",
            "powered",
            "showair",
            "showboundingbox",
            "integrity",
            "seed",
        ],
        "minecraft:jigsaw" => &[
            "name",
            "target",
            "pool",
            "final_state",
            "joint",
            "placement_priority",
            "selection_priority",
        ],
        "minecraft:piston" => &["blockState", "facing", "progress", "extending", "source"],
        "minecraft:test_block" => &["mode", "message", "powered"],
        "minecraft:test_instance_block" => &["data", "errors"],
        "minecraft:end_gateway" => &["Age", "exit_portal", "ExactTeleport"],
        "minecraft:campfire" => &["Items"],
        "minecraft:shelf" => &["Items", "align_items_to_bottom"],
        "minecraft:brushable_block" => &["item", "hit_direction"],
        "minecraft:trial_spawner" => &["spawn_data", "next_mob_spawns_at"],
        _ => return Tag::Compound(Vec::new()),
    };
    let Tag::Compound(mut fields) = tag else {
        return Tag::Compound(Vec::new());
    };
    fields.retain(|(key, _)| allowed.contains(&key.as_str()));
    if kind == "minecraft:banner" {
        fields.retain_mut(|(key, value)| {
            if key == "components" {
                let Tag::Compound(components) = value else {
                    return false;
                };
                components.retain(|(name, _)| {
                    Identifier::parse(name)
                        .ok()
                        .and_then(|id| mc_data::data_component_types_26_1_2::id(&id))
                        .is_some()
                });
                return true;
            }
            if key != "patterns" {
                return true;
            }
            let Tag::List(layers) = value else {
                return false;
            };
            layers.elements.retain_mut(|layer| {
                let Tag::Compound(fields) = layer else {
                    return false;
                };
                fields.retain(|(name, _)| matches!(name.as_str(), "pattern" | "color"));
                true
            });
            true
        });
    }
    if kind == "minecraft:piston" {
        fields.retain_mut(|(key, value)| {
            if key != "blockState" {
                return true;
            }
            let Tag::Compound(state) = value else {
                return false;
            };
            state.retain(|(name, _)| matches!(name.as_str(), "Name" | "Properties"));
            true
        });
    }
    if matches!(kind, "minecraft:sign" | "minecraft:hanging_sign") {
        fields.retain_mut(|(key, value)| {
            if !matches!(key.as_str(), "front_text" | "back_text") {
                return true;
            }
            let Tag::Compound(text) = value else {
                return false;
            };
            text.retain(|(name, _)| {
                matches!(
                    name.as_str(),
                    "messages" | "filtered_messages" | "color" | "has_glowing_text"
                )
            });
            true
        });
    }
    if kind == "minecraft:test_instance_block" {
        fields.retain_mut(|(key, value)| match (key.as_str(), value) {
            ("data", Tag::Compound(data)) => {
                data.retain(|(name, _)| {
                    matches!(
                        name.as_str(),
                        "test"
                            | "size"
                            | "rotation"
                            | "ignore_entities"
                            | "status"
                            | "error_message"
                    )
                });
                true
            }
            ("errors", Tag::List(errors)) => {
                errors.elements.retain_mut(|error| {
                    let Tag::Compound(marker) = error else {
                        return false;
                    };
                    marker.retain(|(name, _)| matches!(name.as_str(), "pos" | "text"));
                    true
                });
                true
            }
            _ => false,
        });
    }
    if kind == "minecraft:trial_spawner" {
        fields.retain_mut(|(key, value)| key != "spawn_data" || filter_spawn_data(value));
    }
    Tag::Compound(fields)
}

/// Project a spawner's saved data to the fields in vanilla's update tag.
#[must_use]
pub fn spawner_client_update_tag(tag: Tag) -> Tag {
    let Tag::Compound(mut fields) = tag else {
        return Tag::Compound(Vec::new());
    };
    fields.retain_mut(|(key, value)| {
        matches!(
            key.as_str(),
            "Delay"
                | "MinSpawnDelay"
                | "MaxSpawnDelay"
                | "SpawnCount"
                | "MaxNearbyEntities"
                | "RequiredPlayerRange"
                | "SpawnRange"
                | "SpawnData"
        ) && (key != "SpawnData" || filter_spawn_data(value))
    });
    Tag::Compound(fields)
}

fn filter_spawn_data(value: &mut Tag) -> bool {
    let Tag::Compound(fields) = value else {
        return false;
    };
    fields.retain_mut(|(key, value)| match key.as_str() {
        "entity" => matches!(value, Tag::Compound(_)),
        "custom_spawn_rules" | "equipment" => {
            let Tag::Compound(nested) = value else {
                return false;
            };
            let allowed: &[&str] = if key == "custom_spawn_rules" {
                &["block_light_limit", "sky_light_limit"]
            } else {
                &["loot_table", "slot_drop_chances"]
            };
            nested.retain(|(field, _)| allowed.contains(&field.as_str()));
            if key == "custom_spawn_rules" {
                for (_, range) in nested {
                    if let Tag::Compound(fields) = range {
                        fields.retain(|(name, _)| {
                            matches!(name.as_str(), "min_inclusive" | "max_inclusive")
                        });
                    }
                }
            } else {
                for (name, value) in nested {
                    if name == "slot_drop_chances"
                        && let Tag::Compound(slots) = value
                    {
                        slots.retain(|(slot, _)| {
                            matches!(
                                slot.as_str(),
                                "mainhand"
                                    | "offhand"
                                    | "feet"
                                    | "legs"
                                    | "chest"
                                    | "head"
                                    | "body"
                                    | "saddle"
                            )
                        });
                    }
                }
            }
            true
        }
        _ => false,
    });
    fields
        .iter()
        .any(|(key, value)| key == "entity" && matches!(value, Tag::Compound(_)))
}

/// Project only the block entity at `pos`, using the same policy as chunk packets.
#[must_use]
pub fn client_block_entity(
    chunk: &Chunk,
    registry: &BlockRegistry,
    pos: BlockPos,
) -> Option<BlockEntityWireRecord> {
    if chunk.furnaces.contains_key(&pos) {
        return Some(BlockEntityWireRecord {
            pos,
            type_name: furnace_block_entity_type_for_block(chunk, registry, pos),
            nbt: Tag::Compound(Vec::new()),
        });
    }
    if chunk.chests.contains_key(&pos) {
        return Some(BlockEntityWireRecord {
            pos,
            type_name: chest_block_entity_type_for_block(chunk, registry, pos),
            nbt: Tag::Compound(Vec::new()),
        });
    }
    if let Some(record) = chunk
        .block_entities
        .get(&pos)
        .and_then(|bytes| project_opaque_block_entity(chunk, registry, pos, bytes))
    {
        return Some(record);
    }
    let state = chunk.get_block(
        pos.x.rem_euclid(16) as u8,
        pos.y,
        pos.z.rem_euclid(16) as u8,
    )?;
    registry
        .by_id(state)
        .filter(|state| state.block.id.path().ends_with("_bed"))?;
    Some(BlockEntityWireRecord {
        pos,
        type_name: Identifier::parse("minecraft:bed").expect("static bed identifier"),
        nbt: Tag::Compound(Vec::new()),
    })
}

pub fn client_block_entities(
    chunk: &Chunk,
    registry: &BlockRegistry,
) -> Vec<BlockEntityWireRecord> {
    let mut records = Vec::new();
    let mut opaque_entries: Vec<_> = chunk
        .block_entities
        .iter()
        .filter(|(pos, _)| !chunk.furnaces.contains_key(pos) && !chunk.chests.contains_key(pos))
        .collect();
    opaque_entries.sort_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    for (pos, bytes) in opaque_entries {
        if let Some(record) = project_opaque_block_entity(chunk, registry, *pos, bytes) {
            records.push(record);
        }
    }

    let mut furnaces: Vec<_> = chunk.furnaces.iter().collect();
    furnaces.sort_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    for (pos, _) in furnaces {
        let type_name = furnace_block_entity_type_for_block(chunk, registry, *pos);
        records.push(BlockEntityWireRecord {
            pos: *pos,
            type_name,
            nbt: Tag::Compound(Vec::new()),
        });
    }

    let mut chests: Vec<_> = chunk.chests.iter().collect();
    chests.sort_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    for (pos, _) in chests {
        let type_name = chest_block_entity_type_for_block(chunk, registry, *pos);
        records.push(BlockEntityWireRecord {
            pos: *pos,
            type_name,
            nbt: Tag::Compound(Vec::new()),
        });
    }

    // Vanilla renders beds exclusively through a block entity, but the bed
    // block entity itself carries no payload (`BedBlockEntity` saves only the
    // id/position metadata): the colour lives in the block id (`white_bed` …
    // `black_bed`), so there is nothing to derive from the biome and no white
    // default to fall back to — every bed half found in the sections gets an
    // empty update-tag record. Halves that already carry a stored block
    // entity (e.g. an Anvil import) are skipped, and furnace/chest records
    // above keep their positions, so no position is emitted twice.

    let mut beds: Vec<_> = bed_block_positions(chunk, registry)
        .into_iter()
        .filter(|pos| !records.iter().any(|record| record.pos == *pos))
        .collect();
    beds.sort_by_key(|pos| (pos.x, pos.y, pos.z));
    for pos in beds {
        records.push(BlockEntityWireRecord {
            pos,
            type_name: Identifier::parse("minecraft:bed").expect("static bed identifier"),
            nbt: Tag::Compound(Vec::new()),
        });
    }

    records
}

/// Vanilla TrialSpawnerStateData.getUpdateTag: the timer is sent only while
/// active; spawn_data is optional. Saved configuration never goes to clients.
#[must_use]
pub fn trial_spawner_update_tag(fields: &[(String, Tag)], active: bool) -> Tag {
    let mut output = Vec::new();
    if active {
        let timer = fields
            .iter()
            .find_map(|(name, value)| {
                if name == "next_mob_spawns_at"
                    && let Tag::Long(value) = value
                {
                    Some(*value)
                } else {
                    None
                }
            })
            .unwrap_or(0);
        output.push(("next_mob_spawns_at".into(), Tag::Long(timer)));
    }
    if let Some((_, spawn)) = fields.iter().find(|(name, _)| name == "spawn_data") {
        let mut spawn = spawn.clone();
        if filter_spawn_data(&mut spawn) {
            output.push(("spawn_data".into(), spawn));
        }
    }
    Tag::Compound(output)
}

/// The 26.3 `Heightmap.Types.MOTION_BLOCKING` predicate, indexed by state
/// once per world. The tag contains block IDs, not state IDs; waterlogging
/// is state-specific. Neither skylight nor render opacity governs rain.
#[derive(Debug, Clone)]
pub struct MotionBlocking(std::sync::Arc<[bool]>);

impl MotionBlocking {
    pub fn new(blocks: &BlockRegistry, tags: &mc_data::tags::TagsData) -> Result<Self, WireError> {
        let tagged = tags
            .raw_ids(
                mc_data::tags::BLOCK_REGISTRY,
                "minecraft:blocks_motion_in_heightmap",
            )
            .ok_or(WireError::MissingMotionBlockingTag)?;
        let mut by_state = vec![false; blocks.len()];
        for state in blocks.states() {
            if state.id == state.block.default && tagged.contains(&state.block.raw_id) {
                for id in &state.block.states {
                    by_state[id.0 as usize] = true;
                }
            } else if state.has_fluid() {
                by_state[state.id.0 as usize] = true;
            }
        }
        Ok(Self(by_state.into()))
    }

    fn heights(&self, chunk: &Chunk, overrides: &[Option<ChunkSection>]) -> Vec<i64> {
        let blocks = |id: BlockStateId| self.0[id.0 as usize];
        let mut tops = [0; HEIGHTMAP_LEN];
        let mut remaining = HEIGHTMAP_LEN;
        for (index, section) in wire_sections(chunk, overrides).enumerate().rev() {
            if section.is_empty() {
                continue;
            }
            let has_blocker = match section.palette() {
                Some(palette) => palette.iter().copied().any(blocks),
                None => blocks(section.get(0, 0, 0)),
            };
            if !has_blocker {
                continue;
            }
            let base = index * SECTION_DIM;
            for (column, top) in tops.iter_mut().enumerate() {
                if *top != 0 {
                    continue;
                }
                let x = (column % SECTION_DIM) as u8;
                let z = (column / SECTION_DIM) as u8;
                let hit = (0..SECTION_DIM as u8)
                    .rev()
                    .find(|&y| blocks(section.get(x, y, z)));
                if let Some(y) = hit {
                    *top = (base + y as usize + 1) as u32;
                    remaining -= 1;
                }
            }
            if remaining == 0 {
                break;
            }
        }
        let bits = bits_for_distinct_values(chunk.geometry().height() as usize + 1);
        pack_fixed_longs(bits, HEIGHTMAP_LEN, |column| tops[column])
            .map(|word| word as i64)
            .collect()
    }
}

/// Full packets replace only the maps supplied to Java's `LevelChunk`.
/// Resident edits change the sections, not necessarily the saved heightmaps.
/// Always project the rain surface from the same sections as the packet,
/// including for old chunks whose stored map is missing or stale.
#[must_use]
pub fn client_heightmaps(
    chunk: &Chunk,
    motion_blocking: &MotionBlocking,
    overrides: &[Option<ChunkSection>],
) -> Vec<HeightmapEntry> {
    const ORDER: [(&str, i32); 3] = [
        ("WORLD_SURFACE", heightmap_type::WORLD_SURFACE),
        ("MOTION_BLOCKING", heightmap_type::MOTION_BLOCKING),
        (
            "MOTION_BLOCKING_NO_LEAVES",
            heightmap_type::MOTION_BLOCKING_NO_LEAVES,
        ),
    ];
    ORDER
        .iter()
        .filter_map(|(name, type_id)| {
            let data = if *type_id == heightmap_type::MOTION_BLOCKING {
                motion_blocking.heights(chunk, overrides)
            } else {
                chunk.heightmaps.get(*name)?.to_long_array()
            };
            Some(HeightmapEntry {
                type_id: *type_id,
                data,
            })
        })
        .collect()
}

/// Project a brushable block to the data used for client rendering.
#[must_use]
pub fn brushable_update_tag(tag: Tag) -> Tag {
    let Tag::Compound(mut fields) = tag else {
        return Tag::Compound(Vec::new());
    };
    fields.retain(|(key, _)| matches!(key.as_str(), "item" | "hit_direction"));
    Tag::Compound(fields)
}

fn block_entity_type_name(tag: &Tag) -> Option<Identifier> {
    let Tag::Compound(fields) = tag else {
        return None;
    };
    fields.iter().find_map(|(key, value)| {
        if key == "id"
            && let Tag::String(id) = value
        {
            Identifier::parse(id.clone()).ok()
        } else {
            None
        }
    })
}

fn furnace_block_entity_type_for_block(
    chunk: &Chunk,
    registry: &BlockRegistry,
    pos: BlockPos,
) -> Identifier {
    let local_x = pos.x.rem_euclid(SECTION_DIM as i32) as u8;
    let local_z = pos.z.rem_euclid(SECTION_DIM as i32) as u8;
    use mc_data::block_entity_kinds::BlockEntityKind;
    let kind = chunk
        .get_block(local_x, pos.y, local_z)
        .and_then(|state_id| registry.by_id(state_id))
        .and_then(|state| BlockEntityKind::for_block(state.block.id.path()))
        .filter(|kind| {
            matches!(
                kind,
                BlockEntityKind::Furnace | BlockEntityKind::Smoker | BlockEntityKind::BlastFurnace
            )
        })
        .unwrap_or(BlockEntityKind::Furnace);
    Identifier::parse(kind.vanilla_id()).unwrap()
}

fn chest_block_entity_type_for_block(
    chunk: &Chunk,
    registry: &BlockRegistry,
    pos: BlockPos,
) -> Identifier {
    let local_x = pos.x.rem_euclid(SECTION_DIM as i32) as u8;
    let local_z = pos.z.rem_euclid(SECTION_DIM as i32) as u8;
    use mc_data::block_entity_kinds::BlockEntityKind;
    let kind = chunk
        .get_block(local_x, pos.y, local_z)
        .and_then(|state_id| registry.by_id(state_id))
        .and_then(|state| BlockEntityKind::for_block(state.block.id.path()))
        .filter(|kind| {
            matches!(
                kind,
                BlockEntityKind::Chest | BlockEntityKind::TrappedChest | BlockEntityKind::Barrel
            )
        })
        .unwrap_or(BlockEntityKind::Chest);
    Identifier::parse(kind.vanilla_id()).unwrap()
}

/// Absolute positions of every bed half in the chunk, section by section.
///
/// Sections whose palette holds no bed state are skipped without touching
/// their packed storage, so chunks without beds pay one small palette scan.
fn bed_block_positions(chunk: &Chunk, registry: &BlockRegistry) -> Vec<BlockPos> {
    let is_bed_state = |state: crate::block::BlockStateId| {
        registry
            .by_id(state)
            .is_some_and(|state| state.block.id.path().ends_with("_bed"))
    };
    let min_y = chunk.geometry().min_y();
    let mut beds = Vec::new();
    for (section_index, section) in chunk.sections.iter().enumerate() {
        let contains_bed = match section.palette() {
            Some(palette) => palette.iter().copied().any(is_bed_state),
            None => is_bed_state(section.get(0, 0, 0)),
        };
        if !contains_bed {
            continue;
        }
        let base_y = min_y + (section_index as i32) * SECTION_DIM as i32;
        for sy in 0..SECTION_DIM as u8 {
            for sz in 0..SECTION_DIM as u8 {
                for sx in 0..SECTION_DIM as u8 {
                    if is_bed_state(section.get(sx, sy, sz)) {
                        beds.push(BlockPos {
                            x: chunk.pos.x * SECTION_DIM as i32 + i32::from(sx),
                            y: base_y + i32::from(sy),
                            z: chunk.pos.z * SECTION_DIM as i32 + i32::from(sz),
                        });
                    }
                }
            }
        }
    }
    beds
}

/// Encode all sections of `chunk` into the paletted-container blob
/// that fills `LevelChunkWithLight.data`.
///
/// `biomes` is the `worldgen/biome` registry; the chunk's biome
/// palette stores identifiers and the wire format needs numeric
/// registry indices, so the registry has to be supplied.
pub fn encode_chunk_data(
    chunk: &Chunk,
    biomes: &Registry,
    blocks: &BlockRegistry,
) -> Result<Vec<u8>, WireError> {
    encode_chunk_data_with_block_projection(chunk, biomes, blocks, &|state| state)
}

/// Encode chunk data after projecting server-owned block states into the state
/// ids understood by one client.
pub fn encode_chunk_data_with_block_projection(
    chunk: &Chunk,
    biomes: &Registry,
    blocks: &BlockRegistry,
    project: &dyn Fn(crate::block::BlockStateId) -> crate::block::BlockStateId,
) -> Result<Vec<u8>, WireError> {
    let mut buf = Vec::with_capacity(chunk.geometry().section_count() * 16);
    encode_chunk_data_inner(&mut buf, chunk, biomes, blocks, project, &[])?;
    Ok(buf)
}

/// Encode chunk data with some sections replaced on the wire (anti-xray hides
/// ores in copies; the authoritative chunk is untouched). `overrides[i]`, when
/// present, stands in for section `i`; an empty or shorter slice leaves the
/// remaining sections as stored. A replacement must keep the section's
/// non-air and fluid counts (it only swaps solid blocks for solid blocks).
pub fn encode_chunk_data_with_sections(
    chunk: &Chunk,
    biomes: &Registry,
    blocks: &BlockRegistry,
    overrides: &[Option<ChunkSection>],
) -> Result<Vec<u8>, WireError> {
    let mut buf = Vec::with_capacity(chunk.geometry().section_count() * 16);
    append_chunk_data_with_sections(&mut buf, chunk, biomes, blocks, overrides)?;
    Ok(buf)
}

/// Write the same projection directly into an in-progress chunk frame.
/// On error the caller must discard the incomplete frame.
pub fn append_chunk_data_with_sections(
    buf: &mut Vec<u8>,
    chunk: &Chunk,
    biomes: &Registry,
    blocks: &BlockRegistry,
    overrides: &[Option<ChunkSection>],
) -> Result<(), WireError> {
    encode_chunk_data_inner(buf, chunk, biomes, blocks, &|state| state, overrides)
}

fn wire_sections<'a>(
    chunk: &'a Chunk,
    overrides: &'a [Option<ChunkSection>],
) -> impl DoubleEndedIterator<Item = &'a ChunkSection> + ExactSizeIterator {
    chunk
        .sections
        .iter()
        .enumerate()
        .map(move |(index, stored)| {
            overrides
                .get(index)
                .and_then(Option::as_ref)
                .unwrap_or(stored)
        })
}

fn encode_chunk_data_inner(
    buf: &mut Vec<u8>,
    chunk: &Chunk,
    biomes: &Registry,
    blocks: &BlockRegistry,
    project: &dyn Fn(crate::block::BlockStateId) -> crate::block::BlockStateId,
    overrides: &[Option<ChunkSection>],
) -> Result<(), WireError> {
    debug_assert_eq!(chunk.sections.len(), chunk.geometry().section_count());
    debug_assert_eq!(chunk.biomes.len(), chunk.geometry().section_count());
    let direct_bits = bits_for_distinct_values(blocks.len());
    for (sec, bsec) in wire_sections(chunk, overrides).zip(&chunk.biomes) {
        // Both section counters are big-endian on the wire. The client uses
        // fluid_count as a fast gate before scanning entity/fluid overlap.
        buf.extend_from_slice(&(sec.non_air_count() as i16).to_be_bytes());
        buf.extend_from_slice(&(section_fluid_count(sec, blocks) as i16).to_be_bytes());
        encode_block_palette(buf, sec, direct_bits, project);
        encode_biome_palette(buf, bsec, biomes)?;
    }
    Ok(())
}

fn section_fluid_count(section: &ChunkSection, blocks: &BlockRegistry) -> u16 {
    let Some(palette) = section.palette() else {
        return if blocks
            .by_id(section.get(0, 0, 0))
            .is_some_and(crate::block::BlockState::has_fluid)
        {
            SECTION_VOLUME as u16
        } else {
            0
        };
    };
    let indices = section
        .indices()
        .expect("indirect section carries packed palette indices");
    let has_fluid = |state| {
        blocks
            .by_id(state)
            .is_some_and(crate::block::BlockState::has_fluid)
    };
    let mut wet = palette
        .iter()
        .enumerate()
        .filter(|(_, state)| has_fluid(**state));
    let Some((index, _)) = wet.next() else {
        return 0;
    };
    // One water/lava state is common in generated sections. Count its lanes
    // in the existing words instead of looking up every cell and allocating
    // a second palette. Mixed fluids still use the full state predicate.
    if wet.next().is_none() {
        return count_index(indices, index as u64);
    }
    let fluid_palette = palette.iter().copied().map(has_fluid).collect::<Vec<_>>();
    (0..indices.len())
        .filter(|&index| fluid_palette[indices.get(index) as usize])
        .count() as u16
}

/// Exact equality per non-crossing lane, including non-power-of-two widths.
/// XOR makes matches zero. Adding each lane's low-bit mask to its low bits
/// sets the high bit iff any low bit was set; no carry crosses into a peer.
fn count_index(indices: &PackedBitArray, index: u64) -> u16 {
    let bits = usize::from(indices.bits_per_entry());
    let lanes = 64 / bits;
    let ones = (u64::MAX / ((1 << bits) - 1)) >> (64 % bits);
    let high = ones << (bits - 1);
    let low = high - ones;
    let pattern = ones * index;
    let matches = |word: u64| {
        let x = word ^ pattern;
        high & !(x | ((x & low) + low))
    };
    let (&tail, words) = indices
        .words()
        .split_last()
        .expect("nonempty block section");
    let used = (indices.len() - words.len() * lanes) * bits;
    let last = (matches(tail) & (u64::MAX >> (64 - used))).count_ones();
    (words
        .iter()
        .map(|&word| matches(word).count_ones())
        .sum::<u32>()
        + last) as u16
}

fn encode_block_palette(
    buf: &mut Vec<u8>,
    section: &ChunkSection,
    direct_bits: u8,
    project: &dyn Fn(crate::block::BlockStateId) -> crate::block::BlockStateId,
) {
    match (section.palette(), section.indices()) {
        (None, _) => {
            // Section is in Single mode — vanilla's
            // SingleValuePalette: bpe=0, VarInt single state id, no
            // backing storage.
            //
            // Single sections, including admitted one-entry palettes,
            // expose their uniform state through `get(0, 0, 0)`.
            buf.push(0);
            write_varint(
                buf,
                i32::try_from(project(section.get(0, 0, 0)).0).expect("state id < i32::MAX"),
            );
            // No bit-storage longs.
        }
        (Some(palette), Some(indices)) => {
            if indices.bits_per_entry() >= DIRECT_BITS_THRESHOLD {
                encode_block_direct(buf, palette, indices, direct_bits, project);
            } else {
                let bits = indices.bits_per_entry().max(4);
                buf.push(bits);
                write_varint(
                    buf,
                    i32::try_from(palette.len()).expect("palette len < i32::MAX"),
                );
                for state in palette {
                    write_varint(
                        buf,
                        i32::try_from(project(*state).0).expect("state id < i32::MAX"),
                    );
                }
                for word in indices.words_at_bits(bits) {
                    buf.extend_from_slice(&(word as i64).to_be_bytes());
                }
            }
        }
        (Some(_), None) => unreachable!("indirect sections always have indices"),
    }
}

/// Emit a section's block container in vanilla's `GlobalPalette`
/// (direct) shape: a single `bits_per_entry` byte, *no* palette
/// section, then a packed long array containing every cell's raw
/// global state-id at the block registry's bit width per entry. Triggered when our
/// internal palette has grown past the indirect threshold
/// (~256 entries → ≥ 9 bits per palette index).
fn encode_block_direct(
    buf: &mut Vec<u8>,
    palette: &[crate::block::BlockStateId],
    indices: &PackedBitArray,
    bits: u8,
    project: &dyn Fn(crate::block::BlockStateId) -> crate::block::BlockStateId,
) {
    buf.push(bits);
    // GlobalPalette: no palette VarInts.
    for word in pack_fixed_longs(bits, SECTION_VOLUME, |cell| {
        let p = indices.get(cell) as usize;
        project(palette[p]).0
    }) {
        buf.extend_from_slice(&word.to_be_bytes());
    }
}

fn encode_biome_palette(
    buf: &mut Vec<u8>,
    section: &BiomeSection,
    registry: &Registry,
) -> Result<(), WireError> {
    match section {
        BiomeSection::Single(biome) => {
            let id = registry_index_of(registry, biome)?;
            buf.push(0);
            write_varint(buf, id);
        }
        BiomeSection::Indirect { palette, indices } => {
            debug_assert_eq!(indices.len(), BIOME_VOLUME);
            if indices.bits_per_entry() >= BIOME_DIRECT_BITS_THRESHOLD {
                let direct_bits = bits_for_distinct_values(registry.entries.len());
                let palette_ids = palette
                    .iter()
                    .map(|biome| registry_index_of(registry, biome).map(|id| id as u32))
                    .collect::<Result<Vec<_>, _>>()?;
                buf.push(direct_bits);
                for word in pack_fixed_longs(direct_bits, indices.len(), |idx| {
                    let p = indices.get(idx) as usize;
                    palette_ids[p]
                }) {
                    buf.extend_from_slice(&(word as i64).to_be_bytes());
                }
            } else {
                buf.push(indices.bits_per_entry());
                write_varint(
                    buf,
                    i32::try_from(palette.len()).expect("palette len < i32::MAX"),
                );
                for biome in palette {
                    write_varint(buf, registry_index_of(registry, biome)?);
                }
                for word in pack_fixed_longs(indices.bits_per_entry(), indices.len(), |idx| {
                    indices.get(idx)
                }) {
                    buf.extend_from_slice(&(word as i64).to_be_bytes());
                }
            }
        }
    }
    Ok(())
}

fn pack_fixed_longs(
    bits_per_entry: u8,
    len: usize,
    mut value_at: impl FnMut(usize) -> u32,
) -> impl ExactSizeIterator<Item = u64> {
    let bits = bits_per_entry as usize;
    debug_assert!((1..=32).contains(&bits_per_entry));
    let entries_per_word = 64 / bits;
    let mask = (1u64 << bits) - 1;
    (0..len.div_ceil(entries_per_word)).map(move |word| {
        let start = word * entries_per_word;
        let mut packed = 0;
        for idx in start..(start + entries_per_word).min(len) {
            packed |= (u64::from(value_at(idx)) & mask) << ((idx - start) * bits);
        }
        packed
    })
}

fn bits_for_distinct_values(len: usize) -> u8 {
    if len <= 1 {
        return 1;
    }
    (len - 1).ilog2() as u8 + 1
}

fn registry_index_of(registry: &Registry, biome: &Identifier) -> Result<i32, WireError> {
    registry
        .entries
        .iter()
        .position(|e| e == biome)
        .map(|p| p as i32)
        .ok_or_else(|| WireError::UnknownBiome(biome.clone()))
}

// ---------------------------------------------------------------------
// Light wire encoding (M4.d)
// ---------------------------------------------------------------------

/// Wire-ready light payload for one chunk. Mirrors the shape of
/// `mc_protocol::packets::play::LightData` so the edge can lift fields straight
/// through without translation. Held here (and not in
/// `mc-protocol`) so the conversion from `ChunkLight` doesn't drag
/// world-model types into the protocol crate, matching the same
/// posture `encode_chunk_data` / `client_heightmaps` already establish.
///
/// Y-slot indexing contains one slab below the world, all in-world
/// sections, and one slab above the world. Slot `i` corresponds to
/// in-world chunk section index `i - 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightWire {
    pub sky_y_mask: Vec<i64>,
    pub block_y_mask: Vec<i64>,
    pub empty_sky_y_mask: Vec<i64>,
    pub empty_block_y_mask: Vec<i64>,
    pub sky_updates: Vec<Vec<u8>>,
    pub block_updates: Vec<Vec<u8>>,
}

/// Total number of wire light slots (one below + 24 in-world + one
/// above).
pub const WIRE_LIGHT_SECTIONS: usize = SECTION_COUNT + 2;

/// Pack a per-chunk computed [`ChunkLight`] into the wire payload
/// `LevelChunkWithLight` expects. Always emits every light slot: each
/// section is either listed in the `*_y_mask` with its 2048-byte
/// nibble layer, or in the `empty_*_y_mask`. The below-world slab is
/// emitted empty for both channels; the above-world slab is emitted
/// open sky only in dimensions with skylight. Block light is empty above.
#[must_use]
pub fn encode_chunk_light(light: &ChunkLight, has_skylight: bool) -> LightWire {
    let ([sky, block, empty_sky, empty_block], [sky_layers, block_layers]) =
        chunk_light_layers(light, has_skylight);
    LightWire {
        sky_y_mask: vec![sky],
        block_y_mask: vec![block],
        empty_sky_y_mask: vec![empty_sky],
        empty_block_y_mask: vec![empty_block],
        sky_updates: sky_layers.map(LightSection::to_vec).collect(),
        block_updates: block_layers.map(LightSection::to_vec).collect(),
    }
}

/// The four wire masks and the two corresponding nonzero layer streams
/// (sky, block), ordered by increasing slot. No layer bytes are expanded.
pub fn chunk_light_layers(
    light: &ChunkLight,
    has_skylight: bool,
) -> ([i64; 4], [impl ExactSizeIterator<Item = &LightSection>; 2]) {
    static OPEN_SKY: std::sync::LazyLock<LightSection> =
        std::sync::LazyLock::new(|| LightSection::uniform(0xff));
    let top = light.section_count() + 1;
    assert!(top < u64::BITS as usize);
    let all = u64::MAX >> (63 - top);
    let present = |channel: &LightLayer| {
        let mut mask = 0_u64;
        for index in 0..light.section_count() {
            if channel.section(index).is_some_and(|layer| !layer.is_zero()) {
                mask |= 1 << (index + 1);
            }
        }
        mask
    };
    let sky = if has_skylight {
        present(&light.sky) | (1 << top)
    } else {
        0
    };
    let block = present(&light.block);
    let masks = [sky, block, all ^ sky, all ^ block].map(|mask| mask as i64);
    let layers = [(&light.sky, sky), (&light.block, block)].map(|(channel, mut mask)| {
        (0..mask.count_ones()).map(move |_| {
            let slot = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if slot == top {
                &*OPEN_SKY
            } else {
                channel.section(slot - 1).expect("present slot has a layer")
            }
        })
    });
    (masks, layers)
}

fn write_varint(buf: &mut Vec<u8>, value: i32) {
    let mut v = value as u32;
    loop {
        if v & !0x7F == 0 {
            buf.push(v as u8);
            return;
        }
        buf.push((v as u8 & 0x7F) | 0x80);
        v >>= 7;
    }
}

// -------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------

#[cfg(test)]
#[path = "wire_palette_tests.rs"]
mod palette_tests;

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "wire_privacy_tests.rs"]
mod privacy_tests;

#[cfg(test)]
#[path = "wire_registry_privacy_tests.rs"]
mod registry_privacy_tests;
