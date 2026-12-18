use super::{Masonry, Plan};
use crate::nether::NetherGenerator;
use mc_world::{BlockPos, BlockRegistry, Chunk, ChunkGenerator, ChunkPos};
use std::collections::HashMap;
use std::sync::Arc;

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn covered_stairs_have_a_continuous_roof_at_every_riser() {
    check_roofs(crate::nether::content_tests::generator(), 14, 8);
    check_roofs(&crate::nether::content_tests::loaded_with_seed(81), 10, 9);
}

fn check_roofs(g: &NetherGenerator, cx: i32, cz: i32) {
    let plan = Plan::new(g.seed, cx, cz);
    let mut chunks = HashMap::new();
    let mut masonry = |pos: BlockPos| {
        let key = ChunkPos {
            x: pos.x.div_euclid(16),
            z: pos.z.div_euclid(16),
        };
        let chunk = chunks.entry(key).or_insert_with(|| g.generate(key));
        let block = chunk
            .get_block(
                pos.x.rem_euclid(16) as u8,
                pos.y,
                pos.z.rem_euclid(16) as u8,
            )
            .unwrap();
        matches!(
            g.registry.by_id(block).unwrap().block.id.path(),
            "nether_bricks" | "red_nether_bricks" | "chiseled_nether_bricks"
        )
    };
    let mut risers = 0;
    for span in plan.spans.iter().filter(|s| s.covered) {
        for run in span.runs() {
            let super::Part::Run {
                step, start, end, ..
            } = run
            else {
                unreachable!()
            };
            for along in start..=end {
                for across in -2..=2 {
                    let roof = plan.world(span.point(along, across, span.y + step + 6));
                    assert!(masonry(roof), "missing roof at {roof:?}");
                    if step > 0 && along == start {
                        risers += 1;
                        assert!(
                            masonry(BlockPos {
                                y: roof.y - 1,
                                ..roof
                            }),
                            "open roof riser {roof:?}"
                        );
                    }
                }
            }
        }
    }
    assert!(risers > 0);
    for room in plan.rooms {
        use super::Hall;
        if !matches!(
            room.hall,
            Hall::Gate | Hall::Treasury | Hall::Barbican | Hall::Cloister
        ) {
            continue;
        }
        for x in -room.r..=room.r {
            for z in -room.r..=room.r {
                let pos = |h| plan.world([room.x + x, room.y + h, room.z + z]);
                let top = (6..=room.height)
                    .rev()
                    .find(|&h| masonry(pos(h)))
                    .unwrap_or_else(|| panic!("missing vault over {:?}", pos(0)));
                if x.abs().max(z.abs()) == room.r {
                    assert!(
                        (6..=top).all(|h| masonry(pos(h))),
                        "daylight above lintel at {:?}",
                        pos(6)
                    );
                }
                if room.hall == Hall::Treasury && x.abs() == 2 && z.abs() == 2 {
                    assert!(
                        (1..=top).all(|h| masonry(pos(h))),
                        "detached vault at {:?}",
                        pos(0)
                    );
                }
            }
        }
    }
}

#[test]
fn legacy_cross_and_citadel_have_distinct_start_and_link_authority() {
    use mc_nbt::Tag;
    use mc_world::structure_starts::{NativeBounds, NativeStart, insert, native_bounds};

    let owner = ChunkPos { x: 17, z: -10 };
    let (bounds, pieces) = NetherGenerator::citadel_geometry(1234, owner);
    let site = Plan::site(owner.x, owner.z);
    let old = NativeBounds {
        anchor: site.position,
        min: BlockPos {
            x: 248,
            y: 30,
            z: -184,
        },
        max: BlockPos {
            x: 312,
            y: 71,
            z: -120,
        },
    };
    let registry = Arc::new(
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap(),
    );
    let g = NetherGenerator::new(1234, registry);
    let mut saved = Chunk::empty_with_geometry(owner, g.air, g.biomes[0].clone(), g.geometry);
    insert(&mut saved, &site, old.min, old.max);
    let parsed = native_bounds(&saved.extras, owner, "minecraft:fortress").unwrap();
    assert_eq!(parsed, NativeStart::Bounds(old));
    assert_ne!(parsed, NativeStart::Bounds(bounds));
    assert_eq!(old.anchor, bounds.anchor);
    assert!(NetherGenerator::legacy_fortress_piece(-14, 64, 0));
    assert!(!NetherGenerator::legacy_fortress_piece(-14, 61, 0));
    assert!(!NetherGenerator::legacy_fortress_piece(14, 65, 14));
    assert!(!pieces.iter().any(|(a, b)| {
        (a.x..=b.x).contains(&266) && (a.y..=b.y).contains(&64) && (a.z..=b.z).contains(&-152)
    }));

    let mut child = Chunk::empty_with_geometry(
        ChunkPos { x: 16, z: -10 },
        g.air,
        g.biomes[0].clone(),
        g.geometry,
    );
    let link = |key: &str, values| (key.into(), Tag::IntArray(values));
    let cross = link("KrasnokamenFortressCross", vec![17, -10]);
    let new = link("KrasnokamenFortressCitadel", vec![17, -10]);
    child
        .extras
        .push(("structures".into(), Tag::Compound(vec![cross.clone()])));
    assert!(NetherGenerator::legacy_fortress_owners(&child).eq([owner]));
    assert!(NetherGenerator::citadel_owners(&child).next().is_none());
    for fields in [
        vec![new, cross],
        vec![link("KrasnokamenFortressCitadel", vec![17, -10, 17, -10])],
        vec![link("KrasnokamenFortressCitadel", vec![17, -10, 17])],
        vec![link("KrasnokamenFortressCitadel", vec![16, -10])],
        vec![link("KrasnokamenFortressCitadel", vec![19, -10])],
    ] {
        child.extras[0].1 = Tag::Compound(fields);
        assert!(
            NetherGenerator::legacy_fortress_owners(&child)
                .next()
                .is_none()
        );
        assert!(NetherGenerator::citadel_owners(&child).next().is_none());
    }
}

#[test]
fn fortress_spawn_volumes_follow_masonry_but_not_piers_or_voids() {
    // Render into air so every emitted voxel can be attributed to the builder.
    // This is also the field with a competing fossil in the content test.
    let registry = Arc::new(
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap(),
    );
    let masonry = Masonry::load(&registry).unwrap();
    let g = NetherGenerator::new(1234, registry);
    let (cx, cz) = (17, -10);
    let plan = Plan::new(g.seed, cx, cz);
    let (min, max) = plan.bounds();
    let mut volumes = HashMap::new();
    for (lo, hi) in plan.pieces() {
        for x in lo.x..=hi.x {
            for z in lo.z..=hi.z {
                assert!(volumes.insert((x, z), (lo.y, hi.y)).is_none());
            }
        }
    }
    let mut included = 0;
    let mut excluded = 0;
    let mut seen_min = max;
    let mut seen_max = min;
    for x in cx - Plan::CHUNK_RADIUS..=cx + Plan::CHUNK_RADIUS {
        for z in cz - Plan::CHUNK_RADIUS..=cz + Plan::CHUNK_RADIUS {
            let mut c = Chunk::empty_with_geometry(
                ChunkPos { x, z },
                g.air,
                g.biomes[0].clone(),
                g.geometry,
            );
            masonry.write(&g, &mut c, &plan);
            for i in 0..16 {
                for j in 0..16 {
                    let (wx, wz) = (x * 16 + i32::from(i), z * 16 + i32::from(j));
                    let volume = volumes.remove(&(wx, wz));
                    let block = |y| c.get_block(i, y, j).unwrap();
                    for y in 1..123 {
                        if block(y) == g.air {
                            continue;
                        }
                        let (_, roof) = volume.expect("builder escaped horizontal spawn footprint");
                        assert!(y <= roof);
                        seen_min.x = seen_min.x.min(wx);
                        seen_min.y = seen_min.y.min(y);
                        seen_min.z = seen_min.z.min(wz);
                        seen_max.x = seen_max.x.max(wx);
                        seen_max.y = seen_max.y.max(y);
                        seen_max.z = seen_max.z.max(wz);
                    }
                    if let Some((deck, _)) = volume {
                        assert_ne!(block(deck), g.air);
                        assert_ne!(block(deck - 2), g.air);
                        included += 1;
                    } else if (min.x..=max.x).contains(&wx) && (min.z..=max.z).contains(&wz) {
                        excluded += 1;
                    }
                    if (wx, wz) == (266, -152) {
                        let support = BlockPos {
                            x: wx,
                            y: 64,
                            z: wz,
                        };
                        assert_eq!(
                            g.registry.by_id(block(support.y)).unwrap().block.id.path(),
                            "nether_bricks"
                        );
                        assert!(volume.unwrap().0 > support.y, "pier counted as a walkway");
                    }
                }
            }
        }
    }
    assert_eq!((seen_min, seen_max), (min, max));
    assert!(volumes.is_empty(), "fortress escaped generation radius");
    assert!(included > 0 && excluded > 0, "full BB is not a spawn piece");
    eprintln!(
        "fortress only: seed=1234 start=17,-10 columns={included} internal_voids={excluded} BB={min:?}..{max:?}"
    );
}
