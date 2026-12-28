use super::*;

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
