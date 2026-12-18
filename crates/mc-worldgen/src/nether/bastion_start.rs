//! Resolve the weighted choice once, at the actual start. The village source
//! memoizes assemblies, not the resolved processors or the bastion approach.
use super::bastion::{Bastion, REACH};
use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

pub(super) enum Complex {
    Fortress,
    Bastion(Arc<Bastion>),
}

#[derive(Default)]
pub(super) struct BastionStarts {
    entries: Mutex<VecDeque<Arc<Bastion>>>,
    pub(super) radius: i32,
}

impl BastionStarts {
    pub(super) fn new(source: &VillagePlanSource) -> Self {
        let closure = source.closure();
        let spec = &closure.structures[0].spec;
        let width = closure
            .pieces
            .values()
            .map(|piece| piece.size()[0].max(piece.size()[2]))
            .max()
            .unwrap_or(1);
        // The unanchored origin is at the corner, not the middle, of the
        // candidate chunk. Growth is clipped about the rotated piece centre.
        let radius = if spec.start_jigsaw_name.is_some() || spec.moog_start_checks.is_some() {
            source.neighbourhood_chunk_radius() + (REACH + 15) / 16
        } else {
            let growth = spec.max_distance_from_center.horizontal + width / 2;
            ((width - 1).max(growth) + REACH + 15) / 16
        };
        Self {
            radius,
            ..Self::default()
        }
    }

    fn get(
        &self,
        source: &VillagePlanSource,
        generator: &NetherGenerator,
        x: i32,
        z: i32,
    ) -> Option<Arc<Bastion>> {
        if let Some(found) = self
            .entries
            .lock()
            .unwrap()
            .iter()
            .find(|b| b.plan.start_chunk() == (x, z))
        {
            return Some(Arc::clone(found));
        }
        // Solve outside the lock. Negative biome results are already memoized
        // by the source, and do not construct processor lists.
        let plan = source.plan_for_start_chunk(x, z, &|_, _| 33, &|x, _, z| {
            generator.biomes[generator.biome_index(x, z)].clone()
        })?;
        let start = Arc::new(Bastion::new(source, generator, plan));
        let mut entries = self.entries.lock().unwrap();
        if let Some(found) = entries.iter().find(|b| b.plan.start_chunk() == (x, z)) {
            return Some(Arc::clone(found));
        }
        if entries.len() == 16 {
            entries.pop_front();
        }
        entries.push_back(Arc::clone(&start));
        Some(start)
    }
}

impl NetherStructures {
    pub(super) fn complex(&self, generator: &NetherGenerator, x: i32, z: i32) -> Option<Complex> {
        let fortress_first =
            generator.hash(x, 0, z, 0x434f4d504c4558) % self.total_weight < self.fortress_weight;
        let fortress = || {
            self.allowed(generator, 0, x * 16 + 8, z * 16 + 8)
                .then_some(Complex::Fortress)
        };
        let bastion = || {
            self.bastion_starts
                .get(&self.bastions, generator, x, z)
                .map(Complex::Bastion)
        };
        if fortress_first {
            fortress().or_else(bastion)
        } else {
            bastion().or_else(fortress)
        }
    }
}
