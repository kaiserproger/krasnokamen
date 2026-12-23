//! Farming, roughly vanilla: hoes till soil, seeds plant on farmland, bone
//! meal grows crops, and random ticks grow crops and saplings, hydrate or
//! dry farmland and spread grass.
//!
//! Random ticks follow vanilla: `randomTickSpeed` (default 3) random cells
//! per 16x16x16 section per tick. Cached eligibility skips inert sections;
//! activity/residency changes refresh the active chunk projection.
//! Every roll is a hash of (world seed, tick, section, sample): no RNG state
//! and the same tick always rolls the same.
//!
//! Crops use raw local light; saplings use day/weather-darkened light.
//! Hydration and spreading dirt run only for sampled cells. Paths use block ticks.
//! Plant/tree shapes use shared rules; leaf distance uses native block ticks.

use mc_data::ItemStack;
use mc_world::{BlockRegistry, BlockStateId, Chunk, ChunkSection, SECTION_DIM};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::boundary::{BlockPos, ChunkPos};
use crate::config::CoreError;
use crate::intent::{Footprint, Intent, IntentKind, InvClaim};
use crate::tick::TickState;
use mc_domain::{EntityId, Hand};
use mc_placement::Face;
use mc_plants::{
    properties::{prop, with_prop},
    roll::{Roll, hash, mix},
};

#[path = "farming_yield.rs"]
pub(crate) mod harvest;
pub(crate) mod irrigation;
#[path = "farming_soil.rs"]
pub(crate) mod soil;

/// What a block state means to farming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Inert,
    Dirt,
    DirtPath,
    /// Other plant soil (podzol, coarse dirt, rooted dirt, moss, mud).
    Soil,
    Grass,
    Mycelium,
    Farmland,
    Crop,
    Sapling,
    Plant,
    Leaves,
    Lava,
    Copper,
    /// Renewable minerals: pointed dripstone and budding amethyst.
    Mineral,
    Ice,
    Snow,
}

impl Kind {
    /// Whether random ticks do anything to it.
    fn ticks(self) -> bool {
        matches!(
            self,
            Self::Grass
                | Self::Mycelium
                | Self::Farmland
                | Self::Crop
                | Self::Sapling
                | Self::Plant
                | Self::Leaves
                | Self::Lava
                | Self::Copper
                | Self::Mineral
                | Self::Ice
                | Self::Snow
        )
    }

    fn tillable(self) -> bool {
        matches!(self, Self::Dirt | Self::DirtPath | Self::Grass)
    }
}

fn kind_of(path: &str) -> Kind {
    match path {
        "dirt" => Kind::Dirt,
        "dirt_path" => Kind::DirtPath,
        "podzol"
        | "coarse_dirt"
        | "rooted_dirt"
        | "moss_block"
        | "pale_moss_block"
        | "mud"
        | "muddy_mangrove_roots" => Kind::Soil,
        "grass_block" => Kind::Grass,
        "mycelium" => Kind::Mycelium,
        "farmland" => Kind::Farmland,
        "ice" => Kind::Ice,
        "lava" => Kind::Lava,
        "snow" => Kind::Snow,
        "wheat" | "carrots" | "potatoes" | "beetroots" | "torchflower_crop" => Kind::Crop,
        "bamboo_sapling" | "cactus" | "sugar_cane" | "bamboo" | "nether_wart" | "melon_stem"
        | "pumpkin_stem" | "sweet_berry_bush" | "cocoa" | "kelp" | "cave_vines"
        | "weeping_vines" | "twisting_vines" | "vine" | "brown_mushroom" | "red_mushroom"
        | "chorus_flower" | "pitcher_crop" => Kind::Plant,
        _ if mc_placement::copper::family(path)
            .is_some_and(|(_, age, waxed)| age < 3 && !waxed) =>
        {
            Kind::Copper
        }
        "pointed_dripstone" | "budding_amethyst" => Kind::Mineral,
        "turtle_egg" | "sniffer_egg" | "frogspawn" => Kind::Mineral,
        _ if path.ends_with("_leaves") => Kind::Leaves,
        _ if path.ends_with("_sapling") && !path.starts_with("potted_") => Kind::Sapling,
        _ => Kind::Inert,
    }
}

/// Farming meaning of every block state, built once at startup.
#[derive(Debug, Clone)]
pub struct FarmStates {
    kinds: Vec<Kind>,
    /// Farmland by `moisture` 0..=7.
    farmland: [u32; 8],
    dirt_path: u32,
}

impl FarmStates {
    pub(crate) fn resolve(blocks: &BlockRegistry) -> Result<Self, CoreError> {
        let farmland_id =
            mc_data::Identifier::parse("minecraft:farmland").expect("vanilla identifier parses");
        let mut farmland = [0; 8];
        for (moisture, slot) in farmland.iter_mut().enumerate() {
            *slot = blocks
                .by_name_and_props(
                    &farmland_id,
                    &[("moisture".to_owned(), moisture.to_string())],
                )
                .map(|state| state.0)
                .ok_or_else(|| CoreError::Registry(format!("missing farmland {moisture}")))?;
        }
        let dirt_path = blocks
            .states()
            .find(|state| kind_of(state.block.id.path()) == Kind::DirtPath)
            .map(|state| state.id.0)
            .ok_or_else(|| CoreError::Registry("missing dirt path".into()))?;
        Ok(Self {
            kinds: blocks
                .states()
                .map(|state| kind_of(state.block.id.path()))
                .collect(),
            farmland,
            dirt_path,
        })
    }

    fn kind(&self, state: u32) -> Kind {
        self.kinds
            .get(state as usize)
            .copied()
            .unwrap_or(Kind::Inert)
    }

    pub(crate) fn is_farmland(&self, state: u32) -> bool {
        self.kind(state) == Kind::Farmland
    }

    /// One bit per four consecutive Z rows at a given Y, plus whether lava
    /// is the only ticking kind and whether any ticking kind is lava. A zero
    /// band mask is still eligible: a palette can retain an unused ticking
    /// slot, and a pending write can put a ticking block anywhere in that
    /// section.
    fn tick_bands(&self, section: &ChunkSection) -> Option<(Coverage, bool, bool)> {
        if section.is_empty() {
            return None;
        }
        let (Some(palette), Some(indices)) = (section.palette(), section.indices()) else {
            let kind = self.kind(section.get(0, 0, 0).0);
            let lava = kind == Kind::Lava;
            return kind.ticks().then_some((Coverage::FULL, lava, lava));
        };
        let mut slots = palette.iter().enumerate().filter_map(|(i, id)| {
            let kind = self.kind(id.0);
            kind.ticks().then_some((i as u64, kind))
        });
        let (first, kind) = slots.next()?;
        let mut lava_only = kind == Kind::Lava;
        let mut lava_any = lava_only;
        let bits = u32::from(indices.bits_per_entry());
        let lane = (1_u64 << bits) - 1;
        // Keep only bits shared by every ticking palette index. If none
        // agree, we can still rule out all-zero words when slot zero is inert.
        let mut common = lane;
        for (slot, kind) in slots.by_ref() {
            let lava = kind == Kind::Lava;
            lava_only &= lava;
            lava_any |= lava;
            common &= !(first ^ slot);
            if common == 0 {
                let bands = if first == 0 {
                    Coverage::FULL
                } else {
                    packed_bands(indices, |word| word)
                };
                let mut all_rest_lava = true;
                for (_, kind) in slots {
                    let lava = kind == Kind::Lava;
                    all_rest_lava &= lava;
                    lava_any |= lava;
                }
                return Some((bands, lava_only && all_rest_lava, lava_any));
            }
        }

        // Repeat the comparison in each packed lane, excluding high padding.
        // Set the high bit on each zero lane, not just the first one.
        // Adding within the low bits avoids carries between adjacent lanes.
        let low = (u64::MAX >> (64 % bits)) / lane;
        let high = low << (bits - 1);
        let lower = high - low;
        let target = low * first;
        let check = low * common;
        let bands = packed_bands(indices, |word| {
            let diff = (word ^ target) & check;
            !(((diff & lower) + lower) | diff) & high
        });
        Some((bands, lava_only, lava_any))
    }
}

/// Two projections of YZX: the 64-cell band and the offset within it.
/// Their product can include extra cells, but never excludes a live match.
#[derive(Clone, Copy, Default)]
struct Coverage {
    bands: u64,
    offsets: u64,
}

impl Coverage {
    const FULL: Self = Self {
        bands: u64::MAX,
        offsets: u64::MAX,
    };
}

/// A packed word covers at most 64 cells. Include both ends if it straddles
/// two bands, clipping the last word's padding to the section.
fn packed_bands(indices: &mc_world::PackedBitArray, possible: impl Fn(u64) -> u64) -> Coverage {
    let bits = u32::from(indices.bits_per_entry());
    let per_word = 64 / bits as usize;
    let mut coverage = Coverage::default();
    for (i, &word) in indices.words().iter().enumerate() {
        let matches = possible(word);
        if matches == 0 {
            continue;
        }
        let start = i * per_word;
        let end = (start + per_word - 1).min(mc_world::SECTION_VOLUME - 1);
        coverage.bands |= (1 << (start / 64)) | (1 << (end / 64));
        if coverage.offsets == u64::MAX {
            if coverage.bands == u64::MAX {
                break;
            }
            continue;
        }
        if bits == 1 {
            coverage.offsets |= matches;
        } else if matches.is_power_of_two() {
            let lane = matches.trailing_zeros() / bits;
            coverage.offsets |= 1u64.rotate_left(start as u32 + lane);
        } else {
            // Keep the entire word rather than unpacking multiple lanes.
            coverage.offsets |= (u64::MAX >> (64 - per_word)).rotate_left(start as u32);
        }
    }
    coverage
}

/// Palette eligibility is derived from committed chunks, not the tick overlay.
/// Stable lanes consume committed section deltas. After membership changes,
/// only an exact chunk revision can restore a mask to its new lane.
#[derive(Default)]
pub(crate) struct FarmSections {
    chunks: FxHashMap<ChunkPos, CachedMask>,
    active_revision: Option<u64>,
    active_chunks: Vec<ChunkPos>,
    /// Whether every cached active slot matches the current projection.
    slots_fresh: bool,
    ticking_sections: usize,
    batches: Vec<Batch>,
}

struct CachedMask {
    revision: u64,
    mask: TickMask,
    /// Index in a recent active projection; scatter revalidates it against
    /// the current projection before use.
    slot: usize,
}

#[derive(Clone, Copy, Default)]
struct TickMask {
    sections: u32,
    lava_only: u32,
    /// Sections with any ticking lava kind, conservative for pending edits.
    lava: u32,
    /// Dense sections never need a band lookup.
    filtered: u32,
    /// Conservative 64-cell candidates, only for committed reads.
    bands: [u64; u32::BITS as usize],
    /// One bit per Y row covered by the candidate bands.
    rows: [u16; u32::BITS as usize],
    /// Possible low six YZX address bits, shared across all bands.
    offsets: [u64; u32::BITS as usize],
}

impl TickMask {
    fn refresh(&mut self, farming: &FarmStates, chunk: &Chunk, mut dirty: u32) {
        self.sections &= !dirty;
        self.lava_only &= !dirty;
        self.lava &= !dirty;
        self.filtered &= !dirty;
        while dirty != 0 {
            let index = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            if let Some((coverage, lava_only, lava)) = farming.tick_bands(&chunk.sections[index]) {
                self.sections |= 1 << index;
                self.lava_only |= u32::from(lava_only) << index;
                self.lava |= u32::from(lava) << index;
                if coverage.bands & coverage.offsets != u64::MAX {
                    self.filtered |= 1 << index;
                    self.bands[index] = coverage.bands;
                    self.rows[index] = nonempty_rows(coverage.bands);
                    self.offsets[index] = coverage.offsets;
                }
            }
        }
    }
}

impl FarmSections {
    fn refresh_active(&mut self, world: &crate::world::ChunkWorld) {
        let revision = world.active_revision();
        if self.active_revision == Some(revision) {
            return;
        }
        // Membership changes also fence eviction/reload and chunk-map order.
        // Keep the original chunk traversal order for overlapping plant plans.
        // Revisions fence reloads even without eager eviction. Bound the
        // cache by residency without probing every cached position on moves.
        if self.chunks.len() > world.resident_count() {
            self.chunks.retain(|pos, _| world.has_chunk(pos.x, pos.z));
        }
        self.active_chunks.clear();
        self.active_chunks.extend(
            world
                .chunks()
                .filter(|chunk| world.is_block_active(chunk.pos.x, chunk.pos.z))
                .map(|chunk| chunk.pos),
        );
        self.active_revision = Some(revision);
        self.slots_fresh = false;
    }

    #[cfg(test)]
    fn compute(farming: &FarmStates, chunk: &Chunk) -> TickMask {
        let mut mask = TickMask::default();
        mask.refresh(farming, chunk, (1 << chunk.sections.len()) - 1);
        mask
    }

    /// Reuse the revision cache to scatter only real changes into batch lanes.
    /// Inactive residents may still have a slot from an earlier projection.
    /// Membership changes leave most cached slots stale; resolve only edited
    /// chunks instead of rewriting every active lane on each projection.
    fn scatter(&mut self, edits: &FxHashMap<ChunkPos, u32>) -> usize {
        if edits.is_empty() {
            return 0;
        }
        // Many edits after a projection change amortize one full slot refresh;
        // few edits resolve only their own lanes by scanning active positions.
        if !self.slots_fresh && edits.len() > 32 {
            for (slot, pos) in self.active_chunks.iter().enumerate() {
                if let Some(cached) = self.chunks.get_mut(pos) {
                    cached.slot = slot;
                }
            }
            self.slots_fresh = true;
        }
        let mut count = 0;
        for (pos, &bits) in edits {
            let Some(cached_slot) = self.chunks.get(pos).map(|cached| cached.slot) else {
                continue;
            };
            let slot = if self.active_chunks.get(cached_slot) == Some(pos) {
                cached_slot
            } else {
                let Some(found) = self.active_chunks.iter().position(|&active| &active == pos)
                else {
                    continue;
                };
                if let Some(cached) = self.chunks.get_mut(pos) {
                    cached.slot = found;
                }
                found
            };
            self.batches[slot / BATCH_CHUNKS].dirty[slot % BATCH_CHUNKS] = bits;
            count += bits.count_ones() as usize;
        }
        count
    }

    /// The cached eligibility of `pos` when it was computed at `revision`.
    fn cached(&self, pos: ChunkPos, revision: u64) -> Option<&TickMask> {
        self.chunks
            .get(&pos)
            .filter(|cached| cached.revision == revision)
            .map(|cached| &cached.mask)
    }

    /// Serial reference lookup used by the cache and equivalence tests.
    #[cfg(test)]
    fn mask(&mut self, farming: &FarmStates, chunk: &Chunk, revision: u64) -> u32 {
        let pos = ChunkPos {
            x: chunk.pos.x,
            z: chunk.pos.z,
        };
        let cached = self.chunks.entry(pos).or_insert_with(|| CachedMask {
            revision: u64::MAX,
            mask: TickMask::default(),
            slot: 0,
        });
        if cached.revision != revision {
            cached.revision = revision;
            cached.mask = Self::compute(farming, chunk);
        }
        cached.mask.sections
    }
}

/// Items placing blocks with a different registry name, as `(item, block)`.
const PLANTING: [(&str, &str); 11] = [
    ("wheat_seeds", "wheat"),
    ("beetroot_seeds", "beetroots"),
    ("carrot", "carrots"),
    ("potato", "potatoes"),
    ("melon_seeds", "melon_stem"),
    ("pumpkin_seeds", "pumpkin_stem"),
    ("sweet_berries", "sweet_berry_bush"),
    ("cocoa_beans", "cocoa"),
    ("torchflower_seeds", "torchflower_crop"),
    ("pitcher_pod", "pitcher_crop"),
    ("redstone", "redstone_wire"),
];

/// The block an item places when it is not the block of the same name:
/// seeds, carrots and potatoes plant crops, and the harvested wheat item
/// places nothing.
#[must_use]
pub fn placed_block<'a>(
    blocks: &'a BlockRegistry,
    item: &mc_data::Identifier,
) -> Option<&'a mc_world::Block> {
    if item.path() == "wheat" {
        return None;
    }
    let Some((_, crop)) = PLANTING
        .iter()
        .find(|(planting, _)| *planting == item.path())
    else {
        return blocks.block(item);
    };
    blocks.block(&mc_data::Identifier::parse(format!("minecraft:{crop}")).ok()?)
}

/// The item that plants `block` (a crop path such as `wheat`), if any.
#[must_use]
pub fn planting_item(block: &str) -> Option<&'static str> {
    PLANTING
        .iter()
        .find(|(_, planted)| *planted == block)
        .map(|(item, _)| *item)
}

/// Vanilla placement policy beyond raw support: farmland crops need light
/// (Java refuses planting below 8), and flowers need soil, not bare stone.
#[must_use]
pub fn can_plant(state: &TickState, placed: u32, pos: BlockPos) -> bool {
    let Some(block) = state.registry.blocks.by_id(BlockStateId(placed)) else {
        return false;
    };
    let path = block.block.id.path();
    if matches!(
        path,
        "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "melon_stem"
            | "pumpkin_stem"
            | "torchflower_crop"
            | "pitcher_crop"
    ) {
        return state.raw_brightness(pos.x, pos.y, pos.z) >= 8;
    }
    let flower = state.registry.tags.contains_raw_id(
        mc_data::tags::BLOCK_REGISTRY,
        "minecraft:small_flowers",
        block.block.raw_id,
    ) || matches!(
        path,
        "sunflower" | "lilac" | "rose_bush" | "peony" | "torchflower" | "pitcher_plant"
    );
    if !flower {
        return true;
    }
    let Some(support) = state
        .world
        .block_at(pos.x, pos.y - 1, pos.z)
        .and_then(|id| {
            state
                .registry
                .blocks
                .by_id(BlockStateId(id))
                .map(|block| block.block.id.path().to_owned())
        })
    else {
        return true;
    };
    matches!(
        support.as_str(),
        "dirt"
            | "coarse_dirt"
            | "rooted_dirt"
            | "mud"
            | "muddy_mangrove_roots"
            | "moss_block"
            | "pale_moss_block"
            | "grass_block"
            | "podzol"
            | "mycelium"
            | "farmland"
    )
}

/// Whether a freshly placed plant has its required native support.
#[must_use]
pub fn can_stand(state: &TickState, placed: u32, pos: BlockPos) -> bool {
    (!matches!(
        state.registry.farming.kind(placed),
        Kind::Crop | Kind::Sapling | Kind::Plant
    ) || state.world.block_at(pos.x, pos.y - 1, pos.z).is_some())
        && state.registry.plant_rules().can_stand(state, placed, pos)
}

pub(crate) fn use_intent(
    state: &mut TickState,
    entity: EntityId,
    hand: Hand,
    clicked: BlockPos,
    face: Face,
    held: &ItemStack,
) -> Option<Intent> {
    let mut intent = plan_use_intent(state, entity, hand, clicked, face, held)?;
    intent.seq = state.next_seq(entity);
    Some(intent)
}

/// Deterministic per-use roll seed: actor, target cell and planning tick.
fn use_hash(planning_tick: u64, entity: EntityId, pos: BlockPos) -> u64 {
    hash(&[
        planning_tick,
        entity.0 as u64,
        pos.x as u64,
        pos.y as u64,
        pos.z as u64,
    ])
}

/// Inventory claim for one hoe or bone-meal use of the held item.
fn use_claim(entity: EntityId, slot: usize, held: &ItemStack, take: i32) -> InvClaim {
    InvClaim {
        owner: entity,
        slot: u16::try_from(slot).unwrap_or(u16::MAX),
        expect_item: held.item_id,
        expect_count: held.count,
        take,
        put_item: None,
        put_count: 0,
    }
}

/// A hoe or bone meal use on `clicked`: the intent that tills the soil or
/// grows the crop, `None` when the held item does nothing there.
pub(crate) fn plan_use_intent(
    state: &TickState,
    entity: EntityId,
    hand: Hand,
    clicked: BlockPos,
    face: Face,
    held: &ItemStack,
) -> Option<Intent> {
    plan_use_intent_at(state, entity, hand, clicked, face, held, state.tick)
}

pub(crate) fn plan_use_intent_at(
    state: &TickState,
    entity: EntityId,
    hand: Hand,
    clicked: BlockPos,
    face: Face,
    held: &ItemStack,
    planning_tick: u64,
) -> Option<Intent> {
    let farming = &state.registry.farming;
    let item = state.registry.items.name_of(held.item_id)?.path();
    let player = state.players.get(&entity)?;
    if player.spectator() {
        return None;
    }
    let current = state.world.block_at(clicked.x, clicked.y, clicked.z)?;
    let kind = farming.kind(current);
    if item == "bone_meal" {
        let plan = meal_plan(state, clicked, use_hash(planning_tick, entity, clicked))?;
        let slot = crate::tick::held_slot_index(player, hand);
        let footprint = Footprint {
            block_expect: plan.expects,
            block_write: plan.writes,
            inv: vec![use_claim(entity, slot, held, i32::from(!player.creative()))],
            ..Default::default()
        };
        return Some(Intent {
            actor: entity,
            seq: 0,
            kind: IntentKind::Cultivate {
                pos: clicked,
                hand,
                held: Box::new(held.clone()),
                wear: 0,
            },
            footprint,
        });
    }
    let (write, expect_above, wear, take) = if item.ends_with("_hoe") && hand == Hand::Main {
        let above = BlockPos {
            y: clicked.y + 1,
            ..clicked
        };
        let air = state.registry.states.air;
        if face == Face::Down
            || !kind.tillable()
            || state.world.block_at(above.x, above.y, above.z) != Some(air)
        {
            return None;
        }
        (
            irrigation::tilled(state, clicked),
            Some((above, air)),
            i32::from(!player.creative()),
            0,
        )
    } else if item.ends_with("_shovel")
        && !held
            .item_model
            .as_deref()
            .is_some_and(|model| state.registry.item_facts.custom(model).is_some())
    {
        let above = BlockPos {
            y: clicked.y + 1,
            ..clicked
        };
        let above_state = state.world.block_at(above.x, above.y, above.z)?;
        let above_block = state.registry.blocks.by_id(BlockStateId(above_state))?;
        let source = state.registry.blocks.by_id(BlockStateId(current))?;
        if face == Face::Down
            || !state.registry.tags.contains_raw_id(
                mc_data::tags::BLOCK_REGISTRY,
                mc_data::tags::TURNS_INTO_DIRT_PATH,
                source.block.raw_id,
            )
            || (above_state != state.registry.states.air
                && !state.registry.tags.contains_raw_id(
                    mc_data::tags::BLOCK_REGISTRY,
                    mc_data::tags::AIR,
                    above_block.block.raw_id,
                ))
        {
            return None;
        }
        (
            farming.dirt_path,
            Some((above, above_state)),
            i32::from(!player.creative()),
            0,
        )
    } else {
        return None;
    };
    let slot = crate::tick::held_slot_index(player, hand);
    let mut block_expect = vec![(clicked, current)];
    block_expect.extend(expect_above);
    let footprint = Footprint {
        block_expect,
        block_write: vec![(clicked, write)],
        inv: vec![use_claim(entity, slot, held, take)],
        ..Default::default()
    };
    Some(Intent {
        actor: entity,
        seq: 0,
        kind: IntentKind::Cultivate {
            pos: clicked,
            hand,
            held: Box::new(held.clone()),
            wear,
        },
        footprint,
    })
}

/// Award only after the whole cultivation footprint and held debit are accepted.
pub(crate) fn accepted_use(state: &mut TickState, intent: &Intent, pos: BlockPos) {
    let held = intent
        .footprint
        .inv
        .iter()
        .find_map(|claim| {
            state
                .players
                .get(&claim.owner)?
                .inventory
                .slots
                .get(claim.slot as usize)
        })
        .cloned();
    let result = intent
        .footprint
        .block_write
        .iter()
        .find(|(at, _)| *at == pos)
        .map(|(_, id)| *id);
    crate::advancements::accepted_block(
        state,
        intent.actor,
        "minecraft:item_used_on_block",
        pos,
        result,
        held,
    );
    if result == Some(state.registry.farming.dirt_path) {
        let location = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        let listeners: Vec<_> = state
            .players
            .iter()
            .filter_map(|(id, player)| {
                // Vanilla plays the sound locally for the acting player.
                if *id == intent.actor {
                    return None;
                }
                let slot = state.entities.slot_of(*id)?;
                let at = state.entities.pos(slot);
                let squared: f64 = (0..3).map(|axis| (at[axis] - location[axis]).powi(2)).sum();
                (squared < 256.0).then_some(player.connection)
            })
            .collect();
        let sound = mc_data::Identifier::parse("minecraft:item.shovel.flatten")
            .expect("vanilla shovel sound");
        for connection in listeners {
            state.push_player(
                connection,
                crate::boundary::PlayerChange::CommandSound {
                    sound: sound.clone(),
                    fixed_range: None,
                    source: 4,
                    position: location.map(|value| (value * 8.0).floor() as i32),
                    volume: 1.0,
                    pitch: 1.0,
                },
            );
        }
    }
    // Tall-flower duplication: the plan edits nothing; the duplicate drops
    // only when the bone meal is actually paid (the debit commits with the
    // intent, so a raced-out stack must not conjure a flower; creative pays
    // nothing and still duplicates, as in vanilla).
    let paid = intent.footprint.inv.iter().all(|claim| {
        state.players.get(&claim.owner).is_some_and(|player| {
            player.creative()
                || player
                    .inventory
                    .slots
                    .get(claim.slot as usize)
                    .is_some_and(|stack| stack.count >= claim.take)
        })
    });
    if !paid {
        return;
    }
    if let IntentKind::Cultivate { held, .. } = &intent.kind
        && intent.footprint.inv[0].take == 1
    {
        harvest::paid_meal(state, pos, held);
    }
    if let Some(current) = state.world.block_at(pos.x, pos.y, pos.z)
        && let Some(block) = state.registry.blocks.by_id(BlockStateId(current))
        && matches!(
            block.block.id.path(),
            "sunflower" | "lilac" | "rose_bush" | "peony"
        )
        && let Some(name) =
            mc_data::Identifier::parse(format!("minecraft:{}", block.block.id.path())).ok()
        && let Some(item) = state.registry.items.id_of(&name)
    {
        state.merge_life_drops.push((
            [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5],
            mc_data::ItemStack::new(item, 1),
        ));
    }
}

/// Plan only an actual landing. The caller supplies accepted position/distance,
/// never the client's claimed ground flag. Merge fences intervening block edits.
pub(crate) fn trample_intent(
    state: &TickState,
    entity: EntityId,
    position: [f64; 3],
    distance: f64,
) -> Option<Intent> {
    if distance <= 0.5 || state.players.get(&entity).is_some_and(|p| p.spectator()) {
        return None;
    }
    let at = BlockPos {
        x: position[0].floor() as i32,
        y: (position[1] - 0.01).floor() as i32,
        z: position[2].floor() as i32,
    };
    let id = state.world.block_at(at.x, at.y, at.z)?;
    if state.registry.farming.kind(id) != Kind::Farmland
        || crate::plugin_player::protects_cell(state, at)
    {
        return None;
    }
    let mut roll = Roll::new(hash(&[
        state.tick,
        entity.0 as u64,
        at.x as u64,
        at.z as u64,
    ]));
    if f64::from(roll.below(1_000_000)) / 1_000_000.0 >= distance - 0.5 {
        return None;
    }
    Some(Intent {
        actor: entity,
        seq: 0,
        kind: IntentKind::TrampleFarmland,
        footprint: Footprint {
            block_expect: vec![(at, id)],
            block_write: vec![(at, state.registry.states.dirt)],
            ..Default::default()
        },
    })
}

/// Share the same read fences, shape and water cost across both meal users.
pub(crate) fn meal_plan(
    state: &TickState,
    pos: BlockPos,
    seed: u64,
) -> Option<mc_plants::rules::Plan> {
    let current = state.world.block_at(pos.x, pos.y, pos.z)?;
    let mut plan = if state.registry.farming.kind(current) == Kind::Crop {
        mc_plants::rules::Plan {
            expects: vec![(pos, current)],
            writes: vec![(pos, bone_meal_state(state, current, seed)?)],
            drip: None,
        }
    } else {
        state.registry.plant_rules().bonemeal(state, pos, seed)?
    };
    if !crate::tick::carriers::plants_paid(state, &plan.writes) {
        return None;
    }
    irrigation::Growth::plan(state, pos, &plan.writes)?.prepare_meal(state, &mut plan)?;
    Some(plan)
}

fn bone_meal_state(state: &TickState, current: u32, seed: u64) -> Option<u32> {
    let blocks = &state.registry.blocks;
    let (age, max) = age_of(blocks, current)?;
    if age >= max && !is_block(blocks, current, "torchflower_crop") {
        return None;
    }
    let mut roll = Roll::new(seed);
    let mut grown = if is_block(blocks, current, "torchflower_crop") {
        1
    } else {
        2 + roll.below(4)
    };
    if is_block(blocks, current, "beetroots") {
        grown /= 3;
    }
    if is_block(blocks, current, "torchflower_crop") && age + grown > max {
        return blocks
            .by_name_and_props(
                &mc_data::Identifier::parse("minecraft:torchflower").ok()?,
                &[],
            )
            .map(|id| id.0);
    }
    with_prop(blocks, current, "age", &(age + grown).min(max).to_string())
}

/// Random ticks only propose edits. The serial owner rechecks water and
/// target occupancy against earlier draws before committing any growth.
struct Change {
    at: BlockPos,
    /// The state the decision was made on; stale decisions are dropped.
    was: u32,
    outcome: Outcome,
}

enum Outcome {
    Set(Vec<(BlockPos, u32)>),
    Irrigate,
    Plants(mc_plants::rules::Plan),
    LeafDecay,
    LeafRefresh,
    /// Recheck the sampled lava and its ignition target on the serial image.
    Lava(BlockPos),
    /// The block pops off and drops its loot.
    Pop,
    /// Egg blocks hatch: rewrite cells, then spawn live babies.
    Hatch {
        cells: Vec<(BlockPos, u32)>,
        spawn: Vec<EggSpawn>,
    },
}

/// Random-tick every loaded section once. New states go to the world and
/// `writes`; popped crops drop their loot into `spawned`.
pub fn run(state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>, spawned: &mut Vec<EntityId>) {
    let speed =
        crate::command_rules::integer(state, crate::command_rules::IntRule::RANDOM_TICK_SPEED)
            .max(0) as u32;
    let changes = sample(state, speed, PARALLEL_MIN_CHUNKS);
    let start = writes.len();
    apply(state, changes, spawned, writes);
    crate::tick::blocks::finish_writes(writes, start);
}

/// World writes remain immediate: later preimages, loot and scheduling see
/// every intermediate state, not the compacted list for the next phase.
fn apply(
    state: &mut TickState,
    changes: Vec<Change>,
    spawned: &mut Vec<EntityId>,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    let air = state.registry.states.air;
    for Change { at, was, outcome } in changes {
        if state.world.block_at(at.x, at.y, at.z) != Some(was) {
            continue;
        }
        let cells = match outcome {
            Outcome::Irrigate => {
                irrigation::tend(state, at, was, writes);
                continue;
            }
            Outcome::Set(cells) => {
                match state.registry.farming.kind(was) {
                    Kind::Ice if !crate::enchantment_locations::admit_melt(state, at) => continue,
                    Kind::Grass if cells.first().is_some_and(|&(target, _)| target != at) => {
                        for (target, next) in cells {
                            if irrigation::spread(state, at, target, writes) {
                                state.world.set_block(target.x, target.y, target.z, next);
                                writes.push((target, next));
                            }
                        }
                        continue;
                    }
                    Kind::Crop | Kind::Plant
                        if !irrigation::Growth::plan(state, at, &cells)
                            .is_some_and(|growth| growth.pay(state, Some(writes))) =>
                    {
                        continue;
                    }
                    _ => {}
                }
                cells
            }
            Outcome::Lava(target) => {
                if let Some(next) = crate::fire::ignite_lava_air(state, target) {
                    writes.push((target, next));
                }
                continue;
            }
            Outcome::Plants(mut plan) => {
                if plan
                    .expects
                    .iter()
                    .any(|(pos, id)| state.world.block_at(pos.x, pos.y, pos.z) != Some(*id))
                {
                    continue;
                }
                let Some(growth) = irrigation::Growth::plan(state, at, &plan.writes) else {
                    continue;
                };
                if !crate::tick::carriers::admit_growth(state, &mut plan)
                    || !growth.pay(state, Some(writes))
                {
                    continue;
                }
                plan.writes
            }
            Outcome::LeafRefresh => {
                crate::leaves::schedule(state, at, was);
                continue;
            }
            Outcome::LeafDecay => {
                if !crate::leaves::decays(state, at, was) {
                    continue;
                }
                if !state.pop_block_loot(at, was, spawned) {
                    continue;
                }
                vec![(
                    at,
                    mc_placement::break_state(
                        &state.registry.blocks,
                        was,
                        air,
                        state.registry.states.water_levels[0],
                    ),
                )]
            }
            Outcome::Pop => {
                if !state.pop_block_loot(at, was, spawned) {
                    continue;
                }
                vec![(at, air)]
            }
            Outcome::Hatch { cells, spawn } => {
                for birth in spawn {
                    let id = state.spawn_mob(birth.type_id, birth.pos, birth.health);
                    crate::entity_life::make_child(state, id);
                    spawned.push(id);
                }
                cells
            }
        };
        for (pos, new) in cells {
            state.world.set_block(pos.x, pos.y, pos.z, new);
            writes.push((pos, new));
        }
    }
}

/// Below this many active chunks the rayon hand-off costs more than the loop.
/// Serial sampling costs ~0.5 us per ordinary chunk (~6 us when every section
/// ticks; 625 such chunks: 3.7 ms serial, 1.2 ms on the pool). A release
/// real-client run with 81 chunks spent ~42 ms waiting for woken pool workers
/// on ~10% of ticks while sampling itself took ~40 us per tick.
const PARALLEL_MIN_CHUNKS: usize = 256;

/// Keep the old minimum pool grain, but collect sparse hits together instead
/// of allocating a vector for every chunk that produced a hit.
const BATCH_CHUNKS: usize = 16;

/// Enough for a full batch of 32-section masks at default speed, including
/// Vec growth rounding. An unusually fast rule must not pin its peak forever.
const MAX_RETAINED_HITS: usize = 2048;

#[derive(Default)]
struct Batch {
    masks: [TickMask; BATCH_CHUNKS],
    dirty: [u32; BATCH_CHUNKS],
    ticking_sections: usize,
    /// Whether any active lane in the last projection contains a lava kind.
    has_lava: bool,
    hits: Vec<Hit>,
    /// Publish changed lanes without staging another copy of the band masks.
    fresh: Vec<(ChunkPos, u64, usize)>,
}

enum Hit {
    Settled(Change),
    /// Resume the independent stream immediately after its x, y and z draws.
    Pending {
        at: BlockPos,
        id: u32,
        kind: Kind,
        roll: u64,
    },
}

struct SectionSampler<'a> {
    world: &'a crate::world::ChunkWorld,
    registry: &'a crate::registry::CoreRegistry,
    section: &'a ChunkSection,
    chunk_x: i32,
    chunk_z: i32,
    base_y: i32,
    edited: bool,
    lava_possible: bool,
    hits: &'a mut Vec<Hit>,
}

impl SectionSampler<'_> {
    #[inline(always)]
    fn at(&mut self, mut roll: Roll, x: u8, y: u8, z: u8) {
        let position = || BlockPos {
            x: self.chunk_x * 16 + i32::from(x),
            y: self.base_y + i32::from(y),
            z: self.chunk_z * 16 + i32::from(z),
        };
        let id = if self.edited {
            let at = position();
            self.world
                .block_at(at.x, at.y, at.z)
                .expect("resident sample")
        } else {
            self.section.get(x, y, z).0
        };
        let kind = self.registry.farming.kind(id);
        if !kind.ticks() || (kind == Kind::Lava && !self.lava_possible) {
            return;
        }
        let at = position();
        if matches!(kind, Kind::Grass | Kind::Mycelium) {
            // Only the sampled cell can use the section fast path. Grass
            // reads above and across seams through the full world overlay.
            if let Some(outcome) = grass(self.world, self.registry, id, at, &mut roll) {
                self.hits.push(Hit::Settled(Change {
                    at,
                    was: id,
                    outcome,
                }));
            }
        } else {
            self.hits.push(Hit::Pending {
                at,
                id,
                kind,
                roll: roll.seed(),
            });
        }
    }
}

/// `speed` random cells of every eligible section. Only committed palettes
/// decide eligibility; pending edits change reads, never the draw set.
fn sample(state: &mut TickState, speed: u32, min_parallel: usize) -> Vec<Change> {
    let mut changes = Vec::new();
    if speed == 0 {
        return changes;
    }
    let world = &state.world;
    state.farm_sections.refresh_active(world);
    if state.farm_sections.active_chunks.is_empty() {
        state.farm_sections.batches.clear();
        state.farm_sections.ticking_sections = 0;
        state.world.finish_farm_sample();
        return changes;
    }
    let edits = world
        .farm_edits()
        .filter(|_| !state.farm_sections.batches.is_empty());
    let stable = edits.is_some();
    let dirty = if let Some(edits) = edits {
        state.farm_sections.scatter(edits)
    } else {
        0
    };
    if stable && dirty == 0 && state.farm_sections.ticking_sections == 0 {
        state.world.finish_farm_sample();
        return changes;
    }
    let mut batches = std::mem::take(&mut state.farm_sections.batches);
    let sections = &state.farm_sections;
    let active = &sections.active_chunks;
    let registry: &crate::registry::CoreRegistry = &state.registry;
    let mut overlays = FxHashMap::<ChunkPos, u32>::default();
    let geometry = world.geometry();
    for ((x, y, z), _) in world.overlay_entries() {
        if let Some((index, _)) = geometry.world_y_to_section(y) {
            let pos = ChunkPos {
                x: x.div_euclid(16),
                z: z.div_euclid(16),
            };
            *overlays.entry(pos).or_default() |= 1 << index;
        }
    }
    let all_sections = (1_u32 << geometry.section_count()) - 1;
    let tick_prefix = hash(&[world.seed() as u64, state.tick]);
    let steady = stable && dirty == 0;
    let needs_lava_columns =
        !steady || !overlays.is_empty() || batches.iter().any(|batch| batch.has_lava);
    let lava_columns = needs_lava_columns.then(|| crate::fire::lava_columns(state));
    let visit = |(positions, batch): (&[ChunkPos], &mut Batch)| {
        if stable && batch.ticking_sections == 0 && (dirty == 0 || batch.dirty == [0; BATCH_CHUNKS])
        {
            return;
        }
        batch.ticking_sections = 0;
        batch.has_lava = false;
        for (lane, &pos) in positions.iter().enumerate() {
            let mask = &mut batch.masks[lane];
            let refresh = if !stable {
                let current = world.chunk_revision(pos.x, pos.z);
                if let Some(cached) = sections.cached(pos, current) {
                    *mask = *cached;
                    None
                } else {
                    Some((current, all_sections))
                }
            } else if dirty == 0 || batch.dirty[lane] == 0 {
                None
            } else {
                let bits = std::mem::take(&mut batch.dirty[lane]);
                Some((world.chunk_revision(pos.x, pos.z), bits))
            };
            if refresh.is_none() && mask.sections == 0 {
                continue;
            }
            let chunk = world.chunk(pos).expect("cached active resident chunk");
            if let Some((current, dirty)) = refresh {
                mask.refresh(&registry.farming, chunk, dirty);
                batch.fresh.push((pos, current, lane));
            }
            batch.has_lava |= mask.lava != 0;
            if mask.sections != 0 {
                batch.ticking_sections += mask.sections.count_ones() as usize;
                let overlay = overlays.get(&pos).copied().unwrap_or(0);
                sample_chunk(
                    world,
                    registry,
                    overlay,
                    lava_columns.as_ref().is_none_or(|columns| columns(pos)),
                    tick_prefix,
                    speed,
                    chunk,
                    mask,
                    &mut batch.hits,
                );
            }
        }
    };
    batches.resize_with(active.len().div_ceil(BATCH_CHUNKS), Batch::default);
    // Sparse projections can have far fewer draws than active chunks.
    if active.len() >= min_parallel
        && (!stable
            || (sections.ticking_sections + dirty).saturating_mul(speed as usize) >= min_parallel)
    {
        active
            .par_chunks(BATCH_CHUNKS)
            .zip(batches.par_iter_mut())
            .for_each(visit);
    } else {
        active
            .chunks(BATCH_CHUNKS)
            .zip(&mut batches)
            .for_each(visit);
    }
    // Each range owns its output slot. Replay in chunk/section/draw order,
    // independent of which worker finished first.
    state.farm_sections.ticking_sections = 0;
    for (index, batch) in batches.iter_mut().enumerate() {
        state.farm_sections.ticking_sections += batch.ticking_sections;
        for (pos, revision, lane) in batch.fresh.drain(..) {
            state.farm_sections.chunks.insert(
                pos,
                CachedMask {
                    revision,
                    mask: batch.masks[lane],
                    slot: index * BATCH_CHUNKS + lane,
                },
            );
        }
        for hit in batch.hits.drain(..) {
            match hit {
                Hit::Settled(change) => changes.push(change),
                Hit::Pending { at, id, kind, roll } => {
                    tick_cell(state, at, id, kind, &mut Roll::new(roll), &mut changes);
                }
            }
        }
        if batch.hits.capacity() > MAX_RETAINED_HITS {
            batch.hits = Vec::new();
        }
    }
    state.farm_sections.batches = batches;
    state.world.finish_farm_sample();
    changes
}

#[allow(clippy::too_many_arguments)]
fn sample_chunk(
    world: &crate::world::ChunkWorld,
    registry: &crate::registry::CoreRegistry,
    overlay: u32,
    lava_possible: bool,
    tick_prefix: u64,
    speed: u32,
    chunk: &Chunk,
    mask: &TickMask,
    hits: &mut Vec<Hit>,
) {
    let mut ticking = mask.sections;
    // The cached eligibility and batch counts must survive player motion.
    // Pending edits can introduce another kind anywhere in a section.
    if !lava_possible {
        ticking &= !mask.lava_only | overlay;
    }
    if ticking == 0 {
        return;
    }
    let filtered = mask.filtered & !overlay;
    // Same six-part hash fold, each shared prefix computed just once.
    let chunk_prefix = mix(mix(tick_prefix ^ chunk.pos.x as u64) ^ chunk.pos.z as u64);
    let bottom = chunk.geometry().min_y();
    while ticking != 0 {
        let index = ticking.trailing_zeros() as usize;
        ticking &= ticking - 1;
        let section = &chunk.sections[index];
        let prefix = mix(chunk_prefix ^ index as u64);
        let base_y = bottom + (index * SECTION_DIM) as i32;
        let edited = overlay & (1 << index) != 0;
        let filter = filtered & (1 << index) != 0;
        let bands = if filter { mask.bands[index] } else { 0 };
        let rows = if filter { mask.rows[index] } else { 0 };
        let offsets = if filter { mask.offsets[index] } else { 0 };
        // A band nibble covers all four Z quarters of one Y row. If a
        // filtered section has no cells in a sampled row, reject it before
        // the third draw; the roll is discarded on a miss either way.
        let skip_rows = filter && rows != u16::MAX;
        let mut sample = SectionSampler {
            world,
            registry,
            section,
            chunk_x: chunk.pos.x,
            chunk_z: chunk.pos.z,
            base_y,
            edited,
            lava_possible,
            hits: &mut *hits,
        };
        if skip_rows {
            // Each group of 16 offsets covers the same X columns. Fold
            // those four rows before the loop: an empty column needs no
            // further draws from this sample's private stream.
            let halves = offsets | (offsets >> 32);
            let columns = (halves | (halves >> 16)) as u16;
            for sample_index in 0..u64::from(speed) {
                let mut roll = Roll::new(mix(prefix ^ sample_index));
                let x = roll.below(16) as u8;
                if columns & (1 << x) == 0 {
                    continue;
                }
                let y = roll.below(16) as u8;
                if rows & (1 << y) == 0 {
                    continue;
                }
                let z = roll.below(16) as u8;
                if !candidate(bands, offsets, x, y, z) {
                    continue;
                }
                sample.at(roll, x, y, z);
            }
        } else {
            for sample_index in 0..u64::from(speed) {
                let mut roll = Roll::new(mix(prefix ^ sample_index));
                let x = roll.below(16) as u8;
                let y = roll.below(16) as u8;
                let z = roll.below(16) as u8;
                if filter && !candidate(bands, offsets, x, y, z) {
                    continue;
                }
                sample.at(roll, x, y, z);
            }
        }
    }
}

#[inline]
fn candidate(bands: u64, offsets: u64, x: u8, y: u8, z: u8) -> bool {
    (bands >> (y * 4 + z / 4)) & (offsets >> ((z % 4) * 16 + x)) & 1 != 0
}

/// One bit per possible Y row covered by the 64 candidate bands.
fn nonempty_rows(bands: u64) -> u16 {
    let mut rows = 0_u16;
    let mut rest = bands;
    while rest != 0 {
        let row = rest.trailing_zeros() / 4;
        rows |= 1 << row;
        rest &= !(0xF_u64 << (row * 4));
    }
    rows
}

/// One live birth staged by an egg hatch: mob type, position, health.
struct EggSpawn {
    type_id: u32,
    pos: [f64; 3],
    health: f32,
}

/// A hatched egg: block rewrites plus live births.
struct Hatch {
    cells: Vec<(BlockPos, u32)>,
    spawn: Vec<EggSpawn>,
}

/// Vanilla turtle-egg random tick: crack staging at night on sand
/// (hatch 0→1→2, then break into babies). Sniffer eggs and frogspawn use
/// the scheduled clock (crate::eggs).
fn egg_hatch(state: &TickState, at: BlockPos, id: u32, seed: u64) -> Option<Hatch> {
    let (cells, spawn) = state.registry.plant_rules().egg_hatch(
        state,
        at,
        id,
        seed,
        crate::natural_spawn::is_night(state.day_time),
    )?;
    let mut births = Vec::new();
    for (name, pos) in spawn {
        let type_id = state
            .registry
            .entity_types
            .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).ok()?)?;
        let health = state
            .registry
            .blueprint(type_id)
            .map_or(10.0, |blueprint| blueprint.params.max_health);
        births.push(EggSpawn {
            type_id,
            pos,
            health,
        });
    }
    Some(Hatch {
        cells: cells
            .into_iter()
            .map(|edit| (edit.pos, edit.new_state.0))
            .collect(),
        spawn: births,
    })
}

fn tick_cell(
    state: &TickState,
    at: BlockPos,
    id: u32,
    kind: Kind,
    roll: &mut Roll,
    out: &mut Vec<Change>,
) {
    let outcome = match kind {
        Kind::Crop => crop(state, at, id, roll),
        Kind::Farmland => Some(Outcome::Irrigate),
        Kind::Grass | Kind::Mycelium => grass(&state.world, &state.registry, id, at, roll),
        Kind::Ice | Kind::Snow => {
            let light = state
                .world
                .light_at(at.x, at.y, at.z)
                .map(|(_, block)| block);
            let dampening = if kind == Kind::Ice {
                state.registry.light.opacity(id).unwrap_or(0)
            } else {
                0
            };
            if light.is_some_and(|light| light > 11_u8.saturating_sub(dampening)) {
                if kind == Kind::Snow {
                    Some(Outcome::Pop)
                } else {
                    let next = if state.dimension.water_evaporates() {
                        state.registry.states.air
                    } else {
                        state.registry.states.water
                    };
                    Some(Outcome::Set(vec![(at, next)]))
                }
            } else {
                None
            }
        }
        Kind::Sapling => sapling(state, at, id, roll),
        Kind::Lava => {
            crate::fire::lava_tick(state, at, roll, |target| {
                out.push(Change {
                    at,
                    was: id,
                    outcome: Outcome::Lava(target),
                });
            });
            return;
        }
        Kind::Copper => {
            let gate = roll.below(u32::MAX);
            let scan = roll.below(u32::MAX);
            crate::copper::random_tick(state, at, id, gate, scan).map(Outcome::Set)
        }
        Kind::Mineral => {
            let seed = hash(&[roll.below(u32::MAX) as u64, state.tick]);
            if let Some(hatch) = egg_hatch(state, at, id, seed) {
                Some(Outcome::Hatch {
                    cells: hatch.cells,
                    spawn: hatch.spawn,
                })
            } else {
                state
                    .registry
                    .plant_rules()
                    .random_growth(state, at, id, seed)
                    .map(Outcome::Plants)
            }
        }
        Kind::Plant => {
            if is_block(&state.registry.blocks, id, "pitcher_crop") {
                if prop(&state.registry.blocks, id, "half") == Some("lower") {
                    crop(state, at, id, roll)
                } else {
                    None
                }
            } else if !can_stand(state, id, at) {
                // A random draw cannot pre-empt the vine's scheduled support check.
                (!is_block(&state.registry.blocks, id, "twisting_vines")).then_some(Outcome::Pop)
            } else {
                state
                    .registry
                    .plant_rules()
                    .random_growth(
                        state,
                        at,
                        id,
                        hash(&[roll.below(u32::MAX) as u64, state.tick]),
                    )
                    .map(Outcome::Plants)
            }
        }
        Kind::Leaves => {
            let stored = prop(&state.registry.blocks, id, "distance")
                .and_then(|value| value.parse::<u8>().ok());
            match crate::leaves::distance(state, at) {
                Some(distance) if stored == Some(distance) => (distance == 7
                    && prop(&state.registry.blocks, id, "persistent") == Some("false"))
                .then_some(Outcome::LeafDecay),
                _ => Some(Outcome::LeafRefresh),
            }
        }
        _ => None,
    };
    if let Some(outcome) = outcome {
        out.push(Change {
            at,
            was: id,
            outcome,
        });
    }
}

fn kind_at(state: &TickState, x: i32, y: i32, z: i32) -> Kind {
    kind_in(&state.world, &state.registry, x, y, z)
}

fn kind_in(
    world: &crate::world::ChunkWorld,
    registry: &crate::registry::CoreRegistry,
    x: i32,
    y: i32,
    z: i32,
) -> Kind {
    world
        .block_at(x, y, z)
        .map_or(Kind::Inert, |id| registry.farming.kind(id))
}

/// Vanilla `CropBlock.randomTick`: a crop off farmland pops; otherwise it
/// ages with chance `1 / (25 / growth speed + 1)` (beetroots a third of that).
fn crop(state: &TickState, at: BlockPos, id: u32, roll: &mut Roll) -> Option<Outcome> {
    if kind_at(state, at.x, at.y - 1, at.z) != Kind::Farmland {
        return Some(Outcome::Pop);
    }
    let blocks = &state.registry.blocks;
    let (age, max) = age_of(blocks, id)?;
    let torchflower = is_block(blocks, id, "torchflower_crop");
    let pitcher = is_block(blocks, id, "pitcher_crop");
    if (!torchflower && age >= max)
        || state
            .world
            .hydro
            .soil
            .get(BlockPos { y: at.y - 1, ..at })
            .is_none_or(|q| q < irrigation::STAGE)
        || state.raw_brightness(at.x, at.y, at.z) < 9
        || roll.below((25.0 / growth_speed(state, at, id)) as u32 + 1) != 0
        || (is_block(blocks, id, "beetroots") && roll.below(3) != 0)
        || (torchflower && roll.below(3) == 0)
    {
        return None;
    }
    let grown = if torchflower && age == max {
        blocks
            .by_name_and_props(
                &mc_data::Identifier::parse("minecraft:torchflower").ok()?,
                &[],
            )?
            .0
    } else {
        with_prop(blocks, id, "age", &(age + 1).to_string())?
    };
    let mut writes = vec![(at, grown)];
    if pitcher && age + 1 >= 3 {
        let above = BlockPos { y: at.y + 1, ..at };
        if !pitcher_space(state, above) {
            return None;
        }
        writes.push((above, with_prop(blocks, grown, "half", "upper")?));
    }
    Some(Outcome::Set(writes))
}

fn pitcher_space(state: &TickState, above: BlockPos) -> bool {
    let blocks = &state.registry.blocks;
    state
        .world
        .block_at(above.x, above.y, above.z)
        .is_some_and(|id| {
            id == state.registry.states.air
                || (is_block(blocks, id, "pitcher_crop")
                    && prop(blocks, id, "half") == Some("upper"))
        })
}

/// Vanilla `CropBlock.getGrowthSpeed`: farmland under and around the crop
/// speeds it (more when wet), a same-crop neighbour pattern halves it.
fn growth_speed(state: &TickState, at: BlockPos, crop: u32) -> f32 {
    let farming = &state.registry.farming;
    let mut speed = 1.0;
    for dx in -1..=1 {
        for dz in -1..=1 {
            let mut gain = match state.world.block_at(at.x + dx, at.y - 1, at.z + dz) {
                Some(id) if farming.kind(id) == Kind::Farmland => {
                    let bed = BlockPos {
                        x: at.x + dx,
                        y: at.y - 1,
                        z: at.z + dz,
                    };
                    if state.world.hydro.soil.get(bed).is_some() {
                        3.0
                    } else {
                        1.0
                    }
                }
                _ => 0.0,
            };
            if dx != 0 || dz != 0 {
                gain /= 4.0;
            }
            speed += gain;
        }
    }
    let same = |dx: i32, dz: i32| {
        state
            .world
            .block_at(at.x + dx, at.y, at.z + dz)
            .is_some_and(|id| same_block(&state.registry.blocks, id, crop))
    };
    let along_x = same(-1, 0) || same(1, 0);
    let along_z = same(0, -1) || same(0, 1);
    let diagonal = same(-1, -1) || same(1, -1) || same(-1, 1) || same(1, 1);
    if (along_x && along_z) || diagonal {
        speed /= 2.0;
    }
    speed
}

/// Cover checks are also used by the event-driven neighbor settlement.
pub(crate) fn covered_farmland(state: &TickState, at: BlockPos, id: u32) -> bool {
    if state.registry.farming.kind(id) != Kind::Farmland {
        return false;
    }
    state
        .world
        .block_at(at.x, at.y + 1, at.z)
        .is_some_and(|above| {
            state.registry.materials.classify(above).is_solid()
                && !is_block(&state.registry.blocks, above, "pitcher_crop")
                && !prop(&state.registry.blocks, above, "facing").is_some_and(|_| {
                    state
                        .registry
                        .blocks
                        .by_id(BlockStateId(above))
                        .is_some_and(|block| block.block.id.path().ends_with("_fence_gate"))
                })
        })
}

/// Grass and mycelium share survival/light rules, preserving their own family.
/// Reads only the world and the registry so the sampling pool can run it.
fn grass(
    world: &crate::world::ChunkWorld,
    registry: &crate::registry::CoreRegistry,
    source: u32,
    at: BlockPos,
    roll: &mut Roll,
) -> Option<Outcome> {
    if world
        .block_at(at.x, at.y + 1, at.z)
        .is_some_and(|above| soil::grass_cover(registry, above) == soil::GrassCover::Buried)
    {
        return Some(Outcome::Set(vec![(at, registry.states.dirt)]));
    }
    // The brightness threshold is for spreading, never for survival.
    if world
        .light_at(at.x, at.y + 1, at.z)
        .map_or(0, |(sky, block)| sky.max(block))
        < 9
    {
        return None;
    }
    let mut cells = Vec::new();
    for _ in 0..4 {
        let target = BlockPos {
            x: at.x + roll.below(3) as i32 - 1,
            y: at.y + roll.below(5) as i32 - 3,
            z: at.z + roll.below(3) as i32 - 1,
        };
        if kind_in(world, registry, target.x, target.y, target.z) == Kind::Dirt
            && let Some(above) = world.block_at(target.x, target.y + 1, target.z)
            && soil::grass_cover(registry, above) == soil::GrassCover::Open
        {
            cells.push((target, soil::snowy_state(registry, source, above)));
        }
    }
    (!cells.is_empty()).then_some(Outcome::Set(cells))
}

/// Vanilla `SaplingBlock.randomTick`: a one in seven chance to advance the
/// stage, and a sapling already at stage 1 grows its tree.
fn sapling(state: &TickState, at: BlockPos, id: u32, roll: &mut Roll) -> Option<Outcome> {
    if !can_stand(state, id, at) {
        return Some(Outcome::Pop);
    }
    if state.brightness(at.x, at.y + 1, at.z) < 9 || roll.below(7) != 0 {
        return None;
    }
    state
        .registry
        .plant_rules()
        .random_growth(
            state,
            at,
            id,
            hash(&[roll.below(u32::MAX) as u64, state.tick]),
        )
        .map(Outcome::Plants)
}

/// `(age, max age)` of a crop state.
pub(crate) fn age_of(blocks: &BlockRegistry, state: u32) -> Option<(u32, u32)> {
    let age = prop(blocks, state, "age")?.parse().ok()?;
    let values = &blocks
        .by_id(BlockStateId(state))?
        .block
        .properties
        .iter()
        .find(|(key, _)| key == "age")?
        .1;
    Some((age, u32::try_from(values.len()).ok()?.checked_sub(1)?))
}

fn is_block(blocks: &BlockRegistry, state: u32, path: &str) -> bool {
    blocks
        .by_id(BlockStateId(state))
        .is_some_and(|state| state.block.id.path() == path)
}

fn same_block(blocks: &BlockRegistry, a: u32, b: u32) -> bool {
    let raw = |id| {
        blocks
            .by_id(BlockStateId(id))
            .map(|state| state.block.raw_id)
    };
    raw(a).is_some() && raw(a) == raw(b)
}

#[cfg(test)]
#[path = "farming_cache_tests.rs"]
mod cache_tests;

#[cfg(test)]
#[path = "farming_environment_tests.rs"]
mod environment_tests;
