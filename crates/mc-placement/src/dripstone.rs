//! A pointed column grows away from its support. Its profile is local: only
//! the last two segments depend on where the free end is.

use mc_data::block_facts::{SturdyFace, has_full_sturdy_face};
use mc_data::blocks::POINTED_DRIPSTONE;
use mc_world::BlockState;

use super::{BlockPos, BlockRegistry, BlockStateId, Click, Face, set, step};

fn property<'a>(state: &'a BlockState, key: &str) -> Option<&'a str> {
    state
        .properties
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

/// Which way the tip of this pointed-dripstone column points.
#[must_use]
pub fn direction(state: &BlockState) -> Option<Face> {
    if state.block.id.as_str() != POINTED_DRIPSTONE {
        return None;
    }
    Face::from_name(property(state, "vertical_direction")?)
}

/// A column attaches to the full face behind it or continues another
/// segment pointing the same way. Two meeting tips never support each other.
#[must_use]
pub fn supported_by(anchor: &BlockState, tip: Face) -> bool {
    let face = match tip {
        Face::Down => SturdyFace::Down,
        Face::Up => SturdyFace::Up,
        _ => return false,
    };
    direction(anchor) == Some(tip)
        || has_full_sturdy_face(anchor.id.0, &anchor.block.id, &anchor.properties, face)
}

pub(super) fn placement(
    blocks: &BlockRegistry,
    target: BlockPos,
    click: &Click,
    read: &dyn Fn(BlockPos) -> Option<u32>,
    props: &mut [(String, String)],
) -> Option<()> {
    // SpeleothemBlock prefers the opposite of the vertical look direction,
    // even on a side click. A level gaze prefers a standing tip.
    let preferred = if click.pitch < 0.0 {
        Face::Down
    } else {
        Face::Up
    };
    let tip = [preferred, preferred.opposite()].into_iter().find(|&tip| {
        read(step(target, tip.opposite()))
            .and_then(|id| blocks.by_id(BlockStateId(id)))
            .is_some_and(|anchor| supported_by(anchor, tip))
    })?;
    set(props, "vertical_direction", tip.name());
    let thickness = profile(blocks, target, tip, !click.sneaking, read)?;
    set(props, "thickness", thickness);
    Some(())
}

fn profile(
    blocks: &BlockRegistry,
    pos: BlockPos,
    tip: Face,
    merge: bool,
    read: &dyn Fn(BlockPos) -> Option<u32>,
) -> Option<&'static str> {
    let at = |pos| blocks.by_id(BlockStateId(read(pos)?));
    let front = step(pos, tip);
    let next = at(front)?;
    let facing = direction(next);
    if facing == Some(tip.opposite()) {
        // Only placement starts a join. A neighbor update propagates an
        // existing join, but must not weld two sneak-placed tips together.
        return Some(
            if merge || property(next, "thickness") == Some("tip_merge") {
                "tip_merge"
            } else {
                "tip"
            },
        );
    }
    // Read orientations, not the old neighbor thickness: an entire batch is
    // resolved against the same after-image, including a newly exposed tip.
    if facing != Some(tip) {
        return Some("tip");
    }
    if direction(at(step(front, tip))?) != Some(tip) {
        return Some("frustum");
    }
    Some(if direction(at(step(pos, tip.opposite()))?) == Some(tip) {
        "middle"
    } else {
        "base"
    })
}

pub(super) fn update(
    blocks: &BlockRegistry,
    pos: BlockPos,
    state: &BlockState,
    tip: Face,
    read: &dyn Fn(BlockPos) -> Option<u32>,
) -> Option<u32> {
    let old = property(state, "thickness")?;
    // A newly unsupported segment retains its profile until it falls or
    // drops. In particular, a detached middle is not a new rooted base.
    let anchor = blocks.by_id(BlockStateId(read(step(pos, tip.opposite()))?))?;
    if !supported_by(anchor, tip) {
        return Some(state.id.0);
    }
    let new = profile(blocks, pos, tip, old == "tip_merge", read)?;
    if new == old {
        return Some(state.id.0);
    }
    let mut props = state.properties.clone();
    set(&mut props, "thickness", new);
    blocks
        .by_name_and_props(&state.block.id, &props)
        .map(|id| id.0)
}

/// A support pop or a falling entity can remove a merged tip after the
/// regular shape pass. Its partner remains attached to its own support.
#[must_use]
pub fn split_partner(
    blocks: &BlockRegistry,
    pos: BlockPos,
    removed: u32,
    read: &dyn Fn(BlockPos) -> Option<u32>,
) -> Option<(BlockPos, u32)> {
    let state = blocks.by_id(BlockStateId(removed))?;
    let tip = direction(state)?;
    if property(state, "thickness")? != "tip_merge" {
        return None;
    }
    let partner = step(pos, tip);
    let other = blocks.by_id(BlockStateId(read(partner)?))?;
    if direction(other) != Some(tip.opposite()) || property(other, "thickness")? != "tip_merge" {
        return None;
    }
    let mut props = other.properties.clone();
    set(&mut props, "thickness", "tip");
    Some((
        partner,
        blocks.by_name_and_props(&other.block.id, &props)?.0,
    ))
}
