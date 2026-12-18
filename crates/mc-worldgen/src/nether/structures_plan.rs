//! Resolve complete starts before touching a chunk. The second grid pass is
//! over the full boxes of the requested starts, not just the destination:
//! even a conflict in a remote corner rejects the entire losing assembly.
use super::*;
use crate::nether::moog_jigsaw::NetherMoogQuery;
use crate::village::plan_source::VillagePlan;
use std::cmp::Reverse;

#[path = "structures_write.rs"]
mod write;

#[cfg(test)]
#[path = "structures_plan_tests.rs"]
mod tests;

type Cell = (i32, i32);
type Rect = ([i32; 2], [i32; 2]);

#[derive(Clone, Copy)]
struct Window {
    min: Cell,
    max: Cell,
    // For locate we need only the starts in this window. For physical
    // overlap we must include starts outside it whose pieces can reach it.
    physical: bool,
}

impl Window {
    fn expand(self, radius: i32) -> Self {
        if !self.physical {
            return self;
        }
        Self {
            min: (self.min.0 - radius, self.min.1 - radius),
            max: (self.max.0 + radius, self.max.1 + radius),
            ..self
        }
    }

    fn contains(self, (x, z): Cell) -> bool {
        (self.min.0..=self.max.0).contains(&x) && (self.min.1..=self.max.1).contains(&z)
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: (self.min.0.min(other.min.0), self.min.1.min(other.min.1)),
            max: (self.max.0.max(other.max.0), self.max.1.max(other.max.1)),
            physical: true,
        }
    }
}

struct Scan {
    window: Window,
    previous: Option<Window>,
}

impl Scan {
    fn starts(
        &self,
        seed: i64,
        grid: RandomSpreadPlacement,
        radius: i32,
    ) -> impl Iterator<Item = Cell> + use<> {
        let area = self.window.expand(radius);
        let skip = self.previous.map(|w| w.expand(radius));
        let d = grid.spacing;
        (area.min.0.div_euclid(d)..=area.max.0.div_euclid(d)).flat_map(move |gx| {
            (area.min.1.div_euclid(d)..=area.max.1.div_euclid(d)).filter_map(move |gz| {
                let cell = grid.potential_chunk(seed, gx * d, gz * d);
                (area.contains(cell) && !skip.is_some_and(|old| old.contains(cell))).then_some(cell)
            })
        })
    }
}

enum Body<'a> {
    Fortress(Box<FortressPlan>),
    Bastion(Arc<bastion::Bastion>),
    Stamp(&'a Stamp, u64, Option<BlockStateId>),
    Jigsaw(usize, Arc<VillagePlan>),
}

struct Start<'a> {
    site: GeneratedStructureSite,
    min: BlockPos,
    max: BlockPos,
    body: Body<'a>,
}

impl Start<'_> {
    fn rect(&self) -> Rect {
        ([self.min.x, self.min.z], [self.max.x, self.max.z])
    }

    fn reaches(&self, pos: ChunkPos, halo: i32) -> bool {
        let (x, z) = (pos.x * 16, pos.z * 16);
        self.max.x >= x - halo
            && self.min.x <= x + 15 + halo
            && self.max.z >= z - halo
            && self.min.z <= z + 15 + halo
    }

    fn footprint(&self) -> Window {
        Window {
            min: (self.min.x.div_euclid(16), self.min.z.div_euclid(16)),
            max: (self.max.x.div_euclid(16), self.max.z.div_euclid(16)),
            physical: true,
        }
    }

    fn complex(&self) -> bool {
        matches!(self.body, Body::Fortress(_) | Body::Bastion(_))
    }

    fn priority(&self) -> impl Ord + '_ {
        let span = |a, b| i64::from(b - a + 1);
        let volume = span(self.min.x, self.max.x)
            * span(self.min.y, self.max.y)
            * span(self.min.z, self.max.z);
        let source = match self.body {
            Body::Jigsaw(index, _) => index,
            _ => 0,
        };
        (
            self.complex(),
            volume,
            Reverse((&self.site.structure, self.site.start_chunk, source)),
        )
    }
}

pub(super) fn piece_bounds(plan: &VillagePlan) -> (BlockPos, BlockPos) {
    let pieces = &plan.assembly().pieces;
    let mut lo = pieces[0].bounds_min;
    let mut hi = pieces[0].bounds_max;
    for p in &pieces[1..] {
        lo.x = lo.x.min(p.bounds_min.x);
        lo.y = lo.y.min(p.bounds_min.y);
        lo.z = lo.z.min(p.bounds_min.z);
        hi.x = hi.x.max(p.bounds_max.x);
        hi.y = hi.y.max(p.bounds_max.y);
        hi.z = hi.z.max(p.bounds_max.z);
    }
    (lo, hi)
}

pub(super) fn jigsaw_site(plan: &VillagePlan) -> GeneratedStructureSite {
    let assembly = plan.assembly();
    GeneratedStructureSite {
        structure: assembly.structure.clone(),
        position: assembly.origin,
        start_chunk: assembly.chunk,
    }
}

impl StampSet {
    fn resolve(&self, g: &NetherGenerator, (cx, cz): Cell, fossil: bool) -> Option<Start<'_>> {
        let (x, z) = (cx * 16 + 8, cz * 16 + 8);
        let y = g.floor(x, z)? + 1;
        let hash = g.hash(
            cx,
            0,
            cz,
            if fossil {
                0x464f5353494c
            } else {
                0x504f5254414c
            },
        );
        let index = if fossil {
            hash as usize % self.templates.len()
        } else if hash % 100 < 5 {
            10 + (hash >> 8) as usize % 3
        } else {
            (hash >> 8) as usize % 10
        };
        let stamp = &self.templates[index][(hash >> 32) as usize % 4];
        let world = |p: [i32; 3]| BlockPos {
            x: x + p[0],
            y: (y + p[1]).clamp(1, 122),
            z: z + p[2],
        };
        Some(Start {
            site: GeneratedStructureSite {
                structure: id(self.name),
                position: BlockPos { x, y, z },
                start_chunk: (cx, cz),
            },
            min: world(stamp.min),
            max: world(stamp.max),
            body: Body::Stamp(stamp, hash, (!fossil && hash & 1 == 0).then_some(g.air)),
        })
    }
}

impl NetherGenerator {
    fn gather<'a>(&'a self, scan: Scan, complexes_only: bool, out: &mut Vec<Start<'a>>) {
        if let Some(s) = &self.structures {
            let reach = s.bastion_starts.radius.max(FortressPlan::CHUNK_RADIUS);
            for (x, z) in scan.starts(self.seed, s.complexes, reach) {
                match s.complex(self, x, z) {
                    Some(Complex::Fortress) => {
                        let plan = Box::new(FortressPlan::new(self.seed, x, z));
                        let (min, max) = plan.bounds();
                        out.push(Start {
                            site: FortressPlan::site(x, z),
                            min,
                            max,
                            body: Body::Fortress(plan),
                        });
                    }
                    Some(Complex::Bastion(b)) => out.push(Start {
                        site: b.site(),
                        min: b.min,
                        max: b.max,
                        body: Body::Bastion(b),
                    }),
                    None => {}
                }
            }
            if !complexes_only {
                for (i, set) in s.stamps.iter().enumerate() {
                    for (x, z) in scan.starts(self.seed, set.placement, set.radius) {
                        if s.allowed(self, i + 1, x * 16 + 8, z * 16 + 8)
                            && let Some(start) = set.resolve(self, (x, z), i == 0)
                        {
                            out.push(start);
                        }
                    }
                }
            }
        }
        if complexes_only {
            return;
        }
        let query = NetherMoogQuery { generator: self };
        let biome = |x, y, z| query.biome_at(x, y, z);
        for (i, source) in self.jigsaw_sources.iter().enumerate() {
            let reach = source.neighbourhood_chunk_radius();
            for (x, z) in scan.starts(source.seed(), source.closure().placement, reach) {
                if let Some(plan) = source.plan_for_start_chunk(x, z, &query, &biome) {
                    let (min, max) = piece_bounds(&plan);
                    out.push(Start {
                        site: jigsaw_site(&plan),
                        min,
                        max,
                        body: Body::Jigsaw(i, Arc::new(plan)),
                    });
                }
            }
        }
    }

    fn select_starts(&self, window: Window, wanted: impl Fn(&Start) -> bool) -> Vec<Start<'_>> {
        let mut all = Vec::new();
        self.gather(
            Scan {
                window,
                previous: None,
            },
            false,
            &mut all,
        );
        let mut complexes_only = true;
        let area = all
            .iter()
            .filter(|s| wanted(s))
            .map(|s| {
                complexes_only &= s.complex();
                s.footprint()
            })
            .reduce(Window::union);
        let Some(area) = area else { return Vec::new() };
        self.gather(
            Scan {
                window: area,
                previous: Some(window),
            },
            complexes_only,
            &mut all,
        );
        // Pairwise local maxima, not a greedy pass over a truncated world.
        // Every overlap has the same loser even if its blocker loses another
        // contest outside the window. No transitive, unbounded neighbourhood.
        all.sort_unstable_by_key(|s| s.min.x);
        let mut keep: Vec<_> = all.iter().map(wanted).collect();
        for (i, a) in all.iter().enumerate() {
            for (j, b) in all.iter().enumerate().skip(i + 1) {
                if b.min.x > a.max.x {
                    break;
                }
                if (keep[i] || keep[j])
                    && b.min.z <= a.max.z
                    && b.max.z >= a.min.z
                    && b.min.y <= a.max.y
                    && b.max.y >= a.min.y
                {
                    keep[if a.priority() < b.priority() { i } else { j }] = false;
                }
            }
        }
        let mut mask = keep.into_iter();
        all.retain(|_| mask.next().unwrap());
        all.sort_unstable_by(|a, b| {
            (a.site.start_chunk, &a.site.structure).cmp(&(b.site.start_chunk, &b.site.structure))
        });
        all
    }

    pub(in crate::nether) fn selected_sites(
        &self,
        min: Cell,
        max: Cell,
        targets: Option<&[Identifier]>,
    ) -> Vec<GeneratedStructureSite> {
        let window = Window {
            min,
            max,
            physical: false,
        };
        self.select_starts(window, |s| {
            window.contains(s.site.start_chunk)
                && targets.is_none_or(|ids| ids.contains(&s.site.structure))
        })
        .into_iter()
        .map(|s| s.site)
        .collect()
    }
}
