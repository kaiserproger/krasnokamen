use super::*;

#[test]
fn parrot_imitates_cave_spider_from_its_position_but_not_cows() {
    let (mut state, player, pos) = fixture();
    let parrot = spawn(&mut state, "parrot", [pos[0] + 2.0, pos[1], pos[2]]);
    let cow = spawn(&mut state, "cow", [pos[0] + 3.0, pos[1], pos[2]]);
    let cow_slot = slot(&state, cow);
    state.entities.row_mut(cow_slot).controls.no_ai = true;
    let connection = state.players[&player].connection;
    let listen = |state: &mut TickState| {
        let (_, changes, _) = run_tick(state, &[]);
        let mut imitation = None;
        for change in changes
            .iter()
            .filter(|(id, _)| *id == connection)
            .flat_map(|(_, changes)| changes)
        {
            if let PlayerChange::CommandSound {
                sound,
                source,
                position,
                volume,
                pitch,
                ..
            } = change
                && sound
                    .as_str()
                    .starts_with("minecraft:entity.parrot.imitate.")
            {
                assert!(
                    imitation.is_none(),
                    "duplicate imitation for the same listener"
                );
                imitation = Some((sound.clone(), *source, *position, *volume, *pitch));
            }
        }
        imitation
    };
    for _ in 0..200 {
        assert!(listen(&mut state).is_none(), "parrot imitated a cow");
    }
    let spider = spawn(&mut state, "cave_spider", [pos[0] + 4.0, pos[1], pos[2]]);
    let spider_slot = slot(&state, spider);
    state.entities.row_mut(spider_slot).controls.no_ai = true;
    for _ in 0..4000 {
        let expected = state
            .entities
            .pos(slot(&state, parrot))
            .map(|v| (v * 8.0) as i32);
        if let Some((sound, source, position, volume, pitch)) = listen(&mut state) {
            assert_eq!(sound.as_str(), "minecraft:entity.parrot.imitate.spider");
            assert_eq!(position, expected);
            assert_eq!(source, 6);
            assert_eq!(volume, 0.7);
            assert!((0.8..=1.2).contains(&pitch));
            return;
        }
    }
    panic!("nearby cave spider was not imitated");
}
