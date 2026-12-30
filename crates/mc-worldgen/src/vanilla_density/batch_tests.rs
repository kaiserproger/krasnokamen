use super::*;

#[test]
fn cold_cave_columns_keep_numeric_pressure_across_the_surface() {
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    // Actual solver probes in plains and savanna. A cut can leave every
    // sign intact while changing pressure above the last solid layer.
    for (seed, x, z) in [(24, 131, -221), (100, 117, 3), (813, 8268, -5804)] {
        let density = crate::vanilla_density::VanillaDensity::new(seed, &root).unwrap();
        let mut scalar = vec![0.0; density.height() as usize];
        density.fill_density_column(x, z, &mut scalar);
        let last = scalar.iter().rposition(|v| *v > 0.0).unwrap();
        for _ in 0..2 {
            let mut column = density.surface_height_sampler(x, z, x, z);
            assert_eq!(column.surface_height(x, z), density.min_y() + last as i32);
            for (i, v) in scalar.iter().enumerate() {
                let y = density.min_y() + i as i32;
                assert_eq!(
                    column.density(x, y, z).to_bits(),
                    v.to_bits(),
                    "seed={seed} ({x},{y},{z})"
                );
            }
        }
    }
}

#[test]
fn blended_rows_preserve_scalar_bits_across_masks_and_revisits() {
    // Scalar preimage, not a second call to the shared octave kernel. The
    // first row mixes max-only, both and min-only. The second straddles the
    // half-period in X on both sides of zero and includes the i32 extremes.
    let cases = [
        (
            712816,
            [
                [-28, -8, -32],
                [-24, -8, -32],
                [-20, -8, -32],
                [-16, -8, -32],
                [-32, -8, -28],
                [-28, -8, -28],
                [-24, -8, -28],
                [-20, -8, -28],
            ],
            [
                0xbe0304f6, 0xbe0504f0, 0xbe9bf729, 0xbecc5e7e, 0xbdcfb74a, 0xbdd0dbef, 0xbde5c761,
                0xbdbdfa66,
            ],
        ),
        (
            813,
            [i32::MIN, -98054, -98053, -1, 0, 98053, 98054, i32::MAX].map(|x| [x, -65, -98054]),
            [
                0x3eda9c85, 0x3c3bb530, 0x3c6dac94, 0xbe45804f, 0xbe3dedb0, 0xbe40ff6c, 0xbe37b4ce,
                0x3d08ecda,
            ],
        ),
    ];
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    for (seed, points, expected) in cases {
        let runtime = DensityRuntime::new(seed, &root).unwrap();
        let id = runtime
            .nodes
            .iter()
            .position(|node| matches!(node, Node::Blended(_)))
            .unwrap();
        let mut batch = DensitySampler::new(&runtime);
        batch
            .batch_values
            .resize(runtime.nodes.len(), BatchMemo::default());
        for order in [
            [0, 1, 2, 3, 4, 5, 6, 7],
            [7, 6, 5, 4, 3, 2, 1, 0],
            [2, 2, 0, 3, 5, 5, 0, 2],
        ] {
            let positions = order.map(|i| {
                let [x, y, z] = points[i];
                Position {
                    x,
                    y,
                    z,
                    mode: Mode::Terrain,
                }
            });
            let bits = order.map(|i| expected[i]);
            for mask in 0..=u8::MAX {
                let first = batch.eval_new_batch(id, &positions, mask);
                for (lane, value) in first.iter().enumerate() {
                    let want = if mask & (1 << lane) != 0 {
                        bits[lane]
                    } else {
                        0
                    };
                    assert_eq!(value.to_bits(), want, "seed={seed} mask={mask} lane={lane}");
                }
                if mask != 0 {
                    let last = 7 - mask.leading_zeros() as usize;
                    let p = positions[last];
                    let scalar = batch.sample_terrain(id, p.x, p.y, p.z);
                    assert_eq!(scalar.to_bits(), bits[last]);
                }
                let all = batch.eval_batch(id, &positions, u8::MAX, batch.batch_epoch);
                assert_eq!(all.map(f32::to_bits), bits, "seed={seed} mask={mask}");
            }
        }
    }
}

#[test]
fn batched_terrain_matches_scalar_bits_at_boundaries() {
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    for seed in [712816, 5617830, 42] {
        let runtime = DensityRuntime::new(seed, &root).unwrap();
        let field = runtime.field("final_density").unwrap();
        for (x, z) in [
            (0, 0),
            (-17, -9),
            (-30_000_000, 29_999_984),
            (16_777_216, -16_777_216),
        ] {
            let mut batch = DensitySampler::for_chunk(&runtime, x, z);
            let mut scalar = DensitySampler::for_chunk(&runtime, x, z);
            for y in [-64, -57, -1, 0, 7, 8, 63, 64, 127, 255, 319] {
                for dz in 0..8 {
                    let positions = std::array::from_fn(|lane| [x + lane as i32, y, z + dz]);
                    let actual = batch.sample_terrain_batch(field, positions);
                    for (lane, [x, y, z]) in positions.into_iter().enumerate() {
                        let expected = scalar.sample_terrain(field, x, y, z);
                        assert_eq!(
                            actual[lane].to_bits(),
                            expected.to_bits(),
                            "seed={seed} ({x},{y},{z})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn batched_branches_preserve_zero_and_lazy_nan_semantics() {
    let runtime = DensityRuntime {
        nodes: vec![
            Node::Constant(-0.0),
            Node::Constant(f64::NAN),
            Node::Binary(Binary::Mul, 0, 1),
            Node::Gradient(0, 8, -1.0, 1.0),
            Node::Range(3, -2.0, 0.0, 2, 0),
            Node::Binary(Binary::Min, 4, 0),
            Node::Binary(Binary::Max, 4, 0),
            Node::Mapped(Mapped::Square, 3),
            Node::Range(3, -2.0, 0.0, 7, 0),
            Node::Range(3, 0.0, 2.0, 7, 0),
            Node::Binary(Binary::Add, 8, 9),
            Node::Binary(Binary::Add, 10, 7),
            Node::Marker(Marker::FlatCache, 3),
            Node::Binary(Binary::Add, 3, 12),
            Node::Binary(Binary::Add, 13, 3),
        ],
        noises: vec![],
        blended: vec![],
        fields: HashMap::new(),
        min_y: 0,
        height: 16,
        sea_level: 0,
        cell_width: 4,
        cell_height: 8,
    };
    let mut batch = DensitySampler::for_chunk(&runtime, 0, 0);
    let mut scalar = DensitySampler::for_chunk(&runtime, 0, 0);
    // 11 revisits a node with disjoint masks; 14 revisits it after a flat-cache
    // coordinate transform has populated that node under another generation.
    for field in [2, 4, 5, 6, 11, 14] {
        let positions = std::array::from_fn(|lane| [lane as i32, lane as i32, 0]);
        let actual = batch.sample_terrain_batch(field, positions);
        for (lane, [x, y, z]) in positions.into_iter().enumerate() {
            assert_eq!(
                actual[lane].to_bits(),
                scalar.sample_terrain(field, x, y, z).to_bits()
            );
        }
    }
}

#[test]
fn nested_flat_sample_does_not_replace_the_outer_height() {
    // The first interpolated field reads the shared gradient at y=0. The
    // second needs the original, varying Y, even at the end of a short batch.
    let runtime = std::sync::Arc::new(DensityRuntime {
        nodes: vec![
            Node::Gradient(-16, 16, -1.0, 1.0),
            Node::Marker(Marker::FlatCache, 0),
            Node::Constant(0.0),
            // A batch crossing the first level flattens only a subset of lanes.
            Node::Range(0, -1.0, -0.5, 1, 2),
            Node::Marker(Marker::Interpolated, 3),
            Node::Marker(Marker::Interpolated, 0),
            Node::Binary(Binary::Add, 4, 5),
        ],
        noises: vec![],
        blended: vec![],
        fields: HashMap::new(),
        min_y: -16,
        height: 32,
        sea_level: 0,
        cell_width: 4,
        cell_height: 8,
    });
    let program = chunk_fill::BlockProgram::compile(&runtime, 6).unwrap();
    let mut density = vec![0.0; 32 * 256];
    for (x, z) in [(-16, 0), (-7, 5), (16, -16)] {
        chunk_fill::fill(&runtime, &program, x, z, &mut density);
        for (i, layer) in density.as_chunks::<256>().0.iter().enumerate() {
            let expected = (i as f32 - 16.0) / 16.0;
            for (column, actual) in layer.iter().enumerate() {
                assert_eq!(
                    actual.to_bits(),
                    expected.to_bits(),
                    "origin=({x},{z}) layer={i} column={column}"
                );
            }
        }
    }
}

#[test]
fn full_chunk_batch_matches_scalar_density_bits() {
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    for (seed, min_x, min_z) in [(712816, -16, -16), (5617830, 0, 0), (42, 192, -448)] {
        let runtime = std::sync::Arc::new(DensityRuntime::new(seed, &root).unwrap());
        let generator =
            crate::vanilla_density::VanillaDensity::from_runtime(runtime.clone()).unwrap();
        let mut actual = vec![0.0; runtime.height as usize * 256];
        generator.fill_density_chunk(min_x, min_z, &mut actual);
        let mut scalar = DensitySampler::for_chunk(&runtime, min_x, min_z);
        let field = runtime.field("final_density").unwrap();
        for y in runtime.min_y..runtime.min_y + runtime.height {
            for z in 0..16 {
                for x in 0..16 {
                    let index = (y - runtime.min_y) as usize * 256 + z as usize * 16 + x as usize;
                    let expected = scalar.sample_terrain(field, min_x + x, y, min_z + z);
                    assert_eq!(
                        actual[index].to_bits(),
                        expected.to_bits(),
                        "seed={seed} ({x},{y},{z})"
                    );
                }
            }
        }
    }
}

#[test]
fn interpolation_cell_reuse_preserves_sparse_cross_cell_batches() {
    for (width, height) in [(1, 2), (4, 8), (8, 4)] {
        let runtime = DensityRuntime {
            nodes: vec![
                Node::Gradient(-64, 320, -1.0, 1.0),
                Node::Mapped(Mapped::Cube, 0),
                Node::Marker(Marker::Interpolated, 1),
            ],
            noises: vec![],
            blended: vec![],
            fields: HashMap::new(),
            min_y: -64,
            height: 384,
            sea_level: 63,
            cell_width: width,
            cell_height: height,
        };
        let mut batch = DensitySampler::for_chunk(&runtime, -16, -16);
        batch
            .batch_values
            .resize(runtime.nodes.len(), BatchMemo::default());
        let mut scalar = DensitySampler::for_chunk(&runtime, -16, -16);
        for mask in [1, 0b10101010, 0b11011011, 255] {
            for y in [-64, -57, -1, 0, 7, 8, 63, 319] {
                let positions = std::array::from_fn(|lane| Position {
                    x: -17 + lane as i32,
                    y: y + (lane / 3) as i32,
                    z: -9 + (lane / 2) as i32,
                    mode: Mode::Terrain,
                });
                let actual = batch.eval_new_batch(2, &positions, mask);
                for (lane, p) in positions.into_iter().enumerate() {
                    if mask & (1 << lane) != 0 {
                        assert_eq!(
                            actual[lane].to_bits(),
                            scalar.sample_terrain(2, p.x, p.y, p.z).to_bits(),
                            "width={width} height={height} mask={mask} lane={lane}",
                        );
                    }
                }
            }
        }
    }
}
