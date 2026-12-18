//! A level, deep water component has no action in any of its windows. Until
//! *all* its faces have been checked, retain the original bounded searches:
//! their ordered frontiers may still discover a head, a bank or a cold seam.
use super::{
    BUCKET, BlockPos, Cell, DOWN, Fluid, SIDES, TickState, UP, descent_to, hydro, offset, opening,
    vessel_active,
};
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;

pub(super) const DIRECTIONS: [[i32; 3]; 6] = [DOWN, SIDES[0], SIDES[1], SIDES[2], SIDES[3], UP];
// The six low bits follow the pressure search order. Each checked cell
// enqueues each new wet neighbour once, so storage is bounded by visits.
const PENDING: u8 = u8::MAX;

pub(super) struct Lake {
    surface: Cell,
    faces: FxHashMap<BlockPos, u8>,
    frontier: Vec<BlockPos>,
}

impl Lake {
    pub(super) fn new(surface: Cell) -> Self {
        Self {
            surface,
            faces: FxHashMap::default(),
            frontier: Vec::new(),
        }
    }

    pub(super) fn same_head(&self, source: Cell) -> bool {
        self.surface.pos.y == source.pos.y && self.surface.q == source.q
    }

    pub(super) fn settled(&self, p: BlockPos) -> bool {
        self.frontier.is_empty() && self.faces.contains_key(&p)
    }

    fn stock(&self, p: BlockPos) -> u16 {
        if p.y == self.surface.pos.y {
            self.surface.q
        } else {
            BUCKET
        }
    }

    // A face mask replaces the world reads of one search head. It must answer
    // both kernels: full pipe in every direction below the surface, identical
    // supported stock laterally. An exposed bank, an incomplete floor or a
    // nontrivial opening needs the ordinary owner, even beyond this window.
    fn inspect(&self, s: &TickState, p: BlockPos) -> Option<u8> {
        let water = Fluid::Water;
        if p.y > self.surface.pos.y
            || !vessel_active(s, p)
            || hydro::free(s, p, water) != Some(self.stock(p))
        {
            return None;
        }
        let mut mask = 0;
        for (i, dir) in DIRECTIONS.into_iter().enumerate() {
            let to = offset(p, dir);
            if !vessel_active(s, to) {
                return None;
            }
            let q = hydro::free(s, to, water);
            if to.y > self.surface.pos.y {
                if q != Some(0) {
                    return None;
                }
                continue;
            }
            let face = opening(s, p, to);
            // A solid bed is allowed below the pipes and below a full
            // surface cell, not below a partial surface: the latter can
            // reserve a thin pool.
            let wall = dir[1] == 0
                || (dir == DOWN && (p.y < self.surface.pos.y || self.surface.q == BUCKET));
            if wall && q.is_none() && face.open == 0 {
                continue;
            }
            if q != Some(self.stock(to)) || face.open != 15 {
                return None;
            }
            if dir[1] == 0 {
                let below = offset(to, DOWN);
                if !hydro::active_in_column(s, below) || descent_to(s, to, below, water).is_some() {
                    return None;
                }
            }
            mask |= 1 << i;
        }
        Some(mask)
    }

    fn survey(&mut self, s: &TickState, p: BlockPos) -> Option<u8> {
        let mask = self.inspect(s, p)?;
        self.faces.insert(p, mask);
        for (i, dir) in DIRECTIONS.into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                let to = offset(p, dir);
                if let Entry::Vacant(entry) = self.faces.entry(to) {
                    entry.insert(PENDING);
                    self.frontier.push(to);
                }
            }
        }
        while self
            .frontier
            .last()
            .is_some_and(|p| self.faces[p] != PENDING)
        {
            self.frontier.pop();
        }
        Some(mask)
    }

    // One charged position per search head. A repeated head already has
    // its exact output mask: spend its visit on a still-unread position
    // instead. Never sweep a second window on an unsuccessful proof.
    pub(super) fn visit(lake: &mut Option<Self>, s: &TickState, p: BlockPos) -> Option<u8> {
        let proof = lake.as_mut()?;
        let cached = proof.faces.get(&p).copied().filter(|&m| m != PENDING);
        let at = if cached.is_some() {
            let Some(&next) = proof.frontier.last() else {
                return cached;
            };
            next
        } else {
            p
        };
        let mask = proof.survey(s, at);
        if mask.is_none() {
            *lake = None;
        }
        cached.or(mask)
    }
}
