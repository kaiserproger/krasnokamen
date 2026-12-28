use super::*;

// Inspect the join itself: a serial slot must still have its pre-motion pose,
// even if the final effect happens to restore a plausible-looking position.
#[test]
fn interleaved_and_all_woken_ranges_keep_dependent_preimages() {
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    for all_woken in [false, true] {
        let mut state = TickState::new(
            Arc::clone(&registry),
            crate::horde_bench::flat_world(&registry),
            0,
            512,
        );
        let mut slots = Vec::new();
        for i in 0..1030 {
            let kind = match i {
                63 => "minecraft:horse",
                64 => "minecraft:skeleton",
                68 | 69 => "minecraft:spider",
                _ => "minecraft:cow",
            };
            let id = state.spawn_mob(registry.entity_type_id(kind).unwrap(), [3., 64., 1.], 10.);
            let slot = state.entities.slot_of(id).unwrap();
            state.entities.set_ground(slot, true);
            slots.push(slot);
        }
        let horse = state.entities.body(slots[63]).id;
        let rider = state.entities.row(slots[64]).uuid;
        state.entities.set_riders(slots[63], vec![rider]);
        state.entities.row_mut(slots[64]).entity_life.mount.vehicle = Some(horse);
        state.entities.row_mut(slots[64]).controls.fall_distance = 12.;
        let chest = registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:iron_chestplate").unwrap())
            .unwrap();
        Arc::make_mut(&mut state.entities.row_mut(slots[66]).appearance).equipment[4] =
            Some(mc_data::ItemStack::new(chest, 1));
        state.entities.prepare_motion_hints(&registry);
        state.entities.take_touched();
        let old = state.entities.views();
        let view = PrepView::of(&state);
        let mut regular = Vec::new();
        let mut woken = Vec::new();
        for &slot in &slots {
            let row = read_row(
                &view,
                slot,
                state.entities.motion_flags(slot),
                1,
                &RarePrep::default(),
            )
            .0;
            if all_woken || slot.0 % 2 == 1 {
                woken.push(row);
            } else {
                regular.push(row);
            }
        }
        let writes: Vec<_> = regular
            .iter()
            .chain(&woken)
            .map(|r| {
                let k = r.slot.0;
                if k == 511 {
                    return None;
                }
                let write = MoveWrite {
                    slot: r.slot,
                    pos: [5., 64., 1.],
                    vel: [2., 0., 0.],
                    rotation: [80., -5., 40.],
                    ground: true,
                    air_supply: if k == 65 {
                        r.air_supply - 1
                    } else {
                        r.air_supply
                    },
                    wall_climbing: k == 67,
                    snapped: k == 70,
                    horizontal_impulse: [0.1, 0.],
                    spider_leap: match k {
                        68 => Some(true),
                        69 => Some(false),
                        _ => None,
                    },
                    land_step: match k {
                        71 => Some(land_route::Step::Pursue(2)),
                        72 => Some(land_route::Step::Pursue(0)),
                        _ => None,
                    },
                    chase_target: None,
                };
                Some((write, Vec::new()))
            })
            .collect();
        let batch = Batch {
            writes: &writes,
            registry: &registry,
            tick: 1,
            audio: false,
            physical: true,
        };
        let mut parts = [RangeEffects::default(), RangeEffects::default()];
        let rows = Rows {
            regular: &regular,
            woken: &woken,
            first: 0,
            extra: regular.len(),
        };
        batch.run(rows, state.entities.motion_range(), &mut parts);
        let deferred: Vec<_> = parts
            .iter()
            .flat_map(|p| &p.deferred)
            .map(|d| writes[d.index].as_ref().unwrap().0.slot.0)
            .collect();
        assert_eq!(deferred, [64, 65, 66, 67, 68, 69, 70, 71]);
        for p in &mut parts {
            p.marks.publish(&mut state.entities, p.marks.cut());
        }
        assert!(state.entities.touched_ids().is_empty());
        let movers: Vec<_> = slots
            .iter()
            .copied()
            .filter(|s| !(64..=71).contains(&s.0) && s.0 != 511)
            .collect();
        assert_eq!(
            state
                .entities
                .pending_wire_changes()
                .map(|(_, s)| s)
                .collect::<Vec<_>>(),
            movers
        );
        let next = state.entities.views();
        for slot in slots {
            let id = state.entities.body(slot).id;
            assert_eq!(old.get(id).unwrap().position, [3., 64., 1.]);
            let expected = if (64..=71).contains(&slot.0) || slot.0 == 511 {
                3.
            } else {
                5.
            };
            assert_eq!(next.get(id).unwrap().position[0], expected, "slot={slot:?}");
            assert_eq!(state.entities.ambient_sound_time(slot), 0);
        }
    }
}
