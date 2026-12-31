use super::*;
use crate::vanilla_density::{DensityRuntime, Node};
use std::cmp::Reverse;
use std::sync::Arc;

fn density() -> VanillaDensity {
    let fields = [
        "final_density",
        "sloped_cheese",
        "preliminary_surface_level",
        "barrier",
        "fluid_level_floodedness",
        "fluid_level_spread",
        "lava",
        "erosion",
        "depth",
    ];
    VanillaDensity::from_runtime(Arc::new(DensityRuntime {
        nodes: vec![Node::Constant(0.0)],
        noises: vec![],
        blended: vec![],
        fields: fields.map(|name| (name.into(), 0)).into(),
        min_y: -64,
        height: 384,
        sea_level: 63,
        cell_width: 4,
        cell_height: 8,
    }))
    .unwrap()
}

fn sorted_nearest(
    reference: &NoiseFactory,
    (x, y, z): Point,
    (gx, gy, gz): Point,
) -> [(i32, Point); 3] {
    let mut distances = [(0, (0, 0, 0)); 12];
    let mut next = distances.iter_mut();
    for cx in gx..=gx + 1 {
        for cy in gy - 1..=gy + 1 {
            for cz in gz..=gz + 1 {
                let cell = (cx, cy, cz);
                let mut random = reference.at(cx, cy, cz);
                let px = cx * 16 + random.next_int_bounded(10);
                let py = cy * 12 + random.next_int_bounded(9);
                let pz = cz * 16 + random.next_int_bounded(10);
                let d = (px - x).pow(2) + (py - y).pow(2) + (pz - z).pow(2);
                *next.next().unwrap() = (d, cell);
            }
        }
    }
    distances.sort_unstable_by_key(|&(d, cell)| (d, Reverse(cell)));
    distances[..3].try_into().unwrap()
}

fn neighbors(aquifer: &mut Aquifer<'_>, x: i32, y: i32, z: i32) -> [(i32, Point); 3] {
    let nearest = aquifer.nearest(x, y, z);
    std::array::from_fn(|rank| {
        let index = nearest.index(rank);
        let key = cell(nearest.grid, index);
        if let Some(binding) = nearest.binding {
            let expected = aquifer.cells.read(key).0;
            let actual = binding.address(index);
            assert_eq!(
                (actual.tile, actual.row, actual.lane),
                (expected.tile, expected.row, expected.lane),
                "{key:?}"
            );
        }
        (nearest.distance(rank), key)
    })
}

#[test]
fn nearest_tracks_band_edges_neighbor_columns_and_revisits() {
    let density = density();
    let mut aquifer = Aquifer::new(&density, 813);
    let reference = NoiseFactory::new(813)
        .random("minecraft:aquifer")
        .positional();
    let horizontal = [
        (-12, -2),
        (-11, -1),
        (4, -1),
        (5, 0),
        (6, 0),
        (20, 0),
        (21, 1),
    ];
    for (z, gz) in horizontal {
        for (x, gx) in horizontal {
            for (y, gy) in [
                (-54, -5),
                (-50, -5),
                (-49, -4),
                (-14, -2),
                (-13, -1),
                (-2, -1),
                (-1, 0),
                (0, 0),
                (10, 0),
                (11, 1),
                (47, 4),
                (-1, 0),
                (-54, -5),
            ] {
                let expected = sorted_nearest(&reference, (x, y, z), (gx, gy, gz));
                assert_eq!(neighbors(&mut aquifer, x, y, z), expected, "{x} {y} {z}");
            }
        }
    }
}

#[test]
fn every_height_has_its_own_ordered_neighbours() {
    let density = density();
    let mut aquifer = Aquifer::new(&density, 813);
    let reference = NoiseFactory::new(813)
        .random("minecraft:aquifer")
        .positional();
    for z in 0_i32..16 {
        for x in 0_i32..16 {
            let gx = (x - 5).div_euclid(16);
            let gz = (z - 5).div_euclid(16);
            for gy in -1..=2 {
                // First touch in the middle, then jump both ways.
                for offset in [4, 11, 0, 1, 8, 6, 9, 5, 10, 3, 2, 7] {
                    let y = 12 * gy - 1 + offset;
                    let expected = sorted_nearest(&reference, (x, y, z), (gx, gy, gz));
                    assert_eq!(neighbors(&mut aquifer, x, y, z), expected, "{x} {y} {z}");
                }
            }
        }
    }
}

#[test]
fn late_equal_water_wins_above_deep_lava_and_density_is_lazy() {
    let density = density();
    let mut aquifer = Aquifer::new(&density, 42);
    let mut calls = 0;
    let mut sample = |value| {
        calls += 1;
        value
    };
    assert!(aquifer.substance(12, -55, 12, || sample(-1.0)) == Fluid::Lava);
    assert!(aquifer.cells.tiles.is_empty());

    // Three legal centers exactly 32 squared blocks away. The last in
    // dx/dy/dz order supplies water; the other two must stay unevaluated.
    let water = Status {
        level: -40,
        lava: false,
    };
    let lava = Status {
        level: -40,
        lava: true,
    };
    let a = (0, -5, 0);
    let b = (0, -5, 1);
    let c = (1, -5, 0);
    for (key, offset) in [
        (a, [8, 6, 8]),
        (b, [8, 6, 0]),
        (c, [0, 6, 8]),
        ((1, -5, 1), [9, 6, 9]),
    ] {
        *aquifer.cells.slot(key) = Cell {
            phase: Phase::Center,
            offset,
            level: 0,
        };
    }
    aquifer.cells.slot(c).set(water);
    assert_eq!(
        aquifer.substance(12, -54, 12, || sample(-1.0)) as u8,
        Fluid::Water as u8
    );
    assert!(aquifer.cells.read(a).1.status().is_none());
    assert!(aquifer.cells.read(b).1.status().is_none());
    assert_eq!(
        neighbors(&mut aquifer, 12, -54, 12),
        [(32, c), (32, b), (32, a)]
    );

    aquifer.cells.slot(a).set(lava);
    aquifer.cells.slot(b).set(lava);
    // Water/lava pressure is two. Equality is not a solid barrier.
    assert!(aquifer.substance(12, -53, 12, || sample(-2.0)) == Fluid::Water);
    assert!(aquifer.substance(12, -53, 12, || sample(-1.0)) == Fluid::Solid);
    aquifer.cells.slot(c).set(lava);
    assert!(aquifer.substance(12, -53, 12, || sample(-1.0)) == Fluid::Lava);
    assert_eq!(calls, 2, "only positive pressure may request density");
}

#[test]
fn live_stripe_reads_new_levels_after_tiles_move_and_rows_grow() {
    let density = density();
    let mut aquifer = Aquifer::new(&density, 813);
    let reference = NoiseFactory::new(813)
        .random("minecraft:aquifer")
        .positional();
    let point = (12, -25, 12);
    let grid = (0, -2, 0);
    assert_eq!(
        neighbors(&mut aquifer, 12, -25, 12),
        sorted_nearest(&reference, point, grid)
    );
    let assign = |cells: &mut Cells, lava| {
        for x in 0..=1 {
            for y in -3..=-1 {
                for z in 0..=1 {
                    cells.slot((x, y, z)).set(Status { level: 30, lava });
                }
            }
        }
    };
    assign(&mut aquifer.cells, false);
    assert!(aquifer.substance(12, -25, 12, || panic!("water pressure")) == Fluid::Water);
    // Keep grid Y=-2 live. Cross both X/Z tile seams and the last two
    // rows of the page, inserting negative tiles before the original one.
    for q in (-8..=8).rev() {
        let x = 48 * q + 21;
        let z = 21 - 48 * q;
        for gy in [0, 56, 57, 59, 60, 121] {
            let y = 12 * gy - 1;
            let grid = (3 * q + 1, gy, 1 - 3 * q);
            assert_eq!(
                neighbors(&mut aquifer, x, y, z),
                sorted_nearest(&reference, (x, y, z), grid)
            );
        }
    }
    assign(&mut aquifer.cells, true);
    // The same column, then a re-projection in the same band, must read
    // the canonical levels, not the prior water or a displaced tile's row.
    for x in [12, 13] {
        assert!(aquifer.substance(x, -25, 12, || panic!("lava pressure")) == Fluid::Lava);
        assert_eq!(
            neighbors(&mut aquifer, x, -25, 12),
            sorted_nearest(&reference, (x, -25, 12), grid)
        );
    }
}
