//! Paired runs through real fanout and compression. Rig checks every ordered
//! frame and held revision against a cache without a usable publish delta.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Default)]
struct Tape {
    digest: DefaultHasher,
    packets: usize,
    bytes: usize,
}

impl Tape {
    fn step(&mut self, rig: &mut Rig, world: &mut World, inputs: &Inputs) -> Wire {
        let wire = rig.publish(&world.publish(), inputs);
        wire.hash(&mut self.digest);
        self.packets += wire.len();
        self.bytes += wire.iter().map(|(_, frame, _)| frame.len()).sum::<usize>();
        wire
    }

    fn finish(&mut self, label: &str, rig: &mut Rig) {
        let measured = Rig::stats(&rig.delta);
        let reference = Rig::stats(&rig.full);
        println!(
            "[stream] {label} frames={} bytes={} wire={:016x} measured={measured:?} reference={reference:?}",
            self.packets,
            self.bytes,
            self.digest.finish(),
        );
        rig.reset_stats();
        *self = Self::default();
    }
}

#[test]
fn paced_window_revisions_move_and_teleport_match_every_full_walk_frame() {
    let mut world = World::square(-10, 12);
    let mut rig = Rig::new(10, &[[8., 64., 8.], [24., 64., 8.]]);
    rig.each(|i, viewer| {
        if i == 0 {
            viewer.chunk_batches.lock().acknowledge(64.0);
        }
    });
    let mut tape = Tape::default();
    let mut inputs = Inputs::all(2);
    for tick in 0..67 {
        inputs.credit[1] = match tick {
            0..=5 => 0,
            6..=17 => 4,
            _ => usize::MAX,
        };
        tape.step(&mut rig, &mut world, &inputs);
    }
    for viewer in &rig.delta.viewers {
        assert_eq!(viewer.loaded_chunks.len(), 441);
    }
    tape.finish("paced", &mut rig);

    // A newer explained revision must not cancel an older unpaid repair.
    // Owed light can coalesce, disappear with a resident, or return to the
    // sent image before the writer frees a slot.
    world.touch(0, 0);
    world.relight(1, 0, 4);
    world.relight(-2, 1, 5);
    world.place(-1, -1, 1);
    inputs.credit.fill(0);
    tape.step(&mut rig, &mut world, &inputs);
    world.place(0, 0, 2);
    world.relight(1, 0, 3);
    world.unload(-2, 1);
    tape.step(&mut rig, &mut world, &inputs);
    world.load(-2, 1);
    for slots in [1, 2, 0, 3, 3, 4, usize::MAX] {
        inputs.credit.fill(slots);
        tape.step(&mut rig, &mut world, &inputs);
    }
    for viewer in &rig.delta.viewers {
        assert!(viewer.chunk_repairs.is_empty());
        assert_eq!(viewer.loaded_chunks[&(0, 0)], world.chunks[&(0, 0)].0);
    }
    tape.finish("revisions", &mut rig);

    // Walk back while much of the incoming edge is still owed. One viewer
    // also loses the credit for its all-or-none forget prefix.
    for i in 0..8 {
        rig.each(|n, viewer| viewer.position[0] = if (i + n) % 2 == 0 { 24. } else { 8. });
        inputs.credit[1] = if i == 2 { 0 } else { usize::MAX };
        tape.step(&mut rig, &mut world, &inputs);
    }
    for _ in 0..3 {
        tape.step(&mut rig, &mut world, &inputs);
    }
    tape.finish("moving", &mut rig);

    // A cold destination arrives out of order. The first batch is clipped
    // after encoding. The centre then loads ahead of the old debt, and a
    // waiting column disappears before it can be sent.
    rig.each(|i, viewer| {
        if i == 0 {
            viewer.position[0] += 64. * 16.;
        }
    });
    tape.step(&mut rig, &mut world, &inputs);
    rig.each(|i, viewer| {
        if i == 0 {
            viewer.world_bytes = 8;
        }
    });
    for x in 54..=74 {
        if x != 64 {
            world.load(x, -1);
        }
    }
    let clipped = tape.step(&mut rig, &mut world, &inputs);
    assert_eq!(chunk_packets(&clipped), 1);
    world.load(64, 0);
    world.unload(74, -1);
    tape.step(&mut rig, &mut world, &inputs);
    assert!(rig.delta.viewers[0].loaded_chunks.contains_key(&(64, 0)));
    rig.each(|_, viewer| viewer.world_bytes = usize::MAX);
    for _ in 0..3 {
        tape.step(&mut rig, &mut world, &inputs);
    }
    assert_eq!(rig.delta.viewers[0].loaded_chunks.len(), 20);
    rig.each(|i, viewer| {
        if i == 0 {
            viewer.position[0] -= 64. * 16.;
        }
    });
    for _ in 0..28 {
        tape.step(&mut rig, &mut world, &inputs);
    }
    assert_eq!(rig.delta.viewers[0].loaded_chunks.len(), 441);
    assert!(!rig.delta.viewers[0].loaded_chunks.contains_key(&(64, 0)));
    tape.finish("return", &mut rig);
}
