use std::collections::VecDeque;

use super::{
    BLOCKS_SKY, HAS_FACES, N_X, N_Z, WCoord, bfs, grid_idx, grid_volume, seed_sky_from_open_columns,
};

#[test]
fn directional_faces_cast_shadows_across_both_ends_of_a_row() {
    let height = 32;
    let mut opacity = vec![0; grid_volume::<N_X>(height)];
    // At the same edge one blocker belongs to the cell above and the
    // other to the cell below. The third shape has no vertical occlusion.
    opacity[grid_idx::<N_X>(15, 16, 7)] = HAS_FACES;
    opacity[grid_idx::<N_X>(16, 15, 7)] = HAS_FACES;
    opacity[grid_idx::<N_X>(17, 15, 7)] = HAS_FACES;
    let occludes = |(x, y, z): WCoord, (nx, ny, nz): WCoord| {
        x == nx && (15..=16).contains(&x) && z == 7 && z == nz && y.max(ny) == 16
    };
    let mut sky = vec![0; grid_volume::<N_X>(height)];
    let mut queue = VecDeque::new();
    seed_sky_from_open_columns::<N_X>(
        &opacity,
        &mut sky,
        &mut queue,
        height,
        [[height, height, height, 0]; 4],
        occludes,
    );
    bfs::<N_X>(&opacity, &mut sky, &mut queue, height, occludes);

    // Both shadowed columns receive one step of lateral light throughout.
    let mut expected = vec![15; grid_volume::<N_X>(height)];
    for y in 0..16 {
        expected[grid_idx::<N_X>(15, y, 7)] = 14;
        expected[grid_idx::<N_X>(16, y, 7)] = 14;
    }
    for (index, (actual, expected)) in sky.iter().zip(&expected).enumerate() {
        assert_eq!(actual, expected, "light at grid index {index}");
    }
}

#[test]
fn irregular_sky_boundaries_match_full_source_propagation() {
    let height = 32;
    let mut opacity = vec![0; grid_volume::<N_X>(height)];
    let mut expected = vec![0; grid_volume::<N_X>(height)];
    let mut full_sources = VecDeque::new();
    for gz in 0..N_Z {
        for gx in 0..N_X {
            // Include fully open, fully blocked and uneven neighbouring columns.
            let bottom = (gx * 17 + gz * 31) % (height + 1);
            if bottom > 0 {
                let roof = grid_idx::<N_X>(gx, bottom - 1, gz);
                opacity[roof] = BLOCKS_SKY | if (gx + gz).is_multiple_of(2) { 15 } else { 1 };
            }
            for y in bottom..height {
                let index = grid_idx::<N_X>(gx, y, gz);
                expected[index] = 15;
                full_sources.push_back(index as u32);
            }
        }
    }
    bfs::<N_X>(
        &opacity,
        &mut expected,
        &mut full_sources,
        height,
        |_, _| false,
    );

    let mut actual = vec![0; grid_volume::<N_X>(height)];
    let mut boundary_sources = VecDeque::new();
    seed_sky_from_open_columns::<N_X>(
        &opacity,
        &mut actual,
        &mut boundary_sources,
        height,
        [[height, height, height, 0]; 4],
        |_, _| false,
    );
    bfs::<N_X>(
        &opacity,
        &mut actual,
        &mut boundary_sources,
        height,
        |_, _| false,
    );

    for (index, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
        assert_eq!(actual, expected, "light at grid index {index}");
    }
}
