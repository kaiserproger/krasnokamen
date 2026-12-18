use super::*;
use mc_worldgen::end::spikes;
use mc_worldgen::vanilla_features::LegacyRandom;

const REBUILD_RADIUS: i32 = 10;

pub(super) fn shuffle<const N: usize>(seed: i64) -> [u8; N] {
    let mut order = std::array::from_fn(|i| i as u8);
    mc_worldgen::village::solver::shuffle(&mut order, &mut LegacyRandom::new(seed));
    order
}

fn spike(state: &TickState, index: u8) -> spikes::Spike {
    spikes::ring(state.world.seed())[usize::from(index)]
}

pub(super) fn position(state: &TickState, index: u8) -> [f64; 3] {
    spike(state, index).crystal()
}

fn resident(state: &TickState, x: i32, z: i32, radius: i32) -> bool {
    let chunks = |c: i32| (c - radius).div_euclid(16)..=(c + radius).div_euclid(16);
    chunks(x).all(|cx| chunks(z).all(|cz| state.world.has_chunk(cx, cz)))
}

pub(super) fn ready(state: &TickState) -> bool {
    let exit = crate::end_portals::EXIT;
    resident(state, exit.x, exit.z, 3)
        && spikes::CENTERS
            .iter()
            .all(|&(x, z)| resident(state, x, z, REBUILD_RADIUS))
}

pub(super) enum Rebuild {
    NotDue,
    Waiting,
    Ready(u8),
}

// Admission and eviction precede the two fight phases. Both use this
// decision so a missing neighbour pauses the effects *and* the clock.
pub(super) fn rebuild_step(state: &TickState, respawn: &Respawn) -> Rebuild {
    if respawn.stage != 2 || respawn.time % 40 != 39 {
        return Rebuild::NotDue;
    }
    let index = (respawn.time / 40) as u8;
    let (x, z) = spikes::CENTERS[usize::from(index)];
    if resident(state, x, z, REBUILD_RADIUS) {
        Rebuild::Ready(index)
    } else {
        Rebuild::Waiting
    }
}

pub(super) fn write_state(
    state: &mut TickState,
    changes: &mut ChangeSet,
    at: [i32; 3],
    block: u32,
) {
    let [x, y, z] = at;
    if state.world.block_at(x, y, z) == Some(block) {
        return;
    }
    state.world.set_block(x, y, z, block);
    changes.blocks.push(crate::boundary::BlockChange {
        position: crate::boundary::BlockPos { x, y, z },
        state: block,
    });
}
pub(super) fn write_block(
    state: &mut TickState,
    changes: &mut ChangeSet,
    at: [i32; 3],
    name: &str,
) {
    let id = mc_data::Identifier::parse(name).expect("canonical fight block");
    let block = state
        .registry
        .blocks
        .block(&id)
        .expect("vanilla fight block")
        .default
        .0;
    write_state(state, changes, at, block);
}

fn bind_cap(crystals: &mut [Crystal], index: u8, spike: spikes::Spike) -> bool {
    let mut occupied = false;
    let position = spike.crystal();
    for crystal in crystals {
        if crystal.position == position {
            crystal.pillar = Some(index);
            occupied = true;
        }
    }
    occupied
}

// Imported towers already exist. A fresh save made before the first fight
// scan must leave new placements unbound until their cage is built.
pub(super) fn restore_membership(state: &mut TickState) {
    if !state.end_fight.crystals.is_empty() {
        for (index, spike) in spikes::ring(state.world.seed()).into_iter().enumerate() {
            bind_cap(&mut state.end_fight.crystals, index as u8, spike);
        }
    }
}

pub(super) fn build(state: &mut TickState, changes: &mut ChangeSet, index: u8) {
    if state
        .end_fight
        .crystals
        .iter()
        .any(|crystal| crystal.pillar == Some(index))
    {
        return;
    }
    let spike = spike(state, index);
    let (x, height, z) = (spike.x, spike.cap_y, spike.z);
    let respawning = state.end_fight.dragon_killed;
    let placed = !respawning && bind_cap(&mut state.end_fight.crystals, index, spike);
    if !placed {
        let obsidian = crate::portals::state_id(state, "minecraft:obsidian", &[]);
        for (wx, wz) in spike.columns() {
            for y in spikes::FOOTING_Y..height {
                write_state(state, changes, [wx, y, wz], obsidian);
            }
        }
    }
    if spike.guarded {
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                for dy in 0..=3 {
                    let roof = dy == 3;
                    if dx.abs() != 2 && dz.abs() != 2 && !roof {
                        continue;
                    }
                    if placed
                        && state.world.block_at(x + dx, height + dy, z + dz)
                            != Some(state.registry.states.air)
                    {
                        continue;
                    }
                    let along_z = dx.abs() == 2 || roof;
                    let along_x = dz.abs() == 2 || roof;
                    let properties = [
                        ("north", along_z && dz != -2),
                        ("south", along_z && dz != 2),
                        ("west", along_x && dx != -2),
                        ("east", along_x && dx != 2),
                    ];
                    let id = mc_data::Identifier::parse("minecraft:iron_bars").unwrap();
                    let props: Vec<_> = properties
                        .iter()
                        .map(|(k, v)| ((*k).to_string(), v.to_string()))
                        .chain(std::iter::once(("waterlogged".into(), "false".into())))
                        .collect();
                    let block = state
                        .registry
                        .blocks
                        .by_name_and_props(&id, &props)
                        .expect("vanilla iron-bar states")
                        .0;
                    write_state(state, changes, [x + dx, height + dy, z + dz], block);
                }
            }
        }
    }
    if placed {
        return;
    }
    write_block(state, changes, [x, height, z], "minecraft:bedrock");
    write_block(state, changes, [x, height + 1, z], "minecraft:fire");
    let position = spike.crystal();
    let id = state.spawn_mob(type_id(state, "minecraft:end_crystal"), position, 1.0);
    let slot = state.entities.slot_of(id).expect("crystal spawned");
    let uuid = state.entities.row(slot).uuid;
    state.end_fight.crystals.push(Crystal {
        uuid,
        position,
        pillar: Some(index),
        beam: respawning.then_some([0, 128, 0]),
        invulnerable: respawning,
    });
    changes.entities_spawned.push(id);
}
pub(super) fn rebuild(state: &mut TickState, changes: &mut ChangeSet, index: u8) {
    let old: Vec<_> = state
        .end_fight
        .crystals
        .iter()
        .filter(|c| c.pillar == Some(index))
        .map(|c| c.uuid)
        .collect();
    for uuid in &old {
        if let Some(slot) = state.entities.slot_of_uuid(*uuid) {
            let id = state.entities.body(slot).id;
            state.remove_entity(slot);
            changes.entities_removed.push(id);
        }
    }
    state.end_fight.crystals.retain(|c| !old.contains(&c.uuid));
    let spike = spike(state, index);
    let air = state.registry.states.air;
    let extent = -REBUILD_RADIUS..=REBUILD_RADIUS;
    for dx in extent.clone() {
        for dz in extent.clone() {
            for dy in extent.clone() {
                let pos = [spike.x + dx, spike.cap_y + dy, spike.z + dz];
                write_state(state, changes, pos, air);
            }
        }
    }
    let [px, _, pz] = spike.crystal();
    crate::explosion::apply_no_blocks(state, [px, f64::from(spike.cap_y), pz], 5.0, &[]);
    build(state, changes, index);
}
