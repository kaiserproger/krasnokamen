//! Capillary supply and root uptake on the serial block owner. The block's
//! moisture property is a display, never a source (including on old fields).
use super::{BlockPos, BlockRegistry, BlockStateId, Kind, TickState, age_of, prop};
use crate::fluids::{Fluid, hydro};

pub(crate) const CAPACITY: u16 = 576;
// At three draws per section a well-lit, optimally spaced field gets about
// six successful rolls/day. Transpire 40 q per actual age gained (~5 L/day).
pub(super) const STAGE: u16 = 40;
const TREE_STAGE: u16 = 240;
const GRASS: u16 = 24;

pub(crate) fn soil(name: &str) -> bool {
    matches!(
        name,
        "farmland"
            | "dirt"
            | "coarse_dirt"
            | "rooted_dirt"
            | "mud"
            | "muddy_mangrove_roots"
            | "moss_block"
            | "pale_moss_block"
            | "grass_block"
            | "podzol"
            | "mycelium"
    )
}

pub(crate) fn rooted(block: &mc_world::BlockState) -> bool {
    let path = block.block.id.path();
    matches!(path, "azalea" | "flowering_azalea" | "sweet_berry_bush")
        || (path.ends_with("_sapling") && path != "bamboo_sapling" && !path.starts_with("potted_"))
        || (path == "mangrove_propagule"
            && block
                .properties
                .iter()
                .any(|(k, v)| k == "hanging" && v == "false"))
}

/// A harvest takes the plant, not the bed. Keep water through tilling,
/// trampling, snowy/age edits and tree rooting; release it on loss of soil.
pub(crate) fn replace(
    water: &mut hydro::Hydrology,
    blocks: &BlockRegistry,
    pos: BlockPos,
    next: u32,
) {
    if let Some(q) = water.soil.get(pos)
        && !blocks
            .by_id(BlockStateId(next))
            .is_some_and(|b| soil(b.block.id.path()))
    {
        water.soil.put(pos, None);
        water.evaporate(u64::from(q));
    }
}

fn stock(state: &TickState, bed: BlockPos) -> u16 {
    state.world.hydro.soil.get(bed).unwrap_or(0)
}

fn store(state: &mut TickState, bed: BlockPos, amount: u16) {
    state
        .world
        .hydro
        .soil
        .put(bed, (amount != 0).then_some(amount));
}

fn moisture(state: &TickState, q: u16) -> u32 {
    state.registry.farming.farmland[usize::from((q * 7).div_ceil(CAPACITY))]
}

pub(super) fn tilled(state: &TickState, at: BlockPos) -> u32 {
    moisture(state, stock(state, at))
}

fn permeable(state: &TickState, at: BlockPos) -> bool {
    hydro::active(state, at)
        && state.world.block_at(at.x, at.y, at.z).is_some_and(|id| {
            matches!(
                state.registry.farming.kind(id),
                Kind::Dirt | Kind::Grass | Kind::Farmland | Kind::Soil | Kind::Mycelium
            )
        })
}

/// Walk the straight segment from centre to centre. At an exact corner
/// both side cells must pass: a diagonal cannot leak through a closed wall.
fn connected(state: &TickState, mut p: BlockPos, to: BlockPos) -> bool {
    let (dx, dz) = (to.x - p.x, to.z - p.z);
    let (mut x, mut z) = (dz.abs(), dx.abs());
    while p.x != to.x || p.z != to.z {
        let along_x = x <= z;
        let along_z = z <= x;
        if along_x
            && along_z
            && (!permeable(
                state,
                BlockPos {
                    x: p.x + dx.signum(),
                    ..p
                },
            ) || !permeable(
                state,
                BlockPos {
                    z: p.z + dz.signum(),
                    ..p
                },
            ))
        {
            return false;
        }
        if along_x {
            p.x += dx.signum();
            x += 2 * dz.abs();
        }
        if along_z {
            p.z += dz.signum();
            z += 2 * dx.abs();
        }
        if p != to && !permeable(state, p) {
            return false;
        }
    }
    true
}

struct Delivery {
    from: BlockPos,
    left: u16,
    delivered: u16,
    loss: u16,
}

impl Delivery {
    fn commit(self, state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>) {
        hydro::write(state, self.from, Fluid::Water, self.left, writes);
        state.world.hydro.evaporate(u64::from(self.loss));
    }
}

/// Find an actual free face, closest ring first. Water above a bank has to
/// enter through that bank, not through an intervening wall or air gap.
fn supply(
    state: &TickState,
    bed: BlockPos,
    radius: i32,
    need: u16,
    minimum: u16,
) -> Option<Delivery> {
    let request = (need * 5).div_ceil(4);
    for r in 0..=radius {
        for dx in -r..=r {
            for dz in -r..=r {
                if dx.abs().max(dz.abs()) != r {
                    continue;
                }
                let bank = BlockPos {
                    x: bed.x + dx,
                    z: bed.z + dz,
                    ..bed
                };
                for dy in 0..=1 {
                    let from = BlockPos {
                        y: bed.y + dy,
                        ..bank
                    };
                    let Some(q) = hydro::free(state, from, Fluid::Water) else {
                        continue;
                    };
                    let take = q.min(request);
                    let delivered = take * 4 / 5;
                    if delivered >= minimum
                        && hydro::active(state, from)
                        && (dy == 0 || permeable(state, bank))
                        && connected(state, bed, bank)
                    {
                        return Some(Delivery {
                            from,
                            left: q - take,
                            delivered,
                            loss: take - delivered,
                        });
                    }
                }
            }
        }
    }
    None
}

fn field_crop(kind: Kind, block: &mc_world::BlockState) -> bool {
    kind == Kind::Crop
        || matches!(
            block.block.id.path(),
            "melon_stem"
                | "pumpkin_stem"
                | "attached_melon_stem"
                | "attached_pumpkin_stem"
                | "pitcher_crop"
        )
}

/// Re-read both ends after any prior sample. A full rain deposit never
/// draws from the lake; the weather flag itself supplies nothing.
pub(super) fn tend(
    state: &mut TickState,
    at: BlockPos,
    id: u32,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    let Some(above) = state.world.block_at(at.x, at.y + 1, at.z) else {
        return;
    };
    if !hydro::active(state, at) {
        return;
    }
    let next = if super::covered_farmland(state, at, id) {
        state.registry.states.dirt
    } else {
        let mut q = stock(state, at);
        let bare = !state
            .registry
            .blocks
            .by_id(BlockStateId(above))
            .is_some_and(|b| field_crop(state.registry.farming.kind(above), b) || rooted(b));
        if q < CAPACITY || bare {
            // At saturation only check for a connection. Never debit it.
            match supply(state, at, 4, (CAPACITY - q).max(1), 1) {
                Some(delivery) if q < CAPACITY => {
                    q += delivery.delivered;
                    delivery.commit(state, writes);
                    store(state, at, q);
                }
                None if bare && q > 0 => {
                    let dry = q.min(12);
                    q -= dry;
                    state.world.hydro.evaporate(u64::from(dry));
                    store(state, at, q);
                }
                _ => {}
            }
        }
        if bare && q == 0 {
            state.registry.states.dirt
        } else {
            moisture(state, q)
        }
    };
    if next != id {
        state.world.set_block(at.x, at.y, at.z, next);
        writes.push((at, next));
    }
}

/// Use paid soil first. Only a real growth event on a bank can tap a free
/// face directly, and never for more than that event's remaining cost.
fn transpire(
    state: &mut TickState,
    bed: BlockPos,
    cost: u16,
    radius: i32,
    writes: Option<&mut Vec<(BlockPos, u32)>>,
) -> bool {
    let q = stock(state, bed);
    if q < cost {
        let Some(writes) = writes else {
            return false;
        };
        let short = cost - q;
        let Some(draw) = supply(state, bed, radius, short, short) else {
            return false;
        };
        draw.commit(state, writes);
    }
    store(state, bed, q.saturating_sub(cost));
    state.world.hydro.evaporate(u64::from(cost));
    true
}

pub(super) fn spread(
    state: &mut TickState,
    source: BlockPos,
    target: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
) -> bool {
    let top = BlockPos {
        y: target.y + 1,
        ..target
    };
    hydro::active(state, source)
        && hydro::active(state, target)
        && state.world.block_at(target.x, target.y, target.z) == Some(state.registry.states.dirt)
        && state.world.hydro.cells.get(top).is_none()
        && state
            .world
            .block_at(top.x, top.y, top.z)
            .is_some_and(|above| {
                super::soil::grass_cover(&state.registry, above) == super::soil::GrassCover::Open
            })
        && transpire(state, target, GRASS, 1, Some(writes))
}

/// The same root pays for natural growth, bees, hand and dispenser meals.
/// Shape plans (including multi-cell trees) must still be valid at commit.
#[derive(Clone, Copy)]
pub(crate) enum Growth {
    Other,
    Root {
        bed: BlockPos,
        id: u32,
        cost: u16,
        bank: bool,
    },
}

impl Growth {
    pub(crate) fn plan(state: &TickState, at: BlockPos, edits: &[(BlockPos, u32)]) -> Option<Self> {
        let blocks = &state.registry.blocks;
        let was = state.world.block_at(at.x, at.y, at.z)?;
        let plant = blocks.by_id(BlockStateId(was))?;
        let bank = rooted(plant);
        if !bank && !field_crop(state.registry.farming.kind(was), plant) {
            return Some(Self::Other);
        }
        let Some(&(_, next)) = edits.iter().find(|&&(p, _)| p == at) else {
            // Unsuccessful azalea rolls do not grow anything.
            return edits.is_empty().then_some(Self::Other);
        };
        if next == was {
            return Some(Self::Other);
        }
        let bed = BlockPos { y: at.y - 1, ..at };
        let id = state.world.block_at(bed.x, bed.y, bed.z)?;
        let supported = if bank {
            soil(blocks.by_id(BlockStateId(id))?.block.id.path())
        } else {
            state.registry.farming.is_farmland(id)
        };
        if !supported || !hydro::active(state, bed) {
            return None;
        }
        for &(pos, _) in edits {
            if !hydro::active(state, pos) || state.world.hydro.cells.get(pos).is_some() {
                return None;
            }
            let old = state.world.block_at(pos.x, pos.y, pos.z)?;
            if crate::fluids::contained(state, old).is_some() {
                return None;
            }
        }
        // A crop sample is a proposed edit, not a reservation. Do not
        // overwrite a neighbour that occupied the upper half in the meantime.
        if plant.block.id.path() == "pitcher_crop"
            && edits.iter().any(|&(p, _)| p.y == at.y + 1)
            && !super::pitcher_space(state, BlockPos { y: at.y + 1, ..at })
        {
            return None;
        }
        let cost = if bank && plant.block.id.path() != "sweet_berry_bush" {
            TREE_STAGE
        } else {
            let (age, max) = age_of(blocks, was)?;
            // Fruit-bearing stems and mature torchflowers change family.
            let after = prop(blocks, next, "age")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(max);
            STAGE * after.saturating_sub(age).max(1) as u16
        };
        Some(Self::Root {
            bed,
            id,
            cost,
            bank,
        })
    }

    /// Freeze the bed read and any visual edit into the *same* approved plan.
    pub(super) fn prepare_meal(
        self,
        state: &TickState,
        plan: &mut mc_plants::rules::Plan,
    ) -> Option<()> {
        if let Self::Root { bed, id, cost, .. } = self {
            let left = stock(state, bed).checked_sub(cost)?;
            if !plan.expects.contains(&(bed, id)) {
                plan.expects.push((bed, id));
            }
            if state.registry.farming.is_farmland(id) {
                let next = moisture(state, left);
                if id != next {
                    plan.writes.push((bed, next));
                }
            }
        }
        Some(())
    }

    pub(crate) fn pay(
        self,
        state: &mut TickState,
        natural: Option<&mut Vec<(BlockPos, u32)>>,
    ) -> bool {
        let Self::Root {
            bed,
            id,
            cost,
            bank,
        } = self
        else {
            return true;
        };
        let mut natural = natural;
        if !transpire(state, bed, cost, 4, natural.as_deref_mut().filter(|_| bank)) {
            return false;
        }
        if let Some(writes) = natural
            && state.registry.farming.is_farmland(id)
        {
            let next = tilled(state, bed);
            if next != id {
                state.world.set_block(bed.x, bed.y, bed.z, next);
                writes.push((bed, next));
            }
        }
        true
    }
}
