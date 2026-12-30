use super::*;
use std::sync::{Arc, Barrier};

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn real_readers_keep_the_published_columns_and_exact_late_corners() {
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    let density = VanillaDensity::new(712816, &root).unwrap();
    let mut ordinary = density.clone();
    ordinary.block_program = None;
    let start = Barrier::new(2);
    let read = |sides: [i32; 2]| {
        let mut halo = density.surface_height_sampler(-1, -31, 15, -17);
        let mut reference = ordinary.surface_height_sampler(-1, -31, 15, -17);
        start.wait();
        // The first query crosses the halo. Both sides of cell zero are
        // bound before its first top search, in opposite order per reader.
        for x in [-5, sides[0], sides[1], 2, 12, -1, 2, -5] {
            for y in [319, 63, -64, 192, 239, 319] {
                let exact = density.density(x, y, -27).to_bits();
                assert_eq!(halo.density(x, y, -27).to_bits(), exact, "{x},{y}");
                assert_eq!(reference.density(x, y, -27).to_bits(), exact);
            }
            assert_eq!(
                halo.surface_height(x, -27),
                reference.surface_height(x, -27)
            );
        }
        let grid = halo
            .sampler
            .chunk
            .as_ref()
            .unwrap()
            .corners
            .as_ref()
            .unwrap();
        let first = grid.first.as_ref().unwrap();
        let program = halo.program.unwrap();
        let window = halo.window.as_mut().unwrap();
        [(0, -7), (1, -7), (0, -6), (1, -6)].map(|(cx, cz)| {
            let [x, _, z] = grid.regular.offset([cx, grid.regular.min[1], cz]).unwrap();
            let bound = first.rows[z * grid.regular.size[0] + x]
                .column
                .as_ref()
                .unwrap();
            let (address, copied) = window.resolve(&program.columns, (cx, cz));
            assert!(copied);
            let winner = window.slot(address).get().unwrap();
            assert!(Arc::ptr_eq(&bound.values, &winner.values));
            Arc::clone(&bound.values)
        })
    };
    std::thread::scope(|scope| {
        let other = scope.spawn(|| read([5, -1]));
        let own = read([-1, 5]);
        for (left, right) in own.iter().zip(other.join().unwrap()) {
            assert!(Arc::ptr_eq(left, &right));
        }
    });
}
