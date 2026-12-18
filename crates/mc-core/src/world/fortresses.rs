//! Start metadata for the chunks a natural pack can visit. A start is an
//! immutable generation fact: block edits change support, not the volume.
use super::{Arc, Chunk, ChunkPos, HashMap, HashSet};
use mc_chunk_loader::StartProbe;
use mc_world::BlockPos;
use mc_world::structure_starts::{NativeBounds, NativeStart, native_bounds};
use mc_worldgen::NetherGenerator;

const ID: &str = "minecraft:fortress";

/// With the anchor at local (8,8) and extent at most 39, only these 25 chunks
/// can own an intersecting start. Seed alone is never placement evidence.
fn neighbourhood(pos: ChunkPos) -> impl Iterator<Item = ChunkPos> {
    (pos.x - 2..=pos.x + 2)
        .flat_map(move |x| (pos.z - 2..=pos.z + 2).map(move |z| ChunkPos { x, z }))
}

#[derive(Default)]
struct Cell {
    /// Pending loads and resident/recent chunks needing this neighbour.
    readers: u16,
    /// Resident/recent custody or a permanent failed-load tombstone.
    retained: bool,
    /// Whether that admission also holds the 24 neighbouring cells.
    covered: bool,
    /// Set only by a successful pinned read with no saved coverage.
    uncovered: bool,
    /// Which neighbouring owners actually wrote this column (one bit per
    /// neighbourhood slot). Never project a link onto any other column.
    cross_owners: u32,
    citadel_owners: u32,
    /// None after a joined metadata read or an authoritative admission.
    probe: Option<Arc<StartProbe>>,
}

/// A decoded owner applies throughout its bounds. With no saved owner,
/// reconstruction is valid only in columns carrying that layout's own link.
enum Layout {
    Cross,
    Citadel {
        shape: Citadel,
        link_only: bool,
    },
    /// Neither layout may be granted. Only points that could intersect
    /// a valid start of this seed must abstain from a biome decision.
    Unavailable(Citadel),
}

struct Citadel {
    bounds: NativeBounds,
    pieces: Vec<(BlockPos, BlockPos)>,
}

impl Citadel {
    fn new(seed: i64, pos: ChunkPos) -> Self {
        let (bounds, pieces) = NetherGenerator::citadel_geometry(seed, pos);
        Self { bounds, pieces }
    }

    fn contains(&self, p: BlockPos, bricks: &mut impl FnMut() -> bool) -> bool {
        inside(p, self.bounds.min, self.bounds.max)
            && (self.pieces.iter().any(|&(a, b)| inside(p, a, b)) || bricks())
    }
}

fn inside(p: BlockPos, min: BlockPos, max: BlockPos) -> bool {
    (min.x..=max.x).contains(&p.x)
        && (min.y..=max.y).contains(&p.y)
        && (min.z..=max.z).contains(&p.z)
}

fn owner_mask(pos: ChunkPos, owners: impl Iterator<Item = ChunkPos>) -> u32 {
    // Both link decoders have validated the 5x5 window. Same order as
    // neighbourhood(), including the unused central bit.
    owners.fold(0, |bits, owner| {
        let bit = (owner.x - pos.x + 2) * 5 + owner.z - pos.z + 2;
        bits | (1 << bit)
    })
}

#[derive(Default)]
pub(crate) struct Starts {
    seed: i64,
    cells: HashMap<ChunkPos, Cell>,
    tickets: HashSet<u64>,
    /// Checkpoint-owned columns with no joined survey yet.
    gaps: HashMap<ChunkPos, Option<u64>>,
    layouts: HashMap<ChunkPos, Layout>,
    #[cfg(test)]
    pub(crate) probes: usize,
}

impl Starts {
    pub(super) fn new(seed: i64) -> Self {
        Self {
            seed,
            ..Self::default()
        }
    }

    pub(super) fn needs_survey(&mut self, pos: ChunkPos) {
        self.gaps.insert(pos, None);
    }

    pub(super) fn next_gap(&self, want: &HashMap<ChunkPos, i32>) -> Option<ChunkPos> {
        self.gaps
            .keys()
            .filter_map(|key| {
                want.get(key)
                    .map(|priority| (*priority, key.x, key.z, *key))
            })
            .min_by_key(|(priority, x, z, _)| (*priority, *x, *z))
            .map(|(_, _, _, pos)| pos)
    }

    pub(super) fn surveying(&mut self, pos: ChunkPos, ticket: u64) {
        self.gaps.insert(pos, Some(ticket));
    }

    pub(super) fn request(&mut self, pos: ChunkPos, ticket: u64) -> Vec<Arc<StartProbe>> {
        self.tickets.insert(ticket);
        let mut probes = Vec::new();
        for key in neighbourhood(pos).filter(|key| *key != pos) {
            let cell = self.cells.entry(key).or_insert_with(|| Cell {
                probe: Some(Arc::new(StartProbe::new(key, ID))),
                ..Cell::default()
            });
            cell.readers += 1;
            if let Some(probe) = &cell.probe {
                probes.push(Arc::clone(probe));
            }
        }
        probes
    }

    /// Count unique reads dispatched, not reservations returned by a full
    /// worker queue. A shared OnceLock has just one first reader.
    #[cfg(test)]
    pub(super) fn measure_dispatch(&mut self, pos: ChunkPos, ticket: u64) {
        if self.tickets.contains(&ticket) {
            self.probes += neighbourhood(pos)
                .filter(|key| *key != pos)
                .filter(|key| {
                    let cell = &self.cells[key];
                    cell.readers == 1 && cell.probe.is_some()
                })
                .count();
        }
    }

    /// Join only the accepted ticket. Other overlapping jobs share the read
    /// but retain their own references, including after a cancelled dispatch.
    pub(super) fn finish(&mut self, pos: ChunkPos, ticket: u64, admitted: bool) {
        if !self.tickets.remove(&ticket) {
            return;
        }
        if !admitted {
            self.release(pos);
            return;
        }
        self.gaps.remove(&pos);
        let local = self.cells.get_mut(&pos).expect("admitted start cell");
        local.covered = true;
        let links = local.citadel_owners;
        for (index, key) in neighbourhood(pos).enumerate() {
            if key == pos {
                continue;
            }
            let cell = self.cells.get_mut(&key).expect("reserved start cell");
            if let Some(probe) = cell.probe.take() {
                match probe.result() {
                    Some(Ok(start)) => self.record(key, start),
                    Some(Err(reason)) => {
                        tracing::warn!(?key, reason, "unavailable neighbouring structure metadata");
                        self.quarantine(key);
                    }
                    None => {
                        // A closed survey did not join this read. A later ticket
                        // sharing the same OnceLock can still supply the answer.
                        cell.probe = Some(probe);
                        self.quarantine(key);
                    }
                }
            }
            if links & (1 << index) != 0 && self.cells[&key].uncovered {
                self.layouts.entry(key).or_insert_with(|| Layout::Citadel {
                    shape: Citadel::new(self.seed, key),
                    link_only: true,
                });
            }
        }
    }

    /// An admission always wins over an older snapshot (in particular a
    /// negative read made before a new start's baseline reached storage).
    pub(super) fn observe(&mut self, chunk: &Chunk) {
        let cell = self.cells.entry(chunk.pos).or_default();
        cell.retained = true;
        cell.probe = None;
        cell.uncovered = false;
        cell.cross_owners = 0;
        cell.citadel_owners = 0;
        match native_bounds(&chunk.extras, chunk.pos, ID) {
            Ok(start) => {
                // Local provenance fills a missing start, never a competing
                // native/foreign layout or a failed validation.
                if start == NativeStart::CoveredEmpty {
                    cell.cross_owners =
                        owner_mask(chunk.pos, NetherGenerator::legacy_fortress_owners(chunk));
                    cell.citadel_owners =
                        owner_mask(chunk.pos, NetherGenerator::citadel_owners(chunk));
                }
                self.record(chunk.pos, start);
            }
            Err(_) => self.quarantine(chunk.pos),
        }
    }

    fn quarantine(&mut self, pos: ChunkPos) {
        self.layouts
            .insert(pos, Layout::Unavailable(Citadel::new(self.seed, pos)));
    }

    fn record(&mut self, pos: ChunkPos, start: NativeStart) {
        self.cells
            .get_mut(&pos)
            .expect("reserved start cell")
            .uncovered = start == NativeStart::Uncovered;
        let previous = self.layouts.remove(&pos);
        // An overlapping ticket can finish a read for a column that has
        // already joined. Its link is local to that column, not the finisher.
        if start == NativeStart::Uncovered
            && let Some(Layout::Unavailable(shape)) = previous
        {
            self.layouts.insert(
                pos,
                Layout::Citadel {
                    shape,
                    link_only: true,
                },
            );
        }
        let NativeStart::Bounds(bounds) = start else {
            return;
        };
        let (x, z) = (pos.x * 16 + 8, pos.z * 16 + 8);
        if bounds.anchor != (BlockPos { x, y: 65, z }) {
            return;
        }
        if bounds.min
            == (BlockPos {
                x: x - 32,
                y: 30,
                z: z - 32,
            })
            && bounds.max
                == (BlockPos {
                    x: x + 32,
                    y: 71,
                    z: z + 32,
                })
        {
            self.layouts.insert(pos, Layout::Cross);
        } else if (89..=91).contains(&bounds.max.y) {
            let shape = Citadel::new(self.seed, pos);
            if bounds == shape.bounds {
                self.layouts.insert(
                    pos,
                    Layout::Citadel {
                        shape,
                        link_only: false,
                    },
                );
            }
        }
    }

    fn release(&mut self, pos: ChunkPos) {
        for key in neighbourhood(pos).filter(|key| *key != pos) {
            let cell = self.cells.get_mut(&key).expect("reserved start cell");
            cell.readers -= 1;
            if cell.readers == 0 && !cell.retained {
                self.cells.remove(&key);
                self.layouts.remove(&key);
            }
        }
    }

    /// Recent images keep their dependencies. Drop them on actual cache
    /// eviction or transfer out of chunk custody, not on a recent hit.
    pub(super) fn forget(&mut self, pos: ChunkPos) {
        if let Some(Some(ticket)) = self.gaps.remove(&pos) {
            self.finish(pos, ticket, false);
        }
        let Some(cell) = self.cells.get_mut(&pos) else {
            return;
        };
        cell.retained = false;
        cell.cross_owners = 0;
        cell.citadel_owners = 0;
        let covered = std::mem::take(&mut cell.covered);
        if cell.readers == 0 {
            self.cells.remove(&pos);
            self.layouts.remove(&pos);
        }
        if covered {
            self.release(pos);
        }
    }

    pub(super) fn reject(&mut self, pos: ChunkPos) {
        self.forget(pos);
        // Like ChunkWorld::failed, this outlives the final reader. A
        // subsequent neighbour must not resurrect the old on-disk marker.
        let cell = self.cells.entry(pos).or_default();
        cell.retained = true;
        cell.probe = None;
        cell.uncovered = false;
        self.quarantine(pos);
    }

    /// `None` means an intersecting start was unreadable, not a known
    /// absence. Do not fabricate either a structure or biome pack there.
    pub(crate) fn contains(
        &self,
        x: i32,
        y: i32,
        z: i32,
        mut on_bricks: impl FnMut() -> bool,
    ) -> Option<bool> {
        if !(30..=91).contains(&y) {
            return Some(false);
        }
        let cell = ChunkPos {
            x: x.div_euclid(16),
            z: z.div_euclid(16),
        };
        if self.gaps.contains_key(&cell) {
            return None;
        }
        let (cross, citadel) = self
            .cells
            .get(&cell)
            .map_or((0, 0), |entry| (entry.cross_owners, entry.citadel_owners));
        if cross == 0 && self.layouts.is_empty() {
            return Some(false);
        }
        let mut known = true;
        let mut support = None;
        let mut bricks = || *support.get_or_insert_with(&mut on_bricks);
        let p = BlockPos { x, y, z };
        for (index, start) in neighbourhood(cell).enumerate() {
            let (dx, dz) = (x - (start.x * 16 + 8), z - (start.z * 16 + 8));
            if dx.abs() > 39 || dz.abs() > 39 {
                continue;
            }
            let layout = self.layouts.get(&start);
            let bit = 1 << index;
            let missing = matches!(layout, Some(Layout::Unavailable(_)));
            let in_citadel = match layout {
                Some(Layout::Unavailable(shape)) => shape.contains(p, &mut bricks),
                Some(Layout::Citadel { shape, link_only }) => {
                    (!link_only || citadel & bit != 0) && shape.contains(p, &mut bricks)
                }
                _ => false,
            };
            if in_citadel
                || (y <= 71
                    && dx.abs() <= 32
                    && dz.abs() <= 32
                    && (missing
                        || matches!(layout, Some(Layout::Cross))
                        || (cross & bit != 0
                            && self.cells.get(&start).is_some_and(|entry| entry.uncovered)))
                    && (NetherGenerator::legacy_fortress_piece(dx, y, dz) || bricks()))
            {
                if !missing {
                    return Some(true);
                }
                known = false;
            }
        }
        known.then_some(false)
    }
}
