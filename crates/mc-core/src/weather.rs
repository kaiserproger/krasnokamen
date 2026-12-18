//! Tick-owned weather targets, retained client fades and durable world clock.
//!
//! Natural storms and precipitation settle on the native block owner; bolts use
//! the ordinary projectile intent/damage path.

use crate::boundary::{BlockPos, ChunkPos, PlayerChange};
use crate::commands::Weather;
use crate::config::CoreError;
use crate::tick::TickState;

#[path = "weather_lightning.rs"]
pub(crate) mod lightning;
#[path = "weather_rain.rs"]
pub(crate) mod rain;
#[path = "weather_surface.rs"]
mod surface;
const LEVEL_STEP_PER_TICK: f32 = 0.01;

/// Persisted simulated game clock: the quantity its current mode keeps
/// constant. Running ticks keep the held-tick count, held ticks keep the age,
/// so the image changes only when the mode does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameClockImage {
    Running {
        held_ticks: u64,
    },
    Held {
        game_ticks: u64,
        /// First native output tick of the current uninterrupted hold.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held_since: Option<u64>,
    },
}

impl Default for GameClockImage {
    fn default() -> Self {
        Self::Running { held_ticks: 0 }
    }
}

pub(crate) const LEGACY_CLOCK_ERROR: &str = "world was frozen by an older binary; its catch-up debt cannot be reconstructed; run world upgrade-game-clock --copy <disposable-world-copy>";

impl GameClockImage {
    /// Held-tick prefix this persisted image implies at native tick `tick`.
    ///
    /// Fails closed for a legacy `Held` image without its boundary and for an
    /// image that cannot be valid at `tick`; offline export writes its result as
    /// the Anvil held-time witness, so an unresolvable prefix refuses the export
    /// instead of dropping it.
    pub fn held_ticks(self, tick: u64) -> Result<u64, CoreError> {
        let held = match self {
            Self::Running { held_ticks } => (held_ticks <= tick).then_some(held_ticks),
            Self::Held {
                held_since: None, ..
            } => return Err(CoreError::Storage(LEGACY_CLOCK_ERROR.into())),
            Self::Held {
                game_ticks,
                held_since: Some(since),
            } => (since > 0 && since <= tick && game_ticks < since).then(|| tick - game_ticks),
        };
        held.ok_or_else(|| {
            CoreError::Storage(format!(
                "restore game clock: persisted {self:?} is invalid at native tick {tick}"
            ))
        })
    }
}

/// Absolute clock/weather post-image. Float bits preserve mid-fade restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClimateImage {
    pub day_time: i64,
    #[serde(default)]
    pub game_clock: GameClockImage,
    /// First native tick written by a binary that anchors simulation debt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sim_debt_anchored_since: Option<u64>,
    pub weather_kind: u8,
    pub remaining_ticks: i64,
    /// A zero clock draws a fresh natural duration on the next tick.
    pub thunder_remaining_ticks: i64,
    pub clear_remaining_ticks: i64,
    pub thundering: bool,
    pub rain_level_bits: u32,
    pub thunder_level_bits: u32,
    pub advance_time: bool,
    pub advance_weather: bool,
}

impl ClimateImage {
    pub(crate) fn capture(state: &TickState) -> Self {
        Self {
            day_time: state.day_time,
            game_clock: state.tick_control.clock_image(state.tick),
            sim_debt_anchored_since: Some(state.tick_control.sim_debt_anchored_since()),
            weather_kind: match state.weather.0 {
                Weather::Clear => 0,
                Weather::Rain => 1,
                Weather::Thunder => 2,
            },
            remaining_ticks: state.weather.1,
            thunder_remaining_ticks: state.thunder_remaining_ticks,
            clear_remaining_ticks: state.clear_remaining_ticks,
            thundering: state.thundering,
            rain_level_bits: state.rain_level.to_bits(),
            thunder_level_bits: state.thunder_level.to_bits(),
            advance_time: crate::command_rules::boolean(
                state,
                crate::command_rules::BoolRule::ADVANCE_TIME,
            ),
            advance_weather: crate::command_rules::boolean(
                state,
                crate::command_rules::BoolRule::ADVANCE_WEATHER,
            ),
        }
    }

    pub(crate) fn restore(self, state: &mut TickState) -> Result<(), CoreError> {
        let kind = match self.weather_kind {
            0 => Weather::Clear,
            1 => Weather::Rain,
            2 => Weather::Thunder,
            _ => return Err(CoreError::Storage("invalid persisted weather kind".into())),
        };
        let rain_level = f32::from_bits(self.rain_level_bits);
        let thunder_level = f32::from_bits(self.thunder_level_bits);
        if self.remaining_ticks < 0
            || self.thunder_remaining_ticks < 0
            || self.clear_remaining_ticks < 0
            || !valid_level(rain_level)
            || !valid_level(thunder_level)
        {
            return Err(CoreError::Storage("invalid persisted weather state".into()));
        }
        state
            .tick_control
            .restore_clock(self.game_clock, state.tick)?;
        if let Some(since) = self.sim_debt_anchored_since {
            state.tick_control.restore_debt_anchor(since);
        }
        state.day_time = self.day_time;
        state.weather = (kind, self.remaining_ticks);
        state.thunder_remaining_ticks = self.thunder_remaining_ticks;
        state.clear_remaining_ticks = self.clear_remaining_ticks;
        state.thundering = self.thundering;
        state.rain_level = rain_level;
        state.thunder_level = thunder_level;
        state
            .gamerules
            .insert("advance_time".into(), self.advance_time.to_string());
        state
            .gamerules
            .insert("advance_weather".into(), self.advance_weather.to_string());
        state.journaled_climate = Some(self);
        Ok(())
    }
}

fn valid_level(level: f32) -> bool {
    level.is_finite() && (0.0..=1.0).contains(&level)
}

/// A viewer's semantic weather baseline, captured before commands run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct View {
    kind: Weather,
    rain_level_bits: u32,
    thunder_level_bits: u32,
}

pub(crate) fn view(state: &TickState) -> View {
    View {
        kind: state.weather.0,
        rain_level_bits: state.rain_level.to_bits(),
        thunder_level_bits: state.thunder_level.to_bits(),
    }
}

/// Commands replace the target and duration, never the retained fade levels.
pub(crate) fn set_command(state: &mut TickState, kind: Weather, duration: Option<i64>) {
    state.weather = (
        kind,
        duration
            .unwrap_or_else(|| default_duration(state, kind))
            .max(1),
    );
    state.thundering = kind == Weather::Thunder;
    state.thunder_remaining_ticks = state.weather.1;
    state.clear_remaining_ticks = if kind == Weather::Clear {
        state.weather.1
    } else {
        0
    };
}

/// Existing command/natural-cycle duration distributions, sampled without allocation.
pub(crate) fn default_duration(state: &TickState, weather: Weather) -> i64 {
    let (minimum, maximum) = match weather {
        Weather::Clear => (12_000, 180_000),
        Weather::Rain => (12_000, 24_000),
        Weather::Thunder => (3_600, 15_600),
    };
    let mut rng = crate::natural_spawn::Rng(
        state.world.seed() as u64 ^ state.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15),
    );
    minimum + rng.below((maximum - minimum + 1) as u64) as i64
}

/// Rain and thunder have independent clocks; thunder can run behind a clear sky.
pub(crate) fn advance_cycle(state: &mut TickState) {
    if !crate::command_rules::boolean(state, crate::command_rules::BoolRule::ADVANCE_WEATHER) {
        return;
    }
    if state.clear_remaining_ticks > 0 {
        state.clear_remaining_ticks -= 1;
        state.weather = (Weather::Clear, 1);
        state.thundering = false;
        state.thunder_remaining_ticks = 1;
        return;
    }
    let mut raining = state.weather.0 != Weather::Clear;
    if state.weather.1 > 0 {
        state.weather.1 -= 1;
        if state.weather.1 == 0 {
            raining = !raining;
        }
    }
    if state.weather.1 == 0 {
        state.weather.1 = default_duration(
            state,
            if raining {
                Weather::Rain
            } else {
                Weather::Clear
            },
        );
    }
    if state.thunder_remaining_ticks > 0 {
        state.thunder_remaining_ticks -= 1;
        if state.thunder_remaining_ticks == 0 {
            state.thundering = !state.thundering;
        }
    }
    if state.thunder_remaining_ticks == 0 {
        let (minimum, range) = if state.thundering {
            (3_600, 12_001)
        } else {
            (12_000, 168_001)
        };
        let mut rng = crate::natural_spawn::Rng(
            state.world.seed() as u64 ^ state.tick.wrapping_mul(0xD1B5_4A32_D192_ED03),
        );
        state.thunder_remaining_ticks = minimum + rng.below(range) as i64;
    }
    state.weather.0 = if !raining {
        Weather::Clear
    } else if state.thundering {
        Weather::Thunder
    } else {
        Weather::Rain
    };
}

/// Fade after commands, the cycle and sleep select this tick's final target.
/// The edge owns threshold state events and exact GameEvent packet ordering.
pub(crate) fn fade_and_publish(state: &mut TickState, previous: View) {
    state.rain_level = step_level(state.rain_level, state.weather.0 != Weather::Clear);
    state.thunder_level = step_level(state.thunder_level, state.weather.0 == Weather::Thunder);
    if view(state) == previous {
        return;
    }
    let raining = state.weather.0 != Weather::Clear;
    let rain_level = state.rain_level;
    let thunder_level = state.thunder_level;
    // Temporarily move the index to permit bounded queue pushes without
    // allocating a recipient copy. push_player only mutates queue state.
    let connections = std::mem::take(&mut state.connections);
    for connection in connections.all_connections() {
        state.push_player(
            connection,
            PlayerChange::WeatherChanged {
                raining,
                rain_level,
                thunder_level,
            },
        );
    }
    state.connections = connections;
}

fn step_level(level: f32, increasing: bool) -> f32 {
    if increasing {
        (level + LEVEL_STEP_PER_TICK).min(1.0)
    } else {
        (level - LEVEL_STEP_PER_TICK).max(0.0)
    }
}

/// Precipitation type is a biome/altitude fact, separate from the weather clock.
pub(crate) fn rains_at(state: &TickState, pos: crate::boundary::BlockPos) -> bool {
    surface::at(state, pos) == surface::Precipitation::Rain
}

/// Ticks between two precipitation samples of one chunk.
const SETTLE_PERIOD: u64 = 16;

/// Spread the established one-column-per-chunk cadence over sixteen ticks.
fn settle_phase(chunk: ChunkPos) -> u64 {
    let mix = (chunk.x as u64).wrapping_mul(0xFF51_AFD7_ED55_8CCD)
        ^ (chunk.z as u64).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    mix >> 60
}

/// Demand is stable across quiet ticks. Populate only the phase being sampled:
/// a moving player can invalidate the cache without making us sort sixteen
/// phases in one tick. Residency and the block-ticking gate remain live.
#[derive(Default)]
pub(crate) struct SettleWork {
    rain: rain::Work,
    revision: Option<u64>,
    ready: u16,
    phases: [Vec<ChunkPos>; SETTLE_PERIOD as usize],
    overlay: rustc_hash::FxHashSet<(i32, i32)>,
}

impl SettleWork {
    fn prepare(&mut self, world: &crate::world::ChunkWorld, phase: usize) {
        let revision = world.active_revision();
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            self.ready = 0;
        }
        let bit = 1 << phase;
        if self.ready & bit == 0 {
            let chunks = &mut self.phases[phase];
            chunks.clear();
            chunks.extend(
                world
                    .active_positions()
                    .filter(|&pos| settle_phase(pos) == phase as u64),
            );
            chunks.sort_unstable_by_key(|pos| (pos.x, pos.z));
            self.ready |= bit;
        }
    }
}

fn sample_column(seed: i64, tick: u64, chunk: ChunkPos) -> (i32, i32, crate::natural_spawn::Rng) {
    let mut rng = crate::natural_spawn::Rng(
        seed as u64
            ^ tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (chunk.x as u64).wrapping_mul(0xD1B5_4A32_D192_ED03)
            ^ (chunk.z as u64).wrapping_mul(0x94D0_49BB_1331_11EB),
    );
    let x = chunk.x * 16 + rng.below(16) as i32;
    let z = chunk.z * 16 + rng.below(16) as i32;
    (x, z, rng)
}

/// Sorting fixes write/spawn order independent of the active hash-set layout.
pub(crate) fn settle(state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>) {
    if !state.dimension.has_weather() {
        return;
    }
    let phase = (state.tick % SETTLE_PERIOD) as usize;
    state.weather_work.prepare(&state.world, phase);
    if state.weather_work.phases[phase].is_empty() {
        return;
    }
    let chunks = std::mem::take(&mut state.weather_work.phases[phase]);
    let mut overlay = std::mem::take(&mut state.weather_work.overlay);
    surface::overlay_columns(state, &mut overlay);
    let seed = state.world.seed();
    let tick = state.tick;
    for &chunk in &chunks {
        if !state.world.is_block_active(chunk.x, chunk.z) {
            continue;
        }
        let (x, z, rng) = sample_column(seed, tick, chunk);
        if let Some(pos) = surface::surface(state, &overlay, x, z) {
            settle_surface(state, writes, pos, rng);
        }
    }
    state.weather_work.phases[phase] = chunks;
    state.weather_work.overlay = overlay;
}

fn settle_surface(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    pos: BlockPos,
    mut rng: crate::natural_spawn::Rng,
) {
    if state.weather.0 == Weather::Thunder && rng.below(100_000) < 16 && rains_at(state, pos) {
        let strike = lightning::attract(
            state,
            BlockPos {
                y: pos.y + 1,
                ..pos
            },
        );
        let bolt = crate::projectiles::ProjectileState::new(
            crate::projectiles::ProjectileKind::Lightning,
            None,
            mc_data::ItemStack::EMPTY,
        );
        crate::projectiles::launch(
            state,
            bolt,
            [
                f64::from(strike.x) + 0.5,
                f64::from(strike.y),
                f64::from(strike.z) + 0.5,
            ],
            [0.0; 3],
        );
    }
    surface::precipitate(state, writes, pos, rng.below(u64::MAX));
}

#[cfg(test)]
#[path = "weather_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "weather_settle_tests.rs"]
mod settle_tests;
