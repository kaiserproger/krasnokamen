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

/// The state with one property changed.
pub fn with_prop(
    blocks: &BlockRegistry,
    state: u32,
    name: &str,
    value: &str,
) -> Option<u32> {
    let current = blocks.by_id(BlockStateId(state))?;
    let mut props = current.properties.clone();
    props.iter_mut().find(|(key, _)| key == name)?.1 = value.to_owned();
    blocks
        .by_name_and_props(&current.block.id, &props)
        .map(|id| id.0)
}
