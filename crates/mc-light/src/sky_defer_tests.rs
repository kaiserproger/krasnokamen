use std::borrow::Cow;

use crate::{
    AdmissionLayout, AdmissionSlot, ChunkLight, admission_channels, admission_light,
    set_admission_light,
};
use mc_world::ChunkGeometry;

fn cached(light: &ChunkLight) -> AdmissionSlot<'_> {
    AdmissionSlot {
        light: Cow::Borrowed(light),
        clears: Default::default(),
        chunk: None,
        seed: false,
        exposed: 0,
        outside_sky: 15,
        adjacent: [None; 4],
    }
}

#[test]
fn returning_sky_preserves_the_published_layer_and_the_other_channel() {
    let layout = AdmissionLayout::new(32);
    let geometry = ChunkGeometry::new(-16, 32).unwrap();
    let mut original = ChunkLight::filled_for_geometry(0, 0, geometry);
    original.sky.set(15, 15, 15, 9);
    original.block.set(15, 15, 15, 4);
    let mut slots = [cached(&original)];
    let cell = 4095;
    set_admission_light(&mut slots, cell, layout, (9, 4), (0, 4));
    assert_eq!(admission_light(&slots, cell, layout), (0, 4));
    // Block-only propagation reads neither the hidden nor the packed sky.
    let block = admission_channels(&slots, cell, layout, (false, true));
    set_admission_light(&mut slots, cell, layout, block, (0, 11));
    assert_eq!(admission_light(&slots, cell, layout), (0, 11));
    set_admission_light(&mut slots, cell, layout, (0, 0), (9, 0));
    assert_eq!(admission_light(&slots, cell, layout), (9, 11));
    let [mut slot] = slots;
    slot.clears.commit(&mut slot.light);
    assert_eq!(
        slot.light.sky.section(0).unwrap().shared_allocation(),
        original.sky.section(0).unwrap().shared_allocation()
    );
    assert_eq!(slot.light.block.get(15, 15, 15), 11);
    assert_eq!(original.block.get(15, 15, 15), 4);
    assert_eq!(original.sky.get(15, 15, 15), 9);
}

#[test]
fn unresolved_clears_and_later_increases_cross_words_and_sections_without_aliasing() {
    let layout = AdmissionLayout::new(496);
    let geometry = ChunkGeometry::new(-64, 496).unwrap();
    let original = ChunkLight::filled_for_geometry(5, 3, geometry);
    let mut expected = original.clone();
    let mut slots = [cached(&original), cached(&original)];
    let base = layout.base(1);
    for (local, final_sky) in [
        (0, 0),
        (63, 2),
        (64, 0),
        (4095, 0),
        (4096, 5),
        (4097, 0),
        (496 * 256 - 1, 0),
    ] {
        let cell = base + local;
        set_admission_light(&mut slots, cell, layout, (5, 3), (0, 3));
        assert_eq!(admission_light(&slots, cell, layout), (0, 3));
        assert_eq!(admission_light(&slots, local, layout), (5, 3));
        if final_sky != 0 {
            set_admission_light(&mut slots, cell, layout, (0, 0), (final_sky, 0));
        }
        expected
            .sky
            .set(local % 16, local / 256, local / 16 % 16, final_sky);
    }
    set_admission_light(&mut slots, base + 63, layout, (2, 0), (12, 0));
    expected.sky.set(15, 0, 3, 12);
    let [untouched, mut slot] = slots;
    slot.clears.commit(&mut slot.light);
    assert_eq!(slot.light.as_ref(), &expected);
    assert_eq!(untouched.light.as_ref(), &original);
    assert_eq!(original.sky.get(15, 495, 15), 5);
}
