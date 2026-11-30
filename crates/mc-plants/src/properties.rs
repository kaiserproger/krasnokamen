//! Block-state property queries and edits shared with farming.

use mc_world::{BlockRegistry, BlockStateId};

pub fn prop<'a>(blocks: &'a BlockRegistry, state: u32, name: &str) -> Option<&'a str> {
    blocks
        .by_id(BlockStateId(state))?
        .properties
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}
