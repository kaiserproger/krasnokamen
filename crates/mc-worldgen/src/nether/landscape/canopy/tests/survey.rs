//! Small rendered-world scouting aid. Report only views with dry feet and
//! open, sampled sightlines in the generated blocks, not in noise estimates.
use super::*;

#[test]
fn canopy_field_survey() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let data = Arc::new(mc_data::load(&root).unwrap());
    let tags = Arc::new(mc_data::tags::load(&root, &data).unwrap());
    let mut heights = [const { Vec::new() }; 4];
    let mut widths = [const { Vec::new() }; 4];
    let mut lights = [const { Vec::new() }; 4];
    let mut n = 0;
    let mut totals = [0; 7];
    let mut density = Vec::new();
    for seed in [1234, 81] {
        let mut cameras = [0; 4];
        let mut complete = [0; 4];
        let mut g = generator(seed);
        let tags = Arc::new(crate::vanilla_features::CacheTags::new(
            g.registry.clone(),
            data.clone(),
            tags.clone(),
        ));
        g.load_vanilla_worldgen(&root, tags).unwrap();
        for (i, biome) in [1, 2, 0, 3, 4, 1, 2, 0].into_iter().enumerate() {
            // Keep the actual fossils of soul sand valleys. Their spacing of
            // two chunks makes a 3x3 region with no fossil starts unrepresentative.
            // Exclude buildings whose own lights/wood would contaminate the census.
            let pos = (0..16)
                .map(|j| region(&g, biome, i as i32 * 97 + j * 13))
                .find(|pos| {
                    g.structure_sites_in_region((pos.x - 6, pos.z - 6), (pos.x + 6, pos.z + 6))
                        .iter()
                        .all(|site| {
                            let distance = (site.start_chunk.0 - pos.x)
                                .abs()
                                .max((site.start_chunk.1 - pos.z).abs());
                            site.structure.path() == "nether_fossil"
                                || (!matches!(
                                    site.structure.path(),
                                    "fortress" | "bastion_remnant"
                                ) && distance > 3)
                        })
                })
                .expect("open wilderness outside buildings");
            let chunks = grove(&g, pos, false);
            let p = &g.palette;
            n += chunks.len();
            let mut region_counts = [0; 4];
            for chunk in chunks.values() {
                let mut blocks = [0; 7];
                for x in 0..16 {
                    for z in 0..16 {
                        for y in 32..123 {
                            let b = chunk.get_block(x, y, z).unwrap();
                            if b == g.air || b == g.netherrack {
                                continue;
                            }
                            blocks[0] += usize::from(b == p.glowstone);
                            blocks[1] += usize::from(b == p.shroomlight);
                            blocks[2] += usize::from(p.stems.contains(&b) || b == p.lantern_wood);
                            blocks[3] += usize::from(p.wart.contains(&b));
                            blocks[4] += usize::from(
                                p.roots.contains(&b) || p.fungi.contains(&b) || b == p.sprouts,
                            );
                            for k in 0..2 {
                                blocks[5 + k] +=
                                    usize::from([p.vines[k], p.vine_bodies[k]].contains(&b));
                            }
                        }
                    }
                }
                density.push(blocks[0] + blocks[1]);
                for (total, count) in totals.iter_mut().zip(blocks) {
                    *total += count;
                }
            }
            for c in components(&g, &chunks) {
                let (kind, root) = classify(&g, &chunks, &c);
                let span = |axis: fn(Point) -> i32| {
                    let values = c.keys().copied().map(axis);
                    values.clone().max().unwrap() - values.min().unwrap() + 1
                };
                let h = span(|p| p.1);
                let w = span(|p| p.0).max(span(|p| p.2));
                let light = c
                    .values()
                    .filter(|&&b| [p.glowstone, p.shroomlight].contains(&b))
                    .count();
                heights[kind].push(h as usize);
                widths[kind].push(w as usize);
                lights[kind].push(light);
                region_counts[kind] += 1;
                complete[kind] += 1;
                if cameras[kind] < 3
                    && (5..=9).contains(&w)
                    && h <= 14
                    && let Some(view) = camera(&g, &chunks, &c, root, kind)
                {
                    eprintln!(
                        "view kind={kind} seed={seed} first={root:?} h={h} w={w} lights={light} {view}"
                    );
                    cameras[kind] += 1;
                }
            }
            eprintln!("seed={seed} biome={biome} centre={pos:?} complete={region_counts:?}");
        }
        eprintln!("seed={seed} complete={complete:?} dry views={cameras:?}");
        assert!(
            complete[2] >= 6 && complete[3] >= 10,
            "rare lights on {seed}: {complete:?}"
        );
        assert!(
            cameras.iter().all(|&count| count > 0),
            "seed={seed} views {cameras:?}"
        );
    }
    eprintln!("chunks={n} glow/shroom/wood/wart/cover/weeping/twisting={totals:?}");
    eprintln!(
        "emitters per chunk min/median/p95/max={:?}",
        spread(&mut density)
    );
    for k in 0..4 {
        eprintln!(
            "kind={k} n={} min/median/p95/max height={:?} width={:?} lamps={:?}",
            heights[k].len(),
            spread(&mut heights[k]),
            spread(&mut widths[k]),
            spread(&mut lights[k])
        );
    }
}

fn spread(values: &mut [usize]) -> [usize; 4] {
    values.sort_unstable();
    let end = values.len() - 1;
    [
        values[0],
        values[end / 2],
        values[end * 95 / 100],
        values[end],
    ]
}

fn camera(
    g: &NetherGenerator,
    chunks: &Grove,
    c: &Component,
    (x, y, z): Point,
    kind: usize,
) -> Option<String> {
    let p = &g.palette;
    let highest = c.keys().map(|p| p.1).max()?;
    let lowest = c.keys().map(|p| p.1).min()?;
    let mut best = None;
    let mut score = 0;
    for dx in -14..=14 {
        for dz in -14..=14 {
            if !(81..=196).contains(&(dx * dx + dz * dz)) {
                continue;
            }
            let (cx, cz) = (x + dx, z + dz);
            for feet in (lowest - 10).max(34)..=lowest + 3 {
                let Some(base) = at(chunks, (cx, feet - 1, cz)) else {
                    continue;
                };
                let dry = [g.netherrack, p.basalt, p.soul_soil, p.blackstone];
                if !(p.nylium.contains(&base) || dry.contains(&base))
                    || !(0..3).all(|d| at(chunks, (cx, feet + d, cz)) == Some(g.air))
                {
                    continue;
                }
                let eye = feet as f64 + 1.62;
                let clear = |&(tx, ty, tz): &Point| {
                    (1..48).all(|i| {
                        let t = f64::from(i) / 48.0;
                        let pt = (
                            (cx as f64 + 0.5 + f64::from(tx - cx) * t).floor() as i32,
                            (eye + (ty as f64 + 0.5 - eye) * t).floor() as i32,
                            (cz as f64 + 0.5 + f64::from(tz - cz) * t).floor() as i32,
                        );
                        c.contains_key(&pt) || at(chunks, pt) == Some(g.air)
                    })
                };
                if !clear(&(x, y, z)) {
                    continue;
                }
                let visible = c.keys().filter(|pt| clear(pt)).count();
                if visible * 10 < c.len() * 9 || visible <= score {
                    continue;
                }
                score = visible;
                let yaw = (dx as f64).atan2(-f64::from(dz)).to_degrees();
                let middle = (lowest + highest + 1) as f64 / 2.0;
                let pitch = (eye - middle)
                    .atan2(f64::from(dx * dx + dz * dz).sqrt())
                    .to_degrees();
                best = Some(format!(
                    "feet={:.1},{feet},{:.1} yaw={yaw:.1} pitch={pitch:.1} clear={visible}/{}",
                    cx as f64 + 0.5,
                    cz as f64 + 0.5,
                    c.len()
                ));
                if visible == c.len() && (kind == 3 || feet <= y + 1) {
                    return best;
                }
            }
        }
    }
    best
}
