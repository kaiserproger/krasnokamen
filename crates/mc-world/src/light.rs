//! Krasnokamen-computed chunk lighting. M4.c.
//!
//! Given a 3×3 chunk neighbourhood and a per-block-state light table
//! (`mc_data::block_light::BlockLightTable`), produces sky-light and
//! block-light values for every cell in the centre chunk's
//! 16×384×16 column. The output is per-cell 0..=15 nibble values
//! (one u8 per cell); the wire encoder (M4.d) packs them into the
//! 4-bit-per-cell vanilla layout.
//!
//! Algorithm:
//!
//! - **Block-light** — BFS over a window of neighbouring columns
//!   (including a one-cell air ring around compact groups), seeded
//!   from every cell whose block state has non-zero `emission`. Each
//!   BFS step decrements by `max(1, opacity[neighbour])`, with the
//!   value capped at the source's emission and clipped at 0.
//! - **Sky-light** — each column starts at 15. Scan down from the
//!   highest potentially obstructing section, clearing everything
//!   from the first blocked cell down. Queue the exposed edges of
//!   direct sky for BFS with the same `max(1, opacity)` cost rule.
//!
//! Both passes use a single shared cost rule, which is *not* a
//! line-by-line port of vanilla — Mojang's algorithm has
//! iteration-order quirks that produce occasional one-nibble drift
//! against engine output. M4.c pins values against itself; the
//! manual-gate (M4.g) verifies the visible result matches vanilla
//! closely enough that the test world renders fully lit.
//!
//! Out-of-window propagation (a glowstone 32 cells away in another
//! region) is intentionally truncated at the 3×3 boundary; for
//! M4's view-distance window of 10 the truncation only matters for
//! pathological setups (lava lakes one chunk over) and we accept
//! the slight darkening.

use std::collections::VecDeque;

#[cfg(target_endian = "little")]
use bytemuck::cast;
use mc_data::block_light::BlockLightTable;
use rustc_hash::FxHashMap;
#[cfg(target_endian = "little")]
use wide::{i16x8, u8x16, u16x8};

use crate::block::BlockStateId;
use crate::chunk::{
    Chunk, ChunkGeometry, ChunkPos, LIGHT_LAYER_BYTES, LightSection, MIN_Y, OVERWORLD_GEOMETRY,
    SECTION_COUNT, SectionLight, top_opaque_column,
};
use crate::section::{SECTION_DIM, SECTION_VOLUME};

/// World-height span in blocks (24 sections × 16 blocks).
pub const WORLD_HEIGHT: usize = SECTION_COUNT * SECTION_DIM;
/// Per-chunk cell count for one light channel.
pub const CHUNK_LIGHT_LEN: usize = SECTION_VOLUME * SECTION_COUNT;

const N_X: usize = SECTION_DIM * 3;
const N_Z: usize = SECTION_DIM * 3;
const N_VOL: usize = N_X * WORLD_HEIGHT * N_Z;
const ISOLATED_WIDTH: usize = SECTION_DIM + 2;
const PAIR_WIDTH: usize = SECTION_DIM * 2 + 2;
const TILE_WIDTH: usize = SECTION_DIM * 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightKernelBackend {
    Scalar,
    PortableSimd,
}

impl LightKernelBackend {
    fn configured() -> Self {
        match std::env::var("KRASNOKAMEN_SIMD_BACKEND").as_deref() {
            Ok("portable") => Self::PortableSimd,
            _ => Self::Scalar,
        }
    }
}

/// One computed light channel. Every section is known, including zero;
/// uniform sections allocate nothing and mixed sections use copy-on-write storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightLayer {
    sections: Vec<LightSection>,
}

impl LightLayer {
    #[must_use]
    pub fn zeroed() -> Self {
        Self::zeroed_for_sections(SECTION_COUNT)
    }

    fn zeroed_for_sections(section_count: usize) -> Self {
        Self {
            sections: vec![LightSection::uniform(0); section_count],
        }
    }

    #[must_use]
    pub fn filled(value: u8) -> Self {
        Self::filled_for_sections(value, SECTION_COUNT)
    }

    fn filled_for_sections(value: u8, section_count: usize) -> Self {
        assert!(value <= 15);
        let packed = value | (value << 4);
        Self {
            sections: vec![LightSection::uniform(packed); section_count],
        }
    }

    #[inline]
    #[must_use]
    pub fn get(&self, x: usize, local_y: usize, z: usize) -> u8 {
        debug_assert!(x < SECTION_DIM);
        debug_assert!(local_y < self.sections.len() * SECTION_DIM);
        debug_assert!(z < SECTION_DIM);
        let section_idx = local_y / SECTION_DIM;
        self.sections[section_idx].get(section_cell_idx(x, local_y % SECTION_DIM, z))
    }

    pub fn set(&mut self, x: usize, local_y: usize, z: usize, value: u8) {
        debug_assert!(x < SECTION_DIM);
        debug_assert!(local_y < self.sections.len() * SECTION_DIM);
        debug_assert!(z < SECTION_DIM);
        debug_assert!(value <= 15);
        let section_idx = local_y / SECTION_DIM;
        self.sections[section_idx].set(section_cell_idx(x, local_y % SECTION_DIM, z), value);
    }

    #[must_use]
    pub fn section(&self, section_idx: usize) -> Option<&LightSection> {
        self.sections.get(section_idx)
    }

    pub(crate) fn section_count(&self) -> usize {
        self.sections.len()
    }

    fn set_section(&mut self, section_idx: usize, layer: &LightSection) {
        self.sections[section_idx] = layer.clone();
    }
}

/// One chunk's worth of computed light.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkLight {
    pub sky: LightLayer,
    pub block: LightLayer,
    min_y: i32,
}

impl ChunkLight {
    /// Fresh light, all zero. Useful for direct unit-testing without
    /// invoking the engine.
    #[must_use]
    pub fn zeroed() -> Self {
        Self::zeroed_for_sections(SECTION_COUNT)
    }

    fn zeroed_for_sections(section_count: usize) -> Self {
        Self {
            sky: LightLayer::zeroed_for_sections(section_count),
            block: LightLayer::zeroed_for_sections(section_count),
            min_y: MIN_Y,
        }
    }

    fn zeroed_for_geometry(geometry: ChunkGeometry) -> Self {
        Self {
            sky: LightLayer::zeroed_for_sections(geometry.section_count()),
            block: LightLayer::zeroed_for_sections(geometry.section_count()),
            min_y: geometry.min_y(),
        }
    }

    #[must_use]
    pub fn filled(sky: u8, block: u8) -> Self {
        Self::filled_for_geometry(sky, block, OVERWORLD_GEOMETRY)
    }

    /// Fill both channels for the owning dimension's vertical geometry.
    #[must_use]
    pub fn filled_for_geometry(sky: u8, block: u8, geometry: ChunkGeometry) -> Self {
        Self {
            sky: LightLayer::filled_for_sections(sky, geometry.section_count()),
            block: LightLayer::filled_for_sections(block, geometry.section_count()),
            min_y: geometry.min_y(),
        }
    }

    /// Rebuild baked light with the legacy Overworld Y origin.
    /// Use [`Self::from_chunk`] whenever the owning chunk is available.
    #[must_use]
    pub fn from_section_lights(section_lights: &[SectionLight]) -> Option<Self> {
        Self::from_section_lights_into(
            section_lights,
            Self::zeroed_for_sections(section_lights.len()),
            true,
        )
    }

    /// Rebuild baked light using the owning chunk's geometry.
    #[must_use]
    pub fn from_chunk(chunk: &Chunk) -> Option<Self> {
        if chunk.section_lights.len() != chunk.geometry().section_count() {
            return None;
        }
        Self::from_section_lights_into(
            &chunk.section_lights,
            Self::zeroed_for_geometry(chunk.geometry()),
            chunk.has_skylight,
        )
    }

    fn from_section_lights_into(
        section_lights: &[SectionLight],
        mut out: Self,
        has_skylight: bool,
    ) -> Option<Self> {
        let mut any = false;
        for (section_idx, section) in section_lights.iter().enumerate() {
            // Complete arrays from older worlds can contain sky beneath a
            // Nether ceiling. Preserve their block channel, never their sky.
            if has_skylight && let Some(sky) = &section.sky {
                out.sky.set_section(section_idx, sky);
                any = true;
            }
            if let Some(block) = &section.block {
                out.block.set_section(section_idx, block);
                any = true;
            }
        }
        any.then_some(out)
    }

    pub(crate) fn write_section_lights(&self, section_lights: &mut [SectionLight]) -> bool {
        let mut changed = false;
        for (section_idx, section) in section_lights.iter_mut().enumerate() {
            let sky = self.sky.section(section_idx);
            if section.sky.as_ref() != sky {
                section.sky = sky.cloned();
                changed = true;
            }
            let block = self.block.section(section_idx);
            if section.block.as_ref() != block {
                section.block = block.cloned();
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn section_count(&self) -> usize {
        debug_assert_eq!(self.sky.section_count(), self.block.section_count());
        self.sky.section_count()
    }

    #[must_use]
    pub fn sky_at(&self, x: u8, y: i32, z: u8) -> u8 {
        let local_y = (y - self.min_y) as usize;
        self.sky.get(x as usize, local_y, z as usize)
    }

    #[must_use]
    pub fn block_at(&self, x: u8, y: i32, z: u8) -> u8 {
        let local_y = (y - self.min_y) as usize;
        self.block.get(x as usize, local_y, z as usize)
    }

    pub fn set_sky_local(&mut self, x: usize, local_y: usize, z: usize, value: u8) {
        self.sky.set(x, local_y, z, value);
    }

    pub fn set_block_local(&mut self, x: usize, local_y: usize, z: usize, value: u8) {
        self.block.set(x, local_y, z, value);
    }
}

fn section_cell_idx(x: usize, section_y: usize, z: usize) -> usize {
    section_y * (SECTION_DIM * SECTION_DIM) + z * SECTION_DIM + x
}

/// Reusable working buffers for [`compute_chunk_light_in`]. Keep one
/// per producer to reuse all three grids, palette and propagation queues.
pub struct LightWorkspace {
    sky: Vec<u8>,
    block: Vec<u8>,
    opacity: Vec<u8>,
    palette: Vec<LightMaterial>,
    queue: VecDeque<u32>,
    emitters: Vec<u32>,
    kernel_backend: LightKernelBackend,
    // Previous section byte stride and all sections with positive block light.
    block_dirty: Option<(usize, u32)>,
    block_end: usize,
    material_overlap: usize,
}

impl LightWorkspace {
    #[must_use]
    pub fn new() -> Self {
        Self::with_backend(LightKernelBackend::configured())
    }

    #[must_use]
    pub fn with_backend(kernel_backend: LightKernelBackend) -> Self {
        Self {
            sky: Vec::new(),
            block: Vec::new(),
            opacity: Vec::new(),
            palette: Vec::new(),
            queue: VecDeque::new(),
            emitters: Vec::new(),
            kernel_backend,
            block_dirty: None,
            block_end: 0,
            material_overlap: 0,
        }
    }

    /// Retained scratch heap storage, including queue spare capacity.
    #[must_use]
    pub fn allocated_bytes(&self) -> usize {
        self.sky.capacity()
            + self.block.capacity()
            + self.opacity.capacity()
            + self.palette.capacity() * size_of::<LightMaterial>()
            + self.queue.capacity() * size_of::<u32>()
            + self.emitters.capacity() * size_of::<u32>()
    }

    fn reset_grids(&mut self, volume: usize) {
        // Use the old width before reinterpreting the storage. Every previous
        // positive cell belongs to a source or a wave write, including level 1.
        if let Some((stride, mut dirty)) = self.block_dirty.take() {
            while dirty != 0 {
                let first = dirty.trailing_zeros();
                let end = first + (dirty >> first).trailing_ones();
                self.block[first as usize * stride..end as usize * stride].fill(0);
                dirty &= u32::MAX << end;
            }
        } else {
            // No completed solve certifies any retained bytes.
            self.block.clear();
        }
        self.block_end = 0;
        self.emitters.clear();
        self.queue.clear();
        self.material_overlap = volume.min(self.opacity.len());
        self.opacity.reserve_exact(volume - self.material_overlap);
        self.opacity.resize(volume, 0);
    }

    // Real sections overwrite their rows. Clear the complement, including
    // the compact rim, missing chunks and the extra section above material.
    // The previous volume can end partway through a row of the new width.
    fn clear_virtual<const W: usize>(&mut self, window: &LightWindow<'_>, sections: usize) {
        let used = grid_volume::<W>(sections * SECTION_DIM).min(self.material_overlap);
        let (body, cap) = self.opacity[..self.material_overlap].split_at_mut(used);
        cap.fill(0);
        if body.is_empty() {
            return;
        }
        let mut gap = |start: usize, end: usize| {
            if start != end {
                for plane in body.chunks_mut(W * W) {
                    if start >= plane.len() {
                        break;
                    }
                    let stop = end.min(plane.len());
                    plane[start..stop].fill(0);
                }
            }
        };
        let offset = grid_offset(W);
        let mut cursor = 0;
        for z in 0..W {
            for (cx, slot) in window[(z + offset) / SECTION_DIM].iter().enumerate() {
                if slot.is_some() {
                    let start = z * W + cx * SECTION_DIM - offset;
                    gap(cursor, start);
                    cursor = start + SECTION_DIM;
                }
            }
        }
        gap(cursor, W * W);
    }

    // Each hop costs at least one. Even a level-15 source in the last cell
    // of a section cannot reach beyond the next section with positive light.
    fn cover_emitter<const W: usize>(&mut self, base_y: usize) {
        let end = grid_volume::<W>(base_y + 2 * SECTION_DIM).min(self.opacity.len());
        self.block_end = self.block_end.max(end);
        if self.block.len() < end {
            if self.block.capacity() < end {
                self.block
                    .reserve_exact(self.opacity.len() - self.block.len());
            }
            self.block.resize(end, 0);
        }
    }
}

impl Default for LightWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

/// Cache of computed [`ChunkLight`] keyed by [`ChunkPos`], maintained by the
/// lighting owner and updated by [`apply_block_change_to_light`] on edits.
///
/// Uniform sections have no payload allocation; mixed sections share their
/// packed storage with baked chunk snapshots until a light write forks them.
/// Positions are internal integer keys, so the measured tick hot path uses
/// the workspace's non-cryptographic map rather than SipHash.
#[derive(Debug, Default, Clone)]
pub struct LightCache {
    chunks: FxHashMap<ChunkPos, ChunkLight>,
}

impl LightCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            chunks: FxHashMap::default(),
        }
    }

    pub fn insert(&mut self, pos: ChunkPos, light: ChunkLight) {
        self.chunks.insert(pos, light);
    }

    #[must_use]
    pub fn get(&self, pos: ChunkPos) -> Option<&ChunkLight> {
        self.chunks.get(&pos)
    }

    #[must_use]
    pub fn contains(&self, pos: ChunkPos) -> bool {
        self.chunks.contains_key(&pos)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn remove(&mut self, pos: ChunkPos) -> Option<ChunkLight> {
        self.chunks.remove(&pos)
    }
}

const NEIGHBOURS: [(i32, i32, i32); 6] = [
    (-1, 0, 0),
    (1, 0, 0),
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
];

/// Apply a single block change to the light cache, updating both
/// sky and block light incrementally. Returns the chunk positions
/// whose stored light arrays were modified — the caller emits one
/// `ClientboundLightUpdate` per returned position.
///
/// The bounded-radius design: light propagates at most 15 cells
/// from any source, so all light changes from a single edit are
/// confined to the 3×3 chunks around `centre_pos`. We pull those
/// nine `ChunkLight` slots out of the cache, mutate them in place
/// via removal + addition BFS, and put them back.
///
/// `chunks` is the post-edit 3×3 chunk neighbourhood with the edit
/// chunk at `[1][1]`; off-centre slots may be `None` (treated as
/// air). Light arrays are only modified for chunks whose slot is
/// present in the cache *and* whose chunk is present in `chunks`.
/// Absent chunks supply open sky without receiving any writes.
///
/// Returns an empty list when the change has no possible light
/// effect (same opacity, emission, and sky propagation in both
/// states), which short-circuits the whole flow for like-for-like
/// substitutions.
#[allow(clippy::too_many_arguments)]
pub fn apply_block_change_to_light(
    cache: &mut LightCache,
    chunks: &[[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    centre_pos: ChunkPos,
    local_x: u8,
    world_y: i32,
    local_z: u8,
    prev_state: BlockStateId,
    new_state: BlockStateId,
) -> Vec<ChunkPos> {
    debug_assert!(local_x < SECTION_DIM as u8);
    debug_assert!(local_z < SECTION_DIM as u8);
    let geometry = shared_neighbourhood_geometry(chunks);
    debug_assert!((geometry.min_y()..geometry.max_y()).contains(&world_y));

    let prev_emit = table.emission(prev_state.0).unwrap_or(0);
    let new_emit = table.emission(new_state.0).unwrap_or(0);
    let prev_op = table.opacity(prev_state.0).unwrap_or(0);
    let new_op = table.opacity(new_state.0).unwrap_or(0);
    let prev_sky_pass = table.propagates_sky(prev_state.0).unwrap_or(true);
    let new_sky_pass = table.propagates_sky(new_state.0).unwrap_or(true);

    let shape_changed = table.faces(prev_state.0) != table.faces(new_state.0);
    if prev_emit == new_emit && prev_op == new_op && prev_sky_pass == new_sky_pass && !shape_changed
    {
        return Vec::new();
    }

    let mut window: [[Option<ChunkLight>; 3]; 3] = std::array::from_fn(|dz| {
        std::array::from_fn(|dx| {
            let pos = ChunkPos {
                x: centre_pos.x + (dx as i32 - 1),
                z: centre_pos.z + (dz as i32 - 1),
            };
            cache.chunks.remove(&pos)
        })
    });
    let mut changed = [[false; 3]; 3];

    let world_x = centre_pos.x * SECTION_DIM as i32 + local_x as i32;
    let world_z = centre_pos.z * SECTION_DIM as i32 + local_z as i32;
    let Some(edit_coord) = world_to_window(centre_pos, geometry, world_x, world_y, world_z) else {
        return Vec::new();
    };

    incremental_block_light(
        &mut window,
        &mut changed,
        chunks,
        table,
        edit_coord,
        prev_state,
        new_emit,
        shape_changed,
        geometry,
    );

    if chunks[1][1].unwrap().has_skylight
        && (prev_op != new_op || prev_sky_pass != new_sky_pass || shape_changed)
    {
        let reseed_column = shape_changed
            || highest_opaque_changed(
                chunks,
                table,
                edit_coord,
                world_y,
                prev_sky_pass,
                new_sky_pass,
            );
        incremental_sky_light(
            &mut window,
            &mut changed,
            chunks,
            table,
            centre_pos,
            world_x,
            world_y,
            world_z,
            new_sky_pass,
            shape_changed,
            reseed_column,
            geometry,
        );
    }

    let mut touched = Vec::new();
    for dz in 0..3 {
        for dx in 0..3 {
            if let Some(light) = window[dz][dx].take() {
                let pos = ChunkPos {
                    x: centre_pos.x + (dx as i32 - 1),
                    z: centre_pos.z + (dz as i32 - 1),
                };
                if changed[dz][dx] {
                    touched.push(pos);
                }
                cache.chunks.insert(pos, light);
            }
        }
    }
    touched
}

/// Window-local coordinate inside the 48×height×48 incremental relight
/// volume: `(gx, ly, gz)` where gx/gz include the 3×3 chunk offset.
type WCoord = (usize, usize, usize);

#[inline]
fn world_to_window(
    centre_pos: ChunkPos,
    geometry: ChunkGeometry,
    wx: i32,
    wy: i32,
    wz: i32,
) -> Option<WCoord> {
    if !(geometry.min_y()..geometry.max_y()).contains(&wy) {
        return None;
    }
    let cx = wx.div_euclid(SECTION_DIM as i32);
    let cz = wz.div_euclid(SECTION_DIM as i32);
    let dx = cx - centre_pos.x;
    let dz = cz - centre_pos.z;
    if !(-1..=1).contains(&dx) || !(-1..=1).contains(&dz) {
        return None;
    }
    let lx = wx.rem_euclid(SECTION_DIM as i32) as usize;
    let lz = wz.rem_euclid(SECTION_DIM as i32) as usize;
    let ly = (wy - geometry.min_y()) as usize;
    let gx = (dx + 1) as usize * SECTION_DIM + lx;
    let gz = (dz + 1) as usize * SECTION_DIM + lz;
    Some((gx, ly, gz))
}

#[inline]
fn pack_light_queue_entry(coord: WCoord, level: u8) -> u64 {
    let (gx, ly, gz) = coord;
    debug_assert!(gx < N_X);
    debug_assert!(ly <= 0x01ff);
    debug_assert!(gz < N_Z);
    debug_assert!(level <= 15);

    (gx as u64) | ((gz as u64) << 6) | ((ly as u64) << 12) | ((level as u64) << 21)
}

#[inline]
fn unpack_light_queue_entry(packed: u64) -> (WCoord, u8) {
    let gx = (packed & 0x3f) as usize;
    let gz = ((packed >> 6) & 0x3f) as usize;
    let ly = ((packed >> 12) & 0x01ff) as usize;
    let level = ((packed >> 21) & 0x0f) as u8;
    ((gx, ly, gz), level)
}

#[inline]
fn neighbour_coord(
    coord: WCoord,
    delta: (i32, i32, i32),
    geometry: ChunkGeometry,
) -> Option<WCoord> {
    let (gx, ly, gz) = coord;
    let nx = gx as i32 + delta.0;
    let ny = ly as i32 + delta.1;
    let nz = gz as i32 + delta.2;
    if nx < 0 || nx >= N_X as i32 || ny < 0 || ny >= geometry.height() || nz < 0 || nz >= N_Z as i32
    {
        return None;
    }
    Some((nx as usize, ny as usize, nz as usize))
}

#[inline]
fn coord_parts(coord: WCoord) -> (usize, usize, usize, usize, usize) {
    let (gx, ly, gz) = coord;
    let dx = gx / SECTION_DIM;
    let dz = gz / SECTION_DIM;
    let lx = gx % SECTION_DIM;
    let lz = gz % SECTION_DIM;
    (dx, dz, lx, ly, lz)
}

#[inline]
fn window_slot_is_some(window: &[[Option<ChunkLight>; 3]; 3], coord: WCoord) -> bool {
    let (dx, dz, _, _, _) = coord_parts(coord);
    window[dz][dx].is_some()
}

fn faces_at_coord<const N: usize>(
    chunks: &[[Option<&Chunk>; N]; N],
    table: &BlockLightTable,
    coord: WCoord,
    geometry: ChunkGeometry,
) -> u32 {
    let (cx, cz, lx, ly, lz) = coord_parts(coord);
    chunks[cz][cx]
        .and_then(|chunk| chunk.get_block(lx as u8, geometry.min_y() + ly as i32, lz as u8))
        .map_or(0, |state| table.faces(state.0))
}

fn face_blocked<const N: usize>(
    chunks: &[[Option<&Chunk>; N]; N],
    table: &BlockLightTable,
    from: WCoord,
    to: WCoord,
    geometry: ChunkGeometry,
) -> bool {
    let (axis, positive) = if from.0 != to.0 {
        (0, to.0 > from.0)
    } else if from.1 != to.1 {
        (1, to.1 > from.1)
    } else {
        (2, to.2 > from.2)
    };
    let side = axis * 2 + usize::from(positive);
    let a = faces_at_coord(chunks, table, from, geometry);
    let b = faces_at_coord(chunks, table, to, geometry);
    ((a >> (side * 4)) | (b >> ((side ^ 1) * 4))) & 15 == 15
}

#[inline]
fn opacity_at_coord(
    chunks: &[[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    coord: WCoord,
    geometry: ChunkGeometry,
) -> u8 {
    let (dx, dz, lx, ly, lz) = coord_parts(coord);
    let Some(chunk) = chunks[dz][dx] else {
        return 0;
    };
    let state = chunk
        .get_block(lx as u8, geometry.min_y() + ly as i32, lz as u8)
        .unwrap_or(BlockStateId(0));
    table.opacity(state.0).unwrap_or(0)
}

#[inline]
fn propagates_sky_at_coord(
    chunks: &[[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    coord: WCoord,
    geometry: ChunkGeometry,
) -> bool {
    let (dx, dz, lx, ly, lz) = coord_parts(coord);
    let Some(chunk) = chunks[dz][dx] else {
        return true;
    };
    let state = chunk
        .get_block(lx as u8, geometry.min_y() + ly as i32, lz as u8)
        .unwrap_or(BlockStateId(0));
    table.propagates_sky(state.0).unwrap_or(true)
}

#[inline]
fn block_light_at(window: &[[Option<ChunkLight>; 3]; 3], coord: WCoord) -> u8 {
    let (dx, dz, lx, ly, lz) = coord_parts(coord);
    window[dz][dx]
        .as_ref()
        .map(|c| c.block.get(lx, ly, lz))
        .unwrap_or(0)
}

#[inline]
fn sky_light_at(window: &[[Option<ChunkLight>; 3]; 3], coord: WCoord) -> u8 {
    let (dx, dz, lx, ly, lz) = coord_parts(coord);
    window[dz][dx]
        .as_ref()
        .map(|c| c.sky.get(lx, ly, lz))
        .unwrap_or(0)
}

#[inline]
fn set_block_light(
    window: &mut [[Option<ChunkLight>; 3]; 3],
    changed: &mut [[bool; 3]; 3],
    coord: WCoord,
    v: u8,
) {
    let (dx, dz, lx, ly, lz) = coord_parts(coord);
    if let Some(c) = window[dz][dx].as_mut()
        && c.block.get(lx, ly, lz) != v
    {
        c.block.set(lx, ly, lz, v);
        changed[dz][dx] = true;
    }
}

#[inline]
fn set_sky_light(
    window: &mut [[Option<ChunkLight>; 3]; 3],
    changed: &mut [[bool; 3]; 3],
    coord: WCoord,
    v: u8,
) {
    let (dx, dz, lx, ly, lz) = coord_parts(coord);
    if let Some(c) = window[dz][dx].as_mut()
        && c.sky.get(lx, ly, lz) != v
    {
        c.sky.set(lx, ly, lz, v);
        changed[dz][dx] = true;
    }
}

fn highest_opaque_changed(
    chunks: &[[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    edit_coord: WCoord,
    world_y: i32,
    prev_sky_pass: bool,
    new_sky_pass: bool,
) -> bool {
    if prev_sky_pass == new_sky_pass {
        return false;
    }

    let (dx, dz, lx, _ly, lz) = coord_parts(edit_coord);
    let post_top = chunks[dz][dx].and_then(|chunk| {
        heightmap_value_to_world_y_for_geometry(
            chunk.geometry(),
            top_opaque_column(chunk, lx as u8, lz as u8, table),
        )
    });

    match (!prev_sky_pass, !new_sky_pass) {
        (false, true) => post_top == Some(world_y),
        (true, false) => match post_top {
            Some(top) => top < world_y,
            None => true,
        },
        _ => false,
    }
}

#[path = "light_virtual.rs"]
mod virtual_air;

/// Removal+addition BFS for block-light around a single edit cell.
#[allow(clippy::too_many_arguments)]
fn incremental_block_light(
    window: &mut [[Option<ChunkLight>; 3]; 3],
    changed: &mut [[bool; 3]; 3],
    chunks: &[[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    edit_coord: WCoord,
    prev_state: BlockStateId,
    new_emit: u8,
    shape_changed: bool,
    geometry: ChunkGeometry,
) {
    if !window_slot_is_some(window, edit_coord) {
        return;
    }

    let mut removal: VecDeque<u64> = VecDeque::new();
    let mut relight: VecDeque<u64> = VecDeque::new();

    let old_self = block_light_at(window, edit_coord);
    let mut air = virtual_air::Bridge::default();
    let invalidate = old_self > new_emit || (shape_changed && old_self > 1);
    if invalidate || new_emit < 14 {
        air.restore(
            window,
            chunks,
            table,
            geometry,
            edit_coord,
            prev_state,
            if invalidate { usize::from(old_self) } else { 1 },
        );
    }
    set_block_light(window, changed, edit_coord, new_emit);
    if invalidate {
        removal.push_back(pack_light_queue_entry(edit_coord, old_self));
    }
    if new_emit > 0 {
        relight.push_back(pack_light_queue_entry(edit_coord, new_emit));
    }
    // Edit-cell neighbours are always candidate relight seeds: light
    // propagating *through* the edit cell may now be wrong if opacity
    // changed.
    for delta in NEIGHBOURS {
        if let Some(coord) = neighbour_coord(edit_coord, delta, geometry) {
            relight.push_back(pack_light_queue_entry(coord, 0));
        }
    }

    while let Some(packed) = removal.pop_front() {
        let (coord, prev_val) = unpack_light_queue_entry(packed);
        for delta in NEIGHBOURS {
            let Some(ncoord) = neighbour_coord(coord, delta, geometry) else {
                continue;
            };
            if !window_slot_is_some(window, ncoord) {
                continue;
            }
            let n_val = block_light_at(window, ncoord);
            if n_val == 0 {
                continue;
            }
            // The edited cell is already at its new intrinsic emission.
            if ncoord == edit_coord {
                relight.push_back(pack_light_queue_entry(ncoord, n_val));
                continue;
            }
            let n_op = opacity_at_coord(chunks, table, ncoord, geometry);
            let cost = n_op.max(1);
            if n_val == prev_val.saturating_sub(cost) {
                let (dx, dz, x, y, z) = coord_parts(ncoord);
                let emission = chunks[dz][dx]
                    .and_then(|c| c.get_block(x as u8, geometry.min_y() + y as i32, z as u8))
                    .and_then(|state| table.emission(state.0))
                    .unwrap_or(0);
                if emission < n_val {
                    set_block_light(window, changed, ncoord, emission);
                    removal.push_back(pack_light_queue_entry(ncoord, n_val));
                }
                if emission != 0 {
                    relight.push_back(pack_light_queue_entry(ncoord, emission));
                }
            } else {
                relight.push_back(pack_light_queue_entry(ncoord, n_val));
            }
        }
    }

    while let Some(packed) = relight.pop_front() {
        let (coord, _queued_level) = unpack_light_queue_entry(packed);
        if !window_slot_is_some(window, coord) {
            continue;
        }
        let cur = block_light_at(window, coord);
        if cur <= 1 {
            continue;
        }
        let best_propagated = cur - 1;
        for delta in NEIGHBOURS {
            let Some(ncoord) = neighbour_coord(coord, delta, geometry) else {
                continue;
            };
            if !window_slot_is_some(window, ncoord) {
                let (cx, cz, ..) = coord_parts(ncoord);
                if chunks[cz][cx].is_some() {
                    continue;
                }
                air.ensure(window, geometry, cx, cz);
            }
            // M9.f early-skip: skip the opacity lookup if the neighbour
            // is already at the best possible level we could push.
            if block_light_at(window, ncoord) >= best_propagated {
                continue;
            }
            if face_blocked(chunks, table, coord, ncoord, geometry) {
                continue;
            }
            let n_op = opacity_at_coord(chunks, table, ncoord, geometry);
            let cost = n_op.max(1);
            let propagated = cur.saturating_sub(cost);
            if propagated > block_light_at(window, ncoord) {
                set_block_light(window, changed, ncoord, propagated);
                relight.push_back(pack_light_queue_entry(ncoord, propagated));
            }
        }
    }
    air.discard(window);
}

/// Removal+addition BFS for sky-light, with column re-seed when the
/// edit cell's `propagates_sky` flag changed.
///
/// Sky-light's "source" is the top of every open column. When
/// `propagates_sky` flips at the edit cell, columns above and below
/// may need their direct-15 status recomputed within the affected
/// 31×31 footprint. We do this re-seeding implicitly via the
/// removal/addition BFS plus a column walk anchored at the edit
/// cell.
#[allow(clippy::too_many_arguments)]
fn incremental_sky_light(
    window: &mut [[Option<ChunkLight>; 3]; 3],
    changed: &mut [[bool; 3]; 3],
    chunks: &[[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    centre_pos: ChunkPos,
    world_x: i32,
    world_y: i32,
    world_z: i32,
    new_sky_pass: bool,
    shape_changed: bool,
    reseed_column: bool,
    geometry: ChunkGeometry,
) {
    let edit_coord = match world_to_window(centre_pos, geometry, world_x, world_y, world_z) {
        Some(c) => c,
        None => return,
    };
    if !window_slot_is_some(window, edit_coord) {
        return;
    }

    let mut removal: VecDeque<u64> = VecDeque::new();
    let mut relight: VecDeque<u64> = VecDeque::new();

    // What's the new "ceiling" sky value at the edit cell?
    // = 15 if propagates_sky now AND every cell directly above
    //   propagates sky too; else 0 (BFS will re-propagate from
    //   neighbours).
    let new_self = if new_sky_pass {
        let mut all_open = true;
        let (gx, edit_ly, gz) = edit_coord;
        for ly in edit_ly..geometry.height() as usize {
            let coord = (gx, ly, gz);
            if !propagates_sky_at_coord(chunks, table, coord, geometry)
                || face_blocked(chunks, table, (gx, ly + 1, gz), coord, geometry)
            {
                all_open = false;
                break;
            }
        }
        if all_open { 15 } else { 0 }
    } else {
        0
    };

    let old_self = sky_light_at(window, edit_coord);
    set_sky_light(window, changed, edit_coord, new_self);
    // Closing a face may cut off a neighbour without dimming this source.
    if old_self > new_self || (shape_changed && old_self > 1) {
        removal.push_back(pack_light_queue_entry(edit_coord, old_self));
    }
    if new_self > 0 {
        relight.push_back(pack_light_queue_entry(edit_coord, new_self));
    }

    // Column propagation: if propagates_sky flipped at the edit cell,
    // cells *below* may need their 15-status recomputed (they were
    // direct-sky if and only if every cell from the geometry ceiling down to them
    // propagates sky). Walk down from the edit cell, updating each
    // cell's sky to 15 if the column is now open, or to 0 if it just
    // closed; queue removal/relight accordingly. Stop at the first
    // opaque cell or once we hit any cell whose new value matches its
    // old.
    if reseed_column {
        let mut column_open_above_self = new_self == 15;
        let (gx, edit_ly, gz) = edit_coord;
        for ly in (0..edit_ly).rev() {
            let coord = (gx, ly, gz);
            if !window_slot_is_some(window, coord) {
                break;
            }
            let cell_passes = propagates_sky_at_coord(chunks, table, coord, geometry);
            if !cell_passes {
                break;
            }
            column_open_above_self &=
                !face_blocked(chunks, table, (gx, ly + 1, gz), coord, geometry);
            let new_val = if column_open_above_self {
                // Walking down through an open column: sky stays at 15.
                15
            } else {
                // Edit cell now blocks (or column was already blocked):
                // direct-sky path is gone. Drop to 0; relight BFS will
                // refill from neighbours where applicable.
                0
            };
            let old = sky_light_at(window, coord);
            if old == new_val {
                break;
            }
            set_sky_light(window, changed, coord, new_val);
            if old > new_val {
                removal.push_back(pack_light_queue_entry(coord, old));
            }
            if new_val > 0 {
                relight.push_back(pack_light_queue_entry(coord, new_val));
            }
        }
    }

    // Edit-cell neighbours always candidate seeds — sky pushed
    // through the edit cell may now be wrong.
    for delta in NEIGHBOURS {
        if let Some(coord) = neighbour_coord(edit_coord, delta, geometry) {
            relight.push_back(pack_light_queue_entry(coord, 0));
        }
    }

    while let Some(packed) = removal.pop_front() {
        let (coord, prev_val) = unpack_light_queue_entry(packed);
        for delta in NEIGHBOURS {
            let Some(ncoord) = neighbour_coord(coord, delta, geometry) else {
                continue;
            };
            if !window_slot_is_some(window, ncoord) {
                // A cleared cell at a missing seam can still be lit from
                // outside, even several steps away from the original edit.
                relight.push_back(pack_light_queue_entry(ncoord, 0));
                continue;
            }
            let n_val = sky_light_at(window, ncoord);
            if n_val == 0 {
                continue;
            }
            let n_op = opacity_at_coord(chunks, table, ncoord, geometry);
            let cost = n_op.max(1);
            // Sky vertical-down cost is 0 when the source was at 15
            // and the neighbour passes sky — that's the "direct sky
            // column" case. The current `bfs` cost rule already
            // models this with cost = max(1, opacity); the column
            // re-seed above is what handles the 15-passes-through
            // case explicitly. So removal here uses the same cost.
            if n_val == prev_val.saturating_sub(cost) {
                set_sky_light(window, changed, ncoord, 0);
                removal.push_back(pack_light_queue_entry(ncoord, n_val));
            } else {
                relight.push_back(pack_light_queue_entry(ncoord, n_val));
            }
        }
    }

    while let Some(packed) = relight.pop_front() {
        let (coord, _queued_level) = unpack_light_queue_entry(packed);
        let (cx, cz, x, y, z) = coord_parts(coord);
        let cur = match &window[cz][cx] {
            Some(light) => light.sky.get(x, y, z),
            // As in the full solve, an absent column is air open to
            // the sky. A resident without a cache entry is not air.
            None if chunks[cz][cx].is_none() => 15,
            None => continue,
        };
        if cur <= 1 {
            continue;
        }
        let best_propagated = cur - 1;
        for delta in NEIGHBOURS {
            let Some(ncoord) = neighbour_coord(coord, delta, geometry) else {
                continue;
            };
            if !window_slot_is_some(window, ncoord) {
                continue;
            }
            if sky_light_at(window, ncoord) >= best_propagated {
                continue;
            }
            if face_blocked(chunks, table, coord, ncoord, geometry) {
                continue;
            }
            let n_op = opacity_at_coord(chunks, table, ncoord, geometry);
            let cost = n_op.max(1);
            let propagated = cur.saturating_sub(cost);
            if propagated > sky_light_at(window, ncoord) {
                set_sky_light(window, changed, ncoord, propagated);
                relight.push_back(pack_light_queue_entry(ncoord, propagated));
            }
        }
    }
}

/// Compute sky and block light for the centre chunk of a 3×3
/// neighbourhood. The centre is `neighbourhood[1][1]` (must be
/// `Some`); off-centre slots may be `None`, in which case the engine
/// treats that neighbour as a column of air (opacity 0,
/// propagates_sky true, emission 0).
///
/// Convenience wrapper around [`compute_chunk_light_in`] that
/// allocates a fresh [`LightWorkspace`] for one call. Hot paths
/// that compute many chunks should manage the workspace explicitly.
pub fn compute_chunk_light(
    neighbourhood: [[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
) -> ChunkLight {
    let mut ws = LightWorkspace::new();
    compute_chunk_light_in(&mut ws, neighbourhood, table)
}

/// Like [`compute_chunk_light`] but reuses caller-owned buffers.
pub fn compute_chunk_light_in(
    ws: &mut LightWorkspace,
    neighbourhood: [[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
) -> ChunkLight {
    assert!(
        neighbourhood[1][1].is_some(),
        "centre chunk must be present",
    );
    let geometry = shared_neighbourhood_geometry(&neighbourhood);
    direct_light(&neighbourhood, table, geometry, &mut [[None; 4]; 4], [0, 0])
        .unwrap_or_else(|| compute_chunk_light_slow_in(ws, neighbourhood, table, geometry))
}

fn direct_light(
    neighbourhood: &[[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    geometry: ChunkGeometry,
    columnar: &mut [[Option<Columnar>; 4]; 4],
    [x, z]: [usize; 2],
) -> Option<ChunkLight> {
    if is_all_air_neighbourhood(neighbourhood) {
        let sky = if neighbourhood[1][1].unwrap().has_skylight {
            15
        } else {
            0
        };
        return Some(ChunkLight::filled_for_geometry(sky, 0, geometry));
    }
    // Reuse each chunk's proof across overlapping neighbourhoods, never
    // the answer for a whole neighbourhood.
    for (dz, row) in neighbourhood.iter().enumerate() {
        for (dx, chunk) in row.iter().enumerate() {
            if let Some(chunk) = chunk
                && matches!(
                    columnar[z + dz][x + dx].get_or_insert_with(|| certify_columnar(chunk, table)),
                    Columnar::NeedsGrid
                )
            {
                return None;
            }
        }
    }
    let Columnar::Direct { open, mixed } = columnar[z + 1][x + 1]? else {
        return None;
    };
    let centre = neighbourhood[1][1].unwrap();
    let mut out = ChunkLight::zeroed_for_geometry(geometry);
    if centre.has_skylight {
        for (i, layer) in out.sky.sections.iter_mut().enumerate() {
            if open & (1 << i) != 0 {
                *layer = LightSection::uniform(0xff);
            } else if mixed & (1 << i) != 0 {
                // A certified mixed layer has both materials in its palette.
                // Storage and light use the same Y/Z/X cell order.
                let section = &centre.sections[i];
                let palette = section.palette().unwrap();
                let indices = section.indices().unwrap();
                for cell in 0..SECTION_VOLUME {
                    let state = palette[indices.get(cell) as usize];
                    if table.propagates_sky(state.0).unwrap_or(true) {
                        layer.set(cell, 15);
                    }
                }
            }
        }
    }
    Some(out)
}

fn shared_neighbourhood_geometry(neighbourhood: &[[Option<&Chunk>; 3]; 3]) -> ChunkGeometry {
    let centre = neighbourhood[1][1].expect("centre chunk must be present");
    let geometry = centre.geometry();
    for chunk in neighbourhood.iter().flatten().flatten() {
        assert_eq!(
            chunk.geometry(),
            geometry,
            "lighting neighbourhood chunks must share geometry",
        );
        assert_eq!(
            chunk.has_skylight, centre.has_skylight,
            "lighting neighbourhood chunks must share skylight policy"
        );
    }
    geometry
}

fn compute_chunk_light_slow_in(
    ws: &mut LightWorkspace,
    neighbourhood: [[Option<&Chunk>; 3]; 3],
    table: &BlockLightTable,
    geometry: ChunkGeometry,
) -> ChunkLight {
    let mut tile = [[None; 4]; 4];
    for (row, source) in tile.iter_mut().zip(neighbourhood) {
        row[..3].copy_from_slice(&source);
    }
    let mut outputs = [const { None }; 4];
    solve_window(ws, tile, table, geometry, 1, &mut outputs);
    outputs[0].take().unwrap()
}

type LightWindow<'a> = [[Option<&'a Chunk>; 4]; 4];

/// Solve the selected inner 2×2 (row-major) against their shared one-chunk
/// halo. A source outside a target's own 3×3 is at least 17 steps away;
/// even indirect sky spends at least one level per step. Thus extra real
/// columns in the shared grid cannot alter a target's individual solution.
pub fn compute_light_tile_in(
    ws: &mut LightWorkspace,
    chunks: LightWindow<'_>,
    targets: [bool; 4],
    table: &BlockLightTable,
) -> [Option<ChunkLight>; 4] {
    let mut outputs = [const { None }; 4];
    let mut active = [[None; 4]; 4];
    let mut columnar = [[None; 4]; 4];
    let mut pending = 0;
    let mut geometry = None;
    for (i, wanted) in targets.into_iter().enumerate() {
        if !wanted {
            continue;
        }
        let (x, z) = (i % 2, i / 2);
        let local = std::array::from_fn(|dz| std::array::from_fn(|dx| chunks[z + dz][x + dx]));
        let shape = shared_neighbourhood_geometry(&local);
        // Preserve the individual fast-path decision even if only one of
        // the four windows contains an emitter, cave or directional face.
        outputs[i] = direct_light(&local, table, shape, &mut columnar, [x, z]);
        if outputs[i].is_some() {
            continue;
        }
        for (dz, row) in local.iter().enumerate() {
            active[z + dz][x..x + 3].copy_from_slice(row);
        }
        geometry = Some(shape);
        pending |= 1 << i;
    }
    if let Some(geometry) = geometry {
        solve_window(ws, active, table, geometry, pending, &mut outputs);
    }
    outputs
}

// A missing exterior is air: clamp any outside block path to the rim
// (including corners). Steps either stay steps or vanish, both crossings
// keep their real faces, and the rim itself has intrinsic sky. Rebase the
// occupied rectangle into the inner slots so even face lookups see air.
fn solve_window(
    ws: &mut LightWorkspace,
    chunks: LightWindow<'_>,
    table: &BlockLightTable,
    geometry: ChunkGeometry,
    pending: u8,
    outputs: &mut [Option<ChunkLight>; 4],
) {
    let (mut x0, mut z0, mut x1, mut z1) = (4, 4, 0, 0);
    for (z, row) in chunks.iter().enumerate() {
        for (x, chunk) in row.iter().enumerate() {
            if chunk.is_some() {
                x0 = x0.min(x);
                z0 = z0.min(z);
                x1 = x1.max(x);
                z1 = z1.max(z);
            }
        }
    }
    let span = (x1 - x0).max(z1 - z0);
    if span <= 1 {
        let mut compact = [[None; 4]; 4];
        for z in z0..=z1 {
            compact[1 + z - z0][1..=1 + x1 - x0].copy_from_slice(&chunks[z][x0..=x1]);
        }
        let grid = if span == 0 {
            solve_grid::<ISOLATED_WIDTH>(ws, &compact, table, geometry)
        } else {
            solve_grid::<PAIR_WIDTH>(ws, &compact, table, geometry)
        };
        grid.extract(pending, [x0, z0], outputs);
    } else if pending.count_ones() == 1 {
        let i = pending.trailing_zeros() as usize;
        let (x, z) = (i % 2, i / 2);
        let mut local = [[None; 4]; 4];
        for dz in 0..3 {
            local[dz][..3].copy_from_slice(&chunks[z + dz][x..x + 3]);
        }
        solve_grid::<N_X>(ws, &local, table, geometry).extract(pending, [x, z], outputs);
    } else {
        solve_grid::<TILE_WIDTH>(ws, &chunks, table, geometry).extract(pending, [0, 0], outputs);
    }
}

// A mixed section always participates. Omit only a common suffix proven
// identical to virtual air for both channels, including face occlusion.
fn material_sections(chunks: &LightWindow<'_>, table: &BlockLightTable, count: usize) -> usize {
    let mut needed = 0;
    for chunk in chunks.iter().flatten().flatten() {
        for i in (needed..count).rev() {
            if chunk.sections[i].uniform_state().is_none_or(|state| {
                let material = LightMaterial::from_state(table, state);
                material.opacity != 0 || material.emission != 0
            }) {
                needed = i + 1;
                break;
            }
        }
        if needed == count {
            break;
        }
    }
    needed
}

// Section indices fit in a u32 (the nine-bit heightmap permits 31 sections).
// A wave write anywhere in the window conservatively keeps that level live.
#[derive(Clone, Copy, Default)]
struct DirectSky {
    first: u8,
    full: u8,
}

#[derive(Clone, Copy)]
struct SectionMask {
    possible: u32,
    full: u32,
}

impl SectionMask {
    fn uniform(self, section: usize) -> Option<LightSection> {
        let bit = 1 << section;
        if self.possible & bit == 0 {
            Some(LightSection::uniform(0))
        } else if self.full & bit != 0 {
            Some(LightSection::uniform(0xff))
        } else {
            None
        }
    }
}

struct SolvedGrid<'a> {
    sky: Option<&'a [u8]>,
    block: Option<&'a [u8]>,
    direct: [[DirectSky; 4]; 4],
    sky_writes: u32,
    block_lit: u32,
    backend: LightKernelBackend,
    geometry: ChunkGeometry,
    width: usize,
}

impl SolvedGrid<'_> {
    fn extract(&self, mut mask: u8, [x, z]: [usize; 2], outputs: &mut [Option<ChunkLight>; 4]) {
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let inset = usize::from(grid_offset(self.width) != 0);
            let origin = [
                (1 + i % 2 - x) * SECTION_DIM + inset,
                (1 + i / 2 - z) * SECTION_DIM + inset,
            ];
            outputs[i] = Some(self.chunk(origin));
        }
    }

    fn chunk(&self, origin: [usize; 2]) -> ChunkLight {
        let section_count = self.geometry.section_count();
        let [cx, cz] = origin.map(|v| (v + grid_offset(self.width)) / SECTION_DIM);
        let direct = self.direct[cz][cx];
        let sky = SectionMask {
            possible: (u32::MAX << direct.first) | self.sky_writes,
            full: u32::MAX << direct.full,
        };
        let block = SectionMask {
            possible: self.block_lit,
            full: 0,
        };
        let extract = |grid: Option<&[u8]>, tail, mask| {
            let Some(grid) = grid else {
                return LightLayer::zeroed_for_sections(section_count);
            };
            let mut layer = match self.backend {
                LightKernelBackend::Scalar => {
                    extract_light_layer_scalar(grid, section_count, self.width, origin, mask)
                }
                LightKernelBackend::PortableSimd => {
                    extract_light_layer_portable(grid, section_count, self.width, origin, mask)
                }
            };
            layer
                .sections
                .resize_with(section_count, || LightSection::uniform(tail));
            layer
        };
        ChunkLight {
            sky: extract(self.sky, 0xff, sky),
            block: extract(self.block, 0, block),
            min_y: self.geometry.min_y(),
        }
    }
}

fn solve_grid<'a, const W: usize>(
    ws: &'a mut LightWorkspace,
    neighbourhood: &LightWindow<'_>,
    table: &BlockLightTable,
    geometry: ChunkGeometry,
) -> SolvedGrid<'a> {
    let world_height = geometry.height() as usize;
    let material = material_sections(neighbourhood, table, geometry.section_count());
    // Leave room for both the direct sky source plane and the longest
    // possible block-light path above the last material section.
    let height = (material + usize::from(material != 0)) * SECTION_DIM;
    ws.reset_grids(grid_volume::<W>(height.min(world_height)));
    let sky_tops = populate_grids::<W>(neighbourhood, table, ws, material);
    ws.block.truncate(ws.block_end);

    let offset = grid_offset(W);
    let window = |(x, y, z): WCoord| (x + offset, y, z + offset);
    let occludes =
        |from, to| face_blocked(neighbourhood, table, window(from), window(to), geometry);
    let mut direct = [[DirectSky::default(); 4]; 4];
    let mut sky_writes = 0;
    let sky = if neighbourhood
        .iter()
        .flatten()
        .flatten()
        .next()
        .unwrap()
        .has_skylight
    {
        let top = sky_tops.iter().flatten().copied().max().unwrap();
        // One plane of direct sources must still feed the topmost blocker.
        // Every omitted value is already 15 and cannot be improved.
        let height = (top + usize::from(top != 0)).min(world_height);
        let volume = grid_volume::<W>(height);
        if ws.sky.len() < volume {
            ws.sky.reserve_exact(volume - ws.sky.len());
            ws.sky.resize(volume, 0);
        }
        if top != 0 {
            let sky = &mut ws.sky[..volume];
            direct = seed_sky_from_open_columns::<W>(
                &ws.opacity,
                sky,
                &mut ws.queue,
                height,
                sky_tops,
                occludes,
            );
            sky_writes = bfs::<W>(&ws.opacity, sky, &mut ws.queue, height, occludes);
        }
        Some(&ws.sky[..grid_volume::<W>(top)])
    } else {
        None
    };

    let mut block_lit = 0;
    let block = if ws.emitters.is_empty() {
        None
    } else {
        ws.queue.extend(ws.emitters.iter().copied());
        let height = ws.block.len() / (W * W);
        block_lit = bfs::<W>(&ws.opacity, &mut ws.block, &mut ws.queue, height, occludes);
        // A source can be the only lit cell, even if it never propagated.
        for &index in &ws.emitters {
            block_lit |= 1 << (index as usize / (W * W * SECTION_DIM));
        }
        Some(ws.block.as_slice())
    };

    ws.block_dirty = Some((grid_volume::<W>(SECTION_DIM), block_lit));

    SolvedGrid {
        sky,
        block,
        direct,
        sky_writes,
        block_lit,
        backend: ws.kernel_backend,
        geometry,
        width: W,
    }
}

// The nine-bit heightmap limits a chunk to 31 complete sections.
#[derive(Clone, Copy)]
enum Columnar {
    NeedsGrid,
    Direct { open: u32, mixed: u32 },
}

fn certify_columnar(chunk: &Chunk, table: &BlockLightTable) -> Columnar {
    let mut open = 0;
    let mut mixed = 0_u32;
    // Local Y of the first open cell must lie between these two bounds.
    let mut floor = 0;
    let mut ceiling = chunk.geometry().height() as usize;
    for (i, section) in chunk.sections.iter().enumerate() {
        let mut clear = true;
        let mut solid = true;
        let mut needs_grid = |state: BlockStateId| {
            let passes = table.propagates_sky(state.0).unwrap_or(true);
            clear &= passes;
            solid &= !passes && table.opacity(state.0) == Some(15);
            table.faces(state.0) != 0 || table.emission(state.0).unwrap_or(0) != 0
        };
        let reject = match section.palette() {
            Some(palette) => palette.iter().copied().any(needs_grid),
            None => needs_grid(section.get(0, 0, 0)),
        };
        if reject {
            return Columnar::NeedsGrid;
        }
        if clear {
            open |= 1 << i;
            ceiling = ceiling.min(i * SECTION_DIM);
        } else if solid {
            floor = (i + 1) * SECTION_DIM;
        } else {
            mixed |= 1 << i;
        }
    }
    if floor > ceiling {
        return Columnar::NeedsGrid;
    }

    for z in 0..16 {
        for x in 0..16 {
            if !column_matches(chunk, table, x, z, floor, ceiling, mixed) {
                return Columnar::NeedsGrid;
            }
        }
    }
    Columnar::Direct { open, mixed }
}

// The hint proposes the first local open Y. It proves neither that the
// column above transmits direct sky nor that the column below is solid.
// Without a hint, narrow the same interval from the actual materials.
fn column_matches(
    chunk: &Chunk,
    table: &BlockLightTable,
    x: u8,
    z: u8,
    mut floor: usize,
    mut ceiling: usize,
    mut mixed: u32,
) -> bool {
    let hint = chunk.highest_opaque.get(x, z) as usize;
    if hint != 0 {
        if !(floor..=ceiling).contains(&hint) {
            return false;
        }
        floor = hint;
        ceiling = hint;
    }
    while mixed != 0 {
        let i = mixed.trailing_zeros() as usize;
        mixed &= mixed - 1;
        for y in 0..16 {
            let state = chunk.sections[i].get(x, y, z);
            let local = i * SECTION_DIM + y as usize;
            if table.propagates_sky(state.0).unwrap_or(true) {
                ceiling = ceiling.min(local);
            } else if table.opacity(state.0) == Some(15) {
                floor = floor.max(local + 1);
            } else {
                return false;
            }
            if floor > ceiling {
                return false;
            }
        }
    }
    true
}

fn heightmap_value_to_world_y_for_geometry(geometry: ChunkGeometry, value: u32) -> Option<i32> {
    (value != 0).then(|| geometry.min_y() + value as i32 - 1)
}

fn is_all_air_neighbourhood(neighbourhood: &[[Option<&Chunk>; 3]; 3]) -> bool {
    let air = BlockStateId(0);
    for row in neighbourhood {
        for slot in row {
            let Some(chunk) = *slot else {
                continue; // missing neighbour = treated as air, trivially passes
            };
            for section in &chunk.sections {
                if !section_is_only(section, air) {
                    return false;
                }
            }
        }
    }
    true
}

fn section_is_only(section: &crate::section::ChunkSection, state: BlockStateId) -> bool {
    // Single-state sections expose `palette() == None` and
    // `get(0,0,0)` reports the held state. Indirect-mode sections
    // are non-trivial by construction (the codec only switches to
    // indirect when more than one state appears).
    section.palette().is_none() && section.get(0, 0, 0) == state
}

// The low nibble is attenuation. A zero byte represents open air, including
// every missing slab, so the sky predicate needs no separate volume or reset.
const BLOCKS_SKY: u8 = 1 << 6;
const HAS_FACES: u8 = 1 << 7;

#[derive(Clone, Copy, PartialEq, Eq)]
struct LightMaterial {
    opacity: u8,
    emission: u8,
}

impl LightMaterial {
    fn from_state(table: &BlockLightTable, state: BlockStateId) -> Self {
        let mut opacity = table.opacity(state.0).unwrap_or(0);
        if !table.propagates_sky(state.0).unwrap_or(true) {
            opacity |= BLOCKS_SKY;
        }
        if table.faces(state.0) != 0 {
            opacity |= HAS_FACES;
        }
        Self {
            opacity,
            emission: table.emission(state.0).unwrap_or(0),
        }
    }
}

// Exclusive local Y above the last possible sky obstruction per chunk.
// Missing chunks have no obstruction, just like empty sections.
fn populate_grids<const W: usize>(
    neighbourhood: &LightWindow<'_>,
    table: &BlockLightTable,
    ws: &mut LightWorkspace,
    material_sections: usize,
) -> [[usize; 4]; 4] {
    ws.clear_virtual::<W>(neighbourhood, material_sections);
    let mut sky_tops = [[0; 4]; 4];
    for (cz, row) in neighbourhood.iter().enumerate() {
        for (cx, slot) in row.iter().enumerate() {
            let Some(chunk) = *slot else {
                continue;
            };
            let offset = grid_offset(W);
            let x = cx * SECTION_DIM - offset;
            let z = cz * SECTION_DIM - offset;
            for (section_idx, section) in chunk.sections[..material_sections].iter().enumerate() {
                if populate_section::<W>(x, z, section_idx * SECTION_DIM, section, table, ws) {
                    sky_tops[cz][cx] = (section_idx + 1) * SECTION_DIM;
                }
            }
        }
    }
    sky_tops
}

fn populate_uniform_section<const W: usize>(
    x: usize,
    z: usize,
    base_ly: usize,
    material: LightMaterial,
    ws: &mut LightWorkspace,
) -> bool {
    // Packed exceptions use this same writer for their sampled background.
    // Zero rows in the newly grown suffix are already initialized.
    let air = material.opacity == 0 && material.emission == 0;
    if material.emission > 0 {
        ws.cover_emitter::<W>(base_ly);
    }
    for ly in base_ly..base_ly + SECTION_DIM {
        for lz in 0..SECTION_DIM {
            let start = grid_idx::<W>(x, ly, z + lz);
            let mut end = start + SECTION_DIM;
            if air {
                if start >= ws.material_overlap {
                    return false;
                }
                end = end.min(ws.material_overlap);
            }
            ws.opacity[start..end].fill(material.opacity);
            if material.emission > 0 {
                ws.block[start..end].fill(material.emission);
                ws.emitters.extend(start as u32..end as u32);
            }
        }
    }
    material.opacity & (BLOCKS_SKY | HAS_FACES) != 0
}

#[path = "light_material.rs"]
mod material;

// Returns whether the direct sky scan must include this section.
fn populate_section<const W: usize>(
    x: usize,
    z: usize,
    base_ly: usize,
    section: &crate::section::ChunkSection,
    table: &BlockLightTable,
    ws: &mut LightWorkspace,
) -> bool {
    let Some(palette) = section.palette() else {
        let material = LightMaterial::from_state(table, section.get(0, 0, 0));
        return populate_uniform_section::<W>(x, z, base_ly, material, ws);
    };
    // Resolve each state once. Stone, deepslate and ores often share one
    // light material even though the section has many distinct block states.
    ws.palette.clear();
    ws.palette.extend(
        palette
            .iter()
            .map(|&state| LightMaterial::from_state(table, state)),
    );
    let first = ws.palette[0];
    if ws.palette.iter().all(|&material| material == first) {
        return populate_uniform_section::<W>(x, z, base_ly, first, ws);
    }
    let indices = section.indices().expect("indirect section indices");
    material::populate::<W>((x, base_ly, z), indices, ws);
    true
}

// One mask bit per local X, low to high. Face masks identify candidates,
// not obstructions: only the owner of the actual block shapes can decide.
fn sky_row_masks(row: &[u8; SECTION_DIM]) -> (u16, u16) {
    let mut blocked = 0;
    let mut faces = 0;
    for (lane, &material) in row.iter().enumerate() {
        blocked |= u16::from(material & BLOCKS_SKY != 0) << lane;
        faces |= u16::from(material & HAS_FACES != 0) << lane;
    }
    (blocked, faces)
}

// Each batch owns 16 contiguous columns keyed by (z, chunk x, local x).
// A lane leaves the scan at its first obstruction. Zero means open to the floor.
fn direct_sky_bottoms<const W: usize>(
    opacity: &[u8],
    sky_tops: [[usize; 4]; 4],
    occludes: impl Fn(WCoord, WCoord) -> bool,
) -> [[u16; W]; W] {
    let mut bottoms = [[0; W]; W];
    let offset = grid_offset(W);
    for (gz, columns) in bottoms.iter_mut().enumerate() {
        for (cx, &top) in sky_tops[(gz + offset) / SECTION_DIM].iter().enumerate() {
            if top == 0 {
                continue;
            }
            let gx = cx * SECTION_DIM - offset;
            let batch = &mut columns[gx..gx + SECTION_DIM];
            let mut open = u16::MAX;
            let mut faces_above = 0;
            for ly in (0..top).rev() {
                let start = grid_idx::<W>(gx, ly, gz);
                let row = &opacity[start..start + SECTION_DIM];
                let (mut blocked, faces) = sky_row_masks(row.try_into().unwrap());
                let mut check = open & !blocked & (faces | faces_above);
                faces_above = faces;
                while check != 0 {
                    let lane = check.trailing_zeros();
                    let x = gx + lane as usize;
                    if occludes((x, ly + 1, gz), (x, ly, gz)) {
                        blocked |= 1 << lane;
                    }
                    check &= check - 1;
                }
                blocked &= open;
                open &= !blocked;
                while blocked != 0 {
                    batch[blocked.trailing_zeros() as usize] = (ly + 1) as u16;
                    blocked &= blocked - 1;
                }
                if open == 0 {
                    break;
                }
            }
        }
    }
    bottoms
}

// Each column is a suffix of direct 15s. Below the earliest suffix there
// are no sources; above the latest start even the wave cannot improve them.
fn direct_sky_sections<const W: usize>(
    bottoms: &[[u16; W]; W],
    sky_tops: &[[usize; 4]; 4],
) -> [[DirectSky; 4]; 4] {
    let mut direct = [[DirectSky::default(); 4]; 4];
    let slots = W.div_ceil(SECTION_DIM);
    for (cz, row) in sky_tops[..slots].iter().enumerate() {
        for (cx, &top) in row.iter().enumerate() {
            if top == 0 {
                continue;
            }
            let x = cx * SECTION_DIM - grid_offset(W);
            let z = cz * SECTION_DIM - grid_offset(W);
            let mut low = u16::MAX;
            let mut high = 0;
            for columns in &bottoms[z..z + SECTION_DIM] {
                for &bottom in &columns[x..x + SECTION_DIM] {
                    low = low.min(bottom);
                    high = high.max(bottom);
                }
            }
            direct[cz][cx] = DirectSky {
                first: (usize::from(low) / SECTION_DIM) as u8,
                full: usize::from(high).div_ceil(SECTION_DIM) as u8,
            };
        }
    }
    direct
}

fn seed_sky_from_open_columns<const W: usize>(
    opacity: &[u8],
    sky: &mut [u8],
    queue: &mut VecDeque<u32>,
    world_height: usize,
    sky_tops: [[usize; 4]; 4],
    occludes: impl Fn(WCoord, WCoord) -> bool,
) -> [[DirectSky; 4]; 4] {
    let bottoms = direct_sky_bottoms::<W>(opacity, sky_tops, occludes);
    let direct = direct_sky_sections(&bottoms, &sky_tops);
    let bottoms = bottoms.as_flattened();
    let top = sky_tops.iter().flatten().copied().max().unwrap();
    let area = W * W;
    let (lower, upper) = sky.split_at_mut(top * area);
    upper.fill(15);

    // Below the earliest source section, every obstructed slot is dark.
    // Slots open to the floor (full == 0) and the compact air rim stay
    // bright. Repeat that XY image, not a uniform light value.
    let prefix = direct
        .as_flattened()
        .iter()
        .filter(|slot| slot.full != 0)
        .map(|slot| usize::from(slot.first) * SECTION_DIM)
        .min()
        .unwrap_or(top);
    let (constant, varying) = lower.split_at_mut(prefix * area);
    let write_plane = |plane: &mut [u8], ly: usize| {
        for (value, &bottom) in plane.iter_mut().zip(bottoms) {
            *value = if bottom <= ly as u16 { 15 } else { 0 };
        }
    };
    if !constant.is_empty() {
        write_plane(&mut constant[..area], 0);
        let mut filled = area;
        while filled < constant.len() {
            let count = filled.min(constant.len() - filled);
            constant.copy_within(..count, filled);
            filled += count;
        }
    }
    for (i, plane) in varying.chunks_exact_mut(area).enumerate() {
        write_plane(plane, prefix + i);
    }

    // Keep Z/X/Y order. Above a source the level is already 15; only
    // the first source can light down. A cost of 15 can never improve
    // even a dark cell. Leave faces and all lesser costs to the wave.
    for gz in 0..W {
        for gx in 0..W {
            let column = gz * W + gx;
            let mut start = bottoms[column];
            if start == world_height as u16 {
                continue;
            }
            if start > 0 {
                let i = usize::from(start) * W * W + column;
                if opacity[i - W * W] & 15 != 15 {
                    queue.push_back(i as u32);
                    start += 1; // This pop also covers any exposed sides.
                }
            }
            // A missing side maps to self, already direct throughout the run.
            let sides = [
                column - usize::from(gx > 0),
                column + usize::from(gx + 1 < W),
                column - W * usize::from(gz > 0),
                column + W * usize::from(gz + 1 < W),
            ];
            queue_sky_sides::<W>(opacity, queue, bottoms, column, start, sides);
        }
    }
    direct
}

fn queue_sky_sides<const W: usize>(
    opacity: &[u8],
    queue: &mut VecDeque<u32>,
    bottoms: &[u16],
    column: usize,
    start: u16,
    sides: [usize; 4],
) {
    let heights = sides.map(|side| bottoms[side]);
    let [left, right, back, front] = heights;
    let end = left.max(right).max(back).max(front);
    if start >= end {
        return;
    }
    // The set of shadowed sides only shrinks with height. Along a wall
    // (including a compact air rim), test just one material per level.
    let wall = match heights.map(|height| height > start) {
        [true, false, false, false] => sides[0],
        [false, true, false, false] => sides[1],
        [false, false, true, false] => sides[2],
        [false, false, false, true] => sides[3],
        _ => {
            for ly in start..end {
                let plane = usize::from(ly) * W * W;
                if sides
                    .into_iter()
                    .any(|side| ly < bottoms[side] && opacity[plane + side] & 15 != 15)
                {
                    queue.push_back((plane + column) as u32);
                }
            }
            return;
        }
    };
    for ly in start..end {
        let plane = usize::from(ly) * W * W;
        if opacity[plane + wall] & 15 != 15 {
            queue.push_back((plane + column) as u32);
        }
    }
}

/// Generic 6-neighbour BFS used by both passes.
fn bfs<const W: usize>(
    opacity: &[u8],
    values: &mut [u8],
    queue: &mut VecDeque<u32>,
    world_height: usize,
    occludes: impl Fn(WCoord, WCoord) -> bool,
) -> u32 {
    // 64 * 64 * 496 cells fit in 21 bits. The high bits of a saturated
    // entry hold its back edge (6 bits), level (4) and HAS_FACES (1).
    // Seeds and all other entries are plain indices.
    const INDEX: u32 = (1 << 21) - 1;
    let area = W * W;
    let mut previous = 0_u32;
    let mut written = 0;
    while let Some(packed) = queue.pop_front() {
        let idx = (packed & INDEX) as usize;
        let cached = ((packed >> 27) & 15) as u8;
        let (current, source, skip) = if cached != 0 {
            // Its parent was brighter. Identically tagged neighbours in
            // a vertical run are already as bright, even before their pop.
            let back = (packed >> 21) & 63;
            let below = previous + area as u32 == packed;
            let above = queue.front() == Some(&(packed + area as u32));
            let skip = back | (u32::from(below) << 2) | (u32::from(above) << 3);
            (cached, (packed >> 24) as u8, skip)
        } else {
            // Another source may have raised this cell since enqueue,
            // even enough to propagate back to the original parent.
            (values[idx], opacity[idx], 0)
        };
        previous = packed;
        if current <= 1 {
            continue;
        }

        let best = current - 1;
        let x = idx % W;
        let column = idx % area;
        let neighbours = [
            idx.wrapping_sub(1),
            idx + 1,
            idx.wrapping_sub(area),
            idx + area,
            idx.wrapping_sub(W),
            idx + W,
        ];
        let inside = [
            x != 0,
            x < W - 1,
            idx >= area,
            idx + area < world_height * area,
            column >= W,
            column < area - W,
        ];
        for side in 0..6 {
            if !inside[side] || skip & (1 << side) != 0 {
                continue;
            }
            let next = neighbours[side];
            let old = values[next];
            if old >= best {
                continue;
            }
            let target = opacity[next];
            if (source | target) & HAS_FACES != 0
                && occludes(unpack_idx::<W>(idx), unpack_idx::<W>(next))
            {
                continue;
            }
            let candidate = current.saturating_sub((target & 15).max(1));
            if candidate <= old {
                continue;
            }
            values[next] = candidate;
            // Include level one: these writes never enter the queue.
            written |= 1 << (next / (area * SECTION_DIM));
            if candidate > 1 {
                let mut entry = next as u32;
                // Generation d has ceiling 15-d: after a d-1 parent pushes
                // this entry, FIFO only runs parents of depth >= d-1, each
                // losing at least one level. A unit step from a saturated
                // parent attains that ceiling and can never go stale.
                if (cached != 0 || current == 15) && candidate == best {
                    entry |= 1 << (21 + (side ^ 1));
                    entry |= u32::from(candidate) << 27;
                    entry |= u32::from(target & HAS_FACES) << 24;
                }
                queue.push_back(entry);
            }
        }
    }
    written
}

fn grid_offset(width: usize) -> usize {
    // Compact windows place the first real chunk at (1,1) in both
    // coordinate systems: chunk slot (1,1), but grid cell (1,1).
    if matches!(width, ISOLATED_WIDTH | PAIR_WIDTH) {
        SECTION_DIM - 1
    } else {
        0
    }
}

fn extract_light_layer_scalar(
    grid: &[u8],
    section_count: usize,
    width: usize,
    origin: [usize; 2],
    mask: SectionMask,
) -> LightLayer {
    extract_light_layer(grid, section_count, width, origin, mask, |row, output| {
        let mut nonzero = 0_u16;
        for (pair, output) in row.as_chunks::<2>().0.iter().zip(output) {
            let low = pair[0];
            let high = pair[1];
            debug_assert!(low <= 15 && high <= 15);
            *output = low | (high << 4);
            nonzero += u16::from(low != 0) + u16::from(high != 0);
        }
        nonzero
    })
}

#[cfg(target_endian = "little")]
fn extract_light_layer_portable(
    grid: &[u8],
    section_count: usize,
    width: usize,
    [x, z]: [usize; 2],
    mask: SectionMask,
) -> LightLayer {
    let section_size = width * width * SECTION_DIM;
    debug_assert_eq!(grid.len() % section_size, 0);
    debug_assert!(grid.len() <= section_size * section_count);
    let mut sections = Vec::with_capacity(section_count);
    for section_idx in 0..grid.len() / section_size {
        if let Some(section) = mask.uniform(section_idx) {
            sections.push(section);
            continue;
        }
        let mut packed = [0_u8; LIGHT_LAYER_BYTES];
        let mut nonzero = 0_u16;
        for section_y in 0..SECTION_DIM {
            let local_y = section_idx * SECTION_DIM + section_y;
            for local_z in (0..SECTION_DIM).step_by(2) {
                let first_start = (local_y * width + z + local_z) * width + x;
                let second_start = first_start + width;
                let (first, first_nonzero) =
                    pack_light_row_portable(&grid[first_start..first_start + SECTION_DIM]);
                let (second, second_nonzero) =
                    pack_light_row_portable(&grid[second_start..second_start + SECTION_DIM]);
                let output_start = (section_y * SECTION_DIM + local_z) * SECTION_DIM / 2;
                packed[output_start..output_start + SECTION_DIM]
                    .copy_from_slice(&u8x16::narrow_i16x8(first, second).to_array());
                nonzero += first_nonzero + second_nonzero;
            }
        }
        sections.push(LightSection::from_bytes_with_nonzero_count(packed, nonzero));
    }
    LightLayer { sections }
}

#[cfg(target_endian = "little")]
#[inline]
fn pack_light_row_portable(row: &[u8]) -> (i16x8, u16) {
    let row: [u8; SECTION_DIM] = row.try_into().expect("light row width");
    debug_assert!(row.iter().all(|value| *value <= 15));
    let values = u8x16::new(row);
    let words: u16x8 = cast(values);
    let packed = (words & u16x8::splat(0x000f)) | ((words >> 4_u16) & u16x8::splat(0x00f0));
    let nonzero = values.simd_ne(u8x16::ZERO).to_bitmask().count_ones() as u16;
    (cast(packed), nonzero)
}

#[cfg(not(target_endian = "little"))]
fn extract_light_layer_portable(
    grid: &[u8],
    section_count: usize,
    width: usize,
    origin: [usize; 2],
    mask: SectionMask,
) -> LightLayer {
    extract_light_layer_scalar(grid, section_count, width, origin, mask)
}

fn extract_light_layer(
    grid: &[u8],
    section_count: usize,
    width: usize,
    [x, z]: [usize; 2],
    mask: SectionMask,
    mut pack_row: impl FnMut(&[u8], &mut [u8]) -> u16,
) -> LightLayer {
    let section_size = width * width * SECTION_DIM;
    debug_assert_eq!(grid.len() % section_size, 0);
    debug_assert!(grid.len() <= section_size * section_count);
    let mut sections = Vec::with_capacity(section_count);
    for section_idx in 0..grid.len() / section_size {
        if let Some(section) = mask.uniform(section_idx) {
            sections.push(section);
            continue;
        }
        let mut packed = [0_u8; LIGHT_LAYER_BYTES];
        let mut nonzero = 0_u16;
        for section_y in 0..SECTION_DIM {
            let local_y = section_idx * SECTION_DIM + section_y;
            for local_z in 0..SECTION_DIM {
                let start = (local_y * width + z + local_z) * width + x;
                let output_start = (section_y * SECTION_DIM + local_z) * SECTION_DIM / 2;
                nonzero += pack_row(
                    &grid[start..start + SECTION_DIM],
                    &mut packed[output_start..output_start + SECTION_DIM / 2],
                );
            }
        }
        sections.push(LightSection::from_bytes_with_nonzero_count(packed, nonzero));
    }
    LightLayer { sections }
}

#[doc(hidden)]
#[must_use]
pub fn benchmark_extract_centre(
    sky: &[u8],
    block: &[u8],
    backend: LightKernelBackend,
) -> ChunkLight {
    assert_eq!(sky.len(), N_VOL);
    assert_eq!(block.len(), N_VOL);
    SolvedGrid {
        sky: Some(sky),
        block: Some(block),
        direct: [[DirectSky {
            first: 0,
            full: SECTION_COUNT as u8,
        }; 4]; 4],
        sky_writes: 0,
        block_lit: u32::MAX,
        backend,
        geometry: OVERWORLD_GEOMETRY,
        width: N_X,
    }
    .chunk([SECTION_DIM; 2])
}

fn grid_volume<const W: usize>(world_height: usize) -> usize {
    W * world_height * W
}

fn grid_idx<const W: usize>(gx: usize, ly: usize, gz: usize) -> usize {
    ly * (W * W) + gz * W + gx
}

fn unpack_idx<const W: usize>(idx: usize) -> (usize, usize, usize) {
    let area = W * W;
    let ly = idx / area;
    let rem = idx % area;
    let gz = rem / W;
    let gx = rem % W;
    (gx, ly, gz)
}

#[cfg(test)]
#[path = "light_boundary_tests.rs"]
mod boundary_tests;

#[cfg(test)]
#[path = "light_tests.rs"]
mod tests;
