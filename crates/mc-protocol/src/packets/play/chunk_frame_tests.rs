use super::*;
use crate::frame::{Compression, FramingError, encode_frame};

#[test]
fn chunk_frame_uses_shortest_section_prefix_and_preserves_framing() {
    let mut scratch = Vec::new();
    let mut packet = LevelChunkWithLight {
        chunk_x: -56,
        chunk_z: 91,
        heightmaps: vec![ChunkHeightmap {
            type_id: ChunkHeightmap::WORLD_SURFACE,
            data: vec![i64::MIN, 123],
        }],
        data: Vec::new(),
        block_entities: vec![BlockEntityInfo {
            packed_xz: 0x91,
            y: -62,
            type_id: 142,
            nbt: Tag::Compound(vec![("a".into(), Tag::Int(42))]),
        }],
        light: LightData::empty(),
    };
    // Grow, reject, then shrink across every width of the data length.
    for len in [
        0,
        127,
        128,
        16_383,
        16_384,
        MAX_CHUNK_DATA_LEN,
        MAX_CHUNK_DATA_LEN + 1,
        1,
    ] {
        packet.data.resize(len, 0x9a);
        let mut body = Vec::new();
        let encoded = packet.encode(&mut body);
        for compression in [
            Compression::Disabled,
            Compression::Threshold(256),
            Compression::Threshold(0).with_level(6),
        ] {
            let frame = LevelChunkWithLight::encode_frame::<FramingError>(
                &mut scratch,
                compression,
                (packet.chunk_x, packet.chunk_z),
                &packet.heightmaps,
                &packet.block_entities,
                |buf| {
                    buf.extend_from_slice(&packet.data);
                    Ok(())
                },
                |buf| packet.light.encode(buf),
            );
            if len > MAX_CHUNK_DATA_LEN {
                assert!(
                    matches!(frame, Err(FramingError::Codec(CodecError::StringTooLong { len: got, max: MAX_CHUNK_DATA_LEN })) if got == len)
                );
            } else if len == MAX_CHUNK_DATA_LEN && compression == Compression::Disabled {
                assert!(matches!(frame, Err(FramingError::FrameTooLarge { .. })));
            } else {
                assert!(encoded.is_ok());
                let expected = encode_frame(LevelChunkWithLight::ID, &body, compression).unwrap();
                assert_eq!(frame.unwrap(), expected, "len={len}, {compression:?}");
            }
        }
    }
}

#[test]
fn chunk_frame_rejects_short_and_oversize_baked_layers() {
    for len in [2047, 2049] {
        let mut scratch = Vec::new();
        let result = LightData::encode_baked(
            &mut scratch,
            Some(([2, 0, 5, 7], [0..1, 0..0])),
            |_, buf| buf.resize(buf.len() + len, 0xa5),
        );
        match result.unwrap_err() {
            CodecError::Underflow {
                needed: 2048,
                available: 2047,
            } => assert_eq!(len, 2047),
            CodecError::StringTooLong {
                len: 2049,
                max: 2048,
            } => assert_eq!(len, 2049),
            error => panic!("unexpected layer error: {error}"),
        }
    }
}
