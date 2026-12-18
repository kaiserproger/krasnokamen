//! Beds on a stone platform in open sky: sleeping, refusals, skipping the
//! night, leaving the bed and the respawn point.

use std::sync::Arc;

use crate::boundary::{BlockPos, PlayerChange, PlayerInput};
use crate::commands::{GameMode, Weather};
use crate::registry::CoreRegistry;
use crate::tick::{TickState, run_tick};
use crate::world::ChunkWorld;
use mc_data::entity_data_value::EntityDataValue;
use mc_domain::{ConnectionId, EntityId, Hand};

/// Platform height: far above the generated terrain.
const Y: i32 = 200;
const NIGHT: i64 = 13_000;
const DAY: i64 = 6_000;
const SLEEPING_POSE: u8 = 2;

fn test_state() -> TickState {
    let registry = Arc::new(CoreRegistry::load(None).expect("registry loads"));
    let terrain = mc_worldgen::TerrainGenerator::new(42, Arc::clone(&registry.blocks));
    let spawn = terrain.locate_safe_spawn().expect("test terrain spawn");
    let world_spawn = [spawn.block_x, spawn.surface_y + 1, spawn.block_z];
    let generator: Arc<dyn mc_world::ChunkGenerator> = Arc::new(terrain);
    let world = ChunkWorld::new(
        42,
        generator,
        &registry,
        mc_world::BlockStateId(registry.states.air),
        world_spawn,
        mc_world::OVERWORLD_GEOMETRY,
    );
    TickState::new(registry, world, 2, 512)
}

fn join(state: &mut TickState, connection: u64, uuid: uuid::Uuid) -> EntityId {
    let _ = run_tick(
        state,
        &[PlayerInput::Join {
            connection: ConnectionId(connection),
            uuid,
            name: format!("sleeper{connection}"),
            permission_level: 0,
        }],
    );
    let want = state.desired_chunks();
    state.world.ensure_blocking(&want);
    state
        .connections
        .entity_of(ConnectionId(connection))
        .expect("joined")
}

fn block(state: &TickState, name: &str, props: &[(&str, &str)]) -> u32 {
    let id = mc_data::Identifier::parse(name).expect("id");
    let default = state.registry.blocks.block(&id).expect("block").default;
    let mut full = state
        .registry
        .blocks
        .by_id(default)
        .expect("default")
        .properties
        .clone();
    for (key, value) in props {
        if let Some(entry) = full.iter_mut().find(|(name, _)| name == key) {
            entry.1 = (*value).to_owned();
        }
    }
    state
        .registry
        .blocks
        .by_name_and_props(&id, &full)
        .expect("state")
        .0
}

/// One player on a stone platform with a red bed: foot at `foot`, head east
/// of it.
struct Rig {
    state: TickState,
    player: EntityId,
    foot: BlockPos,
    head: BlockPos,
}

impl Rig {
    fn new() -> Self {
        let mut state = test_state();
        let player = join(&mut state, 1, uuid::Uuid::new_v4());
        let slot = state.entities.slot_of(player).expect("slot");
        let at = state.entities.pos(slot);
        let foot = BlockPos {
            x: at[0].floor() as i32,
            y: Y + 1,
            z: at[2].floor() as i32,
        };
        let head = BlockPos {
            x: foot.x + 1,
            ..foot
        };
        let stone = state.registry.states.stone;
        for dx in -6..=6 {
            for dz in -6..=6 {
                state.world.set_block(foot.x + dx, Y, foot.z + dz, stone);
            }
        }
        let bed = |part| {
            block(
                &state,
                "minecraft:red_bed",
                &[("facing", "east"), ("part", part)],
            )
        };
        let (foot_state, head_state) = (bed("foot"), bed("head"));
        state.world.set_block(foot.x, foot.y, foot.z, foot_state);
        state.world.set_block(head.x, head.y, head.z, head_state);
        state.world.fold_overlay();
        // On the platform, beside the bed at the vanilla 3-block reach edge,
        // so mobs near it stay in range of a player (mobs far from every
        // player despawn).
        state.entities.set_pos(
            slot,
            [
                f64::from(foot.x) + 0.5,
                f64::from(Y + 1),
                f64::from(foot.z) - 2.5,
            ],
        );
        Self {
            state,
            player,
            foot,
            head,
        }
    }

    fn use_bed(&mut self, connection: u64) -> Vec<(ConnectionId, Vec<PlayerChange>)> {
        self.use_bed_at(connection, self.foot)
    }

    fn use_bed_at(
        &mut self,
        connection: u64,
        position: BlockPos,
    ) -> Vec<(ConnectionId, Vec<PlayerChange>)> {
        let (_, drains, _) = run_tick(
            &mut self.state,
            &[PlayerInput::UseItemOn {
                connection: ConnectionId(connection),
                hand: Hand::Main,
                position,
                face: 1,
                cursor: [0.5; 3],
                sequence: 1,
            }],
        );
        drains
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            let _ = run_tick(&mut self.state, &[]);
        }
    }

    fn pose(&self, entity: EntityId) -> u8 {
        let slot = self.state.entities.slot_of(entity).expect("slot");
        self.state.entities.row(slot).appearance.pose
    }

    /// The published sleeping position of `entity`.
    fn lying_in(&self, entity: EntityId) -> Option<Option<[i32; 3]>> {
        let slot = self.state.entities.slot_of(entity).expect("slot");
        self.state
            .entities
            .row(slot)
            .appearance
            .extra
            .iter()
            .find_map(|(index, value)| match value {
                EntityDataValue::OptionalBlockPos(pos)
                    if *index == crate::sleep::SLEEPING_POS_DATA_INDEX =>
                {
                    Some(*pos)
                }
                _ => None,
            })
    }
}

#[test]
fn tamed_cat_relaxes_and_waking_rolls_gift_table() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let owner = rig
        .state
        .entities
        .row(rig.state.entities.slot_of(rig.player).unwrap())
        .uuid;
    let cat = crate::mounts::tests::spawn(
        &mut rig.state,
        "cat",
        [
            f64::from(rig.head.x) + 0.5,
            f64::from(rig.head.y),
            f64::from(rig.head.z) + 0.5,
        ],
    );
    let slot = rig.state.entities.slot_of(cat).unwrap();
    {
        let row = rig.state.entities.row_mut(slot);
        row.entity_life.tamed = true;
        row.entity_life.taming.owner = Some(owner);
        while {
            let mut probe = row.clone();
            crate::taming::roll(&mut probe, 10) >= 7
        } {
            row.entity_life.taming.rolls += 1;
        }
    }
    rig.run(1);
    assert!(rig.state.entities.row(slot).entity_life.cat_relax.is_some());
    assert!(matches!(
        crate::command_data::command(
            &mut rig.state,
            crate::command_console::CONNECTION,
            cat,
            "data merge entity @s {CustomName:'\"Bed cat\"'}",
        ),
        crate::command_execution::CommandResult::Success(_)
    ));
    assert!(
        rig.state.entities.row(slot).entity_life.cat_relax.is_some(),
        "unrelated data edits must not cancel the live sleep goal"
    );
    rig.state.sleepers.get_mut(&rig.player).unwrap().ticks = 100;
    rig.state.day_time = 0;
    let (output, _, _) = run_tick(&mut rig.state, &[]);
    assert!(rig.state.entities.row(slot).entity_life.cat_relax.is_none());
    let gifts: Vec<_> = rig
        .state
        .entities
        .slots()
        .filter_map(|s| {
            rig.state
                .entities
                .row(s)
                .item
                .as_ref()
                .map(|item| (rig.state.entities.body(s).id, item.full_stack()))
        })
        .collect();
    assert_eq!(gifts.len(), 1, "gift must spawn in the wake tick");
    let entries = crate::core::journal_entries_for_tick(&mut rig.state, &output).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut writer = crate::journal::JournalWriter::open_test(dir.path(), 1).unwrap();
    writer.append(1, rig.state.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&dir.path().join("journal"), 0).unwrap();
    let replay = crate::journal::replay_batches(crate::journal::Replay::default(), &batches);
    assert_eq!(
        replay.entities[&gifts[0].0.0].item.as_ref(),
        Some(&gifts[0].1)
    );
    let mut restarted = test_state();
    crate::core::restore_entity(
        &mut restarted,
        gifts[0].0.0,
        &replay.entities[&gifts[0].0.0],
    )
    .unwrap();
    let restored = restarted.entities.slot_of(gifts[0].0).unwrap();
    assert_eq!(
        restarted
            .entities
            .row(restored)
            .item
            .as_ref()
            .map(|item| item.full_stack()),
        Some(gifts[0].1.clone())
    );
}

#[test]
fn sitting_cat_does_not_join_sleeping_owner() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let owner = rig
        .state
        .entities
        .row(rig.state.entities.slot_of(rig.player).unwrap())
        .uuid;
    let cat = crate::mounts::tests::spawn(
        &mut rig.state,
        "cat",
        [
            f64::from(rig.head.x) + 0.5,
            f64::from(rig.head.y),
            f64::from(rig.head.z) + 0.5,
        ],
    );
    let slot = rig.state.entities.slot_of(cat).unwrap();
    let row = rig.state.entities.row_mut(slot);
    row.entity_life.tamed = true;
    row.entity_life.taming.owner = Some(owner);
    row.entity_life.sitting = true;
    rig.run(1);
    assert!(rig.state.entities.row(slot).entity_life.cat_relax.is_none());
}

fn said(drains: &[(ConnectionId, Vec<PlayerChange>)], text: &str) -> bool {
    drains
        .iter()
        .flat_map(|(_, queue)| queue.iter())
        .any(|change| matches!(change, PlayerChange::Chat { message, .. } if message == text))
}

#[test]
fn bed_advancement_is_queued_only_after_new_lie_down() {
    let mut rig = Rig::new();
    let registry = Arc::get_mut(&mut rig.state.registry).expect("fixture registry is unshared");
    Arc::make_mut(&mut registry.advancements)
        .definitions
        .insert(
            "test:sleep".into(),
            serde_json::from_value(serde_json::json!({
                "criteria": { "sleep": { "trigger": "minecraft:slept_in_bed" } },
                "requirements": [["sleep"]],
            }))
            .expect("sleep advancement fixture"),
        );
    rig.state.advancement_events.clear();
    rig.state.day_time = DAY;
    assert!(crate::sleep::use_bed(
        &mut rig.state,
        rig.player,
        ConnectionId(1),
        rig.foot,
    ));
    assert!(rig.state.advancement_events.is_empty());
    rig.state.day_time = NIGHT;
    assert!(crate::sleep::use_bed(
        &mut rig.state,
        rig.player,
        ConnectionId(1),
        rig.foot,
    ));
    assert_eq!(rig.state.advancement_events.len(), 1);
    assert!(rig.state.sleepers.contains_key(&rig.player));
    assert!(crate::sleep::use_bed(
        &mut rig.state,
        rig.player,
        ConnectionId(1),
        rig.foot,
    ));
    assert_eq!(rig.state.advancement_events.len(), 1);
}

#[test]
fn sleeping_at_night_sets_respawn_and_skips_the_night() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.state.weather = (Weather::Rain, 5_000);
    let drains = rig.use_bed(1);
    let head = rig.head;
    assert!(!said(&drains, "You can sleep only at night"));
    assert_eq!(
        rig.state
            .sleepers
            .get(&rig.player)
            .map(|sleeper| sleeper.bed),
        Some(head)
    );
    assert_eq!(rig.pose(rig.player), SLEEPING_POSE);
    assert_eq!(
        rig.lying_in(rig.player),
        Some(Some([head.x, head.y, head.z]))
    );
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    assert_eq!(
        rig.state.entities.pos(slot),
        [
            f64::from(head.x) + 0.5,
            f64::from(head.y) + 0.6875,
            f64::from(head.z) + 0.5
        ]
    );
    assert_eq!(
        rig.state.players[&rig.player].respawn_point,
        Some([head.x, head.y, head.z])
    );
    // 99 more ticks: still the same night, still in bed.
    rig.run(98);
    assert!(rig.state.sleepers.contains_key(&rig.player));
    assert_eq!(rig.state.day_time, NIGHT + 99);
    // The 100th tick of sleep skips to the next morning and wakes everyone.
    rig.run(1);
    assert_eq!(rig.state.day_time, 24_000);
    assert_eq!(rig.state.weather.0, Weather::Clear);
    assert!(rig.state.sleepers.is_empty());
    assert_eq!(rig.pose(rig.player), 0);
    assert_eq!(rig.lying_in(rig.player), Some(None));
}

#[test]
fn sleeping_from_the_head_half_works_too() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let head = rig.head;
    rig.use_bed_at(1, head);
    assert_eq!(
        rig.state
            .sleepers
            .get(&rig.player)
            .map(|sleeper| sleeper.bed),
        Some(head)
    );
}

#[test]
fn sleeping_is_refused_by_day() {
    let mut rig = Rig::new();
    rig.state.day_time = DAY;
    let drains = rig.use_bed(1);
    assert!(said(&drains, "You can sleep only at night"));
    assert!(rig.state.sleepers.is_empty());
    assert_eq!(rig.pose(rig.player), 0);
    assert_eq!(
        rig.state.players[&rig.player].respawn_point,
        Some([rig.head.x, rig.head.y, rig.head.z])
    );
    // The last tick before dusk and the first of dawn are still day.
    rig.state.day_time = 12_540;
    assert!(said(&rig.use_bed(1), "You can sleep only at night"));
    rig.state.day_time = 23_460;
    assert!(said(&rig.use_bed(1), "You can sleep only at night"));
}

#[test]
fn a_thunderstorm_allows_sleeping_by_day() {
    let mut rig = Rig::new();
    rig.state.day_time = DAY;
    crate::weather::set_command(&mut rig.state, Weather::Thunder, Some(5_000));
    let drains = rig.use_bed(1);
    assert!(!said(&drains, "You can sleep only at night"));
    assert!(rig.state.sleepers.contains_key(&rig.player));
    rig.run(99);
    assert_eq!(rig.state.day_time, 24_000);
    assert_eq!(rig.state.weather.0, Weather::Clear);
}

#[test]
fn sleeping_is_refused_with_a_monster_near() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let zombie = rig.state.registry.zombie_type_id;
    let near = [
        f64::from(rig.head.x) + 0.5,
        f64::from(rig.head.y),
        f64::from(rig.head.z) + 6.5,
    ];
    let monster = rig.state.spawn_mob(zombie, near, 20.0);
    let drains = rig.use_bed(1);
    assert!(said(
        &drains,
        "You may not rest now; there are monsters nearby"
    ));
    assert!(rig.state.sleepers.is_empty());
    assert_eq!(
        rig.state.players[&rig.player].respawn_point,
        Some([rig.head.x, rig.head.y, rig.head.z])
    );
    // Out of range (9 blocks away) it no longer matters.
    let slot = rig.state.entities.slot_of(monster).expect("zombie");
    let far = [near[0], near[1], f64::from(rig.head.z) + 9.5];
    rig.state.entities.set_pos(slot, far);
    let drains = rig.use_bed(1);
    assert!(!said(
        &drains,
        "You may not rest now; there are monsters nearby"
    ));
    assert!(rig.state.sleepers.contains_key(&rig.player));
}

#[test]
fn peaceful_zombified_piglin_does_not_prevent_sleep() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let piglin = rig
        .state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:zombified_piglin").unwrap())
        .unwrap();
    let near = [
        f64::from(rig.head.x) + 0.5,
        f64::from(rig.head.y),
        f64::from(rig.head.z) + 2.5,
    ];
    rig.state.spawn_mob(piglin, near, 20.0);
    let drains = rig.use_bed(1);
    assert!(!said(
        &drains,
        "You may not rest now; there are monsters nearby"
    ));
    assert!(rig.state.sleepers.contains_key(&rig.player));
}

#[test]
fn respawn_on_carpet_uses_its_collision_height() {
    let mut rig = Rig::new();
    rig.state.day_time = DAY;
    rig.use_bed(1);
    let carpet = block(&rig.state, "minecraft:white_carpet", &[]);
    let stone = rig.state.registry.states.stone;
    for x in rig.foot.x - 1..=rig.head.x + 1 {
        for z in rig.foot.z - 1..=rig.foot.z + 1 {
            if (x, z) != (rig.foot.x, rig.foot.z) && (x, z) != (rig.head.x, rig.head.z) {
                rig.state.world.set_block(x, Y + 1, z, carpet);
            }
            rig.state.world.set_block(x, Y + 3, z, stone);
        }
    }
    let slot = rig.state.entities.slot_of(rig.player).unwrap();
    rig.state.entities.body_mut(slot).alive = false;
    rig.state.entities.row_mut(slot).health = 0.0;
    rig.state
        .players
        .get_mut(&rig.player)
        .unwrap()
        .vitals
        .health = 0.0;
    run_tick(
        &mut rig.state,
        &[PlayerInput::Respawn {
            connection: ConnectionId(1),
        }],
    );
    let slot = rig.state.entities.slot_of(rig.player).unwrap();
    let at = rig.state.entities.pos(slot);
    assert_eq!(at[1], f64::from(Y + 1) + 1.0 / 16.0, "{at:?}");
    assert!((at[0] - (f64::from(rig.head.x) + 0.5)).abs() <= 2.0);
}

#[test]
fn small_slime_does_not_block_sleep() {
    // BED-MONSTER-ELIGIBILITY: harmless small slimes never block sleep.
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let slime = rig
        .state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:slime").unwrap())
        .unwrap();
    let near = [
        f64::from(rig.head.x) + 0.5,
        f64::from(rig.head.y),
        f64::from(rig.head.z) + 2.5,
    ];
    rig.state.spawn_mob(slime, near, 4.0);
    let drains = rig.use_bed(1);
    assert!(
        !said(&drains, "You may not rest now; there are monsters nearby"),
        "small slime must not block sleep"
    );
    assert!(rig.state.sleepers.contains_key(&rig.player));
}

#[test]
fn obstruction_above_either_bed_half_prevents_sleep_with_clear_exits() {
    for head in [false, true] {
        let mut rig = Rig::new();
        rig.state.day_time = NIGHT;
        let half = if head { rig.head } else { rig.foot };
        let stone = rig.state.registry.states.stone;
        rig.state.world.set_block(half.x, half.y + 1, half.z, stone);
        rig.state.world.fold_overlay();
        let drains = rig.use_bed(1);
        assert!(said(&drains, "This bed is obstructed"));
        assert!(rig.state.sleepers.is_empty());
    }
}

#[test]
fn sealed_bed_refuses_entry_as_obstructed() {
    // BED-OBSTRUCTED-ENTRY: no wake-up space means refused entry.
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let stone = rig.state.registry.states.stone;
    // Seal the perimeter at bed level and the exit tier above both halves.
    for dx in -1..=2 {
        for dz in -1..=1 {
            if dz != 0 || !(0..=1).contains(&dx) {
                rig.state
                    .world
                    .set_block(rig.foot.x + dx, rig.foot.y, rig.foot.z + dz, stone);
            }
            rig.state
                .world
                .set_block(rig.foot.x + dx, rig.foot.y + 1, rig.foot.z + dz, stone);
            rig.state
                .world
                .set_block(rig.foot.x + dx, rig.foot.y + 2, rig.foot.z + dz, stone);
        }
    }
    rig.state.world.fold_overlay();
    let drains = rig.use_bed(1);
    assert!(said(&drains, "This bed is obstructed"));
    assert!(rig.state.sleepers.is_empty());
}

#[test]
fn distant_bed_use_is_too_far() {
    // BED-SLEEP-REACH: vanilla 3-block sleeping limit beats packet reach.
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    rig.state.entities.set_pos(
        slot,
        [
            f64::from(rig.foot.x) - 4.5,
            f64::from(rig.foot.y),
            f64::from(rig.foot.z),
            // 4.5 blocks from the foot, beyond the 3-block sleep limit but
            // inside packet reach.
        ],
    );
    let drains = rig.use_bed(1);
    assert!(said(&drains, "You are too far away"));
    assert!(rig.state.sleepers.is_empty());
}

#[test]
fn bed_head_reach_accepts_the_nearby_foot_in_every_facing() {
    for (facing, dx, dz) in [
        ("north", 0, -1),
        ("south", 0, 1),
        ("west", -1, 0),
        ("east", 1, 0),
    ] {
        let mut rig = Rig::new();
        rig.state.day_time = DAY;
        rig.state.world.set_block(
            rig.head.x,
            rig.head.y,
            rig.head.z,
            rig.state.registry.states.air,
        );
        rig.head = BlockPos {
            x: rig.foot.x + dx,
            z: rig.foot.z + dz,
            ..rig.foot
        };
        for (pos, part) in [(rig.foot, "foot"), (rig.head, "head")] {
            let bed = block(
                &rig.state,
                "minecraft:red_bed",
                &[("facing", facing), ("part", part)],
            );
            rig.state.world.set_block(pos.x, pos.y, pos.z, bed);
        }
        rig.state.world.fold_overlay();
        let slot = rig.state.entities.slot_of(rig.player).unwrap();
        // The foot is 2.7 blocks away along the bed axis, the head 3.7.
        rig.state.entities.set_pos(
            slot,
            [
                f64::from(rig.foot.x) + 0.5 - f64::from(dx) * 2.7,
                f64::from(rig.foot.y),
                f64::from(rig.foot.z) + 0.5 - f64::from(dz) * 2.7,
            ],
        );
        for clicked in [rig.head, rig.foot] {
            rig.state
                .players
                .get_mut(&rig.player)
                .unwrap()
                .respawn_point = None;
            let drains = rig.use_bed_at(1, clicked);
            assert!(
                !said(&drains, "You are too far away"),
                "{facing}, clicked {clicked:?}"
            );
            assert!(
                said(&drains, "You can sleep only at night"),
                "{facing}, clicked {clicked:?}"
            );
            assert_eq!(
                rig.state.players[&rig.player].respawn_point,
                Some([rig.head.x, rig.head.y, rig.head.z])
            );
            assert!(rig.state.sleepers.is_empty());
        }
    }
}

#[test]
fn bed_head_reach_sleeps_at_night_when_only_the_foot_is_near() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let slot = rig.state.entities.slot_of(rig.player).unwrap();
    rig.state.entities.set_pos(
        slot,
        [
            f64::from(rig.foot.x) + 0.5 - 2.7,
            f64::from(rig.foot.y),
            f64::from(rig.foot.z) + 0.5,
        ],
    );
    let drains = rig.use_bed_at(1, rig.head);
    assert!(!said(&drains, "You are too far away"));
    assert_eq!(rig.state.sleepers[&rig.player].bed, rig.head);
    assert_eq!(rig.pose(rig.player), SLEEPING_POSE);
    assert_eq!(
        rig.state.players[&rig.player].respawn_point,
        Some([rig.head.x, rig.head.y, rig.head.z])
    );
}

#[test]
fn night_is_not_skipped_while_a_player_is_awake() {
    let mut rig = Rig::new();
    let other = join(&mut rig.state, 2, uuid::Uuid::new_v4());
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    rig.run(150);
    assert!(rig.state.sleepers.contains_key(&rig.player));
    assert_eq!(rig.state.day_time, NIGHT + 151);
    // A spectator does not hold the night back.
    rig.state.players.get_mut(&other).expect("other").game_mode = GameMode::Spectator;
    rig.run(1);
    assert_eq!(rig.state.day_time, 24_000);
    assert!(rig.state.sleepers.is_empty());
}

#[test]
fn a_bed_holds_one_sleeper() {
    let mut rig = Rig::new();
    let other = join(&mut rig.state, 2, uuid::Uuid::new_v4());
    let player_slot = rig.state.entities.slot_of(rig.player).expect("slot");
    let position = rig.state.entities.pos(player_slot);
    let other_slot = rig.state.entities.slot_of(other).expect("slot");
    rig.state.entities.set_pos(other_slot, position);
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let drains = rig.use_bed(2);
    assert!(said(&drains, "This bed is occupied"));
    assert_eq!(rig.state.sleepers.len(), 1);
}

/// A villager asleep in the rig's bed, as the brain leaves it.
fn sleeping_villager(rig: &mut Rig) -> (crate::entities::EntitySlot, EntityId) {
    let head = rig.head;
    let slot = crate::settlements::allocator::tests::villager(
        &mut rig.state,
        [
            f64::from(head.x) + 0.5,
            f64::from(head.y) + 0.6875,
            f64::from(head.z) + 0.5,
        ],
    );
    let villager = rig.state.entities.body(slot).id;
    let dimension = rig.state.dimension.name().to_owned();
    let v = rig
        .state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .expect("villager");
    v.home = Some(head);
    v.home_dimension = dimension;
    v.activity = mc_villager::Activity::Rest;
    v.sleeping = true;
    crate::villager::sync_appearance(&mut rig.state, slot);
    assert_eq!(rig.pose(villager), SLEEPING_POSE);
    (slot, villager)
}

fn villager_sleeping(rig: &Rig, slot: crate::entities::EntitySlot) -> bool {
    rig.state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .expect("villager")
        .sleeping
}

/// Vanilla `BedBlock.useWithoutItem` on a bed a villager sleeps in: the
/// click only kicks the villager out; the next click puts the player to bed.
#[test]
fn using_a_bed_a_villager_sleeps_in_only_wakes_the_villager() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let head = rig.head;
    let (slot, villager) = sleeping_villager(&mut rig);

    let drains = rig.use_bed(1);
    assert!(
        !rig.state.sleepers.contains_key(&rig.player),
        "the click that wakes the villager does not put the player to bed"
    );
    assert!(!said(&drains, "This bed is occupied"));
    assert!(
        !rig.state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .expect("villager")
            .sleeping
    );
    assert_eq!(rig.pose(villager), 0);
    assert_eq!(
        rig.state.entities.body(slot).height,
        mc_blueprint::contract_dimensions("minecraft:villager").height
    );
    assert_eq!(rig.state.entities.pos(slot)[1], f64::from(head.y));

    // The woken villager stays up through its brain's decisions beside the
    // bed (vanilla SleepInBed waits 100 ticks after LAST_WOKEN), so the next
    // click sleeps.
    rig.run(40);
    assert!(
        !villager_sleeping(&rig, slot),
        "lay down again within 40 ticks"
    );
    let at = crate::tick::navigation::distance(
        rig.state.entities.pos(slot),
        crate::tick::navigation::centre(head),
    );
    assert!(at <= 4.0, "the villager stays within bed reach: {at}");
    rig.use_bed(1);
    assert_eq!(
        rig.state
            .sleepers
            .get(&rig.player)
            .map(|sleeper| sleeper.bed),
        Some(head)
    );
}

/// The kicked villager lies down again on its own, but only once the
/// 100-tick wake cooldown has passed.
#[test]
fn kicked_villager_lies_down_again_only_after_the_wake_cooldown() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let (slot, _) = sleeping_villager(&mut rig);
    rig.use_bed(1);
    assert!(!villager_sleeping(&rig, slot));
    let kicked = rig.state.tick;
    let mut again = None;
    for _ in 0..400 {
        rig.run(1);
        if villager_sleeping(&rig, slot) {
            again = Some(rig.state.tick);
            break;
        }
    }
    let again = again.expect("the villager lies down again the same night");
    assert!(
        again >= kicked + 100,
        "lay down {} ticks after the kick",
        again - kicked
    );
}

#[test]
fn leaving_the_bed_wakes_the_player() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let _ = run_tick(
        &mut rig.state,
        &[PlayerInput::LeaveBed {
            connection: ConnectionId(1),
        }],
    );
    assert!(rig.state.sleepers.is_empty());
    assert_eq!(rig.pose(rig.player), 0);
    assert_eq!(rig.lying_in(rig.player), Some(None));
    // The respawn point stays.
    assert!(rig.state.players[&rig.player].respawn_point.is_some());
    assert_eq!(rig.state.day_time, NIGHT + 2);
}

#[test]
fn breaking_the_bed_or_taking_a_hit_wakes_the_sleeper() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let air = rig.state.registry.states.air;
    let head = rig.head;
    rig.state.world.set_block(head.x, head.y, head.z, air);
    rig.state.world.fold_overlay();
    rig.run(1);
    assert!(rig.state.sleepers.is_empty());

    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    rig.state.entities.row_mut(slot).health -= 2.0;
    rig.run(1);
    assert!(rig.state.sleepers.is_empty());
}

fn give_absorption(rig: &mut Rig, amount: f32) {
    let player = rig.state.players.get_mut(&rig.player).expect("player");
    player.active_effects.add(crate::effects::ActiveEffect::new(
        crate::effects::EffectId::Absorption,
        10_000,
        0,
    ));
    player.active_effects.absorption = amount;
}

fn stage_hit(rig: &mut Rig, amount: f32) {
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    rig.state.entities.row_mut(slot).protected_until = 0;
    rig.state.merge_damage.push((
        slot,
        crate::tick::DamagePiece {
            amount,
            kind: mc_survival::DamageKind::Generic,
            source: None,
            physical: None,
            custom_armor: false,
        },
    ));
}

fn vitals(rig: &Rig) -> (f32, f32) {
    let player = &rig.state.players[&rig.player];
    (player.vitals.health, player.active_effects.absorption)
}

/// Vanilla 26.3 `LivingEntity.hurtServer` stops sleeping before
/// `actuallyHurt` applies armor/magic/absorption, so a hit the absorption
/// hearts eat whole still wakes the sleeper, frees the bed's `occupied`
/// property, and leaves health untouched.
#[test]
fn damage_fully_absorbed_by_absorption_wakes_the_sleeper() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    give_absorption(&mut rig, 4.0);
    rig.use_bed(1);
    assert!(rig.state.sleepers.contains_key(&rig.player));
    assert!(bed_occupied(&rig.state, rig.head));
    stage_hit(&mut rig, 2.0);
    rig.run(1);
    assert_eq!(vitals(&rig), (20.0, 2.0), "absorption ate the whole hit");
    assert!(
        rig.state.sleepers.is_empty(),
        "a fully absorbed hit still wakes the sleeper"
    );
    assert_eq!(rig.pose(rig.player), 0);
    assert_eq!(rig.lying_in(rig.player), Some(None));
    // The occupied mirror runs before the commit phase, so a hit wake
    // frees the bed on the next tick's mirror pass (the pre-existing
    // cadence for every post-merge wake, plain hits included).
    rig.run(1);
    assert!(!bed_occupied(&rig.state, rig.head), "waking frees the bed");
}

/// Controls: a partly absorbed hit and a plain hit both wake (health drops)
/// and free the bed.
#[test]
fn partially_absorbed_and_plain_hits_wake_the_sleeper() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    give_absorption(&mut rig, 1.0);
    rig.use_bed(1);
    stage_hit(&mut rig, 3.0);
    rig.run(1);
    assert_eq!(vitals(&rig), (18.0, 0.0));
    assert!(rig.state.sleepers.is_empty());
    rig.run(1);
    assert!(!bed_occupied(&rig.state, rig.head));

    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    stage_hit(&mut rig, 2.0);
    rig.run(1);
    assert_eq!(vitals(&rig), (18.0, 0.0));
    assert!(rig.state.sleepers.is_empty());
    assert_eq!(rig.pose(rig.player), 0);
    rig.run(1);
    assert!(!bed_occupied(&rig.state, rig.head));
}

/// Negative control: damage a creative player is invulnerable to is rejected
/// before vanilla's `stopSleeping`, so the sleeper stays down and the bed
/// stays occupied.
#[test]
fn creative_rejected_damage_leaves_the_sleeper_asleep() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    give_absorption(&mut rig, 4.0);
    rig.use_bed(1);
    rig.state
        .players
        .get_mut(&rig.player)
        .expect("player")
        .game_mode = GameMode::Creative;
    stage_hit(&mut rig, 2.0);
    rig.run(1);
    assert_eq!(vitals(&rig), (20.0, 4.0));
    assert!(
        rig.state.sleepers.contains_key(&rig.player),
        "invulnerable-rejected damage must not wake"
    );
    assert_eq!(rig.pose(rig.player), SLEEPING_POSE);
    assert!(bed_occupied(&rig.state, rig.head));
}

/// Vanilla stops sleeping before the hurt-cooldown check, so a weaker hit
/// inside the 10-tick window wakes the sleeper even though `land_hit`
/// rejects it and health does not move.
#[test]
fn weaker_hit_inside_the_hurt_window_wakes_the_sleeper_without_damage() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    stage_hit(&mut rig, 5.0);
    rig.run(1);
    assert_eq!(vitals(&rig).0, 15.0);
    rig.use_bed(1);
    assert!(rig.state.sleepers.contains_key(&rig.player));
    stage_hit(&mut rig, 2.0);
    rig.run(1);
    assert_eq!(vitals(&rig).0, 15.0, "the weaker hit lands no damage");
    assert!(
        rig.state.sleepers.is_empty(),
        "cooldown-rejected damage still wakes in vanilla"
    );
    assert_eq!(rig.pose(rig.player), 0);
    rig.run(1);
    assert!(!bed_occupied(&rig.state, rig.head));
}

/// Early sleep: a hit committed in the very tick the player lies down wakes
/// them again that tick, even when absorption eats it whole.
#[test]
fn a_hit_the_tick_the_player_lies_down_wakes_them_even_when_absorbed() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    give_absorption(&mut rig, 4.0);
    stage_hit(&mut rig, 2.0);
    rig.use_bed(1);
    assert_eq!(vitals(&rig), (20.0, 2.0));
    assert!(
        rig.state.sleepers.is_empty(),
        "the same-tick absorbed hit wakes the new sleeper"
    );
    assert_eq!(rig.pose(rig.player), 0);
    rig.run(1);
    assert!(!bed_occupied(&rig.state, rig.head));
}

#[test]
fn respawn_uses_the_bed_while_it_stands() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let head = rig.head;
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    rig.state.entities.body_mut(slot).alive = false;
    rig.state.entities.row_mut(slot).health = 0.0;
    rig.state
        .players
        .get_mut(&rig.player)
        .unwrap()
        .vitals
        .health = 0.0;
    let _ = run_tick(
        &mut rig.state,
        &[PlayerInput::Respawn {
            connection: ConnectionId(1),
        }],
    );
    assert!(rig.state.sleepers.is_empty());
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    let at = rig.state.entities.pos(slot);
    // Beside the bed, on the platform.
    assert_eq!(at[1], f64::from(Y + 1));
    assert!((at[0] - (f64::from(head.x) + 0.5)).abs() <= 1.0, "{at:?}");
    assert!((at[2] - (f64::from(head.z) + 0.5)).abs() <= 1.0, "{at:?}");
    assert_ne!(
        [at[0], at[2]],
        [f64::from(head.x) + 0.5, f64::from(head.z) + 0.5]
    );

    // Bed gone: the natural spawn.
    let air = rig.state.registry.states.air;
    for pos in [rig.foot, rig.head] {
        rig.state.world.set_block(pos.x, pos.y, pos.z, air);
    }
    rig.state.world.fold_overlay();
    let natural = crate::natural_spawn::player_spawn(
        &rig.state,
        u64::from(rig.player.0 as u32) ^ rig.state.tick,
    );
    rig.state.entities.body_mut(slot).alive = false;
    rig.state.entities.row_mut(slot).health = 0.0;
    rig.state
        .players
        .get_mut(&rig.player)
        .unwrap()
        .vitals
        .health = 0.0;
    let _ = run_tick(
        &mut rig.state,
        &[PlayerInput::Respawn {
            connection: ConnectionId(1),
        }],
    );
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    assert_eq!(rig.state.entities.pos(slot), natural);
}

#[test]
fn the_respawn_point_survives_leaving_and_rejoining() {
    let uuid = uuid::Uuid::new_v4();
    let mut state = test_state();
    let player = join(&mut state, 1, uuid);
    state
        .players
        .get_mut(&player)
        .expect("player")
        .respawn_point = Some([4, 70, -3]);
    let record = crate::core::player_record_for(&state, player, state.tick).expect("record");
    assert_eq!(record.respawn, Some([4, 70, -3]));
    let _ = run_tick(
        &mut state,
        &[PlayerInput::Leave {
            connection: ConnectionId(1),
        }],
    );
    let player = join(&mut state, 2, uuid);
    assert_eq!(state.players[&player].respawn_point, Some([4, 70, -3]));
}

#[test]
fn sleeping_percentage_command_changes_the_next_deep_sleep_threshold() {
    let mut rig = Rig::new();
    join(&mut rig.state, 2, uuid::Uuid::new_v4());
    rig.state.day_time = NIGHT;
    rig.state.weather = (Weather::Rain, 5_000);
    rig.use_bed(1);
    rig.run(100);
    assert!(rig.state.sleepers.contains_key(&rig.player));
    assert!(
        rig.state.day_time < 24_000,
        "default 100 percent needs both players"
    );
    run_tick(
        &mut rig.state,
        &[PlayerInput::Command {
            connection: ConnectionId(1),
            command: "gamerule playersSleepingPercentage 50".into(),
            permission_level: 4,
        }],
    );
    assert!(rig.state.day_time >= 24_000);
    assert!(rig.state.sleepers.is_empty());
    assert_eq!(rig.state.weather.0, Weather::Clear);
}

#[test]
fn sleeping_percentage_above_hundred_disables_skip_and_zero_still_needs_a_sleeper() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    for value in [101, 0] {
        run_tick(
            &mut rig.state,
            &[PlayerInput::Command {
                connection: ConnectionId(1),
                command: format!("gamerule players_sleeping_percentage {value}"),
                permission_level: 4,
            }],
        );
        if value == 101 {
            rig.use_bed(1);
            rig.run(100);
            assert!(rig.state.sleepers.contains_key(&rig.player));
            assert!(rig.state.day_time < 24_000);
        } else {
            assert!(
                rig.state.day_time >= 24_000,
                "zero still requires one deep sleeper"
            );
            assert!(rig.state.sleepers.is_empty());
        }
    }
    rig.state.day_time = NIGHT;
    rig.run(100);
    assert!(
        rig.state.day_time < 24_000,
        "zero does not skip an empty bed"
    );
}

/// R6 G1: the lying player takes the vanilla sleeping square and the woken
/// player takes `PLAYER_BODY`, not the hand-written 0.3 / 1.8 the wake path
/// used to restore.
#[test]
fn a_woken_player_carries_the_player_contract_body() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    crate::sleep::use_bed(&mut rig.state, rig.player, ConnectionId(1), rig.foot);
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    assert_eq!(
        rig.state.entities.body(slot).half_width,
        mc_blueprint::SLEEPING_POSE_SIZE / 2.0
    );
    assert_eq!(
        rig.state.entities.body(slot).height,
        mc_blueprint::SLEEPING_POSE_SIZE
    );
    crate::sleep::wake(&mut rig.state, rig.player);
    assert_eq!(
        rig.state.entities.body(slot).half_width,
        mc_blueprint::PLAYER_BODY.half_width(),
        "the woken player must carry the contract half width"
    );
    assert_eq!(
        rig.state.entities.body(slot).height,
        mc_blueprint::PLAYER_BODY.height,
        "the woken player must carry the contract height"
    );
}

#[test]
fn sleep_statistics_only_award_accepted_entry_and_reset_rest_timer() {
    use mc_data::statistics::CustomStat;
    let mut rig = Rig::new();
    rig.state
        .players
        .get_mut(&rig.player)
        .unwrap()
        .statistics
        .set_custom(CustomStat::TimeSinceRest, 500);
    rig.state.day_time = DAY;
    crate::sleep::use_bed(&mut rig.state, rig.player, ConnectionId(1), rig.foot);
    assert_eq!(
        rig.state.players[&rig.player]
            .statistics
            .get_custom(CustomStat::SleepInBed),
        0
    );
    assert_eq!(
        rig.state.players[&rig.player]
            .statistics
            .get_custom(CustomStat::TimeSinceRest),
        500
    );
    rig.state.day_time = NIGHT;
    crate::sleep::use_bed(&mut rig.state, rig.player, ConnectionId(1), rig.foot);
    assert_eq!(
        rig.state.players[&rig.player]
            .statistics
            .get_custom(CustomStat::SleepInBed),
        1
    );
    assert_eq!(
        rig.state.players[&rig.player]
            .statistics
            .get_custom(CustomStat::TimeSinceRest),
        0
    );
    crate::sleep::use_bed(&mut rig.state, rig.player, ConnectionId(1), rig.foot);
    assert_eq!(
        rig.state.players[&rig.player]
            .statistics
            .get_custom(CustomStat::SleepInBed),
        1
    );
}

#[test]
fn weather_gap_daytime_bed_sets_spawn_without_awarding_sleep() {
    let mut rig = Rig::new();
    rig.state.day_time = DAY;
    crate::sleep::use_bed(&mut rig.state, rig.player, ConnectionId(1), rig.foot);
    assert_eq!(
        rig.state.players[&rig.player].respawn_point,
        Some([rig.head.x, rig.head.y, rig.head.z])
    );
    assert!(rig.state.sleepers.is_empty());
}

#[test]
fn weather_gap_sleeping_fits_low_ceiling_and_wakes_at_safe_exit() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let stone = rig.state.registry.states.stone;
    rig.state
        .world
        .set_block(rig.head.x, rig.head.y + 2, rig.head.z, stone);
    rig.use_bed(1);
    let slot = rig.state.entities.slot_of(rig.player).unwrap();
    assert_eq!(
        rig.state.entities.body(slot).height,
        mc_blueprint::SLEEPING_POSE_SIZE
    );
    rig.run(20);
    assert!(rig.state.sleepers.contains_key(&rig.player));
    let exit = crate::sleep::respawn_position(&rig.state, rig.player).unwrap();
    crate::sleep::wake(&mut rig.state, rig.player);
    assert_eq!(rig.state.entities.pos(slot), exit);
    assert_eq!(
        rig.state.entities.body(slot).height,
        mc_blueprint::PLAYER_BODY.height
    );
}

#[test]
fn weather_gap_bed_exit_includes_foot_perimeter() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let stone = rig.state.registry.states.stone;
    for [dx, dz] in [[1, 0], [-1, 0], [0, 1], [0, -1], [0, 0]] {
        rig.state
            .world
            .set_block(rig.head.x + dx, rig.head.y + 1, rig.head.z + dz, stone);
    }
    let exit = crate::sleep::respawn_position(&rig.state, rig.player).expect("foot exit");
    assert!(exit[0] <= f64::from(rig.foot.x) + 0.5 || exit[2] != f64::from(rig.head.z) + 0.5);
}

#[test]
fn weather_gap_clear_countdown_survives_sleep() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.state.weather = (Weather::Clear, 10_000);
    rig.use_bed(1);
    rig.run(99);
    assert_eq!(rig.state.weather, (Weather::Clear, 9_900));
    assert!(rig.state.sleepers.is_empty());
}

#[test]
fn intact_bed_with_its_whole_exit_ring_sealed_uses_the_vanilla_above_fallback() {
    // Vanilla 26.3 falls back above the bed when its stand-up search is empty.
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    assert_eq!(rig.pose(rig.player), SLEEPING_POSE);
    // Vanilla `BedBlock.updateShape` copies OCCUPIED to the connected half.
    let foot_state = block(
        &rig.state,
        "minecraft:red_bed",
        &[("facing", "east"), ("part", "foot"), ("occupied", "true")],
    );
    // The sleeper owns the head cell: vanilla sets the bed's `occupied` state.
    let head_state = block(
        &rig.state,
        "minecraft:red_bed",
        &[("facing", "east"), ("part", "head"), ("occupied", "true")],
    );
    let stone = rig.state.registry.states.stone;
    let halves = [
        (rig.foot.x, rig.foot.y, rig.foot.z),
        (rig.head.x, rig.head.y, rig.head.z),
    ];
    for anchor in [rig.head, rig.foot] {
        for dx in -1..=1 {
            for dz in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                for dy in 0..=1 {
                    let cell = (anchor.x + dx, anchor.y + dy, anchor.z + dz);
                    if !halves.contains(&cell) {
                        rig.state.world.set_block(cell.0, cell.1, cell.2, stone);
                    }
                }
            }
        }
    }
    for half in [rig.foot, rig.head] {
        for dy in 1..=2 {
            rig.state
                .world
                .set_block(half.x, half.y + dy, half.z, stone);
        }
    }
    rig.state.world.fold_overlay();
    assert_eq!(
        rig.state.world.block_at(rig.foot.x, rig.foot.y, rig.foot.z),
        Some(foot_state)
    );
    assert_eq!(
        rig.state.world.block_at(rig.head.x, rig.head.y, rig.head.z),
        Some(head_state)
    );
    let slot = rig.state.entities.slot_of(rig.player).expect("slot");
    let [yaw, _, _] = rig.state.entities.rot(slot);
    assert!(super::bed_exit(&rig.state, rig.head, yaw).is_none());
    crate::sleep::wake(&mut rig.state, rig.player);
    assert_eq!(rig.pose(rig.player), 0);
    assert_eq!(
        rig.state.entities.pos(slot),
        [
            f64::from(rig.head.x) + 0.5,
            f64::from(rig.head.y) + 1.0 + 0.1,
            f64::from(rig.head.z) + 0.5,
        ]
    );
}

/// The bed head's `occupied` property, as a client reads it.
fn bed_occupied(state: &TickState, pos: BlockPos) -> bool {
    let id = state
        .world
        .block_at(pos.x, pos.y, pos.z)
        .expect("the bed block is loaded");
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(id))
        .expect("bed state")
        .properties
        .iter()
        .any(|(name, value)| name == "occupied" && value == "true")
}

#[test]
fn sleeping_player_move_input_keeps_the_bed_position_and_corrects_only_outside_one_block() {
    let mut rig = Rig::new();
    let connection = ConnectionId(1);
    let slot = rig
        .state
        .entities
        .slot_of(rig.player)
        .expect("joined player");
    let move_to = |position| PlayerInput::Move {
        connection,
        position,
        yaw: 0.0,
        pitch: 0.0,
        on_ground: false,
    };
    let confirm = |teleport_id| PlayerInput::ConfirmTeleport {
        connection,
        teleport_id,
    };
    let corrections = |drains: Vec<(ConnectionId, Vec<PlayerChange>)>| {
        drains
            .into_iter()
            .filter(|(recipient, _)| *recipient == connection)
            .flat_map(|(_, changes)| changes)
            .filter_map(|change| match change {
                PlayerChange::PositionCorrected {
                    teleport_id,
                    position,
                    ..
                } => Some((teleport_id, position)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let tick_moves = |rig: &mut Rig, inputs: &[PlayerInput]| {
        let (_, drains, _) = run_tick(&mut rig.state, inputs);
        (rig.state.entities.pos(slot), corrections(drains))
    };

    let join_id = rig.state.players[&rig.player]
        .awaiting_teleport
        .expect("join sync");
    let [x, y, z] = rig.state.entities.pos(slot);
    let awake = [x + 0.25, y, z];
    assert_eq!(
        tick_moves(&mut rig, &[confirm(join_id), move_to(awake)]),
        (awake, vec![]),
        "ordinary movement works after the join ACK"
    );

    rig.state.day_time = NIGHT;
    let head = rig.head;
    let lying = [
        f64::from(head.x) + 0.5,
        f64::from(head.y) + 0.6875,
        f64::from(head.z) + 0.5,
    ];
    let entry = corrections(rig.use_bed(1));
    let [(entry_id, entry_position)] = entry.as_slice() else {
        panic!("bed entry must send exactly one position sync, got {entry:?}");
    };
    assert_eq!(*entry_position, lying);
    assert_eq!(
        tick_moves(&mut rig, &[confirm(*entry_id), move_to(lying)]),
        (lying, vec![]),
        "the entry ACK and its position echo must not cause another sync"
    );
    assert!(bed_occupied(&rig.state, head));

    let [x, y, z] = lying;
    for dx in [0.25, 1.0] {
        assert_eq!(
            tick_moves(&mut rig, &[move_to([x + dx, y, z])]),
            (lying, vec![]),
            "sleeping move +{dx} must change neither the server position nor the client sync"
        );
        assert!(bed_occupied(&rig.state, head));
    }

    let far = move_to([x + 1.25, y, z]);
    let (position, correction) = tick_moves(&mut rig, std::slice::from_ref(&far));
    assert_eq!(
        position, lying,
        "a large sleeping move must not move the player"
    );
    let [(correction_id, corrected_position)] = correction.as_slice() else {
        panic!("sleeping move +1.25 needs one correction, got {correction:?}");
    };
    assert_eq!(*corrected_position, lying);
    assert_ne!(correction_id, entry_id);
    assert_eq!(
        tick_moves(&mut rig, &[confirm(*entry_id), far]),
        (lying, vec![]),
        "a stale ACK must not clear the sleep correction fence"
    );
    assert_eq!(
        tick_moves(&mut rig, &[confirm(*correction_id), move_to(lying)]),
        (lying, vec![]),
        "the matching correction ACK must not cause a second sync"
    );
    let (position, diagonal) = tick_moves(&mut rig, &[move_to([x + 0.75, y, z + 0.75])]);
    assert_eq!(position, lying);
    let [(diagonal_id, diagonal_position)] = diagonal.as_slice() else {
        panic!("distance over one block on two axes needs a new correction, got {diagonal:?}");
    };
    assert_eq!(*diagonal_position, lying);
    assert_ne!(diagonal_id, correction_id);
    assert!(bed_occupied(&rig.state, head));

    let (noon, _) = crate::command_console::ConsoleCommand::new("time set noon".into());
    let (standing, wake) = tick_moves(&mut rig, &[PlayerInput::ConsoleCommand(noon)]);
    let [(wake_id, wake_position)] = wake.as_slice() else {
        panic!("morning must send one wake sync, got {wake:?}");
    };
    assert_eq!(*wake_position, standing);
    assert_ne!(standing, lying);
    assert_ne!(wake_id, diagonal_id);
    // The stock probe queried game time before inspecting the morning bed.
    let (clock, _) = crate::command_console::ConsoleCommand::new("time query gametime".into());
    assert_eq!(
        tick_moves(&mut rig, &[PlayerInput::ConsoleCommand(clock)]),
        (standing, vec![]),
        "the wake sync is not repeated on the following tick"
    );
    assert!(!bed_occupied(&rig.state, head));

    let [x, y, z] = standing;
    let walking = [x + 0.25, y, z];
    assert_eq!(
        tick_moves(&mut rig, &[confirm(*diagonal_id), move_to(walking)]),
        (standing, vec![]),
        "the old bed correction ACK must not clear the wake sync"
    );
    assert_eq!(
        tick_moves(&mut rig, &[confirm(*wake_id), move_to(standing)]),
        (standing, vec![]),
        "the wake ACK and its echo must not cause another sync"
    );
    assert_eq!(
        tick_moves(&mut rig, &[move_to(walking)]),
        (walking, vec![]),
        "ordinary movement resumes once the wake sync is confirmed"
    );
}

/// Vanilla `LivingEntity.startSleeping` mirrors the bed block's `occupied`
/// state, so a client sees the owning bed as taken while its player lies in it.
#[test]
fn a_sleeping_player_marks_the_bed_occupied_and_a_wake_clears_it() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    assert!(
        !bed_occupied(&rig.state, rig.head),
        "the empty bed reads free"
    );
    rig.use_bed(1);
    assert!(
        rig.state.sleepers.contains_key(&rig.player),
        "the player lies down"
    );
    assert!(
        bed_occupied(&rig.state, rig.head),
        "the sleeper's bed must read occupied"
    );
    crate::sleep::wake(&mut rig.state, rig.player);
    rig.run(1);
    assert!(
        !bed_occupied(&rig.state, rig.head),
        "a bed with no sleeper reads free again"
    );
}

/// A sleeping resident owns its bed the same way, and the brain's own wake
/// (a click on the bed, an eviction) frees the property on the next pass.
#[test]
fn a_sleeping_resident_marks_the_bed_occupied_and_any_wake_clears_it() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let (slot, _villager) = sleeping_villager(&mut rig);
    rig.run(1);
    assert!(villager_sleeping(&rig, slot), "the resident still sleeps");
    assert!(
        bed_occupied(&rig.state, rig.head),
        "the resident's bed must read occupied"
    );
    // The brain's own wake (a click on the bed, an eviction) clears the flag.
    assert!(
        crate::villager::brain::kick_out_of_bed(&mut rig.state, rig.head),
        "the resident asleep in the bed is woken"
    );
    rig.run(1);
    assert!(!villager_sleeping(&rig, slot), "the resident stays up");
    assert!(
        !bed_occupied(&rig.state, rig.head),
        "the bed is free once its resident is up"
    );
}

/// A break of a bed targets both halves with a `block_expect`. The mirror runs
/// after the merge and must not write a cell an accepted write already took:
/// otherwise the break's expect no longer matches and the whole intent is
/// rejected (the v1 defect, in the other direction).
#[test]
fn a_bed_broken_in_the_tick_its_player_lies_down_is_not_restored() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    let head = rig.head;
    crate::tick::mining_tests::ready_to_finish(&mut rig.state, ConnectionId(1), head);
    let air = rig.state.registry.states.air;
    let _ = run_tick(
        &mut rig.state,
        &[
            PlayerInput::Dig {
                connection: ConnectionId(1),
                position: head,
                action: mc_domain::DigAction::Finish,
                face: 0,
                sequence: 1,
            },
            PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                hand: Hand::Main,
                position: rig.foot,
                face: 1,
                cursor: [0.5; 3],
                sequence: 2,
            },
        ],
    );
    // The lie-down really happened in this tick: `use_bed` counts the stat only
    // after the sleeper is inserted.
    assert_eq!(
        rig.state.players[&rig.player]
            .statistics
            .get_custom(mc_data::statistics::CustomStat::SleepInBed),
        1,
        "the player lay down in the same tick as the break"
    );
    assert_eq!(
        rig.state.world.block_at(head.x, head.y, head.z),
        Some(air),
        "the break of the bed head is accepted in the tick the player lies down"
    );
    rig.run(1);
    assert_eq!(
        rig.state.world.block_at(head.x, head.y, head.z),
        Some(air),
        "the mirror never restores a broken bed"
    );
    assert!(
        rig.state.sleepers.is_empty(),
        "a sleeper whose bed is gone is awake"
    );
}

/// The same in the tick the property would clear: the player is already up, the
/// mirror wants to write `occupied=false`, and a break of that bed says no.
#[test]
fn a_bed_broken_when_the_property_clears_is_not_restored() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let head = rig.head;
    assert!(bed_occupied(&rig.state, head), "the sleeper's bed is taken");
    crate::sleep::wake(&mut rig.state, rig.player);
    crate::tick::mining_tests::ready_to_finish(&mut rig.state, ConnectionId(1), head);
    let air = rig.state.registry.states.air;
    let _ = run_tick(
        &mut rig.state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: head,
            action: mc_domain::DigAction::Finish,
            face: 0,
            sequence: 1,
        }],
    );
    assert_eq!(
        rig.state.world.block_at(head.x, head.y, head.z),
        Some(air),
        "the break wins over the mirror's clear"
    );
    rig.run(1);
    assert_eq!(
        rig.state.world.block_at(head.x, head.y, head.z),
        Some(air),
        "the bed stays broken"
    );
}

/// No sleeper and no occupied cell: the mirror returns before building its per-tick set, and it
/// writes nothing (review wave2-8 m8). Appended at the end so the two proving assertions above
/// keep the lines the bed row names.
#[test]
fn a_world_with_nothing_asleep_writes_no_bed_state() {
    let mut rig = Rig::new();
    assert!(rig.state.occupied_beds.is_empty());
    rig.run(1);
    assert!(rig.state.occupied_beds.is_empty());
    assert!(
        rig.state.merge_block_writes.is_empty(),
        "no bed write without a sleeper"
    );
    assert!(!bed_occupied(&rig.state, rig.head), "the bed stays free");
}

/// A settled sleeper's bed is not rewritten on the next tick. Hydration runs on
/// every storage-revision bump (a chunk's own bed write re-revisions it), so
/// seeding both halves made `previous = {head, foot}` against
/// `wanted = {head}`: the mirror cleared both halves and set them again, four
/// block changes to clients and the WAL per tick. The derived set keys by the
/// head cell (`Sleeper::bed`, a resident's `home`), so the seed must name it.
#[test]
fn a_sleepers_bed_is_not_rewritten_on_the_next_tick() {
    let mut rig = Rig::new();
    rig.state.day_time = NIGHT;
    rig.use_bed(1);
    let (foot, head) = (rig.foot, rig.head);
    assert!(bed_occupied(&rig.state, head), "the bed is taken");
    let output = run_tick(&mut rig.state, &[]).0;
    let bed_writes: Vec<_> = output
        .changes
        .blocks
        .iter()
        .filter(|change| change.position == foot || change.position == head)
        .collect();
    assert!(
        bed_writes.is_empty(),
        "a settled sleeper's bed is not rewritten: {bed_writes:?}"
    );
    assert!(
        rig.state
            .merge_block_writes
            .iter()
            .all(|(pos, _)| *pos != foot && *pos != head),
        "no staged bed write: {:?}",
        rig.state.merge_block_writes
    );
}
