//! Overworld noise aquifers, applied after either CPU or GPU density filling.
//!
//! Cell geometry, fluid levels and pressure follow the 26.3
//! `Aquifer.NoiseBasedAquifer` implementation. The solid grid contains only
//! density signs, so barrier comparisons use the numeric terrain sampler.
use super::{DensitySampler, Id, VanillaDensity};
use crate::vanilla_climate::noise::NoiseFactory;

const OFFSETS: [(i32, i32); 13] = [
    (0, 0),
    (-2, -1),
    (-1, -1),
    (0, -1),
    (1, -1),
    (-3, 0),
    (-2, 0),
    (-1, 0),
    (1, 0),
    (-2, 1),
    (-1, 1),
    (0, 1),
    (1, 1),
];
const DRY: i32 = -32512;

type Point = (i32, i32, i32);
#[derive(Clone, Copy)]
struct Status {
    level: i32,
    lava: bool,
}
impl Status {
    fn at(self, y: i32) -> Fluid {
        if y >= self.level {
            Fluid::Air
        } else if self.lava {
            Fluid::Lava
        } else {
            Fluid::Water
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fluid {
    Air,
    Water,
    Lava,
    Solid,
}

// Adjacent columns usually visit several of the same 12-block bands. Keep a
// short rolling window, not a height-sized grid. A slot collision only evicts
// projections; centers and their lazy statuses still belong to `cells`.
struct Stripe {
    grid: Point,
    binding: Option<Binding>,
    column: (i32, i32),
    sites: [Point; 12],
    ranks: [[i16; 12]; 3],
}

impl Stripe {
    // At fixed (x,z), all twelve Y lanes share the sites and horizontal
    // distances. Rank just geometry: never resolve a status ahead of demand.
    fn project(sites: &[Point; 12], x: i32, bottom: i32, z: i32) -> [[i16; 12]; 3] {
        let mut best = [[i16::MAX; 12]; 3];
        for (i, &(px, py, pz)) in sites.iter().enumerate() {
            // |dx|, |dz| <= 20, |dy| <= 22. Even 16*(800+484)+11 fits
            // i16. Reverse site index makes the later equal distance win.
            let base = (((px - x).pow(2) + (pz - z).pow(2)) * 16 + 11 - i as i32) as i16;
            let dy = (bottom - py) as i16;
            for lane in 0..12 {
                // No intermediate can overflow; keep the independent lanes
                // vectorizable even when overflow checking is enabled.
                let delta = dy.wrapping_add(lane as i16);
                let distance = base.wrapping_add(delta.wrapping_mul(delta) << 4);
                let second = best[0][lane].max(distance);
                best[0][lane] = best[0][lane].min(distance);
                best[2][lane] = best[2][lane].min(best[1][lane].max(second));
                best[1][lane] = best[1][lane].min(second);
            }
        }
        best
    }
}

// A center is exactly its three bounded random offsets from the cell origin.
// The level is data (including DRY), never an occupancy sentinel.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Vacant,
    Center,
    Water,
    Lava,
}

#[derive(Clone, Copy, Default)]
struct Cell {
    level: i32,
    offset: [u8; 3],
    phase: Phase,
}

impl Cell {
    fn point(self, (x, y, z): Point) -> Point {
        let [dx, dy, dz] = self.offset;
        (
            x * 16 + i32::from(dx),
            y * 12 + i32::from(dy),
            z * 16 + i32::from(dz),
        )
    }

    fn center(&mut self, key: Point, random: &NoiseFactory) -> Point {
        if self.phase == Phase::Vacant {
            let mut r = random.at(key.0, key.1, key.2);
            self.offset = [
                r.next_int_bounded(10) as u8,
                r.next_int_bounded(9) as u8,
                r.next_int_bounded(10) as u8,
            ];
            self.phase = Phase::Center;
        }
        self.point(key)
    }

    fn status(self) -> Option<Status> {
        match self.phase {
            Phase::Vacant => unreachable!("status before center"),
            Phase::Center => None,
            Phase::Water | Phase::Lava => Some(Status {
                level: self.level,
                lava: self.phase == Phase::Lava,
            }),
        }
    }

    fn set(&mut self, status: Status) {
        self.level = status.level;
        self.phase = if status.lava {
            Phase::Lava
        } else {
            Phase::Water
        };
    }
}

// Each of the three Y rows has four corners, in dx/dy/dz encounter
// order. A tile can move on insertion; row ordinals within it cannot.
#[derive(Clone, Copy)]
struct Binding {
    tile: usize,
    rows: [u8; 3],
    lane: u8,
}

impl Binding {
    fn address(self, i: usize) -> Address {
        Address {
            tile: self.tile,
            row: usize::from(self.rows[i / 2 % 3]),
            lane: usize::from(self.lane) + 3 * (i / 6) + i % 2,
        }
    }
}

fn cell(grid: Point, i: usize) -> Point {
    let i = i as i32;
    (grid.0 + i / 6, grid.1 + i / 2 % 3 - 1, grid.2 + i % 2)
}

struct Nearest {
    grid: Point,
    keys: [i16; 3],
    binding: Option<Binding>,
}

impl Nearest {
    fn distance(&self, rank: usize) -> i32 {
        i32::from(self.keys[rank] >> 4)
    }
    fn index(&self, rank: usize) -> usize {
        11 - (self.keys[rank] as usize & 15)
    }
}

struct Tile {
    key: Point,
    // Zero means absent. Row ordinals remain valid across allocation growth.
    directory: [u8; 64],
    rows: Vec<[Cell; 9]>,
}

impl Tile {
    fn row(&mut self, y: usize) -> usize {
        let ordinal = self.directory[y];
        if ordinal != 0 {
            return usize::from(ordinal - 1);
        }
        let n = self.rows.len();
        if n == self.rows.capacity() {
            self.rows.reserve_exact(n.min(64 - n));
        }
        self.rows.push([Cell::default(); 9]);
        self.directory[y] = (n + 1) as u8;
        n
    }
}

// Addresses live only from a status read through its first write. Status
// evaluation can grow surfaces, but never inserts a tile or changes a row.
#[derive(Clone, Copy)]
struct Address {
    tile: usize,
    row: usize,
    lane: usize,
}

#[derive(Default)]
struct Cells {
    origin: (i32, i32),
    tiles: Vec<Tile>,
    stripes: [Option<Stripe>; 4],
}

impl Cells {
    fn split(&self, (x, y, z): Point) -> (Point, usize, usize) {
        let x = i64::from(x) - i64::from(self.origin.0);
        let y = i64::from(y) + 6;
        let z = i64::from(z) - i64::from(self.origin.1);
        if (0..3).contains(&x) && (0..3).contains(&z) && (0..64).contains(&y) {
            return ((0, 0, 0), y as usize, (3 * x + z) as usize);
        }
        let tile = (
            x.div_euclid(3) as i32,
            y.div_euclid(64) as i32,
            z.div_euclid(3) as i32,
        );
        let lane = 3 * x.rem_euclid(3) + z.rem_euclid(3);
        (tile, y.rem_euclid(64) as usize, lane as usize)
    }

    fn locate(&self, key: Point) -> Result<usize, usize> {
        if self.tiles.first().is_some_and(|tile| tile.key == key) {
            Ok(0)
        } else {
            self.tiles.binary_search_by_key(&key, |tile| tile.key)
        }
    }

    fn open(&mut self, key: Point) -> usize {
        match self.locate(key) {
            Ok(i) => i,
            Err(i) => {
                if self.tiles.is_empty() {
                    self.tiles.reserve_exact(1);
                } else if i < self.tiles.len() {
                    // Only insertion before an existing tile moves its index.
                    // Repair at most four bindings, never one per query.
                    for stripe in self.stripes.iter_mut().flatten() {
                        if let Some(b) = &mut stripe.binding
                            && b.tile >= i
                        {
                            b.tile += 1;
                        }
                    }
                }
                self.tiles.insert(
                    i,
                    Tile {
                        key,
                        directory: [0; 64],
                        rows: Vec::with_capacity(3),
                    },
                );
                i
            }
        }
    }

    fn slot(&mut self, cell: Point) -> &mut Cell {
        let (key, y, lane) = self.split(cell);
        let i = self.open(key);
        let tile = &mut self.tiles[i];
        let row = tile.row(y);
        &mut tile.rows[row][lane]
    }

    fn sites(
        &mut self,
        x: i32,
        z: i32,
        cell: impl Fn(usize) -> Point,
        random: &NoiseFactory,
    ) -> ([Point; 12], Option<Binding>) {
        if self.tiles.is_empty() {
            // For a 16-wide chunk the shifted grid and its +1 neighbor
            // cover just three cells on each horizontal axis.
            self.origin = (x.div_euclid(16) - 1, z.div_euclid(16) - 1);
        }
        let (key, y, lane) = self.split(cell(0));
        if y >= 62 || lane >= 6 || lane % 3 == 2 {
            // A tile boundary can split a stencil. Don't retain references
            // or tile indices across sorted insertions.
            let sites = std::array::from_fn(|i| {
                let key = cell(i);
                self.slot(key).center(key, random)
            });
            return (sites, None);
        }
        let index = self.open(key);
        let tile = &mut self.tiles[index];
        let binding = Binding {
            tile: index,
            rows: std::array::from_fn(|i| tile.row(y + i) as u8),
            lane: lane as u8,
        };
        let sites = std::array::from_fn(|i| {
            let a = binding.address(i);
            tile.rows[a.row][a.lane].center(cell(i), random)
        });
        (sites, Some(binding))
    }

    fn read(&self, cell: Point) -> (Address, Cell) {
        let (key, y, lane) = self.split(cell);
        let tile = self.locate(key).unwrap();
        let data = &self.tiles[tile];
        let row = usize::from(data.directory[y]) - 1;
        (Address { tile, row, lane }, data.rows[row][lane])
    }

    fn write(&mut self, address: Address, status: Status) {
        self.tiles[address.tile].rows[address.row][address.lane].set(status);
    }
}

pub(crate) struct Aquifer<'a> {
    density: &'a VanillaDensity,
    sampler: DensitySampler<'a>,
    random: NoiseFactory,
    barrier: Id,
    floodedness: Id,
    spread: Id,
    lava: Id,
    erosion: Id,
    depth: Id,
    cells: Cells,
}
impl<'a> Aquifer<'a> {
    pub(crate) fn new(density: &'a VanillaDensity, seed: u64) -> Self {
        let runtime = &density.runtime;
        Self {
            density,
            sampler: runtime.sampler(),
            random: NoiseFactory::new(seed)
                .random("minecraft:aquifer")
                .positional(),
            barrier: runtime.field("barrier").expect("overworld barrier"),
            floodedness: runtime
                .field("fluid_level_floodedness")
                .expect("overworld floodedness"),
            spread: runtime
                .field("fluid_level_spread")
                .expect("overworld spread"),
            lava: runtime.field("lava").expect("overworld lava"),
            erosion: runtime.field("erosion").expect("overworld erosion"),
            depth: runtime.field("depth").expect("overworld depth"),
            cells: Cells::default(),
        }
    }
    fn global(&self, y: i32) -> Status {
        if y < -54 {
            Status {
                level: -54,
                lava: true,
            }
        } else {
            Status {
                level: self.density.sea_level(),
                lava: false,
            }
        }
    }
    fn sample(&mut self, id: Id, x: i32, y: i32, z: i32) -> f64 {
        f64::from(self.sampler.sample_terrain(id, x, y, z))
    }
    fn surface(&mut self, x: i32, z: i32) -> i32 {
        self.density
            .preliminary_surface
            .height(x, z, |field, x, z| {
                self.sampler.sample_terrain(field, x, 0, z)
            })
    }
    fn status(&mut self, nearest: &Nearest, rank: usize) -> Status {
        let i = nearest.index(rank);
        let (address, site) = if let Some(binding) = nearest.binding {
            let a = binding.address(i);
            (a, self.cells.tiles[a.tile].rows[a.row][a.lane])
        } else {
            self.cells.read(cell(nearest.grid, i))
        };
        if let Some(status) = site.status() {
            return status;
        }
        let (x, y, z) = site.point(cell(nearest.grid, i));
        let global = self.global(y);
        let mut lowest = i32::MAX;
        let mut under_ocean = false;
        for (dx, dz) in OFFSETS {
            let surface = self.surface(x + dx * 16, z + dz * 16);
            let adjusted = surface + 8;
            let center = dx == 0 && dz == 0;
            if center && y - 12 > adjusted {
                self.cells.write(address, global);
                return global;
            }
            let above = y + 12 > adjusted;
            if (above || center) && adjusted < self.global(adjusted).level {
                if center {
                    under_ocean = true;
                }
                if above {
                    let status = self.global(adjusted);
                    self.cells.write(address, status);
                    return status;
                }
            }
            lowest = lowest.min(surface);
        }
        let factor = if under_ocean {
            (1.0 - f64::from(lowest + 8 - y) / 64.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let flood = self.sample(self.floodedness, x, y, z).clamp(-1.0, 1.0);
        // 26.3 aquifer exclusion: min(-0.225 - erosion, max(depth - 0.9, 0)).
        let excluded =
            self.sample(self.erosion, x, y, z) < -0.225 && self.sample(self.depth, x, y, z) > 0.9;
        let level = if excluded {
            DRY
        } else if flood > 0.8 - 1.1 * factor {
            global.level
        } else if flood > 0.4 - 1.2 * factor {
            let (cx, cy, cz) = (x.div_euclid(16), y.div_euclid(40), z.div_euclid(16));
            let spread = self.sample(self.spread, cx, cy, cz) * 10.0;
            lowest.min(cy * 40 + 20 + (spread / 3.0).floor() as i32 * 3)
        } else {
            DRY
        };
        let lava = global.lava
            || (level <= -10
                && level != DRY
                && self
                    .sample(
                        self.lava,
                        x.div_euclid(64),
                        y.div_euclid(40),
                        z.div_euclid(64),
                    )
                    .abs()
                    > 0.3);
        let status = Status { level, lava };
        self.cells.write(address, status);
        status
    }
    fn pressure(&mut self, x: i32, y: i32, z: i32, a: Status, b: Status) -> f64 {
        let (fa, fb) = (a.at(y), b.at(y));
        if (fa == Fluid::Water && fb == Fluid::Lava) || (fa == Fluid::Lava && fb == Fluid::Water) {
            return 2.0;
        }
        let difference = (a.level - b.level).abs();
        if difference == 0 {
            return 0.0;
        }
        let above = f64::from(y) + 0.5 - f64::from(a.level + b.level) * 0.5;
        let edge = f64::from(difference) / 2.0 - above.abs();
        let gradient = if above > 0.0 {
            if edge > 0.0 { edge / 1.5 } else { edge / 2.5 }
        } else {
            let v = 3.0 + edge;
            if v > 0.0 { v / 3.0 } else { v / 10.0 }
        };
        let noise = if (-2.0..=2.0).contains(&gradient) {
            self.sample(self.barrier, x, y, z)
        } else {
            0.0
        };
        2.0 * (noise + gradient)
    }
    fn nearest(&mut self, x: i32, y: i32, z: i32) -> Nearest {
        let grid = (
            (x - 5).div_euclid(16),
            (y + 1).div_euclid(12),
            (z - 5).div_euclid(16),
        );
        let slot = grid.1.rem_euclid(self.cells.stripes.len() as i32) as usize;
        let bottom = grid.1 * 12 - 1;
        let stripe = if let Some(stripe) = &mut self.cells.stripes[slot]
            && stripe.grid == grid
        {
            if stripe.column != (x, z) {
                stripe.ranks = Stripe::project(&stripe.sites, x, bottom, z);
                stripe.column = (x, z);
            }
            stripe
        } else {
            let (sites, binding) = self.cells.sites(x, z, |i| cell(grid, i), &self.random);
            self.cells.stripes[slot].insert(Stripe {
                grid,
                binding,
                column: (x, z),
                ranks: Stripe::project(&sites, x, bottom, z),
                sites,
            })
        };
        let lane = (y - bottom) as usize;
        Nearest {
            grid,
            keys: std::array::from_fn(|rank| stripe.ranks[rank][lane]),
            binding: stripe.binding,
        }
    }
    pub(crate) fn substance(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        density: impl FnOnce() -> f32,
    ) -> Fluid {
        if y < -54 {
            return Fluid::Lava;
        }
        let nearest = self.nearest(x, y, z);
        let first = self.status(&nearest, 0);
        let similarity = |a: i32, b: i32| 1.0 - f64::from(b - a) / 25.0;
        let sim12 = similarity(nearest.distance(0), nearest.distance(1));
        if sim12 <= 0.0 {
            return first.at(y);
        }
        if first.at(y) == Fluid::Water && y - 1 < -54 {
            return Fluid::Water;
        }
        let second = self.status(&nearest, 1);
        let mut pressure = sim12 * self.pressure(x, y, z, first, second);
        let sim13 = similarity(nearest.distance(0), nearest.distance(2));
        let sim23 = similarity(nearest.distance(1), nearest.distance(2));
        if sim13 > 0.0 || sim23 > 0.0 {
            let third = self.status(&nearest, 2);
            if sim13 > 0.0 {
                pressure = pressure.max(sim12 * sim13 * self.pressure(x, y, z, first, third));
            }
            if sim23 > 0.0 {
                pressure = pressure.max(sim12 * sim23 * self.pressure(x, y, z, second, third));
            }
        }
        if pressure > 0.0 && f64::from(density()) + pressure > 0.0 {
            Fluid::Solid
        } else {
            first.at(y)
        }
    }
}

#[cfg(test)]
#[path = "aquifer_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "preliminary_tests.rs"]
mod preliminary_tests;
