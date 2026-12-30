//! Populate a mixed section in packed order. Many different states resolve
//! to the same material; even the last different palette slot can be dead.
use super::*;
use crate::section::PackedBitArray;

// Broadcast each exceptional code to all fields of a word. Bound the work
// per word even for large palettes with many different materials.
fn exceptions(
    palette: &[LightMaterial],
    background: LightMaterial,
    stride: u64,
) -> Option<([u64; 4], usize)> {
    let mut codes = [0; 4];
    let mut count = 0;
    for (code, &material) in palette.iter().enumerate() {
        if material != background {
            *codes.get_mut(count)? = code as u64 * stride;
            count += 1;
        }
    }
    Some((codes, count))
}

pub(super) fn populate<const W: usize>(
    origin: WCoord,
    indices: &PackedBitArray,
    ws: &mut LightWorkspace,
) {
    let bits = usize::from(indices.bits_per_entry());
    let entries = 64 / bits;
    let mask = (1_u64 << bits) - 1;
    // Sample one live cell, not a potentially unused palette entry. This
    // choice affects only the cost. Never pre-seed an emitter out of order.
    let background = ws.palette[indices.get(SECTION_VOLUME / 2) as usize];
    let stride = (u64::MAX >> (64 % bits)) / mask;
    if background.emission == 0
        && let Some((codes, count)) = exceptions(&ws.palette, background, stride)
    {
        let (x, y, z) = origin;
        populate_uniform_section::<W>(x, z, y, background, ws);
        let high = stride << (bits - 1);
        let low = high - stride;
        for (word_index, &word) in indices.words().iter().enumerate() {
            let mut hits = 0;
            for &code in &codes[..count] {
                // Adding the low-bit mask cannot carry across a field. Its
                // high bit stays clear exactly for a zero low part. Including
                // the original high bit makes the test exact even at 1 bit.
                let diff = word ^ code;
                hits |= !(((diff & low) + low) | diff);
            }
            let start = word_index * entries;
            let valid = entries.min(SECTION_VOLUME - start) * bits;
            hits &= high & (u64::MAX >> (64 - valid));
            while hits != 0 {
                let offset = hits.trailing_zeros() as usize / bits;
                hits &= hits - 1;
                let code = (word >> (offset * bits)) & mask;
                write_cell::<W>(origin, start + offset, ws.palette[code as usize], ws);
            }
        }
    } else {
        for (word_index, &word) in indices.words().iter().enumerate() {
            let start = word_index * entries;
            for offset in 0..entries.min(SECTION_VOLUME - start) {
                let code = (word >> (offset * bits)) & mask;
                write_cell::<W>(origin, start + offset, ws.palette[code as usize], ws);
            }
        }
    }
}

#[inline]
fn write_cell<const W: usize>(
    (x, y, z): WCoord,
    cell: usize,
    material: LightMaterial,
    ws: &mut LightWorkspace,
) {
    let lx = cell % SECTION_DIM;
    let lz = (cell / SECTION_DIM) % SECTION_DIM;
    let ly = y + cell / (SECTION_DIM * SECTION_DIM);
    let idx = grid_idx::<W>(x + lx, ly, z + lz);
    ws.opacity[idx] = material.opacity;
    if material.emission > 0 {
        ws.cover_emitter::<W>(y);
        ws.block[idx] = material.emission;
        ws.emitters.push(idx as u32);
    }
}
