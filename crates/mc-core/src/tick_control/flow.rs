//! The tick owner grants work before simulation. Elapsed time inside a wave
//! feeds only the *next* decision; it never interrupts a search or changes order.
use super::TickControl;
use crate::dimensions::Dimension;
use std::time::Instant;

pub(crate) const BASE_FLOW_VISITS: usize = 4_096;
const MAX_EXTRA: usize = 15 * BASE_FLOW_VISITS;
const TARGET_US: u64 = 35_000;

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;

fn index(dimension: Dimension) -> usize {
    match dimension {
        Dimension::Overworld => 0,
        Dimension::Nether => 1,
        Dimension::End => 2,
    }
}

// Protect an expensive sample immediately, release a falling reserve gradually.
fn reserve(old: u64, sample: u64) -> u64 {
    old.max(sample) - old.saturating_sub(sample).div_ceil(4)
}

#[derive(Clone, Copy, Debug, Default)]
struct Wave {
    price_ns: u64,
    used_extra: usize,
    limited: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FlowControl {
    waves: [Wave; 3],
    tail_us: u64,
    previous_tail_us: u64,
    opening_us: u64,
    target_us: u64,
    started: Option<Instant>,
    next: Option<[usize; 3]>,
    current: [usize; 3],
}

impl FlowControl {
    // The last complete tail includes all base work, previous extras, later
    // dimensions, journal backpressure and publication. Spend only half the
    // remaining margin on growth; leave the rest for variance in this tick.
    fn plan(&mut self, period_us: u64, opening_us: u64, late_us: u64) -> u64 {
        self.opening_us = opening_us;
        self.target_us = TARGET_US.min(period_us * 9 / 10);
        let available = self
            .target_us
            .saturating_sub(late_us)
            .saturating_sub(opening_us);
        let demanding = self
            .waves
            .iter()
            .filter(|w| w.limited || w.used_extra > 0)
            .count();
        let mut next = [0; 3];
        let mut increase_ns = 0;
        if demanding != 0 && available > self.tail_us {
            let share = MAX_EXTRA / demanding;
            // Stop expanding before the emergency cut. Otherwise even a
            // steady queue can round its last grant up to the target and
            // alternate between high service and the base wave.
            let margin = (available - self.tail_us).saturating_sub(self.target_us / 8);
            let growth_ns = margin * 500 / demanding as u64;
            for (grant, wave) in next.iter_mut().zip(self.waves) {
                *grant = wave.used_extra.min(share);
                if wave.limited {
                    let add = (growth_ns / wave.price_ns) as usize;
                    let add = add.min(BASE_FLOW_VISITS).min(share - *grant);
                    *grant += add;
                    increase_ns += add as u64 * wave.price_ns;
                }
            }
        }
        self.next = Some(next);
        // An absent dimension must not keep requesting a share.
        for wave in &mut self.waves {
            wave.limited = false;
            wave.used_extra = 0;
        }
        increase_ns.div_ceil(1_000)
    }

    fn finish(&mut self, i: usize, visits: usize, limited: bool, elapsed_ns: u64) {
        let wave = &mut self.waves[i];
        // A full selection can be the limiting resource even if every row
        // resolved before lateral search. Price the entire wave in that case.
        let used = if limited {
            self.current[i]
        } else {
            visits.saturating_sub(BASE_FLOW_VISITS).min(self.current[i])
        };
        if limited || used > 0 {
            let price = elapsed_ns.div_ceil((BASE_FLOW_VISITS + used) as u64).max(1);
            wave.price_ns = reserve(wave.price_ns, price);
        }
        wave.used_extra = used;
        wave.limited = limited;
    }

    pub(super) fn begin(&mut self) {
        self.current = self.next.take().unwrap_or_default();
    }

    pub(super) fn record(&mut self, wall_us: u64) {
        if self.target_us == 0 {
            return;
        }
        let tail = wall_us.saturating_sub(self.opening_us);
        // A pre-input spike also vetoes the next boost, even if the rest of
        // this tick was cheap. Never grow a grant to chase an overrun.
        let observed = if wall_us >= self.target_us {
            tail.max(self.target_us)
        } else {
            tail
        };
        // One cheap tick between two expensive ones is not evidence that
        // the expensive phase went away. Hold its cost through the next
        // decision before letting the ordinary reserve decay.
        self.tail_us = reserve(self.tail_us, observed.max(self.previous_tail_us));
        self.previous_tail_us = observed;
        self.target_us = 0;
    }
}

impl TickControl {
    /// Incremental reserve for the existing chunk-admission deadline. Previously
    /// spent flow time is already in the owner's non-admission measurement.
    pub(crate) fn begin_flow_tick(&mut self, start: Instant, scheduled: Instant) -> u128 {
        if self.frozen() || self.sprinting() {
            self.flow = FlowControl::default();
            return 0;
        }
        let period = self.period().as_micros() as u64;
        let opening = start.elapsed().as_micros() as u64;
        let late = start.saturating_duration_since(scheduled).as_micros() as u64;
        u128::from(self.flow.plan(period, opening, late))
    }

    /// Actual input to this tick, in Dimension::ALL order, including idle worlds.
    pub(crate) fn flow_allowance(&self) -> [usize; 3] {
        self.flow.current
    }

    #[cfg(test)]
    pub(crate) fn replay_flow_allowance(&mut self, extra: [usize; 3]) -> Result<(), &'static str> {
        if extra.iter().copied().fold(0usize, usize::saturating_add) > MAX_EXTRA {
            return Err("fluid allowance exceeds the shared per-tick limit");
        }
        if self.flow.next.is_some() {
            return Err("fluid allowance supplied twice for one tick");
        }
        self.flow.next = Some(extra);
        Ok(())
    }

    pub(crate) fn flow_extra_visits(&mut self, dimension: Dimension) -> usize {
        if self.flow.target_us != 0 {
            self.flow.started = Some(Instant::now());
        }
        self.flow_allowance()[index(dimension)]
    }

    pub(crate) fn finish_flow(&mut self, dimension: Dimension, visits: usize, limited: bool) {
        if let Some(start) = self.flow.started.take() {
            self.flow.finish(
                index(dimension),
                visits,
                limited,
                start.elapsed().as_nanos() as u64,
            );
        }
    }
}
