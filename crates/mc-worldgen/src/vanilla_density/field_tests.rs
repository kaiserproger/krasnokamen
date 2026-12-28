use super::*;

#[test]
fn retained_halo_after_eviction_matches_unaligned_mask_and_numeric_samples() {
    use crate::vanilla_climate::noise::NoiseFactory;
    // Cheap, non-flat router: partial bottom and top cells and a different
    // numeric column on either side of a negative page seam.
    let density = VanillaDensity::from_runtime(Arc::new(DensityRuntime {
        nodes: vec![
            Node::Noise(0, 0.5, 0.25),
            Node::Gradient(-8, 16, 1.0, -1.0),
            Node::Binary(Binary::Add, 0, 1),
            Node::Marker(Marker::Interpolated, 2),
        ],
        noises: vec![NoiseFactory::new(81).normal("minecraft:temperature", -2, &[1.0])],
        blended: vec![],
        fields: HashMap::from([
            ("final_density".into(), 3),
            ("sloped_cheese".into(), 2),
            ("preliminary_surface_level".into(), 1),
        ]),
        min_y: -7,
        height: 21,
        sea_level: 0,
        cell_width: 4,
        cell_height: 8,
    }))
    .unwrap();
    let mut halo = density.surface_height_sampler(-17, -1, -2, 14);
    // The outside call can leave only individual corners in the memo.
    halo.density(-21, 0, -1);
    halo.surface_height(-17, -1);
    // More disjoint pages than the entire directory holds. The retained
    // sampler must still be able to populate the rest of its window.
    for i in 1..=1100 {
        density.surface_height(i * 16, -1);
    }
    let mask = density
        .solid_batch(std::iter::once((-17, -1)))
        .next()
        .unwrap();
    for col in 0..256 {
        let (x, z) = (-17 + col as i32 % 16, -1 + col as i32 / 16);
        let mut top = density.min_y() - 1;
        for offset in 0..density.height() as usize {
            let y = density.min_y() + offset as i32;
            let expected = density.density(x, y, z);
            assert_eq!(
                halo.density(x, y, z).to_bits(),
                expected.to_bits(),
                "{x},{y},{z}"
            );
            assert_eq!(mask.solid(col, offset), expected > 0.0, "{x},{y},{z}");
            if expected > 0.0 {
                top = y;
            }
        }
        assert_eq!(halo.surface_height(x, z), top, "{x},{z}");
    }
}

#[test]
fn sparse_halo_heights_and_pressure_match_full_layers() {
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    for seed in [813, 712816] {
        let density = VanillaDensity::new(seed, &root).unwrap();
        let mut full = vec![0.0; density.height() as usize * 256];
        // Cross a negative seam and revisit its edges after a distant request.
        // The unaligned region deliberately leaves some columns outside the grid.
        let mut halo = density.surface_height_sampler(-17, -13, 8, 19);
        for (ox, oz) in [(0, -16), (-16, 0), (29_999_968, -48), (-16, -16)] {
            density.fill_density_chunk(ox, oz, &mut full);
            for column in [0, 255, 3, 4, 137, 124, 15, 240, 251, 0] {
                let x = ox + (column % 16) as i32;
                let z = oz + (column / 16) as i32;
                let values = full.as_chunks::<256>().0;
                let top = values.iter().rposition(|layer| layer[column] > 0.0);
                let expected = density.min_y() + top.map_or(-1, |y| y as i32);
                assert_eq!(halo.surface_height(x, z), expected, "seed={seed} ({x},{z})");
                assert_eq!(
                    density.surface_height(x, z),
                    expected,
                    "seed={seed} ({x},{z})"
                );
                // Sign-only height culling may never truncate numeric samples,
                // including negative densities above that very same column.
                for (offset, layer) in values.iter().enumerate() {
                    let y = density.min_y() + offset as i32;
                    assert_eq!(
                        halo.density(x, y, z).to_bits(),
                        layer[column].to_bits(),
                        "seed={seed} ({x},{y},{z})"
                    );
                }
            }
        }
    }
}
