//! Sparse crop credits are private chunk metadata, not client block entities.
//! A sorted local cell list exists only while this chunk has fertilized crops.
use super::{BlockRegistry, Chunk, ChunkPos, ChunkWorld, CoreError};
use crate::farming::harvest::produce;
use crate::journal::{JournalEntry, Replay};
use mc_nbt::Tag;
use mc_world::BlockPos;
use std::sync::Arc;

const KEY: &str = "KrasnokamenFertilizedCrops";

fn column(pos: BlockPos) -> ChunkPos {
    ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    }
}

fn cell(pos: BlockPos) -> i32 {
    (pos.y << 8) | (pos.z.rem_euclid(16) << 4) | pos.x.rem_euclid(16)
}

/// Validate only the marked cells on native admission. Missing is the old
/// save format as well as the normal case for unfertilized chunks.
pub(super) fn adopt(
    chunk: &mut Arc<Chunk>,
    blocks: &BlockRegistry,
    overlay: &super::HashMap<(i32, i32, i32), u32>,
) -> Result<(), String> {
    let mut tags = chunk.extras.iter().filter(|(key, _)| key == KEY);
    let Some((_, value)) = tags.next() else {
        return Ok(());
    };
    let Tag::IntArray(cells) = value else {
        return Err(format!("{KEY}: expected an int array"));
    };
    if tags.next().is_some() || !cells.is_sorted_by(|a, b| a < b) {
        return Err(format!("{KEY}: duplicate or unordered entries"));
    }
    let mut retired = Vec::new();
    for &packed in cells {
        let (x, y, z) = ((packed & 15) as u8, packed >> 8, ((packed >> 4) & 15) as u8);
        let Some(old) = chunk
            .get_block(x, y, z)
            .and_then(|id| blocks.by_id(id))
            .filter(|block| produce(block).is_some())
        else {
            return Err(format!("{KEY}: no food crop at local ({x},{y},{z})"));
        };
        // An edit buffered before admission had no preimage at set_block.
        // Its ordinary block post-image owns the fold, dirty revision and WAL.
        if !overlay.is_empty()
            && let Some(&next) = overlay.get(&(
                chunk.pos.x * 16 + i32::from(x),
                y,
                chunk.pos.z * 16 + i32::from(z),
            ))
            && crate::farming::harvest::ends_planting(blocks, old, next)
        {
            retired.push(packed);
        }
    }
    for packed in retired.into_iter().rev() {
        update(chunk, packed, false);
    }
    Ok(())
}

fn credits(chunk: &Chunk) -> Option<(usize, &[i32])> {
    let index = chunk.extras.iter().position(|(key, _)| key == KEY)?;
    let Tag::IntArray(cells) = &chunk.extras[index].1 else {
        unreachable!("validated crop metadata")
    };
    Some((index, cells))
}

/// Check for a real edge before copying any shared chunk snapshot.
fn update(chunk: &mut Arc<Chunk>, packed: i32, fertilized: bool) -> bool {
    if let Some((index, cells)) = credits(chunk) {
        let entry = cells.binary_search(&packed);
        if entry.is_ok() == fertilized {
            return false;
        }
        let extras = &mut Arc::make_mut(chunk).extras;
        let Tag::IntArray(cells) = &mut extras[index].1 else {
            unreachable!("validated crop metadata")
        };
        match entry {
            Ok(i) => {
                cells.remove(i);
                if cells.is_empty() {
                    extras.remove(index);
                }
            }
            Err(i) => cells.insert(i, packed),
        }
    } else if fertilized {
        Arc::make_mut(chunk)
            .extras
            .push((KEY.into(), Tag::IntArray(vec![packed])));
    } else {
        return false;
    }
    true
}

impl ChunkWorld {
    pub(crate) fn fertilized(&self, pos: BlockPos) -> bool {
        self.chunk(column(pos))
            .and_then(credits)
            .is_some_and(|(_, cells)| cells.binary_search(&cell(pos)).is_ok())
    }

    pub(crate) fn set_fertilized(&mut self, pos: BlockPos, fertilized: bool) {
        let key = column(pos);
        if let Some(chunk) = self.chunks.get_mut(&key)
            && update(chunk, cell(pos), fertilized)
        {
            self.dirty.insert(key);
            self.bump_storage_revision(key);
            self.crop_yield_changes
                .insert([pos.x, pos.y, pos.z], fertilized);
        }
    }

    pub(crate) fn journal_crop_yields(&mut self, entries: &mut Vec<JournalEntry>) {
        for (pos, fertilized) in std::mem::take(&mut self.crop_yield_changes) {
            entries.push(JournalEntry::CropYield { pos, fertilized });
        }
    }

    pub(crate) fn restore_crop_yields(&mut self, replay: &Replay) -> Result<(), CoreError> {
        for (&(x, y, z), &fertilized) in &replay.crop_yields {
            let pos = BlockPos { x, y, z };
            let block = self
                .stored_block_at(x, y, z)
                .and_then(|id| self.source.blocks.by_id(mc_world::BlockStateId(id)));
            if block.is_none() || (fertilized && block.and_then(produce).is_none()) {
                return Err(CoreError::Storage(format!(
                    "{KEY}: invalid target ({x},{y},{z}) for fertilized={fertilized}"
                )));
            }
            self.set_fertilized(pos, fertilized);
        }
        // WAL is already durable, but the next checkpoint must include it.
        self.crop_yield_changes.clear();
        Ok(())
    }
}
