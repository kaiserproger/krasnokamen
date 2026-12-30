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
                assert_eq!(aquifer.nearest(x, y, z), expected, "{x} {y} {z}");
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
                    assert_eq!(aquifer.nearest(x, y, z), expected, "{x} {y} {z}");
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
    assert_eq!(aquifer.nearest(12, -54, 12), [(32, c), (32, b), (32, a)]);

    aquifer.cells.slot(a).set(lava);
    aquifer.cells.slot(b).set(lava);
    // Water/lava pressure is two. Equality is not a solid barrier.
    assert!(aquifer.substance(12, -53, 12, || sample(-2.0)) == Fluid::Water);
    assert!(aquifer.substance(12, -53, 12, || sample(-1.0)) == Fluid::Solid);
    aquifer.cells.slot(c).set(lava);
    assert!(aquifer.substance(12, -53, 12, || sample(-1.0)) == Fluid::Lava);
    assert_eq!(calls, 2, "only positive pressure may request density");
}
