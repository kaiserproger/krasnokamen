//! Chunk packet assembly: snapshot chunk -> `LevelChunkWithLight`.
//!
//! Thin lift over [`mc_world::wire`]: chunk-data blob, client heightmaps,
//! block-entity sidecars (resolved through the block-entity-type registry),
//! and authoritative baked light from the core snapshot.

use mc_data::{Identifier, Registry};
use mc_protocol::packets::play::{BlockEntityInfo, ChunkHeightmap, LevelChunkWithLight, LightData};
use mc_world::BlockRegistry;
use mc_world::chunk::{Chunk, ChunkPos};

/// Registries needed to encode a resident chunk.
pub struct EncodeInputs<'a> {
    /// `worldgen/biome` registry.
    pub biomes: &'a Registry,
    /// Block table.
    pub blocks: &'a BlockRegistry,
    /// Rain-blocking states from the same tags sent at Configuration.
    pub motion_blocking: &'a mc_world::wire::MotionBlocking,
    /// Block-entity type table.
    pub block_entity_types: &'a mc_data::block_entity_types::BlockEntityTypeRegistry,
}

/// Assemble one full chunk packet from a resident snapshot chunk.
///
/// Records with unknown block-entity type names are skipped (never fail a
/// chunk send on one bad sidecar).
pub fn encode_chunk_packet(
    pos: ChunkPos,
    chunk: &Chunk,
    inputs: EncodeInputs<'_>,
) -> Result<LevelChunkWithLight, mc_world::wire::WireError> {
    encode_chunk_packet_with_sections(pos, chunk, inputs, &[])
}

/// [`encode_chunk_packet`] with some block sections replaced on the wire
/// (anti-xray's rock stand-ins; see [`mc_world::wire::encode_chunk_data_with_sections`]).
pub fn encode_chunk_packet_with_sections(
    pos: ChunkPos,
    chunk: &Chunk,
    inputs: EncodeInputs<'_>,
    sections: &[Option<mc_world::ChunkSection>],
) -> Result<LevelChunkWithLight, mc_world::wire::WireError> {
    let data = mc_world::wire::encode_chunk_data_with_sections(
        chunk,
        inputs.biomes,
        inputs.blocks,
        sections,
    )?;
    let (heightmaps, block_entities) = sidecars(chunk, &inputs, sections);
    Ok(LevelChunkWithLight {
        chunk_x: pos.x,
        chunk_z: pos.z,
        heightmaps,
        data,
        block_entities,
        light: crate::light::chunk_light(chunk),
    })
}

/// The shared cache needs a frame, not an owned packet. Write sections and
/// light once, directly into the job's contiguous zlib input.
pub(crate) fn encode_chunk_frame(
    scratch: &mut Vec<u8>,
    pos: ChunkPos,
    chunk: &Chunk,
    inputs: EncodeInputs<'_>,
    sections: &[Option<mc_world::ChunkSection>],
) -> anyhow::Result<bytes::Bytes> {
    let (heightmaps, block_entities) = sidecars(chunk, &inputs, sections);
    LevelChunkWithLight::encode_frame(
        scratch,
        mc_protocol::frame::Compression::Threshold(256),
        (pos.x, pos.z),
        &heightmaps,
        &block_entities,
        |buf| {
            mc_world::wire::append_chunk_data_with_sections(
                buf,
                chunk,
                inputs.biomes,
                inputs.blocks,
                sections,
            )?;
            Ok(())
        },
        |buf| {
            let baked = crate::light::baked_light(chunk);
            let layers = baked
                .as_ref()
                .map(|light| mc_world::wire::chunk_light_layers(light, chunk.has_skylight));
            LightData::encode_baked(buf, layers, mc_world::chunk::LightSection::append_to)
        },
    )
}

fn sidecars(
    chunk: &Chunk,
    inputs: &EncodeInputs<'_>,
    sections: &[Option<mc_world::ChunkSection>],
) -> (Vec<ChunkHeightmap>, Vec<BlockEntityInfo>) {
    let heightmaps = mc_world::wire::client_heightmaps(chunk, inputs.motion_blocking, sections)
        .into_iter()
        .map(|h| ChunkHeightmap {
            type_id: h.type_id,
            data: h.data,
        })
        .collect();
    let block_entities = mc_world::wire::client_block_entities(chunk, inputs.blocks)
        .into_iter()
        .filter_map(|record| {
            let type_id = inputs.block_entity_types.id_of(&record.type_name)?;
            let packed_xz =
                ((record.pos.x.rem_euclid(16) as u8) << 4) | record.pos.z.rem_euclid(16) as u8;
            Some(BlockEntityInfo {
                packed_xz,
                y: record.pos.y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                type_id: i32::try_from(type_id).ok()?,
                nbt: record.nbt,
            })
        })
        .collect();
    (heightmaps, block_entities)
}

/// Biome registry probe used by tests: a `worldgen/biome` registry over the
/// given names in order.
#[must_use]
pub fn test_biome_registry(names: &[&str]) -> Registry {
    Registry {
        id: Identifier::parse("minecraft:worldgen/biome").expect("static id parses"),
        entries: names
            .iter()
            .map(|n| Identifier::parse(*n).expect("static id parses"))
            .collect(),
    }
}

#[cfg(test)]
pub(crate) static TEST_MOTION_BLOCKING: std::sync::LazyLock<mc_world::wire::MotionBlocking> =
    std::sync::LazyLock::new(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
        let data = mc_data::load(&root).unwrap();
        let tags = mc_data::tags::load(&root, &data).unwrap();
        let report = mc_data::blocks::krasnokamen_required_blocks_report();
        let blocks = BlockRegistry::from_report(&report).unwrap();
        mc_world::wire::MotionBlocking::new(&blocks, &tags).unwrap()
    });

#[cfg(test)]
#[path = "chunks_tests.rs"]
mod chunks_tests;
