//! Initial admission residuals, one horizontal 16-cell strip at a time.
//! Packed nibble i corresponds to edge i on both sides, including X faces.

use super::{AdmissionSlot, BlockLightTable, admission_opaque};
use mc_world::{ChunkSection, LightSection, SECTION_VOLUME};

const LANES: u64 = 0x1111_1111_1111_1111;

// One low bit per zero nibble. Fold before masking, without carries between lanes.
fn zero(value: u64) -> u64 {
    let pairs = value | (value >> 2);
    !(pairs | (pairs >> 1)) & LANES
}

enum Rows<'a> {
    Repeat(u64),
    Packed(&'a LightSection),
}

impl<'a> Rows<'a> {
    fn new(layer: &'a LightSection, face: usize) -> Self {
        if layer.is_zero() {
            return Self::Repeat(0);
        }
        if layer.shared_allocation().is_some() {
            return Self::Packed(layer);
        }
        // A uniform byte can still alternate levels along X. The two X
        // faces sample opposite nibbles, while Z faces retain both.
        let byte = layer.byte(0);
        Self::Repeat(match face {
            0 => u64::from(byte & 15) * LANES,
            1 => u64::from(byte >> 4) * LANES,
            _ => u64::from_le_bytes([byte; 8]),
        })
    }

    fn at(&self, start: usize, stride: usize) -> u64 {
        match self {
            Self::Repeat(word) => *word,
            Self::Packed(layer) if stride == 1 => {
                u64::from_le_bytes(std::array::from_fn(|i| layer.byte(start / 2 + i)))
            }
            Self::Packed(layer) => (0..16).fold(0, |word, i| {
                word | (u64::from(layer.get(start + i * stride)) << (4 * i))
            }),
        }
    }
}

// One bit per lane. Only unresolved pairs reach scalar material checks
// or the queue. A nonzero block level always survives selection.
#[derive(Default)]
struct Residual {
    active: u64,
    dark: u64,
    other_dark: u64,
    mouth: u64,
}

impl Residual {
    fn pair(unlit: u64, left: u64, right: u64, open_air: bool) -> Self {
        let (a0, a15) = (zero(left), zero(!left));
        let (b0, b15) = (zero(right), zero(!right));
        let fixed = unlit & ((a0 & b0) | (a15 & b15));
        Self {
            active: LANES ^ fixed,
            dark: unlit & a0 & b15,
            other_dark: unlit & a15 & b0,
            mouth: if open_air {
                unlit & zero(left ^ (14 * LANES))
            } else {
                0
            },
        }
    }
}

// A full dark Z strip has sixteen adjacent X cells. For narrow palettes
// they occupy at most two words. Check for the presence of each unacceptable
// code in parallel instead of resolving sixteen states and their light rules.
struct OpaqueRows<'a> {
    words: &'a [u64],
    bits: usize,
    entries: usize,
    low: u64,
    rejected: u16,
}

impl<'a> OpaqueRows<'a> {
    fn bind(section: &'a ChunkSection, table: &BlockLightTable) -> Option<Self> {
        let indices = section.indices()?;
        let bits = usize::from(indices.bits_per_entry());
        if bits > 4 {
            return None;
        }
        let mut rejected = 0;
        for (code, &state) in section.palette()?.iter().enumerate() {
            if !admission_opaque(state, table) {
                rejected |= 1 << code;
            }
        }
        // One low bit per entry, limited to exactly sixteen fields.
        let low = (u64::MAX >> (64 - 16 * bits)) / ((1 << bits) - 1);
        Some(Self {
            words: indices.words(),
            bits,
            entries: 64 / bits,
            low,
            rejected,
        })
    }

    fn covers(&self, start: usize) -> bool {
        let word = start / self.entries;
        let offset = start % self.entries;
        let mut codes = self.words[word] >> (offset * self.bits);
        let remaining = self.entries - offset;
        if remaining < 16 {
            // Three-bit words have a padding bit, not part of the next code.
            let shift = remaining * self.bits;
            codes = (codes & ((1 << shift) - 1)) | (self.words[word + 1] << shift);
        }
        let high = self.low << (self.bits - 1);
        let mut rejected = self.rejected;
        while rejected != 0 {
            let code = u64::from(rejected.trailing_zeros());
            rejected &= rejected - 1;
            // Subtract one per field. If every XOR is nonzero there is no
            // borrow between fields. Otherwise the first zero sets its high
            // bit. Only existence matters, never the lanes after a borrow.
            let diff = codes ^ (code * self.low);
            if diff.wrapping_sub(self.low) & !diff & high != 0 {
                return false;
            }
        }
        true
    }
}

pub(super) fn seed(
    left: &AdmissionSlot<'_>,
    right: Option<&AdmissionSlot<'_>>,
    face: usize,
    section: usize,
    check_pair: bool,
    table: &BlockLightTable,
    mut emit: impl FnMut(usize, Option<usize>),
) {
    let (first, opposite, stride) = [(0, 15, 16), (15, 0, 16), (0, 240, 1), (240, 0, 1)][face];
    let block = Rows::new(left.light.block.section(section).unwrap(), face);
    let air = right.is_none_or(|slot| slot.chunk.is_none());
    let pair = check_pair.then(|| {
        let sky = Rows::new(left.light.sky.section(section).unwrap(), face);
        let (other_sky, other_block) = match right {
            Some(peer) if !air => (
                Rows::new(peer.light.sky.section(section).unwrap(), face ^ 1),
                Rows::new(peer.light.block.section(section).unwrap(), face ^ 1),
            ),
            _ => (
                Rows::Repeat(u64::from(left.outside_sky) * LANES),
                Rows::Repeat(0),
            ),
        };
        (sky, other_sky, other_block)
    });
    let state = |slot: &AdmissionSlot<'_>, i: usize| {
        slot.chunk
            .map(|c| c.sections[section].get((i % 16) as u8, (i / 256) as u8, (i / 16 % 16) as u8))
    };
    let mut opaque = None;
    for y in 0..16 {
        let start = y * 256 + first;
        let across = y * 256 + opposite;
        let levels = block.at(start, stride);
        let mut row = if let Some((sky, other_sky, other_block)) = &pair {
            let unlit = zero(levels | other_block.at(across, stride));
            if unlit == 0 {
                Residual {
                    active: LANES,
                    ..Residual::default()
                }
            } else {
                Residual::pair(
                    unlit,
                    sky.at(start, stride),
                    other_sky.at(across, stride),
                    air && left.outside_sky != 0,
                )
            }
        } else {
            // A retained face can still supply block light to virtual air.
            Residual {
                active: LANES ^ zero(levels),
                ..Residual::default()
            }
        };
        // Only this mask uses the left opaque predicate on every lane.
        // Strided X faces, partial strips, the opposite dark side and
        // transmitting mouths retain their exact lane tests below.
        if stride == 1
            && row.dark == LANES
            && opaque
                .get_or_insert_with(|| OpaqueRows::bind(&left.chunk?.sections[section], table))
                .as_ref()
                .is_some_and(|proof| proof.covers(start))
        {
            continue;
        }
        // Preserve Y/edge and left/right order, including duplicate corners.
        while row.active != 0 {
            let shift = row.active.trailing_zeros();
            let bit = 1_u64 << shift;
            row.active &= row.active - 1;
            let edge = shift as usize / 4;
            let i = start + edge * stride;
            let j = across + edge * stride;
            if row.dark & bit != 0 && state(left, i).is_some_and(|s| admission_opaque(s, table)) {
                continue;
            }
            if row.other_dark & bit != 0
                && right
                    .and_then(|p| state(p, j))
                    .is_some_and(|s| admission_opaque(s, table))
            {
                continue;
            }
            // Missing air permanently supplies 15 to a transmitting mouth.
            if row.mouth & bit != 0
                && state(left, i).is_some_and(|s| {
                    table.faces(s.0) == 0
                        && table.opacity(s.0).unwrap_or(0) <= 1
                        && table.emission(s.0).unwrap_or(0) == 0
                })
            {
                continue;
            }
            // Never discard the real receiver at level one. A virtual
            // corner can also be fed by an independent second neighbour.
            let strong = (levels >> shift) & 15 > 1;
            let corner = matches!(edge, 0 | 15);
            let peer = right.is_some()
                && (check_pair || strong)
                && (!air || (left.outside_sky != 0 && (strong || corner)));
            let base = section * SECTION_VOLUME;
            emit(base + i, peer.then_some(base + j));
        }
    }
}
