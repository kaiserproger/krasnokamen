use super::*;
use crate::vanilla_climate::noise::NoiseFactory;

fn caves() -> DensityRuntime {
    let factory = NoiseFactory::new(813);
    DensityRuntime {
        nodes: vec![
            Node::Noise(0, 2.0, 1.0),
            Node::Weird(1, 0, true),
            Node::Noise(2, 2.0, 1.0),
            Node::Constant(-0.35),
            Node::Binary(Binary::Mul, 3, 2),
            Node::Constant(-0.95),
            Node::Binary(Binary::Add, 5, 4),
            Node::Marker(Marker::CacheOnce, 6),
            Node::Constant(0.083),
            Node::Binary(Binary::Mul, 8, 7),
            Node::Binary(Binary::Add, 1, 9),
            Node::Gradient(-64, 64, 8.0, -8.0),
            Node::Mapped(Mapped::Abs, 11),
            Node::Binary(Binary::Add, 12, 7),
            Node::Mapped(Mapped::Cube, 13),
            Node::Binary(Binary::Max, 10, 14),
            Node::Clamp(15, -1.0, 1.0),
            Node::Marker(Marker::FlatCache, 16),
            Node::Binary(Binary::Add, 17, 16),
        ],
        noises: ["rarity", "cave", "thickness"]
            .map(|name| factory.normal(name, -4, &[1.0]))
            .into(),
        blended: vec![],
        fields: HashMap::new(),
        min_y: -64,
        height: 128,
        sea_level: 63,
        cell_width: 4,
        cell_height: 8,
    }
}

fn check(runtime: &DensityRuntime, masks: impl Iterator<Item = u8>) -> [usize; 3] {
    let positions = [-64, -16, -8, -1, 0, 8, 24, 56].map(|y| Position {
        x: -8,
        y,
        z: 4,
        mode: Mode::Lattice,
    });
    let oracle = [16, 15, 14, 10, 7, 1, 0, 18].map(|id| {
        let values = positions.map(|p| eval(runtime, &mut NoCache, id, p).to_bits());
        (id, values)
    });
    let mut sampler = runtime.sampler();
    sampler.cave_slab = CaveSlab::find(runtime, 18);
    sampler
        .batch_values
        .resize(runtime.nodes.len(), BatchMemo::default());
    let mut paid = [0; 3];
    for mask in masks {
        let epoch = sampler.batch_epoch + 1;
        let (_, work) = column_noise_tests::charges(runtime, false, || {
            for active in [mask, !mask] {
                let v = if active == mask {
                    sampler.eval_new_batch(16, &positions, active)
                } else {
                    sampler.eval_batch(16, &positions, active, epoch)
                };
                for (i, value) in v.iter().enumerate() {
                    if active & (1 << i) != 0 {
                        assert_eq!(value.to_bits(), oracle[0].1[i], "mask={mask} lane={i}");
                    }
                }
            }
        });
        for (acc, counts) in paid.iter_mut().zip(work) {
            *acc += counts[0];
        }
        // A second consumer needs the true max and both operands, including
        // skipped lanes; the nested flat consumer has another coordinate epoch.
        for (id, want) in oracle {
            let got = sampler.eval_batch(id, &positions, u8::MAX, epoch);
            assert_eq!(got.map(f32::to_bits), want, "mask={mask} id={id}");
        }
    }
    paid
}

#[test]
fn far_layers_skip_all_three_noises_but_revisits_get_exact_unclamped_values() {
    let paid = check(&caves(), 0..=u8::MAX);
    // At Y=-64 and 56 even the thinnest possible cave is out of reach.
    // All six interior positions still take the ordinary path, including Y=24.
    assert_eq!(paid, [6 * 256; 3]);
}

#[test]
fn altered_thickness_non_cubic_choice_and_signed_ties_preserve_the_scalar_result() {
    for (id, node) in [
        (3, Node::Constant(0.625)),
        (3, Node::Constant(1.0e38)),
        (5, Node::Constant(-10.0)),
        (7, Node::Constant(-1.0)),
        (7, Node::Constant(-0.0)),
        (10, Node::Constant(-0.0)),
        (14, Node::Mapped(Mapped::Square, 13)),
        (15, Node::Binary(Binary::Min, 10, 14)),
        (16, Node::Clamp(15, -1000.0, 1000.0)),
        (16, Node::Clamp(15, -1.0, -0.0)),
    ] {
        let mut runtime = caves();
        runtime.nodes[id] = node;
        check(&runtime, [0, 0x35, 0xca, u8::MAX].into_iter());
    }
}

#[test]
fn ceiling_tie_keeps_positive_zero_and_a_dominant_left_arm_keeps_distance_lazy() {
    let mut runtime = caves();
    runtime.nodes[7] = Node::Constant(-0.0);
    runtime.nodes[10] = Node::Constant(0.0);
    runtime.nodes[16] = Node::Clamp(15, -1.0, -0.0);
    check(&runtime, [0x10, 0xfe, 0xff].into_iter());

    // The old Max's strict upper-bound test declines the entire right
    // operand here. Computing even its distance first would pay noise 0.
    runtime.nodes[10] = Node::Constant(1.0e6);
    runtime.nodes[12] = Node::Mapped(Mapped::Abs, 0);
    assert_eq!(check(&runtime, [0x35, 0xff].into_iter()), [0; 3]);
}
