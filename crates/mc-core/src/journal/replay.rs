//! Replay reducer: batch images, chunk clocks and entity state images.

use super::*;
use mc_data::block_entity_kinds::BlockEntityKind;

/// Replayed state: absolute post-images keyed by domain.
#[derive(Debug, Default)]
pub struct Replay {
    pub dimensions: BTreeMap<crate::dimensions::Dimension, Box<Replay>>,
    pub(crate) plugins: crate::plugin::PluginState,
    /// Block post-images.
    pub blocks: BTreeMap<(i32, i32, i32), u32>,
    pub(crate) crop_yields: BTreeMap<(i32, i32, i32), bool>,
    /// Player post-images by uuid string.
    pub players: BTreeMap<String, ReplayPlayer>,
    /// Block-entity post-images by block position.
    pub block_entities: BTreeMap<(i32, i32, i32), ReplayBlockEntity>,
    /// Typed base removals are distinct from clearing opaque NBT alone.
    /// A later slot or opaque image is applied on top of this cleared base.
    pub(crate) removed_containers: BTreeSet<(i32, i32, i32)>,
    /// A superseded full postimage can prove that an unopened chest had
    /// already been materialized, even if a later edit restores its seed.
    pub(crate) prior_loot: BTreeMap<(i32, i32, i32), Option<LootSource>>,
    /// Only the first block write at a cell can need its native predecessor.
    pub(crate) prior_owner_blocks: BTreeMap<(i32, i32, i32), OwnerTransition>,
    /// First container block post-image in this WAL tail, before later edits.
    pub(crate) first_blocks: BTreeMap<(i32, i32, i32), u32>,
    pub opaque_block_entities: BTreeMap<(i32, i32, i32), Option<Vec<u8>>>,
    /// Entity post-images by wire id.
    pub entities: BTreeMap<i32, ReplayEntity>,
    /// Wire ids whose record the WAL tail or a clock projection moved past its
    /// stored checkpoint row; recovery marks them for the next checkpoint.
    pub(crate) entity_changes: BTreeSet<i32>,
    /// UUIDs of records the WAL tail removed; recovery logs them as removals.
    pub(crate) entity_removals: Vec<String>,
    /// Ticket post-images by owner: centre, (tick, radius).
    pub tickets: BTreeMap<String, ([i32; 2], (u64, i32))>,
    /// Latest scoreboard image, including an empty-board reset.
    pub scoreboard: Option<crate::scoreboard::Scoreboard>,
    pub command_storage: Option<Vec<u8>>,
    pub saved_maps: BTreeMap<i32, Arc<crate::maps::SavedMap>>,
    /// Latest bossbar image (named-NBT bytes), including an empty-registry reset.
    pub bossbars: Option<Vec<u8>>,
    pub end_fight: Option<crate::end_fight::Fight>,
    pub raids: Option<crate::raids::Raids>,
    pub wandering_trader: Option<crate::mob_lanes::TraderSpawner>,
    pub scheduled_functions: Vec<(u64, String)>,
    pub datapack_selection: Option<crate::datapacks::Selection>,
    pub generated_entity_claims: std::collections::BTreeSet<String>,
    pub block_ticks: crate::block_ticks::BlockTicksImage,
    pub fluid_ticks: crate::fluids::FluidTicksImage,
    /// None only for a newly created world before its first capture.
    pub(crate) hydro: Option<crate::fluids::hydro::Hydrology>,
    /// In-progress scheduler index, private to the streamed recovery.
    pub(crate) fluid_tail: fluid_ticks::Tail,
    pub inhabited_time: BTreeMap<[i32; 2], InhabitedTimeImage>,
    /// 001 slice0 per-chunk catch-up debt (authority, active-only clock).
    pub sim_debt: BTreeMap<[i32; 2], SimDebtImage>,
    /// Transient cumulative active time while folding the existing debt images.
    pub(crate) simulation_clocks: BTreeMap<[i32; 2], ReplayChunkClock>,
    pub climate: Option<crate::weather::ClimateImage>,
    /// Test-only wrapper history; production recovery shares one root clock.
    #[cfg(test)]
    pub(crate) game_clock: Option<ReplayGameClock>,
    pub(crate) clock_fault: Option<String>,
    pub(crate) recovered_held_ticks: u64,
    pub(crate) sim_debt_anchored_since: Option<u64>,
    pub border: crate::command_border::Border,
    pub difficulty: mc_survival::Difficulty,
    pub default_game_mode: crate::commands::GameMode,
    pub gamerules: BTreeMap<String, String>,
    /// Domain-owned settlement and migration post-images for this dimension.
    pub settlement_tail: crate::settlements::persistence::Tail,
    /// Checkpoint row or latest full WAL image; read it through
    /// `battle::persistence::image`, which applies the later patches.
    pub(crate) battle: Option<Arc<String>>,
    pub(crate) battle_tail: crate::battle::persistence::Tail,
    pub(crate) battle_fault: Option<String>,
    /// A compact entity post-image (`EntityAppearance`/`ProjectileFlight`) met
    /// without the full image it is a delta of. Recovery reports it before
    /// applying anything: a tail that lost its base must not be served.
    pub(crate) entity_fault: Option<String>,
    /// Ids with an `Entity` image in this fold, i.e. the records a compact
    /// record may be a delta of. A checkpoint populates `entities` without
    /// proving an image, so existence there is not enough (committee F1).
    pub(crate) tail_images: std::collections::HashSet<i32>,
    /// Block-log checkpoint table rows.
    pub block_log: Vec<crate::block_log::Delta>,
    /// Recovered WAL tail, which must be persisted before the WAL is pruned.
    pub(crate) block_log_tail: Vec<crate::block_log::Delta>,
    /// Durable boundary before folding any batches, shared by all dimensions.
    pub(crate) checkpoint_tick: u64,
    /// Highest tick seen.
    pub tick: u64,
}

/// An old WAL can omit a removal. Until the preceding family is known,
/// newer slot and NBT images supersede the two halves independently.
#[derive(Debug)]
pub(crate) struct OwnerTransition {
    state: u32,
    retire_slots: bool,
    retire_nbt: bool,
}

fn chest_kind(
    blocks: &mc_world::BlockRegistry,
    state: mc_world::BlockStateId,
) -> Option<BlockEntityKind> {
    let block = blocks.by_id(state)?;
    BlockEntityKind::for_block(block.block.id.path()).filter(|kind| {
        matches!(
            kind,
            BlockEntityKind::Chest | BlockEntityKind::TrappedChest | BlockEntityKind::Barrel
        )
    })
}

type LootSource = (String, i64);

fn loot_source(fields: &[(String, mc_nbt::Tag)]) -> Option<(&str, i64)> {
    use mc_data::item_nbt::field;
    use mc_nbt::Tag;
    let Tag::String(table) = field(fields, "LootTable")? else {
        return None;
    };
    // The checkpoint encoder omits seed zero. An explicit 0L in a /data
    // postimage therefore changed the source, even on a zero-seed chest.
    let seed = match field(fields, "LootTableSeed") {
        None => 0,
        Some(Tag::Long(value)) if *value != 0 => *value,
        _ => return None,
    };
    field(fields, "Items")
        .is_none()
        .then_some((table.as_str(), seed))
}

impl Replay {
    // Only the final image is installed. Fold earlier images down to one
    // common source per chest; None means the seal was broken in this tail.
    fn superseded_nbt(&mut self, cell: (i32, i32, i32), bytes: &[u8]) {
        use mc_nbt::Tag;
        if self.checkpoint_tick == 0
            || self.block_entities.contains_key(&cell)
            || self.removed_containers.contains(&cell)
            || matches!(self.prior_loot.get(&cell), Some(None))
        {
            return;
        }
        let Ok(Tag::Compound(fields)) = mc_nbt::read_network(&mut &*bytes) else {
            return;
        };
        let Some(Tag::String(id)) = mc_data::item_nbt::field(&fields, "id") else {
            return;
        };
        if ![
            BlockEntityKind::Chest,
            BlockEntityKind::TrappedChest,
            BlockEntityKind::Barrel,
        ]
        .iter()
        .any(|kind| kind.vanilla_id() == id)
        {
            return;
        }
        let source = loot_source(&fields);
        self.prior_loot
            .entry(cell)
            .and_modify(|previous| {
                if previous.as_ref().map(|(id, seed)| (id.as_str(), *seed)) != source {
                    *previous = None;
                }
            })
            .or_insert_with(|| source.map(|(id, seed)| (id.to_owned(), seed)));
    }

    /// Live recovery and Anvil export must project the same owner onto the
    /// final block. A name-only image isn't an inventory replacement.
    pub fn apply_opaque_block_entity(
        &self,
        chunk: &mut mc_world::Chunk,
        pos: BlockPos,
        bytes: Option<Vec<u8>>,
        registry: &crate::registry::CoreRegistry,
    ) -> Result<(), CoreError> {
        use mc_nbt::Tag;
        let cell = (pos.x, pos.y, pos.z);
        if self.removed_containers.contains(&cell) {
            chunk.chests.remove(&pos);
        }
        if let Some(nbt) = &bytes {
            let storage = |error: String| {
                CoreError::Storage(format!("storage block entity at {cell:?}: {error}"))
            };
            let Tag::Compound(fields) = mc_nbt::read_network(&mut nbt.as_slice())
                .map_err(|error| storage(error.to_string()))?
            else {
                return Err(storage("expected compound".into()));
            };
            mc_data::storage_blocks::validate(&fields, &registry.items).map_err(storage)?;
            if !self.block_entities.contains_key(&cell)
                && let Some(kind) = chunk
                    .get_block(
                        pos.x.rem_euclid(16) as u8,
                        pos.y,
                        pos.z.rem_euclid(16) as u8,
                    )
                    .and_then(|id| chest_kind(&registry.blocks, id))
                && let Some(Tag::String(id)) = mc_data::item_nbt::field(&fields, "id")
                && id == kind.vanilla_id()
            {
                self.restore_chest_inventory(chunk, pos, fields, &registry.items)
                    .map_err(storage)?;
            }
        }
        crate::world::ChunkWorld::write_opaque(chunk, pos, bytes);
        Ok(())
    }

    // After pruning the only slot image, older writers could omit an
    // unchanged inventory but retain a command's intermediate NBT. Even a
    // clean column can have had an implicit empty owner: a player opened a
    // bare chest, or an empty hopper probed a sealed one.
    fn restore_chest_inventory(
        &self,
        chunk: &mut mc_world::Chunk,
        pos: BlockPos,
        mut fields: Vec<(String, mc_nbt::Tag)>,
        registry: &mc_data::items::ItemRegistry,
    ) -> Result<(), String> {
        use mc_data::item_nbt::field;
        let items = field(&fields, "Items").is_some();
        let cell = (pos.x, pos.y, pos.z);
        if self.checkpoint_tick != 0 && !self.removed_containers.contains(&cell) {
            // /data wrote a full chest image. Even a rename retains the table;
            // removing it at seed zero leaves just id and coordinates.
            let Some(saved) = chunk.chests.get_mut(&pos) else {
                if items || field(&fields, "LootTable").is_some() {
                    chunk.chests.insert(pos, Default::default());
                }
                return Ok(());
            };
            if let Some(original) = &saved.loot_table {
                let same = loot_source(&fields) == Some((original.as_str(), saved.loot_seed));
                let unchanged = self.prior_loot.get(&cell).is_none_or(|earlier| {
                    earlier.as_ref().is_some_and(|(table, seed)| {
                        table == original.as_str() && *seed == saved.loot_seed
                    })
                });
                if !same || !unchanged {
                    saved.loot_table = None;
                    saved.loot_seed = 0;
                }
            }
            return Ok(());
        }
        if !items && field(&fields, "LootTable").is_none() {
            return Ok(());
        }
        // A materialized list, even empty, takes precedence over residual
        // loot tags on an old /data image.
        if items {
            fields.retain(|(key, _)| !matches!(key.as_str(), "LootTable" | "LootTableSeed"));
        }
        let chest = mc_world::anvil::chunk_nbt::decode_chest(&fields, registry)
            .map_err(|error| error.to_string())?;
        chunk.chests.insert(pos, chest);
        Ok(())
    }

    pub(crate) fn retire_replaced(
        &mut self,
        blocks: &mc_world::BlockRegistry,
        cell: (i32, i32, i32),
        previous: u32,
        transition: OwnerTransition,
    ) {
        if crate::world::ChunkWorld::same_storage_family(blocks, previous, transition.state) {
            return;
        }
        self.prior_owner_blocks.remove(&cell);
        self.prior_loot.remove(&cell);
        self.removed_containers.insert(cell);
        if transition.retire_slots {
            self.block_entities.remove(&cell);
        }
        if transition.retire_nbt {
            self.opaque_block_entities.insert(cell, None);
        }
    }
}

#[derive(Debug)]
pub(crate) struct ReplayChunkClock {
    pub(super) points: Vec<ReplayClockPoint>,
}

#[derive(Debug)]
pub(super) struct ReplayClockPoint {
    pub(super) tick: u64,
    pub(super) elapsed: u64,
    pub(super) active: bool,
}

impl ReplayChunkClock {
    pub(super) fn new(tick: u64, active: bool) -> Self {
        Self {
            points: vec![ReplayClockPoint {
                tick,
                elapsed: 0,
                active,
            }],
        }
    }

    pub(super) fn through(&self, tick: u64, game: &ReplayGameClock) -> u64 {
        let index = self.points.partition_point(|point| point.tick <= tick);
        let Some(point) = index.checked_sub(1).map(|index| &self.points[index]) else {
            return 0;
        };
        point.elapsed
            + if point.active {
                game.between(point.tick, tick)
            } else {
                0
            }
    }

    pub(super) fn between(&self, from: u64, to: u64, game: &ReplayGameClock) -> u64 {
        self.through(to, game)
            .saturating_sub(self.through(from, game))
    }

    pub(super) fn observe(&mut self, image: SimDebtImage, game: &ReplayGameClock) {
        if self
            .points
            .last()
            .is_some_and(|point| point.active == image.active)
        {
            return;
        }
        // Inactive images may be drained later than the actual exit. Their
        // last simulated tick, not their publication tick, closes the interval.
        let tick = if image.active {
            image.tick
        } else {
            image.tick.min(image.last_sim.saturating_add(1))
        };
        let elapsed = if image.active {
            self.through(tick.saturating_sub(1), game) + game.between(tick.saturating_sub(1), tick)
        } else {
            self.through(image.last_sim, game)
        };
        self.points.push(ReplayClockPoint {
            tick,
            elapsed,
            active: image.active,
        });
    }

    /// Advance `villager` over the active intervals of `from..to`; returns
    /// whether any interval applied.
    pub(super) fn advance_villager(
        &self,
        villager: &mut crate::villager::VillagerState,
        from: u64,
        to: u64,
        game: &ReplayGameClock,
    ) -> bool {
        let mut advanced = false;
        for (index, point) in self.points.iter().enumerate() {
            if !point.active {
                continue;
            }
            let start = from.max(point.tick.saturating_sub(1));
            let end = self
                .points
                .get(index + 1)
                .map_or(to, |next| to.min(next.tick.saturating_sub(1)));
            if start < end {
                game.running_intervals(start, end, |first, last| {
                    crate::villager::persistence::advance_running_clocks(
                        villager,
                        game.last_running_at(first),
                        first + 1,
                        last,
                    );
                    advanced = true;
                });
            }
        }
        advanced
    }
}

pub(super) fn replay_entity_chunk(pos: [f64; 3]) -> [i32; 2] {
    [
        (pos[0].floor() as i32).div_euclid(16),
        (pos[2].floor() as i32).div_euclid(16),
    ]
}

/// Advance one replayed entity's state and villager clocks from its chunk's
/// simulation clock up to `tick`, then refresh the fields derived from them.
/// Returns the elapsed active ticks the caller still needs for the lifetime age.
fn advance_entity_clocks(
    record: &mut ReplayEntity,
    clocks: &BTreeMap<[i32; 2], ReplayChunkClock>,
    tick: u64,
    game: &ReplayGameClock,
) -> u64 {
    let clock = clocks.get(&replay_entity_chunk(record.pos));
    let elapsed = clock.map_or(0, |clock| clock.between(record.tick, tick, game));
    record
        .state
        .advance_clocks(record.type_id, record.appearance.baby, elapsed);
    if let Some(villager) = &mut record.villager
        && let Some(clock) = clock
    {
        clock.advance_villager(villager, record.tick, tick, game);
    }
    record.breed_cooldown = record.state.breed_cooldown;
    advance_item_pickup_delay(record, elapsed);
    elapsed
}

fn advance_item_pickup_delay(record: &mut ReplayEntity, elapsed: u64) {
    if record.item.is_some() && record.pickup_delay != crate::entities::PICKUP_DELAY_NEVER {
        record.pickup_delay = record
            .pickup_delay
            .saturating_sub(elapsed.min(u64::from(u32::MAX)) as u32);
    }
}

/// One replayed entity record. Ordinary intra-chunk mob motion is checkpoint
/// durable; crossing images advance the position for chunk clock attribution.
/// Projectile images also advance motion with retained custody/payload,
/// preventing a replay from rewinding a missile across an already committed hit.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReplayEntity {
    pub uuid: String,
    pub type_id: u32,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub ground: bool,
    pub health: f32,
    pub alive: bool,
    pub age: u32,
    pub breed_cooldown: u32,
    pub pickup_delay: u32,
    pub item: Option<mc_data::ItemStack>,
    pub appearance: EntityAppearanceImage,
    #[serde(default)]
    pub active_effects: crate::effects::ActiveEffects,
    #[serde(
        default,
        deserialize_with = "super::deserialize_optional_villager_image"
    )]
    pub villager: Option<Box<crate::villager::VillagerState>>,
    #[serde(default)]
    pub state: EntityStateImage,
    #[serde(
        default,
        deserialize_with = "super::deserialize_optional_projectile_image"
    )]
    pub projectile: Option<Box<crate::projectiles::ProjectileState>>,
    pub tick: u64,
}

/// Native living state shared by full birth images and compact timer updates.
/// Nonplayer protection deadlines are durable; player joins/respawns rearm
/// protection separately. Attack cooldowns, hurt windows, horizontal impulses
/// and combat credit intentionally remain restart-local.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EntityStateImage {
    /// Native allegiance; absent on disk for unaffiliated entities.
    #[serde(skip_serializing_if = "unaffiliated")]
    pub faction: u16,
    /// Original named NBT compound; typed checkpoint fields override these keys.
    pub opaque_entity_fields: Vec<u8>,
    /// Lifetime age at this image's journal tick; not an age-only dirty key.
    pub age: u32,
    pub protected_until: u64,
    pub persistent: bool,
    /// Checkpoint-durable idle/despawn counter; never a WAL dirty key by itself.
    pub no_action_time: u32,
    pub air_supply: i32,
    pub burn_ticks: u32,
    pub love: u32,
    pub breed_cooldown: u32,
    pub entity_life: crate::entity_life::EntityLifeState,
    pub loot: crate::entity_loot::EntityLootState,
    pub controls: crate::entity_controls::Controls,
    pub falling: Option<crate::falling::FallingState>,
    pub tnt: Option<crate::tnt::PrimedTntState>,
    #[serde(deserialize_with = "crate::special_mobs::persistence::deserialize")]
    pub special_mob: Option<Box<crate::special_mobs::Retained>>,
    #[serde(deserialize_with = "crate::bees::deserialize")]
    pub bee: Option<Box<crate::bees::BeeState>>,
    #[serde(deserialize_with = "crate::allay::deserialize")]
    pub allay: Option<Box<crate::allay::AllayState>>,
}

impl Default for EntityStateImage {
    fn default() -> Self {
        Self {
            faction: 0,
            age: 0,
            opaque_entity_fields: Vec::new(),
            protected_until: 0,
            persistent: false,
            no_action_time: 0,
            air_supply: 300,
            burn_ticks: 0,
            love: 0,
            breed_cooldown: 0,
            entity_life: Default::default(),
            loot: Default::default(),
            controls: Default::default(),
            falling: None,
            tnt: None,
            special_mob: None,
            bee: None,
            allay: None,
        }
    }
}

impl EntityStateImage {
    pub(crate) fn from_row(body: &crate::entities::Body, row: &crate::entities::ColdRow) -> Self {
        Self {
            faction: body.faction,
            age: row.age,
            opaque_entity_fields: row.opaque_entity_fields.clone(),
            protected_until: row.protected_until,
            persistent: row.persistent,
            no_action_time: row.no_action_time,
            air_supply: body.air_supply,
            burn_ticks: body.burn_ticks,
            love: row.love,
            breed_cooldown: row.breed_cooldown,
            entity_life: row.entity_life.clone(),
            loot: row.loot.clone(),
            controls: row.controls,
            falling: row.falling,
            tnt: row.tnt,
            special_mob: row.special_mob.clone(),
            bee: row.bee.clone(),
            allay: row.allay.clone(),
        }
    }

    /// Deterministic lifecycle clocks are derived from batch ticks. Feeding,
    /// age-lock changes, egg resets and all other events still differ from the
    /// projection and retain an absolute image; random intervals are not replayed.
    pub(crate) fn advance_clocks(&mut self, type_id: u32, baby: bool, elapsed: u64) {
        let elapsed = elapsed.min(u64::from(u32::MAX)) as u32;
        if !self.controls.no_ai
            && let Some(drowning) = &mut self.entity_life.drowning
        {
            drowning.advance(u64::from(elapsed));
        }
        self.breed_cooldown = self.breed_cooldown.saturating_sub(elapsed);
        self.love = self.love.saturating_sub(elapsed);
        if self.entity_life.child_ticks > 0 && !self.entity_life.age_lock.locked {
            self.entity_life.child_ticks = self.entity_life.child_ticks.saturating_sub(elapsed);
            self.love = 0;
        }
        if !self.entity_life.age_lock.locked
            && mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
                .is_some_and(|contract| contract.name == "minecraft:tadpole")
        {
            self.entity_life.age_lock.tadpole_age = self
                .entity_life
                .age_lock
                .tadpole_age
                .saturating_add(elapsed);
        }
        if self.entity_life.harvest_ticks != 0
            && self.entity_life.child_ticks == 0
            && !baby
            && mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
                .is_some_and(|contract| contract.name == "minecraft:chicken")
        {
            self.entity_life.harvest_ticks = self.entity_life.harvest_ticks.saturating_sub(elapsed);
        }
    }

    /// Whether [`Self::advance_clocks`] can change this image over time.
    /// Live lifecycle clocks advance the same projection without dirty marks;
    /// stopped (dead) rows need rechecks while their image remains sensitive.
    /// Keep in step with `advance_clocks`.
    pub(crate) fn clock_sensitive(&self, type_id: u32, baby: bool) -> bool {
        let life = &self.entity_life;
        let named = |name: &str| {
            mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
                .is_some_and(|contract| contract.name == name)
        };
        self.breed_cooldown > 0
            || (life.drowning.as_ref().is_some_and(|clock| clock.immersed) && !self.controls.no_ai)
            || self.love > 0
            || (life.child_ticks > 0 && !life.age_lock.locked)
            || (!life.age_lock.locked && named("minecraft:tadpole"))
            || (life.harvest_ticks != 0
                && life.child_ticks == 0
                && !baby
                && named("minecraft:chicken"))
    }

    pub(crate) fn matches(
        &self,
        body: &crate::entities::Body,
        row: &crate::entities::ColdRow,
    ) -> bool {
        self.protected_until == row.protected_until
            && self.faction == body.faction
            && self.persistent == row.persistent
            && self.air_supply == body.air_supply
            && self.burn_ticks == body.burn_ticks
            && self.love == row.love
            && self.breed_cooldown == row.breed_cooldown
            && self.entity_life == row.entity_life
            && self.loot == row.loot
            && self.controls.journal_eq(&row.controls)
            && self.falling == row.falling
            && self.tnt == row.tnt
            && self.special_mob.as_deref() == row.special_mob.as_deref()
            && self.bee.as_deref() == row.bee.as_deref()
            && self.allay.as_deref() == row.allay.as_deref()
            && self.opaque_entity_fields == row.opaque_entity_fields
    }

    pub(crate) fn from_record(
        registry: &crate::registry::CoreRegistry,
        record: &mc_data::entity_nbt::VanillaEntity,
    ) -> Result<Self, CoreError> {
        if record.id == "minecraft:armor_stand" {
            crate::armor_stand::validate_fields(&record.extra_fields)?;
        }
        let ageable = registry
            .entity_type_id(&record.id)
            .and_then(|id| registry.blueprint(id))
            .is_some_and(|blueprint| {
                blueprint.capabilities.ageable
                    || blueprint
                        .goals
                        .iter()
                        .any(|goal| goal.kind == mc_blueprint::GoalKind::Breed)
            });
        let (entity_life, love) = crate::entity_life::from_record(record, ageable);
        let mut image = Self {
            age: if ageable {
                0
            } else if record.age == i32::from(i16::MIN)
                && registry.entity_type_id(&record.id) == Some(registry.item_type_id)
            {
                crate::entities::ITEM_AGE_NEVER
            } else {
                record.age.max(0) as u32
            },
            entity_life,
            love,
            breed_cooldown: record
                .breed_cooldown
                .max(if ageable { record.age.max(0) } else { 0 })
                as u32,
            loot: crate::entity_loot::from_fields(&record.extra_fields)?,
            falling: crate::falling::from_record(record, registry).map_err(CoreError::Storage)?,
            tnt: crate::tnt::from_record(registry, record)?,
            special_mob: crate::special_mobs::persistence::from_record(record)?.map(Box::new),
            bee: crate::bees::from_record(record)?.map(Box::new),
            allay: crate::allay::from_record(&registry.items, record)?.map(Box::new),
            ..Default::default()
        };
        if registry
            .entity_type_id(&record.id)
            .and_then(|id| registry.blueprint(id))
            .is_some_and(|blueprint| blueprint.capabilities.drowns_to.is_some())
        {
            image.entity_life.drowning = crate::entity_life::drowning::from_record(record)?;
        }
        crate::mounts::persistence::from_fields(
            &mut image.entity_life,
            &record.id,
            &record.extra_fields,
        )?;
        // Live image loading and replay share this capacity bound. Replay
        // separately checks rider identity uniqueness and passenger eligibility.
        let capacity = registry
            .entity_type_id(&record.id)
            .map_or(1, crate::mounts::seat_capacity);
        if image.entity_life.mount.riders.len() > capacity {
            return Err(CoreError::Storage(format!(
                "krasnokamen:Riders: {} riders exceed the seat capacity {capacity} of {}",
                image.entity_life.mount.riders.len(),
                record.id
            )));
        }
        crate::mounts::persistence::cargo_from_record(
            &mut image.entity_life.mount,
            &registry.items,
            record,
        )?;
        image.entity_life.age_lock = crate::golden_dandelion::from_fields(&record.extra_fields)?;
        if record.id == "minecraft:tadpole" {
            image.entity_life.age_lock.tadpole_age = u32::try_from(record.age).map_err(|_| {
                CoreError::Storage("tadpole Age: expected nonnegative TAG_Int".into())
            })?;
        }
        image.entity_life.portal = crate::portals::from_fields(&record.extra_fields)?;
        image.entity_life.vehicle = crate::vehicles::from_record(registry, record)?.map(Box::new);
        image.entity_life.dolphin = crate::dolphin::from_record(record)?;
        image.entity_life.sniffer = crate::sniffer::from_record(record)?;
        crate::entity_loot::extra_equipment_from_fields(
            &registry.items,
            &record.extra_fields,
            &mut image.loot,
        )?;
        for (key, tag) in &record.extra_fields {
            match (key.as_str(), tag) {
                ("krasnokamen:Faction", mc_nbt::Tag::Int(value)) => {
                    image.faction = u16::try_from(*value).map_err(|_| {
                        CoreError::Storage("krasnokamen:Faction: expected u16".into())
                    })?;
                }
                ("krasnokamen:Faction", _) => {
                    return Err(CoreError::Storage(
                        "krasnokamen:Faction: expected int".into(),
                    ));
                }
                ("CustomNameVisible", mc_nbt::Tag::Byte(_)) => {}
                ("CustomNameVisible", _) => {
                    return Err(CoreError::Storage(
                        "CustomNameVisible: expected byte".into(),
                    ));
                }
                ("krasnokamen:LifetimeAge", mc_nbt::Tag::Long(value)) => {
                    image.age = u32::try_from(*value).map_err(|_| {
                        CoreError::Storage("krasnokamen:LifetimeAge: expected u32".into())
                    })?;
                }
                ("krasnokamen:LifetimeAge", _) => {
                    return Err(CoreError::Storage(
                        "krasnokamen:LifetimeAge: expected long".into(),
                    ));
                }
                ("krasnokamen:ProtectedUntil", mc_nbt::Tag::Long(value)) => {
                    image.protected_until = *value as u64;
                }
                ("krasnokamen:ProtectedUntil", _) => {
                    return Err(CoreError::Storage(
                        "krasnokamen:ProtectedUntil: expected long".into(),
                    ));
                }
                ("PersistenceRequired", mc_nbt::Tag::Byte(value)) => image.persistent = *value != 0,
                ("krasnokamen:NoActionTime", mc_nbt::Tag::Long(value)) => {
                    image.no_action_time = u32::try_from(*value)
                        .map_err(|_| CoreError::Storage("invalid entity idle timer".into()))?;
                }
                ("Air", mc_nbt::Tag::Short(value)) => image.air_supply = i32::from(*value),
                ("Air", mc_nbt::Tag::Int(value)) => image.air_supply = *value,
                ("Fire", mc_nbt::Tag::Short(value)) => image.burn_ticks = (*value).max(0) as u32,
                _ => {}
            }
        }
        image.controls = crate::entity_controls::Controls::from_fields(&record.extra_fields)?;
        // Keep only fields outside runtime authority. In particular optional
        // typed fields must not be resurrected after their resident value clears.
        let mut owned = image.to_fields(&registry.blocks);
        if let Some(allay) = &image.allay {
            owned.extend(crate::allay::to_fields(allay, &registry.items));
        }
        if let Some(vehicle) = &image.entity_life.vehicle {
            owned.extend(crate::vehicles::to_fields(vehicle, &registry.items));
        }
        let projectile_kind = crate::projectiles::ProjectileKind::from_name(&record.id);
        let villager = matches!(
            record.id.as_str(),
            "minecraft:villager" | "minecraft:zombie_villager" | "minecraft:wandering_trader"
        );
        let mut retained: Vec<_> = record
            .extra_fields
            .iter()
            .filter(|(key, value)| {
                !(owned.iter().any(|(typed, _)| typed == key)
                    || projectile_kind
                        .is_some_and(|kind| crate::projectiles::persistence::owns_field(kind, key))
                    || villager && crate::villager::persistence::owns_field(key)
                    || key == "IsBaby" && crate::entity_life::uses_is_baby(&record.id)
                    || record.id == mc_data::entity_types::HORSE
                        && key == "Variant"
                        && matches!(value, mc_nbt::Tag::Int(_))
                    || record.id == "minecraft:frog" && key == "krasnokamen:FrogPregnant"
                    || image.entity_life.vehicle.is_some() && key == "Items"
                    || crate::mounts::persistence::owns_cargo_field(&record.id, key)
                    || matches!(
                        key.as_str(),
                        "CustomName"
                            | "CustomNameVisible"
                            | "krasnokamen:Faction"
                            | "equipment"
                            | "RaidId"
                            | "Wave"
                            | "CanJoinRaid"
                            | "DragonPhase"
                            | "DragonDeathTime"
                            | "ShowBottom"
                            | "beam_target"
                    ))
            })
            .cloned()
            .collect();
        crate::command_tag::normalize_fields(&mut retained).map_err(CoreError::Storage)?;
        if !retained.is_empty() {
            mc_nbt::write_named(
                &mut image.opaque_entity_fields,
                "",
                &mc_nbt::Tag::Compound(retained),
            )
            .map_err(|err| CoreError::Storage(format!("entity opaque fields: {err}")))?;
        }
        Ok(image)
    }

    pub(crate) fn to_fields(&self, blocks: &mc_world::BlockRegistry) -> Vec<(String, mc_nbt::Tag)> {
        let mut fields = crate::entity_life::to_fields(&self.entity_life, self.love);
        fields.extend(crate::entity_loot::to_fields(&self.loot));
        fields.extend(self.controls.to_fields());
        if let Some(dolphin) = &self.entity_life.dolphin {
            fields.extend(crate::dolphin::to_fields(dolphin));
        }
        if let Some(value) = &self.special_mob {
            fields.extend(crate::special_mobs::persistence::to_fields(value));
        }
        if let Some(bee) = &self.bee {
            fields.extend(crate::bees::to_fields(bee));
        }
        if let Some(falling) = &self.falling {
            fields.extend(crate::falling::to_fields(falling, blocks));
        }
        if let Some(tnt) = &self.tnt {
            fields.extend(crate::tnt::to_fields(tnt, blocks));
        }
        if self.faction != 0 {
            fields.push((
                "krasnokamen:Faction".into(),
                mc_nbt::Tag::Int(i32::from(self.faction)),
            ));
        }
        fields.extend([
            (
                "krasnokamen:LifetimeAge".into(),
                mc_nbt::Tag::Long(i64::from(self.age)),
            ),
            (
                "krasnokamen:ProtectedUntil".into(),
                mc_nbt::Tag::Long(self.protected_until as i64),
            ),
            (
                "Fire".into(),
                mc_nbt::Tag::Short(self.burn_ticks.min(i16::MAX as u32) as i16),
            ),
            (
                "PersistenceRequired".into(),
                mc_nbt::Tag::Byte(i8::from(self.persistent)),
            ),
            (
                "krasnokamen:NoActionTime".into(),
                mc_nbt::Tag::Long(i64::from(self.no_action_time)),
            ),
            (
                "Air".into(),
                mc_nbt::Tag::Short(self.air_supply.clamp(i16::MIN as i32, i16::MAX as i32) as i16),
            ),
        ]);
        fields
    }
}

fn unaffiliated(faction: &u16) -> bool {
    *faction == 0
}

/// Fold batches into a [`Replay`]. Later batches overwrite earlier ones
/// (absolute post-images converge).
#[must_use]
/// Fold journal batches over a checkpoint base (one fold function).
/// The base holds the checkpoint's absolute post-images (entities with
/// motion, block entities, players); each batch entry overwrites or merges
/// over it, so tail removals delete base records, tail vitals update base
/// health, and intra-chunk entity images keep base motion. A default [`Replay`] is
/// an empty base (fresh world).
#[cfg(test)]
pub fn replay_batches(replay: Replay, batches: &[(u64, u64, Vec<JournalEntry>)]) -> Replay {
    // A historical log includes a prefix already folded into this base.
    // Skip complete published frames as visit_complete_batches_after does.
    // A fresh set of postimages at the current tick is an incremental fold,
    // not a reread: damage and other domain updates can share a tick.
    let batches = if batches.first().is_some_and(|(lo, _, _)| *lo < replay.tick) {
        &batches[batches.partition_point(|(_, hi, _)| *hi <= replay.tick)..]
    } else {
        batches
    };
    let mut replay = apply_batch_images(replay, batches);
    advance_replay_clocks(&mut replay);
    replay
}

/// Root clock for folding a replay: the wrapper's own clock when a test path
/// already carries one, else a new clock over the recorded tick and climate.
#[cfg(test)]
fn root_clock(replay: &mut Replay) -> Result<ReplayGameClock, CoreError> {
    if let Some(clock) = replay.game_clock.take() {
        return Ok(clock);
    }
    let mut clock =
        ReplayGameClock::new(replay.tick, replay.climate.map(|image| image.game_clock))?;
    clock.observe_debt_stamp(replay.climate, replay.tick)?;
    Ok(clock)
}

#[cfg(test)]
pub(crate) static TEST_BLOCKS: std::sync::LazyLock<mc_world::BlockRegistry> =
    std::sync::LazyLock::new(|| {
        mc_world::BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report())
            .expect("embedded block report")
    });

/// Fold absolute images without scanning unrelated retained entities per batch.
#[cfg(test)]
pub(crate) fn apply_batch_images(
    mut replay: Replay,
    batches: &[(u64, u64, Vec<JournalEntry>)],
) -> Replay {
    let clock = root_clock(&mut replay);
    let mut clock = match clock {
        Ok(clock) => clock,
        Err(error) => {
            replay.clock_fault = Some(error.to_string());
            return replay;
        }
    };
    if let Err(error) = clock.observe_batches(batches, false) {
        replay.clock_fault = Some(error.to_string());
        replay.game_clock = Some(clock);
        return replay;
    }
    replay = apply_batch_images_with_clock(
        replay,
        batches,
        &clock,
        &TEST_BLOCKS,
        crate::dimensions::Dimension::Overworld,
    );
    replay.game_clock = Some(clock);
    replay
}

pub(crate) fn apply_batch_images_with_clock(
    mut replay: Replay,
    batches: &[(u64, u64, Vec<JournalEntry>)],
    game: &ReplayGameClock,
    blocks: &impl std::ops::Deref<Target = mc_world::BlockRegistry>,
    dimension: crate::dimensions::Dimension,
) -> Replay {
    for (lo, hi, entries) in batches {
        replay = apply_batch_entries(replay, *lo, *hi, entries, game, blocks, dimension);
    }
    replay
}

fn apply_batch_entries(
    mut replay: Replay,
    lo: u64,
    hi: u64,
    entries: &[JournalEntry],
    game: &ReplayGameClock,
    blocks: &impl std::ops::Deref<Target = mc_world::BlockRegistry>,
    dimension: crate::dimensions::Dimension,
) -> Replay {
    if replay.fluid_tail.fault.is_some() {
        return replay;
    }
    if replay.simulation_clocks.is_empty() {
        for (&chunk, image) in &replay.sim_debt {
            replay
                .simulation_clocks
                .insert(chunk, ReplayChunkClock::new(replay.tick, image.active));
        }
    }
    if let Some(hydro) = &mut replay.hydro {
        // Project before folding: an explicit Hydro postimage, including one
        // from a writer that journaled every step, supersedes this prediction.
        hydro
            .atmosphere
            .project_clocks(game.between(replay.tick, hi), dimension, replay.climate);
    }
    replay.tick = replay.tick.max(hi);
    // Debt is emitted after entity images. Fold its boundaries first so
    // even a compact vitals anchor sees this batch's complete activity.
    for entry in entries {
        if let JournalEntry::SimDebt { image } = entry {
            if image.held_anchor.is_none()
                && game
                    .anchored_since()
                    .is_some_and(|since| image.tick >= since)
            {
                replay.clock_fault = Some(format!(
                    "anchorless simulation-debt WAL image at tick {} after the anchored epoch",
                    image.tick
                ));
                return replay;
            }
            if replay
                .sim_debt
                .get(&image.chunk)
                .is_some_and(|old| image.tick <= old.tick)
            {
                continue;
            }
            replay
                .simulation_clocks
                .entry(image.chunk)
                .or_insert_with(|| ReplayChunkClock::new(0, false))
                .observe(*image, game);
            replay.sim_debt.insert(image.chunk, *image);
        }
    }
    for entry in entries {
        match entry {
            JournalEntry::Plugins { value } => {
                replay.plugins.apply_delta(value);
            }
            JournalEntry::EndFight { value } => {
                replay.end_fight = Some(value.clone());
            }
            JournalEntry::Dimension { dimension, entries } => {
                if *dimension == crate::dimensions::Dimension::Overworld {
                    replay = apply_batch_entries(replay, lo, hi, entries, game, blocks, *dimension);
                } else {
                    let base = replay
                        .dimensions
                        .remove(dimension)
                        .map(|base| *base)
                        .unwrap_or_default();
                    replay.dimensions.insert(
                        *dimension,
                        Box::new(apply_batch_entries(
                            base, lo, hi, entries, game, blocks, *dimension,
                        )),
                    );
                }
            }
            JournalEntry::GameRules { values } => {
                replay.gamerules.clone_from(values);
            }
            JournalEntry::BlockTicks {
                image,
                next_sequence,
            } => {
                replay.block_ticks.apply(image.clone(), *next_sequence);
            }
            JournalEntry::FluidTicks { delta } => {
                if let Err(reason) =
                    replay
                        .fluid_tail
                        .apply(&mut replay.fluid_ticks, delta, lo, hi, game)
                {
                    replay.fluid_tail.fault.get_or_insert(reason);
                    return replay;
                }
            }
            JournalEntry::Hydro { delta } => delta.apply(replay.hydro.get_or_insert_default()),
            JournalEntry::InhabitedTime { image } => {
                replay.inhabited_time.insert(image.chunk, *image);
            }
            JournalEntry::SimDebt { .. } => {}
            JournalEntry::GeneratedEntityClaim { claim } => {
                replay.generated_entity_claims.insert(claim.clone());
            }
            JournalEntry::Climate { value } => {
                replay.climate = Some(*value);
            }
            JournalEntry::Border { value } => {
                replay.border = *value;
            }
            JournalEntry::Difficulty { value } => {
                replay.difficulty = *value;
            }
            JournalEntry::DefaultGameMode { value } => {
                replay.default_game_mode = *value;
            }
            JournalEntry::Scoreboard { value } => {
                replay.scoreboard = Some(value.clone());
            }
            JournalEntry::CommandStorage { value } => {
                replay.command_storage = Some(value.clone());
            }
            JournalEntry::SavedMap { id, value } => {
                replay.saved_maps.insert(*id, Arc::clone(value));
            }
            JournalEntry::Bossbars { value } => {
                replay.bossbars = Some(value.clone());
            }
            JournalEntry::Raids { value } => {
                replay.raids = Some(value.clone());
            }
            JournalEntry::WanderingTrader { value } => {
                replay.wandering_trader = Some(*value);
            }
            JournalEntry::ScheduledFunctions { value } => {
                replay.scheduled_functions.clone_from(value);
            }
            JournalEntry::DatapackSelection { value } => {
                replay.datapack_selection = Some(value.clone());
            }
            JournalEntry::Block { pos, state } => {
                let cell = (pos[0], pos[1], pos[2]);
                if chest_kind(blocks, mc_world::BlockStateId(*state)).is_some() {
                    replay.first_blocks.entry(cell).or_insert(*state);
                }
                let previous = replay.blocks.insert(cell, *state);
                // This tick's typed image precedes Block but already belongs
                // to the new state. Its opaque image follows Block in the WAL.
                let retire_slots = replay
                    .block_entities
                    .get(&cell)
                    .is_some_and(|owner| owner.tick < hi);
                let has_prior_image = retire_slots
                    || matches!(replay.opaque_block_entities.get(&cell), Some(Some(_)));
                let transition = OwnerTransition {
                    state: *state,
                    retire_slots,
                    retire_nbt: true,
                };
                if let Some(previous) = previous {
                    // The final overlay clears a different checkpoint family,
                    // but cannot see a return to the original one. Check that
                    // edge even without WAL images, only for possible owners.
                    if !has_prior_image
                        && blocks
                            .by_id(mc_world::BlockStateId(*state))
                            .and_then(|block| BlockEntityKind::for_block(block.block.id.path()))
                            .is_none()
                    {
                        continue;
                    }
                    replay.retire_replaced(blocks, cell, previous, transition);
                } else if has_prior_image {
                    replay.prior_owner_blocks.insert(cell, transition);
                }
            }
            JournalEntry::CropYield { pos, fertilized } => {
                replay
                    .crop_yields
                    .insert((pos[0], pos[1], pos[2]), *fertilized);
            }
            JournalEntry::BlockLog { value } => {
                replay.block_log_tail.push((**value).clone());
            }
            JournalEntry::Statistics {
                uuid,
                changes,
                timers,
                tick,
            } => {
                if let Some(player) = replay.players.get_mut(uuid) {
                    player.statistics.apply_changes(changes);
                    if let Some(timers) = timers {
                        player.statistics.apply_timers(*timers);
                    }
                    player.statistics.advance_tick(*tick);
                    player.tick = *tick;
                }
            }
            JournalEntry::Player {
                uuid,
                opaque_player_fields,
                statistics,
                advancement_progress,
                unlocked_recipes,
                dimension,
                pos,
                yaw,
                pitch,
                health,
                food,
                saturation,
                exhaustion,
                air,
                experience_level,
                experience_progress,
                experience_total,
                game_mode,
                selected,
                inventory,
                carried,
                grid,
                respawn,
                respawn_dimension,
                respawn_forced,
                respawn_yaw,
                respawn_pitch,
                active_effects,
                enchantment_seed,
                enchantment_offer_seed,
                warden_warning,
                current_impulse_impact_pos,
                fall_flying,
                burn_ticks,
                fire_contact_ticks,
                portal,
                tick,
            } => {
                let mut statistics = statistics.as_ref().clone();
                statistics.advance_tick(*tick);
                let previous = replay.players.get(uuid);
                let advancement_progress = advancement_progress
                    .clone()
                    .or_else(|| previous.map(|player| Arc::clone(&player.advancement_progress)))
                    .unwrap_or_else(empty_advancement_progress);
                let unlocked_recipes = unlocked_recipes
                    .clone()
                    .or_else(|| previous.map(|player| Arc::clone(&player.unlocked_recipes)))
                    .unwrap_or_default();
                replay.players.insert(
                    uuid.clone(),
                    ReplayPlayer {
                        opaque_player_fields: opaque_player_fields.clone(),
                        statistics,
                        advancement_progress,
                        unlocked_recipes,
                        dimension: *dimension,
                        pos: *pos,
                        yaw: *yaw,
                        pitch: *pitch,
                        health: *health,
                        food: *food,
                        saturation: *saturation,
                        exhaustion: *exhaustion,
                        air: *air,
                        experience_level: *experience_level,
                        experience_progress: *experience_progress,
                        experience_total: *experience_total,
                        game_mode: *game_mode,
                        selected: *selected,
                        inventory: inventory.clone(),
                        carried: carried.clone(),
                        grid: grid.clone(),
                        respawn: *respawn,
                        respawn_dimension: *respawn_dimension,
                        respawn_forced: *respawn_forced,
                        respawn_yaw: *respawn_yaw,
                        respawn_pitch: *respawn_pitch,
                        active_effects: active_effects.clone(),
                        enchantment_seed: *enchantment_seed,
                        enchantment_offer_seed: *enchantment_offer_seed,
                        warden_warning: *warden_warning,
                        current_impulse_impact_pos: *current_impulse_impact_pos,
                        fall_flying: *fall_flying,
                        burn_ticks: *burn_ticks,
                        fire_contact_ticks: *fire_contact_ticks,
                        portal: *portal,
                        tick: *tick,
                    },
                );
            }
            JournalEntry::BlockEntity {
                pos,
                slots,
                furnace,
                tick,
            } => {
                let cell = (pos[0], pos[1], pos[2]);
                if let Some(pending) = replay.prior_owner_blocks.get_mut(&cell) {
                    pending.retire_slots = false;
                }
                replay.block_entities.insert(
                    cell,
                    ReplayBlockEntity {
                        slots: slots.clone(),
                        furnace: furnace.clone(),
                        tick: *tick,
                    },
                );
            }
            JournalEntry::RemoveBlockEntity { pos, .. } => {
                let cell = (pos[0], pos[1], pos[2]);
                replay.block_entities.remove(&cell);
                replay.prior_owner_blocks.remove(&cell);
                replay.prior_loot.remove(&cell);
                replay.removed_containers.insert(cell);
                replay
                    .opaque_block_entities
                    .insert((pos[0], pos[1], pos[2]), None);
            }
            JournalEntry::OpaqueBlockEntity { pos, nbt } => {
                let cell = (pos[0], pos[1], pos[2]);
                if let Some(pending) = replay.prior_owner_blocks.get_mut(&cell) {
                    pending.retire_nbt = false;
                } else if nbt.is_some()
                    && replay.checkpoint_tick != 0
                    && !replay.block_entities.contains_key(&cell)
                    && !replay.removed_containers.contains(&cell)
                    && let Some(&state) = replay.blocks.get(&cell)
                    && chest_kind(blocks, mc_world::BlockStateId(state)).is_some()
                {
                    // The first block write may precede the only NBT image.
                    // Distinguish a new placement from a surviving empty chest.
                    replay.prior_owner_blocks.insert(
                        cell,
                        OwnerTransition {
                            state,
                            retire_slots: false,
                            retire_nbt: false,
                        },
                    );
                }
                if let Some(Some(previous)) = replay.opaque_block_entities.insert(cell, nbt.clone())
                {
                    replay.superseded_nbt(cell, &previous);
                }
            }
            JournalEntry::Entity {
                id,
                uuid,
                type_id,
                health,
                alive,
                age,
                breed_cooldown,
                pickup_delay,
                item,
                appearance,
                active_effects,
                villager,
                state,
                projectile,
                tick,
                pos: spawn_pos,
                vel: flight_vel,
                yaw: spawn_yaw,
                pitch: spawn_pitch,
            } => {
                if replay
                    .entities
                    .get(id)
                    .is_some_and(|record| *tick < record.tick)
                {
                    continue;
                }
                if *alive {
                    // Ordinary intra-chunk motion stays checkpoint-only;
                    // chunk crossings and retained body motion advance together.
                    let base = replay.entities.get(id);
                    let (pos, vel, yaw, pitch, ground) = if projectile.is_some()
                        || state.tnt.is_some()
                        || state.falling.is_some()
                        || state.entity_life.vehicle.is_some()
                        || crate::end_fight::dragon_type(*type_id)
                        || crate::piglin::name(*type_id) == "minecraft:enderman"
                        || base.is_some_and(|record| {
                            replay_entity_chunk(record.pos) != replay_entity_chunk(*spawn_pos)
                        }) {
                        (
                            *spawn_pos,
                            *flight_vel,
                            *spawn_yaw,
                            *spawn_pitch,
                            projectile.as_ref().is_some_and(|record| record.stuck)
                                || state.tnt.is_some_and(|record| record.on_ground)
                                || state
                                    .entity_life
                                    .vehicle
                                    .as_ref()
                                    .is_some_and(|v| v.on_ground),
                        )
                    } else {
                        match base {
                            Some(record) => (
                                record.pos,
                                record.vel,
                                record.yaw,
                                record.pitch,
                                record.ground,
                            ),
                            None => (*spawn_pos, [0.0; 3], *spawn_yaw, *spawn_pitch, false),
                        }
                    };
                    let previous = replay.entities.insert(
                        *id,
                        ReplayEntity {
                            uuid: uuid.clone(),
                            type_id: *type_id,
                            pos,
                            vel,
                            yaw,
                            pitch,
                            ground,
                            health: *health,
                            alive: *alive,
                            age: *age,
                            breed_cooldown: *breed_cooldown,
                            pickup_delay: *pickup_delay,
                            item: item.clone(),
                            appearance: appearance.clone(),
                            active_effects: active_effects.clone(),
                            villager: villager.clone(),
                            state: EntityStateImage {
                                age: *age,
                                ..state.as_ref().clone()
                            },
                            projectile: projectile.clone(),
                            tick: *tick,
                        },
                    );
                    // A post-image under another UUID (`set_uuid`) retires
                    // the old identity like a removal; recovery's live-UUID
                    // filter still keeps it if it is live elsewhere.
                    if let Some(previous) = previous
                        && previous.uuid != *uuid
                    {
                        replay.entity_removals.push(previous.uuid);
                    }
                    replay.entity_changes.insert(*id);
                    // The base a later compact record may be a delta of.
                    replay.tail_images.insert(*id);
                } else {
                    remove_replay_entity(&mut replay, *id);
                }
            }
            JournalEntry::ItemMotion {
                id,
                pos,
                vel,
                yaw,
                pitch,
                ground,
                age,
                pickup_delay,
                tick,
            } => {
                if let Some(record) = replay.entities.get_mut(id) {
                    if record.item.is_none() || *tick < record.tick {
                        continue;
                    }
                    let elapsed = replay
                        .simulation_clocks
                        .get(&replay_entity_chunk(record.pos))
                        .map_or(0, |clock| clock.between(record.tick, *tick, game));
                    record
                        .state
                        .advance_clocks(record.type_id, record.appearance.baby, elapsed);
                    record.age = *age;
                    record.state.age = *age;
                    record.breed_cooldown = record.state.breed_cooldown;
                    record.pickup_delay = *pickup_delay;
                    record.pos = *pos;
                    record.vel = *vel;
                    record.yaw = *yaw;
                    record.pitch = *pitch;
                    record.ground = *ground;
                    record.tick = *tick;
                    replay.entity_changes.insert(*id);
                }
            }
            JournalEntry::EntityState { id, state, tick } => {
                if let Some(record) = replay.entities.get_mut(id) {
                    if *tick < record.tick {
                        continue;
                    }
                    let elapsed = replay
                        .simulation_clocks
                        .get(&replay_entity_chunk(record.pos))
                        .map_or(0, |clock| clock.between(record.tick, *tick, game));
                    advance_item_pickup_delay(record, elapsed);
                    if let Some(villager) = &mut record.villager
                        && let Some(clock) = replay
                            .simulation_clocks
                            .get(&replay_entity_chunk(record.pos))
                    {
                        clock.advance_villager(villager, record.tick, *tick, game);
                    }
                    record.age = state.age;
                    record.state = state.as_ref().clone();
                    record.breed_cooldown = state.breed_cooldown;
                    record.tick = *tick;
                    replay.entity_changes.insert(*id);
                }
            }
            JournalEntry::EntityVitals {
                id,
                health,
                alive,
                tick,
            } => {
                if let Some(record) = replay.entities.get_mut(id) {
                    if *tick < record.tick {
                        continue;
                    }
                    if *alive {
                        let elapsed =
                            advance_entity_clocks(record, &replay.simulation_clocks, *tick, game);
                        record.age =
                            crate::entities::advance_lifetime_age(record.age, elapsed as u32);
                        record.state.age = record.age;
                        record.health = *health;
                        record.appearance.health = *health;
                        record.tick = *tick;
                        replay.entity_changes.insert(*id);
                    } else {
                        remove_replay_entity(&mut replay, *id);
                    }
                }
            }
            JournalEntry::RemoveEntity { id, tick } => {
                if replay
                    .entities
                    .get(id)
                    .is_none_or(|record| *tick >= record.tick)
                {
                    remove_replay_entity(&mut replay, *id);
                }
            }
            JournalEntry::Ticket {
                owner,
                chunk,
                tick,
                radius,
            } => {
                replay
                    .tickets
                    .insert(owner.clone(), (*chunk, (*tick, *radius)));
            }
            JournalEntry::TicketRemoved { owner, .. } => {
                replay.tickets.remove(owner);
            }
            JournalEntry::Settlement {
                image, high_water, ..
            } => {
                replay.settlement_tail.fold_settlement(image, *high_water);
            }
            JournalEntry::StarterChestGranted { player, count } => {
                replay
                    .settlement_tail
                    .fold_starter_chest_grant(*player, *count);
            }
            JournalEntry::Transit { id, record, .. } => {
                replay.settlement_tail.fold_transit(*id, record);
            }
            JournalEntry::SettlementCharter { owner, record } => {
                replay.settlement_tail.fold_charter(*owner, record);
            }
            JournalEntry::FoundingSurvey {
                settlement, cursor, ..
            } => {
                replay
                    .settlement_tail
                    .fold_founding_survey(*settlement, *cursor);
            }
            JournalEntry::Battle { value } => {
                crate::battle::persistence::fold_full(&mut replay, value);
            }
            JournalEntry::BattlePatch { value } => {
                crate::battle::persistence::fold_patch(&mut replay, value);
            }
            JournalEntry::EntityMotion {
                id,
                pos,
                vel,
                yaw,
                pitch,
                ground,
            } => {
                if !pos.iter().chain(vel).all(|value| value.is_finite())
                    || !yaw.is_finite()
                    || !pitch.is_finite()
                {
                    replay.battle_fault = Some(format!("non-finite native pose for {id}"));
                } else if let Some(record) = replay.entities.get_mut(id) {
                    record.pos = *pos;
                    record.vel = *vel;
                    record.yaw = *yaw;
                    record.pitch = *pitch;
                    record.ground = *ground;
                    replay.entity_changes.insert(*id);
                } else {
                    replay.battle_fault = Some(format!("pose for missing native body {id}"));
                }
            }
            JournalEntry::EntityAppearance {
                id,
                tick,
                age,
                health,
                alive,
                active_effects,
                appearance,
            } => {
                // A delta needs an image in this tail, not merely a record
                // (a checkpoint fills `entities` without one), and a dead
                // body is a removal that keeps the image path.
                if !*alive || !replay.tail_images.contains(id) {
                    compact_fault(&mut replay, *id);
                    continue;
                }
                let Some(record) = replay.entities.get_mut(id) else {
                    compact_fault(&mut replay, *id);
                    continue;
                };
                if *tick < record.tick {
                    continue;
                }
                appearance.apply(&mut record.appearance);
                record.health = *health;
                record.alive = *alive;
                record.active_effects = active_effects.clone();
                // The full image bakes the live state/villager clocks and
                // the lifetime age into the record; a delta carries the age
                // and lands the same projection before the anchor moves.
                // Apply first: the projection reads the record's `baby`.
                advance_entity_clocks(record, &replay.simulation_clocks, *tick, game);
                record.age = *age;
                record.state.age = *age;
                record.tick = *tick;
                replay.entity_changes.insert(*id);
            }
            JournalEntry::ProjectileFlight {
                id,
                tick,
                age,
                health,
                alive,
                active_effects,
                appearance,
                pos,
                vel,
                yaw,
                pitch,
                projectile_age,
                stuck,
                grounded_at_age,
                state,
            } => {
                // A delta needs an image in this tail, a record, and the
                // retained projectile that image carried; a dead body is a
                // removal that keeps the image path.
                if !*alive
                    || !replay.tail_images.contains(id)
                    || !replay
                        .entities
                        .get(id)
                        .is_some_and(|record| record.projectile.is_some())
                {
                    compact_fault(&mut replay, *id);
                    continue;
                }
                let record = replay.entities.get_mut(id).expect("checked");
                if *tick < record.tick {
                    continue;
                }
                appearance.apply(&mut record.appearance);
                record.health = *health;
                record.active_effects = active_effects.clone();
                record.pos = *pos;
                record.vel = *vel;
                record.yaw = *yaw;
                record.pitch = *pitch;
                // Same projection the image would bake in, after the delta.
                advance_entity_clocks(record, &replay.simulation_clocks, *tick, game);
                record.age = *age;
                record.state.age = *age;
                let projectile = record.projectile.as_mut().expect("checked");
                match state {
                    Some(state) => **projectile = (**state).clone(),
                    None => {
                        projectile.age = *projectile_age;
                        if let Some(stuck) = stuck {
                            projectile.stuck = *stuck;
                        }
                        crate::journal::apply_delta(
                            grounded_at_age,
                            &mut projectile.grounded_at_age,
                        );
                    }
                }
                // The full image's own ground rule for a projectile body.
                record.ground = projectile.stuck
                    || record.state.tnt.is_some_and(|tnt| tnt.on_ground)
                    || record
                        .state
                        .entity_life
                        .vehicle
                        .as_ref()
                        .is_some_and(|vehicle| vehicle.on_ground);
                record.tick = *tick;
                replay.entity_changes.insert(*id);
            }
        }
    }
    replay
}

/// Drop one record and log its UUID, so recovery can tombstone its stored row.
fn remove_replay_entity(replay: &mut Replay, id: i32) {
    replay.tail_images.remove(&id);
    if let Some(record) = replay.entities.remove(&id) {
        replay.entity_changes.remove(&id);
        replay.entity_removals.push(record.uuid);
    }
}

/// Remember the first compact post-image that had no base image to fold into.
/// Recovery refuses the world instead of serving a partial appearance.
fn compact_fault(replay: &mut Replay, id: i32) {
    if replay.entity_fault.is_none() {
        replay.entity_fault = Some(format!(
            "compact entity post-image {id} without an earlier full image in the WAL tail"
        ));
    }
}

/// Refuse a replayed tail whose compact records lost their base image. Every
/// dimension is checked: a child tail folds its own records.
pub(crate) fn validate_replay(replay: &Replay) -> Result<(), CoreError> {
    if let Some(fault) = &replay.fluid_tail.fault {
        return Err(CoreError::Storage(format!("fluid_ticks: {fault}")));
    }
    if let Some(fault) = &replay.clock_fault {
        return Err(CoreError::Storage(fault.clone()));
    }
    if let Some(fault) = &replay.entity_fault {
        return Err(CoreError::Storage(format!("entity WAL tail: {fault}")));
    }
    for dimension in replay.dimensions.values() {
        validate_replay(dimension)?;
    }
    Ok(())
}

/// Project each retained anchor once after the complete streamed tail is folded.
#[cfg(test)]
pub(crate) fn advance_replay_clocks(replay: &mut Replay) {
    let clock = root_clock(replay);
    match clock {
        Ok(clock) => {
            let held_ticks = replay.tick - clock.game_ticks(replay.tick);
            advance_replay_clocks_with_clock(replay, &clock, held_ticks, false);
            replay.game_clock = Some(clock);
        }
        Err(error) => replay.clock_fault = Some(error.to_string()),
    }
}

pub(crate) fn advance_replay_clocks_with_clock(
    replay: &mut Replay,
    game: &ReplayGameClock,
    held_ticks: u64,
    legacy: bool,
) {
    replay.recovered_held_ticks = held_ticks;
    replay.sim_debt_anchored_since = game.anchored_since();
    if replay.fluid_tail.fault.is_some() {
        return;
    }
    if let Err(reason) = replay
        .fluid_tail
        .finish(&mut replay.fluid_ticks, replay.tick, game)
    {
        replay.fluid_tail.fault = Some(reason);
        return;
    }
    // The copy-only converter validates debt after assigning its new anchors.
    // Ordinary recovery must still refuse invalid persisted authority here.
    if !legacy {
        for (&[x, z], image) in &replay.sim_debt {
            if let Err(error) = crate::debt::validate_anchor(
                mc_world::ChunkPos { x, z },
                image.last_sim,
                image.held_anchor,
                replay.tick,
                held_ticks,
            ) {
                replay.clock_fault = Some(error.to_string());
                return;
            }
        }
    }
    for (&id, record) in &mut replay.entities {
        if record.tick < replay.tick {
            let clock = replay
                .simulation_clocks
                .get(&replay_entity_chunk(record.pos));
            let elapsed = clock.map_or(0, |clock| clock.between(record.tick, replay.tick, game));
            record
                .state
                .advance_clocks(record.type_id, record.appearance.baby, elapsed);
            let mut villager_advanced = false;
            if let Some(villager) = &mut record.villager
                && let Some(clock) = clock
            {
                villager_advanced =
                    clock.advance_villager(villager, record.tick, replay.tick, game);
            }
            record.breed_cooldown = record.state.breed_cooldown;
            record.age = crate::entities::advance_lifetime_age(record.age, elapsed as u32);
            advance_item_pickup_delay(record, elapsed);
            record.tick = replay.tick;
            // A frozen row projects nothing and still equals its stored row.
            if elapsed != 0 || villager_advanced {
                replay.entity_changes.insert(id);
            }
        }
        record.state.age = record.age;
    }
    for player in replay.players.values_mut() {
        player.warden_warning.advance_tick(replay.tick);
    }
    // 001 slice0: active debt intervals advance through the recovered WAL
    // tick (never `remaining`, never wall time); inactive images freeze.
    for image in replay.sim_debt.values_mut() {
        *image = image.at(replay.tick, held_ticks);
    }
    for clock in replay.simulation_clocks.values_mut() {
        let active = clock.points.last().is_some_and(|point| point.active);
        clock.points.clear();
        clock.points.push(ReplayClockPoint {
            tick: replay.tick,
            elapsed: 0,
            active,
        });
    }
    for dimension in replay.dimensions.values_mut() {
        dimension.tick = dimension.tick.max(replay.tick);
        advance_replay_clocks_with_clock(dimension, game, held_ticks, legacy);
    }
}
