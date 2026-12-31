use super::*;

#[test]
fn long_runs_cross_layer_and_word_boundaries_without_carrying_padding() {
    for bits in 1..=32_u8 {
        let epw = 64 / usize::from(bits);
        let high = u16::MAX >> (16 - bits.min(16));
        let mid = (high / 2).max(1);
        for (end, invert) in [(4079, false), (4095, false), (4096, false), (4096, true)] {
            // Long runs cross the first and last fields of bottom-plane words.
            // Interior changes and holes can share a physical word with them.
            let mut runs = vec![
                (1, high),
                (15, 0),
                (17, high),
                (31, 0),
                ((epw * 16 - 1) as u16 + 1024, mid),
                ((epw * 16 + 1) as u16 + 1024, 0),
                (2600, high),
                (2602, 0),
                (4048, high),
                (4051, 0),
                (end, mid),
            ];
            if invert {
                runs.pop();
                for (_, slot) in &mut runs {
                    *slot = if *slot == 0 { high } else { 0 };
                }
                runs.last_mut().unwrap().0 = end;
            }
            let mut expected = vec![0; SECTION_VOLUME.div_ceil(epw)];
            let mut non_air = 0;
            for i in 0..SECTION_VOLUME {
                let offset = (i % 256) * 16 + i / 256;
                let value = runs
                    .iter()
                    .find(|r| usize::from(r.0) > offset)
                    .map_or(0, |r| r.1);
                non_air += usize::from(value != 0);
                expected[i / epw] |= u64::from(value) << ((i % epw) * usize::from(bits));
            }
            let packed = column_pack::pack(runs, bits, non_air, 0);
            assert_eq!(packed.words(), expected, "bits={bits} end={end}");
        }
    }
}

#[test]
fn final_air_gap_and_old_slots_survive_an_ore_overwrite_and_later_detach() {
    let air = BlockStateId(87);
    let mut runs = SectionColumns::new(air);
    let mut eager = ChunkSection::filled(air, air);
    for c in 0..=u8::MAX {
        let lo = c % 4;
        let hi = 16 - (c / 7 + 1) % 3;
        let state = BlockStateId(u32::from(c % 5));
        runs.push(c, lo..hi, state);
        for y in lo..hi {
            eager.set(c % 16, y, c / 16, state);
        }
    }
    // The last edit replaces every temporary state; all their palette slots
    // must still widen the runs, including a gap the generator never filled.
    for next in (10..34).map(BlockStateId).chain([air, BlockStateId(3)]) {
        let before = eager.set(15, 15, 15, next);
        runs.update(15, 15, 15, |old| {
            assert_eq!(old, before);
            Some(next)
        });
    }
    let mut packed = runs.finish();
    let saved = packed.clone();
    let snapshot = eager.clone();
    for i in 34..40 {
        assert_eq!(
            packed.set(0, 1, 0, BlockStateId(i)),
            eager.set(0, 1, 0, BlockStateId(i))
        );
    }
    for (actual, expected) in [(&saved, &snapshot), (&packed, &eager)] {
        assert_eq!(actual.non_air_count(), expected.non_air_count());
        assert_eq!(actual.palette(), expected.palette());
        let (l, r) = (actual.indices().unwrap(), expected.indices().unwrap());
        assert_eq!(l.bits_per_entry(), r.bits_per_entry());
        assert_eq!(l.words(), r.words());
    }
}
