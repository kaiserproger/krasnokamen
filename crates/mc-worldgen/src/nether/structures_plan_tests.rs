use super::*;
use crate::nether::content_tests::generator;
use mc_world::structure_starts::{NativeStart, native_bounds, read};

#[test]
fn fossil_loses_its_whole_stamp_to_the_citadel_including_locate_and_reservations() {
    // Keep the seed and terrain fixed in the contested and isolated worlds.
    let mut g = crate::nether::content_tests::loaded_generator();
    let at = ChunkPos { x: 40, z: 14 };
    let castle = ChunkPos { x: 40, z: 15 };
    let target = id("minecraft:nether_fossil");
    let targets = std::slice::from_ref(&target);
    let cell = (at.x, at.z);
    assert_eq!(g.structure_candidates_in_ring(targets, cell, 0), [at]);
    let mut raw = Vec::new();
    let window = Window {
        min: cell,
        max: cell,
        physical: false,
    };
    g.gather(
        Scan {
            window,
            previous: None,
        },
        false,
        &mut raw,
    );
    let fossil = raw.iter().find(|s| s.site.structure == target).unwrap();
    let Body::Stamp(stamp, hash, air) = fossil.body else {
        panic!("missing fossil stamp")
    };
    let mut isolated = Chunk::empty_with_geometry(at, g.air, g.biomes[0].clone(), g.geometry);
    stamp.write(&mut isolated, fossil.site.position, hash, air);
    // The gate and the unopposed fossil both write (645,64,232).
    let block = |chunk: &Chunk| {
        g.registry
            .by_id(chunk.get_block(5, 64, 8).unwrap())
            .unwrap()
            .block
            .id
            .path()
    };
    assert_eq!(block(&isolated), "bone_block");
    let chunk = g.generate(at);
    assert_eq!(block(&chunk), "nether_bricks");
    assert!(NetherGenerator::citadel_owners(&chunk).any(|pos| pos == castle));
    assert!(g.structure_sites_at(targets, at).is_empty());
    assert!(
        !g.structure_sites_in_region((38, 12), (42, 16))
            .contains(&fossil.site)
    );
    assert!(
        !read(&chunk.extras, at, false)
            .unwrap()
            .contains(&fossil.site)
    );
    assert!(!g.structure_plan(at).reservations().contains(&fossil.rect()));
    let mut neighbours = std::collections::HashMap::new();
    for b in &stamp.blocks {
        let x = fossil.site.position.x + b.pos[0];
        let z = fossil.site.position.z + b.pos[2];
        let y = fossil.site.position.y + b.pos[1];
        let part = ChunkPos {
            x: x.div_euclid(16),
            z: z.div_euclid(16),
        };
        let c = if part == at {
            &chunk
        } else {
            neighbours.entry(part).or_insert_with(|| g.generate(part))
        };
        assert_ne!(
            c.get_block(x.rem_euclid(16) as u8, y, z.rem_euclid(16) as u8),
            Some(b.state)
        );
    }
    // Move only the competing placement grid. The real winner and its
    // metadata must return, not just the result of writing a stamp by hand.
    let site = fossil.site.clone();
    let rect = fossil.rect();
    // A shift of one replaces the castle with another at (38,13) over the fossil.
    g.structures.as_mut().unwrap().complexes.salt += 2;
    assert!(
        g.structure_sites_at(&[id("minecraft:fortress")], castle)
            .is_empty()
    );
    assert_eq!(
        g.structure_sites_at(targets, at).as_slice(),
        std::slice::from_ref(&site)
    );
    assert!(g.structure_plan(at).reservations().contains(&rect));
    let free = g.generate(at);
    assert_eq!(block(&free), "bone_block");
    assert!(read(&free.extras, at, false).unwrap().contains(&site));
}

#[test]
fn reservations_match_saved_bounds_and_include_only_the_eight_block_halo() {
    let g = generator();
    let owner = ChunkPos { x: 17, z: -10 };
    let chunk = g.generate(owner);
    let NativeStart::Bounds(saved) =
        native_bounds(&chunk.extras, owner, "minecraft:fortress").unwrap()
    else {
        panic!("missing citadel")
    };
    let rect = ([saved.min.x, saved.min.z], [saved.max.x, saved.max.z]);
    assert_eq!(rect, ([245, -191], [312, -120]));
    // The near edge of (17,-7) is z=-112. It sees no masonry, but must
    // reserve the original, uninflated box exactly eight blocks away.
    for (x, z, reaches) in [
        (17, -7, true),
        (14, -10, true),
        (17, -6, false),
        (13, -10, false),
    ] {
        let pos = ChunkPos { x, z };
        let plan = g.structure_plan(pos);
        let found = plan.reservations().iter().filter(|r| **r == rect).count();
        assert_eq!(found, usize::from(reaches), "{pos:?}");
        assert!(
            NetherGenerator::citadel_owners(&g.generate(pos))
                .next()
                .is_none()
        );
    }
    for name in [
        "fortress",
        "bastion_remnant",
        "nether_fossil",
        "ruined_portal_nether",
    ] {
        let target = id(&format!("minecraft:{name}"));
        let targets = std::slice::from_ref(&target);
        let site = (0..=10)
            .flat_map(|r| g.structure_candidates_in_ring(targets, (0, 0), r))
            .find_map(|at| g.structure_sites_at(targets, at).pop())
            .unwrap();
        let pos = ChunkPos {
            x: site.start_chunk.0,
            z: site.start_chunk.1,
        };
        let c = g.generate(pos);
        let NativeStart::Bounds(bounds) = native_bounds(&c.extras, pos, target.as_str()).unwrap()
        else {
            panic!("missing {name}")
        };
        assert_eq!(bounds.anchor, site.position);
        let rect = ([bounds.min.x, bounds.min.z], [bounds.max.x, bounds.max.z]);
        assert!(
            g.structure_plan(pos).reservations().contains(&rect),
            "{site:?}"
        );
        eprintln!("{name} owner={pos:?} reserved={rect:?}");
    }
}

#[test]
fn a_generated_citadel_keeps_its_open_columns_clear_of_natural_decoration() {
    let g = generator();
    let owner = ChunkPos { x: 17, z: -10 };
    let origin = g.generate(owner);
    let NativeStart::Bounds(bounds) =
        native_bounds(&origin.extras, owner, "minecraft:fortress").unwrap()
    else {
        panic!("missing citadel");
    };
    let mut prevented = 0;
    // The same selected masonry in all three columns: bare terrain, a
    // competing unreserved canopy/ground pass, and actual full generation.
    // Changes erased by the masonry itself do not count as protection.
    for cx in bounds.min.x.div_euclid(16)..=bounds.max.x.div_euclid(16) {
        for cz in bounds.min.z.div_euclid(16)..=bounds.max.z.div_euclid(16) {
            let pos = ChunkPos { x: cx, z: cz };
            let mut bare = Chunk::empty_with_geometry(pos, g.air, g.biomes[0].clone(), g.geometry);
            bare.has_skylight = false;
            g.fill_landscape(&mut bare);
            g.apply_ores(&mut bare);
            let mut unreserved = bare.clone();
            g.decorate_reserved(&mut unreserved, &[]);
            g.structure_plan(pos).write(g, &mut bare);
            g.structure_plan(pos).write(g, &mut unreserved);
            let full = g.generate(pos);
            for x in 0..16u8 {
                let wx = cx * 16 + i32::from(x);
                if !(bounds.min.x..=bounds.max.x).contains(&wx) {
                    continue;
                }
                for z in 0..16u8 {
                    let wz = cz * 16 + i32::from(z);
                    if !(bounds.min.z..=bounds.max.z).contains(&wz) {
                        continue;
                    }
                    for y in 30..124 {
                        let terrain = bare.get_block(x, y, z);
                        assert_eq!(
                            full.get_block(x, y, z),
                            terrain,
                            "decoration inside the citadel at {wx},{y},{wz}"
                        );
                        prevented += usize::from(unreserved.get_block(x, y, z) != terrain);
                    }
                }
            }
        }
    }
    assert!(prevented > 0, "no competing decoration in this region");
    eprintln!("citadel {owner:?}: excluded {prevented} competing blocks");
}
