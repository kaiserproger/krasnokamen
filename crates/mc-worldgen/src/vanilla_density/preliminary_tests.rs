use super::*;
use crate::vanilla_density::preliminary::Surface;

#[test]
fn colliding_quarts_keep_their_full_coordinates_and_custom_heights() {
    let plane = Surface::new(0);
    // The first six quarts select the same slot; the last two differ only
    // in the sign bit of X. Probe each at both edges, including negative XZ.
    for (x, z, sample, expected) in [
        (0, 0, 0.25, 0),
        (256, 0, 32767.5, 32767),
        (-256, 0, -32766.25, -32767),
        (0, 256, -70000.5, -70001),
        (0, -256, 70000.5, 70000),
        (i32::MIN, 0, -32768.0, -32768),
        (i32::MAX - 3, -4, 3.5, 3),
        (-4, -4, -0.5, -1),
    ] {
        for offset in [3, 0] {
            let actual = plane.height(x + offset, z + offset, |_, px, pz| {
                assert_eq!((px, pz), (x, z));
                sample
            });
            assert_eq!(actual, expected, "quart {x},{z}");
        }
    }
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn aquifers_share_only_their_own_routers_heights_under_replacement() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let a = VanillaDensity::new(813, &root).unwrap();
    let b = VanillaDensity::new(24, &root).unwrap();
    let positions = [
        (-1, -1),
        (255, -1),
        (-1, 255),
        (-257, -257),
        (6144, -4096),
        (6403, -4093),
        (6147, -3838),
        (0, 0),
    ];
    let direct = |density: &VanillaDensity| {
        let id = density.runtime.field("preliminary_surface_level").unwrap();
        let mut sampler = density.runtime.sampler();
        positions.map(|(x, z): (i32, i32)| {
            sampler
                .sample_terrain(id, x.div_euclid(4) * 4, 0, z.div_euclid(4) * 4)
                .floor() as i32
        })
    };
    let (left, right) = (direct(&a), direct(&b));
    assert_ne!(left, right);
    assert!(left[..4].iter().any(|&y| y != left[0]));
    let clone = a.clone();
    let start = std::sync::Barrier::new(2);
    let read = |density: &VanillaDensity, reverse: bool| {
        let mut aquifer = Aquifer::new(density, 813);
        start.wait();
        for n in 0..positions.len() * 4 {
            let offset = n % positions.len();
            let i = if reverse {
                positions.len() - 1 - offset
            } else {
                offset
            };
            let (x, z) = positions[i];
            assert_eq!(aquifer.surface(x, z), left[i]);
            assert_eq!(b.preliminary_surface_height(x, z), right[i]);
            assert_eq!(density.preliminary_surface_height(x, z), left[i]);
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| read(&clone, true));
        read(&a, false);
    });
}
