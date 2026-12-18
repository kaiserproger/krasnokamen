use super::*;
use crate::bees::tests::item;
use crate::boundary::EntityEvent;
use crate::mounts::tests::{slot, spawn};
use mc_survival::Difficulty::{self, Easy, Hard, Normal};
use std::sync::LazyLock;

fn arena(difficulty: Difficulty) -> (TickState, EntityId, [f64; 3]) {
    static REGISTRY: LazyLock<Arc<CoreRegistry>> =
        LazyLock::new(|| Arc::new(crate::tick_tests::full_registry()));
    let world = crate::horde_bench::flat_world(&REGISTRY);
    let state = TickState::new(Arc::clone(&REGISTRY), world, 2, 512);
    let (mut state, player, pos) = setup_in(state, 0.0);
    state.day_time = 18_000;
    state.difficulty = difficulty;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.players.get_mut(&player).unwrap().vitals.food = 17;
    (state, player, pos)
}

fn attacker(state: &mut TickState, species: &str, pos: [f64; 3], weapon: Option<&str>) -> EntityId {
    let id = spawn(state, species, pos);
    let at = slot(state, id);
    let hand = weapon.map(|name| item(state, name, 1));
    Arc::make_mut(&mut state.entities.row_mut(at).appearance).equipment =
        [hand, None, None, None, None, None];
    crate::entity_loot::restore(state, at);
    id
}

fn tick_loss(state: &mut TickState, player: EntityId, mob: EntityId) -> f32 {
    let before = health(state, player);
    let (out, _, _) = run_tick(state, &[]);
    let loss = before - health(state, player);
    let hit = out.changes.entity_events.iter().any(|event| {
        matches!(event, EntityEvent::Damage { entity, cause: Some(id), .. }
            if *entity == player && *id == mob)
    });
    assert_eq!(hit, loss > 0.0, "damage broadcast and player HP disagree");
    loss
}

#[test]
fn first_swing_needs_overlapping_boxes_not_a_radius() {
    // 26.3 Mob.getAttackBoundingBox grows X/Z only. For two 0.6-wide
    // bodies each horizontal axis cuts off at sqrt(2.04f) = 1.42828567…
    for ([dx, dy, dz], loss) in [
        ([1.25, 0.0, 0.0], 3.0),
        ([1.42828, 0.0, 0.0], 3.0),
        ([1.42829, 0.0, 0.0], 0.0),
        ([1.5, 0.0, 0.0], 0.0),
        ([2.0, 0.0, 0.0], 0.0),
        ([2.19, 0.0, 0.0], 0.0),
        ([2.3, 0.0, 0.0], 0.0),
        ([1.42, 0.0, -1.42], 3.0),
        ([0.8, 1.79, 0.0], 3.0),
        ([0.8, 1.81, 0.0], 0.0),
    ] {
        let (mut state, player, [x, y, z]) = arena(Normal);
        let mob = attacker(&mut state, "zombie", [x + dx, y + dy, z + dz], None);
        assert_eq!(tick_loss(&mut state, player, mob), loss, "{dx} {dy} {dz}");
    }
}

#[test]
fn family_closes_the_gap_before_damaging_the_player() {
    for species in ["zombie", "husk", "drowned", "zombie_villager"] {
        let (mut state, player, [x, y, z]) = arena(Normal);
        let mob = attacker(&mut state, species, [x + 2.19, y, z], None);
        let mut hits = Vec::new();
        for tick in 1..=32 {
            let gap = state.entities.pos(slot(&state, mob))[0] - x;
            let loss = tick_loss(&mut state, player, mob);
            if loss > 0.0 {
                assert!(gap < 1.42829, "{species} reached across {gap}");
                hits.push((tick, loss));
            }
        }
        assert_eq!(hits.len(), 2, "{species}: {hits:?}");
        assert_eq!(hits[1].0 - hits[0].0, 20, "{species}: {hits:?}");
        assert_eq!(health(&state, player), 14.0, "{species}");
    }
}

#[test]
fn continuous_contact_repeats_on_tick_twenty_after_the_first_hit() {
    for (species, difficulty, weapon, damage) in [
        ("skeleton", Normal, None, 2.0),
        ("spider", Normal, None, 2.0),
        ("zombie", Easy, None, 2.5),
        ("zombie", Normal, None, 3.0),
        ("zombie", Hard, None, 4.5),
        ("zombie", Normal, Some("minecraft:iron_sword"), 8.0),
    ] {
        let (mut state, player, [x, y, z]) = arena(difficulty);
        let mob = attacker(&mut state, species, [x + 1.0, y, z], weapon);
        let hits: Vec<_> = (1..=22)
            .map(|tick| (tick, tick_loss(&mut state, player, mob)))
            .filter(|&(_, loss)| loss > 0.0)
            .collect();
        assert_eq!(
            hits,
            [(1, damage), (21, damage)],
            "{species} {difficulty:?} {weapon:?}"
        );
    }
}

#[test]
fn held_spear_applies_both_limits_and_its_damage_modifier() {
    // 26.3 iron spear: a 1.0..2.25 gap between boxes, +2 damage.
    for (dx, loss) in [(1.59, 0.0), (1.61, 5.0), (2.84, 5.0), (2.86, 0.0)] {
        let (mut state, player, [x, y, z]) = arena(Normal);
        let mob = attacker(
            &mut state,
            "zombie",
            [x + dx, y, z],
            Some("minecraft:iron_spear"),
        );
        assert_eq!(tick_loss(&mut state, player, mob), loss, "gap at {dx}");
    }
}

#[test]
fn shield_wears_only_when_the_zombie_closes_into_reach() {
    let (mut state, player, [x, y, z]) = arena(Normal);
    let shield = item(&state, "minecraft:shield", 1);
    state.players.get_mut(&player).unwrap().inventory.slots[0] = shield;
    run_tick(
        &mut state,
        &[PlayerInput::UseItem {
            connection: ConnectionId(1),
            hand: Hand::Main,
            yaw: 0.0,
            pitch: 0.0,
            sequence: 1,
        }],
    );
    for _ in 0..4 {
        run_tick(&mut state, &[]);
    }
    attacker(&mut state, "zombie", [x, y, z + 1.5], None);
    for wear in [None, Some(4)] {
        let (out, _, _) = run_tick(&mut state, &[]);
        assert_eq!(health(&state, player), 20.0);
        assert_eq!(state.players[&player].inventory.slots[0].damage, wear);
        assert_eq!(
            out.changes
                .entity_events
                .contains(&EntityEvent::ShieldBlock {
                    entity: player,
                    disabled: false,
                }),
            wear.is_some()
        );
    }
}
