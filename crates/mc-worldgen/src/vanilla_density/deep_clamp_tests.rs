use super::*;
use crate::vanilla_climate::noise::NoiseFactory;
use crate::vanilla_density::{BlendedNoise, blended::SAMPLED};

fn caves() -> DensityRuntime {
    let noise = BlendedNoise::new(&NoiseFactory::new(813), 0.25, 0.125, 80.0, 160.0, 8.0);
    DensityRuntime {
        nodes: vec![
            Node::Gradient(-64, 64, 12.0, -4.0),
            Node::Blended(0),
            Node::Binary(Binary::Add, 0, 1),
            Node::Constant(-0.64),
            Node::Binary(Binary::Mul, 3, 2),
            Node::Constant(1.5),
            Node::Binary(Binary::Add, 5, 4),
            Node::Clamp(6, -0.0, 0.5),
            Node::Constant(-5.0),
            Node::Marker(Marker::FlatCache, 7),
            Node::Binary(Binary::Add, 7, 9),
            Node::Range(2, -1.0e6, 1.5625, 8, 7),
        ],
        noises: vec![],
        blended: vec![noise],
        fields: HashMap::new(),
        min_y: -64,
        height: 128,
        sea_level: 63,
        cell_width: 4,
        cell_height: 8,
    }
}

fn check(runtime: &DensityRuntime, masks: impl Iterator<Item = u8>) -> usize {
    let positions = [-64, 56, -56, 24, 40, 0, -48, -48].map(|y| Position {
        x: -8,
        y,
        z: 12,
        mode: Mode::Lattice,
    });
    let mut scalar = runtime.sampler();
    let expected = [11, 7, 2, 4, 6].map(|id| {
        let bits = positions.map(|p| eval(runtime, &mut scalar, id, p).to_bits());
        (id, bits)
    });
    let mut batch = DensitySampler::new(runtime);
    batch
        .batch_values
        .resize(runtime.nodes.len(), BatchMemo::default());
    let bound = runtime.blended[0].lattice_bound().unwrap();
    batch.deep_clamp = DeepClamp::find(runtime, 11, 0, bound);
    let mut paid = 0;
    for mask in masks {
        // Keep the original epoch even when a flat-cache child advances it.
        let epoch = batch.batch_epoch + 1;
        let before = SAMPLED.get();
        let partial = batch.eval_new_batch(11, &positions, mask);
        for (lane, value) in partial.iter().enumerate() {
            if mask & (1 << lane) != 0 {
                assert_eq!(value.to_bits(), expected[0].1[lane]);
            }
        }
        let complete = batch.eval_batch(11, &positions, !mask, epoch);
        if mask != u8::MAX {
            assert_eq!(complete.map(f32::to_bits), expected[0].1);
        }
        paid += SAMPLED.get() - before;
        // Exact side consumers, including previously skipped noise and the
        // affine intermediates, can revisit any lanes in this same epoch.
        for (id, want) in expected {
            let values = batch.eval_batch(id, &positions, u8::MAX, epoch);
            assert_eq!(values.map(f32::to_bits), want, "mask={mask} id={id}");
        }
    }
    paid
}

#[test]
fn saturated_caves_still_expose_exact_cheese_and_clamp_for_every_mask_split() {
    let runtime = caves();
    let paid = check(&runtime, 0..=u8::MAX);
    // Even accounting for the adjacent duplicate, there are seven distinct
    // coordinates per query. The low rows need no blended sample at all.
    assert!(paid < 7 * 256);
}

#[test]
fn range_and_clamp_each_need_their_own_bound_and_coordinate_epoch() {
    for (id, node) in [
        (11, Node::Range(2, -1.0e6, 40.0, 8, 7)),
        (11, Node::Range(2, -1.0e6, 1.5625, 8, 10)),
        (5, Node::Constant(30.0)),
        (3, Node::Constant(0.125)),
        (4, Node::Binary(Binary::Mul, 3, 1)),
        (7, Node::Clamp(6, -12.0, 1.0)),
    ] {
        let mut runtime = caves();
        runtime.nodes[id] = node;
        check(&runtime, [0, 0x35, 0xca, u8::MAX].into_iter());
    }
}
