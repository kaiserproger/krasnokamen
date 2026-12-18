//! Parameterless 26.3 particles. IDs come from the vanilla registries report.
use crate::command_context::Context;
use crate::command_execution::CommandResult;
use crate::tick::TickState;

const PARTICLES: &[&str] = &[
    "angry_villager",
    "block",
    "block_marker",
    "bubble",
    "sulfur_bubbles",
    "noxious_gas",
    "noxious_gas_cloud",
    "geyser",
    "geyser_base",
    "geyser_poof",
    "geyser_plume",
    "cloud",
    "copper_fire_flame",
    "crit",
    "damage_indicator",
    "dragon_breath",
    "dripping_lava",
    "falling_lava",
    "landing_lava",
    "dripping_water",
    "falling_water",
    "dust",
    "dust_color_transition",
    "effect",
    "elder_guardian",
    "enchanted_hit",
    "enchant",
    "end_rod",
    "entity_effect",
    "explosion_emitter",
    "explosion",
    "gust",
    "small_gust",
    "gust_emitter_large",
    "gust_emitter_small",
    "sonic_boom",
    "falling_dust",
    "firework",
    "fishing",
    "flame",
    "infested",
    "cherry_leaves",
    "pale_oak_leaves",
    "red_poplar_leaves",
    "orange_poplar_leaves",
    "yellow_poplar_leaves",
    "tinted_leaves",
    "sculk_soul",
    "sculk_charge",
    "sculk_charge_pop",
    "soul_fire_flame",
    "soul",
    "flash",
    "happy_villager",
    "composter",
    "heart",
    "instant_effect",
    "item",
    "vibration",
    "trail",
    "pause_mob_growth",
    "reset_mob_growth",
    "item_slime",
    "item_cobweb",
    "item_snowball",
    "large_smoke",
    "lava",
    "mycelium",
    "note",
    "poof",
    "portal",
    "rain",
    "smoke",
    "white_smoke",
    "sneeze",
    "spit",
    "squid_ink",
    "sweep_attack",
    "totem_of_undying",
    "underwater",
    "splash",
    "witch",
    "bubble_pop",
    "current_down",
    "bubble_column_up",
    "nautilus",
    "dolphin",
    "campfire_cosy_smoke",
    "campfire_signal_smoke",
    "dripping_honey",
    "falling_honey",
    "landing_honey",
    "falling_nectar",
    "falling_spore_blossom",
    "ash",
    "crimson_spore",
    "warped_spore",
    "spore_blossom_air",
    "dripping_obsidian_tear",
    "falling_obsidian_tear",
    "landing_obsidian_tear",
    "reverse_portal",
    "white_ash",
    "small_flame",
    "snowflake",
    "dripping_dripstone_lava",
    "falling_dripstone_lava",
    "dripping_dripstone_water",
    "falling_dripstone_water",
    "glow_squid_ink",
    "glow",
    "wax_on",
    "wax_off",
    "electric_spark",
    "scrape",
    "shriek",
    "egg_crack",
    "dust_plume",
    "trial_spawner_detection",
    "trial_spawner_detection_ominous",
    "vault_connection",
    "dust_pillar",
    "ominous_spawning",
    "raid_omen",
    "trial_omen",
    "block_crumble",
    "firefly",
    "sulfur_cube_goo",
];

fn particle_id(name: &str) -> Option<i32> {
    PARTICLES
        .iter()
        .position(|value| *value == name)
        .map(|id| id as i32)
}

/// ServerLevel.sendParticles checks the centre of the listener's block
/// against the exact emission point, excluding the radius itself.
fn in_particle_range(listener: [f64; 3], position: [f64; 3], force: bool) -> bool {
    let range = if force { 512.0 } else { 32.0 };
    let squared: f64 = (0..3)
        .map(|i| (listener[i].floor() + 0.5 - position[i]).powi(2))
        .sum();
    squared < range * range
}

/// BucketItem uses ServerLevel.sendParticles, even for the initiating player.
/// Its ALTERNATIVE distribution starts at the block corner, not the centre.
pub(crate) fn evaporation_smoke(state: &mut TickState, pos: crate::boundary::BlockPos) {
    let position = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    let particle_id = particle_id("large_smoke").expect("26.3 large_smoke");
    let listeners: Vec<_> = state
        .players
        .iter()
        .filter_map(|(id, player)| {
            let at = state.entities.pos(state.entities.slot_of(*id)?);
            in_particle_range(at, position, false).then_some(player.connection)
        })
        .collect();
    for connection in listeners {
        state.push_player(
            connection,
            crate::boundary::PlayerChange::CommandParticle {
                particle_id,
                position,
                delta: [1.0; 3],
                speed: 0.0,
                count: 8,
                force: false,
                alternative: true,
            },
        );
    }
}

pub(crate) fn execute(state: &mut TickState, context: Context, input: &str) -> CommandResult {
    match run(state, context, input) {
        Ok(count) => CommandResult::Success(count),
        Err(message) => {
            state.push_player(
                context.connection,
                crate::boundary::PlayerChange::Chat { message },
            );
            CommandResult::Failed
        }
    }
}
fn run(state: &mut TickState, context: Context, input: &str) -> Result<i32, String> {
    let words: Vec<_> = input.split_whitespace().collect();
    if words.len() < 2 || words.len() > 12 {
        return Err(
            "Expected particle <name> [pos] [delta speed count] [force|normal] [viewers]".into(),
        );
    }
    let name = words[1].strip_prefix("minecraft:").unwrap_or(words[1]);
    let id = particle_id(name).ok_or("Unknown particle")?;
    if matches!(
        name,
        "block"
            | "block_marker"
            | "falling_dust"
            | "dust_pillar"
            | "block_crumble"
            | "dust"
            | "dust_color_transition"
            | "entity_effect"
            | "tinted_leaves"
            | "flash"
            | "sculk_charge"
            | "shriek"
            | "item"
            | "vibration"
            | "trail"
            | "dragon_breath"
            | "effect"
            | "instant_effect"
            | "geyser"
            | "geyser_base"
            | "geyser_poof"
            | "geyser_plume"
    ) {
        return Err("Particle options are not supported".into());
    }
    let position = if words.len() > 2 {
        if words.len() < 5 {
            return Err("Expected three particle coordinates".into());
        }
        let mut coords = crate::commands::coords(&words[2..5]).ok_or("Invalid coordinates")?;
        // ParticleCommand's Vec3Argument.vec3() centres absolute integer X/Z
        // only for the position, not the delta (vec3(false)).
        for axis in [0, 2] {
            if !coords[axis].relative && !words[2 + axis].contains('.') {
                coords[axis].value += 0.5;
            }
        }
        crate::commands::resolve_coords(
            coords,
            context.coordinate_origin(coords[0].local),
            context.rotation,
        )
    } else {
        context.position
    };
    let (delta, speed, count) = if words.len() > 5 {
        if words.len() < 10 {
            return Err("Expected delta, speed and count".into());
        }
        let parse = |index: usize| -> Result<f32, String> {
            let value = words[index]
                .parse::<f32>()
                .map_err(|_| "Invalid particle number")?;
            if !value.is_finite() {
                return Err("Invalid particle number".into());
            }
            Ok(value)
        };
        let count = words[9]
            .parse::<i32>()
            .map_err(|_| "Invalid particle count")?;
        if count < 0 {
            return Err("Invalid particle count".into());
        }
        ([parse(5)?, parse(6)?, parse(7)?], parse(8)?, count)
    } else {
        ([0.0; 3], 0.0, 0)
    };
    let force = match words.get(10).copied().unwrap_or("normal") {
        "normal" => false,
        "force" => true,
        _ => return Err("Expected force or normal".into()),
    };
    let target = crate::commands::target_of(words.get(11).copied().unwrap_or("@a"))
        .map_err(|e| e.message())?;
    let targets = crate::dimensions::travel::context_targets(state, context, &target)?;
    let mut sent = 0;
    for entity in targets {
        let Some((dimension, slot)) = crate::dimensions::travel::locate(state, entity) else {
            continue;
        };
        if dimension != context.dimension {
            continue;
        }
        let world = if dimension == state.dimension {
            &mut *state
        } else {
            state
                .other_dimensions
                .get_mut(&dimension)
                .ok_or("Unknown dimension")?
        };
        let Some(connection) = world.connections.entity_connection(entity) else {
            continue;
        };
        if !in_particle_range(world.entities.pos(slot), position, force) {
            continue;
        }
        world.push_player(
            connection,
            crate::boundary::PlayerChange::CommandParticle {
                particle_id: id,
                position,
                delta,
                speed,
                count,
                force,
                alternative: false,
            },
        );
        sent += 1;
    }
    if sent == 0 {
        return Err("No player can see the particle".into());
    }
    Ok(sent)
}

#[cfg(test)]
#[path = "command_particle_tests.rs"]
mod tests;
