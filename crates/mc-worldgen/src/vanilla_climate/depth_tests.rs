use super::depth::{DepthGroups, Projection};
use super::*;

const FIELDS: [usize; 6] = [0, 1, 2, 3, 4, 5];
const Y_FREE: [bool; 6] = [true, true, true, true, false, true];

fn row(temperature: i64, depth: [i64; 2]) -> [[i64; 2]; 7] {
    let mut bounds = [[0; 2]; 7];
    bounds[0] = [temperature; 2];
    bounds[4] = depth;
    bounds
}

#[test]
fn nested_intervals_and_ties_keep_tree_not_json_order() {
    let rows = [
        row(0, [0, 0]),
        row(0, [10, 10]),
        row(-20, [0, 10]),
        row(-20, [0, 10]),
        row(31, [2, 9]),
        row(39, [2, 9]),
    ];
    let leaf = |id: usize| Node {
        bounds: rows[id],
        leaf: Some(id),
        children: Vec::new(),
    };
    let tree = Node::branch(vec![
        Node::branch(vec![leaf(3), leaf(1), leaf(5)]),
        Node::branch(vec![leaf(0), leaf(2), leaf(4)]),
    ]);
    let groups = DepthGroups::compile(&rows, FIELDS, &Y_FREE).unwrap();
    let mut cache = None;
    let mut pick =
        |t, depth| Projection::select(&mut cache, &groups, &tree, [t, 0, 0, 0, depth, 0]).unwrap();
    // A minimum by (distance, JSON id) gives the wrong leaf on both ties.
    assert_eq!(pick(0, 5), 1);
    assert_eq!(pick(-20, 4), 3);
    for t in [-30, -20, 0, 5, 20, 34, 40, -20] {
        for d in -8..=18 {
            let mut best = (None, i64::MAX);
            tree.search(&[t, 0, 0, 0, d, 0, 0], &mut best);
            assert_eq!(Some(pick(t, d)), best.0, "t={t} d={d}");
        }
    }
}

#[test]
fn unsupported_presets_and_outliers_defer_to_scalar_search() {
    let rows = [0, 1, 2, 3, 4].map(|i| row(i, [i; 2]));
    assert!(DepthGroups::compile(&rows, FIELDS, &Y_FREE).is_none());
    let mut depends = Y_FREE;
    depends[5] = false;
    assert!(DepthGroups::compile(&rows[..1], FIELDS, &depends).is_none());
    for (axis, range) in [
        (6, [1, 1]),
        (4, [2, 1]),
        (2, [i64::MIN, 0]),
        (1, [0, 500_000_001]),
    ] {
        let mut invalid = rows[0];
        invalid[axis] = range;
        assert!(DepthGroups::compile(&[invalid], FIELDS, &Y_FREE).is_none());
    }
    let bounds = row(-500_000_000, [500_000_000; 2]);
    let tree = Node {
        bounds,
        leaf: Some(0),
        children: vec![],
    };
    let groups = DepthGroups::compile(&[bounds], FIELDS, &Y_FREE).unwrap();
    let mut cache = None;
    for x in [50_000.0, f32::INFINITY, f32::NEG_INFINITY, -0.0, f32::NAN] {
        let query = [x, x, x, x, -x, x].map(quantize);
        assert_eq!(
            Projection::select(&mut cache, &groups, &tree, query),
            (!x.is_infinite()).then_some(0)
        );
    }
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn ocean_depth_tie_uses_first_leaf_unlike_retained_sampler() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let climate = VanillaClimate::new(813, root).unwrap();
    let groups = climate.depth_groups.as_ref().unwrap();
    let point = |depth| [0.2001, 0.0, -1.05, 0.0, depth, 0.0];
    let (lower, first) = climate.select(point(0.4999), None, false);
    let (tie, second) = climate.select(point(0.5), Some(first), false);
    assert!(lower.biome.ends_with("mushroom_fields"));
    assert!(tie.biome.ends_with("deep_lukewarm_ocean"));
    assert_eq!(climate.select(point(0.5), Some(first), true).1, first);
    let mut projected = None;
    for (expected, id) in [(lower, first), (tie, second), (lower, first)] {
        assert_eq!(
            Projection::select(&mut projected, groups, &climate.tree, expected.quantized),
            Some(id)
        );
    }
}
