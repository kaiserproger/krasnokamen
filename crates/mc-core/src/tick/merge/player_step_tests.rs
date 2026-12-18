use super::*;
use mc_survival::DamageKind;

#[test]
fn contact_and_later_stronger_hit_count_one_victim_and_preserve_another_target() {
    let (mut state, player, pos) = crate::hostile_tests::setup(8.0);
    let victim = state.entities.slot_of(player).unwrap();
    let other = state.spawn_mob(state.registry.zombie_type_id, pos, 30.0);
    let other = state.entities.slot_of(other).unwrap();
    let mut intents = Vec::new();
    let roster = tick_players(&mut state, &mut ChangeSet::default(), &mut intents);
    let mut damage = mc_survival::VitalsTick::default();
    damage.damage.push((DamageKind::Cactus, 1.0));
    push_vitals_damage(&mut state, player, damage, &mut intents);
    let step = PlayerStep::capture(&state, roster, &mut intents, HashSet::default());
    for (slot, amount) in [(victim, 4.0), (other, 2.0)] {
        state.merge_damage.push((
            slot,
            DamagePiece {
                amount,
                kind: DamageKind::Generic,
                source: None,
                physical: None,
                custom_armor: false,
            },
        ));
    }
    let mut counts = HashMap::default();
    let (_, events, _, _) = state.commit_merge_effects_observed(
        step,
        Some(&mut |_, slot, observation| {
            assert_eq!(observation, DamageObservation::AcceptedVictim);
            *counts.entry(slot).or_insert(0) += 1;
        }),
    );
    let sources = events.iter().filter_map(|event| match event {
        EntityEvent::Damage {
            entity,
            source_type_id,
            ..
        } if *entity == player => Some(*source_type_id),
        _ => None,
    });
    assert!(sources.eq([mc_survival::damage_type_id("minecraft:cactus")]));
    assert_eq!(state.players[&player].vitals.health, 16.0);
    assert_eq!(state.entities.row(other).health, 28.0);
    assert_eq!(counts, HashMap::from_iter([(victim, 1), (other, 1)]));
}
