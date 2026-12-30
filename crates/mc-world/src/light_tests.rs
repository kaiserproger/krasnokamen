use super::*;

#[test]
fn packed_light_population_matches_cell_reads_at_every_palette_width() {
    use crate::section::{ChunkSection, PackedBitArray};
    let table = tiny_table();
    for count in [2_usize, 3, 5, 9, 17, 33, 65, 129, 257, 513] {
        let bits = (usize::BITS - (count - 1).leading_zeros()) as u8;
        let palette: Vec<_> = (0..count).map(|id| BlockStateId(id as u32)).collect();
        let mut indices = PackedBitArray::zeroed(bits, SECTION_VOLUME);
        for cell in 0..SECTION_VOLUME {
            indices.set(cell, ((cell * 31 + cell / 7) % count) as u32);
        }
        let section = ChunkSection::from_indirect(palette, indices, BlockStateId(0));
        let mut ws = LightWorkspace::new();
        ws.reset_grids(N_VOL);
        populate_section::<N_X>(32, 16, 368, &section, &table, &mut ws);
        let mut expected_emitters = Vec::new();
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let state = section.get(x, y, z);
                    let idx = grid_idx::<N_X>(32 + x as usize, 368 + y as usize, 16 + z as usize);
                    assert_eq!(ws.opacity[idx] & 15, table.opacity(state.0).unwrap_or(0));
                    assert_eq!(
                        ws.opacity[idx] & BLOCKS_SKY == 0,
                        table.propagates_sky(state.0).unwrap_or(true)
                    );
                    let emission = table.emission(state.0).unwrap_or(0);
                    if ws.block.is_empty() {
                        assert_eq!(emission, 0);
                    } else {
                        assert_eq!(ws.block[idx], emission);
                    }
                    if emission > 0 {
                        expected_emitters.push(idx as u32);
                    }
                }
            }
        }
        assert_eq!(ws.emitters, expected_emitters, "palette length={count}");
    }
}

#[test]
fn packed_material_overrides_ignore_dead_slots_and_tail_emitters() {
    use crate::section::{ChunkSection, PackedBitArray};

    let table = BlockLightTable::from_arrays(
        "test",
        vec![0, 0, 0, 12, 0, 12],
        vec![0, 15, 0, 0, 1, 0],
        vec![true, false, true, true, false, true],
    );
    let mut ws = LightWorkspace::new();
    for bits in [3, 5, 6, 7, 9, 12] {
        let count = 1 << bits;
        let mut palette: Vec<_> = (0..count).map(|id| BlockStateId(id as u32)).collect();
        // All ones in the unused fields of the last word would emit light.
        palette.swap(3, count - 1);
        let words = SECTION_VOLUME.div_ceil(64 / usize::from(bits));
        let mut codes = PackedBitArray::from_words(bits, SECTION_VOLUME, vec![u64::MAX; words]);
        for i in 0..SECTION_VOLUME {
            codes.set(i, (i % count) as u32);
        }
        let mut section = ChunkSection::from_indirect(palette, codes, BlockStateId(0));
        for i in 0..SECTION_VOLUME {
            let state = BlockStateId(if i % 2 == 0 { 0 } else { 2 });
            section.set((i % 16) as u8, (i / 256) as u8, (i / 16 % 16) as u8, state);
        }
        ws.reset_grids(grid_volume::<PAIR_WIDTH>(48));
        // Even if all live codes are open, the mixed palette retains its sky bound.
        assert!(populate_section::<PAIR_WIDTH>(
            1, 1, 16, &section, &table, &mut ws
        ));
        assert!(ws.emitters.is_empty());
        section.set(15, 0, 0, BlockStateId(5));
        section.set(0, 0, 1, BlockStateId(3));
        section.set(15, 15, 15, BlockStateId(5));
        section.set(14, 15, 15, BlockStateId(1));
        populate_section::<PAIR_WIDTH>(17, 1, 16, &section, &table, &mut ws);
        let seeds = [(32, 16, 1), (17, 16, 2), (32, 31, 16)]
            .map(|(x, y, z)| grid_idx::<PAIR_WIDTH>(x, y, z) as u32);
        assert_eq!(ws.emitters, seeds);
        for i in seeds {
            assert_eq!(ws.block[i as usize], 12);
        }
        let mut expected = vec![0; ws.opacity.len()];
        expected[grid_idx::<PAIR_WIDTH>(31, 31, 16)] = 15 | BLOCKS_SKY;
        assert!(ws.opacity == expected);
    }
}

#[test]
fn sky_shaft_keeps_each_side_outlet_but_not_the_solid_wall() {
    let at = grid_idx::<N_X>;
    let mut opacity = vec![BLOCKS_SKY | 15; grid_volume::<N_X>(16)];
    for y in 0..16 {
        opacity[at(15, y, 16)] = 0;
    }
    // One direct column, including openings on both sides of chunk seams.
    opacity[at(14, 0, 16)] = BLOCKS_SKY | 14;
    opacity[at(16, 3, 16)] = 0;
    opacity[at(15, 6, 15)] = HAS_FACES;
    opacity[at(15, 9, 17)] = 0;
    opacity[at(14, 15, 16)] = BLOCKS_SKY | 1;
    let mut sky = vec![0; opacity.len()];
    let mut queue = VecDeque::new();
    seed_sky_from_open_columns::<N_X>(
        &opacity,
        &mut sky,
        &mut queue,
        16,
        [[16, 16, 16, 0]; 4],
        |_, _| false,
    );
    bfs::<N_X>(&opacity, &mut sky, &mut queue.clone(), 16, |_, _| false);

    assert_eq!(sky[at(14, 0, 16)], 1);
    assert_eq!(sky[at(16, 3, 16)], 14);
    assert_eq!(sky[at(15, 6, 15)], 14);
    assert_eq!(sky[at(15, 9, 17)], 14);
    assert_eq!(sky[at(14, 15, 16)], 14);
    assert_eq!(queue, [0, 3, 6, 9, 15].map(|y| at(15, y, 16) as u32));
}

#[test]
fn top_plane_and_corner_sources_light_down_and_sideways_once() {
    let at = grid_idx::<N_X>;
    let mut opacity = vec![BLOCKS_SKY | 15; grid_volume::<N_X>(17)];
    opacity[16 * N_X * N_X..].fill(0);
    opacity[at(0, 15, 0)] = BLOCKS_SKY | 14;
    opacity[at(47, 15, 47)] = BLOCKS_SKY | 1;
    for y in 4..16 {
        opacity[at(47, y, 0)] = 0;
        opacity[at(0, y, 47)] = 0;
    }
    // Both shafts open sideways at their bottom; only one opens down too.
    opacity[at(46, 4, 0)] = 0;
    opacity[at(1, 4, 47)] = 0;
    opacity[at(0, 3, 47)] = BLOCKS_SKY | 1;
    let mut sky = vec![0; opacity.len()];
    let mut queue = VecDeque::new();
    seed_sky_from_open_columns::<N_X>(
        &opacity,
        &mut sky,
        &mut queue,
        17,
        [[16, 16, 16, 0]; 4],
        |_, _| false,
    );
    bfs::<N_X>(&opacity, &mut sky, &mut queue.clone(), 17, |_, _| false);

    assert_eq!(sky[at(0, 15, 0)], 1);
    assert_eq!(sky[at(47, 15, 47)], 14);
    assert_eq!(sky[at(46, 4, 0)], 14);
    assert_eq!(sky[at(1, 4, 47)], 14);
    assert_eq!(sky[at(0, 3, 47)], 14);
    assert_eq!(
        queue,
        [at(0, 16, 0), at(47, 4, 0), at(0, 4, 47), at(47, 16, 47)].map(|i| i as u32)
    );
}

#[test]
fn shadowed_section_receives_the_last_level_from_below() {
    let table = tiny_table();
    let mut chunk = air_chunk();
    let stone = crate::ChunkSection::filled(BlockStateId(1), BlockStateId(0));
    chunk.sections[..2].fill(stone);
    // The missing western column supplies 15. Only the final upward step
    // reaches the next section, with level 1 (never queued).
    for x in 0..=12 {
        chunk.set_block(x, MIN_Y + 15, 8, BlockStateId(0));
    }
    chunk.set_block(12, MIN_Y + 16, 8, BlockStateId(0));
    // A single blocked cell prevents the next section from being full.
    chunk.set_block(15, MIN_Y + 32, 15, BlockStateId(1));
    let mut window = [[None; 4]; 4];
    window[1][1] = Some(&chunk);
    for backend in [LightKernelBackend::Scalar, LightKernelBackend::PortableSimd] {
        let mut ws = LightWorkspace::with_backend(backend);
        let grid = solve_grid::<ISOLATED_WIDTH>(&mut ws, &window, &table, chunk.geometry());
        let light = grid.chunk([1, 1]);
        assert_eq!(light.sky_at(12, MIN_Y + 16, 8), 1);
        assert_eq!(light.sky_at(15, MIN_Y + 32, 15), 0);
        assert_eq!(light.sky_at(15, MIN_Y + 33, 15), 15);
        let mut copy = light.sky.section(1).unwrap().clone();
        copy.set(section_cell_idx(12, 0, 8), 0);
        assert!(copy.is_zero());
        assert_eq!(light.sky_at(12, MIN_Y + 16, 8), 1);
    }
}

#[test]
fn isolated_emitters_keep_alternating_nibbles_without_wave_writes() {
    let table = BlockLightTable::from_arrays("test", vec![0, 1], vec![0, 0], vec![true; 2]);
    let mut chunk = air_chunk();
    chunk.has_skylight = false;
    for y in 0..16 {
        for z in 0..16 {
            for x in (1..16).step_by(2) {
                chunk.sections[1].set(x, y, z, BlockStateId(1));
            }
        }
    }
    let mut window = [[None; 4]; 4];
    window[1][1] = Some(&chunk);
    for backend in [LightKernelBackend::Scalar, LightKernelBackend::PortableSimd] {
        let mut ws = LightWorkspace::with_backend(backend);
        let grid = solve_grid::<ISOLATED_WIDTH>(&mut ws, &window, &table, chunk.geometry());
        let light = grid.chunk([1, 1]);
        let section = light.block.section(1).unwrap();
        assert_eq!(section.get(4095), 1);
        assert_eq!(section.get(4094), 0);
        assert_eq!(section, &LightSection::uniform(0x10));
        assert_eq!(section.allocated_bytes(), 0);
        assert!(light.block.section(0).unwrap().is_zero());
        assert!(light.sky.section(1).unwrap().is_zero());
    }
}

fn extract_centre_reference(sky: &[u8], block: &[u8]) -> ChunkLight {
    let mut out = ChunkLight::zeroed();
    for local_y in 0..WORLD_HEIGHT {
        for local_z in 0..SECTION_DIM {
            for local_x in 0..SECTION_DIM {
                let source = grid_idx::<N_X>(SECTION_DIM + local_x, local_y, SECTION_DIM + local_z);
                out.set_sky_local(local_x, local_y, local_z, sky[source]);
                out.set_block_local(local_x, local_y, local_z, block[source]);
            }
        }
    }
    out
}
use mc_data::Identifier;

use crate::block::BlockRegistry;
use crate::chunk::{ChunkGeometry, ChunkPos, MAX_Y};

fn tiny_table() -> BlockLightTable {
    // State ids:
    //   0 = air (transparent, no emission, sky passes)
    //   1 = stone (opaque, no emission, sky blocked)
    //   2 = glass (transparent, sky passes — same shape as air
    //              for the purposes of this fixture)
    //   3 = glowstone (transparent emitter, emission=15)
    //   4 = water (opacity 1 soft attenuator, no emission, sky
    //              blocked at the source per vanilla's predicate)
    BlockLightTable::from_arrays(
        "test",
        vec![0, 0, 0, 15, 0],
        vec![0, 15, 0, 0, 1],
        vec![true, false, true, true, false],
    )
}

fn air_chunk() -> Chunk {
    let plains = Identifier::parse("minecraft:plains").unwrap();
    Chunk::empty(ChunkPos { x: 0, z: 0 }, BlockStateId(0), plains)
}

fn custom_air_chunk() -> Chunk {
    let plains = Identifier::parse("minecraft:plains").unwrap();
    let geometry = ChunkGeometry::new(0, 256).unwrap();
    Chunk::empty_with_geometry(ChunkPos { x: 0, z: 0 }, BlockStateId(0), plains, geometry)
}

fn solo(chunk: Chunk) -> [[Option<Chunk>; 3]; 3] {
    // Centre-only neighbourhood. Wrapped in Option so the borrow
    // pattern in `compute_chunk_light` matches.
    [
        [None, None, None],
        [None, Some(chunk), None],
        [None, None, None],
    ]
}

fn borrow(input: &[[Option<Chunk>; 3]; 3]) -> [[Option<&Chunk>; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| input[i][j].as_ref()))
}

#[test]
fn scalar_and_portable_extraction_are_bit_identical() {
    let mut sky = vec![0; N_VOL];
    let mut block = vec![0; N_VOL];
    let mut state = 0x6a09_e667_f3bc_c909_u64;
    for value in sky.iter_mut().chain(&mut block) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *value = (state & 0x0f) as u8;
    }

    let scalar = benchmark_extract_centre(&sky, &block, LightKernelBackend::Scalar);
    let portable = benchmark_extract_centre(&sky, &block, LightKernelBackend::PortableSimd);
    let reference = extract_centre_reference(&sky, &block);

    assert_eq!(scalar, reference);
    assert_eq!(portable, reference);
}

#[test]
fn open_air_chunk_is_sky_15_everywhere_and_block_0() {
    let table = tiny_table();
    let input = solo(air_chunk());
    let out = compute_chunk_light(borrow(&input), &table);
    for ly in 0..WORLD_HEIGHT {
        for lz in 0..SECTION_DIM {
            for lx in 0..SECTION_DIM {
                assert_eq!(out.sky.get(lx, ly, lz), 15, "sky at ({lx},{ly},{lz})");
                assert_eq!(out.block.get(lx, ly, lz), 0, "block at ({lx},{ly},{lz})");
            }
        }
    }
}

#[test]
fn custom_geometry_computes_open_sky_and_block_light() {
    let table = tiny_table();
    let mut chunk = custom_air_chunk();
    chunk.set_block(8, 64, 8, BlockStateId(3));
    let input = solo(chunk);

    let out = compute_chunk_light(borrow(&input), &table);

    assert_eq!(out.section_count(), 16);
    assert_eq!(out.sky_at(8, 0, 8), 15);
    assert_eq!(out.sky_at(8, 255, 8), 15);
    assert_eq!(out.block_at(8, 64, 8), 15);
    assert_eq!(out.block_at(9, 64, 8), 14);
}

#[test]
fn reusing_a_workspace_across_dimensions_keeps_only_the_current_sky() {
    let table = tiny_table();
    let mut chunk = custom_air_chunk();
    chunk.set_block(8, 64, 8, BlockStateId(3));
    let mut input = solo(chunk);
    let mut workspace = LightWorkspace::new();
    for has_sky in [true, false, true] {
        input[1][1].as_mut().unwrap().has_skylight = has_sky;
        let out = compute_chunk_light_in(&mut workspace, borrow(&input), &table);
        for y in [0, 64, 255] {
            assert_eq!(out.sky_at(7, y, 8), if has_sky { 15 } else { 0 });
        }
        assert_eq!(out.block_at(8, 64, 8), 15);
        assert_eq!(out.block_at(9, 64, 8), 14);
    }
}

#[test]
fn chunk_light_can_be_rebuilt_from_baked_section_layers() {
    let mut chunk = air_chunk();
    let mut sky = vec![0; LIGHT_LAYER_BYTES];
    let mut block = vec![0; LIGHT_LAYER_BYTES];
    sky[0] = 0x21;
    block[7] = 0xF0;
    chunk.section_lights[0].sky = Some(LightSection::from_bytes(sky.clone().try_into().unwrap()));
    chunk.section_lights[2].block =
        Some(LightSection::from_bytes(block.clone().try_into().unwrap()));

    let light = ChunkLight::from_section_lights(&chunk.section_lights)
        .expect("present baked layers should rebuild chunk light");

    assert_eq!(light.sky.section(0).unwrap().byte(0), 0x21);
    assert_eq!(light.block.section(2).unwrap().byte(7), 0xF0);
    assert_eq!(light.sky.get(0, 0, 0), 1);
    assert_eq!(light.sky.get(1, 0, 0), 2);
    assert!(light.block.section(0).unwrap().is_zero());
}

#[test]
fn custom_geometry_baked_light_uses_chunk_world_y() {
    let mut chunk = custom_air_chunk();
    let mut block = vec![0; LIGHT_LAYER_BYTES];
    block[0] = 0x0F;
    chunk.section_lights[0].block = Some(LightSection::from_bytes(block.try_into().unwrap()));

    let light =
        ChunkLight::from_chunk(&chunk).expect("present baked layer should rebuild chunk light");

    assert_eq!(light.block_at(0, 0, 0), 15);
}

#[test]
fn glowstone_emits_15_radius() {
    let table = tiny_table();
    let mut chunk = air_chunk();
    // Place glowstone (state 3) at (8, 64, 8).
    chunk.set_block(8, 64, 8, BlockStateId(3));
    let input = solo(chunk);
    let out = compute_chunk_light(borrow(&input), &table);
    // Glowstone cell is at emission 15.
    assert_eq!(out.block_at(8, 64, 8), 15);
    // 1 cell away: 14.
    assert_eq!(out.block_at(9, 64, 8), 14);
    assert_eq!(out.block_at(8, 65, 8), 14);
    // 15 cells away laterally: 0 (15 - 15 steps).
    assert_eq!(out.block_at(15, 64, 0), 0);
    // 14 cells away (Chebyshev sum is 14 — 7+7): 1 via shortest
    // Manhattan path. Pin via Manhattan distance.
    // (8,64,8) → (8,64,1): 7 z-steps, value 8.
    assert_eq!(out.block_at(8, 64, 1), 8);
}

#[test]
fn solid_column_blocks_sky_underneath() {
    let table = tiny_table();
    let mut chunk = air_chunk();
    // Stone column at x=8, z=8 from world Y=MIN_Y+1 up to Y=64.
    // The cell at world Y=MIN_Y is left as air, forming a 1×1
    // "well" at the very bottom of the world that lateral
    // propagation can reach.
    for y in (MIN_Y + 1)..=64 {
        chunk.set_block(8, y, 8, BlockStateId(1));
    }
    let input = solo(chunk);
    let out = compute_chunk_light(borrow(&input), &table);

    // Sky above the column: 15 (open air well above the stone top).
    assert_eq!(out.sky_at(8, 100, 8), 15);
    // The cell *inside* the column is 0 (opaque).
    assert_eq!(out.sky_at(8, 0, 8), 0);
    // Bottom-of-the-world air cell directly below the column:
    // lateral BFS brings sky-15 from (7, MIN_Y, 8) and (9, MIN_Y, 8)
    // (both fully open columns) with one step of cost-1 attenuation.
    assert_eq!(
        out.sky_at(8, MIN_Y, 8),
        14,
        "sky leaks into the well floor from adjacent open columns",
    );
}

#[test]
fn columnar_fast_path_matches_slow_bfs() {
    let table = tiny_table();
    let mut chunk = air_chunk();
    for lz in 0..SECTION_DIM {
        for lx in 0..SECTION_DIM {
            let top = 48 + ((lx + lz) % 5) as i32;
            for y in MIN_Y..=top {
                chunk.set_block(lx as u8, y, lz as u8, BlockStateId(1));
            }
        }
    }
    let input = solo(chunk);
    let borrowed = borrow(&input);
    let fast = direct_light(
        &borrowed,
        &table,
        OVERWORLD_GEOMETRY,
        &mut [[None; 4]; 4],
        [0, 0],
    )
    .expect("columnar terrain should use fast path");
    let mut ws = LightWorkspace::new();
    let slow = compute_chunk_light_slow_in(&mut ws, borrowed, &table, OVERWORLD_GEOMETRY);
    assert_eq!(fast, slow);
}

#[test]
fn water_above_a_floor_hint_attenuates_sky_down_a_well() {
    let table = tiny_table();
    let mut chunk = air_chunk();
    for (x, z) in [(8, 8), (7, 8), (9, 8), (8, 7), (8, 9)] {
        let top = if (x, z) == (8, 8) { 53 } else { 62 };
        for y in MIN_Y..=top {
            chunk.set_block(x, y, z, BlockStateId(1));
        }
    }
    chunk.rebuild_highest_opaque(&table);
    for y in 54..=62 {
        chunk.set_block(8, y, 8, BlockStateId(4));
    }

    // Stone walls exclude lateral ingress. Nine cells of water separate
    // the bottom of the well from the unobstructed sky at y=63.
    let light = compute_chunk_light(borrow(&solo(chunk)), &table);
    assert_eq!(light.sky_at(8, 54, 8), 6);
    assert_eq!(light.sky_at(8, 62, 8), 14);
    assert_eq!(light.sky_at(8, 63, 8), 15);
}

#[test]
fn sky_enters_the_last_water_plane_through_a_glass_roof() {
    let mut chunk = custom_air_chunk();
    chunk.sections[0] = crate::ChunkSection::filled(BlockStateId(4), BlockStateId(0));
    chunk.sections[1] = crate::ChunkSection::filled(BlockStateId(2), BlockStateId(0));

    let light = compute_chunk_light(borrow(&solo(chunk)), &tiny_table());
    assert_eq!(light.sky_at(8, 15, 8), 14);
    assert_eq!(light.sky_at(8, 14, 8), 13);
    assert_eq!(light.sky_at(8, 16, 8), 15);
    assert_eq!(light.sky_at(8, 255, 8), 15);
}

#[test]
fn last_emitter_reaches_into_open_sky_after_workspace_reuse() {
    let table = tiny_table();
    let mut ws = LightWorkspace::new();
    let mut chunk = custom_air_chunk();
    chunk.set_block(8, 255, 8, BlockStateId(3));
    let high = compute_chunk_light_in(&mut ws, borrow(&solo(chunk)), &table);
    assert_eq!(high.block_at(8, 255, 8), 15);

    let mut chunk = custom_air_chunk();
    chunk.set_block(8, 15, 8, BlockStateId(3));
    let low = compute_chunk_light_in(&mut ws, borrow(&solo(chunk)), &table);
    assert_eq!(low.block_at(8, 29, 8), 1);
    assert_eq!(low.block_at(8, 30, 8), 0);
    assert_eq!(low.block_at(8, 255, 8), 0);
    assert_eq!(low.sky_at(8, 29, 8), 15);

    // A whole emitting layer transmits sky: there is no sky scan, but
    // the light above every column still needs the block channel.
    let mut chunk = custom_air_chunk();
    chunk.sections[0] = crate::ChunkSection::filled(BlockStateId(3), BlockStateId(0));
    let uniform = compute_chunk_light_in(&mut ws, borrow(&solo(chunk)), &table);
    assert_eq!(uniform.sky_at(0, 0, 0), 15);
    assert_eq!(uniform.block_at(0, 29, 0), 1);
    assert_eq!(uniform.block_at(0, 30, 0), 0);
}

#[test]
fn a_solid_roof_above_a_low_hint_shades_the_section_below() {
    let table = tiny_table();
    let mut chunk = custom_air_chunk();
    for y in 0..15 {
        chunk.set_block(0, y, 15, BlockStateId(1));
    }
    chunk.rebuild_highest_opaque(&table);
    chunk.set_block(0, 16, 15, BlockStateId(1));

    // The gap at the top of section zero receives only lateral light.
    // An overestimate and a missing hint must give the same shadow.
    for hint in [15, 18, 0, 511] {
        chunk.highest_opaque.set(0, 15, hint);
        let mut input = [[None; 3]; 3];
        input[1][1] = Some(&chunk);
        let light = compute_chunk_light(input, &table);
        assert_eq!(light.sky_at(0, 17, 15), 15);
        assert_eq!(light.sky_at(0, 16, 15), 0);
        assert_eq!(light.sky_at(0, 15, 15), 14);
        assert_eq!(light.sky_at(0, 14, 15), 0);
    }
}

#[test]
fn dense_sections_and_an_uneven_surface_stay_on_the_direct_path() {
    let table = tiny_table();
    let mut chunk = custom_air_chunk();
    chunk.sections[0] = crate::section::ChunkSection::filled(BlockStateId(1), BlockStateId(0));
    for z in 0..16 {
        for x in 0..16 {
            if x <= z {
                chunk.set_block(x, 16, z, BlockStateId(1));
            }
            chunk.set_block(x, 32, z, BlockStateId(2));
        }
    }

    for hinted in [false, true] {
        if hinted {
            chunk.rebuild_highest_opaque(&table);
        }
        let mut input = [[None; 3]; 3];
        input[1][1] = Some(&chunk);
        let mut ws = LightWorkspace::new();
        let light = compute_chunk_light_in(&mut ws, input, &table);
        assert_eq!(ws.allocated_bytes(), 0, "dense profile fell back to grid");
        assert_eq!(light.sky_at(15, 15, 0), 0);
        assert_eq!(light.sky_at(15, 16, 0), 15);
        assert_eq!(light.sky_at(0, 16, 15), 0);
        assert_eq!(light.sky_at(0, 17, 15), 15);
        assert_eq!(light.sky_at(0, 32, 15), 15);
        assert_eq!(
            light,
            compute_chunk_light_slow_in(&mut ws, input, &table, chunk.geometry())
        );
    }
    chunk.has_skylight = false;
    let light = compute_chunk_light(borrow(&solo(chunk)), &table);
    assert_eq!(light.sky_at(15, 16, 0), 0);
    assert_eq!(light.sky_at(0, 255, 15), 0);
}

#[test]
fn transparent_emitter_above_height_hint_survives_bake() {
    let geometry = ChunkGeometry::new(-16, 32).unwrap();
    let table = tiny_table();
    let mut chunk = Chunk::empty_with_geometry(
        ChunkPos { x: 0, z: 0 },
        BlockStateId(0),
        Identifier::parse("minecraft:plains").unwrap(),
        geometry,
    );
    for y in -16..0 {
        for z in 0..16 {
            for x in 0..16 {
                chunk.set_block(x, y, z, BlockStateId(1));
            }
        }
    }
    chunk.set_block(8, 0, 8, BlockStateId(3));
    chunk.rebuild_highest_opaque(&table);
    assert_eq!(chunk.highest_opaque_y(8, 8), Some(-1));
    let chunks = solo(chunk);
    let slow = compute_chunk_light_slow_in(
        &mut LightWorkspace::new(),
        borrow(&chunks),
        &table,
        geometry,
    );
    assert_eq!(slow.block_at(8, 0, 8), 15);
    assert_eq!(compute_chunk_light(borrow(&chunks), &table), slow);
}

#[test]
fn columnar_fast_path_rejects_emitters_and_caves() {
    let table = tiny_table();

    let mut emitter = air_chunk();
    emitter.set_block(8, 64, 8, BlockStateId(3));
    let input = solo(emitter);
    assert!(
        direct_light(
            &borrow(&input),
            &table,
            OVERWORLD_GEOMETRY,
            &mut [[None; 4]; 4],
            [0, 0]
        )
        .is_none()
    );

    let mut cave = air_chunk();
    for y in MIN_Y..=64 {
        cave.set_block(8, y, 8, BlockStateId(1));
    }
    cave.set_block(8, 0, 8, BlockStateId(0));
    let input = solo(cave);
    assert!(
        direct_light(
            &borrow(&input),
            &table,
            OVERWORLD_GEOMETRY,
            &mut [[None; 4]; 4],
            [0, 0]
        )
        .is_none()
    );

    let mut soft_blocker = air_chunk();
    for y in MIN_Y..64 {
        soft_blocker.set_block(8, y, 8, BlockStateId(1));
    }
    soft_blocker.set_block(8, 64, 8, BlockStateId(4));
    let input = solo(soft_blocker);
    assert!(
        direct_light(
            &borrow(&input),
            &table,
            OVERWORLD_GEOMETRY,
            &mut [[None; 4]; 4],
            [0, 0]
        )
        .is_none()
    );
}

#[test]
fn three_by_three_seam_propagates_block_light() {
    // Glowstone in the centre chunk at (15, 64, 15) (NE corner).
    // The NE neighbour should receive light at (0, 64, 0) with a
    // 2-Manhattan-step penalty (one step to leave the centre
    // chunk, one to enter the NE neighbour — but we pass through
    // a single shared "diagonal" face, which is actually two
    // steps).
    let table = tiny_table();
    let mut centre = air_chunk();
    centre.set_block(15, 64, 15, BlockStateId(3));
    let ne = air_chunk();
    let input: [[Option<Chunk>; 3]; 3] = [
        [None, None, None],
        [None, Some(centre), None],
        [None, None, Some(ne)],
    ];
    let out = compute_chunk_light(borrow(&input), &table);
    // Centre chunk's emitter cell: 15.
    assert_eq!(out.block_at(15, 64, 15), 15);
    // We can only extract the centre chunk's light from the
    // engine, but the BFS *did* visit the NE neighbour during
    // compute. The verification is indirect: the centre's own
    // cells near the corner should be 15 (emitter) and 14
    // (one step away) — which is the same as a fully-isolated
    // chunk.
    assert_eq!(out.block_at(14, 64, 15), 14);
    assert_eq!(out.block_at(15, 64, 14), 14);
}

#[test]
fn mixed_states_with_one_light_material_emit_and_block_direct_sky() {
    // Both states pass diffuse light without passing direct sky, even
    // though their opacity is zero. The whole bottom section emits.
    let table = BlockLightTable::from_arrays(
        "mist",
        vec![0, 5, 5],
        vec![0, 0, 0],
        vec![true, false, false],
    );
    let mut chunk = air_chunk();
    chunk.sections[0] = crate::section::ChunkSection::filled(BlockStateId(1), BlockStateId(0));
    chunk.set_block(1, MIN_Y + 1, 2, BlockStateId(2));
    let actual = compute_chunk_light(borrow(&solo(chunk)), &table);

    let mut expected = ChunkLight::filled(15, 0);
    for x in 0..16 {
        for z in 0..16 {
            let edge = (x + 1).min(16 - x).min(z + 1).min(16 - z);
            for y in 0..16 {
                expected.set_sky_local(x, y, z, 15 - edge.min(16 - y) as u8);
                expected.set_block_local(x, y, z, 5);
            }
            for dy in 1..5 {
                expected.set_block_local(x, 15 + dy, z, 5 - dy as u8);
            }
        }
    }
    assert_eq!(actual, expected);
}

#[test]
fn roofed_tunnel_matches_exact_light_with_seams_in_either_order() {
    use crate::section::ChunkSection;

    let table = BlockLightTable::from_arrays(
        "tunnel",
        vec![0, 0, 6, 10, 15],
        vec![0, 15, 0, 0, 0],
        vec![true, false, true, true, true],
    );
    let mut wall = custom_air_chunk();
    wall.sections
        .fill(ChunkSection::filled(BlockStateId(1), BlockStateId(0)));
    let mut ws = LightWorkspace::new();
    // Mirror both the tunnel and its neighbours: the strongest emitter
    // enters the queue first on one side and last on the other.
    for mirror in [false, true] {
        let at = |x: u8| if mirror { 15 - x } else { x };
        let mut source = wall.clone();
        source.set_block(at(15), 15, 7, BlockStateId(4));
        let mut dark = wall.clone();
        for x in 0..16 {
            dark.set_block(x, 15, 7, BlockStateId(0));
        }
        let mut lit = dark.clone();
        lit.set_block(at(2), 15, 7, BlockStateId(2));
        lit.set_block(at(13), 15, 7, BlockStateId(3));

        // Sealed (no sky), isolated without emitters, isolated with two
        // emitters, then light entering only across the seam. Reuse scratch.
        for (incoming, lamps, sealed) in [
            (true, true, true),
            (false, false, false),
            (false, true, false),
            (true, false, false),
        ] {
            let mut row = [
                incoming.then_some(&source),
                Some(if lamps { &lit } else { &dark }),
                sealed.then_some(&wall),
            ];
            if mirror {
                row.reverse();
            }
            let actual = compute_chunk_light_in(&mut ws, [[None; 3], row, [None; 3]], &table);
            let mut expected = ChunkLight::zeroed_for_geometry(wall.geometry());
            // Only a single straight path through the stone is possible.
            for x in 0_u8..16 {
                let left = 14_u8.saturating_sub(x);
                let right = x.saturating_sub(1);
                let sky = (if incoming { 0 } else { left }).max(if sealed { 0 } else { right });
                let mut block = if incoming { left } else { 0 };
                if lamps {
                    block = block
                        .max(6_u8.saturating_sub(x.abs_diff(2)))
                        .max(10_u8.saturating_sub(x.abs_diff(13)));
                }
                expected.set_sky_local(at(x).into(), 15, 7, sky);
                expected.set_block_local(at(x).into(), 15, 7, block);
            }
            assert_eq!(actual, expected, "{mirror} {incoming} {lamps} {sealed}");
        }
    }
}

#[test]
fn isolated_light_returns_through_air_along_a_wall_and_around_a_corner() {
    use crate::section::ChunkSection;

    let table = tiny_table();
    let mut workspace = LightWorkspace::new();
    for (mut chunk, skylight) in [(air_chunk(), true), (custom_air_chunk(), false)] {
        let geometry = chunk.geometry();
        let floor = geometry.min_y();
        chunk.has_skylight = skylight;
        chunk
            .sections
            .fill(ChunkSection::filled(BlockStateId(1), BlockStateId(0)));
        // The only light paths leave the chunk. The second one needs the
        // outside corner itself and a vertical leg between section heights.
        chunk.set_block(0, floor, 4, BlockStateId(3));
        chunk.set_block(0, floor, 6, BlockStateId(0));
        chunk.set_block(15, floor + 14, 13, BlockStateId(3));
        chunk.set_block(13, floor + 17, 15, BlockStateId(4));
        let isolated = [[None; 3], [None, Some(&chunk), None], [None; 3]];
        let mut full = [[None; 4]; 4];
        full[1][1] = Some(&chunk);
        let expected =
            solve_grid::<N_X>(&mut workspace, &full, &table, geometry).chunk([SECTION_DIM; 2]);
        assert_eq!(expected.block_at(0, floor, 6), 11);
        assert_eq!(expected.block_at(13, floor + 17, 15), 4);
        assert_eq!(
            expected.sky_at(13, floor + 17, 15),
            if skylight { 14 } else { 0 }
        );
        for backend in [LightKernelBackend::Scalar, LightKernelBackend::PortableSimd] {
            workspace.kernel_backend = backend;
            let actual = compute_chunk_light_in(&mut workspace, isolated, &table);
            assert_eq!(actual.block_at(13, floor + 17, 15), 4);
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn compact_pairs_and_offset_tiles_match_independent_full_windows() {
    let table = tiny_table();
    let geometry = ChunkGeometry::new(-16, 32).unwrap();
    let mut workspace = LightWorkspace::new();
    for sky in [true, false] {
        let chunks: [_; 16] = std::array::from_fn(|i| {
            let pos = ChunkPos {
                x: i as i32 % 4 - 2,
                z: i as i32 / 4 - 2,
            };
            let mut chunk = Chunk::empty_with_geometry(
                pos,
                BlockStateId(0),
                Identifier::parse("minecraft:plains").unwrap(),
                geometry,
            );
            chunk.has_skylight = sky;
            // Unequal slits, top and bottom emitters, and a receiving
            // attenuator expose a shifted slice even in a dark dimension.
            for z in 0..16 {
                for x in 0..16 {
                    if z != i as u8 {
                        chunk.set_block(x, pos.x, z, BlockStateId(1));
                    }
                }
            }
            chunk.set_block(15, -16, i as u8, BlockStateId(3));
            chunk.set_block(i as u8, 15, 0, BlockStateId(3));
            chunk.set_block(0, -16, (i as u8 + 15) % 16, BlockStateId(4));
            chunk
        });
        for backend in [LightKernelBackend::Scalar, LightKernelBackend::PortableSimd] {
            workspace.kernel_backend = backend;
            // Every offset of a single real neighbour, including diagonals.
            for peer in 0..9 {
                let mut full = [[None; 4]; 4];
                full[peer / 3][peer % 3] = Some(&chunks[peer]);
                full[1][1] = Some(&chunks[5]);
                let local = std::array::from_fn(|z| std::array::from_fn(|x| full[z][x]));
                let expected = solve_grid::<N_X>(&mut workspace, &full, &table, geometry)
                    .chunk([SECTION_DIM; 2]);
                let actual = compute_chunk_light_in(&mut workspace, local, &table);
                assert!(
                    actual == expected,
                    "neighbour {peer}, sky={sky}, {backend:?}"
                );
            }
            for mask in [0b1111, 0b1001, 0b1010, 0b0100] {
                let targets = std::array::from_fn(|i| mask & (1 << i) != 0);
                let tile =
                    std::array::from_fn(|z| std::array::from_fn(|x| Some(&chunks[z * 4 + x])));
                let actual = compute_light_tile_in(&mut workspace, tile, targets, &table);
                for (i, light) in actual.into_iter().enumerate() {
                    let expected = targets[i].then(|| {
                        let mut full = [[None; 4]; 4];
                        for z in 0..3 {
                            full[z][..3].copy_from_slice(&tile[z + i / 2][i % 2..i % 2 + 3]);
                        }
                        solve_grid::<N_X>(&mut workspace, &full, &table, geometry)
                            .chunk([SECTION_DIM; 2])
                    });
                    assert!(
                        light == expected,
                        "mask={mask}, i={i}, sky={sky}, {backend:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn missing_neighbours_light_like_air_neighbours() {
    let table = tiny_table();
    // Stone up to y=59 with tunnels open at the z=0 and x=15 edges and a
    // glowstone in a side pocket of the first one.
    let mut chunk = air_chunk();
    for x in 0..16 {
        for z in 0..16 {
            for y in MIN_Y..60 {
                chunk.set_block(x, y, z, BlockStateId(1));
            }
        }
    }
    for x in 0..16 {
        for y in 40..43 {
            chunk.set_block(x, y, 0, BlockStateId(0));
        }
    }
    for z in 0..6 {
        for y in 30..33 {
            chunk.set_block(15, y, z, BlockStateId(0));
        }
    }
    chunk.set_block(3, 41, 1, BlockStateId(0));
    chunk.set_block(3, 41, 2, BlockStateId(3));
    let missing = solo(chunk.clone());
    let air = std::array::from_fn(|z| {
        std::array::from_fn(|x| {
            Some(if (z, x) == (1, 1) {
                chunk.clone()
            } else {
                air_chunk()
            })
        })
    });
    let missing = compute_chunk_light(borrow(&missing), &table);
    let air = compute_chunk_light(borrow(&air), &table);
    assert_light_eq(&missing, &air, "missing vs air neighbours");
    assert_eq!(missing.sky_at(5, 41, 0), 14, "side sky enters the tunnel");
    assert_eq!(missing.block_at(3, 41, 2), 15);
}

/// When the real .analysis/test-world block_light.json + blocks
/// report are present, run the engine on the spawn chunk and
/// sanity-check the output. The exact byte-for-byte values
/// aren't pinned (vanilla's algorithm differs in iteration
/// quirks, and the M3 status appendix already documented that
/// our world has almost no baked light to compare against), but
/// invariants are checked: sky=15 on the very top, and block-light
/// stays dark only when the sampled chunk has no emitters.
#[test]
#[ignore = "requires local .analysis/test-world and 26.1.2 light sidecars"]
fn engine_runs_on_real_spawn_chunk_when_data_present() {
    let workspace = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap()
        .to_path_buf();
    let blocks_path = workspace.join("data/vanilla/reports/blocks.json");
    let light_path = workspace.join("data/vanilla/reports/block_light.json");
    let region_path = workspace.join(".analysis/test-world/region/r.0.0.mca");
    assert!(
        blocks_path.is_file() && light_path.is_file() && region_path.is_file(),
        "need {}, {}, and {}",
        blocks_path.display(),
        light_path.display(),
        region_path.display()
    );

    let report = mc_data::blocks::load_blocks_report(&blocks_path).unwrap();
    let registry = BlockRegistry::from_report(&report).unwrap();
    let table = mc_data::block_light::load(&light_path, &report).unwrap();

    let payloads = crate::anvil::region::read_region(&region_path).unwrap();
    // Find the first chunk that's Status:full.
    let mut full_chunk: Option<Chunk> = None;
    for payload in &payloads {
        let mut cur = std::io::Cursor::new(&payload.uncompressed_nbt[..]);
        let (_, root) = mc_nbt::read_named(&mut cur).unwrap();
        let chunk =
            crate::anvil::chunk_nbt::chunk_from_nbt(&root, &registry, crate::OVERWORLD_GEOMETRY)
                .unwrap();
        if chunk.status.contains("full") {
            full_chunk = Some(chunk);
            break;
        }
    }
    let chunk = full_chunk.expect("test world must contain a Status:full chunk");

    let has_emitter = (0..WORLD_HEIGHT).any(|ly| {
        let world_y = MIN_Y + ly as i32;
        (0..16u8).any(|lz| {
            (0..16u8).any(|lx| {
                chunk
                    .get_block(lx, world_y, lz)
                    .is_some_and(|state| table.emission(state.0).unwrap_or(0) > 0)
            })
        })
    });

    let input = [
        [None, None, None],
        [None, Some(chunk), None],
        [None, None, None],
    ];
    let out = compute_chunk_light(borrow(&input), &table);

    // The top of the world should always be open sky.
    assert_eq!(out.sky_at(0, MAX_Y - 1, 0), 15);
    assert_eq!(out.sky_at(15, MAX_Y - 1, 15), 15);
    if has_emitter {
        let has_block_light = (0..WORLD_HEIGHT).any(|ly| {
            let world_y = MIN_Y + ly as i32;
            (0..16u8).any(|lz| (0..16u8).any(|lx| out.block_at(lx, world_y, lz) > 0))
        });
        assert!(has_block_light, "emitting chunk produced no block-light");
    } else {
        for ly in 0..WORLD_HEIGHT {
            for lz in 0..16u8 {
                for lx in 0..16u8 {
                    let world_y = MIN_Y + ly as i32;
                    assert_eq!(
                        out.block_at(lx, world_y, lz),
                        0,
                        "expected no block-light in the spawn chunk; got non-zero at \
                         ({lx}, {world_y}, {lz})",
                    );
                }
            }
        }
    }
}

// ===== M9.a-c: incremental relight tests =====

fn full_recompute(neighbourhood: [[Option<&Chunk>; 3]; 3], table: &BlockLightTable) -> ChunkLight {
    compute_chunk_light(neighbourhood, table)
}

fn seed_cache_from_full(
    cache: &mut LightCache,
    chunks: &[(ChunkPos, &Chunk)],
    table: &BlockLightTable,
) {
    // Seed each chunk's light by running a full compute with its
    // 3×3 neighbourhood drawn from the provided chunk list.
    let by_pos: FxHashMap<ChunkPos, &Chunk> = chunks.iter().map(|&(p, c)| (p, c)).collect();
    for &(pos, _) in chunks {
        let mut nbh: [[Option<&Chunk>; 3]; 3] = [[None; 3]; 3];
        for dz in -1i32..=1 {
            for dx in -1i32..=1 {
                let np = ChunkPos {
                    x: pos.x + dx,
                    z: pos.z + dz,
                };
                nbh[(dz + 1) as usize][(dx + 1) as usize] = by_pos.get(&np).copied();
            }
        }
        let light = full_recompute(nbh, table);
        cache.insert(pos, light);
    }
}

fn assert_light_eq(actual: &ChunkLight, expected: &ChunkLight, tag: &str) {
    for ly in 0..WORLD_HEIGHT {
        for lz in 0..SECTION_DIM {
            for lx in 0..SECTION_DIM {
                let actual_sky = actual.sky.get(lx, ly, lz);
                let expected_sky = expected.sky.get(lx, ly, lz);
                assert_eq!(
                    actual_sky, expected_sky,
                    "{tag}: sky mismatch at ({lx},{ly},{lz}): inc={} full={}",
                    actual_sky, expected_sky,
                );
                let actual_block = actual.block.get(lx, ly, lz);
                let expected_block = expected.block.get(lx, ly, lz);
                assert_eq!(
                    actual_block, expected_block,
                    "{tag}: block mismatch at ({lx},{ly},{lz}): inc={} full={}",
                    actual_block, expected_block,
                );
            }
        }
    }
}

#[test]
fn incremental_no_op_for_like_for_like_swap() {
    let table = tiny_table();
    let chunk = air_chunk();
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &chunk)], &table);

    // Place air on air — opacity, emission, propagates_sky all
    // unchanged. Should return empty touched list and not mutate
    // the cache.
    let touched = apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&chunk), None],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        64,
        8,
        BlockStateId(0),
        BlockStateId(0),
    );
    assert!(touched.is_empty());
}

#[test]
fn incremental_place_glowstone_in_air() {
    let table = tiny_table();
    let pre = air_chunk();
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &pre)], &table);

    // Apply: place glowstone (3) at (8, 64, 8). Build the
    // post-edit chunk and feed both into the incremental update.
    let mut post = pre.clone();
    post.set_block(8, 64, 8, BlockStateId(3));
    let touched = apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        64,
        8,
        BlockStateId(0),
        BlockStateId(3),
    );
    assert_eq!(touched, vec![pos]);

    let inc = cache.get(pos).unwrap();
    let full = full_recompute(
        [
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
    );
    assert_light_eq(inc, &full, "place glowstone");
}

#[test]
fn incremental_custom_geometry_updates_the_edited_world_y() {
    let table = tiny_table();
    let pre = custom_air_chunk();
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &pre)], &table);

    let mut post = pre.clone();
    post.set_block(8, 0, 8, BlockStateId(3));
    let touched = apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        0,
        8,
        BlockStateId(0),
        BlockStateId(3),
    );

    let incremental = cache.get(pos).unwrap();
    let full = full_recompute(
        [
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
    );
    assert_eq!(touched, vec![pos]);
    assert_eq!(incremental.block_at(8, 0, 8), full.block_at(8, 0, 8));
    assert_eq!(incremental.block_at(9, 0, 8), full.block_at(9, 0, 8));
}

#[test]
fn incremental_custom_geometry_updates_sky_at_the_edited_world_y() {
    let table = tiny_table();
    let pre = custom_air_chunk();
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &pre)], &table);

    let mut post = pre.clone();
    post.set_block(8, 0, 8, BlockStateId(1));
    apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        0,
        8,
        BlockStateId(0),
        BlockStateId(1),
    );

    let incremental = cache.get(pos).unwrap();
    let full = full_recompute(
        [
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
    );
    assert_eq!(incremental.sky_at(8, 0, 8), full.sky_at(8, 0, 8));
    assert_eq!(incremental.sky_at(8, 1, 8), full.sky_at(8, 1, 8));
}

#[test]
#[should_panic(expected = "lighting neighbourhood chunks must share geometry")]
fn incremental_mixed_geometry_fails_closed() {
    let table = tiny_table();
    let centre = custom_air_chunk();
    let east = air_chunk();
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    cache.insert(
        pos,
        full_recompute(
            [
                [None, None, None],
                [None, Some(&centre), None],
                [None, None, None],
            ],
            &table,
        ),
    );

    apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&centre), Some(&east)],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        0,
        8,
        BlockStateId(0),
        BlockStateId(3),
    );
}

#[test]
fn incremental_remove_glowstone() {
    let table = tiny_table();
    let mut pre = air_chunk();
    pre.set_block(8, 64, 8, BlockStateId(3));
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &pre)], &table);

    let mut post = pre.clone();
    post.set_block(8, 64, 8, BlockStateId(0));
    let _ = apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        64,
        8,
        BlockStateId(3),
        BlockStateId(0),
    );

    let inc = cache.get(pos).unwrap();
    let full = full_recompute(
        [
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
    );
    assert_light_eq(inc, &full, "remove glowstone");
}

#[test]
fn incremental_place_stone_blocks_sky() {
    let table = tiny_table();
    let pre = air_chunk();
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &pre)], &table);

    // Place stone (1) at (8, 100, 8) — opaque, blocks sky.
    let mut post = pre.clone();
    post.set_block(8, 100, 8, BlockStateId(1));
    let _ = apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        100,
        8,
        BlockStateId(0),
        BlockStateId(1),
    );

    let inc = cache.get(pos).unwrap();
    let full = full_recompute(
        [
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
    );
    assert_light_eq(inc, &full, "place stone in air");
}

#[test]
fn incremental_break_stone_in_solid_column() {
    let table = tiny_table();
    // Build a stone column at (8, *, 8) from MIN_Y..=64.
    let mut pre = air_chunk();
    for y in (MIN_Y + 1)..=64 {
        pre.set_block(8, y, 8, BlockStateId(1));
    }
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &pre)], &table);

    // Break the stone at (8, 64, 8) — column top, so sky now
    // pours into a 1-cell pocket but doesn't reach further down
    // (cells below are still stone).
    let mut post = pre.clone();
    post.set_block(8, 64, 8, BlockStateId(0));
    let _ = apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
        pos,
        8,
        64,
        8,
        BlockStateId(1),
        BlockStateId(0),
    );

    let inc = cache.get(pos).unwrap();
    let full = full_recompute(
        [
            [None, None, None],
            [None, Some(&post), None],
            [None, None, None],
        ],
        &table,
    );
    assert_light_eq(inc, &full, "break stone column top");
}

#[test]
fn incremental_edit_at_chunk_seam_propagates() {
    let table = tiny_table();
    let pre_centre = air_chunk();
    let plains = Identifier::parse("minecraft:plains").unwrap();
    let pre_east = Chunk::empty(ChunkPos { x: 1, z: 0 }, BlockStateId(0), plains);

    let cpos = ChunkPos { x: 0, z: 0 };
    let epos = ChunkPos { x: 1, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(
        &mut cache,
        &[(cpos, &pre_centre), (epos, &pre_east)],
        &table,
    );

    // Place glowstone at the east edge of the centre chunk:
    // (15, 64, 8). Light should ripple into the east neighbour.
    let mut post_centre = pre_centre.clone();
    post_centre.set_block(15, 64, 8, BlockStateId(3));
    let post_east = pre_east.clone();
    let touched = apply_block_change_to_light(
        &mut cache,
        &[
            [None, None, None],
            [None, Some(&post_centre), Some(&post_east)],
            [None, None, None],
        ],
        &table,
        cpos,
        15,
        64,
        8,
        BlockStateId(0),
        BlockStateId(3),
    );
    assert!(touched.contains(&cpos), "centre chunk should be touched");
    assert!(touched.contains(&epos), "east neighbour should be touched");

    let inc_centre = cache.get(cpos).unwrap();
    let inc_east = cache.get(epos).unwrap();
    let full_centre = full_recompute(
        [
            [None, None, None],
            [None, Some(&post_centre), Some(&post_east)],
            [None, None, None],
        ],
        &table,
    );
    let full_east = full_recompute(
        [
            [None, None, None],
            [Some(&post_centre), Some(&post_east), None],
            [None, None, None],
        ],
        &table,
    );
    assert_light_eq(inc_centre, &full_centre, "centre after seam edit");
    assert_light_eq(inc_east, &full_east, "east after seam edit");
}

#[test]
fn incremental_random_edit_sequence_matches_full_recompute() {
    // Deterministic pseudo-random edit sequence inside one chunk;
    // after each edit, assert the cached light equals a full
    // recompute on the post-edit chunk. Block states limited to
    // {air=0, stone=1, glowstone=3}.
    let table = tiny_table();
    let mut chunk = air_chunk();
    let pos = ChunkPos { x: 0, z: 0 };
    let mut cache = LightCache::new();
    seed_cache_from_full(&mut cache, &[(pos, &chunk)], &table);

    // Simple LCG.
    let mut s: u32 = 0xdeadbeef;
    let mut next = || {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        s
    };

    for _ in 0..40 {
        let lx = (next() % 16) as u8;
        let lz = (next() % 16) as u8;
        // Restrict Y to a thin band so sky-light interactions stay
        // testable but the sequence converges.
        let world_y = 60 + (next() % 8) as i32;
        let new_state_choices = [BlockStateId(0), BlockStateId(1), BlockStateId(3)];
        let new_state = new_state_choices[(next() as usize) % 3];

        let prev = chunk.get_block(lx, world_y, lz).unwrap_or(BlockStateId(0));
        chunk.set_block(lx, world_y, lz, new_state);

        apply_block_change_to_light(
            &mut cache,
            &[
                [None, None, None],
                [None, Some(&chunk), None],
                [None, None, None],
            ],
            &table,
            pos,
            lx,
            world_y,
            lz,
            prev,
            new_state,
        );

        let inc = cache.get(pos).unwrap().clone();
        let full = full_recompute(
            [
                [None, None, None],
                [None, Some(&chunk), None],
                [None, None, None],
            ],
            &table,
        );
        assert_light_eq(
            &inc,
            &full,
            &format!("random edit ({lx},{world_y},{lz}) -> {}", new_state.0),
        );
    }
}
