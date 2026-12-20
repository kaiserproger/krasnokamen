//! Built-in sound registry protocol order for the canonical 26.3 profile.
//! Facts projected from the versioned vanilla registry report; names are the
//! identity, and numeric IDs belong only to this protocol profile.
use std::collections::HashMap;
use std::sync::LazyLock;

/// Canonical name; gameplay need not initialize the wire-ID catalogue to use it.
pub const CHORUS_FRUIT_TELEPORT: &str = "minecraft:item.chorus_fruit.teleport";
/// `SoundEvents.AMETHYST_BLOCK_CHIME`, played by a projectile striking an
/// amethyst block, budding amethyst, a bud or a cluster.
pub const AMETHYST_BLOCK_CHIME: &str = "minecraft:block.amethyst_block.chime";
/// `SoundEvents.BIG_DRIPLEAF_TILT_DOWN`.
pub const BIG_DRIPLEAF_TILT_DOWN: &str = "minecraft:block.big_dripleaf.tilt_down";
/// `SoundEvents.BIG_DRIPLEAF_TILT_UP`.
pub const BIG_DRIPLEAF_TILT_UP: &str = "minecraft:block.big_dripleaf.tilt_up";
/// `SoundEvents.ENTITY_PIG_EAT`.
pub const ENTITY_PIG_EAT: &str = "minecraft:entity.pig.eat";
/// `SoundEvents.ENTITY_BABY_PIG_EAT`.
pub const ENTITY_BABY_PIG_EAT: &str = "minecraft:entity.baby_pig.eat";
/// `SoundEvents.ENTITY_CAT_EAT`.
pub const ENTITY_CAT_EAT: &str = "minecraft:entity.cat.eat";
/// `SoundEvents.ENTITY_BABY_CAT_EAT`.
pub const ENTITY_BABY_CAT_EAT: &str = "minecraft:entity.baby_cat.eat";
/// `SoundEvents.ENTITY_FOX_EAT`.
pub const ENTITY_FOX_EAT: &str = "minecraft:entity.fox.eat";
/// `SoundEvents.ENTITY_FROG_EAT`.
pub const ENTITY_FROG_EAT: &str = "minecraft:entity.frog.eat";
/// `SoundEvents.ENTITY_GOAT_EAT`.
pub const ENTITY_GOAT_EAT: &str = "minecraft:entity.goat.eat";
/// `SoundEvents.ENTITY_GOAT_SCREAMING_EAT`.
pub const ENTITY_GOAT_SCREAMING_EAT: &str = "minecraft:entity.goat.screaming.eat";
/// `SoundEvents.ENTITY_ARMADILLO_EAT`.
pub const ENTITY_ARMADILLO_EAT: &str = "minecraft:entity.armadillo.eat";
/// `SoundEvents.ENTITY_SNIFFER_EAT`.
pub const ENTITY_SNIFFER_EAT: &str = "minecraft:entity.sniffer.eat";
/// `SoundEvents.ENTITY_NAUTILUS_EAT`.
pub const ENTITY_NAUTILUS_EAT: &str = "minecraft:entity.nautilus.eat";
/// `SoundEvents.ENTITY_BABY_NAUTILUS_EAT`.
pub const ENTITY_BABY_NAUTILUS_EAT: &str = "minecraft:entity.baby_nautilus.eat";
/// `SoundEvents.ENTITY_ZOMBIE_NAUTILUS_EAT`.
pub const ENTITY_ZOMBIE_NAUTILUS_EAT: &str = "minecraft:entity.zombie_nautilus.eat";
/// `SoundEvents.ENTITY_CAMEL_EAT`.
pub const ENTITY_CAMEL_EAT: &str = "minecraft:entity.camel.eat";
/// `SoundEvents.ENTITY_CAMEL_HUSK_EAT`.
pub const ENTITY_CAMEL_HUSK_EAT: &str = "minecraft:entity.camel_husk.eat";
/// `SoundEvents.ENTITY_STRIDER_EAT`.
pub const ENTITY_STRIDER_EAT: &str = "minecraft:entity.strider.eat";
/// `SoundEvents.BLOCK_SNIFFER_EGG_PLOP`.
pub const BLOCK_SNIFFER_EGG_PLOP: &str = "minecraft:block.sniffer_egg.plop";
/// `SoundEvents.ENTITY_HORSE_EAT`.
pub const ENTITY_HORSE_EAT: &str = "minecraft:entity.horse.eat";
/// `SoundEvents.ENTITY_BABY_HORSE_EAT`.
pub const ENTITY_BABY_HORSE_EAT: &str = "minecraft:entity.baby_horse.eat";
/// `SoundEvents.ENTITY_DONKEY_EAT`.
pub const ENTITY_DONKEY_EAT: &str = "minecraft:entity.donkey.eat";
/// `SoundEvents.ENTITY_MULE_EAT`.
pub const ENTITY_MULE_EAT: &str = "minecraft:entity.mule.eat";
/// `SoundEvents.ENTITY_LLAMA_EAT`.
pub const ENTITY_LLAMA_EAT: &str = "minecraft:entity.llama.eat";
/// `SoundEvents.ENTITY_ZOMBIE_HORSE_EAT`.
pub const ENTITY_ZOMBIE_HORSE_EAT: &str = "minecraft:entity.zombie_horse.eat";
/// `SoundEvents.ENTITY_PARROT_EAT`.
pub const ENTITY_PARROT_EAT: &str = "minecraft:entity.parrot.eat";
/// `SoundEvents.ENTITY_ENDERMAN_TELEPORT`.
pub const ENTITY_ENDERMAN_TELEPORT: &str = "minecraft:entity.enderman.teleport";
/// `SoundEvents.ENTITY_DOLPHIN_EAT`.
pub const ENTITY_DOLPHIN_EAT: &str = "minecraft:entity.dolphin.eat";

static NAMES: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/builtin_sounds_26_3.json"))
        .expect("embedded 26.3 sound index")
});
static IDS: LazyLock<HashMap<&'static str, u32>> = LazyLock::new(|| {
    NAMES
        .iter()
        .enumerate()
        .map(|(id, name)| (name.as_str(), id as u32))
        .collect()
});

pub fn names() -> &'static [String] {
    &NAMES
}

pub fn name(id: u32) -> Option<&'static str> {
    names().get(id as usize).map(String::as_str)
}

pub fn id(name: &str) -> Option<u32> {
    IDS.get(name).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_sound_index_is_dense_and_bidirectional() {
        assert!(!names().is_empty());
        for (raw, value) in names().iter().enumerate() {
            assert_eq!(name(raw as u32), Some(value.as_str()));
            assert_eq!(id(value), Some(raw as u32));
        }
        assert_eq!(name(names().len() as u32), None);
        assert_eq!(id("minecraft:not_a_registered_sound"), None);
    }
}
