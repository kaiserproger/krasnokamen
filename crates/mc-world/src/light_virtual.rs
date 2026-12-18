//! Missing columns conduct block light but have no persistent light layers.
//! Reconstruct their old gradient before removal; never publish scratch slots.
use super::*;

type Window = [[Option<ChunkLight>; 3]; 3];

#[derive(Default)]
pub(super) struct Bridge(u16);

impl Bridge {
    pub(super) fn ensure(
        &mut self,
        window: &mut Window,
        geometry: ChunkGeometry,
        x: usize,
        z: usize,
    ) {
        self.0 |= 1 << (z * 3 + x);
        window[z][x] = Some(ChunkLight::zeroed_for_geometry(geometry));
    }

    pub(super) fn discard(mut self, window: &mut Window) {
        while self.0 != 0 {
            let i = self.0.trailing_zeros() as usize;
            window[i / 3][i % 3] = None;
            self.0 &= self.0 - 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn restore(
        &mut self,
        window: &mut Window,
        chunks: &[[Option<&Chunk>; 3]; 3],
        table: &BlockLightTable,
        geometry: ChunkGeometry,
        edit: WCoord,
        previous: BlockStateId,
        reach: usize,
    ) {
        // An opening only needs the incoming light of its immediate peers.
        // A removal can also need the peers of the furthest cleared cell.
        let distance = |p: usize, c: usize| p.abs_diff(p.clamp(c * 16, c * 16 + 15));
        if !chunks.iter().enumerate().any(|(z, row)| {
            row.iter().enumerate().any(|(x, chunk)| {
                chunk.is_none() && distance(edit.0, x) + distance(edit.2, z) <= reach
            })
        }) {
            return;
        }

        // Only vertical bands reachable from a missing peer can supply it.
        // Start at the real side, where the pre-edit levels are still cached.
        let mut queue = VecDeque::new();
        let band = reach + 14;
        let low = edit.1.saturating_sub(band) / 16;
        let high = ((edit.1 + band) / 16).min(geometry.section_count() - 1);
        for (cz, row) in window.iter().enumerate() {
            for (cx, slot) in row.iter().enumerate() {
                let Some(light) = slot else { continue };
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = cx.wrapping_add_signed(dx);
                    let nz = cz.wrapping_add_signed(dz);
                    if nx >= 3 || nz >= 3 || chunks[nz][nx].is_some() {
                        continue;
                    }
                    for section in low..=high {
                        let layer = light.block.section(section).unwrap();
                        if layer.is_zero() {
                            continue;
                        }
                        for y in 0..16 {
                            for edge in 0..16 {
                                let side = |dir| match dir {
                                    -1 => 0,
                                    1 => 15,
                                    _ => edge,
                                };
                                let (x, z) = (side(dx), side(dz));
                                let level = layer.get(y * 256 + z * 16 + x);
                                if level <= 1 {
                                    continue;
                                }
                                let from = (cx * 16 + x, section * 16 + y, cz * 16 + z);
                                let faces = if from == edit {
                                    table.faces(previous.0)
                                } else {
                                    faces_at_coord(chunks, table, from, geometry)
                                };
                                let face = if dx == 0 { 4 } else { 0 } + usize::from(dx + dz > 0);
                                if (faces >> (face * 4)) & 15 != 15 {
                                    let to = (
                                        from.0.wrapping_add_signed(dx),
                                        from.1,
                                        from.2.wrapping_add_signed(dz),
                                    );
                                    queue.push_back(pack_light_queue_entry(to, level - 1));
                                }
                            }
                        }
                    }
                }
            }
        }
        while let Some(entry) = queue.pop_front() {
            let (at, level) = unpack_light_queue_entry(entry);
            let (cx, cz, x, y, z) = coord_parts(at);
            if chunks[cz][cx].is_some() || block_light_at(window, at) >= level {
                continue;
            }
            if window[cz][cx].is_none() {
                self.ensure(window, geometry, cx, cz);
            }
            window[cz][cx].as_mut().unwrap().block.set(x, y, z, level);
            if level > 1 {
                for delta in NEIGHBOURS {
                    if let Some(peer) = neighbour_coord(at, delta, geometry) {
                        queue.push_back(pack_light_queue_entry(peer, level - 1));
                    }
                }
            }
        }
    }
}
