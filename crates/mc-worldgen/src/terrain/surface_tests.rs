use super::*;

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn surface_and_ore_quarts_match_scalar_at_signed_geometry_edges() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let climate = VanillaClimate::new(42, root).unwrap();
    for (pos, min_y, height) in [
        (ChunkPos { x: -1, z: 0 }, -128, 496),
        (
            ChunkPos {
                x: i32::MAX / 16,
                z: i32::MIN / 16,
            },
            i32::MIN,
            16,
        ),
        (
            ChunkPos {
                x: i32::MIN / 16,
                z: i32::MAX / 16,
            },
            i32::MAX - 31,
            16,
        ),
    ] {
        let geometry = ChunkGeometry::new(min_y, height).unwrap();
        let mut next = 0;
        let table =
            surface::NativeBiomes::sample(&climate, pos, geometry, |column, names, humidity| {
                assert_eq!(column, next);
                next += 1;
                assert_eq!(names.len(), height as usize / 4);
                assert_eq!(humidity.len(), names.len());
                let x = pos.x * 16 + (column % 4) as i32 * 4 + 3;
                let z = pos.z * 16 + (column / 4) as i32 * 4 + 3;
                for q in 0..names.len() {
                    let raw = climate.sample(x, min_y + q as i32 * 4 + 3, z);
                    assert_eq!(names[q], raw.biome);
                    assert_eq!(humidity[q].to_bits(), raw.climate[1].to_bits());
                }
            });
        assert_eq!(next, 16);
        for dx in [-1, 0, 3, 4, 11, 12, 15, 16] {
            for dz in [-1, 0, 3, 4, 11, 12, 15, 16] {
                let Some(x) = (pos.x * 16).checked_add(dx) else {
                    continue;
                };
                let Some(z) = (pos.z * 16).checked_add(dz) else {
                    continue;
                };
                for y in [min_y, min_y + 3, min_y + 4, geometry.max_y() - 1] {
                    let expected = ((0..16).contains(&dx) && (0..16).contains(&dz))
                        .then(|| climate.sample(x, y, z).biome);
                    assert_eq!(table.at_anchor([x, y, z]), expected, "{pos:?} {x},{y},{z}");
                }
            }
        }
    }
}
