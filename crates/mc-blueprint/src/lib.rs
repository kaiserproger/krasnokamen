//! Mob blueprints as data (ADR 0013 "Mob blueprints", ADR 0016 capabilities).
//!
//! A mob type, vanilla or data-defined, is an owned blueprint: movement class,
//! prioritized goals, sensors, parameters and [`Capabilities`]. The entity
//! phase executes blueprints natively; a behaviour several types share is a
//! capability read from the blueprint, never a type-name branch. Built-in
//! vanilla blueprints stay Rust data ([`vanilla_blueprints`]); data-defined
//! blueprints enter through [`MobBlueprintDef::admit`] and fail closed on any
//! field outside its [`limits`].

pub mod species;

use std::ops::RangeInclusive;
use std::sync::LazyLock;

use crate::species::AquaticControl;
use mc_data::entity_types::{HORSE, HUSK, VILLAGER};

/// Vanilla body dimensions of a registered entity type, widened from the f32
/// contract (R6 G1). One source for every hand-written half width and height in
/// the core: a 0.6-wide body is exactly `f64::from(0.6f32) / 2.0`, so a clip can
/// never leave it a rounding step inside a block.
/// The vanilla type name of the player body; one literal keys every player
/// contract lookup in the crate.
pub const PLAYER_TYPE_NAME: &str = "minecraft:player";

/// The vanilla type name of the falling block (a non-living body with a
/// contract entry of its own).
pub const FALLING_BLOCK_TYPE_NAME: &str = "minecraft:falling_block";

pub fn contract_dimensions(name: &str) -> mc_data::entity_types::EntityDimensions {
    mc_data::entity_types::entity_type_contract_26_1_2_by_name(name)
        .map(mc_data::entity_types::canonical_dimensions)
        .expect("the vanilla entity contract carries every simulated type")
}

pub static PLAYER_BODY: LazyLock<mc_data::entity_types::EntityDimensions> =
    LazyLock::new(|| contract_dimensions(PLAYER_TYPE_NAME));

/// Vanilla `Pose.FALL_FLYING` body height (`EntityDimensions.scalable(0.6F, 0.6F)`),
/// widened exactly from the f32 contract.
pub const PLAYER_FALL_FLYING_HEIGHT: f64 = 0.6_f32 as f64;

/// Vanilla `Pose.CROUCHING` body height (`EntityDimensions.scalable(0.6F, 1.5F)`).
pub const PLAYER_CROUCHING_HEIGHT: f64 = 1.5_f32 as f64;

/// Vanilla `Pose.SLEEPING` square body (`EntityDimensions.scalable(0.2F, 0.2F)`).
pub const SLEEPING_POSE_SIZE: f64 = 0.2_f32 as f64;

/// 26.3 `Hoglin.getDefaultDimensions` selects `BABY_DIMENSIONS` instead of
/// applying `LivingEntity.getAgeScale` to the adult body.
pub const BABY_HOGLIN_BODY: mc_data::entity_types::EntityDimensions =
    mc_data::entity_types::EntityDimensions::new(0.75, 0.85_f32 as f64, Some(0.625));

const SLEEPING_BODY: (f64, f64) = (SLEEPING_POSE_SIZE / 2.0, SLEEPING_POSE_SIZE);

fn age_size(name: &str, adult: (f64, f64), baby: bool) -> (f64, f64) {
    if !baby {
        adult
    } else if name == "minecraft:hoglin" {
        (BABY_HOGLIN_BODY.half_width(), BABY_HOGLIN_BODY.height)
    } else {
        (adult.0 * 0.5, adult.1 * 0.5)
    }
}

/// Live half width and height from the blueprint's exact contract body.
pub fn blueprint_dimensions(blueprint: &MobBlueprint, baby: bool, sleeping: bool) -> (f64, f64) {
    if sleeping {
        return SLEEPING_BODY;
    }
    age_size(
        &blueprint.name,
        (blueprint.half_width, blueprint.height),
        baby,
    )
}

/// Live half width and height of a registered vanilla type.
pub fn living_dimensions(name: &str, baby: bool, sleeping: bool) -> (f64, f64) {
    if sleeping {
        return SLEEPING_BODY;
    }
    let dimensions = contract_dimensions(name);
    age_size(name, (dimensions.half_width(), dimensions.height), baby)
}

pub static FALLING_BLOCK_BODY: LazyLock<mc_data::entity_types::EntityDimensions> =
    LazyLock::new(|| contract_dimensions(FALLING_BLOCK_TYPE_NAME));

/// How the entity phase moves this mob. Selects a [`mc_physics`]
/// [`PhysicsConfig`](mc_physics::PhysicsConfig), never a type-name branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementClass {
    /// Terrestrial walker with gravity, friction, step height.
    Walker,
    /// Aquatic swimmer.
    Swimmer,
    /// Free-flight steering with collision and no terrestrial gravity.
    Flyer,
    /// Ground locomotion on land and swimming when immersed.
    Amphibious,
    /// Living stationary baseline; no autonomous locomotion.
    Stationary,
    /// Item entity: gravity + drag, no AI.
    Item,
    /// Player-controlled: validated client movement, no AI.
    Player,
    /// Ballistic projectile (arrow): flies, sticks, no steering.
    Projectile,
}

/// One steering goal with a priority. Lower number runs first; the first
/// goal that produces an intent wins for this tick.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    /// Priority; evaluated in ascending order.
    pub priority: u8,
    /// What the goal does.
    pub kind: GoalKind,
}

/// Goal behaviours the entity phase executes natively.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalKind {
    /// Panic movement when burning or recently hurt.
    FleeFire,
    /// Melee-chase the nearest visible player within follow range.
    MeleeChase,
    /// Melee attack when in reach.
    MeleeAttack,
    /// Wander to a random nearby point.
    Wander,
    /// Drift in water.
    Swim,
    /// Seek a breeding partner when in love; produce a child.
    Breed,
    /// Do nothing (item entities, players).
    Idle,
    /// Keep a bow's distance from the nearest visible player and shoot
    /// arrows at it (vanilla `RangedBowAttackGoal`).
    RangedAttack,
    /// Start a fuse next to a visible player and explode at the end
    /// (vanilla creeper `SwellGoal`); the blast is [`Capabilities::explodes`].
    Swell,
    /// Fly the ballistic arrow path.
    Projectile,
    /// Timed native ranged and auxiliary lifecycle goals.
    BlazeBurst,
    SiegeShot,
    Crossbow,
    Alchemist,
    WindCharge,
    Beam,
    ElderBeam,
    SonicBoom,
    Fangs,
    HomingShot,
    WitherBarrage,
    FangLife,
    VexLife,
}

/// What the mob can perceive this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sensors {
    /// Sight radius in blocks.
    pub sight_range: f32,
    /// Attack reach in blocks.
    pub attack_reach: f32,
}

/// Tunable parameters; every magic number for this mob lives here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobParams {
    /// Max health.
    pub max_health: f32,
    /// Walk speed in blocks/second, or movement attribute × 10 for `relative_walk`.
    pub speed: f32,
    /// Melee damage per hit.
    pub attack_damage: f32,
    /// Ticks of pickup/merge immunity for fresh item entities.
    pub pickup_delay: u32,
    /// Breeding cooldown in ticks after giving birth.
    pub breed_cooldown: u32,
    /// Natural armor points before equipment (vanilla `armor` attribute).
    pub armor: f64,
    /// Knockback resistance before equipment, `0..=1`.
    pub knockback_resistance: f64,
}

/// Native behaviours a blueprint opts into. Each one is executed by exactly
/// one generic system for every blueprint that sets it (ADR 0016).
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capabilities {
    /// Ignites under open sky by day (vanilla `isSunBurnTick` mobs).
    pub burns_in_daylight: bool,
    /// Reduces magic, poison and thorns damage by 85 percent (vanilla witch).
    pub resists_magic: bool,
    /// Acquires targets below local brightness eight; retaliation bypasses it.
    pub dark_aggro_only: bool,
    /// Uses the zombie-family aggressive-arms metadata while chasing.
    pub aggressive_arms: bool,
    /// One drowning damage per tick in water or rain (vanilla
    /// `isSensitiveToWater`).
    pub hurt_by_water: bool,
    /// Never owes fall damage (`#minecraft:fall_damage_immune`).
    pub fall_damage_immune: bool,
    /// Climbs a horizontal obstacle at 0.2 blocks per tick (vanilla spiders).
    pub climbs_walls: bool,
    /// Resolve melee reach against the target box and held item rather than a fixed radius.
    pub melee_contact: bool,
    /// Age-dependent recovery; adults roll melee damage, juveniles use a fixed base.
    pub age_rolled_melee: Option<AgeRolledMelee>,
    /// Uses SpiderAttackGoal contact reach and a grounded LeapAtTargetGoal.
    pub spider_attack: bool,
    /// Uses the vanilla float goal in sufficiently deep fluid.
    pub floats_in_fluid: bool,
    /// Walker steering supplies MoveControl input, not a standing velocity.
    pub relative_walk: bool,
    /// Keeps the head on the body: the vanilla body controller of this mob
    /// overrides `BodyRotationControl` and never lags the head (Shulker's empty
    /// `clientTick`, `Phantom$PhantomBodyRotationControl`,
    /// `HappyGhast$HappyGhastBodyRotationControl`, 26.1.2 javap).
    pub head_follows_body: bool,
    /// Locomotion is vanilla `Slime$SlimeMoveControl`: no ground traction
    /// between hops, a jump every 10..29 ticks with `LivingEntity.jumpFromGround`
    /// power, head glued to the body. `MagmaCube.getJumpDelay` multiplies the
    /// delay by four and adds `size * 0.1` blocks/tick to the jump (26.3 javap -c).
    pub hops: bool,
    /// `MagmaCube.getJumpDelay` multiplier (1 for a slime, 4 for a magma cube).
    pub hop_delay_scale: u64,
    /// `MagmaCube.jumpFromGround` size bonus, blocks per tick per size. Nonzero
    /// for a magma cube only; that is how `isDealsDamage` (any magma size, slime
    /// size > 1) is derived for the aggressive jump delay.
    pub hop_lift_per_size: f64,
    /// Avoids unrolled armadillos within six blocks (Spider.registerGoals).
    pub avoids_armadillos: bool,
    /// Instant health harms and instant damage heals (vanilla undead).
    pub inverted_healing: bool,
    /// Swimmer steering family.
    pub aquatic: AquaticControl,
    /// Fuse length and blast of the [`GoalKind::Swell`] goal.
    pub explodes: Option<Explosion>,
    /// Follow players holding a breeding-food stack, without consuming it.
    pub temptable: bool,
    /// Juveniles follow nearby adults of their blueprint.
    pub follows_adults: bool,
    /// Reciprocal partner/offspring rule for a different blueprint.
    pub crossbreed: Option<Crossbreed>,
    pub leashable: bool,
    pub ageable: bool,
    pub milkable: bool,
    pub equipment_pickup: bool,
    pub prefers_gold_equipment: bool,
    pub prefers_trident: bool,
    pub breeding: BreedingRule,
    pub equipment: EquipmentLoadout,
    pub poison_melee: bool,
    pub poison_arrows: bool,
    /// Longer recovery and a thirty-second Weakness I payload.
    pub parched_bow: bool,
    pub immune_to_weakness: bool,
    pub hurt_by_snowballs: bool,
    pub ignores_wind_charges: bool,
    pub splits_on_death: bool,
    pub slime_spawn_rules: bool,
    pub ignores_nether_spawn_light: bool,
    pub hunts_villagers: bool,
    pub hunts_monsters: bool,
    pub hunts_living: bool,
    pub ignored_by_monster_hunters: bool,
    pub ignored_by_living_hunters: bool,
    pub guard_hostile: bool,
    pub taming: TamingProfile,
    pub riding: RidingProfile,
    pub food: Option<MobFood>,
    pub size_profile: SizeProfile,
    pub equine_body_armor: bool,
    /// Vanilla target for a mob that converts after sustained eye immersion.
    #[serde(skip)]
    pub drowns_to: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgeRolledMelee {
    /// Minimum number of simulated ticks between swings, not the brain memory TTL.
    pub adult_interval: u8,
    pub baby_interval: u8,
    pub baby_damage: f32,
}

/// Shared eligibility for breeding, independent of client presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreedingRule {
    #[default]
    Unrestricted,
    TamedStanding,
    /// Cats: feeding enters love while sitting; only a both-sitting pair
    /// refuses the birth (checked in `entity_life::breeding::valid`).
    TamedOneStanding,
    TamedHealthyUnmounted,
    Sterile,
}

/// Native randomized equipment policies. Draw order is part of vanilla behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EquipmentLoadout {
    #[default]
    None,
    BowArmor,
    RareToolArmor,
    StoneSword,
    GoldSwordOrCrossbow,
    GoldSword,
    GoldAxe,
    IronAxe,
    Crossbow,
    BoundIronSword,
    Aquatic,
}

/// Size-scaled stats. Metadata requires the Slime presentation layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeProfile {
    #[default]
    None,
    Slime,
    Armored,
}

impl SizeProfile {
    /// Vanilla presentation layout. A custom blueprint still chooses its own behavior.
    pub fn vanilla(name: &str) -> Self {
        match name {
            "minecraft:slime" => Self::Slime,
            "minecraft:magma_cube" => Self::Armored,
            _ => Self::None,
        }
    }
}

/// Native tame/feed families; wire metadata remains presentation-specific.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TamingProfile {
    #[default]
    None,
    BonePet,
    FishPet,
    SeedPet,
    TrustFish,
    Equine,
    PackEquine,
    SterileEquine,
}

impl TamingProfile {
    /// Vanilla defaults and the wire family for a presented species.
    pub fn vanilla(name: &str) -> Self {
        match name {
            "minecraft:wolf" => Self::BonePet,
            "minecraft:cat" => Self::FishPet,
            "minecraft:parrot" => Self::SeedPet,
            "minecraft:ocelot" => Self::TrustFish,
            HORSE | "minecraft:donkey" => Self::Equine,
            "minecraft:mule" => Self::SterileEquine,
            "minecraft:llama" | "minecraft:trader_llama" => Self::PackEquine,
            _ => Self::None,
        }
    }

    pub fn pet(self) -> bool {
        self.collared() || self == Self::SeedPet
    }

    pub fn equine(self) -> bool {
        matches!(self, Self::Equine | Self::PackEquine | Self::SterileEquine)
    }
    pub fn collared(self) -> bool {
        matches!(self, Self::BonePet | Self::FishPet)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RidingProfile {
    #[default]
    None,
    Saddle,
    TamedSaddle,
    Unsteered,
    CarrotStick,
    FungusStick,
    Harness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobFood {
    Wolf,
    Cat,
    Parrot,
    Horse,
    Llama,
    Pig,
    Strider,
    Camel,
}

/// Both parents must declare the same offspring and each other's key.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Crossbreed {
    pub partner: u32,
    pub offspring: u32,
}

/// The blast a [`GoalKind::Swell`] fuse ends in.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Explosion {
    /// Blast power (vanilla creeper `explosionRadius` 3).
    pub power: f32,
    /// Fuse length in ticks (vanilla `maxSwell` 30).
    pub fuse_ticks: u32,
    /// Whether the blast may break blocks. When true the `mob_griefing`
    /// gamerule and the creeper block-damage switch still apply.
    pub griefing: bool,
}

/// Creeper fuse length in ticks (vanilla `maxSwell`).
pub const FUSE_TICKS: u32 = 30;
/// Vanilla creeper blast power (`explosionRadius` 3, uncharged).
pub const CREEPER_POWER: f32 = 3.0;

/// Vanilla categories, caps and despawn distances share the data contract.
use mc_data::entity_types::MobCategory;

/// One mob type as data.
#[derive(Debug, Clone, PartialEq)]
pub struct MobBlueprint {
    /// Namespaced id, e.g. `minecraft:zombie` or `example:sky_creeper`.
    pub name: String,
    /// Blueprint key: the protocol entity type id of a vanilla blueprint, a
    /// [`CUSTOM_TYPE_FLAG`] key of a data-defined one (see [`wire_type_id`]).
    pub type_id: u32,
    /// Movement/physics class.
    pub movement: MovementClass,
    /// Goals sorted by priority ascending.
    pub goals: Vec<Goal>,
    /// Sensors.
    pub sensors: Sensors,
    /// Parameters.
    pub params: MobParams,
    /// Body dimensions for physics.
    pub half_width: f64,
    /// Body height for physics.
    pub height: f64,
    /// Offspring protocol type id for the Breed goal (`None` = no children).
    pub offspring: Option<u32>,
    /// Items that put this mob in love (Breed goal), resolved item ids.
    pub breed_food: Vec<u32>,
    /// Vanilla entity loot table rolled on death.
    pub loot_table: Option<mc_data::Identifier>,
    /// Natural spawn and despawn category.
    pub category: MobCategory,
    /// Grows wool (vanilla sheep): a color rolled at spawn rides the
    /// [`SHEEP_WOOL_DATA_INDEX`] entity data and picks the wool loot.
    pub wool: bool,
    /// Baseline relative spawn weight (`SpawnerData`); used for monsters.
    /// Creature weights and herd counts come from the resident biome table.
    pub spawn_weight: u32,
    /// Shared native behaviours.
    pub capabilities: Capabilities,
}

/// Keys of data-defined blueprints carry this bit. Bits 16..31 hold the
/// registration ordinal, bits 0..16 the vanilla protocol type the client is
/// shown: the protocol cannot add entity types.
pub const CUSTOM_TYPE_FLAG: u32 = 1 << 31;

/// Protocol entity type id clients see for a blueprint key.
#[must_use]
pub const fn wire_type_id(type_id: u32) -> u32 {
    if type_id & CUSTOM_TYPE_FLAG == 0 {
        type_id
    } else {
        type_id & 0xFFFF
    }
}

/// Bounds of every data-defined blueprint parameter (ADR 0016). Native
/// parameters spend core tick CPU that no plugin fuel pays for, so each one
/// is bounded at admission: search radius (target-grid cells per query),
/// speed (swept-collision length per tick), blast power (ray length and the
/// entity query radius) and fuse (blast cadence per exploder).
pub mod limits {
    use std::ops::RangeInclusive;

    /// Data-defined blueprints one registry admits.
    pub const MAX_CUSTOM_BLUEPRINTS: usize = 64;
    /// Goals one data-defined blueprint schedules.
    pub const MAX_GOALS: usize = 8;
    /// Highest goal priority.
    pub const MAX_GOAL_PRIORITY: u8 = 15;
    pub const MAX_HEALTH: RangeInclusive<f32> = 1.0..=1024.0;
    /// Blocks per second (0.8 blocks per tick).
    pub const SPEED: RangeInclusive<f32> = 0.0..=16.0;
    pub const ATTACK_DAMAGE: RangeInclusive<f32> = 0.0..=100.0;
    /// Blocks; four chunks, at most 9x9 target-grid cells per search.
    pub const SIGHT_RANGE: RangeInclusive<f32> = 0.0..=64.0;
    /// Blocks; also at most the sight range.
    pub const ATTACK_REACH: RangeInclusive<f32> = 0.0..=24.0;
    pub const ARMOR: RangeInclusive<f64> = 0.0..=30.0;
    pub const KNOCKBACK_RESISTANCE: RangeInclusive<f64> = 0.0..=1.0;
    /// Charged-creeper power at most.
    pub const EXPLOSION_POWER: RangeInclusive<f32> = 0.5..=6.0;
    pub const FUSE_TICKS: RangeInclusive<u32> = 10..=600;
    /// Presentation body half width in blocks: the contact-hazard scan
    /// envelope (`contact_hazards::contact_cells` clamps at 2.0).
    pub const BODY_HALF_WIDTH: RangeInclusive<f64> = 0.0..=2.0;
    /// Presentation body height in blocks: the same envelope (clamped at 6.0).
    pub const BODY_HEIGHT: RangeInclusive<f64> = 0.0..=6.0;
}

/// Presentation types whose client entity needs server-side state a
/// data-defined mob never gets: the client `EnderDragon` creates eight part
/// entities at wire ids parent+1..=8, which only `end_fight` reserves.
const REFUSED_PRESENTATIONS: [&str; 1] = ["minecraft:ender_dragon"];

/// Goals a data-defined blueprint may schedule: the generic executors that
/// need no per-type state.
const DATA_GOALS: [GoalKind; 8] = [
    GoalKind::FleeFire,
    GoalKind::MeleeChase,
    GoalKind::MeleeAttack,
    GoalKind::Wander,
    GoalKind::Swim,
    GoalKind::Idle,
    GoalKind::RangedAttack,
    GoalKind::Swell,
];

/// One data-defined mob type, read from JSON. Unknown fields are rejected;
/// [`MobBlueprintDef::admit`] enforces the [`limits`].
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobBlueprintDef {
    /// Namespaced id outside the `minecraft` namespace.
    pub id: mc_data::Identifier,
    /// Vanilla living type clients render; its hitbox and entity-data layout
    /// are the blueprint's body dimensions and wire metadata.
    pub presents_as: mc_data::Identifier,
    /// Vanilla `MobCategory` name (`monster`, `creature`, ...).
    pub category: String,
    pub movement: MovementClass,
    pub goals: Vec<Goal>,
    pub sight_range: f32,
    pub attack_reach: f32,
    pub max_health: f32,
    pub speed: f32,
    pub attack_damage: f32,
    #[serde(default)]
    pub armor: f64,
    #[serde(default)]
    pub knockback_resistance: f64,
    /// Vanilla entity loot table rolled on death.
    #[serde(default)]
    pub loot_table: Option<mc_data::Identifier>,
    #[serde(default)]
    pub capabilities: Capabilities,
}

fn bounded<T: PartialOrd + std::fmt::Display>(
    field: &str,
    value: T,
    range: &RangeInclusive<T>,
) -> Result<(), String> {
    if range.contains(&value) {
        Ok(())
    } else {
        Err(format!(
            "{field} {value} outside {}..={}",
            range.start(),
            range.end()
        ))
    }
}

impl MobBlueprintDef {
    /// Parse one definition; unknown fields and wrong types are errors.
    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|error| format!("mob blueprint: {error}"))
    }

    /// Validate against the [`limits`] and build the blueprint with key
    /// `ordinal`. Any violation is a load error naming the field.
    pub fn admit(
        mut self,
        ordinal: usize,
        entity_types: &mc_data::entity_types::EntityTypeRegistry,
        entity_loot: &mc_data::loot::entity_26_1_2::EntityLootCatalog,
    ) -> Result<MobBlueprint, String> {
        self.check(ordinal, entity_types, entity_loot)
            .map_err(|error| format!("mob blueprint {}: {error}", self.id))?;
        let wire = entity_types.id_of(&self.presents_as).expect("checked");
        let facts = entity_types.facts_of(&self.presents_as).expect("checked");
        self.goals.sort_by_key(|goal| goal.priority);
        Ok(MobBlueprint {
            name: self.id.as_str().to_owned(),
            type_id: CUSTOM_TYPE_FLAG | ((ordinal as u32) << 16) | wire,
            movement: self.movement,
            goals: self.goals,
            sensors: Sensors {
                sight_range: self.sight_range,
                attack_reach: self.attack_reach,
            },
            params: MobParams {
                max_health: self.max_health,
                speed: self.speed,
                attack_damage: self.attack_damage,
                pickup_delay: 0,
                breed_cooldown: 0,
                armor: self.armor,
                knockback_resistance: self.knockback_resistance,
            },
            half_width: facts.dimensions.half_width(),
            height: facts.dimensions.height,
            offspring: None,
            breed_food: Vec::new(),
            loot_table: self.loot_table,
            category: category(&self.category).expect("checked"),
            wool: false,
            spawn_weight: 0,
            capabilities: self.capabilities,
        })
    }

    fn check(
        &self,
        ordinal: usize,
        entity_types: &mc_data::entity_types::EntityTypeRegistry,
        entity_loot: &mc_data::loot::entity_26_1_2::EntityLootCatalog,
    ) -> Result<(), String> {
        if ordinal >= limits::MAX_CUSTOM_BLUEPRINTS {
            return Err(format!(
                "more than {} data-defined blueprints",
                limits::MAX_CUSTOM_BLUEPRINTS
            ));
        }
        if self.capabilities.size_profile != SizeProfile::None
            && SizeProfile::vanilla(self.presents_as.as_str()) == SizeProfile::None
        {
            return Err("size_profile requires slime or magma_cube presentation".into());
        }
        if self.capabilities.splits_on_death && self.capabilities.size_profile == SizeProfile::None
        {
            return Err("splits_on_death requires size_profile".into());
        }
        if self.id.namespace() == "minecraft" {
            return Err("the minecraft namespace is reserved".into());
        }
        if self.id.as_str().len() > mc_script::MAX_SCRIPT_RESOURCE_ID_BYTES {
            return Err("id too long".into());
        }
        let wire = entity_types
            .id_of(&self.presents_as)
            .filter(|wire| *wire <= 0xFFFF)
            .ok_or_else(|| format!("unknown presents_as {}", self.presents_as))?;
        if REFUSED_PRESENTATIONS.contains(&self.presents_as.as_str()) {
            return Err(format!(
                "presents_as {} needs reserved multipart wire ids",
                self.presents_as
            ));
        }
        let living = mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(wire)
            .is_some_and(|contract| {
                contract.behavior.archetype == mc_data::entity_types::EntityArchetype::Living
                    && contract.name != PLAYER_TYPE_NAME
            });
        let Some(facts) = entity_types.facts_of(&self.presents_as).filter(|_| living) else {
            return Err(format!(
                "presents_as {} is not a vanilla living mob",
                self.presents_as
            ));
        };
        bounded(
            "presents_as body half_width",
            facts.dimensions.half_width(),
            &limits::BODY_HALF_WIDTH,
        )?;
        bounded(
            "presents_as body height",
            facts.dimensions.height,
            &limits::BODY_HEIGHT,
        )?;
        category(&self.category).ok_or_else(|| format!("unknown category {}", self.category))?;
        if !matches!(
            self.movement,
            MovementClass::Walker
                | MovementClass::Swimmer
                | MovementClass::Flyer
                | MovementClass::Amphibious
                | MovementClass::Stationary
        ) {
            return Err(format!(
                "movement {:?} is not a mob movement",
                self.movement
            ));
        }
        bounded("max_health", self.max_health, &limits::MAX_HEALTH)?;
        bounded("speed", self.speed, &limits::SPEED)?;
        if self.capabilities.relative_walk {
            if self.movement != MovementClass::Walker || self.capabilities.hops {
                return Err("relative_walk requires a non-hopping walker".into());
            }
            // At 0.6 input the steady ground step is 0.6² / (1 - 0.546),
            // just under the same 0.8-block sweep budget as direct steering.
            bounded("relative_walk speed", self.speed, &(0.0..=6.0))?;
        }
        bounded("attack_damage", self.attack_damage, &limits::ATTACK_DAMAGE)?;
        bounded("sight_range", self.sight_range, &limits::SIGHT_RANGE)?;
        bounded("attack_reach", self.attack_reach, &limits::ATTACK_REACH)?;
        if self.attack_reach > self.sight_range {
            return Err("attack_reach exceeds sight_range".into());
        }
        bounded("armor", self.armor, &limits::ARMOR)?;
        bounded(
            "knockback_resistance",
            self.knockback_resistance,
            &limits::KNOCKBACK_RESISTANCE,
        )?;
        if self.goals.is_empty() || self.goals.len() > limits::MAX_GOALS {
            return Err(format!("1..={} goals required", limits::MAX_GOALS));
        }
        for (index, goal) in self.goals.iter().enumerate() {
            if !DATA_GOALS.contains(&goal.kind) {
                return Err(format!("goal {:?} needs per-type state", goal.kind));
            }
            bounded(
                "goal priority",
                goal.priority,
                &(0..=limits::MAX_GOAL_PRIORITY),
            )?;
            if self.goals[..index]
                .iter()
                .any(|seen| seen.kind == goal.kind)
            {
                return Err(format!("duplicate goal {:?}", goal.kind));
            }
        }
        let has = |kind| self.goals.iter().any(|goal| goal.kind == kind);
        if has(GoalKind::Swell) != self.capabilities.explodes.is_some() {
            return Err("the swell goal and the explodes capability go together".into());
        }
        if has(GoalKind::Swell) && has(GoalKind::RangedAttack) {
            return Err("swell and ranged_attack are exclusive".into());
        }
        if let Some(explosion) = self.capabilities.explodes {
            bounded("explosion power", explosion.power, &limits::EXPLOSION_POWER)?;
            bounded("fuse_ticks", explosion.fuse_ticks, &limits::FUSE_TICKS)?;
        }
        if let Some(table) = &self.loot_table
            && !entity_loot.has_root(table)
        {
            return Err(format!("unknown loot table {table}"));
        }
        Ok(())
    }
}

fn category(name: &str) -> Option<MobCategory> {
    Some(match name {
        "monster" => MobCategory::Monster,
        "creature" => MobCategory::Creature,
        "ambient" => MobCategory::Ambient,
        "axolotls" => MobCategory::Axolotls,
        "underground_water_creature" => MobCategory::UndergroundWaterCreature,
        "water_creature" => MobCategory::WaterCreature,
        "water_ambient" => MobCategory::WaterAmbient,
        "misc" => MobCategory::Misc,
        _ => return None,
    })
}

/// Sheep wool entity data index (color id, `0x10` = sheared); the edge's
/// `mc_protocol` `SHEEP_ENTITY_DATA_WOOL_INDEX` is the wire evidence.
pub const SHEEP_WOOL_DATA_INDEX: u8 = 18;
/// Chicken variant accessor; checked against the protocol index at the edge.
pub const CHICKEN_VARIANT_DATA_INDEX: u8 = 18;
/// Climate and nautilus variant accessors, derived from `defineId` order in
/// the 26.1.2 server and 26.1.2/26.2/26.3 client jars (receipts/Q04CoreFix/javap,
/// summary in derived-indices.txt): AgeableMob owns 16 (baby) and 17 (age
/// lock); Cow adds 18 (variant) and 19 (sound variant); Pig adds 18 (boost
/// time) then 19 (variant); TamableAnimal adds 18 and 19 and AbstractNautilus
/// 20 (dash) before ZombieNautilus adds 21 (variant).
pub const COW_VARIANT_DATA_INDEX: u8 = 18;
pub const PIG_VARIANT_DATA_INDEX: u8 = 19;
pub const ZOMBIE_NAUTILUS_VARIANT_DATA_INDEX: u8 = 21;

pub const VARIANT_CHICKEN: &str = "minecraft:chicken";
pub const VARIANT_COW: &str = "minecraft:cow";
pub const VARIANT_PIG: &str = "minecraft:pig";
pub const VARIANT_ZOMBIE_NAUTILUS: &str = "minecraft:zombie_nautilus";

pub fn variant_registry(entity: &str) -> Option<&'static str> {
    match entity {
        VARIANT_CHICKEN => Some("chicken_variant"),
        VARIANT_COW => Some("cow_variant"),
        VARIANT_PIG => Some("pig_variant"),
        VARIANT_ZOMBIE_NAUTILUS => Some("zombie_nautilus_variant"),
        _ => None,
    }
}

pub fn variant_data(
    entity: &str,
    value: u32,
) -> Option<(u8, mc_data::entity_data_value::EntityDataValue)> {
    use mc_data::entity_data_value::EntityDataValue;
    Some(match entity {
        VARIANT_CHICKEN => (
            CHICKEN_VARIANT_DATA_INDEX,
            EntityDataValue::ChickenVariant(value),
        ),
        VARIANT_COW => (COW_VARIANT_DATA_INDEX, EntityDataValue::CowVariant(value)),
        VARIANT_PIG => (PIG_VARIANT_DATA_INDEX, EntityDataValue::PigVariant(value)),
        VARIANT_ZOMBIE_NAUTILUS => (
            ZOMBIE_NAUTILUS_VARIANT_DATA_INDEX,
            EntityDataValue::ZombieNautilusVariant(value),
        ),
        _ => return None,
    })
}

/// The frog protocol type id, resolved once from the immutable entity contract.
static FROG_TYPE: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
    (0..mc_data::entity_types::ENTITY_TYPE_COUNT as u32)
        .find(|&id| {
            mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(id)
                .is_some_and(|contract| contract.name == "minecraft:frog")
        })
        .expect("frog type")
});

pub fn is_frog(type_id: u32) -> bool {
    type_id == *FROG_TYPE
}

/// The frog protocol type id, for the core's retained frog pass.
pub fn frog_type() -> u32 {
    *FROG_TYPE
}

/// Dye colors by id, as the loot tables name them (`minecraft:sheep/color`).
pub const DYE_COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// Vanilla `Sheep.getRandomSheepColor` from two uniform rolls: 5% each
/// black, gray and light gray, 3% brown, pink 1 in 500 of the rest, else
/// white.
#[must_use]
pub fn natural_wool_color(percent: u64, pink_roll: u64) -> u8 {
    match percent % 100 {
        0..5 => 15,
        5..10 => 7,
        10..15 => 8,
        15..18 => 12,
        _ if pink_roll.is_multiple_of(500) => 6,
        _ => 0,
    }
}

impl MobBlueprint {
    /// Whether this blueprint schedules a goal kind.
    #[must_use]
    pub fn has_goal(&self, kind: GoalKind) -> bool {
        self.goals.iter().any(|goal| goal.kind == kind)
    }
}

// Vanilla Zombie.registerGoals/addBehaviourGoals has no PanicGoal (26.2 javap).
// The shared melee presets must not flee daylight fire instead of acquiring
// and pursuing their normal target.
const ZOMBIE_GOALS: &[Goal] = &[
    Goal {
        priority: 1,
        kind: GoalKind::MeleeAttack,
    },
    Goal {
        priority: 2,
        kind: GoalKind::MeleeChase,
    },
    Goal {
        priority: 3,
        kind: GoalKind::Wander,
    },
];

/// Skeleton: shoots from a distance, otherwise idles about.
const SKELETON_GOALS: &[Goal] = &[
    Goal {
        priority: 0,
        kind: GoalKind::FleeFire,
    },
    Goal {
        priority: 1,
        kind: GoalKind::RangedAttack,
    },
    Goal {
        priority: 3,
        kind: GoalKind::Wander,
    },
];

const CREEPER: &str = "minecraft:creeper";

/// Creeper: closes in (no melee damage) and swells next to its target.
const CREEPER_GOALS: &[Goal] = &[
    Goal {
        priority: 0,
        kind: GoalKind::FleeFire,
    },
    Goal {
        priority: 1,
        kind: GoalKind::Swell,
    },
    Goal {
        priority: 2,
        kind: GoalKind::MeleeChase,
    },
    Goal {
        priority: 3,
        kind: GoalKind::Wander,
    },
];

const ARROW_GOALS: &[Goal] = &[Goal {
    priority: 0,
    kind: GoalKind::Projectile,
}];

const ANIMAL_GOALS: &[Goal] = &[
    Goal {
        priority: 0,
        kind: GoalKind::FleeFire,
    },
    Goal {
        priority: 1,
        kind: GoalKind::Breed,
    },
    Goal {
        priority: 2,
        kind: GoalKind::Wander,
    },
    Goal {
        priority: 3,
        kind: GoalKind::Swim,
    },
];

const IDLE_GOALS: &[Goal] = &[Goal {
    priority: 0,
    kind: GoalKind::Idle,
}];

/// Vanilla blueprints the core simulates, before the domain extensions and the
/// shared capability pass (the host registry runs both, see
/// [`finish_blueprints`]). No type-name branches in the tick: the entity phase
/// only reads these fields.
pub fn vanilla_blueprints(
    entity_types: &mc_data::entity_types::EntityTypeRegistry,
    items: &mc_data::items::ItemRegistry,
    entity_loot: &mc_data::loot::entity_26_1_2::EntityLootCatalog,
) -> Vec<(u32, MobBlueprint)> {
    let mut out = Vec::new();
    let mut push = |name: &'static str,
                    category: MobCategory,
                    movement: MovementClass,
                    goals: &'static [Goal],
                    sensors: Sensors,
                    params: MobParams,
                    spawn_weight: u32,
                    breed_food: &[&str],
                    wool: bool| {
        let Ok(id) = mc_data::Identifier::parse(name) else {
            return;
        };
        // Body size comes from the vanilla f32 contract only (R6 G1): one
        // source, no hand-written table, and the helper panics for a name the
        // contract does not carry instead of dropping the blueprint silently.
        let dimensions = contract_dimensions(name);
        let (half_width, height) = (dimensions.half_width(), dimensions.height);
        // Base animals breed true even if this registry lacks their food items.
        let breeds = !breed_food.is_empty();
        let breed_food = breed_food
            .iter()
            .filter_map(|food| {
                mc_data::Identifier::parse(*food)
                    .ok()
                    .and_then(|food| items.id_of(&food))
            })
            .collect();
        // Entities without independently sourced facts (iron golem, zombie villager)
        // still own the vanilla `entities/<name>` table when the catalog ships one.
        let loot_table = entity_types
            .facts_of(&id)
            .and_then(|facts| facts.loot_table.clone())
            .or_else(|| {
                mc_data::Identifier::parse(format!("minecraft:entities/{}", id.path()))
                    .ok()
                    .filter(|table| entity_loot.has_root(table))
            });
        if let Some(type_id) = entity_types.id_of(&id) {
            out.push((
                type_id,
                MobBlueprint {
                    name: name.to_owned(),
                    type_id,
                    movement,
                    goals: goals.to_vec(),
                    sensors,
                    params,
                    half_width,
                    height,
                    offspring: breeds.then_some(type_id),
                    breed_food,
                    loot_table,
                    category,
                    wool,
                    spawn_weight,
                    capabilities: Capabilities::default(),
                },
            ));
        }
    };
    push(
        VILLAGER,
        MobCategory::Misc,
        MovementClass::Walker,
        IDLE_GOALS,
        Sensors {
            sight_range: 16.0,
            attack_reach: 0.0,
        },
        MobParams {
            max_health: 20.0,
            speed: 5.0,
            attack_damage: 0.0,
            pickup_delay: 0,
            breed_cooldown: 6000,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        1,
        &[],
        false,
    );
    push(
        "minecraft:zombie_villager",
        MobCategory::Monster,
        MovementClass::Walker,
        ZOMBIE_GOALS,
        Sensors {
            sight_range: 35.0,
            attack_reach: 2.2,
        },
        MobParams {
            max_health: 20.0,
            speed: 4.3,
            attack_damage: 3.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        100,
        &[],
        false,
    );
    push(
        "minecraft:iron_golem",
        MobCategory::Misc,
        MovementClass::Walker,
        ZOMBIE_GOALS,
        Sensors {
            sight_range: 16.0,
            attack_reach: 3.0,
        },
        MobParams {
            max_health: 100.0,
            speed: 2.5,
            attack_damage: 15.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        1,
        &[],
        false,
    );
    push(
        "minecraft:zombie",
        MobCategory::Monster,
        MovementClass::Walker,
        ZOMBIE_GOALS,
        Sensors {
            sight_range: 35.0,
            attack_reach: 2.2,
        },
        MobParams {
            max_health: 20.0,
            // Java 26.3 integrated-scene chase moved ~0.116 blocks per client game tick.
            speed: 2.4,
            attack_damage: 3.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        100,
        &[],
        false,
    );
    // The spider melees like a zombie (faster, 2 damage); its local-light
    // hostility is [`Capabilities::dark_aggro_only`].
    push(
        "minecraft:spider",
        MobCategory::Monster,
        MovementClass::Walker,
        ZOMBIE_GOALS,
        Sensors {
            sight_range: 16.0,
            attack_reach: 2.6,
        },
        MobParams {
            max_health: 16.0,
            // Modest gameplay tuning from 5.6; validate in a real actor scene.
            speed: 5.0,
            attack_damage: 2.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        100,
        &[],
        false,
    );
    // The skeleton's `attack_damage` is its arrow base damage and
    // `attack_reach` its shooting range (vanilla `RangedBowAttackGoal` 15).
    push(
        "minecraft:skeleton",
        MobCategory::Monster,
        MovementClass::Walker,
        SKELETON_GOALS,
        Sensors {
            sight_range: 16.0,
            attack_reach: 15.0,
        },
        MobParams {
            max_health: 20.0,
            speed: 4.7,
            attack_damage: 2.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        100,
        &[],
        false,
    );
    // The creeper's `attack_reach` is the distance that starts its fuse.
    push(
        CREEPER,
        MobCategory::Monster,
        MovementClass::Walker,
        CREEPER_GOALS,
        Sensors {
            sight_range: 16.0,
            attack_reach: 3.0,
        },
        MobParams {
            max_health: 20.0,
            // Creeper.createAttributes and MeleeAttackGoal(1.0), Java 26.1.2/26.2.
            speed: mc_data::entity_types::movement_speed_26_1_2(CREEPER)
                .expect("creeper movement attribute") as f32
                * 10.0,
            attack_damage: 0.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        100,
        &[],
        false,
    );
    push(
        "minecraft:arrow",
        MobCategory::Misc,
        MovementClass::Projectile,
        ARROW_GOALS,
        Sensors {
            sight_range: 0.0,
            attack_reach: 0.0,
        },
        MobParams {
            max_health: 1.0,
            speed: 0.0,
            attack_damage: 0.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        1,
        &[],
        false,
    );
    push(
        VARIANT_COW,
        MobCategory::Creature,
        MovementClass::Walker,
        ANIMAL_GOALS,
        Sensors {
            sight_range: 10.0,
            attack_reach: 0.0,
        },
        MobParams {
            max_health: 10.0,
            speed: 2.0,
            attack_damage: 0.0,
            pickup_delay: 0,
            breed_cooldown: 6000,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        8,
        species::breeding_food(VARIANT_COW),
        false,
    );
    push(
        VARIANT_PIG,
        MobCategory::Creature,
        MovementClass::Walker,
        ANIMAL_GOALS,
        Sensors {
            sight_range: 10.0,
            attack_reach: 0.0,
        },
        MobParams {
            max_health: 10.0,
            speed: 2.5,
            attack_damage: 0.0,
            pickup_delay: 0,
            breed_cooldown: 6000,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        10,
        species::breeding_food(VARIANT_PIG),
        false,
    );
    push(
        "minecraft:sheep",
        MobCategory::Creature,
        MovementClass::Walker,
        ANIMAL_GOALS,
        Sensors {
            sight_range: 10.0,
            attack_reach: 0.0,
        },
        MobParams {
            max_health: 8.0,
            speed: 2.3,
            attack_damage: 0.0,
            pickup_delay: 0,
            breed_cooldown: 6000,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        12,
        species::breeding_food("minecraft:sheep"),
        true,
    );
    push(
        VARIANT_CHICKEN,
        MobCategory::Creature,
        MovementClass::Walker,
        ANIMAL_GOALS,
        Sensors {
            sight_range: 10.0,
            attack_reach: 0.0,
        },
        MobParams {
            max_health: 4.0,
            speed: 2.5,
            attack_damage: 0.0,
            pickup_delay: 0,
            breed_cooldown: 6000,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        10,
        &[
            "minecraft:wheat_seeds",
            "minecraft:melon_seeds",
            "minecraft:pumpkin_seeds",
            "minecraft:beetroot_seeds",
            "minecraft:torchflower_seeds",
            "minecraft:pitcher_pod",
        ],
        false,
    );
    push(
        "minecraft:item",
        MobCategory::Misc,
        MovementClass::Item,
        IDLE_GOALS,
        Sensors {
            sight_range: 0.0,
            attack_reach: 0.0,
        },
        MobParams {
            max_health: 1.0,
            speed: 0.0,
            attack_damage: 0.0,
            pickup_delay: 10,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        1,
        &[],
        false,
    );
    push(
        PLAYER_TYPE_NAME,
        MobCategory::Misc,
        MovementClass::Player,
        IDLE_GOALS,
        Sensors {
            sight_range: 0.0,
            attack_reach: 3.0,
        },
        MobParams {
            max_health: 20.0,
            speed: 4.3,
            attack_damage: 1.0,
            pickup_delay: 0,
            breed_cooldown: 0,
            armor: 0.0,
            knockback_resistance: 0.0,
        },
        1,
        &[],
        false,
    );
    out
}

/// Shared per-type capabilities and crossbreeding, applied after the host
/// appended every domain extension: the extenders read the base table, so the
/// registry runs them between [`vanilla_blueprints`] and this pass.
pub fn finish_blueprints(
    entity_types: &mc_data::entity_types::EntityTypeRegistry,
    out: &mut [(u32, MobBlueprint)],
) {
    for (_, blueprint) in out.iter_mut() {
        vanilla_capabilities(blueprint);
    }
    let id = |name: &str| {
        entity_types.id_of(&mc_data::Identifier::parse(name).expect("canonical entity name"))
    };
    let zombie = id("minecraft:zombie");
    let husk = id(HUSK);
    let drowned = id("minecraft:drowned");
    for (key, blueprint) in out.iter_mut() {
        blueprint.capabilities.drowns_to = if Some(*key) == zombie {
            drowned
        } else if Some(*key) == husk {
            zombie
        } else {
            None
        };
    }
    if let (Some(horse), Some(donkey), Some(mule)) =
        (id(HORSE), id("minecraft:donkey"), id("minecraft:mule"))
    {
        for (key, blueprint) in out.iter_mut() {
            let partner = if *key == horse {
                Some(donkey)
            } else if *key == donkey {
                Some(horse)
            } else {
                None
            };
            blueprint.capabilities.crossbreed = partner.map(|partner| Crossbreed {
                partner,
                offspring: mule,
            });
        }
    }
    // Vanilla breeds trader llamas with hay like ordinary llamas; a mixed
    // pair produces an ordinary llama.
    if let (Some(llama), Some(trader)) = (id("minecraft:llama"), id("minecraft:trader_llama")) {
        for (key, blueprint) in out.iter_mut() {
            if *key == trader {
                blueprint.capabilities.crossbreed = Some(Crossbreed {
                    partner: llama,
                    offspring: llama,
                });
            } else if *key == llama && blueprint.capabilities.crossbreed.is_none() {
                blueprint.capabilities.crossbreed = Some(Crossbreed {
                    partner: trader,
                    offspring: llama,
                });
            }
        }
    }
}

/// `#minecraft:fall_damage_immune` of the 26.1.2 data pack.
const FALL_DAMAGE_IMMUNE: [&str; 18] = [
    "minecraft:copper_golem",
    "minecraft:iron_golem",
    "minecraft:snow_golem",
    "minecraft:shulker",
    "minecraft:allay",
    "minecraft:bat",
    "minecraft:bee",
    "minecraft:blaze",
    "minecraft:cat",
    VARIANT_CHICKEN,
    "minecraft:ghast",
    "minecraft:happy_ghast",
    "minecraft:phantom",
    "minecraft:magma_cube",
    "minecraft:ocelot",
    "minecraft:parrot",
    "minecraft:wither",
    "minecraft:breeze",
];

const ZOMBIE_FAMILY: [&str; 4] = [
    "minecraft:zombie",
    HUSK,
    "minecraft:drowned",
    "minecraft:zombie_villager",
];

/// Vanilla Animal/AgeableWaterCreature families; villagers own their age separately.
pub fn ageable(name: &str) -> bool {
    matches!(
        name,
        "minecraft:sheep"
            | VARIANT_COW
            | "minecraft:mooshroom"
            | VARIANT_CHICKEN
            | VARIANT_PIG
            | "minecraft:goat"
            | "minecraft:rabbit"
            | "minecraft:camel"
            | "minecraft:camel_husk"
            | "minecraft:armadillo"
            | "minecraft:axolotl"
            | "minecraft:bee"
            | "minecraft:cat"
            | "minecraft:wolf"
            | HORSE
            | "minecraft:donkey"
            | "minecraft:mule"
            | "minecraft:skeleton_horse"
            | "minecraft:zombie_horse"
            | "minecraft:llama"
            | "minecraft:trader_llama"
            | "minecraft:ocelot"
            | "minecraft:fox"
            | "minecraft:hoglin"
            | "minecraft:strider"
            | "minecraft:dolphin"
            | "minecraft:squid"
            | "minecraft:glow_squid"
            | "minecraft:nautilus"
            | VARIANT_ZOMBIE_NAUTILUS
            | "minecraft:happy_ghast"
            | "minecraft:sniffer"
            | "minecraft:panda"
            | "minecraft:polar_bear"
            | "minecraft:turtle"
            | "minecraft:frog"
            | "minecraft:parrot"
    )
}

/// Vanilla capability data: the only place the shared-behaviour type lists
/// live. The tick reads [`MobBlueprint::capabilities`] and params, never names.
fn vanilla_capabilities(blueprint: &mut MobBlueprint) {
    let name = blueprint.name.as_str();
    let spider = matches!(name, "minecraft:spider" | "minecraft:cave_spider");
    let zombie = ZOMBIE_FAMILY.contains(&name);
    let parched = name == "minecraft:parched";
    let archer = parched
        || matches!(
            name,
            "minecraft:skeleton" | "minecraft:stray" | "minecraft:bogged"
        );
    let skeleton = archer || name == "minecraft:wither_skeleton";
    let size_profile = SizeProfile::vanilla(name);
    let slime = size_profile != SizeProfile::None;
    let magma = size_profile == SizeProfile::Armored;
    let taming = TamingProfile::vanilla(name);
    blueprint.capabilities = Capabilities {
        burns_in_daylight: archer
            || matches!(
                name,
                "minecraft:zombie" | "minecraft:zombie_villager" | "minecraft:phantom"
            ),
        dark_aggro_only: spider,
        aggressive_arms: zombie,
        melee_contact: zombie || name == "minecraft:hoglin",
        // Java 26.3 HoglinAi sets a 40/15-tick memory. MemorySlot clears it
        // on the tick after it reaches zero; Hoglin's juvenile base is 0.5.
        age_rolled_melee: (name == "minecraft:hoglin").then_some(AgeRolledMelee {
            adult_interval: 41,
            baby_interval: 16,
            baby_damage: 0.5,
        }),
        resists_magic: name == "minecraft:witch",
        hurt_by_water: matches!(name, "minecraft:enderman" | "minecraft:strider"),
        fall_damage_immune: FALL_DAMAGE_IMMUNE.contains(&name),
        climbs_walls: spider,
        spider_attack: spider,
        relative_walk: name == CREEPER,
        floats_in_fluid: matches!(
            name.split_once(':'),
            Some((
                "minecraft",
                "chicken"
                    | "cow"
                    | "goat"
                    | "mooshroom"
                    | "pig"
                    | "sheep"
                    | "horse"
                    | "donkey"
                    | "mule"
                    | "camel"
                    | "zombie_horse"
                    | "llama"
                    | "trader_llama"
                    | "cat"
                    | "ocelot"
                    | "fox"
                    | "parrot"
                    | "panda"
                    | "polar_bear"
                    | "rabbit"
                    | "wolf"
                    | "creeper"
                    | "endermite"
                    | "enderman"
                    | "ravager"
                    | "silverfish"
                    | "witch"
                    | "evoker"
                    | "illusioner"
                    | "pillager"
                    | "vindicator"
                    | "spider"
                    | "cave_spider"
                    | "wandering_trader"
            ))
        ),
        head_follows_body: slime
            || matches!(
                name,
                "minecraft:shulker" | "minecraft:phantom" | "minecraft:happy_ghast"
            ),
        hops: slime,
        hop_delay_scale: if magma { 4 } else { 1 },
        hop_lift_per_size: if magma { 0.1 } else { 0.0 },
        avoids_armadillos: spider,
        inverted_healing: zombie
            || skeleton
            || matches!(
                name,
                "minecraft:zombified_piglin"
                    | "minecraft:zoglin"
                    | "minecraft:wither"
                    | "minecraft:phantom"
                    | "minecraft:zombie_horse"
                    | "minecraft:skeleton_horse"
            ),
        aquatic: match name {
            "minecraft:cod"
            | "minecraft:salmon"
            | "minecraft:tropical_fish"
            | "minecraft:pufferfish"
            | "minecraft:tadpole" => AquaticControl::Fish,
            "minecraft:squid" | "minecraft:glow_squid" => AquaticControl::Squid,
            "minecraft:dolphin" => AquaticControl::Dolphin,
            _ => AquaticControl::Other,
        },
        explodes: (name == CREEPER).then_some(Explosion {
            power: CREEPER_POWER,
            fuse_ticks: FUSE_TICKS,
            griefing: true,
        }),
        temptable: blueprint.has_goal(GoalKind::Breed) && !blueprint.breed_food.is_empty(),
        follows_adults: blueprint.has_goal(GoalKind::Breed) && blueprint.offspring.is_some(),
        crossbreed: None,
        leashable: matches!(
            name,
            "minecraft:allay"
                | "minecraft:armadillo"
                | "minecraft:axolotl"
                | "minecraft:bee"
                | "minecraft:camel"
                | "minecraft:cat"
                | VARIANT_CHICKEN
                | VARIANT_COW
                | "minecraft:dolphin"
                | "minecraft:donkey"
                | "minecraft:fox"
                | "minecraft:frog"
                | "minecraft:goat"
                | "minecraft:hoglin"
                | HORSE
                | "minecraft:iron_golem"
                | "minecraft:llama"
                | "minecraft:mooshroom"
                | "minecraft:mule"
                | "minecraft:ocelot"
                | "minecraft:parrot"
                | VARIANT_PIG
                | "minecraft:polar_bear"
                | "minecraft:rabbit"
                | "minecraft:sheep"
                | "minecraft:skeleton_horse"
                | "minecraft:sniffer"
                | "minecraft:snow_golem"
                | "minecraft:strider"
                | "minecraft:trader_llama"
                | "minecraft:wolf"
                | "minecraft:zoglin"
                | "minecraft:zombie_horse"
        ),
        ageable: ageable(name),
        milkable: matches!(name, VARIANT_COW | "minecraft:goat" | "minecraft:mooshroom"),
        equipment_pickup: zombie
            || skeleton
            || matches!(name, "minecraft:zombified_piglin" | "minecraft:piglin"),
        prefers_gold_equipment: name == "minecraft:piglin",
        prefers_trident: name == "minecraft:drowned",
        breeding: match taming {
            TamingProfile::BonePet => BreedingRule::TamedStanding,
            TamingProfile::FishPet => BreedingRule::TamedOneStanding,
            TamingProfile::Equine | TamingProfile::PackEquine => {
                BreedingRule::TamedHealthyUnmounted
            }
            TamingProfile::SterileEquine | TamingProfile::SeedPet => BreedingRule::Sterile,
            TamingProfile::None | TamingProfile::TrustFish => BreedingRule::Unrestricted,
        },
        equipment: match name {
            "minecraft:drowned" => EquipmentLoadout::Aquatic,
            _ if zombie => EquipmentLoadout::RareToolArmor,
            _ if archer => EquipmentLoadout::BowArmor,
            "minecraft:wither_skeleton" => EquipmentLoadout::StoneSword,
            "minecraft:piglin" => EquipmentLoadout::GoldSwordOrCrossbow,
            "minecraft:zombified_piglin" => EquipmentLoadout::GoldSword,
            "minecraft:piglin_brute" => EquipmentLoadout::GoldAxe,
            "minecraft:vindicator" => EquipmentLoadout::IronAxe,
            "minecraft:pillager" => EquipmentLoadout::Crossbow,
            "minecraft:vex" => EquipmentLoadout::BoundIronSword,
            _ => EquipmentLoadout::None,
        },
        poison_melee: name == "minecraft:cave_spider",
        poison_arrows: name == "minecraft:bogged",
        parched_bow: parched,
        immune_to_weakness: parched,
        hurt_by_snowballs: name == "minecraft:blaze",
        ignores_wind_charges: name == "minecraft:breeze",
        splits_on_death: slime,
        slime_spawn_rules: size_profile == SizeProfile::Slime,
        ignores_nether_spawn_light: magma || name == "minecraft:ghast",
        size_profile,
        equine_body_armor: matches!(name, HORSE | "minecraft:zombie_horse"),
        hunts_villagers: zombie,
        hunts_monsters: name == "minecraft:iron_golem",
        hunts_living: name == "minecraft:zoglin",
        ignored_by_monster_hunters: name == CREEPER,
        ignored_by_living_hunters: matches!(
            name,
            "minecraft:zoglin" | CREEPER | "minecraft:armor_stand"
        ),
        guard_hostile: zombie
            || (skeleton && !parched)
            || spider
            || slime
            || matches!(
                name,
                "minecraft:pillager"
                    | "minecraft:vindicator"
                    | "minecraft:evoker"
                    | "minecraft:ravager"
                    | "minecraft:vex"
                    | "minecraft:witch"
                    | CREEPER
                    | "minecraft:silverfish"
                    | "minecraft:endermite"
                    | "minecraft:blaze"
                    | "minecraft:phantom"
                    | "minecraft:piglin_brute"
            ),
        taming,
        riding: match name {
            _ if taming == TamingProfile::PackEquine => RidingProfile::Unsteered,
            _ if taming.equine() => RidingProfile::TamedSaddle,
            "minecraft:zombie_horse" | "minecraft:skeleton_horse" => RidingProfile::TamedSaddle,
            VARIANT_PIG => RidingProfile::CarrotStick,
            "minecraft:strider" => RidingProfile::FungusStick,
            "minecraft:camel" => RidingProfile::Saddle,
            "minecraft:happy_ghast" => RidingProfile::Harness,
            _ => RidingProfile::None,
        },
        food: match taming {
            TamingProfile::BonePet => Some(MobFood::Wolf),
            TamingProfile::FishPet => Some(MobFood::Cat),
            TamingProfile::SeedPet => Some(MobFood::Parrot),
            TamingProfile::Equine | TamingProfile::SterileEquine => Some(MobFood::Horse),
            TamingProfile::PackEquine => Some(MobFood::Llama),
            _ => match name {
                VARIANT_PIG => Some(MobFood::Pig),
                "minecraft:strider" => Some(MobFood::Strider),
                "minecraft:camel" => Some(MobFood::Camel),
                _ => None,
            },
        },
        drowns_to: None,
    };
    blueprint.params.armor = if zombie || name == "minecraft:zombified_piglin" {
        2.0
    } else {
        0.0
    };
    blueprint.params.knockback_resistance = match name {
        "minecraft:iron_golem" => 1.0,
        "minecraft:hoglin" | "minecraft:zoglin" => 0.6,
        "minecraft:ravager" => 0.75,
        _ => 0.0,
    };
}
