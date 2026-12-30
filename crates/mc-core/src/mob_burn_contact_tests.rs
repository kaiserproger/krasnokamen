use super::{DamageKind, EntityId, TickState, flat_player_fixture, run_tick, sample};
use crate::effects::{ActiveEffect, EffectId};
use crate::entities::EntitySlot;
use std::sync::Arc;

fn cow(state: &mut TickState, pos: [f64; 3]) -> (EntityId, EntitySlot) {
    let id = state.spawn_mob(
        state.registry.cow_type_id,
        [pos[0] + 2.0, pos[1], pos[2]],
        10.0,
    );
    (id, state.entities.slot_of(id).unwrap())
}

#[test]
fn quiet_contact_repairs_mismatched_fire_metadata_before_and_after_refresh() {
    let (mut state, _, pos) = flat_player_fixture();
    let (id, slot) = cow(&mut state, pos);
    state.tick = 40;
    for ticks in [0, 4] {
        for bit in [0, 1] {
            for late in [false, true] {
                let (body, row) = state.entities.parts_mut(slot);
                body.burn_ticks = ticks;
                Arc::make_mut(&mut row.appearance).shared_flags = 0x40 | (bit ^ u8::from(late));
                state.entities.prepare_motion_hints(&state.registry);
                if late {
                    Arc::make_mut(&mut state.entities.row_mut(slot).appearance).shared_flags ^= 1;
                }
                state.appearance_changed.clear();
                assert_eq!(sample(&mut state, id, DamageKind::OnFire), ticks > 0);
                assert_eq!(
                    state.entities.body(slot).burn_ticks,
                    ticks.saturating_sub(1)
                );
                let burning = u8::from(ticks > 0);
                assert_eq!(
                    state.entities.row(slot).appearance.shared_flags,
                    0x40 | burning
                );
                assert_eq!(state.appearance_changed.contains(&id), bit != burning);
            }
        }
    }
}

#[test]
fn effect_tick_and_late_cold_edits_cannot_hide_a_stale_flame() {
    let (mut state, _, pos) = flat_player_fixture();
    let (id, slot) = cow(&mut state, pos);
    state
        .entities
        .row_mut(slot)
        .active_effects
        .add(ActiveEffect::new(EffectId::Speed, 12, 0));
    crate::effects::run(&mut state, &mut Vec::new());
    assert!(state.entities.motion_dirty(slot));
    for edit in 0..3 {
        if edit != 0 {
            state.entities.prepare_motion_hints(&state.registry);
        }
        let row = match edit {
            0 => state.entities.parts_mut(slot).1,
            1 => state.entities.row_mut_projected(slot),
            _ => state.entities.row_mut_unmarked(slot),
        };
        Arc::make_mut(&mut row.appearance).shared_flags |= 1;
        state.appearance_changed.clear();
        assert!(!sample(&mut state, id, DamageKind::OnFire));
        assert_eq!(state.entities.row(slot).appearance.shared_flags & 1, 0);
        assert!(state.appearance_changed.contains(&id));
    }
}

#[test]
fn quiet_flame_follows_the_body_across_compaction_and_transfer() {
    let (mut state, _, pos) = flat_player_fixture();
    let (first, head) = cow(&mut state, pos);
    assert!(!sample(&mut state, first, DamageKind::OnFire));
    let (id, tail) = cow(&mut state, pos);
    Arc::make_mut(&mut state.entities.row_mut(tail).appearance).shared_flags |= 1;
    state.entities.prepare_motion_hints(&state.registry);
    state.remove_entity(head);
    assert_eq!(state.entities.slot_of(id), Some(head));
    assert!(!sample(&mut state, id, DamageKind::OnFire));
    assert_eq!(state.entities.row(head).appearance.shared_flags & 1, 0);

    let (mut destination, _, at) = flat_player_fixture();
    Arc::make_mut(&mut state.entities.row_mut(head).appearance).shared_flags |= 1;
    let target = state.entities.transfer_to(
        head,
        &mut destination.entities,
        [at[0] + 2.0, at[1], at[2]],
        [0.0; 2],
    );
    destination
        .entities
        .prepare_motion_hints(&destination.registry);
    assert_eq!(destination.entities.body(target).id, id);
    assert_eq!(
        destination.entities.row(target).appearance.shared_flags & 1,
        1
    );
    assert!(!sample(&mut destination, id, DamageKind::OnFire));
    assert_eq!(
        destination.entities.row(target).appearance.shared_flags & 1,
        0
    );
}

#[test]
fn mob_flame_replays_from_disk_and_expires_on_the_remaining_tick() {
    use crate::journal::{self, JournalWriter};
    let (mut state, _, pos) = flat_player_fixture();
    let (id, _) = cow(&mut state, pos);
    state.hostile.spawned.push(id);
    crate::contact_hazards::ignite(&mut state, id, 2);
    let (out, _, _) = run_tick(&mut state, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    writer.append(1, out.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        journal::read_complete_batches_after_test(&dir.path().join("journal"), 0).unwrap();
    let replay = journal::replay_batches(Default::default(), &batches);
    let (mut restored, _, _) = flat_player_fixture();
    crate::core::restore_entity(&mut restored, id.0, &replay.entities[&id.0]).unwrap();
    restored.entities.prepare_motion_hints(&restored.registry);
    let slot = restored.entities.slot_of(id).unwrap();
    assert_eq!(restored.entities.body(slot).burn_ticks, 1);
    assert_eq!(restored.entities.row(slot).appearance.shared_flags & 1, 1);
    assert!(!sample(&mut restored, id, DamageKind::OnFire));
    assert_eq!(restored.entities.body(slot).burn_ticks, 0);
    assert_eq!(restored.entities.row(slot).appearance.shared_flags & 1, 0);
}
