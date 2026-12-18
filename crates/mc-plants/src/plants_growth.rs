//! Bounded random-sample vegetation rules. All reads join the native plan.
use super::*;
use crate::roll::Roll;

fn get(read: &Read<'_, impl PlantBlockRead>, at: BlockPos) -> Option<u32> {
    read.get_cached_block(at).map(|id| id.0)
}

fn path<'a>(read: &'a Read<'_, impl PlantBlockRead>, at: BlockPos) -> Option<&'a str> {
    Some(
        read.rules
            .blocks
            .by_id(BlockStateId(get(read, at)?))?
            .block
            .id
            .path(),
    )
}

fn named(read: &Read<'_, impl PlantBlockRead>, name: &str) -> Option<u32> {
    let name = mc_data::Identifier::parse(format!("minecraft:{name}")).ok()?;
    Some(read.rules.blocks.block(&name)?.default.0)
}

fn edit(at: BlockPos, id: u32) -> PlantBlockEdit {
    PlantBlockEdit {
        pos: at,
        new_state: BlockStateId(id),
    }
}

fn air(read: &Read<'_, impl PlantBlockRead>, at: BlockPos) -> bool {
    get(read, at) == Some(read.rules.air)
}

fn source_water(read: &Read<'_, impl PlantBlockRead>, at: BlockPos) -> bool {
    get(read, at).is_some_and(|id| {
        let blocks = read.rules.blocks;
        blocks
            .by_id(BlockStateId(id))
            .is_some_and(|state| state.block.id.path() == "water")
            && prop(blocks, id, "level") == Some("0")
    })
}

pub(super) fn random(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let mut roll = Roll::new(seed);
    match path(read, at)? {
        "kelp" | "cave_vines" | "weeping_vines" | "twisting_vines" => {
            let chance = if path(read, at)? == "kelp" { 7 } else { 10 };
            if roll.below(chance) != 0 {
                return None;
            }
            extend(read, at, id, false, &mut roll)
        }
        "vine" => vine(read, at, id, &mut roll),
        "brown_mushroom" | "red_mushroom" => mushroom_spread(read, at, id, &mut roll),
        _ => None,
    }
}

fn extend(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    forced: bool,
    roll: &mut Roll,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    let name = path(read, at)?;
    let age = prop(blocks, id, "age")?.parse::<u8>().ok()?;
    if age >= 25 && !forced {
        return None;
    }
    let (body, dy) = match name {
        "kelp" => ("kelp_plant", 1),
        "cave_vines" => ("cave_vines_plant", -1),
        "weeping_vines" => ("weeping_vines_plant", -1),
        "twisting_vines" => ("twisting_vines_plant", 1),
        _ => return None,
    };
    let target = BlockPos { y: at.y + dy, ..at };
    if name == "kelp" {
        // KelpBlock.canGrowInto accepts every water level, but not a
        // waterlogged occupant. The host retains this cell's actual stock.
        if path(read, target)? != "water" {
            return None;
        }
    } else if !air(read, target) {
        return None;
    }
    let mut body_id = named(read, body)?;
    let mut tip = with_prop(
        blocks,
        id,
        "age",
        &age.saturating_add(1).min(25).to_string(),
    )?;
    if name == "cave_vines" {
        body_id = with_prop(blocks, body_id, "berries", prop(blocks, id, "berries")?)?;
        tip = with_prop(
            blocks,
            tip,
            "berries",
            if roll.below(9) == 0 { "true" } else { "false" },
        )?;
    }
    Some(vec![edit(at, body_id), edit(target, tip)])
}

fn mushroom_support(read: &Read<'_, impl PlantBlockRead>, at: BlockPos) -> bool {
    let below = BlockPos { y: at.y - 1, ..at };
    match path(read, below) {
        Some("mycelium" | "podzol" | "crimson_nylium" | "warped_nylium") => true,
        Some(_) => {
            read.combined_light_at(at).unwrap_or(15) < 13
                && get(read, below).is_some_and(|id| read.rules.light.suffocating(id) == Some(true))
        }
        None => false,
    }
}

fn mushroom_spread(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    roll: &mut Roll,
) -> Option<Vec<PlantBlockEdit>> {
    if roll.below(25) != 0 {
        return None;
    }
    let mut count = 0;
    for dx in -4..=4 {
        for dz in -4..=4 {
            for dy in -1..=1 {
                if get(
                    read,
                    BlockPos {
                        x: at.x + dx,
                        y: at.y + dy,
                        z: at.z + dz,
                    },
                ) == Some(id)
                {
                    count += 1;
                    if count >= 5 {
                        return None;
                    }
                }
            }
        }
    }
    for _ in 0..4 {
        let target = BlockPos {
            x: at.x + roll.below(3) as i32 - 1,
            y: at.y + roll.below(3) as i32 - 1,
            z: at.z + roll.below(3) as i32 - 1,
        };
        if air(read, target) && mushroom_support(read, target) {
            return Some(vec![edit(target, id)]);
        }
    }
    None
}

fn vine(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    roll: &mut Roll,
) -> Option<Vec<PlantBlockEdit>> {
    if roll.below(4) != 0 {
        return None;
    }
    let blocks = read.rules.blocks;
    let below = BlockPos { y: at.y - 1, ..at };
    if !air(read, below) {
        return None;
    }
    let mut grown = with_prop(blocks, id, "up", "false")?;
    let mut any = false;
    for face in ["north", "south", "west", "east"] {
        let keep = prop(blocks, id, face) == Some("true") && roll.below(2) == 0;
        any |= keep;
        grown = with_prop(blocks, grown, face, if keep { "true" } else { "false" })?;
    }
    any.then(|| vec![edit(below, grown)])
}

pub(super) fn bonemeal(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    let name = path(read, at)?;
    match name {
        "cave_vines" | "cave_vines_plant" => {
            if prop(blocks, id, "berries") == Some("true") {
                return None;
            }
            Some(vec![edit(at, with_prop(blocks, id, "berries", "true")?)])
        }
        "kelp"
        | "kelp_plant"
        | "weeping_vines"
        | "weeping_vines_plant"
        | "twisting_vines"
        | "twisting_vines_plant" => {
            let dy = if name.starts_with("weeping") { -1 } else { 1 };
            let family = name.trim_end_matches("_plant");
            let mut tip = at;
            // Walk the whole cultivated column: bone meal acts on the tip
            // however far it stands above the clicked segment.
            for _ in 0..512 {
                let segment = path(read, tip)?;
                if segment == family {
                    return extend(read, tip, get(read, tip)?, true, &mut Roll::new(seed));
                }
                if family == "kelp" && segment != "kelp_plant" {
                    return None;
                }
                tip.y += dy;
            }
            None
        }
        "short_grass" | "fern" | "seagrass" => {
            let above = BlockPos { y: at.y + 1, ..at };
            if name == "seagrass" {
                if !source_water(read, above) {
                    return None;
                }
            } else if !air(read, above) {
                return None;
            }
            let tall = named(
                read,
                match name {
                    "short_grass" => "tall_grass",
                    "fern" => "large_fern",
                    _ => "tall_seagrass",
                },
            )?;
            Some(vec![
                edit(at, with_prop(blocks, tall, "half", "lower")?),
                edit(above, with_prop(blocks, tall, "half", "upper")?),
            ])
        }
        "rooted_dirt" => {
            let below = BlockPos { y: at.y - 1, ..at };
            air(read, below)
                .then(|| named(read, "hanging_roots").map(|id| vec![edit(below, id)]))?
        }
        "brown_mushroom" | "red_mushroom" => huge_mushroom(read, at, name, seed),
        "azalea" | "flowering_azalea" => {
            // Vanilla `AzaleaBlock`: one 45% roll per meal; success grows the
            // tree only when the canopy fits (two-stage saplings differ).
            if Roll::new(seed).below(20) >= 9 {
                return None;
            }
            azalea_tree(read, at, name, seed)
        }
        "mangrove_propagule" => {
            // Vanilla `MangrovePropaguleBlock`: a planted propagule follows
            // the sapling two-stage chances; a hanging one just ages.
            if prop(blocks, id, "hanging") == Some("true") {
                let age = prop(blocks, id, "age")?.parse::<u8>().ok()?;
                if age >= 4 {
                    return None;
                }
                let next = with_prop(blocks, id, "age", &(age + 1).to_string())?;
                return Some(vec![edit(at, next)]);
            }
            if Roll::new(seed).below(20) >= 9 {
                return None;
            }
            mangrove_tree(read, at, seed)
        }
        "crimson_fungus" | "warped_fungus" => {
            // Vanilla huge-fungus meal: 40% grows on matching nylium.
            if Roll::new(seed).below(5) >= 2 {
                return None;
            }
            huge_fungus(read, at, name, seed)
        }
        "moss_block" => moss_spread(read, at, seed),
        "crimson_nylium" | "warped_nylium" => nylium_foliage(read, at, name, seed),
        "netherrack" => nylium_conversion(read, at, seed),
        "sea_pickle" => sea_pickle_growth(read, at, id, seed),
        // Vanilla duplicates double flowers (except pitcher plants): the
        // plant is retained and one flower item drops. The drop spawns at
        // merge (`farming::accepted_use`); the plan itself edits nothing.
        "sunflower" | "lilac" | "rose_bush" | "peony" => {
            let lower = BlockPos { y: at.y - 1, ..at };
            let upper = BlockPos { y: at.y + 1, ..at };
            // Accept a click on either half of an intact plant.
            let half = prop(blocks, id, "half")?;
            let (root, other) = if half == "lower" {
                (at, upper)
            } else if half == "upper" {
                (lower, at)
            } else {
                return None;
            };
            if path(read, root)? != name || path(read, other)? != name {
                return None;
            }
            Some(Vec::new())
        }
        _ => None,
    }
}

fn huge_mushroom(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    name: &str,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let mut roll = Roll::new(seed);
    if roll.below(5) >= 2 {
        return None;
    }
    let below = BlockPos { y: at.y - 1, ..at };
    if !path(read, below).is_some_and(super::soil) {
        return None;
    }
    let height = 4 + roll.below(3) as i32;
    let stem = named(read, "mushroom_stem")?;
    let cap = named(
        read,
        if name == "brown_mushroom" {
            "brown_mushroom_block"
        } else {
            "red_mushroom_block"
        },
    )?;
    let mut edits = Vec::new();
    for dy in 0..height {
        edits.push(edit(BlockPos { y: at.y + dy, ..at }, stem));
    }
    let layers = if name == "brown_mushroom" { 1 } else { 4 };
    for layer in 0..layers {
        let radius: i32 = if name == "brown_mushroom" {
            3
        } else if layer == 0 {
            1
        } else {
            2
        };
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx.abs() == radius && dz.abs() == radius {
                    continue;
                }
                if layer > 0 && dx.abs() < radius && dz.abs() < radius {
                    continue;
                }
                edits.push(edit(
                    BlockPos {
                        x: at.x + dx,
                        y: at.y + height - layer,
                        z: at.z + dz,
                    },
                    cap,
                ));
            }
        }
    }
    for cell in &edits {
        let pos = cell.pos;
        if pos != at && !air(read, pos) {
            return None;
        }
    }
    Some(edits)
}

/// Vanilla azalea fertilizer (`AzaleaTreeFeature`): a bending trunk
/// 4-6 high with a further 1-2 sideways bend, foliage radius 3 height 2
/// scattered around the upper trunk, dirt below turned to rooted dirt.
/// Wiki-level shape, not bit-exact placement.
fn azalea_tree(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    name: &str,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    let mut roll = Roll::new(seed);
    let height = 4 + roll.below(3) as i32;
    let bend = 1 + roll.below(2) as i32;
    let bend_dx = roll.below(4) as i32 - 1;
    let bend_dz = roll.below(4) as i32 - 1;
    let (bend_dx, bend_dz) = if bend_dx == 0 && bend_dz == 0 {
        (1, 0)
    } else {
        (bend_dx.clamp(-1, 1), bend_dz.clamp(-1, 1))
    };
    for dy in 1..=height + bend + 3 {
        if !air(read, BlockPos { y: at.y + dy, ..at }) {
            return None;
        }
    }
    let log = with_prop(blocks, named(read, "oak_log")?, "axis", "y")?;
    let leaves = if name == "flowering_azalea" {
        named(read, "flowering_azalea_leaves")?
    } else {
        named(read, "azalea_leaves")?
    };
    let rooted = named(read, "rooted_dirt")?;
    let mut edits = Vec::new();
    // Dirt directly below the trunk becomes rooted dirt.
    edits.push(edit(BlockPos { y: at.y - 1, ..at }, rooted));
    edits.push(edit(at, log));
    for dy in 1..height {
        edits.push(edit(BlockPos { y: at.y + dy, ..at }, log));
    }
    // The bend leans sideways near the top.
    let mut top = BlockPos {
        y: at.y + height,
        ..at
    };
    for _ in 1..=bend {
        top = BlockPos {
            x: top.x + bend_dx,
            y: top.y + 1,
            z: top.z + bend_dz,
        };
        edits.push(edit(top, log));
    }
    // Foliage radius 3, height 2, scattered around the upper trunk.
    for dy in -1i32..=1 {
        let radius: i32 = if dy == 1 { 2 } else { 3 };
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx == 0 && dz == 0 && dy <= 0 {
                    continue;
                }
                if dx.abs() + dz.abs() + dy.abs() > 4 && roll.below(2) == 0 {
                    continue;
                }
                if dx.abs() == radius && dz.abs() == radius && roll.below(2) == 0 {
                    continue;
                }
                let cell = BlockPos {
                    x: top.x + dx,
                    y: top.y + dy,
                    z: top.z + dz,
                };
                if air(read, cell) {
                    edits.push(edit(cell, leaves));
                }
            }
        }
    }
    Some(edits)
}

/// Vanilla mangrove propagule fertilizer: a small mangrove tree. Requires a
/// planted (non-hanging) propagule on soil with open air above.
fn mangrove_tree(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    if prop(blocks, get(read, at)?, "hanging") == Some("true") {
        return None;
    }
    let below = BlockPos { y: at.y - 1, ..at };
    if !matches!(
        path(read, below)?,
        "dirt"
            | "coarse_dirt"
            | "rooted_dirt"
            | "mud"
            | "muddy_mangrove_roots"
            | "moss_block"
            | "grass_block"
            | "podzol"
            | "mycelium"
            | "sand"
            | "clay"
    ) {
        return None;
    }
    let mut roll = Roll::new(seed);
    // Vanilla checks up to ~15 high with horizontal room around the roots;
    // height grows with the space the roots can spread into.
    let height = 4 + roll.below(3) as i32;
    for dy in 1..=height + 2 {
        if !air(read, BlockPos { y: at.y + dy, ..at }) {
            return None;
        }
    }
    for dx in -3i32..=3 {
        for dz in -3i32..=3 {
            if !air(
                read,
                BlockPos {
                    x: at.x + dx,
                    y: at.y + height,
                    z: at.z + dz,
                },
            ) {
                return None;
            }
        }
    }
    let log = with_prop(blocks, named(read, "mangrove_log")?, "axis", "y")?;
    let leaves = named(read, "mangrove_leaves")?;
    let roots = named(read, "mangrove_roots")?;
    let mut edits = Vec::new();
    // Prop roots spread sideways at the base before the trunk rises.
    for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        let foot = BlockPos {
            x: at.x + dx,
            y: at.y,
            z: at.z + dz,
        };
        if air(read, foot) && roll.below(2) == 0 {
            edits.push(edit(foot, roots));
        }
    }
    for dy in 0..=height {
        edits.push(edit(BlockPos { y: at.y + dy, ..at }, log));
    }
    for dy in (height - 2)..=height {
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                if dx.abs() == 2 && dz.abs() == 2 {
                    continue;
                }
                let cell = BlockPos {
                    x: at.x + dx,
                    y: at.y + dy,
                    z: at.z + dz,
                };
                if air(read, cell) {
                    edits.push(edit(cell, leaves));
                }
            }
        }
    }
    Some(edits)
}

/// Vanilla huge fungi (`HugeFungusFeature`): crimson/warped fungus on
/// its own nylium grows a stem 4-13 high (1-in-12 doubles) with a wart hat
/// reaching up to 3 out, radius varying by layer. Wiki-level shape.
fn huge_fungus(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    name: &str,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    let (stem, cap, soil) = if name == "crimson_fungus" {
        ("crimson_stem", "nether_wart_block", "crimson_nylium")
    } else {
        ("warped_stem", "warped_wart_block", "warped_nylium")
    };
    let below = BlockPos { y: at.y - 1, ..at };
    if path(read, below)? != soil {
        return None;
    }
    let mut roll = Roll::new(seed);
    let mut height = 4 + roll.below(10) as i32;
    if roll.below(12) == 0 {
        height *= 2;
    }
    for dy in 1..=height + 1 {
        if !air(read, BlockPos { y: at.y + dy, ..at }) {
            return None;
        }
    }
    let stem_id = with_prop(blocks, named(read, stem)?, "axis", "y")?;
    let cap_id = named(read, cap)?;
    let mut edits = Vec::new();
    for dy in 0..height {
        edits.push(edit(BlockPos { y: at.y + dy, ..at }, stem_id));
    }
    // Wart hat: wide flat brim low, narrowing peak above the stem top.
    for (layer, radius) in [(0, 3i32), (1, 3), (2, 2), (3, 1)] {
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx.abs() == radius && dz.abs() == radius {
                    continue;
                }
                if layer > 0 && dx.abs() + dz.abs() > radius + 1 && roll.below(2) == 0 {
                    continue;
                }
                if dx == 0 && dz == 0 && layer < 3 {
                    continue;
                }
                let cell = BlockPos {
                    x: at.x + dx,
                    y: at.y + height - 1 + layer,
                    z: at.z + dz,
                };
                if air(read, cell) {
                    edits.push(edit(cell, cap_id));
                }
            }
        }
    }
    Some(edits)
}

/// Vanilla moss fertilizer: neighboring stone/dirt-family converts to moss,
/// with moss carpet above where air allows.
fn moss_spread(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let mut roll = Roll::new(seed);
    let moss = named(read, "moss_block")?;
    let carpet = named(read, "moss_carpet")?;
    let mut edits = Vec::new();
    for dx in -2..=2 {
        for dz in -2..=2 {
            for dy in -1..=1 {
                if dx == 0 && dy == 0 && dz == 0 {
                    continue;
                }
                if roll.below(3) == 0 {
                    continue;
                }
                let cell = BlockPos {
                    x: at.x + dx,
                    y: at.y + dy,
                    z: at.z + dz,
                };
                if !matches!(
                    path(read, cell)?,
                    "stone"
                        | "dirt"
                        | "coarse_dirt"
                        | "rooted_dirt"
                        | "grass_block"
                        | "podzol"
                        | "gravel"
                        | "sand"
                        | "andesite"
                        | "diorite"
                        | "granite"
                        | "tuff"
                ) {
                    continue;
                }
                edits.push(edit(cell, moss));
                let above = BlockPos {
                    y: cell.y + 1,
                    ..cell
                };
                if air(read, above) && roll.below(4) == 0 {
                    edits.push(edit(above, carpet));
                }
                if edits.len() >= 12 {
                    return Some(edits);
                }
            }
        }
    }
    (!edits.is_empty()).then_some(edits)
}

/// Vanilla nylium fertilizer: roots, sprouts and fungi sprout on nearby
/// nylium with free air above.
fn nylium_foliage(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    name: &str,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let mut roll = Roll::new(seed);
    let (roots, fungus) = if name == "crimson_nylium" {
        ("crimson_roots", "crimson_fungus")
    } else {
        ("warped_roots", "warped_fungus")
    };
    let mut edits = Vec::new();
    for _ in 0..8 {
        let cell = BlockPos {
            x: at.x + roll.below(7) as i32 - 3,
            y: at.y + 1,
            z: at.z + roll.below(7) as i32 - 3,
        };
        let soil = BlockPos {
            y: cell.y - 1,
            ..cell
        };
        if path(read, soil)? != name || !air(read, cell) {
            continue;
        }
        let pick = roll.below(10);
        let plant = if pick == 0 {
            fungus
        } else if pick <= 3 {
            "nether_sprouts"
        } else {
            roots
        };
        if let Some(id) = named(read, plant) {
            edits.push(edit(cell, id));
        }
        if edits.len() >= 4 {
            break;
        }
    }
    // Netherrack directly adjacent to nylium converts to that nylium.
    for dx in -1..=1 {
        for dz in -1..=1 {
            for dy in -1..=1 {
                if dx == 0 && dy == 0 && dz == 0 {
                    continue;
                }
                let cell = BlockPos {
                    x: at.x + dx,
                    y: at.y + dy,
                    z: at.z + dz,
                };
                if path(read, cell)? == "netherrack"
                    && let Some(id) = named(read, name)
                {
                    edits.push(edit(cell, id));
                    return Some(edits);
                }
            }
        }
    }
    (!edits.is_empty()).then_some(edits)
}

/// Bone meal on netherrack beside nylium converts it to that nylium.
fn nylium_conversion(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let _ = seed;
    for dx in -1..=1 {
        for dz in -1..=1 {
            for dy in -1..=1 {
                if dx == 0 && dy == 0 && dz == 0 {
                    continue;
                }
                let cell = BlockPos {
                    x: at.x + dx,
                    y: at.y + dy,
                    z: at.z + dz,
                };
                let found = path(read, cell)?;
                if (found == "crimson_nylium" || found == "warped_nylium")
                    && let Some(id) = named(read, found)
                {
                    return Some(vec![edit(at, id)]);
                }
            }
        }
    }
    None
}

/// Vanilla sea-pickle fertilizer: a waterlogged colony gains pickles up to
/// four, and spreads new pickles onto adjacent live coral.
fn sea_pickle_growth(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    let coral = |name| {
        matches!(
            name,
            "tube_coral_block"
                | "brain_coral_block"
                | "bubble_coral_block"
                | "fire_coral_block"
                | "horn_coral_block"
        )
    };
    if prop(blocks, id, "waterlogged") != Some("true")
        || !coral(path(read, BlockPos { y: at.y - 1, ..at })?)
    {
        return None;
    }
    let mut roll = Roll::new(seed);
    let mut edits = vec![edit(at, with_prop(blocks, id, "pickles", "4")?)];
    for dx in -2_i32..=2 {
        for dz in -2_i32..=2 {
            if dx.abs() + dz.abs() > 2 || (dx == 0 && dz == 0) {
                continue;
            }
            for dy in -1..=0 {
                let cell = BlockPos {
                    x: at.x + dx,
                    y: at.y + dy,
                    z: at.z + dz,
                };
                let soil = BlockPos {
                    y: cell.y - 1,
                    ..cell
                };
                if coral(path(read, soil)?) && source_water(read, cell) && roll.below(6) == 0 {
                    let count = (roll.below(3) + 1).to_string();
                    edits.push(edit(cell, with_prop(blocks, id, "pickles", &count)?));
                }
            }
        }
    }
    Some(edits)
}

/// Pointed dripstone renewal: a down-tipped stalactite with a fluid source
/// above fills the cauldron below, and water-fed columns keep growing.
pub(super) fn dripstone(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    seed: u64,
    drip: &mut Option<(BlockPos, mc_data::block_facts::FluidKind)>,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    // Pinned PointedDripstoneBlock.randomTick: fluid transfer and growth run
    // only at isStalactiteStartPos (a down stalactite with no pointed
    // dripstone above), then act through the column tip (findTip).
    if prop(blocks, id, "vertical_direction") != Some("down")
        || path(read, BlockPos { y: at.y + 1, ..at })? == "pointed_dripstone"
    {
        return None;
    }
    let mut roll = Roll::new(seed);
    let cap = BlockPos { y: at.y + 1, ..at };
    let cap_name = path(read, cap)?;
    let source = BlockPos { y: cap.y + 1, ..at };
    let source_id = get(read, source)?;
    let source_name = path(read, source)?;
    // After the first bottle the donor is no longer a source block. Exact
    // payment is checked by the host; a waterlogged support cannot be split.
    use mc_data::block_facts::FluidKind;
    let full = prop(blocks, source_id, "level") == Some("0");
    let kind = match source_name {
        "water" => FluidKind::Water,
        "lava" if full => FluidKind::Lava,
        _ => return None,
    };
    // findTip: follow the down column (at most 11 cells) to its tip.
    let is_tip = |state| matches!(prop(blocks, state, "thickness"), Some("tip" | "tip_merge"));
    let (mut tip, mut tip_id) = (at, id);
    for _ in 0..11 {
        if is_tip(tip_id) {
            break;
        }
        tip.y -= 1;
        if path(read, tip)? != "pointed_dripstone" {
            return None;
        }
        tip_id = get(read, tip)?;
        if prop(blocks, tip_id, "vertical_direction") != Some("down") {
            return None;
        }
    }
    if !is_tip(tip_id) {
        return None;
    }
    if prop(blocks, tip_id, "waterlogged") == Some("true") {
        return None;
    }
    if kind == FluidKind::Water
        && full
        && cap_name == "dripstone_block"
        && at.y - tip.y < 8
        && let Some(growth) = grow_dripstone(read, tip, tip_id, &mut roll)
    {
        return Some(growth);
    }
    if roll.below(256) >= if kind == FluidKind::Lava { 15 } else { 45 } {
        return None;
    }
    for distance in 1..=10 {
        let cell = BlockPos {
            y: tip.y - distance,
            ..tip
        };
        match path(read, cell)? {
            "air" => {}
            "cauldron" | "water_cauldron" | "lava_cauldron" => {
                let edits = fill_cauldron(read, cell, kind)?;
                *drip = Some((source, kind));
                return Some(edits);
            }
            _ => return None,
        }
    }
    None
}

/// Raise the cauldron at `cell` one level toward `fluid`.
fn fill_cauldron(
    read: &Read<'_, impl PlantBlockRead>,
    cell: BlockPos,
    fluid: mc_data::block_facts::FluidKind,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    let current = get(read, cell)?;
    let entry = blocks.by_id(BlockStateId(current))?;
    let name = entry.block.id.path();
    if fluid == mc_data::block_facts::FluidKind::Lava {
        if name != "cauldron" {
            return None;
        }
        return Some(vec![edit(cell, named(read, "lava_cauldron")?)]);
    }
    let level = entry
        .properties
        .iter()
        .find(|(key, _)| key == "level")
        .and_then(|(_, value)| value.parse::<u8>().ok())
        .unwrap_or(0);
    if !matches!(name, "cauldron" | "water_cauldron") || level >= 3 {
        return None;
    }
    let filled = named(read, "water_cauldron")?;
    let next = with_prop(blocks, filled, "level", &(level + 1).to_string())?;
    Some(vec![edit(cell, next)])
}

/// Water-fed stalactite/stalagmite growth: extend the down tip into air, or
/// raise a tip-up stalagmite standing a few cells below.
fn grow_dripstone(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    roll: &mut Roll,
) -> Option<Vec<PlantBlockEdit>> {
    // Pinned 26.1.2 PointedDripstoneBlock.randomTick: nextFloat < 0.011377778f.
    // nextFloat is 24 random bits over 2^24; 0.011377778f * 2^24 =
    // 190887.4375, so the float compare is exactly top-24-bits < 190888.
    if roll.below(1 << 24) >= 190888 {
        return None;
    }
    let blocks = read.rules.blocks;
    let below = BlockPos { y: at.y - 1, ..at };
    if roll.below(2) == 0 {
        if !air(read, below) {
            return None;
        }
        let middle = with_prop(blocks, id, "thickness", "frustum")?;
        let tip = with_prop(blocks, id, "thickness", "tip")?;
        return Some(vec![edit(at, middle), edit(below, tip)]);
    }
    for gap in 1..=10 {
        let cell = BlockPos {
            y: at.y - gap,
            ..at
        };
        if air(read, cell) {
            continue;
        }
        let state = get(read, cell)?;
        let above = BlockPos {
            y: cell.y + 1,
            ..cell
        };
        if !air(read, above) {
            return None;
        }
        if path(read, cell)? == "pointed_dripstone" {
            if prop(blocks, state, "vertical_direction") != Some("up")
                || prop(blocks, state, "thickness") != Some("tip")
                || prop(blocks, state, "waterlogged") == Some("true")
            {
                return None;
            }
            return Some(vec![
                edit(cell, with_prop(blocks, state, "thickness", "frustum")?),
                edit(above, state),
            ]);
        }
        if sturdy(blocks, read.world, above, cell) {
            let up = with_prop(blocks, id, "vertical_direction", "up")?;
            return Some(vec![edit(
                above,
                with_prop(blocks, up, "thickness", "tip")?,
            )]);
        }
        return None;
    }
    None
}

/// Budding amethyst renewal: exposed air/source-water faces grow small buds,
/// and existing buds advance toward harvestable clusters.
pub(super) fn amethyst(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    seed: u64,
) -> Option<Vec<PlantBlockEdit>> {
    let blocks = read.rules.blocks;
    let mut roll = Roll::new(seed);
    let faces: [(&str, BlockPos); 6] = [
        ("down", BlockPos { y: at.y - 1, ..at }),
        ("up", BlockPos { y: at.y + 1, ..at }),
        ("north", BlockPos { z: at.z - 1, ..at }),
        ("south", BlockPos { z: at.z + 1, ..at }),
        ("west", BlockPos { x: at.x - 1, ..at }),
        ("east", BlockPos { x: at.x + 1, ..at }),
    ];
    if roll.below(5) != 0 {
        return None;
    }
    let (facing, cell) = faces[roll.below(6) as usize];
    let found = path(read, cell)?;
    let next = match found {
        "small_amethyst_bud" => "medium_amethyst_bud",
        "medium_amethyst_bud" => "large_amethyst_bud",
        "large_amethyst_bud" => "amethyst_cluster",
        "air" => "small_amethyst_bud",
        "water" if prop(blocks, get(read, cell)?, "level") == Some("0") => "small_amethyst_bud",
        _ => return None,
    };
    let current = get(read, cell)?;
    if next != "small_amethyst_bud" && prop(blocks, current, "facing") != Some(facing) {
        return None;
    }
    let grown = with_prop(blocks, named(read, next)?, "facing", facing)?;
    let wet = if found == "water" {
        "true"
    } else {
        prop(blocks, current, "waterlogged").unwrap_or("false")
    };
    Some(vec![edit(
        cell,
        with_prop(blocks, grown, "waterlogged", wet)?,
    )])
}

/// Vanilla turtle-egg random tick: crack staging at night on sand.
/// Sniffer eggs and frogspawn use the scheduled clock in the host.
pub(super) fn hatch(
    read: &Read<'_, impl PlantBlockRead>,
    at: BlockPos,
    id: u32,
    seed: u64,
    night: bool,
) -> Option<(Vec<PlantBlockEdit>, Vec<HatchBirth>)> {
    let blocks = read.rules.blocks;
    let name = path(read, at)?;
    let mut roll = Roll::new(seed);
    match name {
        "turtle_egg" => {
            if !night {
                return None;
            }
            let below = BlockPos { y: at.y - 1, ..at };
            if !matches!(path(read, below)?, "sand" | "red_sand" | "suspicious_sand") {
                return None;
            }
            if roll.below(200) != 0 {
                return None;
            }
            let hatch = prop(blocks, id, "hatch")?.parse::<u8>().ok()?;
            let eggs = prop(blocks, id, "eggs")?.parse::<u8>().ok()?;
            if hatch < 2 {
                let next = with_prop(blocks, id, "hatch", &(hatch + 1).to_string())?;
                return Some((vec![edit(at, next)], Vec::new()));
            }
            let air = read.rules.air;
            let mut births = Vec::new();
            for index in 0..eggs.max(1) {
                births.push((
                    "turtle",
                    [
                        f64::from(at.x) + 0.5 + f64::from(index % 2) * 0.3 - 0.15,
                        f64::from(at.y) + 1.0,
                        f64::from(at.z) + 0.5 + f64::from(index / 2) * 0.3 - 0.15,
                    ],
                ));
            }
            Some((vec![edit(at, air)], births))
        }
        // Sniffer eggs and frogspawn run on the scheduled block-tick
        // clock (SnifferEggBlock thirds, FrogspawnBlock hatch delay), not
        // the random tick.
        _ => None,
    }
}
