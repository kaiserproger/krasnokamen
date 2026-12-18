use std::path::Path;
use std::sync::{Arc, LazyLock};

use mc_world::ChunkPos;

use crate::command_rules::MobGrief;
use crate::registry::CoreRegistry;
use crate::tick::{TickState, run_tick};

fn arena() -> TickState {
    static REGISTRY: LazyLock<Arc<CoreRegistry>> = LazyLock::new(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
        let mut registry = CoreRegistry::load(None).expect("registry");
        registry.explosion = Some(
            mc_data::block_explosion::load_block_explosion_report(
                root.join("reports/block_explosion.json"),
            )
            .expect("vanilla explosion resistance"),
        );
        Arc::new(registry)
    });
    let world = crate::horde_bench::flat_world(&REGISTRY);
    let mut state = TickState::new(Arc::clone(&REGISTRY), world, 1, 512);
    state
        .tickets
        .insert("blast-test".into(), (ChunkPos { x: 0, z: 0 }, 1));
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    let desired = state.desired_chunks();
    state.world.ensure_blocking(&desired);
    state.refresh_active_chunks(state.tick);
    state
}

#[test]
fn same_tick_creeper_blasts_can_breach_successive_walls() {
    for count in [1, 2] {
        let mut state = arena();
        let planks = state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse("minecraft:oak_planks").unwrap())
            .unwrap()
            .default
            .0;
        for y in 64..=66 {
            for z in 4..=6 {
                state.world.set_block(6, y, z, planks);
            }
        }
        state.world.set_block(7, 65, 5, planks);
        state.world.fold_overlay();

        for source in 1..=count {
            super::apply(
                &mut state,
                Some(mc_domain::EntityId(source)),
                [5.5, 65.5, 5.5],
                3.0,
                Some(MobGrief::Creeper),
                None,
            );
        }
        let (output, _, _) = run_tick(&mut state, &[]);
        assert_eq!(output.changes.explosions.len(), count as usize);
        let air = state.registry.states.air;
        let outer = state.world.block_at(6, 65, 5);
        let inner = state.world.block_at(7, 65, 5);
        assert_eq!(outer, Some(air), "the first blast breaches the outer wall");
        assert_eq!(
            inner,
            Some(if count == 1 { planks } else { air }),
            "the inner wall must be exposed after, not during, the first blast"
        );
    }
}

#[test]
fn only_the_later_blast_reaches_through_the_breach() {
    let mut state = arena();
    let target = state.spawn_mob(state.registry.zombie_type_id, [7.5, 65.0, 5.5], 20.0);
    let slot = state.entities.slot_of(target).unwrap();
    let planks = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:oak_planks").unwrap())
        .unwrap()
        .default
        .0;
    for y in 65..=66 {
        state.world.set_block(6, y, 5, planks);
    }
    state.world.fold_overlay();
    let hit = |state: &mut TickState| {
        let start = state.merge_damage.len();
        super::apply(
            state,
            None,
            [5.5, 65.5, 5.5],
            3.0,
            Some(MobGrief::Creeper),
            None,
        );
        state.merge_damage[start..]
            .iter()
            .find(|(victim, _)| *victim == slot)
            .unwrap()
            .1
            .amount
    };
    let shielded = hit(&mut state);
    let exposed = hit(&mut state);
    assert_eq!(shielded, 1.0, "the first blast still sees cover");
    assert!(
        exposed > 10.0,
        "the second blast still sees the removed wall: {exposed}"
    );
}
