use super::*;
use crate::end_portals;
use crate::portals::state_id;
use mc_world::ChunkPos;
use mc_worldgen::end::spikes;

#[test]
fn arena_waits_for_off_diagonal_and_podium_chunks() {
    let directory = tempfile::tempdir().unwrap();
    let mut s = arena(42, Some(directory.path()));
    s.world.flush_dirty(&Default::default()).unwrap();
    let mut want: rustc_hash::FxHashMap<_, _> =
        s.world.chunks().map(|chunk| (chunk.pos, 0)).collect();
    for missing in [ChunkPos { x: 3, z: -1 }, ChunkPos { x: -1, z: 0 }] {
        want.remove(&missing);
        assert_eq!(s.world.evict_outside(&want), [missing]);
        assert!(!pillars::ready(&s));
        want.insert(missing, 0);
        assert_eq!(s.world.ensure(&want), [missing]);
        assert!(pillars::ready(&s));
    }
    join(&mut s);
    assert!(s.end_fight.initialized);
    assert_eq!(s.end_fight.crystals.len(), 10);
}

#[test]
fn frozen_first_entry_keeps_the_players_crystal_on_unfreeze() {
    frozen_placement(0, [42, 100, 0]);
}

#[test]
fn frozen_placement_keeps_both_cages_and_the_guarded_crystal() {
    frozen_placement(4, [-34, 79, 24]);
}

fn frozen_placement(index: u8, [x, y, z]: [i32; 3]) {
    let end = state();
    let mut root = TickState::new(
        Arc::clone(&end.registry),
        crate::horde_bench::flat_world(&end.registry),
        0,
        4096,
    );
    root.other_dimensions.insert(Dimension::End, Box::new(end));
    join(&mut root);
    let connection = ConnectionId(1);
    let player = root.connections.entity_of(connection).unwrap();
    let command = |text: &str| PlayerInput::Command {
        connection,
        command: text.into(),
        permission_level: 4,
    };
    let offset = if index == 0 { 2.5 } else { 1.5 };
    let tp = format!(
        "execute in the_end run tp @s {} {y} {}",
        f64::from(x) + offset,
        f64::from(z) + 0.5
    );
    for input in [
        "tick freeze",
        &tp,
        "gamemode survival @s",
        "give @s minecraft:end_crystal",
    ] {
        run_tick(&mut root, &[command(input)]);
    }
    let end = &root.other_dimensions[&Dimension::End];
    assert!(root.tick_control.frozen() && !end.end_fight.initialized);
    assert_eq!(
        end.world.block_at(x, y, z),
        Some(state_id(end, "minecraft:bedrock", &[]))
    );
    let held = crate::tick::held_slot_index(&end.players[&player], mc_domain::Hand::Main);
    assert_eq!(end.players[&player].inventory.slots[held].count, 1);
    let place = PlayerInput::UseItemOn {
        connection,
        hand: mc_domain::Hand::Main,
        position: crate::boundary::BlockPos { x, y, z },
        face: 1,
        cursor: [0.5, 1.0, 0.5],
        sequence: 1,
    };
    let (placed, _, _) = run_tick(&mut root, &[place]);
    let end = &root.other_dimensions[&Dimension::End];
    assert!(!end.end_fight.initialized);
    assert!(end.players[&player].inventory.slots[held].is_empty());
    let changes = &placed.snapshot.dimensions[&Dimension::End].changes;
    let [id] = changes.entities_spawned[..] else {
        panic!(
            "expected a single placement: {:?}",
            changes.entities_spawned
        );
    };
    let slot = end.entities.slot_of(id).unwrap();
    let uuid = end.entities.row(slot).uuid;
    let cap = [f64::from(x) + 0.5, f64::from(y + 1), f64::from(z) + 0.5];
    assert!(is_crystal(end, slot));
    assert_eq!(end.entities.pos(slot), cap);
    let saved = (index == 4).then(|| full_restore(end));
    if saved.is_some() {
        run_tick(&mut root, &[command("setblock -34 77 24 stone")]);
        run_tick(&mut root, &[command("setblock -32 81 25 stone")]);
    }

    run_tick(&mut root, &[command("tick unfreeze")]);
    run_tick(&mut root, &[]);
    let end = &root.other_dimensions[&Dimension::End];
    assert!(end.end_fight.initialized);
    let occupants: Vec<_> = end
        .entities
        .slots()
        .filter(|&slot| is_crystal(end, slot) && end.entities.pos(slot) == cap)
        .map(|slot| end.entities.body(slot).id)
        .collect();
    assert_eq!(occupants, [id], "crystals on the first generated cap");
    assert_eq!(end.end_fight.crystals.len(), 10);
    let crystal = end
        .end_fight
        .crystals
        .iter()
        .find(|c| c.uuid == uuid)
        .unwrap();
    assert_eq!(crystal.pillar, Some(index));
    assert_eq!(end.entities.slot_of_uuid(uuid), end.entities.slot_of(id));
    if let Some(mut reopened) = saved {
        let stone = state_id(end, "minecraft:stone", &[]);
        assert_eq!(end.world.block_at(-34, 77, 24), Some(stone));
        assert_eq!(end.world.block_at(-32, 81, 25), Some(stone));
        join(&mut reopened);
        assert_eq!(reopened.end_fight.crystals.len(), 10);
        assert_eq!(
            reopened
                .entities
                .row(reopened.entities.slot_of(id).unwrap())
                .uuid,
            uuid
        );
        assert_cages(&reopened);
    }
    assert_cages(end);

    run_tick(&mut root, &[command(&format!("kill {uuid}"))]);
    run_tick(&mut root, &[]);
    let end = &root.other_dimensions[&Dimension::End];
    assert!(end.entities.slot_of_uuid(uuid).is_none());
    assert_eq!(end.end_fight.crystals.len(), 9);
    assert!(
        end.end_fight
            .crystals
            .iter()
            .all(|c| c.pillar != Some(index))
    );
}

fn assert_cages(end: &TickState) {
    for [cx, cy, cz] in [[-34, 79, 24], [-13, 82, 39]] {
        for [dx, dy, dz] in [[-2, 2, 0], [2, 1, 0], [0, 0, 2], [0, 2, -2], [0, 3, 0]] {
            let block = end.world.block_at(cx + dx, cy + dy, cz + dz).unwrap();
            let state = end
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(block))
                .unwrap();
            assert_eq!(state.block.id.path(), "iron_bars", "cage at {cx},{cy},{cz}");
        }
    }
}

fn restore_import(s: &mut TickState) {
    s.end_fight = from_nbt(&mc_nbt::Tag::Compound(vec![(
        "data".into(),
        mc_nbt::Tag::Compound(Vec::new()),
    )]))
    .unwrap();
    restore(s).unwrap();
}

#[test]
fn first_scan_replaces_a_removed_import_without_losing_the_other_cap() {
    let mut s = state();
    let kind = type_id(&s, "minecraft:end_crystal");
    let [removed, kept] = [0, 1].map(|index| s.spawn_mob(kind, pillars::position(&s, index), 1.0));
    restore_import(&mut s);
    assert!(s.end_fight.crystals.iter().any(|c| c.pillar == Some(0)));
    let kept_uuid = s.entities.row(s.entities.slot_of(kept).unwrap()).uuid;
    let slot = s.entities.slot_of(removed).unwrap();
    let old_uuid = s.entities.row(slot).uuid;
    s.remove_entity(slot);
    join(&mut s);
    assert_eq!(s.end_fight.crystals.len(), 10);
    let occupant = |index| {
        s.end_fight
            .crystals
            .iter()
            .find(|c| c.pillar == Some(index))
            .unwrap()
    };
    assert_ne!(occupant(0).uuid, old_uuid);
    assert_eq!(occupant(0).position, pillars::position(&s, 0));
    assert_eq!(occupant(1).uuid, kept_uuid);
    assert_eq!(s.entities.slot_of_uuid(kept_uuid), s.entities.slot_of(kept));
}
#[test]
fn imported_crystal_is_recognized_and_not_duplicated_on_first_scan() {
    let mut s = state();
    let pos = [42.5, 101.0, 0.5];
    let id = s.spawn_mob(type_id(&s, "minecraft:end_crystal"), pos, 1.0);
    let uuid = s.entities.row(s.entities.slot_of(id).unwrap()).uuid;
    restore_import(&mut s);
    assert_eq!(s.end_fight.crystals[0].pillar, Some(0));
    join(&mut s);
    assert_eq!(s.end_fight.crystals.len(), 10);
    let spike = s
        .end_fight
        .crystals
        .iter()
        .find(|c| c.uuid == uuid)
        .unwrap();
    assert_eq!(spike.position, pos);
    assert_eq!(s.entities.slot_of_uuid(uuid), s.entities.slot_of(id));
}

#[test]
fn first_scan_preserves_an_imported_guarded_cap_and_custom_shaft() {
    let mut s = state();
    let stone = state_id(&s, "minecraft:stone", &[]);
    s.world.set_block(-34, 77, 24, stone);
    s.world.set_block(-32, 80, 24, stone);
    s.world.fold_overlay();
    let id = s.spawn_mob(
        type_id(&s, "minecraft:end_crystal"),
        [-33.5, 80.0, 24.5],
        1.0,
    );
    let uuid = s.entities.row(s.entities.slot_of(id).unwrap()).uuid;
    restore_import(&mut s);
    join(&mut s);
    assert_eq!(s.world.block_at(-34, 77, 24), Some(stone));
    assert_eq!(s.world.block_at(-32, 80, 24), Some(stone));
    assert_eq!(s.world.block_at(-34, 82, 24), Some(s.registry.states.air));
    assert_eq!(s.entities.row(s.entities.slot_of(id).unwrap()).uuid, uuid);
    assert_eq!(s.end_fight.crystals.len(), 10);
}
#[test]
fn generated_footprints_survive_initialization_and_crystal_replacement() {
    for seed in [42, 1234, -887_657_133_023] {
        let mut s = arena(seed, None);
        let bedrock = state_id(&s, "minecraft:bedrock", &[]);
        let stone = state_id(&s, "minecraft:end_stone", &[]);
        let obsidian = state_id(&s, "minecraft:obsidian", &[]);
        let air = s.registry.states.air;
        let check = |s: &TickState, spike: spikes::Spike| {
            assert_eq!(
                s.world.block_at(spike.x, spike.cap_y, spike.z),
                Some(bedrock)
            );
            for (x, z) in spike.columns() {
                assert_eq!(s.world.block_at(x, 0, z), Some(air));
                for y in spikes::FOOTING_Y - 8..spikes::FOOTING_Y {
                    assert_eq!(s.world.block_at(x, y, z), Some(stone));
                }
                for y in spikes::FOOTING_Y..spike.cap_y {
                    assert_eq!(s.world.block_at(x, y, z), Some(obsidian));
                }
            }
        };
        let ring = spikes::ring(seed);
        for spike in ring {
            check(&s, spike);
        }
        join(&mut s);
        assert_eq!(s.end_fight.exit_portal, [0, 64, 0]);
        assert_eq!(s.world.block_at(4, 63, 0), Some(stone));
        assert_eq!(s.world.block_at(4, 64, 0), Some(air));
        assert_eq!(s.world.block_at(0, 67, 0), Some(bedrock));
        for (i, spike) in ring.into_iter().enumerate() {
            check(&s, spike);
            let retained = s
                .end_fight
                .crystals
                .iter()
                .find(|c| c.pillar == Some(i as u8))
                .unwrap();
            assert_eq!(retained.position, spike.crystal());
            let original = retained.uuid;
            s.world.set_block(spike.x, spikes::FOOTING_Y, spike.z, air);
            let mut changes = ChangeSet::default();
            pillars::rebuild(&mut s, &mut changes, i as u8);
            s.world.fold_overlay();
            check(&s, spike);
            assert!(s.entities.slot_of_uuid(original).is_none());
            let [id] = changes.entities_spawned[..] else {
                panic!("expected one replacement crystal");
            };
            assert_eq!(
                s.entities.pos(s.entities.slot_of(id).unwrap()),
                spike.crystal()
            );
            assert_eq!(s.end_fight.crystals.len(), 10);
        }
    }
}

#[test]
fn platform_and_all_gateway_projections_have_natural_landings() {
    use mc_physics::mth;
    for seed in [42, 1234, -887_657_133_023] {
        let mut s = arena(seed, None);
        let stone = state_id(&s, "minecraft:end_stone", &[]);
        let gateway = state_id(&s, "minecraft:end_gateway", &[]);
        let obsidian = state_id(&s, "minecraft:obsidian", &[]);
        let air = s.registry.states.air;
        let center = ChunkPos { x: 0, z: 0 };
        let want = crate::world::chunks_in_radius(center, 7)
            .into_iter()
            .map(|p| (p, 0))
            .collect();
        s.world.ensure_blocking(&want);
        let mut writes = Vec::new();
        end_portals::platform(&mut s, &mut writes, &mut ChangeSet::default());
        s.world.fold_overlay();
        for x in 98..=102 {
            for z in -2..=2 {
                assert_eq!(s.world.block_at(x, 47, z), Some(stone));
                assert_eq!(s.world.block_at(x, 48, z), Some(obsidian));
                for y in 49..=51 {
                    assert_eq!(s.world.block_at(x, y, z), Some(air));
                }
            }
        }
        for i in 0..20 {
            let mut changes = ChangeSet::default();
            end_portals::create_gateway(&mut s, &mut changes, i);
            let inner = changes
                .blocks
                .iter()
                .find(|b| b.state == gateway)
                .unwrap()
                .position;
            assert!((35..70).any(|y| s.world.block_at(inner.x, y, inner.z) == Some(stone)));
            let angle = mth::atan2(f64::from(inner.z), f64::from(inner.x));
            let chunk = |v: f32| ((f64::from(v) * 1024.0).floor() as i32).div_euclid(16);
            let target = ChunkPos {
                x: chunk(mth::cos(angle)),
                z: chunk(mth::sin(angle)),
            };
            let want = crate::world::chunks_in_radius(target, 1)
                .into_iter()
                .map(|p| (p, 0))
                .collect();
            s.world.ensure_blocking(&want);
            let mut emergency = Vec::new();
            let landing = end_portals::outer_exit(&mut s, inner, &mut emergency);
            assert!(emergency.is_empty(), "seed {seed} gateway {i}");
            assert_eq!(
                s.world.block_at(landing.x, landing.y - 1, landing.z),
                Some(stone)
            );
            let image = end_portals::gateway(&s, inner).unwrap();
            let linked = end_portals::initialize_gateway(&mut s, inner, &mut changes, image);
            let pair = linked.exit.unwrap();
            assert_eq!(end_portals::gateway(&s, pair).unwrap().exit, Some(inner));
        }
    }
}
