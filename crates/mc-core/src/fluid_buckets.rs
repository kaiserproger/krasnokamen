//! One read-only transfer plan for item POV, build approval and automation.
use super::{
    BucketChange, Fluid, bucket_change, bucket_clip, bucket_previous, hydro, offset, vessel_active,
};
use crate::boundary::{BlockPos, ChangeSet, EntityEvent};
use crate::intent::{BucketAction, Footprint, Intent, IntentKind, InvClaim};
use crate::pov_ray::Hit;
use crate::tick::{TickState, held_slot_index, secondary_use};
use mc_data::{Identifier, ItemStack};
use mc_domain::{EntityId, Hand};

#[path = "fluid_bucket_mobs.rs"]
mod mobs;
pub(crate) use mobs::capture_mob;
use mobs::{Release, mob_name};

/// The item, including components, and every fractional read are part of the
/// sealed intent. Equal visible block ids are not equal liquid preimages.
#[derive(Debug, Clone, PartialEq)]
pub struct Exchange {
    pub(crate) contact: BlockPos,
    hand: Hand,
    held: ItemStack,
    creative: bool,
    transfer: Transfer,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Transfer {
    pub(crate) change: BucketChange,
    pub(crate) product: ItemStack,
    pub(crate) release: Option<Release>,
}

impl Transfer {
    fn new(change: BucketChange, product: ItemStack) -> Self {
        Self {
            change,
            product,
            release: None,
        }
    }
}

fn exchange(
    state: &TickState,
    actor: EntityId,
    hand: Hand,
    held: &ItemStack,
    dependency: BlockPos,
    (transfer, action): (Transfer, BucketAction),
) -> Option<Intent> {
    let player = state.players.get(&actor)?;
    if player.spectator() || held.is_empty() || !vessel_active(state, dependency) {
        return None;
    }
    let change = &transfer.change;
    let pos = change.pos;
    let mut footprint = Footprint::default();
    let write = action != BucketAction::Evaporate && !action.consumed_only();
    let mut endpoint = |pos: BlockPos, next: u32| -> Option<()> {
        let current = state.world.block_at(pos.x, pos.y, pos.z)?;
        footprint.block_expect.push((pos, current));
        if write && current != next {
            footprint.block_write.push((pos, next));
        }
        Some(())
    };
    if let Some((kind, cells)) = &change.pool {
        for cell in cells {
            endpoint(cell.pos, hydro::projection(state, *kind, cell.after))?;
        }
    } else {
        endpoint(pos, change.new)?;
    }
    if !footprint
        .block_expect
        .iter()
        .any(|(at, _)| *at == dependency)
    {
        let BlockPos { x, y, z } = dependency;
        footprint
            .block_expect
            .push((dependency, state.world.block_at(x, y, z)?));
    }
    let mut claim = InvClaim {
        owner: actor,
        slot: held_slot_index(player, hand) as u16,
        expect_item: held.item_id,
        expect_count: held.count,
        take: 0,
        put_item: None,
        put_count: 0,
    };
    set_exchange(
        &mut claim,
        transfer.product.item_id,
        !player.creative() && !action.consumed_only(),
    );
    footprint.inv.push(claim);
    Some(Intent {
        actor,
        seq: 0,
        kind: IntentKind::Bucket {
            pos,
            trigger_pos: change.trigger_pos,
            action,
            exchange: Box::new(Exchange {
                contact: dependency,
                hand,
                held: held.clone(),
                creative: player.creative(),
                transfer,
            }),
        },
        footprint,
    })
}

impl Exchange {
    pub(crate) fn valid(&self, state: &TickState, intent: &Intent) -> bool {
        let Some(player) = state.players.get(&intent.actor) else {
            return false;
        };
        let slot = held_slot_index(player, self.hand);
        !player.spectator()
            && player.creative() == self.creative
            && slot == usize::from(intent.footprint.inv[0].slot)
            && player.inventory.slots[slot] == self.held
            && intent
                .footprint
                .block_expect
                .iter()
                .all(|(pos, _)| vessel_active(state, *pos))
            && self
                .transfer
                .change
                .pool
                .as_ref()
                .is_none_or(|(kind, cells)| {
                    cells
                        .iter()
                        .all(|cell| hydro::free(state, cell.pos, *kind) == Some(cell.before))
                })
    }

    pub(crate) fn washed(&self, action: BucketAction) -> Option<u32> {
        self.transfer
            .change
            .washed
            .filter(|_| action == BucketAction::Pour)
    }

    pub(crate) fn result(&self) -> u32 {
        self.transfer.product.item_id
    }

    /// Only called after slot expectations, reservations, block preimages,
    /// every destination and (if necessary) washing loot have been admitted.
    pub(crate) fn commit(&self, state: &mut TickState, actor: EntityId, action: BucketAction) {
        use mc_data::statistics::{CustomStat, StatType};

        let pos = self.transfer.change.pos;
        let rules = state.registry.item_rules();
        let player = state
            .players
            .get_mut(&actor)
            .expect("admitted vessel owner");
        let connection = player.connection;
        if action.cauldron() {
            let stat = if action.pickup() {
                CustomStat::UseCauldron
            } else {
                CustomStat::FillCauldron
            };
            player.statistics.increment_custom(stat, 1);
        }
        // The hand claim has already admitted the only debit. Reuse the
        // native single/stack/overflow operation; do not debit again in merge.
        let product = &self.transfer.product;
        let effects = if self.creative {
            player
                .statistics
                .increment(StatType::Used, self.held.item_id, 1);
            if (action.pickup() || action.cauldron())
                && !player
                    .inventory
                    .slots
                    .iter()
                    .any(|stack| mc_data::inventory_semantics_26_1_2::can_stack(stack, product))
            {
                let mut effects = player.receive_stack(&rules, product.clone());
                effects.dropped.clear();
                effects
            } else {
                Default::default()
            }
        } else {
            player.harvest_held(&rules, self.hand, product.clone(), true)
        };
        let contents = player.inventory_contents();
        let mut changes = ChangeSet {
            entities_spawned: std::mem::take(&mut state.hostile.spawned),
            ..Default::default()
        };
        crate::tick::apply_player_effects(state, connection, actor, effects, &mut changes);
        state.hostile.spawned = changes.entities_spawned;
        state.push_player(connection, contents);

        if action == BucketAction::Evaporate {
            // Creative is an external edit, not a paid injection into weather.
            if !self.creative {
                state.world.hydro.evaporate(u64::from(hydro::BUCKET));
            }
        } else {
            let mut writes = std::mem::take(&mut state.merge_block_writes);
            self.transfer.change.apply(state, &mut writes);
            state.merge_block_writes = writes;
        }
        if let Some(mob) = self.transfer.release {
            let id = mob.spawn(state, pos, &self.held);
            state.hostile.spawned.push(id);
        }
        if matches!(
            action,
            BucketAction::FillBottle { .. } | BucketAction::EmptyBottle
        ) {
            state.hostile.events.push(EntityEvent::Bottle {
                entity: actor,
                empty: !action.pickup(),
                cauldron: action.cauldron(),
            });
        } else {
            action.play_effects(state, actor, pos, self.held.item_id, product.item_id);
        }
    }
}

fn set_exchange(claim: &mut InvClaim, result: u32, consume: bool) {
    let replace = consume && claim.expect_count == 1;
    claim.take = i32::from(consume);
    claim.put_item = replace.then_some(result);
    claim.put_count = i32::from(replace);
}

// Earlier ordinary intents (e.g. breaking a wet slab) may be staged but
// not yet visible in the world. Only the fluid tag matters, not block identity.
fn under_water(state: &TickState, pos: BlockPos) -> bool {
    let above = offset(pos, [0, 1, 0]);
    state
        .merge_block_writes
        .iter()
        .rev()
        .find_map(|&(at, block)| (at == above).then_some(block))
        .or_else(|| state.world.block_at(above.x, above.y, above.z))
        .is_some_and(|block| super::water_level(&state.registry, block).is_some())
}

impl BucketAction {
    pub(crate) fn pickup(self) -> bool {
        matches!(
            self,
            Self::Pickup | Self::DrainCauldron | Self::FillBottle { .. }
        )
    }

    pub(crate) fn cauldron(self) -> bool {
        matches!(
            self,
            Self::FillCauldron
                | Self::FillIfDry { .. }
                | Self::DrainCauldron
                | Self::FillBottle { cauldron: true }
                | Self::EmptyBottle
        )
    }

    pub(crate) fn consumed_only(self) -> bool {
        matches!(
            self,
            Self::FillIfDry {
                submerged: true,
                ..
            }
        )
    }

    /// Native clicks resolve after prior actors, before validating the debit.
    /// Preapproved builds instead compare a fresh preview to the sealed plan.
    pub(crate) fn resolve_cauldron(state: &TickState, intent: &mut Intent) {
        let IntentKind::Bucket {
            pos,
            action: Self::FillIfDry { filled, submerged },
            exchange,
            ..
        } = &mut intent.kind
        else {
            return;
        };
        let wet = under_water(state, *pos);
        if wet == *submerged {
            return;
        }
        *submerged = wet;
        let footprint = &mut intent.footprint;
        footprint.block_write.clear();
        if !wet && footprint.block_expect[0].1 != *filled {
            footprint.block_write.push((*pos, *filled));
        }
        let consume = !wet
            && state
                .players
                .get(&intent.actor)
                .is_some_and(|p| !p.creative());
        set_exchange(&mut footprint.inv[0], exchange.result(), consume);
    }

    fn play_effects(
        self,
        state: &mut TickState,
        actor: EntityId,
        pos: BlockPos,
        held: u32,
        result: u32,
    ) {
        if self == Self::Evaporate {
            let mut rng = crate::natural_spawn::Rng(
                state.tick ^ ((pos.x as u64) << 40) ^ ((pos.z as u64) << 16) ^ pos.y as u64,
            );
            let pitch = 2.6 + (rng.unit() as f32 - rng.unit() as f32) * 0.8;
            crate::command_sound::play_at_except(
                state,
                crate::vibration::centre(pos),
                "minecraft:block.fire.extinguish",
                crate::command_sound::BLOCKS,
                0.5,
                pitch,
                Some(actor),
            );
            crate::command_particle::evaporation_smoke(state, pos);
            return;
        }

        let filled = if self.pickup() { result } else { held };
        let item = state
            .registry
            .items
            .name_of(filled)
            .expect("planned bucket");
        let sound = match (item.path(), self.pickup()) {
            ("water_bucket", true) => "minecraft:item.bucket.fill",
            ("water_bucket", false) => "minecraft:item.bucket.empty",
            ("axolotl_bucket", false) => "minecraft:item.bucket.empty_axolotl",
            ("tadpole_bucket", false) => "minecraft:item.bucket.empty_tadpole",
            (name, false) if mob_name(name).is_some() => "minecraft:item.bucket.empty_fish",
            ("lava_bucket", true) => "minecraft:item.bucket.fill_lava",
            ("lava_bucket", false) => "minecraft:item.bucket.empty_lava",
            ("powder_snow_bucket", true) => "minecraft:item.bucket.fill_powder_snow",
            ("powder_snow_bucket", false) => "minecraft:item.bucket.empty_powder_snow",
            _ => unreachable!("planned filled bucket"),
        };
        if self.cauldron() {
            crate::command_sound::play_block(state, pos, sound, 1.0, 1.0);
        } else {
            // The ordinary use sound is predicted locally, unlike a cauldron.
            let (origin, source) = if self.pickup() {
                let slot = state.entities.slot_of(actor).expect("bucket player");
                (state.entities.pos(slot), crate::command_sound::PLAYERS)
            } else {
                (crate::vibration::centre(pos), crate::command_sound::BLOCKS)
            };
            crate::command_sound::play_at_except(
                state,
                origin,
                sound,
                source,
                1.0,
                1.0,
                Some(actor),
            );
        }
    }
}

pub(crate) fn cauldron_click(state: &TickState, pos: BlockPos, held: &ItemStack) -> bool {
    let Some(item) = state.registry.items.name_of(held.item_id) else {
        return false;
    };
    (matches!(
        item.as_str(),
        "minecraft:bucket"
            | "minecraft:water_bucket"
            | "minecraft:lava_bucket"
            | "minecraft:powder_snow_bucket"
            | "minecraft:glass_bottle"
    ) || crate::bottles::water(state, held))
        && state
            .world
            .block_at(pos.x, pos.y, pos.z)
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(|entry| {
                matches!(
                    entry.block.id.path(),
                    "cauldron" | "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron"
                )
            })
}

pub(crate) fn plan_cauldron(
    state: &TickState,
    actor: EntityId,
    hand: Hand,
    pos: BlockPos,
    held: &ItemStack,
) -> Option<Intent> {
    if secondary_use(state, actor) {
        return None;
    }
    exchange(state, actor, hand, held, pos, cauldron(state, pos, held)?)
}

pub(crate) fn cauldron(
    state: &TickState,
    pos: BlockPos,
    held: &ItemStack,
) -> Option<(Transfer, BucketAction)> {
    if !vessel_active(state, pos) {
        return None;
    }
    let item = state.registry.items.name_of(held.item_id)?.as_str();
    let bottle = item == "minecraft:glass_bottle";
    if bottle || crate::bottles::water(state, held) {
        let (change, action, product) = crate::bottles::cauldron(state, pos, bottle)?;
        return Some((Transfer::new(change, product), action));
    }
    let current = state.world.block_at(pos.x, pos.y, pos.z)?;
    let entry = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(current))?;
    let path = entry.block.id.path();
    if !matches!(
        path,
        "cauldron" | "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron"
    ) {
        return None;
    }
    let default = |name: &str| {
        state
            .registry
            .blocks
            .block(&Identifier::parse(name).ok()?)
            .map(|block| block.default.0)
    };
    let filled = |name: &str| {
        state
            .registry
            .blocks
            .by_name_and_props(
                &Identifier::parse(name).ok()?,
                &[("level".into(), "3".into())],
            )
            .map(|id| id.0)
    };
    // All three levels must be free. No bucket can replace another stock,
    // even when it has the same kind or the same projected block.
    if item != "minecraft:bucket" && path != "cauldron" {
        return None;
    }
    let (new, result) = match item {
        "minecraft:water_bucket" => (filled("minecraft:water_cauldron")?, "minecraft:bucket"),
        "minecraft:lava_bucket" => (default("minecraft:lava_cauldron")?, "minecraft:bucket"),
        "minecraft:powder_snow_bucket" => (
            filled("minecraft:powder_snow_cauldron")?,
            "minecraft:bucket",
        ),
        "minecraft:bucket" => {
            let full = entry
                .properties
                .iter()
                .any(|(key, value)| key == "level" && value == "3");
            let result = match path {
                "water_cauldron" if full => "minecraft:water_bucket",
                "powder_snow_cauldron" if full => "minecraft:powder_snow_bucket",
                "lava_cauldron" => "minecraft:lava_bucket",
                _ => return None,
            };
            (default("minecraft:cauldron")?, result)
        }
        _ => return None,
    };
    let action = match item {
        "minecraft:bucket" => BucketAction::DrainCauldron,
        "minecraft:water_bucket" => BucketAction::FillCauldron,
        _ => BucketAction::FillIfDry {
            filled: new,
            submerged: under_water(state, pos),
        },
    };
    Some((
        Transfer::new(BucketChange::fixed(pos, new), product(state, result)?),
        action,
    ))
}

fn product(state: &TickState, name: &str) -> Option<ItemStack> {
    Some(ItemStack::new(
        state.registry.items.id_of(&Identifier::parse(name).ok()?)?,
        1,
    ))
}

#[derive(Clone, Copy)]
pub(crate) enum VesselItem {
    Empty,
    Bottle,
    Pour(Fluid, Option<&'static str>),
}

pub(crate) fn vessel_item(state: &TickState, held: &ItemStack) -> Option<VesselItem> {
    let item = state.registry.items.name_of(held.item_id)?;
    match item.as_str() {
        "minecraft:bucket" => Some(VesselItem::Empty),
        "minecraft:glass_bottle" => Some(VesselItem::Bottle),
        "minecraft:water_bucket" => Some(VesselItem::Pour(Fluid::Water, None)),
        "minecraft:lava_bucket" => Some(VesselItem::Pour(Fluid::Lava, None)),
        _ if item.namespace() == "minecraft" => {
            Some(VesselItem::Pour(Fluid::Water, Some(mob_name(item.path())?)))
        }
        _ => None,
    }
}

impl VesselItem {
    fn carried(self) -> Option<Fluid> {
        match self {
            Self::Pour(kind, _) => Some(kind),
            _ => None,
        }
    }

    pub(crate) fn plan(
        self,
        state: &TickState,
        held: &ItemStack,
        pos: BlockPos,
        hit: Option<(Hit, bool)>,
    ) -> Option<(Transfer, BucketAction)> {
        match self {
            Self::Bottle => {
                let (change, _) = BucketChange::draw(state, pos, hydro::BOTTLE)?;
                Some((
                    Transfer::new(change, crate::bottles::product(state, true)?),
                    BucketAction::FillBottle { cauldron: false },
                ))
            }
            Self::Empty => {
                let (change, kind) = BucketChange::draw(state, pos, hydro::BUCKET)?;
                let item = match kind {
                    Fluid::Water => "minecraft:water_bucket",
                    Fluid::Lava => "minecraft:lava_bucket",
                };
                Some((
                    Transfer::new(change, product(state, item)?),
                    BucketAction::Pickup,
                ))
            }
            Self::Pour(kind, mob) => {
                let change = match hit {
                    Some((hit, sneak)) => bucket_change(state, hit, Some(kind), sneak)?,
                    None => bucket_previous(state, pos, kind)?,
                };
                let mut transfer = Transfer::new(change, product(state, "minecraft:bucket")?);
                if let Some(name) = mob {
                    transfer.release = Some(Release::plan(state, name, transfer.change.pos, held)?);
                }
                let action = if kind == Fluid::Water && state.dimension.water_evaporates() {
                    BucketAction::Evaporate
                } else {
                    BucketAction::Pour
                };
                Some((transfer, action))
            }
        }
    }
}

/// One clip serves native use, read-only build preview and prediction repair.
pub(crate) struct BucketRay<'a> {
    actor: EntityId,
    hand: Hand,
    held: &'a ItemStack,
    item: VesselItem,
    hit: Option<Hit>,
}

impl<'a> BucketRay<'a> {
    pub(crate) fn cast(
        state: &'a TickState,
        actor: EntityId,
        hand: Hand,
        eye: [f64; 3],
        yaw: f32,
        pitch: f32,
    ) -> Option<Self> {
        let player = state.players.get(&actor)?;
        let held = player.inventory.slots.get(held_slot_index(player, hand))?;
        if held.is_empty() {
            return None;
        }
        let item = vessel_item(state, held)?;
        let reach = player
            .effective_attribute("block_interaction_range")
            .unwrap_or(4.5);
        Some(Self {
            actor,
            hand,
            held,
            item,
            hit: bucket_clip(state, eye, yaw, pitch, item.carried(), reach),
        })
    }

    pub(crate) fn prediction(&self) -> Option<[BlockPos; 2]> {
        let hit = self.hit?;
        Some([hit.pos, offset(hit.pos, hit.face)])
    }

    pub(crate) fn plan(&self, state: &TickState) -> Option<Intent> {
        let hit = self.hit?;
        let sneak = secondary_use(state, self.actor);
        let plan = self
            .item
            .plan(state, self.held, hit.pos, Some((hit, sneak)))?;
        exchange(state, self.actor, self.hand, self.held, hit.pos, plan)
    }
}
