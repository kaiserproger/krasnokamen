use super::super::VanillaClimate;
use super::*;
use std::cell::Cell;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Work {
    pub(super) tree: usize,
    pub(super) penalties: usize,
    pub(super) cuts: usize,
    pub(super) grid: usize,
    pub(super) sparse: usize,
}

thread_local! {
    static WORK: Cell<Work> = Cell::default();
}

pub(super) fn charge(update: impl FnOnce(&mut Work)) {
    let mut work = WORK.get();
    update(&mut work);
    WORK.set(work);
}

fn tiled() -> Vec<[Range; 7]> {
    let mut rows = Vec::new();
    for mask in 0..32 {
        for depth in [-8, 8] {
            let mut row = [[0; 2]; 7];
            row[4] = [depth; 2];
            for (bit, axis) in AXES.into_iter().enumerate() {
                row[axis] = if mask & (1 << bit) == 0 {
                    [-4, 0]
                } else {
                    [0, 7]
                };
            }
            rows.push(row);
        }
    }
    for x in [-40, 40] {
        let mut row = [[0; 2]; 7];
        row[0] = [x; 2];
        row[4] = [-3, 3];
        rows.push(row);
    }
    rows
}

fn compiled(rows: &[[Range; 7]]) -> (Node, DepthGroups) {
    // DFS is deliberately the reverse of the source order.
    let tree = Node::branch(
        (0..rows.len())
            .rev()
            .map(|id| Node {
                bounds: rows[id],
                leaf: Some(id),
                children: Vec::new(),
            })
            .collect(),
    );
    let groups = DepthGroups::compile(rows, [0, 1, 2, 3, 4, 5], &[true; 6])
        .unwrap()
        .indexed(&tree, rows);
    (tree, groups)
}

fn compare(tree: &Node, groups: &DepthGroups, q: [i64; 6], cache: &mut Option<Projection>) {
    let mut best = (None, i64::MAX);
    let mut key = [0; 7];
    key[..6].copy_from_slice(&q);
    tree.search(&key, &mut best);
    assert_eq!(Projection::select(cache, groups, tree, q), best.0, "{q:?}");
}

#[test]
fn faces_corners_and_outside_distances_preserve_the_first_dfs_leaf() {
    let (tree, groups) = compiled(&tiled());
    let mut cache = None;
    WORK.take();
    for mut code in 0..5usize.pow(5) {
        let mut q = [0; 6];
        for axis in AXES {
            q[axis] = [-4, -1, 0, 1, 7][code % 5];
            code /= 5;
        }
        for d in [-8, 0, 8] {
            q[4] = d;
            compare(&tree, &groups, q, &mut cache);
        }
    }
    for x in [-500_000_000, -40, -6, 9, 40, 500_000_000] {
        for y in [-500_000_000, 0, 500_000_000] {
            compare(&tree, &groups, [x, y, 0, 0, 2, 0], &mut cache);
        }
    }
    assert_eq!(
        Projection::select(&mut cache, &groups, &tree, [0; 6]),
        Some(63)
    );
    let work = WORK.take();
    assert!(work.grid > work.sparse && work.tree == 0);
}

#[test]
fn gaps_overlaps_and_point_leaves_do_not_lose_a_nearest_biome() {
    let mut hole = tiled();
    hole.remove(0);
    let mut overlap = tiled();
    overlap[0][0] = [-4, 3];
    let mut point = tiled();
    point[0][0] = [-4, -4];
    let mut huge = tiled();
    for (i, row) in huge[..64].iter_mut().enumerate() {
        for axis in AXES {
            row[axis] = [i as i64, i as i64 + 1];
        }
    }
    for rows in [hole, overlap, point, huge] {
        let (tree, groups) = compiled(&rows);
        let mut cache = None;
        WORK.take();
        for x in [-5, -4, -3, 0, 1, 5, 37] {
            compare(&tree, &groups, [x, -2, -2, -2, -8, -2], &mut cache);
        }
        let work = WORK.take();
        assert!(work.tree > 0 && work.grid == 0);
    }
}

fn columns(c: &VanillaClimate, x: i32, z: i32, bottom: i32, height: usize) -> Work {
    let mut sampler = c.column_sampler();
    let mut names = Vec::with_capacity(height * 4);
    let mut humidity = vec![0.0; height / 4];
    WORK.take();
    for i in 0..16 {
        let wx = 16 * x + (i % 4) * 4;
        let wz = 16 * z + (i / 4) * 4;
        let start = names.len();
        sampler.fill_quarts(wx, bottom, wz, &mut names, &mut humidity);
        assert_eq!(names.len(), start + humidity.len());
        for (q, h) in humidity.iter().enumerate() {
            let sample = c.sample(wx, bottom + 4 * q as i32, wz);
            assert!(
                std::ptr::eq(names[start + q], sample.biome),
                "{wx} {q} {wz}"
            );
            assert_eq!(h.to_bits(), sample.climate[1].to_bits());
        }
    }
    WORK.take()
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn real_quart_runs_replace_tree_visits_without_changing_any_leaf_or_humidity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    for (seed, x, z, bottom, height) in [
        (813, -1, -1, -64, 384),
        (712816, 0, 0, -64, 384),
        (24, -4, 3, -64, 384),
        (42, -33, -12, -64, 384),
        (100, 7, 0, -64, 384),
        (813, 2, -3, -128, 496),
        (42, -2, 0, -32, 192),
        (813, 384, -256, -64, 384),
        (813, 448, -320, -64, 384),
        (813, 512, -384, -64, 384),
        (813, 726, -1210, -64, 384),
    ] {
        let mut climate = VanillaClimate::new(seed, &root).unwrap();
        let atlas = climate.depth_groups.as_mut().unwrap().atlas.take().unwrap();
        let bytes = atlas.bytes();
        let old = columns(&climate, x, z, bottom, height);
        climate.depth_groups.as_mut().unwrap().atlas = Some(atlas);
        let new = columns(&climate, x, z, bottom, height);
        println!("atlas {seed} {x} {z} {bottom} {height} bytes={bytes} old={old:?} new={new:?}");
        assert_eq!(new.tree, 0);
        assert!(new.grid > 0 && new.sparse > 0);
        assert!(new.grid + new.sparse + new.cuts < old.tree);
        assert!(new.penalties < old.penalties);
    }
}
