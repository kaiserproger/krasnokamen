use super::*;

#[test]
fn particle_delivery_counts_only_viewers_inside_the_block_centre_radius() {
    use crate::boundary::{ChangeSet, PlayerChange};
    use crate::command_execution::CommandResult::{Failed, Success};
    use mc_domain::ConnectionId;

    let (mut state, player, _) = crate::hostile_tests::setup(0.0);
    let slot = state.entities.slot_of(player).unwrap();
    // Feet are farther from positive X/Y and closer to positive Z than
    // the block centre (-0.5, 63.5, -0.5). Negative X must floor, not truncate.
    state.entities.set_pos(slot, [-0.875, 63.0, -0.125]);
    let connection = ConnectionId(1);
    let context = Context::source(&state, connection, player, 4);
    for (mode, point, expected) in [
        ("normal", "31.25 63.5 -0.5", Success(1)),
        ("normal", "31.5 63.5 -0.5", Failed),
        ("normal", "31 63.5 -1", Failed),
        ("normal", "-0.5 95.25 -0.5", Success(1)),
        ("normal", "-0.5 63.5 31.625", Failed),
        ("force", "511.25 63.5 -0.5", Success(1)),
        ("force", "511.5 63.5 -0.5", Failed),
        ("force", "-0.5 63.5 511.625", Failed),
    ] {
        let command = format!("particle poof {point} 0 0 0 0 1 {mode} @s");
        let result = crate::command_context::native(
            &mut state,
            &command,
            context,
            &mut ChangeSet::default(),
            true,
        )
        .unwrap();
        assert_eq!(result, expected, "{command}");
        let delivered = state
            .outbox
            .remove(&connection)
            .unwrap_or_default()
            .into_iter()
            .filter(|change| matches!(change, PlayerChange::CommandParticle { .. }))
            .count();
        assert_eq!(delivered, usize::from(expected == Success(1)), "{command}");
    }
}

#[test]
fn geyser_commands_refuse_missing_options_before_emitting() {
    let (mut state, player, _) = crate::hostile_tests::setup(8.0);
    let context = Context::source(&state, crate::command_console::CONNECTION, player, 4);
    for name in ["geyser", "geyser_base", "geyser_poof", "geyser_plume"] {
        let command = format!("particle minecraft:{name} ~ ~1 ~ 0 0 0 0 1 force @a");
        assert_eq!(
            run(&mut state, context, &command),
            Err("Particle options are not supported".into()),
            "{name}"
        );
    }
}
