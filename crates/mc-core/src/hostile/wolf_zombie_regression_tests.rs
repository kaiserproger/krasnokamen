use super::{dog, health, hold, offset, run_tick, scene, slot, spawn, use_entity};
use crate::boundary::EntityEvent;
use crate::registry::CoreRegistry;
use crate::tick::TickState;
use mc_data::{Identifier, ItemStack};
use mc_domain::EntityId;
use mc_survival::Difficulty::{self, Easy, Hard, Normal};
use std::sync::{Arc, LazyLock};

fn arena(difficulty: Difficulty) -> (TickState, EntityId, [f64; 3]) {
    static REGISTRY: LazyLock<Arc<CoreRegistry>> = LazyLock::new(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
        let registry = CoreRegistry::load(Some(&root)).expect("vanilla registry");
        assert!(registry.explosion.is_some(), "vanilla blast resistances");
        Arc::new(registry)
    });
    let (mut state, player, pos) = scene();
    state.registry = Arc::clone(&REGISTRY);
    state.difficulty = difficulty;
    (state, player, pos)
}

fn place(state: &mut TickState, entity: EntityId, pos: [f64; 3]) {
    let at = slot(state, entity);
    state.entities.set_pos(at, pos);
    state.entities.set_ground(at, true);
}

fn pet(
    state: &mut TickState,
    owner: EntityId,
    pos: [f64; 3],
    stand: bool,
    armor: bool,
) -> EntityId {
    let wolf = dog(state, owner, pos, stand);
    let at = slot(state, wolf);
    let row = state.entities.row(at);
    assert!(!row.appearance.baby);
    assert_eq!(
        crate::entity_loot::max_health(state, state.entities.body(at), row),
        40.0
    );
    assert_eq!(row.health, 40.0);
    if armor {
        hold(state, owner, "wolf_armor", 1);
        run_tick(state, &[use_entity(wolf)]);
        assert_eq!(wolf_condition(state, wolf), (40.0, Some(0)));
    }
    wolf
}

fn wolf_condition(state: &TickState, wolf: EntityId) -> (f32, Option<i32>) {
    state.entities.slot_of(wolf).map_or((0.0, None), |at| {
        let row = state.entities.row(at);
        let wear = row
            .loot
            .body_armor
            .as_ref()
            .map(|armor| armor.damage.unwrap_or(0));
        (row.health.max(0.0), wear)
    })
}

fn zombie(state: &mut TickState, pos: [f64; 3], sword: bool) -> EntityId {
    let zombie = spawn(state, "zombie", pos);
    let at = slot(state, zombie);
    let hand = sword.then(|| {
        let item = Identifier::parse("minecraft:iron_sword").unwrap();
        ItemStack::new(state.registry.items.id_of(&item).expect("iron sword"), 1)
    });
    let row = state.entities.row_mut(at);
    assert!(!row.appearance.baby);
    // Pin ordinary spawn equipment, not targeting, damage or timing.
    Arc::make_mut(&mut row.appearance).equipment = [hand, None, None, None, None, None];
    crate::entity_loot::restore(state, at);
    zombie
}

#[derive(Debug, PartialEq)]
struct Hit {
    tick: u32,
    hp: f32,
    wear: Option<i32>,
    cooldown_before: u32,
}

fn owner_defense(
    state: &mut TickState,
    owner: EntityId,
    wolf: EntityId,
    center: [f64; 3],
    sword: bool,
) -> [Hit; 2] {
    let zombie = zombie(state, offset(center, 1.0), sword);
    let melee = mc_survival::damage_type_id("minecraft:mob_attack");
    let mut owner_hit = None;
    let mut bite = None;
    let mut first = None::<Hit>;
    let mut previous = wolf_condition(state, wolf);
    for tick in 1..=100 {
        let at = slot(state, zombie);
        let cooldown_before = state.entities.body(at).attack_cooldown;
        if first.is_some() && cooldown_before == 1 {
            let in_reach =
                crate::hostile::mob_melee_in_range(&state.registry, &state.entities, at, wolf);
            println!("READY tick={tick} zombie={zombie:?} wolf={wolf:?} in_reach={in_reach}");
        }
        let (out, _, _) = run_tick(state, &[]);
        let current = wolf_condition(state, wolf);
        let mut contact = false;
        for &event in &out.changes.entity_events {
            let EntityEvent::Damage {
                entity,
                direct,
                cause,
                source_type_id,
                ..
            } = event
            else {
                continue;
            };
            if entity == owner && cause == Some(zombie) {
                owner_hit.get_or_insert(tick);
            } else if entity == zombie && cause == Some(wolf) {
                bite.get_or_insert(tick);
            } else if entity == wolf {
                assert_eq!(
                    (source_type_id, cause, direct),
                    (melee, Some(zombie), Some(zombie)),
                );
                assert!(!contact, "one accepted contact in a tick");
                contact = true;
            }
        }
        assert_eq!(
            contact,
            current != previous,
            "tick {tick}: HP or armor changed without an attributed contact"
        );
        if !contact {
            continue;
        }
        assert!(
            owner_hit
                .zip(bite)
                .is_some_and(|(attack, bite)| attack < bite && bite < tick),
            "the owner is attacked first, then the wolf bites, then the zombie retaliates: {owner_hit:?}, {bite:?}, {tick}",
        );
        assert_eq!(
            out.changes
                .entity_events
                .contains(&EntityEvent::Death { entity: wolf }),
            current.0 == 0.0,
        );
        let hit = Hit {
            tick,
            hp: current.0,
            wear: current.1,
            cooldown_before,
        };
        previous = current;
        if let Some(first) = first {
            println!(
                "DUEL owner={owner:?} wolf={wolf:?} zombie={zombie:?} sword={sword} owner_hit={owner_hit:?} first_bite={bite:?} contacts={first:?}, {hit:?}"
            );
            assert!(
                hit.tick - first.tick >= 20,
                "zombie attacked again before its melee cooldown expired"
            );
            return [first, hit];
        }
        first = Some(hit);
    }
    panic!(
        "expected two attributed contacts; first={first:?}, owner_hit={owner_hit:?}, bite={bite:?}"
    );
}

#[test]
fn zombie_contacts_tamed_wolf_health_and_armor() {
    // Java 26.3: 3 HP bare, 8 HP with iron sword. Difficulty scaling of
    // mob_attack affects players, not wolves; armor spends ceil(raw damage).
    let cases = [
        (Easy, 40.0, false, false, [37.0, 34.0], [None, None]),
        (Normal, 40.0, false, false, [37.0, 34.0], [None, None]),
        (Hard, 40.0, false, false, [37.0, 34.0], [None, None]),
        (Normal, 22.0, false, false, [19.0, 16.0], [None, None]),
        (Normal, 8.0, false, false, [5.0, 2.0], [None, None]),
        (Normal, 6.0, false, false, [3.0, 0.0], [None, None]),
        (Normal, 40.0, true, false, [40.0, 40.0], [Some(3), Some(6)]),
        (Normal, 40.0, false, true, [32.0, 24.0], [None, None]),
        (Normal, 16.0, false, true, [8.0, 0.0], [None, None]),
        (Hard, 16.0, true, true, [16.0, 16.0], [Some(8), Some(16)]),
    ];
    let observed = cases.map(|(difficulty, start, armor, sword, _, _)| {
        let (mut state, owner, pos) = arena(difficulty);
        let wolf = pet(&mut state, owner, offset(pos, -1.0), true, armor);
        if start < 40.0 {
            // Fixture represents a prior injury, not either of the observed hits.
            let at = slot(&state, wolf);
            let row = state.entities.row_mut(at);
            row.health = start;
            Arc::make_mut(&mut row.appearance).health = start;
        }
        println!("WOLF {difficulty:?} starting_hp={start} armor={armor} sword={sword}");
        owner_defense(&mut state, owner, wolf, pos, sword)
    });
    for ((difficulty, start, armor, sword, hp, wear), hits) in cases.into_iter().zip(observed) {
        let [first, second] = hits;
        assert_eq!(
            ([first.hp, second.hp], [first.wear, second.wear]),
            (hp, wear),
            "{difficulty:?} starting_hp={start} armor={armor} sword={sword}",
        );
    }
}

#[test]
fn creeper_blast_then_two_zombie_contacts_leaves_fresh_tamed_wolf_alive() {
    // Java 26.3 ExplosionDamageCalculator at P=3, d=2.1, full exposure:
    // 1 + 21 * ((1 - 2.1/6)^2 + (1 - 2.1/6)) = 23.5225 HP.
    let blast_types =
        ["minecraft:explosion", "minecraft:player_explosion"].map(mc_survival::damage_type_id);
    let cases = [(Hard, true), (Hard, false), (Normal, true), (Easy, true)];
    let observed = cases.map(|(difficulty, grief)| {
        let (mut state, owner, pos) = arena(difficulty);
        state.mob_griefing.creeper_block_damage = grief;
        let wolf = pet(&mut state, owner, offset(pos, 1.0), false, false);
        let wolf_pos = offset(pos, 2.1);
        place(&mut state, wolf, wolf_pos);
        place(&mut state, owner, offset(pos, -2.5));
        let creeper = spawn(&mut state, "creeper", pos);
        let mut blast = None;
        for tick in 1..=30 {
            if tick == 20 {
                place(&mut state, owner, offset(pos, -5.8));
            }
            let (out, _, _) = run_tick(&mut state, &[]);
            if let [explosion] = out.changes.explosions.as_slice() {
                assert_eq!((tick, explosion.center, explosion.radius), (30, pos, 3.0));
                assert_eq!(state.entities.pos(slot(&state, wolf)), wolf_pos);
                assert_eq!(explosion.blocks > 0, grief);
                assert!(
                    out.changes.entity_events.iter().any(|event| matches!(event,
                        EntityEvent::Damage { entity, source_type_id, direct, cause, .. }
                            if (*entity, *direct, *cause) == (wolf, Some(creeper), Some(creeper))
                                && blast_types.contains(source_type_id))),
                    "creeper {creeper:?} must be the attributed source for wolf {wolf:?}: {:?}",
                    out.changes.entity_events,
                );
                blast = Some((health(&state, wolf), health(&state, owner)));
            } else {
                assert!(out.changes.explosions.is_empty());
                assert_eq!(health(&state, wolf), 40.0);
            }
        }
        let (after, owner_hp) = blast.expect("natural creeper detonation");
        println!("COMBO {difficulty:?} grief={grief} wolf={wolf:?} creeper={creeper:?} hp=40->{after} owner_hp={owner_hp}");
        assert!(owner_hp > 0.0);
        // Leave hurt immunity behind without rewriting wolf HP, target or timers.
        for _ in 0..12 {
            run_tick(&mut state, &[]);
        }
        let duel = [pos[0] - 6.0, pos[1], pos[2] + 6.0];
        place(&mut state, owner, duel);
        place(&mut state, wolf, offset(duel, -1.0));
        assert_eq!(health(&state, wolf), after);
        assert!(!state.entities.row(slot(&state, wolf)).entity_life.sitting);
        let [first, second] = owner_defense(&mut state, owner, wolf, duel, false);
        ([after, first.hp, second.hp], second.tick - first.tick)
    });
    for ((difficulty, grief), (trace, interval)) in cases.into_iter().zip(observed) {
        let expected = [16.4775, 13.4775, 10.4775];
        assert!(
            trace
                .into_iter()
                .zip(expected)
                .all(|(hp, vanilla)| (hp - vanilla).abs() < 0.001),
            "{difficulty:?} grief={grief}: HP after blast and two zombie contacts {trace:?}, expected {expected:?}",
        );
        assert_eq!(
            interval, 20,
            "{difficulty:?} grief={grief}: sustained contact after blast"
        );
    }
}
