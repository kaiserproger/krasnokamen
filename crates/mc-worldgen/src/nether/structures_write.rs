//! Only this stage mutates the chunk. Source batches keep the shared jigsaw
//! writer's per-structure loot stream in ascending start-chunk order.
use super::*;
use crate::village::height_query::HeightQuery;

const DECOR_HALO: i32 = 8;

pub(in crate::nether) struct StructurePlan<'a> {
    starts: Vec<Start<'a>>,
    reservations: Vec<Rect>,
}

impl NetherGenerator {
    pub(in crate::nether) fn structure_plan(&self, pos: ChunkPos) -> StructurePlan<'_> {
        let window = Window {
            min: (pos.x - 1, pos.z - 1),
            max: (pos.x + 1, pos.z + 1),
            physical: true,
        };
        let starts = self.select_starts(window, |s| {
            s.site.start_chunk == (pos.x, pos.z) || s.reaches(pos, DECOR_HALO)
        });
        let reservations = starts
            .iter()
            .filter(|s| s.reaches(pos, DECOR_HALO))
            .map(Start::rect)
            .collect();
        StructurePlan {
            starts,
            reservations,
        }
    }
}

impl StructurePlan<'_> {
    /// Inclusive, unpadded world XZ rectangles. The halo expands only the query.
    pub(in crate::nether) fn reservations(&self) -> &[Rect] {
        &self.reservations
    }

    pub(in crate::nether) fn write(self, g: &NetherGenerator, chunk: &mut Chunk) {
        let pos = chunk.pos;
        if !self.reservations().is_empty() {
            self.write_blocks(g, chunk);
        }
        // A named connector may put the entire assembly outside its own
        // placement chunk. Its metadata still belongs here. For a bastion the
        // shared writer's piece-only BB must also include the gate and cuts.
        for start in self.starts {
            if start.site.start_chunk == (pos.x, pos.z)
                && !(matches!(start.body, Body::Jigsaw(..)) && start.reaches(pos, 0))
            {
                mc_world::structure_starts::insert(chunk, &start.site, start.min, start.max);
            }
        }
    }

    fn write_blocks(&self, g: &NetherGenerator, chunk: &mut Chunk) {
        let pos = chunk.pos;
        let local = || self.starts.iter().filter(|start| start.reaches(pos, 0));
        if let Some(s) = &g.structures {
            let mut bastions = Vec::new();
            for start in local() {
                match &start.body {
                    Body::Fortress(plan) => {
                        plan.grade_banks(g, chunk);
                        if s.citadel.write(g, chunk, plan) {
                            fortress_owners::record_citadel(chunk, start.site.start_chunk);
                        }
                    }
                    Body::Bastion(b) => bastions.push(Arc::clone(b)),
                    _ => {}
                }
            }
            write_bastions(s, g, chunk, &bastions);
            for start in local() {
                if let Body::Stamp(stamp, seed, carve) = start.body {
                    stamp.write(chunk, start.site.position, seed, carve);
                }
            }
        }
        let query = NetherMoogQuery { generator: g };
        let surface = |x, z| query.world_surface(x, z);
        let mut touched = [false; 256];
        for (index, source) in g.jigsaw_sources.iter().enumerate() {
            let plans = local().filter_map(|start| match &start.body {
                Body::Jigsaw(i, plan) if *i == index => Some(Arc::clone(plan)),
                _ => None,
            });
            if let Some(plans) = VillagePlanSet::from_plans(plans.collect()) {
                source
                    .write_plans(chunk, &plans, &mut touched, &surface, g.air)
                    .expect("Nether jigsaw source validated at construction");
            }
        }
    }
}
