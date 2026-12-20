use super::*;

// Each roofed U has its own full submerged crossing. The inlet itself is
// interior, so the normal boundary scan can only see two equal full cells.
fn head(i: i32) -> BlockPos {
    BlockPos {
        x: 14,
        y: Y - 4 * (i / 6),
        z: 3 + 2 * (i % 6),
    }
}

fn outlet(i: i32, x: i32) -> BlockPos {
    BlockPos { x, ..head(i) }
}

fn sleeping(n: i32, end: i32) -> TickState {
    let mut s = flat();
    let b = s.registry.states;
    for i in 0..n {
        let p = head(i);
        for x in p.x - 1..=end + 1 {
            for z in p.z - 1..=p.z + 1 {
                for dy in -2..=2 {
                    let id = if z == p.z
                        && ((dy == -1 && (p.x..=end).contains(&x)) || (dy == 0 && x == p.x))
                    {
                        b.water
                    } else if z == p.z
                        && ((dy == 0 && x == end) || (dy == 1 && (x == p.x || x == end)))
                    {
                        b.air
                    } else {
                        b.stone
                    };
                    s.world.set_block(x, p.y + dy, z, id);
                }
            }
        }
    }
    s.world.fold_overlay();
    let far = end.div_euclid(16);
    s.tickets.remove(&format!("test:bed_{far}_0"));
    s.refresh_active_chunks(s.tick);
    // Give ordinary hydration time to register the missing seam before
    // any pressure search. No interior source is scheduled by this scan.
    run(&mut s, 8);
    assert!(!s.world.is_block_active(far, 0));
    assert!(s.fluid_ticks.image().due.is_empty());
    let id = mc_data::Identifier::parse("minecraft:water").unwrap();
    for i in (0..n).rev() {
        assert!(s.fluid_ticks.schedule(head(i), &id, s.tick, 0));
    }
    run(&mut s, 8);
    assert!(s.fluid_ticks.image().due.is_empty());
    for i in 0..n {
        assert_eq!(water(&s, head(i)), BUCKET);
        assert_eq!(water(&s, outlet(i, end)), 0);
    }
    s
}

#[test]
fn a_replaced_pipe_inlet_cannot_steal_its_predecessors_wake() {
    let mut s = sleeping(3, 17);
    let b = s.registry.states;
    let p = head(1);
    // Actual accepted writes, not a final-image comparison. No manual
    // fluid schedule for the new water; only old waiting work is in play.
    s.world.set_block(p.x, p.y, p.z, b.stone);
    s.world.set_block(p.x, p.y, p.z, b.water);
    s.world.set_block(6, Y, 6, b.stone);
    s.world.fold_overlay();
    let id = mc_data::Identifier::parse("minecraft:water").unwrap();
    assert!(s.fluid_ticks.schedule(head(2), &id, s.tick + 80, -3));
    let original = s.fluid_ticks.image().due;
    ticket(&mut s, 1, 0);
    run(&mut s, 5);
    assert_eq!(water(&s, outlet(0, 17)), 0);
    run(&mut s, 1);
    for i in 1..3 {
        assert_eq!(water(&s, head(i)), BUCKET);
        assert_eq!(water(&s, outlet(i, 17)), 0);
    }
    assert!(s.fluid_ticks.image().due.contains(&original[0]));
    assert_eq!(
        water(&s, outlet(0, 17)),
        LAYER,
        "unrelated edit cancelled the live inlet"
    );
    assert_eq!(water(&s, head(0)), BUCKET - LAYER);
}

#[test]
fn one_seam_releases_distinct_inlets_in_order_without_losing_the_seed_tail() {
    let count = 19;
    let mut s = sleeping(count, 17);
    ticket(&mut s, 1, 0);
    run(&mut s, 1);
    let first = s.fluid_ticks.image().due;
    assert!((1..=16).contains(&first.len()), "first release: {first:?}");
    run(&mut s, 4);
    let issued = s.fluid_ticks.image().due;
    assert!(issued.starts_with(&first));
    assert_eq!(issued.len(), count as usize);
    for (tick, i) in issued.iter().zip((0..count).rev()) {
        let p = head(i);
        assert_eq!(tick.pos, [p.x, p.y, p.z]);
        assert_eq!(water(&s, outlet(i, 17)), 0);
    }
    run(&mut s, 4);
    for i in 0..count {
        assert_eq!(water(&s, outlet(i, 17)), LAYER, "missing pressure head {i}");
        assert_eq!(water(&s, head(i)), BUCKET - LAYER);
    }
}

#[test]
fn a_reopened_seam_respects_a_plug_equal_surfaces_and_new_protection() {
    let mut s = sleeping(4, 17);
    let b = s.registry.states;
    let equal = outlet(1, 17);
    let protected = head(2);
    s.world.set_block(16, Y - 1, head(0).z, b.stone);
    s.world.set_block(equal.x, equal.y, equal.z, b.water);
    s.world.fold_overlay();
    let point = [protected.x, protected.y, protected.z];
    claim(&mut s, point, point);
    ticket(&mut s, 1, 0);
    run(&mut s, 1);
    assert!(!s.fluid_ticks.image().due.iter().any(|t| t.pos == point));
    run(&mut s, 63);
    for i in 0..3 {
        assert_eq!(water(&s, head(i)), BUCKET);
        assert_eq!(water(&s, outlet(i, 17)), if i == 1 { BUCKET } else { 0 });
    }
    assert_eq!(water(&s, head(3)) + water(&s, outlet(3, 17)), BUCKET);
    assert!(water(&s, outlet(3, 17)) >= LAYER);
    assert!(
        s.fluid_ticks.image().due.is_empty(),
        "closed and equal pipes must come to rest"
    );
}

#[test]
fn a_remote_seam_needs_its_inlets_own_ticket_as_well() {
    let mut s = sleeping(2, 33);
    s.tickets.remove("test:bed_0_0");
    ticket(&mut s, 2, 0);
    run(&mut s, 8);
    assert!(!s.world.is_block_active(0, 0));
    assert!(s.world.is_block_active(1, 0) && s.world.is_block_active(2, 0));
    assert!(s.fluid_ticks.image().due.is_empty());
    for i in 0..2 {
        assert_eq!(water(&s, outlet(i, 33)), 0);
    }
    ticket(&mut s, 0, 0);
    run(&mut s, 6);
    for i in 0..2 {
        assert_eq!(water(&s, outlet(i, 33)), LAYER);
        assert_eq!(water(&s, head(i)), BUCKET - LAYER);
    }
}

#[test]
fn inactive_seam_owner_keeps_the_remote_inlet_asleep() {
    let mut s = sleeping(1, 33);
    s.tickets.remove("test:bed_1_0");
    ticket(&mut s, 2, 0);
    run(&mut s, 8);
    assert!(s.world.is_block_active(0, 0) && s.world.is_block_active(2, 0));
    assert!(!s.world.is_block_active(1, 0));
    assert!(s.fluid_ticks.image().due.is_empty());
    assert_eq!(water(&s, outlet(0, 33)), 0);
    ticket(&mut s, 1, 0);
    run(&mut s, 6);
    assert_eq!(water(&s, outlet(0, 33)), LAYER);
    assert_eq!(water(&s, head(0)), BUCKET - LAYER);
}

#[test]
fn a_busy_seam_shares_the_first_seed_slice_with_ordinary_water() {
    let mut s = sleeping(15, 17);
    let b = s.registry.states;
    // These orphan flows lie in the first wet section of the same owner.
    // Waking the owner must not give it a separate set of sixteen seeds.
    let sumps = [3, 8, 12].map(|z| BlockPos { x: 5, y: Y - 8, z });
    for p in sumps {
        s.world.set_block(p.x, p.y, p.z, b.water_levels[7]);
        s.world.set_block(p.x, p.y - 2, p.z, b.stone);
        for [dx, dz] in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            s.world.set_block(p.x + dx, p.y - 1, p.z + dz, b.stone);
        }
    }
    s.world.fold_overlay();
    ticket(&mut s, 1, 0);
    let mut issued = 0;
    for _ in 0..5 {
        run(&mut s, 1);
        let n = s.fluid_ticks.image().due.len();
        assert!(
            (issued..=issued + 16).contains(&n),
            "issued {issued} then {n}"
        );
        issued = n;
    }
    assert_eq!(issued, 18);
    run(&mut s, 5);
    for p in sumps {
        assert_eq!(water(&s, p), 0);
        assert_eq!(water(&s, BlockPos { y: p.y - 1, ..p }), LAYER);
    }
    for i in 0..15 {
        assert_eq!(water(&s, outlet(i, 17)), LAYER);
    }
}

#[test]
fn rejected_inlets_also_spend_the_wake_budget() {
    // The first 32 in the reverse-ordered batch are now protected. They
    // cannot issue work, but examining them must not be free.
    let mut s = sleeping(38, 17);
    claim(&mut s, [14, head(37).y, 3], [14, head(6).y, 13]);
    ticket(&mut s, 1, 0);
    run(&mut s, 1);
    assert!(
        s.fluid_ticks.image().due.is_empty(),
        "skipped the wake limit"
    );
    run(&mut s, 5);
    assert_eq!(s.fluid_ticks.pending_count(), 6);
    for i in 0..38 {
        assert_eq!(water(&s, outlet(i, 17)), 0);
    }
    run(&mut s, 1);
    for i in 0..38 {
        let sent = if i < 6 { LAYER } else { 0 };
        assert_eq!(water(&s, outlet(i, 17)), sent);
        assert_eq!(water(&s, head(i)), BUCKET - sent);
    }
}

#[test]
fn a_fractional_change_retires_a_stale_inlet_even_without_a_wire_change() {
    let mut s = sleeping(2, 17);
    let p = head(0);
    let mut writes = Vec::new();
    // Establish identical partial heads while the far end is still absent.
    for i in 0..2 {
        hydro::write(&mut s, head(i), Fluid::Water, 42_000, &mut writes);
    }
    s.world.fold_overlay();
    crate::fluids::schedule(&mut s, &writes);
    run(&mut s, 6);
    assert_eq!(water(&s, p), 42_000);
    writes.clear();
    for q in [42_001, 42_000] {
        hydro::write(&mut s, p, Fluid::Water, q, &mut writes);
    }
    assert!(writes.is_empty());
    // The normal q-only row runs while protected. Lifting the protection
    // afterwards must not resurrect the pressure wait from before the edit.
    let point = [p.x, p.y, p.z];
    claim(&mut s, point, point);
    run(&mut s, 6);
    assert!(s.fluid_ticks.image().due.is_empty());
    claim(&mut s, [6, Y, 6], [6, Y, 6]);
    assert!(crate::fluids::vessel_active(&s, p));
    ticket(&mut s, 1, 0);
    run(&mut s, 6);
    assert_eq!(water(&s, p), 42_000);
    assert_eq!(water(&s, outlet(0, 17)), 0);
    assert_eq!(water(&s, outlet(1, 17)), LAYER);
    assert_eq!(water(&s, head(1)), 36_000);
}

#[test]
fn changing_unrelated_tickets_cannot_starve_the_owner_scan_behind_inactive_inlets() {
    let mut s = sleeping(38, 33);
    let b = s.registry.states;
    let orphan = at(24, 1);
    catch_layer(&mut s, orphan);
    s.world.set_block(orphan.x, Y, orphan.z, b.water_levels[7]);
    s.world.fold_overlay();
    // The cold edge is now open. Only the more distant inlet column is
    // asleep. An ordinary orphan in the edge owner still needs its turn.
    s.tickets.remove("test:bed_0_0");
    ticket(&mut s, 2, 0);
    for step in 0..16 {
        if step % 2 == 0 {
            s.tickets.remove("test:bed_2_1");
        } else {
            ticket(&mut s, 2, 1);
        }
        run(&mut s, 1);
        assert!(!s.world.is_block_active(0, 0));
        assert!(s.fluid_ticks.image().due.iter().all(|t| t.pos[0] >= 16));
    }
    assert_eq!(water(&s, orphan), 0);
    assert_eq!(water(&s, BlockPos { y: Y - 1, ..orphan }), LAYER);
    ticket(&mut s, 0, 0);
    run(&mut s, 16);
    for i in 0..38 {
        assert!(water(&s, outlet(i, 33)) >= LAYER);
    }
}

#[test]
fn a_quarantined_remote_inlet_cannot_be_reissued_by_a_live_seam() {
    let mut s = sleeping(1, 33);
    let chunk = ChunkPos { x: 0, z: 0 };
    s.world
        .reject_resident(chunk, "rejected source owner".to_owned());
    ticket(&mut s, 2, 0);
    run(&mut s, 8);
    assert!(s.world.write_refused(14, 3));
    assert!(s.world.is_block_active(1, 0) && s.world.is_block_active(2, 0));
    assert!(s.fluid_ticks.image().due.is_empty());
    assert_eq!(water(&s, outlet(0, 33)), 0);
}

const ROOF_SOURCE: BlockPos = BlockPos { x: 7, y: 5, z: 3 };
const ROOF_DRY: BlockPos = BlockPos { x: 8, y: 5, z: 3 };

// Seed 0 stone around a roofed one-block cavity. The source and its dry
// neighbour are interior to chunk (0, 0), so only the world border can keep
// the face closed without any chunk activity change or block edit.
fn roofed_stone() -> TickState {
    let mut s = flat();
    let stone = s.registry.states.stone;
    for x in 5..=10 {
        for z in 1..=5 {
            for y in 3..=7 {
                s.world.set_block(x, y, z, stone);
            }
        }
    }
    s.world.fold_overlay();
    run(&mut s, 26);
    let air = s.registry.states.air;
    edit(&mut s, ROOF_DRY, air);
    run(&mut s, 1);
    assert_eq!(s.tick, 27);
    let water = s.registry.states.water;
    edit(&mut s, ROOF_SOURCE, water);
    let due = s.fluid_ticks.image().due;
    assert_eq!(due.len(), 1, "water edit rows: {due:?}");
    assert_eq!(due[0].pos, [ROOF_SOURCE.x, ROOF_SOURCE.y, ROOF_SOURCE.z]);
    assert_eq!(due[0].deadline, 32);
    run(&mut s, 1);
    assert_eq!(s.tick, 28);
    s.border.size = 16.0;
    s.border.lerp_target = 16.0;
    s.border.lerp_remaining = 0;
    s
}

fn open_border(s: &mut TickState) {
    s.border.size = 128.0;
    s.border.lerp_target = 128.0;
    s.border.lerp_remaining = 0;
}

fn roof_pair(s: &TickState) -> [u32; 2] {
    [water(s, ROOF_SOURCE), water(s, ROOF_DRY)]
}

fn published_pair(out: &crate::boundary::TickOutput, s: &TickState) -> bool {
    [ROOF_SOURCE, ROOF_DRY].into_iter().all(|pos| {
        out.changes
            .blocks
            .iter()
            .any(|change| change.position == pos && change.state == get(s, pos))
    })
}

#[test]
fn roofed_source_flows_when_border_admits_its_dry_neighbour_before_due() {
    let mut s = roofed_stone();
    run(&mut s, 3);
    assert_eq!(s.tick, 31);
    open_border(&mut s);
    let (out, _, _) = run_tick(&mut s, &[]);
    assert_eq!(s.tick, 32);
    assert_eq!(roof_pair(&s), [BUCKET / 2, BUCKET / 2]);
    assert!(published_pair(&out, &s), "transfer not published");
    assert_eq!(mass(&s, [ROOF_SOURCE, ROOF_DRY]), BUCKET);
}

#[test]
fn roofed_source_flows_when_border_admits_its_dry_neighbour_after_due() {
    let mut s = roofed_stone();
    run(&mut s, 4);
    assert_eq!(s.tick, 32);
    assert_eq!(roof_pair(&s), [BUCKET, 0]);
    let due = s.fluid_ticks.image().due;
    assert!(due.is_empty(), "due row survived: {due:?}");
    open_border(&mut s);
    let mut published = false;
    while s.tick < 43 {
        let (out, _, _) = run_tick(&mut s, &[]);
        published |= published_pair(&out, &s);
        assert_eq!(mass(&s, [ROOF_SOURCE, ROOF_DRY]), BUCKET);
    }
    assert_eq!(roof_pair(&s), [BUCKET / 2, BUCKET / 2], "dry pair at 43");
    assert!(published, "transfer not published");
}

#[test]
fn roofed_source_flows_after_cold_readmission_when_border_admits_neighbour() {
    let mut s = roofed_stone();
    run(&mut s, 4);
    assert_eq!(s.tick, 32);
    assert_eq!(roof_pair(&s), [BUCKET, 0]);
    assert!(s.fluid_ticks.image().due.is_empty());
    open_border(&mut s);
    let pos = ChunkPos { x: 0, z: 0 };
    let mut keep = s.desired_chunks();
    keep.remove(&pos);
    let _ = s.world.capture_dirty(&Default::default());
    s.world
        .mark_flushed(&[(pos, s.world.storage_revision(pos))]);
    let removed = s.world.evict_outside(&keep);
    assert_eq!(removed, [pos]);
    crate::fluids::hydrate(&mut s, &[], &removed);
    admit(&mut s);
    assert_eq!(roof_pair(&s), [BUCKET, 0]);
    let mut published = false;
    while s.tick < 43 {
        let (out, _, _) = run_tick(&mut s, &[]);
        published |= published_pair(&out, &s);
        assert_eq!(mass(&s, [ROOF_SOURCE, ROOF_DRY]), BUCKET);
    }
    assert_eq!(roof_pair(&s), [BUCKET / 2, BUCKET / 2], "dry pair at 43");
    assert!(published, "transfer not published");
}
