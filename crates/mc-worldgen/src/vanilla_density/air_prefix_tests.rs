use super::*;
use crate::vanilla_climate::noise::NoiseFactory;
use crate::vanilla_density::evaluate::column_noise_tests as columns;
use crate::vanilla_density::{BlendedNoise, blended::SAMPLED};
use std::sync::Arc;

thread_local! {
    pub(super) static PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// A cliff between the first two corners. The low side can be requested
// alone by a height probe before the high side needs both for interpolation.
fn cliff() -> DensityRuntime {
    let factory = NoiseFactory::new(813);
    let noise = factory.normal("minecraft:temperature", -1, &[1.0]);
    let a = noise.sample(0.0, 0.0, 0.0);
    let b = noise.sample(0.5, 0.0, 0.0);
    let threshold = f64::from((a + b) * 0.5);
    let (below, above) = if a < b { (1, 2) } else { (2, 1) };
    DensityRuntime {
        nodes: vec![
            Node::Noise(0, 0.125, 0.0),
            Node::Constant(0.0),
            Node::Constant(12.0),
            Node::Range(0, -100.0, threshold, below, above),
            Node::Marker(Marker::FlatCache, 3),
            Node::Gradient(-64, 320, 6.0, -18.0),
            Node::Binary(Binary::Add, 5, 4),
            Node::Blended(0),
            Node::Binary(Binary::Add, 6, 7),
            Node::Constant(30.0),
            Node::Binary(Binary::Min, 8, 9),
            Node::Range(8, -1.0e6, 1.5625, 10, 8),
            Node::Constant(0.078125),
            Node::Binary(Binary::Add, 12, 11),
            Node::Gradient(240, 256, 1.0, 0.0),
            Node::Binary(Binary::Mul, 14, 13),
            Node::Constant(-0.078125),
            Node::Binary(Binary::Add, 16, 15),
            Node::Constant(-0.1171875),
            Node::Binary(Binary::Add, 18, 17),
            Node::Gradient(-64, -40, 0.0, 1.0),
            Node::Binary(Binary::Mul, 20, 19),
            Node::Constant(0.1171875),
            Node::Binary(Binary::Add, 22, 21),
            Node::Marker(Marker::Pass, 23),
            Node::Marker(Marker::Interpolated, 24),
            Node::Marker(Marker::Interpolated, 1),
            Node::Marker(Marker::Interpolated, 2),
            Node::Range(26, -1.0, 1.0, 9, 27),
            Node::Binary(Binary::Min, 25, 28),
        ],
        noises: vec![noise],
        blended: vec![BlendedNoise::new(&factory, 0.25, 0.125, 80.0, 160.0, 8.0)],
        fields: HashMap::from([
            ("final_density".into(), 29),
            ("sloped_cheese".into(), 8),
            ("preliminary_surface_level".into(), 5),
        ]),
        min_y: -64,
        height: 384,
        sea_level: 63,
        cell_width: 4,
        cell_height: 8,
    }
}

#[test]
fn a_taller_neighbour_extends_only_local_interpolation_and_keeps_pressure_exact() {
    let density = VanillaDensity::from_runtime(Arc::new(cliff())).unwrap();
    let runtime = &density.runtime;
    let program = density.block_program.as_ref().unwrap();
    let mut window = field_pages::Window::new(0, 0, 0, 0, Vec::new());
    let mut sampler = DensitySampler::for_lattice(runtime, [0, -8, 0], [0, 40, 0]);
    let mut prefix = 0;
    program.first_field(&mut sampler, &mut window, [(0, 0)].into_iter(), |_, v| {
        prefix = v.len();
    });
    let mut full = vec![0.0; 384 * 256];
    density.fill_density_chunk(0, 0, &mut full);
    assert!(full[256 * 256] < 0.0 && full[256 * 256 + 4] > 0.0);
    let gate = std::sync::Barrier::new(3);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                gate.wait();
                let mut grid = lattice::Lattice::default();
                let layers = grid.evaluate(runtime, program, (0, 0), true);
                let last = layers.div_ceil(8);
                assert!(last > prefix, "the cliff must demand missing upper corners");
                let mut scalar = runtime.sampler();
                for level in 0..=last {
                    let p = Position {
                        x: 0,
                        y: level as i32 * 8 - 64,
                        z: 0,
                        mode: Mode::Lattice,
                    };
                    let exact = eval(runtime, &mut scalar, program.slots[0].input, p);
                    assert_eq!(grid.row(0, level, 0, 5)[0].to_bits(), exact.to_bits());
                }
                let mask = density.solid_batch([(0, 0)].into_iter()).next().unwrap();
                for (i, &value) in full.iter().enumerate() {
                    assert_eq!(mask.solid(i % 256, i / 256), value > 0.0, "voxel {i}");
                }
            });
        }
        let mut halo = density.surface_height_sampler(0, 0, 15, 15);
        gate.wait();
        for y in [192, 231, -64, 319, 127, 192] {
            let expected = full[(y + 64) as usize * 256];
            assert_eq!(halo.density(0, y, 0).to_bits(), expected.to_bits());
            assert!(halo.surface_height(4, 0) >= 192);
        }
    });
}

#[test]
fn a_held_high_edge_controls_the_search_after_a_partial_halo_read() {
    let mut runtime = cliff();
    // Only the right edge has the high ridge. Bind that edge from its
    // neighbour first, so the fresh columns alone give too low a ceiling.
    let ridge = f64::from(runtime.noises[0].sample(0.5, 0.0, 0.0));
    runtime.nodes[3] = Node::Range(0, ridge - 1e-5, ridge + 1e-5, 2, 1);
    let density = VanillaDensity::from_runtime(Arc::new(runtime)).unwrap();
    let mut halo = density.surface_height_sampler(0, 0, 11, 3);
    let mut column = [0.0; 384];
    density.fill_density_column(3, 0, &mut column);
    let top = column.iter().rposition(|&v| v > 0.0).unwrap() as i32 - 64;
    assert!(top > 128);
    for x in [-1, 4, 3, 8, 3, -1, 3] {
        for y in [319, -64, 63, 191, 239, 319] {
            let exact = density.density(x, y, 0);
            assert_eq!(halo.density(x, y, 0).to_bits(), exact.to_bits(), "{x},{y}");
        }
        if x == 3 {
            assert_eq!(halo.surface_height(x, 0), top);
        }
    }
}

#[test]
fn a_second_gradient_or_different_cave_branch_can_make_a_high_roof() {
    let mut ridge = cliff();
    ridge.nodes[4] = Node::Gradient(160, 224, -12.0, 4.0);
    ridge.nodes[5] = Node::Gradient(160, 224, 4.0, -12.0);
    ridge.nodes[6] = Node::Binary(Binary::Mul, 4, 5);
    let mut min = cliff();
    min.nodes[10] = Node::Binary(Binary::Min, 9, 9);
    let mut reversed = cliff();
    reversed.nodes[6] = Node::Gradient(-64, 320, -18.0, 10.0);
    let mut outside = cliff();
    outside.nodes[6] = Node::Gradient(-64, 320, 0.0, -3.0e6);
    outside.nodes[11] = Node::Range(8, -1.0e6, 1.5625, 10, 9);
    for runtime in [ridge, min, reversed, outside] {
        let density = VanillaDensity::from_runtime(Arc::new(runtime)).unwrap();
        let mut column = [0.0; 384];
        density.fill_density_column(0, 0, &mut column);
        let top = column.iter().rposition(|v| *v > 0.0).unwrap();
        assert!(top >= 256);
        assert_eq!(density.surface_height(0, 0), top as i32 - 64);
        for mask in density.solid_batch([(0, 0), (0, 0)].into_iter()) {
            assert_eq!(mask.top_below(0, 384), Some(top));
        }
    }
}

fn measured<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = SAMPLED.get();
    let value = f();
    (value, SAMPLED.get() - before)
}

// Read back every published corner through a new destination. A bad
// positive-to-positive substitution need not change a single solid bit.
fn check_corners(density: &VanillaDensity, x: i32, z: i32) -> usize {
    let runtime = &density.runtime;
    let program = density.block_program.as_ref().unwrap();
    let left = x.div_euclid(4);
    let back = z.div_euclid(4);
    let right = (x + 15).div_euclid(4) + 1;
    let front = (z + 15).div_euclid(4) + 1;
    let mut window = field_pages::Window::new(left, back, right, front, Vec::new());
    let mut sampler = DensitySampler::for_lattice(runtime, [left, -8, back], [right, 40, front]);
    let mut scalar = runtime.sampler();
    let keys: Vec<_> = (back..=front)
        .flat_map(|k| (left..=right).map(move |i| (i, k)))
        .collect();
    let mut checked = 0;
    let mut columns = 0;
    program.first_field(&mut sampler, &mut window, keys.iter().copied(), |i, col| {
        let (cx, cz) = keys[i];
        for (level, value) in col.iter().enumerate() {
            let p = Position {
                x: cx * 4,
                y: level as i32 * 8 - 64,
                z: cz * 4,
                mode: Mode::Lattice,
            };
            let want = eval(runtime, &mut scalar, program.slots[0].input, p);
            assert_eq!(value.to_bits(), want.to_bits(), "{cx} {cz} {level}");
            checked += 1;
        }
        columns += 1;
    });
    assert_eq!(columns, keys.len());
    checked
}

fn content() -> std::path::PathBuf {
    std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        })
}

const RIDGE: (u64, i32, i32) = (813, 11616, -19360);

const ORIGINS: [(u64, i32, i32); 8] = [
    (813, 384 * 16, -256 * 16),
    (813, 448 * 16, -320 * 16),
    (813, 512 * 16, -384 * 16),
    (24, 1327 * 16, 274 * 16),
    (81, 0, 0),
    (712816, -430 * 16, 613 * 16),
    (42, -17, -3),
    (81, 29_999_968, -48),
];

fn late_reads(density: &VanillaDensity, x: i32, z: i32, full: &[f32]) {
    let mut halo = density.surface_height_sampler(x, z, x + 15, z + 15);
    let values = full.as_chunks::<256>().0;
    for col in [0, 15, 240, 255, 137, 4, 0] {
        let (px, pz) = (x + col as i32 % 16, z + col as i32 / 16);
        let top = values.iter().rposition(|v| v[col] > 0.0);
        let expected = density.min_y() + top.map_or(-1, |y| y as i32);
        for y in [204, -64, 127, 319, 173, 239, 204] {
            let v = values[(y - density.min_y()) as usize][col];
            assert_eq!(halo.density(px, y, pz).to_bits(), v.to_bits());
            assert_eq!(halo.surface_height(px, pz), expected);
        }
    }
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn actual_masks_and_late_numeric_reads_pay_fewer_blended_samples() {
    let root = content();
    let mut paid = [[0; 3]; 3];
    let start = PROBES.get();
    for (seed, x, z) in ORIGINS {
        let candidate = VanillaDensity::new(seed, &root).unwrap();
        let mut baseline = VanillaDensity::from_runtime(Arc::clone(&candidate.runtime)).unwrap();
        Arc::get_mut(baseline.block_program.as_mut().unwrap())
            .unwrap()
            .air = None;
        let mut prefix = VanillaDensity::from_runtime(Arc::clone(&candidate.runtime)).unwrap();
        Arc::get_mut(prefix.block_program.as_mut().unwrap())
            .unwrap()
            .air
            .as_mut()
            .unwrap()
            .deep = None;
        let mut full = vec![0.0; candidate.height() as usize * 256];
        candidate.fill_density_chunk(x, z, &mut full);
        let mut work = [[0; 3]; 3];
        let mut probes = [0; 3];
        for (arm, density) in [&baseline, &prefix, &candidate].into_iter().enumerate() {
            let prior = PROBES.get();
            for pass in 0..2 {
                let (mask, lanes) =
                    measured(|| density.solid_batch([(x, z)].into_iter()).next().unwrap());
                work[arm][pass] = lanes;
                for (i, &v) in full.iter().enumerate() {
                    assert_eq!(mask.solid(i % 256, i / 256), v > 0.0, "{seed} {x} {z} {i}");
                }
            }
            work[arm][2] = measured(|| late_reads(density, x, z, &full)).1;
            for i in 0..3 {
                paid[arm][i] += work[arm][i];
            }
            probes[arm] = PROBES.get() - prior;
        }
        let corners = check_corners(&candidate, x, z);
        println!(
            "seed={seed} origin={x},{z} blended[cold,hit,late]={work:?} probes={probes:?} corners={corners}"
        );
    }
    println!(
        "blended[cold,hit,late]={paid:?} probes={}",
        PROBES.get() - start
    );
    assert!(paid[1][0] < paid[0][0]);
    assert!(paid[1].iter().sum::<usize>() < paid[0].iter().sum::<usize>());
    assert!(paid[2][0] < paid[1][0]);
    assert!(paid[2].iter().sum::<usize>() < paid[1].iter().sum::<usize>());
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn real_column_noise_preserves_corners_masks_and_late_values_with_fewer_octaves() {
    let root = content();
    // Here jaggedness is nonzero even during late pressure reads. The eight
    // ordinary origins leave the entire 16-octave factor lazy.
    let mut total = [[0; 2]; 2];
    for (seed, x, z) in ORIGINS.into_iter().chain([RIDGE]) {
        let candidate = VanillaDensity::new(seed, &root).unwrap();
        let runtime = &candidate.runtime;
        let baseline = VanillaDensity::from_runtime(Arc::clone(runtime)).unwrap();
        let mut full = vec![0.0; candidate.height() as usize * 256];
        columns::measured(runtime, true, || {
            baseline.fill_density_chunk(x, z, &mut full)
        });
        let mut work = [[[[0; 3]; 2]; 3]; 2];
        let mut scratch = [0; 2];
        for (arm, density) in [&baseline, &candidate].into_iter().enumerate() {
            let original = arm == 0;
            scratch[arm] = columns::measured(runtime, original, || {
                let sampler = DensitySampler::for_chunk(runtime, x, z);
                let cells = sampler.chunk.unwrap().flat.values;
                cells.len() * size_of::<Option<f32>>()
            })
            .0;
            for pass in 0..2 {
                let (mask, bill) = columns::measured(runtime, original, || {
                    density.solid_batch([(x, z)].into_iter()).next().unwrap()
                });
                work[arm][pass] = bill;
                for (i, &v) in full.iter().enumerate() {
                    assert_eq!(mask.solid(i % 256, i / 256), v > 0.0, "{seed} {x} {z} {i}");
                }
            }
            work[arm][2] =
                columns::measured(runtime, original, || late_reads(density, x, z, &full)).1;
            if (seed, x, z) == RIDGE {
                assert!(work[arm][0][0][0] > 0 && work[arm][2][0][0] > 0);
            }
            for phase in work[arm] {
                for noise in 0..2 {
                    total[arm][noise] += phase[noise][2];
                }
            }
        }
        let corners = check_corners(&candidate, x, z);
        println!(
            "xz seed={seed} origin={x},{z} flat_bytes={scratch:?} corners={corners} work={work:?}"
        );
    }
    println!("xz paid octaves [jagged,elevation]={total:?}");
    assert!(total[1][0] > 0 && total[1][0] < total[0][0]);
    assert!(total[1][1] > 0 && total[1][1] < total[0][1]);
}

// Follow the real expression in graph order. Noise IDs depend on
// compiler interning; a second reference to thickness is not a fifth leaf.
fn cave_noises(runtime: &DensityRuntime, root: Id) -> [usize; 4] {
    fn visit(runtime: &DensityRuntime, id: Id, ids: &mut Vec<usize>) {
        match runtime.nodes[id] {
            Node::Noise(i, ..) if !ids.contains(&i) => ids.push(i),
            Node::Weird(i, input, true) => {
                ids.push(i);
                visit(runtime, input, ids);
            }
            Node::Binary(_, a, b) => {
                visit(runtime, a, ids);
                visit(runtime, b, ids);
            }
            Node::Mapped(_, a) | Node::Clamp(a, ..) | Node::Marker(_, a) => visit(runtime, a, ids),
            _ => {}
        }
    }
    let mut ids = Vec::new();
    visit(runtime, root, &mut ids);
    ids.try_into().unwrap()
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn real_cave_slab_skips_rarity_weird_and_thickness_without_shifting_cost() {
    let root = content();
    let mut total = [[0; 4]; 2];
    for (seed, x, z) in ORIGINS.into_iter().chain([RIDGE]) {
        let candidate = VanillaDensity::new(seed, &root).unwrap();
        let runtime = &candidate.runtime;
        let mut original = VanillaDensity::from_runtime(Arc::clone(runtime)).unwrap();
        let program = Arc::get_mut(original.block_program.as_mut().unwrap()).unwrap();
        let ids = cave_noises(runtime, program.slab.take().unwrap().clamp);
        let mut full = vec![0.0; candidate.height() as usize * 256];
        original.fill_density_chunk(x, z, &mut full);
        let mut bills = [[[[0; 3]; 4]; 3]; 2];
        let mut rest = [Vec::new(), Vec::new()];
        for (arm, density) in [&original, &candidate].into_iter().enumerate() {
            for pass in 0..3 {
                let before = SAMPLED.get();
                let ((), mut noise) = columns::charges(runtime, false, || {
                    if pass == 2 {
                        return late_reads(density, x, z, &full);
                    }
                    let mask = density.solid_batch([(x, z)].into_iter()).next().unwrap();
                    for (i, &v) in full.iter().enumerate() {
                        assert_eq!(mask.solid(i % 256, i / 256), v > 0.0, "{seed} {x} {z} {i}");
                    }
                });
                for (leaf, id) in ids.into_iter().enumerate() {
                    bills[arm][pass][leaf] = std::mem::take(&mut noise[id]);
                    total[arm][leaf] += bills[arm][pass][leaf][2];
                }
                rest[arm].push((noise, SAMPLED.get() - before));
            }
        }
        assert_eq!(rest[0], rest[1], "other noises {seed} {x} {z}");
        let corners = check_corners(&candidate, x, z);
        println!("slab seed={seed} origin={x},{z} corners={corners} work={bills:?}");
    }
    println!("slab paid octaves [weird,rarity,thickness,elevation]={total:?}");
    for leaf in 0..3 {
        assert!(total[1][leaf] > 0 && total[1][leaf] < total[0][leaf]);
    }
    assert_eq!(total[1][3], total[0][3]);
}
