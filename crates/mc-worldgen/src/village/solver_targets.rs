//! A solve owns the immutable geometry of each tried pool entry. The RNG
//! still sees the full weighted stream and every connector permutation.

use std::cell::OnceCell;

use super::*;

pub(super) struct TargetPool<'a> {
    pub(super) source: &'a ClosurePool,
    entries: OnceCell<Vec<Target>>,
}

impl<'a> TargetPool<'a> {
    pub(super) fn new(source: &'a ClosurePool) -> Self {
        Self {
            source,
            entries: OnceCell::new(),
        }
    }

    pub(super) fn entries(&self) -> &[Target] {
        self.entries.get_or_init(|| {
            self.source
                .elements
                .iter()
                .map(|(weight, element)| Target {
                    weight: *weight,
                    element: placed_element(element, &self.source.id),
                    rotations: Default::default(),
                })
                .collect()
        })
    }

    pub(super) fn append_shuffled<'p>(
        &'p self,
        out: &mut Vec<&'p Target>,
        random: &mut LegacyRandom,
    ) {
        let start = out.len();
        for entry in self.entries() {
            out.extend(std::iter::repeat_n(entry, entry.weight.max(1) as usize));
        }
        // A fallback is shuffled separately, never together with the primary.
        shuffle(&mut out[start..], random);
    }
}

pub(super) struct Target {
    pub(super) weight: u32,
    pub(super) element: PlacedElement,
    rotations: [OnceCell<Oriented>; 4],
}

struct Oriented {
    ranked: Vec<(i32, Jigsaw)>,
    expansion: Option<i32>,
}

impl Target {
    /// Return the expansion and leave the compatible connectors in exact
    /// selection order. A missing box still consumes the connector shuffle.
    pub(super) fn matching<'a>(
        &'a self,
        rotation: Rotation,
        source: &Jigsaw,
        closure: &VillageClosure,
        expansion_hack: bool,
        random: &mut LegacyRandom,
        order: &mut Vec<&'a (i32, Jigsaw)>,
    ) -> Option<i32> {
        let oriented = self.rotations[rotation.turns()].get_or_init(|| {
            let zero = BlockPos { x: 0, y: 0, z: 0 };
            let ranked = ranked_jigsaws(&self.element, closure, zero, rotation);
            let expansion =
                element_bounds(&self.element, closure, zero, rotation).map(|(min, max)| {
                    if !expansion_hack || max.y - min.y + 1 > 16 {
                        0
                    } else {
                        expand_to(closure, min, max, &ranked)
                    }
                });
            Oriented { ranked, expansion }
        });
        order.clear();
        order.extend(&oriented.ranked);
        shuffle(order, random);
        // Filtering commutes with stable sorting, but not with the shuffle.
        order.retain(|(_, target)| can_attach(source, target));
        order.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        oriented.expansion
    }
}

/// Expansion looks at *all* connectors, not just those able to attach to
/// this source. Its maximum is independent of the random permutation.
fn expand_to(
    closure: &VillageClosure,
    min: BlockPos,
    max: BlockPos,
    jigsaws: &[(i32, Jigsaw)],
) -> i32 {
    let mut expand_to = 0;
    for (_, jigsaw) in jigsaws {
        let front = jigsaw.front.step();
        let front_pos = BlockPos {
            x: jigsaw.pos.x + front[0],
            y: jigsaw.pos.y + front[1],
            z: jigsaw.pos.z + front[2],
        };
        if front_pos.x < min.x
            || front_pos.x > max.x
            || front_pos.y < min.y
            || front_pos.y > max.y
            || front_pos.z < min.z
            || front_pos.z > max.z
        {
            continue;
        }
        if let Some(pool) = closure.pool(&jigsaw.pool) {
            let fallback = closure.pool(&pool.fallback).map_or(0, |p| p.max_size);
            expand_to = expand_to.max(pool.max_size.max(fallback));
        }
    }
    expand_to
}
