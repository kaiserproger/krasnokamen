use std::borrow::Cow;
use std::collections::VecDeque;

use super::{CENTRE, admission_air, admission_engine};
use crate::{
    AdmissionLayout, AdmissionSlot, ChunkLight, admission_light, refill, removal,
    set_admission_light,
};
use mc_world::{BlockStateId, Chunk, ChunkGeometry};

fn slot<'a>(chunk: &'a Chunk, light: &'a ChunkLight) -> AdmissionSlot<'a> {
    AdmissionSlot {
        chunk: Some(chunk),
        light: Cow::Borrowed(light),
        clears: Default::default(),
        seed: false,
        exposed: 0,
        outside_sky: 15,
        adjacent: [None; 4],
    }
}

fn remove_then_refill(
    slots: &mut [AdmissionSlot<'_>],
    layout: AdmissionLayout,
    cell: usize,
    next: (u8, u8),
) -> Vec<usize> {
    let engine = admission_engine();
    let old = admission_light(slots, cell, layout);
    set_admission_light(slots, cell, layout, old, next);
    let mut wave = VecDeque::from([removal::Entry::decrease(cell, old, next).unwrap()]);
    let mut queued = vec![0; layout.base(slots.len()) / 8];
    let mut queue = VecDeque::new();
    removal::run(
        &mut wave,
        &mut queue,
        &mut queued,
        slots,
        layout,
        &engine.table,
        15,
    );
    let sources = queue.iter().map(|entry| entry.cell).collect();
    refill::run(&mut queue, &mut queued, slots, layout, &engine.table, false);
    sources
}

#[test]
fn sky_loss_finds_the_only_block_supplier_across_each_section_face() {
    let geometry = ChunkGeometry::new(-64, 496).unwrap();
    let layout = AdmissionLayout::new(496);
    let centre = admission_air(CENTRE, geometry, 0);
    for (direction, ((x, y, z), (px, py, pz))) in [
        ((0, 495, 8), (15, 495, 8)),
        ((15, 0, 8), (0, 0, 8)),
        ((8, 0, 0), (8, 0, 15)),
        ((8, 495, 15), (8, 495, 0)),
        ((8, 480, 8), (8, 479, 8)),
        ((8, 15, 8), (8, 16, 8)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut a = ChunkLight::filled_for_geometry(0, 0, geometry);
        let mut b = a.clone();
        a.sky.set(x, y, z, 7);
        let other = usize::from(direction < 4);
        let peer = if other == 0 { &mut a } else { &mut b };
        peer.sky.set(px, py, pz, 6);
        peer.block.set(px, py, pz, 11);
        let mut slots = [slot(&centre, &a), slot(&centre, &b)];
        if other == 1 {
            slots[0].adjacent[direction] = Some(1);
            slots[1].adjacent[direction ^ 1] = Some(0);
        }
        let origin = y * 256 + z * 16 + x;
        let supplier = layout.base(other) + py * 256 + pz * 16 + px;
        let sources = remove_then_refill(&mut slots, layout, origin, (0, 0));
        assert_eq!(sources, [supplier], "direction {direction}");
        assert_eq!(admission_light(&slots, origin, layout), (0, 10));
        assert_eq!(admission_light(&slots, supplier, layout), (0, 11));
        assert_eq!(a.sky.get(x, y, z), 7);
        assert_eq!(a.block.get(x, y, z), 0);
    }
}

#[test]
fn return_edge_still_schedules_the_surviving_channel_of_a_dimmed_donor() {
    let geometry = ChunkGeometry::new(0, 16).unwrap();
    let layout = AdmissionLayout::new(16);
    let centre = admission_air(CENTRE, geometry, 0);
    let mut light = ChunkLight::filled_for_geometry(0, 0, geometry);
    light.sky.set(8, 8, 8, 7);
    light.sky.set(9, 8, 8, 6);
    light.block.set(8, 8, 8, 10);
    let mut slots = [slot(&centre, &light)];
    let origin = 8 * 256 + 8 * 16 + 8;
    let sources = remove_then_refill(&mut slots, layout, origin, (0, 10));
    assert_eq!(sources, [origin]);
    assert_eq!(admission_light(&slots, origin + 1, layout), (0, 9));
}

#[test]
fn stale_positive_levels_can_rise_at_an_open_boundary_and_an_emitter() {
    let geometry = ChunkGeometry::new(0, 16).unwrap();
    let layout = AdmissionLayout::new(16);
    let mut centre = admission_air(CENTRE, geometry, 0);
    centre.set_block(0, 8, 8, BlockStateId(3));
    let mut light = ChunkLight::filled_for_geometry(0, 0, geometry);
    for x in 0..=1 {
        light.sky.set(x, 8, 8, 6 + x as u8);
        light.block.set(x, 8, 8, 6 + x as u8);
    }
    let mut slots = [slot(&centre, &light)];
    let boundary = 8 * 256 + 8 * 16;
    let sources = remove_then_refill(&mut slots, layout, boundary + 1, (0, 0));
    assert_eq!(sources, [boundary]);
    assert_eq!(admission_light(&slots, boundary, layout), (14, 15));
    assert_eq!(admission_light(&slots, boundary + 1, layout), (13, 14));
}
