//! Serializable villager value types shared by native gameplay and persistence.
//! Runtime tick state and owner-thread behaviour stay in `mc-core`.

use mc_data::ItemStack;
use mc_data::inventory_semantics_26_1_2::can_stack;
use mc_inventory::ItemRules;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum VillagerKind {
    Desert,
    Jungle,
    #[default]
    Plains,
    Savanna,
    Snow,
    Swamp,
    Taiga,
}
impl VillagerKind {
    pub const ALL: [Self; 7] = [
        Self::Desert,
        Self::Jungle,
        Self::Plains,
        Self::Savanna,
        Self::Snow,
        Self::Swamp,
        Self::Taiga,
    ];
    pub fn name(self) -> &'static str {
        [
            "desert", "jungle", "plains", "savanna", "snow", "swamp", "taiga",
        ][self as usize]
    }
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|v| v.name() == name.strip_prefix("minecraft:").unwrap_or(name))
    }
}
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum VillagerProfession {
    #[default]
    None,
    Armorer,
    Butcher,
    Cartographer,
    Cleric,
    Farmer,
    Fisherman,
    Fletcher,
    Leatherworker,
    Librarian,
    Mason,
    Nitwit,
    Shepherd,
    Toolsmith,
    Weaponsmith,
    Miner,
    Lumberjack,
    Builder,
    Soldier,
}
impl VillagerProfession {
    pub const ALL: [Self; 19] = [
        Self::None,
        Self::Armorer,
        Self::Butcher,
        Self::Cartographer,
        Self::Cleric,
        Self::Farmer,
        Self::Fisherman,
        Self::Fletcher,
        Self::Leatherworker,
        Self::Librarian,
        Self::Mason,
        Self::Nitwit,
        Self::Shepherd,
        Self::Toolsmith,
        Self::Weaponsmith,
        Self::Miner,
        Self::Lumberjack,
        Self::Builder,
        Self::Soldier,
    ];
    pub fn name(self) -> &'static str {
        [
            "none",
            "armorer",
            "butcher",
            "cartographer",
            "cleric",
            "farmer",
            "fisherman",
            "fletcher",
            "leatherworker",
            "librarian",
            "mason",
            "nitwit",
            "shepherd",
            "toolsmith",
            "weaponsmith",
            "miner",
            "lumberjack",
            "builder",
            "soldier",
        ][self as usize]
    }
    /// Vanilla projection shared by merchant titles and Anvil profession ids.
    pub fn title_name(self) -> &'static str {
        match self {
            Self::Miner => Self::Toolsmith.name(),
            Self::Lumberjack => Self::Fletcher.name(),
            Self::Builder => Self::Mason.name(),
            Self::Soldier => Self::Armorer.name(),
            _ => self.name(),
        }
    }
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(path) = name.strip_prefix("krasnokamen:") {
            return match path {
                "miner" => Some(Self::Miner),
                "lumberjack" => Some(Self::Lumberjack),
                "builder" => Some(Self::Builder),
                "soldier" => Some(Self::Soldier),
                _ => None,
            };
        }
        if let Some(path) = name.strip_prefix("minecraft:") {
            if matches!(path, "miner" | "lumberjack" | "builder" | "soldier") {
                return None;
            }
            return Self::ALL.into_iter().find(|v| v.name() == path);
        }
        Self::ALL.into_iter().find(|v| v.name() == name)
    }
    pub const fn profession_id(self) -> i32 {
        match self {
            Self::Miner => Self::Toolsmith as i32,
            Self::Lumberjack => Self::Fletcher as i32,
            Self::Builder => Self::Mason as i32,
            Self::Soldier => Self::Armorer as i32,
            _ => self as i32,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VillagerData {
    pub kind: VillagerKind,
    pub profession: VillagerProfession,
    pub level: u8,
}
impl Default for VillagerData {
    fn default() -> Self {
        Self {
            kind: VillagerKind::Plains,
            profession: VillagerProfession::None,
            level: 1,
        }
    }
}
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VillagerTradeOffer {
    pub cost_a: ItemStack,
    pub cost_b: Option<ItemStack>,
    pub result: ItemStack,
    pub uses: i32,
    pub max_uses: i32,
    pub reward_exp: bool,
    pub xp: i32,
    pub special_price: i32,
    pub demand: i32,
    pub price_multiplier: f32,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Gossip {
    pub target: Uuid,
    pub kind: String,
    pub value: i32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Activity {
    #[default]
    Idle,
    Work,
    Meet,
    Rest,
    Play,
    Panic,
}

pub fn hero_discount(base: i32, hero: Option<u8>) -> i32 {
    hero.map_or(0, |amplifier| {
        ((base as f32 * (0.3 + 0.0625 * f32::from(amplifier))).floor() as i32).max(1)
    })
}

pub fn has_predicate(cost: &ItemStack) -> bool {
    !can_stack(cost, &ItemStack::new(cost.item_id, cost.count))
}

/// Autofill may collect partial stacks; only payment checks the required quantity.
/// An empty ItemCost predicate ignores decoration, not the logical item identity.
#[must_use]
pub fn accepts_cost(rules: &ItemRules<'_>, stack: &ItemStack, cost: &ItemStack) -> bool {
    stack.item_id == cost.item_id
        && mc_inventory::anvil::same_identity(rules, stack, cost)
        && (!has_predicate(cost) || can_stack(stack, cost))
}

impl VillagerTradeOffer {
    pub fn valid(&self) -> bool {
        !self.cost_a.is_empty()
            && self.cost_a.count <= 64
            && self
                .cost_b
                .as_ref()
                .is_none_or(|s| !s.is_empty() && s.count <= 64)
            && !self.result.is_empty()
            && self.result.count <= 64
            && self.uses >= 0
            && self.max_uses > 0
            && self.uses <= self.max_uses
            && self.xp >= 0
            && self.price_multiplier.is_finite()
            && self.price_multiplier >= 0.0
    }

    /// Matches the protocol owner's currently supported ItemCost codec.
    /// Imported exact predicates are retained in NBT, never advertised as an
    /// empty predicate (which would accept the wrong item variant).
    pub fn wire_supported(&self) -> bool {
        self.valid()
            && !has_predicate(&self.cost_a)
            && self.cost_b.as_ref().is_none_or(|cost| !has_predicate(cost))
    }

    pub fn price(&self, rules: &ItemRules<'_>, reputation: i32) -> i32 {
        self.customer_price(rules, reputation, None)
    }

    pub fn customer_price(&self, rules: &ItemRules<'_>, reputation: i32, hero: Option<u8>) -> i32 {
        let demand = (self.cost_a.count as f32 * self.demand as f32 * self.price_multiplier)
            .floor()
            .max(0.0) as i32;
        let discount = (reputation as f32 * self.price_multiplier).floor() as i32;
        self.cost_a
            .count
            .saturating_add(demand)
            .saturating_add(self.special_price)
            .saturating_sub(discount)
            .saturating_sub(hero_discount(self.cost_a.count, hero))
            .clamp(1, rules.max_stack(&self.cost_a).clamp(1, 64))
    }

    pub fn payment_order(
        &self,
        rules: &ItemRules<'_>,
        inputs: &[ItemStack],
        reputation: i32,
        hero: Option<u8>,
    ) -> Option<bool> {
        if !self.valid() || self.uses >= self.max_uses || inputs.len() != 2 {
            return None;
        }
        let matches = |stack: &ItemStack, cost: &ItemStack, count: i32| {
            stack.count >= count && accepts_cost(rules, stack, cost)
        };
        let order = |a: usize, b: usize| {
            matches(
                &inputs[a],
                &self.cost_a,
                self.customer_price(rules, reputation, hero),
            ) && self.cost_b.as_ref().map_or(inputs[b].is_empty(), |cost| {
                matches(&inputs[b], cost, cost.count)
            })
        };
        if order(0, 1) {
            Some(false)
        } else if order(1, 0) {
            Some(true)
        } else {
            None
        }
    }
}
