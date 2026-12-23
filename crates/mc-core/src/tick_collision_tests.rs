use super::*;
use mc_physics::{Aabb, BlockCollisionBox, BlockSampler, Vec3, resolve_collision_displacement};

fn compare_swept_step(
    world: &crate::world::ChunkWorld,
    registry: &CoreRegistry,
    body: mc_physics::EntityBody,
    config: mc_physics::PhysicsConfig,
) -> mc_physics::StepResult {
    let worker = WorkerSampler {
        reader: &world.physics_reader(),
        registry,
    };
    let actual = mc_physics::step_entity(body, &worker, config);
    let stock = mc_physics::step_entity(body, &TickSampler { world, registry }, config);
    let bits = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
    assert_eq!(actual, stock, "{body:?}, {config:?}");
    assert_eq!(bits(actual.body.position), bits(stock.body.position));
    assert_eq!(bits(actual.body.velocity), bits(stock.body.velocity));
    actual
}

#[test]
fn swept_support_matches_every_shape_and_live_edits() {
    use mc_physics::{EntityBody, PhysicsConfig};
    let registry = CoreRegistry::load(None).unwrap();
    let mut world = crate::horde_bench::flat_world(&registry);
    world.ensure_blocking(
        &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
            .into_iter()
            .collect(),
    );
    let body = EntityBody {
        position: Vec3::new(8.5, 64.0, 8.5),
        velocity: Vec3::new(7.0, 0.0, -0.0),
        aabb: Aabb::COW,
        on_ground: true,
    };
    let config = PhysicsConfig::living_entity();
    let plane = |world: &crate::world::ChunkWorld, feet: f64| {
        let sampler = WorkerSampler {
            reader: &world.physics_reader(),
            registry: &registry,
        };
        sampler.fluid_height_at(8, 64, 8);
        sampler.supports_sweep([8, 62, 8], [9, 66, 8], feet, feet + 2.0 - 1e-7, 1024)
    };
    assert!(plane(&world, 64.0));
    let clear = compare_swept_step(&world, &registry, body, config);
    assert!(clear.body.position.x > body.position.x && clear.body.on_ground);
    for x in 8..=9 {
        world.set_block(x, 66, 8, registry.states.stone);
    }
    world.fold_overlay();
    assert!(plane(&world, 64.0), "flush ceiling over the swept strip");
    for height in [1.95, 2.0, 2.0 + 5e-8, 2.0 + 2e-7] {
        let tall = EntityBody {
            aabb: Aabb {
                height,
                ..body.aabb
            },
            ..body
        };
        compare_swept_step(&world, &registry, tall, config);
    }
    for x in 8..=9 {
        world.set_block(x, 66, 8, registry.states.air);
    }
    world.fold_overlay();
    world.set_block(9, 64, 8, registry.states.stone);
    assert!(!plane(&world, 64.0));
    let blocked = compare_swept_step(&world, &registry, body, config);
    assert!(blocked.horizontal_collision);
    world.fold_overlay();
    assert!(!plane(&world, 64.0));
    assert_eq!(compare_swept_step(&world, &registry, body, config), blocked);
    // Exercise actual oriented and waterlogged states rather than a material
    // approximation. Test each shape as a leading face and as lower support.
    for state in registry.blocks.states() {
        world.set_block(9, 64, 8, state.id.0);
        world.fold_overlay();
        compare_swept_step(&world, &registry, body, config);
        world.set_block(9, 64, 8, registry.states.air);
        world.set_block(9, 63, 8, state.id.0);
        world.fold_overlay();
        compare_swept_step(&world, &registry, body, config);
        world.set_block(9, 63, 8, registry.states.stone);
    }
    world.set_block(9, 63, 8, registry.states.air);
    world.fold_overlay();
    assert!(!plane(&world, 64.0));
    let slab = registry
        .collision_boxes
        .iter()
        .position(|boxes| {
            boxes.as_ref() == [BlockCollisionBox::from_sixteenths(0, 0, 0, 16, 8, 16).unwrap()]
        })
        .unwrap() as u32;
    for x in 8..=9 {
        world.set_block(x, 63, 8, slab);
    }
    world.fold_overlay();
    assert!(plane(&world, 63.5));
    assert!(!plane(&world, 63.5 + 5e-8));
    assert!(!plane(&world, 63.5 - 5e-8));
    for y in [63.5, 63.5 - 5e-8, 63.5 + 5e-8, 63.5 + 2e-7] {
        compare_swept_step(
            &world,
            &registry,
            EntityBody {
                position: Vec3::new(8.5, y, 8.5),
                ..body
            },
            config,
        );
    }
}

#[test]
fn swept_support_preserves_seams_and_trajectory_bits() {
    use mc_physics::{EntityBody, PhysicsConfig};
    let registry = CoreRegistry::load(None).unwrap();
    let mut world = crate::horde_bench::flat_world(&registry);
    world.ensure_blocking(
        &[(-1, -1), (-1, 0), (0, -1), (0, 0)]
            .into_iter()
            .map(|(x, z)| (mc_world::ChunkPos { x, z }, 0))
            .collect(),
    );
    let config = PhysicsConfig {
        gravity: 0.0,
        tick_seconds: 1.0,
        air_drag: 1.0,
        water_buoyancy: 0.0,
        ..PhysicsConfig::default()
    };
    let start = EntityBody {
        position: Vec3::new(-8.0, 64.0, -8.0),
        velocity: Vec3::new(0.25, -0.08, -0.0),
        aabb: Aabb::COW,
        on_ground: true,
    };
    for id in 0..registry.entity_types.len() as u32 {
        let name = registry.entity_types.name_of(id).unwrap();
        let dims = registry.entity_types.facts_of(name).unwrap().dimensions;
        let aabb = Aabb {
            half_width: dims.half_width(),
            height: dims.height,
        };
        for x in [-8.0, -aabb.half_width, 0.0, 16.0 - aabb.half_width, 16.0] {
            compare_swept_step(
                &world,
                &registry,
                EntityBody {
                    aabb,
                    position: Vec3::new(x, 64.0, x),
                    ..start
                },
                config,
            );
        }
    }
    for dy in [-1e-13, -1e-12, -2e-12, -5e-8, -1e-7, -2e-7, -0.6, -0.61] {
        for on_ground in [false, true] {
            for (step_height, stop_on_solid) in [(0.0, false), (0.6, true), (0.6, false)] {
                let result = compare_swept_step(
                    &world,
                    &registry,
                    EntityBody {
                        velocity: Vec3::new(-0.0, dy, -0.25),
                        on_ground,
                        ..start
                    },
                    PhysicsConfig {
                        step_height,
                        stop_on_solid,
                        ..config
                    },
                );
                if !stop_on_solid && dy == -1e-12 {
                    assert!(!result.body.on_ground);
                    assert_eq!(result.body.velocity.y.to_bits(), dy.to_bits());
                }
            }
        }
    }
    // Carry each result forward across a loaded seam, water and a missing column.
    world.set_block(3, 64, -8, registry.states.water);
    world.fold_overlay();
    let mut row = start;
    let mut wet = false;
    for _ in 0..128 {
        row.velocity = start.velocity;
        let step = compare_swept_step(&world, &registry, row, config);
        wet |= step.in_fluid;
        row = step.body;
    }
    assert!(wet && row.position.x > 15.0 && row.position.x < 16.0);
}

#[test]
fn dense_boxes_match_every_recorded_vanilla_state() {
    let registry = CoreRegistry::load(None).expect("registry");
    let shapes = mc_data::collision_shapes::vanilla_collision_shapes();
    let mut world = crate::horde_bench::flat_world(&registry);
    world.ensure_blocking(
        &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
            .into_iter()
            .collect(),
    );
    for state in registry.blocks.states() {
        let Some(shape) = shapes.get_for_state(state.id.0, &state.block.id, &state.properties)
        else {
            continue;
        };
        let expected: Vec<_> = shape.iter().map(|b| b.coordinates()).collect();
        world.set_block(0, 0, 0, state.id.0);
        let sampler = WorkerSampler {
            reader: &world.physics_reader(),
            registry: &registry,
        };
        let mut actual = Vec::new();
        sampler.collision_boxes_at(0, 0, 0, &mut |b| actual.push(b.coordinates()));
        assert_eq!(
            actual, expected,
            "{} {:?}",
            state.block.id, state.properties
        );
    }
}

#[test]
fn fence_support_is_found_below_body_and_missing_chunks_block() {
    let registry = CoreRegistry::load(None).expect("registry");
    let fence = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:oak_fence").expect("id"))
        .expect("fence")
        .default
        .0;
    let mut world = crate::horde_bench::flat_world(&registry);
    let absent = WorkerSampler {
        reader: &world.physics_reader(),
        registry: &registry,
    };
    let mut boxes = Vec::new();
    absent.collision_boxes_at(0, 0, 0, &mut |b| boxes.push(b));
    assert_eq!(boxes, [BlockCollisionBox::FULL_BLOCK]);

    world.ensure_blocking(
        &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
            .into_iter()
            .collect(),
    );
    world.set_block(0, 100, 0, fence);
    let sampler = WorkerSampler {
        reader: &world.physics_reader(),
        registry: &registry,
    };
    assert!(sampler.max_collision_box_y() >= 24);
    let resolved = resolve_collision_displacement(
        &sampler,
        Vec3::new(0.5, 101.6, 0.5),
        Aabb {
            half_width: 0.3,
            height: 1.8,
        },
        Vec3::new(0.0, -0.2, 0.0),
        false,
        0.0,
    )
    .expect("resolved");
    assert!((101.6 + resolved.delta.y - 101.5).abs() < 1.0e-12);
    assert!(resolved.grounded);
}

#[test]
fn dry_section_does_not_hide_water_in_a_neighbour_or_pending_edit() {
    let registry = CoreRegistry::load(None).expect("registry");
    let mut world = crate::horde_bench::flat_world(&registry);
    world.ensure_blocking(
        &[(-1, -1), (0, -1), (-1, 0), (0, 0)]
            .into_iter()
            .map(|(x, z)| (mc_world::ChunkPos { x, z }, 0))
            .collect(),
    );
    let body = mc_physics::EntityBody {
        position: Vec3::new(-2.0, 100.0, -2.0),
        aabb: Aabb {
            half_width: 0.3,
            height: 1.8,
        },
        velocity: Vec3::ZERO,
        on_ground: false,
    };
    let dry = WorkerSampler {
        reader: &world.physics_reader(),
        registry: &registry,
    };
    assert!(!mc_physics::body_overlaps_fluid(body, &dry));
    assert!(dry.remaining_fluid_cells_dry([-3, 100, -3], [-2, 101, -2]));
    assert_eq!(dry.fluid_height_at(16, 100, -3), 0.0);
    assert!(!dry.remaining_fluid_cells_dry([16, 100, -3], [16, 101, -2]));

    // Cross each boundary alone: checking any two axes is insufficient.
    for (position, (x, y, z)) in [
        (Vec3::new(0.0, 100.0, -2.0), (0, 100, -2)),
        (Vec3::new(-2.0, 100.0, 0.0), (-2, 100, 0)),
        (Vec3::new(-2.0, 111.0, -2.0), (-2, 112, -2)),
        (Vec3::new(0.0, 111.0, 0.0), (0, 112, 0)),
    ] {
        world.set_block(x, y, z, registry.states.water);
        world.fold_overlay();
        let sampler = WorkerSampler {
            reader: &world.physics_reader(),
            registry: &registry,
        };
        let crossing = mc_physics::EntityBody { position, ..body };
        assert!(mc_physics::body_overlaps_fluid(crossing, &sampler));
        assert!(mc_physics::fluid_reaches_swim_threshold(crossing, &sampler));
        world.set_block(x, y, z, registry.states.air);
        world.fold_overlay();
    }
    world.set_block(-2, 101, -2, registry.states.water);
    for folded in [false, true] {
        if folded {
            world.fold_overlay();
        }
        let sampler = WorkerSampler {
            reader: &world.physics_reader(),
            registry: &registry,
        };
        assert!(mc_physics::body_overlaps_fluid(body, &sampler));
        assert!(mc_physics::fluid_reaches_swim_threshold(body, &sampler));
    }
}

#[test]
fn a_pending_support_edit_leaves_only_an_unusable_rim() {
    use mc_physics::{EntityBody, PhysicsConfig, step_entity};
    let registry = CoreRegistry::load(None).expect("registry");
    let mut world = crate::horde_bench::flat_world(&registry);
    world.ensure_blocking(
        &[(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
            .into_iter()
            .collect(),
    );
    world.set_block(8, 100, 8, registry.states.stone);
    world.set_block(9, 100, 8, registry.states.stone);
    world.fold_overlay();
    let step = |world: &crate::world::ChunkWorld, overlap: f64| {
        let body = EntityBody {
            position: Vec3::new(9.3 - overlap, 101.0, 8.5),
            velocity: Vec3::ZERO,
            aabb: Aabb {
                half_width: 0.3,
                height: 1.8,
            },
            on_ground: true,
        };
        step_entity(
            body,
            &TickSampler {
                world,
                registry: &registry,
            },
            PhysicsConfig::living_entity(),
        )
        .body
    };
    assert!(step(&world, 5e-8).on_ground);
    world.set_block(9, 100, 8, registry.states.air);
    let falling = step(&world, 5e-8);
    assert!(
        falling.position.y < 101.0 && falling.velocity.y < 0.0 && !falling.on_ground,
        "{falling:?}"
    );
    assert!(step(&world, 2e-7).on_ground);
    world.fold_overlay();
    assert_eq!(step(&world, 5e-8), falling);
}
