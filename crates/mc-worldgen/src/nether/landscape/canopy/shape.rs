//! Local silhouettes. Distances are measured away from the supporting face;
//! only the pendant grows down. Each rib can curl independently of its neighbour.

use super::{Kind, Plan, RADIUS, SIDE};

#[derive(Clone, Copy, Default)]
pub(super) struct Column {
    pub(super) filled: u16,
    pub(super) wood: u16,
    pub(super) light: u16,
    pub(super) tassel: u8,
}

impl Column {
    fn span(first: i32, last: i32) -> u16 {
        ((1u16 << last) - 1) & !((1u16 << (first - 1)) - 1)
    }

    fn fill(&mut self, first: i32, last: i32) {
        self.filled |= Self::span(first, last);
    }

    fn stem(&mut self, first: i32, last: i32) {
        self.wood |= Self::span(first, last);
        self.filled |= self.wood;
    }

    fn bud(&mut self, first: i32, last: i32) {
        self.light |= Self::span(first, last);
        self.filled |= self.light;
    }
}

impl Plan {
    pub(super) fn grow(&mut self, seed: u64) {
        match self.kind {
            Kind::Fungus(0) => self.bell(seed),
            Kind::Fungus(_) => self.sails(seed),
            Kind::Lantern => self.antlers(seed),
            Kind::Pendant => self.drip(seed),
        }
    }

    fn rib(&mut self, turn: u32, reach: i32, side: i32) -> &mut Column {
        let (dx, dz) = match turn % 4 {
            0 => (reach, side),
            1 => (-side, reach),
            2 => (-reach, -side),
            _ => (side, -reach),
        };
        &mut self.columns[((RADIUS + dz) * SIDE + RADIUS + dx) as usize]
    }

    // A domed crimson bell. The rolled lip breaks at the diagonals; one
    // quadrant pulls back and exposes the gills and their recessed lights.
    fn bell(&mut self, seed: u64) {
        let h = 6 + (seed % 4) as i32;
        let centre = self.rib(0, 0, 0);
        centre.stem(1, h);
        centre.fill(h + 1, h + 2);
        let rotation = (seed >> 2) as u32;
        for i in 0..4 {
            let roll = seed.rotate_right(5 + i * 13);
            let turn = rotation.wrapping_add(i);
            let reach = if i == 3 { 2 } else { 3 + (roll & 1) as i32 };
            let lean = if roll & 2 == 0 { -1 } else { 1 };
            // Fork into the bell from below, leaving the recessed lamps visible.
            self.rib(turn, 1, 0).stem(h - 2, h - 1);
            self.rib(turn, 2, 0).stem(h - 1, h - 1);
            self.rib(turn, 1, 0)
                .fill(h, h + 1 + ((roll >> 2) & 1) as i32);
            self.rib(turn, 1, 1).fill(h, h + 1);
            for r in 2..=reach {
                let drop = i32::from(r == reach);
                self.rib(turn, r, 0).fill(h - drop, h + 1 - drop);
                self.rib(turn, r, lean).fill(h - drop, h);
                if r < reach && (r == 2 || roll & 8 != 0) {
                    self.rib(turn, r, -lean).fill(h, h);
                }
            }
            if i % 2 == 0 {
                self.rib(turn, 2, 0).bud(h - 1, h - 1);
            }
            let lip = self.rib(turn, reach, lean);
            if roll & 16 != 0 {
                lip.fill(h - 2, h - 2);
            }
            if i == 0 || roll & 32 != 0 {
                lip.tassel = 1 + ((roll >> 6) % 4) as u8;
            }
        }
    }

    // Warped fans ascend in a spiral. Each has a narrow neck, a scoop and
    // an upturned asymmetric edge; sky shows through between the tiers.
    fn sails(&mut self, seed: u64) {
        let h = 8 + (seed % 5) as i32;
        let centre = self.rib(0, 0, 0);
        centre.stem(1, h);
        centre.fill(h + 1, h + 2);
        let rotation = (seed >> 3) as u32;
        let side = if seed & 32 == 0 { -1 } else { 1 };
        for i in 0..4 {
            let roll = seed.rotate_right(7 + i * 12);
            let turn = rotation.wrapping_add(i);
            let y = h - [0, 2, 1, 4][i as usize];
            self.rib(turn, 1, 0).stem(y - 1, y);
            self.rib(turn, 2, 0).stem(y - 1, y - 1);
            self.rib(turn, 1, 0).fill(y + 1, y + 1);
            self.rib(turn, 1, side).fill(y + 1, y + 1);
            self.rib(turn, 2, 0).fill(y, y + 1);
            self.rib(turn, 2, side).fill(y + 1, y + 2);
            self.rib(turn, 3, side).fill(y + 1, y + 2);
            self.rib(turn, 3, 0).fill(y + 1, y + 1);
            if roll & 1 != 0 {
                self.rib(turn, 3, 2 * side).fill(y + 2, y + 2);
            }
            if roll & 2 != 0 {
                self.rib(turn, 4, side).fill(y + 2, y + 2);
            }
            if i == 1 || (i == 2 && roll & 4 != 0) {
                self.rib(turn, 2, 0).bud(y, y);
            }
        }
    }

    // A bare dark trunk with climbing forks, no wart mantle. Twin lanterns
    // sit above the last elbows, not in a ring around a fungus cap.
    fn antlers(&mut self, seed: u64) {
        let h = 4 + (seed % 3) as i32;
        let centre = self.rib(0, 0, 0);
        centre.stem(1, h + 4);
        centre.bud(h + 5, h + 6);
        let rotation = (seed >> 4) as u32;
        for i in 0..3 + ((seed >> 6) & 1) as u32 {
            let roll = seed.rotate_right(7 + i * 13);
            let turn = rotation.wrapping_add(i);
            let side = if roll & 1 == 0 { -1 } else { 1 };
            let y = h - 1 + (i % 3) as i32;
            self.rib(turn, 1, 0).stem(y, y + 1);
            self.rib(turn, 2, 0).stem(y + 1, y + 1);
            self.rib(turn, 2, side).stem(y + 1, y + 2);
            let reach = if i == 0 || roll & 2 == 0 { 3 } else { 2 };
            let tip = self.rib(turn, reach, side);
            tip.stem(y + 2, y + 2);
            tip.bud(y + 3, y + 4);
            // Face the outer lamps away from the trunk. Keep a stripe of
            // air between the rising tip and the higher, central flame.
            if i == 1 || roll & 4 != 0 {
                self.rib(turn, reach, 0).bud(y + 3, y + 3);
            }
        }
    }

    // Tear-shaped forks peeling off a short neck at different depths.
    fn drip(&mut self, seed: u64) {
        // Leave a single attachment at the highest level even on a flat roof.
        let neck = 2 + (seed & 1) as i32;
        self.rib(0, 0, 0).bud(1, neck + 2);
        let rotation = (seed >> 1) as u32;
        // Opposite forks reach out first, then turn down. Stagger their
        // elbows so there is no solid disk, even seen from directly below.
        for i in 0..3 {
            let roll = seed.rotate_right(4 + i * 16);
            let turn = rotation.wrapping_add(i);
            let side = if roll & 1 == 0 { -1 } else { 1 };
            let y = neck + [0, 2, 1][i as usize];
            self.rib(turn, 1, 0).bud(y, y + 1);
            self.rib(turn, 2, 0).bud(y + 1, y + 1);
            let reach = if i == 0 || roll & 2 == 0 { 3 } else { 2 };
            self.rib(turn, 2, side).bud(y + 1, y + 2);
            let depth = y + 3 + i32::from(i == 0) + ((roll >> 2) & 1) as i32;
            self.rib(turn, reach, side).bud(y + 2, depth);
        }
    }
}
