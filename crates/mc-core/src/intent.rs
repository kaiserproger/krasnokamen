//! Deterministic intent merge (ADR 0013 "Tick and merge", decision K1).
//!
//! Every entity (and the input step for players) emits intents against
//! snapshot `t`. Each intent declares its complete footprint: the targets it
//! changes and the sources it consumes. Merge applies intents one at a time
//! in a fixed order (tick-stable actor id, then intent sequence) against the
//! accumulated merge state; an intent whose footprint no longer validates is
//! rejected whole. Intents with disjoint footprints may be applied in
//! parallel; the result equals the serial order.
//!
//! Inventory claims inside a footprint are data here; the `inventory` module
//! (owned separately) validates and applies them through [`InventoryLedger`].

use crate::boundary::BlockPos;
use mc_domain::EntityId;

/// One validated inventory slot claim inside a footprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvClaim {
    /// Owning player entity.
    pub owner: EntityId,
    /// Slot index in the owner's inventory.
    pub slot: u16,
    /// Expected item protocol id before the tick.
    pub expect_item: u32,
    /// Expected count before the tick.
    pub expect_count: i32,
    /// Count removed by this intent.
    pub take: i32,
    /// Item placed back (crafting result, container swap), if any.
    pub put_item: Option<u32>,
    /// Count placed back.
    pub put_count: i32,
}

/// Complete footprint of one intent. Validation is all-or-nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Footprint {
    /// Entities read (must still be alive).
    pub entity_reads: Vec<EntityId>,
    /// Entities mutated (must still be alive).
    pub entity_writes: Vec<EntityId>,
    /// Item entity consumed whole (pickup, merge). At most one winner.
    pub item_take: Option<EntityId>,
    /// `(position, expected state before the tick)` preconditions.
    pub block_expect: Vec<(BlockPos, u32)>,
    /// `(position, new state)` writes, applied on acceptance.
    pub block_write: Vec<(BlockPos, u32)>,
    /// Inventory slot claims, validated by the inventory module.
    pub inv: Vec<InvClaim>,
}

/// Hit context captured before the source can move or a projectile despawns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DamageSource {
    Melee {
        attacker: EntityId,
        position: [f64; 3],
        yaw: f32,
        bonus_knockback: f64,
        sweep: bool,
        /// Captured before weapon wear or later inventory inputs change the stack.
        fire_ticks: u32,
        bane_ticks: u32,
    },
    /// Mace context captured before weapon wear; ordinary melee callers stay unchanged.
    Mace {
        attacker: EntityId,
        position: [f64; 3],
        yaw: f32,
        bonus_knockback: f64,
        fire_ticks: u32,
        bane_ticks: u32,
        attack: mc_survival::combat::MaceAttack,
    },
    /// Sweep knockback follows the attacker's yaw, not the victim's position.
    Sweep {
        attacker: EntityId,
        primary: EntityId,
        position: [f64; 3],
        yaw: f32,
        fire_ticks: u32,
        bane_ticks: u32,
    },
    /// Horizontal flight velocity, not the owner's position.
    Projectile {
        projectile: EntityId,
        /// Retained before the direct entity can disappear; loot predicates
        /// distinguish arrows, fireballs, skulls and other projectile types.
        direct_type_id: u32,
        owner: EntityId,
        velocity: [f64; 2],
        punch: u32,
        flame: bool,
    },
    /// Explosion origin and attribution survive removal of the source entity.
    Explosion {
        source: Option<EntityId>,
        position: [f64; 3],
        /// Captured while the living source still exists (creepers leave before merge).
        kill_credit: Option<(EntityId, u32)>,
    },
    /// Explicit `/damage` identity and attribution, captured before merge.
    Command {
        connection: mc_domain::ConnectionId,
        damage_type: &'static str,
        direct: Option<(EntityId, u32)>,
        cause: Option<(EntityId, u32)>,
        position: Option<[f64; 3]>,
    },
}

/// Vanilla damage identity of a `kind` hit from `source`, for wire publication
/// and advancement tags: a command names its type, a falling mace smashes and a
/// projectile names its projectile; otherwise the kind decides.
pub(crate) fn hit_type_name(
    kind: mc_survival::DamageKind,
    source: Option<DamageSource>,
    player_attack: bool,
) -> &'static str {
    use mc_survival::DamageKind;
    match (kind, source) {
        (_, Some(DamageSource::Command { damage_type, .. })) => damage_type,
        (DamageKind::Melee, Some(DamageSource::Mace { attack, .. }))
            if attack.fall_distance > 0.0 =>
        {
            "minecraft:mace_smash"
        }
        (DamageKind::Projectile, Some(DamageSource::Projectile { direct_type_id, .. })) => {
            match mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(direct_type_id)
                .map(|contract| contract.name)
            {
                Some("minecraft:trident") => "minecraft:trident",
                Some("minecraft:arrow" | "minecraft:spectral_arrow") => "minecraft:arrow",
                _ => "minecraft:thrown",
            }
        }
        _ => kind.type_name(player_attack),
    }
}

/// Registry id of [`hit_type_name`].
pub(crate) fn hit_type_id(
    kind: mc_survival::DamageKind,
    source: Option<DamageSource>,
    player_attack: bool,
) -> i32 {
    mc_survival::damage_type_id(hit_type_name(kind, source, player_attack))
}

/// Liquid exchanges may have no wire delta (evaporation or fractional stock).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BucketAction {
    Pickup,
    Pour,
    Evaporate,
    DrainCauldron,
    FillCauldron,
    FillBottle {
        cauldron: bool,
    },
    EmptyBottle,
    /// Lava and powder snow return CONSUME instead of filling under water.
    /// Keep the intended state so an earlier pickup can uncover the cauldron.
    FillIfDry {
        filled: u32,
        submerged: bool,
    },
}

/// What the intent does once its footprint validates.
#[derive(Debug, Clone, PartialEq)]
pub enum IntentKind {
    /// A client approval is validated and consumed only at the actual merge,
    /// after later inputs and the entity phase can no longer change its context.
    AuthorizedBuild {
        authorization: crate::build_precommit::AuthorizedBuild,
    },
    /// Claim a due custom attack's exact native equipment and resources at merge.
    PhysicalAttack {
        started_tick: u64,
    },
    /// A custom projectile retains its admitted physical impact descriptor.
    PhysicalDamageEntity {
        target: EntityId,
        impact: crate::physical_defense::PhysicalImpact,
        source: Option<DamageSource>,
    },
    /// Deal `amount` damage to `target`.
    DamageEntity {
        target: EntityId,
        amount: f32,
        /// How armor and enchantments reduce it.
        kind: mc_survival::DamageKind,
        source: Option<DamageSource>,
    },
    /// Take `count` items from an item entity.
    PickupItem {
        item: EntityId,
        count: i32,
    },
    /// Break the block (footprint carries expect + write air).
    BreakBlock {
        pos: BlockPos,
    },
    /// Place the block (footprint carries expect + write state).
    PlaceBlock {
        pos: BlockPos,
        state: u32,
    },
    /// Spawn a child entity at a position.
    SpawnChild {
        pos: [f64; 3],
        type_id: u32,
        health: f32,
    },
    /// Consume both parents' love, apply cooldown, and stage their child.
    Breed {
        partner: EntityId,
        child_pos: [f64; 3],
        child_type: u32,
    },
    /// Feed breeding food: `target` falls in love (the footprint's
    /// inventory claim takes the food).
    FeedAnimal {
        target: EntityId,
    },
    DolphinFeed {
        plan: crate::dolphin::FeedPlan,
    },
    /// Hand use of an interactive block (door, trapdoor, fence gate,
    /// lever): the footprint carries the expected and toggled states.
    UseBlock {
        pos: BlockPos,
        hand: Option<mc_domain::Hand>,
    },
    /// Native animal harvesting; the exact held stack is checked at merge.
    HarvestAnimal {
        plan: crate::entity_life::HarvestPlan,
    },
    MountInteract {
        plan: crate::mounts::Plan,
    },
    /// The same hand, liquid preimage and complete product win or lose together.
    Bucket {
        pos: BlockPos,
        /// BucketItem.use retains the initial placePos even when emptyContents
        /// recurses onto the adjacent face.
        trigger_pos: BlockPos,
        action: BucketAction,
        exchange: Box<crate::fluids::Exchange>,
    },
    /// Cultivation or shovel flattening, with held-tool wear on acceptance.
    Cultivate {
        pos: BlockPos,
        hand: mc_domain::Hand,
        held: Box<mc_data::ItemStack>,
        wear: i32,
    },
    /// A supported landing converts farmland; no mining loot or tool payment.
    TrampleFarmland,
    /// A plugin-authored block tool replaces the target block: the footprint
    /// rewrites it, `wear` is the damage the held tool takes on acceptance and
    /// `give` is the item granted to the player (dropped if the inventory is full).
    BlockTool {
        wear: i32,
        give: Option<u32>,
    },
    /// Successful composter fill; the debit and level change commit together.
    ComposterFill {
        pos: BlockPos,
        maturing: bool,
    },
    /// A creeper-style blast of `power` at `center` (vanilla
    /// `Level.explode` with block interaction): breaks blocks by their blast
    /// resistance and hurts entities by distance and exposure (damage scaled
    /// by world difficulty). The footprint is empty: the blast applies
    /// whole at merge, to whatever stands there then.
    Explode {
        center: [f64; 3],
        power: f32,
        /// The mob behind the blast, preserved even when it leaves before
        /// merge. `None` is a non-mob blast; `Some` selects the per-mob
        /// `mobGriefing` switch that decides block damage.
        mob_grief: Option<crate::command_rules::MobGrief>,
        kill_credit: Option<(EntityId, u32)>,
    },
    /// A bed/anchor blast: atomically remove its claimed block cells first,
    /// then hurt every nearby entity, including the triggering player.
    EnvironmentalExplosion {
        center: [f64; 3],
        power: f32,
    },
    /// Select a charged anchor, after its block precondition validates.
    SetRespawn {
        pos: BlockPos,
    },
}

/// One intent from one actor in one tick.
#[derive(Debug, Clone, PartialEq)]
pub struct Intent {
    /// Tick-stable actor: wire entity id.
    pub actor: EntityId,
    /// Per-actor sequence within the tick.
    pub seq: u32,
    /// Effect on acceptance.
    pub kind: IntentKind,
    /// Complete footprint; validated whole.
    pub footprint: Footprint,
}

impl Intent {
    /// Fixed merge order: actor id, then sequence.
    pub fn order_key(&self) -> (EntityId, u32) {
        (self.actor, self.seq)
    }
}

/// Inventory state access for footprint validation. Implemented by the
/// `inventory` module over authoritative player inventories.
pub trait InventoryLedger {
    /// Whether every claim in `claims` validates against current state.
    fn check(&self, claims: &[InvClaim]) -> bool;
    /// Apply validated claims. Called only after [`InventoryLedger::check`].
    fn apply(&mut self, claims: &[InvClaim]);
}

/// No-op ledger for tests without inventories.
#[derive(Debug, Default)]
pub struct EmptyLedger;

impl InventoryLedger for EmptyLedger {
    fn check(&self, claims: &[InvClaim]) -> bool {
        claims.is_empty()
    }

    fn apply(&mut self, _claims: &[InvClaim]) {}
}

/// Sort intents into merge order (stable).
pub fn sort_intents(intents: &mut [Intent]) {
    intents.sort_by_key(Intent::order_key);
}

/// Whether two footprints touch disjoint state and may merge in parallel.
pub fn footprints_disjoint(a: &Footprint, b: &Footprint) -> bool {
    if a.item_take.is_some() && a.item_take == b.item_take {
        return false;
    }
    if a.entity_writes.iter().any(|id| {
        b.entity_writes.contains(id) || b.entity_reads.contains(id) || Some(*id) == b.item_take
    }) {
        return false;
    }
    if b.entity_writes
        .iter()
        .any(|id| a.entity_reads.contains(id) || Some(*id) == a.item_take)
    {
        return false;
    }
    if a.block_write
        .iter()
        .any(|(pos, _)| b.block_write.iter().any(|(other, _)| pos == other))
    {
        return false;
    }
    if a.inv.iter().any(|claim| {
        b.inv
            .iter()
            .any(|other| claim.owner == other.owner && claim.slot == other.slot)
    }) {
        return false;
    }
    true
}
