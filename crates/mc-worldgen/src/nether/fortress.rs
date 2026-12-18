//! The Cinder Lock. A low water stair leads to a gatehouse, then two routes
//! around a void: down through the cloister or up to the blaze lantern.
//! All coordinates except heights are local until the final quarter turn.

use super::{BlockPos, GeneratedStructureSite, Rotation, id};
use crate::nether::splitmix64;

#[path = "fortress_bank.rs"]
mod bank;
#[path = "fortress_masonry.rs"]
mod masonry;
pub(in crate::nether::structures) use masonry::Masonry;

#[cfg(test)]
#[path = "fortress_piece_tests.rs"]
mod piece_tests;

const FOUNDATION: i32 = 30;
const HUB: i32 = 64;
const CARDINALS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hall {
    Quay,
    Gate,
    Crossing,
    Cloister,
    Treasury,
    Furnace,
    Lantern,
    Lookout,
    Barbican,
}

#[derive(Clone, Copy)]
struct Room {
    hall: Hall,
    x: i32,
    y: i32,
    z: i32,
    r: i32,
    height: i32,
    doors: u8,
}

impl Room {
    fn new(hall: Hall, x: i32, y: i32, z: i32, r: i32, height: i32) -> Self {
        Self {
            hall,
            x,
            y,
            z,
            r,
            height,
            doors: 0,
        }
    }

    fn doorway(self, u: i32, v: i32) -> bool {
        let side = match (u, v) {
            (-1..=1, z) if z == -self.r => 0,
            (x, -1..=1) if x == self.r => 1,
            (-1..=1, z) if z == self.r => 2,
            (x, -1..=1) if x == -self.r => 3,
            _ => return false,
        };
        self.doors & (1 << side) != 0
    }
}

/// The two occupied end squares are not part of the connecting span. Route
/// direction is always uphill, so the high half of every stair faces forward.
#[derive(Clone, Copy)]
struct Span {
    x: i32,
    y: i32,
    z: i32,
    facing: usize,
    length: i32,
    rise: i32,
    covered: bool,
}

impl Span {
    fn link(rooms: &mut [Room], mut from: usize, mut to: usize, covered: bool) -> Self {
        if rooms[from].y > rooms[to].y {
            std::mem::swap(&mut from, &mut to);
        }
        let (a, b) = (rooms[from], rooms[to]);
        let (dx, dz) = (b.x - a.x, b.z - a.z);
        let facing = CARDINALS
            .iter()
            .position(|&dir| dir == (dx.signum(), dz.signum()))
            .expect("fortress spans are axial");
        rooms[from].doors |= 1 << facing;
        rooms[to].doors |= 1 << ((facing + 2) % 4);
        let length = dx.abs() + dz.abs() - a.r - b.r - 1;
        let rise = b.y - a.y;
        debug_assert!(length > rise);
        Self {
            x: a.x + dx.signum() * (a.r + 1),
            y: a.y,
            z: a.z + dz.signum() * (a.r + 1),
            facing,
            length,
            rise,
            covered,
        }
    }

    fn point(self, along: i32, across: i32, y: i32) -> [i32; 3] {
        let (dx, dz) = CARDINALS[self.facing];
        [
            self.x + dx * along - dz * across,
            y,
            self.z + dz * along + dx * across,
        ]
    }

    // Split at changes of deck height. A single box from one landing to the
    // other would count natural cave floor *under* the upper landing as a hall.
    fn runs(self) -> impl Iterator<Item = Part> {
        let flat = (self.length - self.rise + 1) / 2;
        (0..=self.rise).map(move |step| {
            let start = if step == 0 { 0 } else { flat + step - 1 };
            let end = if step == self.rise {
                self.length - 1
            } else {
                flat + step - 1
            };
            Part::Run {
                span: self,
                step,
                start,
                end,
            }
        })
    }
}

#[derive(Clone, Copy)]
enum Part {
    Room(Room),
    Run {
        span: Span,
        step: i32,
        start: i32,
        end: i32,
    },
}

impl Part {
    fn corners(self) -> ([i32; 3], [i32; 3]) {
        match self {
            Self::Room(r) => (
                [r.x - r.r, r.y, r.z - r.r],
                [r.x + r.r, r.y + r.height, r.z + r.r],
            ),
            Self::Run {
                span,
                step,
                start,
                end,
            } => (
                span.point(start, -2, span.y + step),
                span.point(end, 2, span.y + step + 6),
            ),
        }
    }
}

/// Geometry of a Cinder Lock, not evidence that one was generated.
/// Resolve a saved native fortress start at this chunk first. Its locate anchor
/// and complete bounding box must match; the old cross ends at Y=71 and must
/// never be interpreted as this plan, even when the anchor is identical.
pub struct Plan {
    origin: BlockPos,
    turn: Rotation,
    rooms: [Room; 9],
    spans: [Span; 10],
}

impl Plan {
    /// Maximum offset from the start chunk. Even the landing at +39 from
    /// the central (+8,+8) anchor remains within two chunks.
    pub const CHUNK_RADIUS: i32 = 2;

    pub(super) fn anchor(cx: i32, cz: i32) -> BlockPos {
        BlockPos {
            x: cx * 16 + 8,
            y: HUB + 1,
            z: cz * 16 + 8,
        }
    }

    pub(super) fn site(cx: i32, cz: i32) -> GeneratedStructureSite {
        GeneratedStructureSite {
            structure: id("minecraft:fortress"),
            position: Self::anchor(cx, cz),
            start_chunk: (cx, cz),
        }
    }

    /// Reconstruct the layout for a world seed and start **chunk** coordinates.
    /// No placement, biome or saved-world checks are performed here.
    #[must_use]
    pub fn new(seed: i64, cx: i32, cz: i32) -> Self {
        let chunk_key = (u64::from(cx as u32) << 32) | u64::from(cz as u32);
        let draw = splitmix64(seed as u64 ^ chunk_key ^ 0x4349_4e44_4552);
        let turn = [
            Rotation::None,
            Rotation::Clockwise90,
            Rotation::Clockwise180,
            Rotation::CounterClockwise90,
        ][(draw & 3) as usize];
        let west = -23 - ((draw >> 2) & 7) as i32;
        let east = 24 + ((draw >> 5) & 7) as i32;
        let rear = -24 - ((draw >> 8) & 7) as i32;
        let high = 72 + ((draw >> 11) % 3) as i32;
        let flank = if draw & (1 << 13) == 0 { west } else { east };
        let mut rooms = [
            Room::new(Hall::Quay, 0, 54, 36, 3, 5),
            Room::new(Hall::Gate, 0, 60, 20, 5, 13),
            Room::new(Hall::Crossing, 0, HUB, 0, 6, 10),
            Room::new(Hall::Cloister, west, 60, 0, 6, 9),
            Room::new(Hall::Treasury, west, 64, rear, 6, 12),
            Room::new(Hall::Furnace, 0, 68, rear, 5, 8),
            Room::new(Hall::Lantern, east, high, rear, 7, 17),
            Room::new(Hall::Lookout, east, 68, 0, 5, 8),
            Room::new(Hall::Barbican, flank, 62, 20, 4, 10),
        ];
        // Back ring is always traversable. The second circuit cuts through
        // the furnace or rejoins a flank from the lower barbican instead.
        let shortcut = if draw & (1 << 14) == 0 {
            (2, 5, false)
        } else {
            (8, if flank == west { 3 } else { 7 }, true)
        };
        let spans = [
            (0, 1, false),
            (1, 2, false),
            (2, 3, true),
            (3, 4, true),
            (4, 5, false),
            (5, 6, false),
            (6, 7, false),
            (7, 2, false),
            (1, 8, true),
            shortcut,
        ]
        .map(|(a, b, covered)| Span::link(&mut rooms, a, b, covered));
        Self {
            origin: Self::anchor(cx, cz),
            turn,
            rooms,
            spans,
        }
    }

    fn world(&self, local: [i32; 3]) -> BlockPos {
        let [x, y, z] = self.turn.transform(local);
        BlockPos {
            x: x + self.origin.x,
            y,
            z: z + self.origin.z,
        }
    }

    fn parts(&self) -> impl Iterator<Item = Part> + '_ {
        self.rooms
            .iter()
            .copied()
            .map(Part::Room)
            .chain(self.spans.iter().copied().flat_map(Span::runs))
    }

    fn footprint(&self, part: Part) -> (BlockPos, BlockPos) {
        let (a, b) = part.corners();
        let (a, b) = (self.world(a), self.world(b));
        (
            BlockPos {
                x: a.x.min(b.x),
                y: a.y,
                z: a.z.min(b.z),
            },
            BlockPos {
                x: a.x.max(b.x),
                y: b.y,
                z: a.z.max(b.z),
            },
        )
    }

    /// Inclusive monster volumes. Masonry uses these same pieces, not a
    /// reconstructed cross or the complete enclosing start box.
    pub fn pieces(&self) -> impl Iterator<Item = (BlockPos, BlockPos)> + '_ {
        self.parts().map(|part| self.footprint(part))
    }

    /// The start also owns the deep piers, unlike individual walking volumes.
    #[must_use]
    pub fn bounds(&self) -> (BlockPos, BlockPos) {
        let mut min = BlockPos {
            y: FOUNDATION,
            ..self.origin
        };
        let mut max = self.origin;
        for (a, b) in self.pieces() {
            min.x = min.x.min(a.x);
            min.z = min.z.min(a.z);
            max.x = max.x.max(b.x);
            max.y = max.y.max(b.y);
            max.z = max.z.max(b.z);
        }
        (min, max)
    }
}
