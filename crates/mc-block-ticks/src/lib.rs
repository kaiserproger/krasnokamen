//! Serializable scheduled-block-tick checkpoint and WAL value types.
//!
//! Queue ownership, validation and tick execution stay in `mc-core`.

use mc_data::Identifier;
use mc_world::{BlockPos, ScheduledBlockTick};
use serde::{Deserialize, Serialize};

/// Native absolute post-image. Vanilla NBT uses i/x/y/z/t/p instead; its
/// sequence is list order, as implemented by mc-world's existing Anvil codec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockTickImage {
    pub pos: [i32; 3],
    pub block: Identifier,
    pub trigger_tick: u64,
    pub priority: i32,
    pub sequence: u64,
}

impl BlockTickImage {
    pub fn from_tick(tick: &ScheduledBlockTick) -> Self {
        Self {
            pos: [tick.pos.x, tick.pos.y, tick.pos.z],
            block: tick.block.clone(),
            trigger_tick: tick.trigger_tick,
            priority: tick.priority,
            sequence: tick.sequence(),
        }
    }

    pub fn into_tick(self) -> ScheduledBlockTick {
        ScheduledBlockTick::from_storage(
            BlockPos {
                x: self.pos[0],
                y: self.pos[1],
                z: self.pos[2],
            },
            self.block,
            self.trigger_tick,
            self.priority,
            self.sequence,
        )
    }
}

/// Empty chunk images are tombstones too: a later reload must not import an
/// already consumed tick from an older region chunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockTickChunkImage {
    pub chunk: [i32; 2],
    pub ticks: Vec<BlockTickImage>,
}
