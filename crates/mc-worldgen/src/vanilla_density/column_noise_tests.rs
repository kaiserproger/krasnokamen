use super::*;
use crate::vanilla_climate::noise::NoiseFactory;
use std::cell::RefCell;

// A scalar call pays one lane; a vector call pays all eight.
struct Trace {
    original: bool,
    lanes: Vec<[usize; 2]>,
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

pub(super) fn uncached() -> bool {
    TRACE.with_borrow(|trace| trace.as_ref().is_some_and(|t| t.original))
}

pub(super) fn charge(noise: usize, active: usize, paid: usize) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            trace.lanes[noise][0] += active;
            trace.lanes[noise][1] += paid;
        }
    });
}

pub(super) fn measured<T>(
    runtime: &DensityRuntime,
    original: bool,
    run: impl FnOnce() -> T,
) -> (T, [[usize; 3]; 2]) {
    let ids = [1500.0, 1.0].map(|scale| {
        let mut matching = runtime.nodes.iter().filter_map(|node| match node {
            Node::Noise(id, xz, 0.0) if *xz == scale => Some(*id),
            _ => None,
        });
        let id = matching.next().unwrap();
        assert!(matching.all(|other| other == id));
        id
    });
    assert_ne!(ids[0], ids[1]);
    let (output, cost) = charges(runtime, original, run);
    (output, ids.map(|i| cost[i]))
}

pub(super) fn charges<T>(
    runtime: &DensityRuntime,
    original: bool,
    run: impl FnOnce() -> T,
) -> (T, Vec<[usize; 3]>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TRACE.take();
        }
    }
    let _reset = Reset;
    TRACE.set(Some(Trace {
        original,
        lanes: vec![[0; 2]; runtime.noises.len()],
    }));
    let output = run();
    let cost = TRACE
        .take()
        .unwrap()
        .lanes
        .into_iter()
        .zip(&runtime.noises)
        .map(|([active, paid], n)| {
            let octaves = n
                .first
                .levels
                .iter()
                .chain(&n.second.levels)
                .flatten()
                .count();
            [active, paid, paid * octaves]
        })
        .collect();
    (output, cost)
}

fn fixture(width: i32) -> DensityRuntime {
    let factory = NoiseFactory::new(813);
    let mut noise = factory.normal("minecraft:jagged", -4, &[1.0, 0.0, 0.5]);
    noise.first.levels[0].as_mut().unwrap().yo = -0.0;
    DensityRuntime {
        nodes: vec![
            Node::Noise(0, 1500.0, 0.0),
            Node::Noise(1, 1.0, -0.0),
            Node::Marker(Marker::FlatCache, 1),
            Node::Noise(1, 1.0, 0.125),
            Node::Binary(Binary::Add, 2, 1),
            Node::Gradient(-16, 16, -1.0, 1.0),
            Node::Range(5, -1.0, 0.0, 4, 3),
            Node::Binary(Binary::Add, 6, 0),
            Node::Constant(0.0),
            Node::Noise(usize::MAX, 0.25, 0.0),
            Node::Binary(Binary::Mul, 8, 9),
            Node::Shifted(1, 8, 5, 8, 1.0, 0.0),
            Node::Noise(1, 0.375, 0.0),
            Node::Binary(Binary::Add, 1, 12),
        ],
        noises: vec![noise, factory.normal("minecraft:temperature", -1, &[1.0])],
        blended: vec![],
        fields: HashMap::new(),
        min_y: -16,
        height: 32,
        sea_level: 0,
        cell_width: width,
        cell_height: 8,
    }
}

#[test]
fn exact_noise_does_not_round_to_the_flat_marker_or_leak_across_heights() {
    for width in [1, 2, 4, 8] {
        let runtime = fixture(width);
        let mut sampler = DensitySampler::for_region(&runtime, -5, -5, 7, 7, None);
        sampler
            .batch_values
            .resize(runtime.nodes.len(), Default::default());
        let coords = [
            (-4, -4),
            (-3, -4),
            (-4, -1),
            (1, 0),
            (0, 0),
            (0, 2),
            (4, 4),
            (88, -92),
        ];
        for mode in [Mode::Lattice, Mode::Terrain, Mode::Raw] {
            for (y, mask) in [(-8, 0x35), (0, 0xf0), (13, 0x03), (-1, 0xfa), (8, 0xff)] {
                let positions = coords.map(|(x, z)| Position { x, y, z, mode });
                for id in [7, 1, 2, 0, 3, 10, 11, 13] {
                    for active in [mask, !mask] {
                        let got = sampler.eval_new_batch(id, &positions, active);
                        for (lane, p) in positions.into_iter().enumerate() {
                            if active & (1 << lane) == 0 {
                                continue;
                            }
                            let exact = eval(&runtime, &mut NoCache, id, p).to_bits();
                            assert_eq!(got[lane].to_bits(), exact, "width={width} id={id} y={y}");
                            assert_eq!(eval(&runtime, &mut sampler, id, p).to_bits(), exact);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn scalar_and_batch_share_only_exact_columns_and_charge_padded_lanes() {
    let runtime = fixture(4);
    let points = std::array::from_fn(|i| [i as i32 * 4, 8, -4]);
    for original in [true, false] {
        let (bits, bill) = measured(&runtime, original, || {
            let mut sampler = DensitySampler::for_region(&runtime, 0, -4, 28, -4, None);
            for [x, _, z] in &points[..5] {
                sampler.sample_terrain(0, *x, 0, *z);
            }
            let row = sampler.sample_terrain_batch(0, points);
            for ([x, _, z], value) in points.into_iter().zip(row) {
                assert_eq!(
                    sampler.sample_terrain(0, x, 15, z).to_bits(),
                    value.to_bits()
                );
            }
            row.map(f32::to_bits)
        });
        let exact = points.map(|[x, y, z]| direct_terrain(&runtime, 0, x, y, z).to_bits());
        assert_eq!(bits, exact);
        // Five scalar fills leave three real misses, but still pay for eight
        // SIMD lanes. Each lane runs four nonzero ImprovedNoise octaves.
        let expected = if original { [21, 21, 84] } else { [8, 13, 52] };
        assert_eq!(bill[0], expected);
    }
}
