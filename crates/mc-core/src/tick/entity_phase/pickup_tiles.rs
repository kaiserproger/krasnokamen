//! First-fit over immutable post-motion items. A tile never crosses a tick or
//! changes slot order; its bounds only reject a whole run of distant items.
use super::EntityId;

const WIDTH: usize = 8;
const EXTENT: f64 = 1.425;

// The transpose is work even for packets discarded by every actor. Four
// actor packets and eight potential item packets amortize it on mixed scans.
pub(super) fn use_tiles(players: usize, items: usize) -> bool {
    players >= 4 * WIDTH && items >= 8 * WIDTH
}

/// Vanilla's inflated player box against an item's .25-wide/.25-high box.
/// Unordered comparisons reject no axis; this is intentional on both paths.
#[inline(always)]
pub(super) fn in_reach(x: f64, y: f64, z: f64, a: f64, b: f64, c: f64) -> bool {
    let dy = b - y;
    !((a - x).abs() >= EXTENT || (c - z).abs() >= EXTENT || dy <= -0.75 || dy >= 2.3)
}

pub(super) fn collect(
    players: &[(EntityId, [f64; 3])],
    items: impl Iterator<Item = (EntityId, [f64; 3])>,
    fits: impl Fn(EntityId, EntityId) -> bool,
    mut emit: impl FnMut(EntityId, EntityId),
) {
    let tiles = Tile::pack(items);
    for actors in players.chunks(WIDTH) {
        // Do not reserve an item here. Independent claimants can see the
        // same item, and only merge may award it after rechecking capacity.
        let mut chosen = [None; WIDTH];
        for (lane, &(actor, pos)) in actors.iter().enumerate() {
            for tile in &tiles {
                if let Some(item) = tile.first(pos, |item| fits(actor, item)) {
                    chosen[lane] = Some(item);
                    break;
                }
            }
        }
        for (&(actor, _), item) in actors.iter().zip(chosen) {
            if let Some(item) = item {
                emit(actor, item);
            }
        }
    }
}

pub(super) struct Tile {
    x: [f64; WIDTH],
    y: [f64; WIDTH],
    z: [f64; WIDTH],
    ids: [EntityId; WIDTH],
    live: u8,
    min_x: f64,
    max_x: f64,
    min_z: f64,
    max_z: f64,
}

impl Tile {
    pub(super) fn pack(mut items: impl Iterator<Item = (EntityId, [f64; 3])>) -> Vec<Self> {
        let mut next = items.next();
        if next.is_none() {
            return Vec::new();
        }
        // The input is the mature subsequence of the item slots. Size the
        // destination once, but do not allocate when every slot is delayed.
        let remaining = items.size_hint().1.unwrap_or(0);
        let mut tiles = Vec::with_capacity(remaining / WIDTH + 1);
        while let Some(first) = next {
            let mut tile = Self {
                x: [0.0; WIDTH],
                y: [0.0; WIDTH],
                z: [0.0; WIDTH],
                ids: [first.0; WIDTH],
                live: 0,
                min_x: f64::INFINITY,
                max_x: f64::NEG_INFINITY,
                min_z: f64::INFINITY,
                max_z: f64::NEG_INFINITY,
            };
            for lane in 0..WIDTH {
                let Some((id, [x, y, z])) = next else { break };
                tile.ids[lane] = id;
                tile.x[lane] = x;
                tile.y[lane] = y;
                tile.z[lane] = z;
                tile.live |= 1 << lane;
                extend(&mut tile.min_x, &mut tile.max_x, x);
                extend(&mut tile.min_z, &mut tile.max_z, z);
                next = items.next();
            }
            tiles.push(tile);
        }
        tiles
    }

    #[inline(always)]
    pub(super) fn outside(&self, [x, _, z]: [f64; 3]) -> bool {
        self.min_z - z >= EXTENT
            || z - self.max_z >= EXTENT
            || self.min_x - x >= EXTENT
            || x - self.max_x >= EXTENT
    }

    fn mask(&self, [x, y, z]: [f64; 3]) -> u8 {
        let mut hits = 0;
        for lane in 0..WIDTH {
            let hit = in_reach(x, y, z, self.x[lane], self.y[lane], self.z[lane]);
            hits |= u8::from(hit) << lane;
        }
        hits & self.live
    }

    #[inline(always)]
    pub(super) fn first(&self, pos: [f64; 3], fits: impl Fn(EntityId) -> bool) -> Option<EntityId> {
        if self.outside(pos) {
            return None;
        }
        let mut hits = self.mask(pos);
        while hits != 0 {
            let id = self.ids[hits.trailing_zeros() as usize];
            if fits(id) {
                return Some(id);
            }
            hits &= hits - 1;
        }
        None
    }
}

#[inline(always)]
fn extend(min: &mut f64, max: &mut f64, v: f64) {
    // The scalar geometry admits unordered deltas on this axis, so such a
    // member must prevent broad rejection on the same axis.
    if v.is_nan() {
        *min = f64::NEG_INFINITY;
        *max = f64::INFINITY;
    } else {
        if v < *min {
            *min = v;
        }
        if v > *max {
            *max = v;
        }
    }
}
