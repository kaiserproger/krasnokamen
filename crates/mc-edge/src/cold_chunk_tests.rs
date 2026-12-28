//! Cold canonical frames, before any adjacent-version translation.
use super::*;
use crate::chunks::{
    EncodeInputs, TEST_MOTION_BLOCKING, encode_chunk_frame, encode_chunk_packet_with_sections,
};
use crate::plan::{PlannedPacket, fill_chunk_packets};
use mc_protocol::frame::{Compression, encode_frame};
use mc_protocol::packets::play::LightData;
use mc_world::ChunkGenerator;
use mc_world::chunk::{ChestBlockEntity, ChunkGeometry, Heightmap};

fn inputs(f: &Fixture) -> EncodeInputs<'_> {
    EncodeInputs {
        biomes: &f.biomes,
        blocks: &f.blocks,
        motion_blocking: &TEST_MOTION_BLOCKING,
        block_entity_types: &f.block_entity_types,
    }
}

fn owned_frame(packet: &LevelChunkWithLight) -> (Vec<u8>, bytes::Bytes) {
    let mut body = Vec::new();
    packet.encode(&mut body).unwrap();
    let frame = encode_frame(LevelChunkWithLight::ID, &body, Compression::Threshold(256)).unwrap();
    (body, frame)
}

#[test]
fn reuse_after_failed_biome_keeps_only_current_light_and_public_entities() {
    let f = fixture();
    let mut chunk = Chunk::empty_with_geometry(
        ChunkPos { x: -1, z: 1 },
        f.id("air"),
        f.biomes.entries[0].clone(),
        ChunkGeometry::new(16, 496).unwrap(),
    );
    chunk.has_skylight = true;
    let mut mixed = LightSection::uniform(0);
    mixed.set(4095, 13);
    chunk.section_lights[30].block = Some(mixed);
    chunk.section_lights[0].sky = Some(LightSection::uniform(0x35));
    let pos = BlockPos {
        x: -3,
        y: 41,
        z: 25,
    };
    chunk.set_block(13, pos.y, 9, f.id("chest")).unwrap();
    let mut chest = ChestBlockEntity::default();
    chest.slots[0].count = 13;
    chest.slots[0].item_id = 91;
    chunk.chests.insert(pos, chest);
    chunk
        .heightmaps
        .insert("WORLD_SURFACE".into(), Heightmap::zeroed());
    let mut scratch = Vec::new();
    for mode in 0..4 {
        match mode {
            1 => chunk.has_skylight = false,
            2 => chunk.section_lights.fill(SectionLight::default()),
            3 => chunk.section_lights[1].block = Some(LightSection::uniform(0)),
            _ => {}
        }
        let unknown = crate::chunks::test_biome_registry(&[]);
        let failed = encode_chunk_frame(
            &mut scratch,
            chunk.pos,
            &chunk,
            EncodeInputs {
                biomes: &unknown,
                ..inputs(&f)
            },
            &[],
        );
        assert!(matches!(
            failed
                .unwrap_err()
                .downcast_ref::<mc_world::wire::WireError>(),
            Some(mc_world::wire::WireError::UnknownBiome(_))
        ));
        let frame = encode_chunk_frame(&mut scratch, chunk.pos, &chunk, inputs(&f), &[]).unwrap();
        let owned = encode_chunk_packet_with_sections(chunk.pos, &chunk, inputs(&f), &[]).unwrap();
        assert_eq!(frame, owned_frame(&owned).1);
        let mut wire = bytes::BytesMut::from(frame.as_ref());
        let raw = mc_protocol::frame::try_decode_frame(&mut wire, Compression::Threshold(256))
            .unwrap()
            .unwrap();
        assert!(wire.is_empty());
        let mut body = raw.body.as_ref();
        let packet = LevelChunkWithLight::decode(&mut body).unwrap();
        assert!(body.is_empty());
        assert_eq!(packet.block_entities.len(), 1);
        assert_eq!(packet.block_entities[0].nbt, mc_nbt::Tag::Compound(vec![]));
        let light = packet.light;
        if mode == 0 {
            assert_eq!(light.sky_y_mask, [1 << 32 | 2]);
            assert_eq!(light.sky_updates, [vec![0x35; 2048], vec![0xff; 2048]]);
        } else {
            assert!(light.sky_updates.is_empty());
        }
        if mode < 2 {
            assert_eq!(light.block_y_mask, [1 << 31]);
            assert_eq!(light.block_updates[0][2047], 0xd0);
        } else if mode == 2 {
            assert_eq!(light, LightData::empty());
        } else {
            assert_eq!(light.empty_block_y_mask, [(1 << 33) - 1]);
            assert_eq!(light.empty_sky_y_mask, [(1 << 33) - 1]);
        }
    }
}

#[test]
fn generated_cold_cache_matches_owned_frames_for_overlapping_viewers() {
    let mut f = fixture();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    f.biomes = mc_data::load(&root)
        .unwrap()
        .registry("worldgen/biome")
        .unwrap()
        .clone();
    let blocks =
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap();
    let mut generator = mc_worldgen::TerrainGenerator::new(813, Arc::new(blocks));
    generator.load_vanilla_worldgen(&root).unwrap();
    let mut workspace = mc_world::light::LightWorkspace::new();
    let mut columns = Vec::new();
    for (x, z) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
        let mut chunk = generator.generate(ChunkPos { x, z });
        let mut neighbours = [[None; 3]; 3];
        neighbours[1][1] = Some(&chunk);
        let baked = mc_world::light::compute_chunk_light_in(&mut workspace, neighbours, &f.light);
        for (index, section) in chunk.section_lights.iter_mut().enumerate() {
            section.sky = baked.sky.section(index).cloned();
            section.block = baked.block.section(index).cloned();
        }
        columns.push((1, chunk));
    }
    let output = tick(1, resident(columns), vec![]);
    let chunks = &output.snapshot.chunks;
    let policy = Arc::new(f.policy(true, true));
    let mut cache = ChunkPacketCache::with_anti_xray(Some(policy.clone()));
    let mut planned = [ConnectionId(1), ConnectionId(2)].map(|connection| {
        let packets = chunks
            .iter()
            .map(|c| PlannedPacket {
                connection,
                id: LevelChunkWithLight::ID,
                reliable: false,
                data: bytes::Bytes::new(),
                chunk: Some((c.pos.x, c.pos.z)),
                chunk_dimension: Dimension::Overworld,
            })
            .collect();
        (connection, packets)
    });
    assert!(fill_chunk_packets(&output, &mut planned, &f.registries(), &mut cache).is_empty());
    for (index, c) in chunks.iter().enumerate() {
        let hidden = policy.hide(Dimension::Overworld, &Surroundings::of(chunks, c));
        let owned =
            encode_chunk_packet_with_sections(c.pos, &c.chunk, inputs(&f), &hidden).unwrap();
        let (body, expected) = owned_frame(&owned);
        let actual = &planned[0].1[index].data;
        assert_eq!(actual, &expected, "column {:?}", c.pos);
        assert_eq!(
            actual.as_ptr(),
            planned[1].1[index].data.as_ptr(),
            "both viewers share one frame"
        );
        let layers = owned.light.sky_updates.len() + owned.light.block_updates.len();
        eprintln!(
            "column={:?} sections={} layers={} body={} compressed_frame={} hidden_sections={}",
            c.pos,
            owned.data.len(),
            layers,
            body.len(),
            actual.len(),
            hidden.iter().flatten().count()
        );
    }
}
