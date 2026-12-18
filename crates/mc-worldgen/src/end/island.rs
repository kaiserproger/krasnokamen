//! Suspended End terrain. The coast, walking surface and keel are separate
//! fields: a bay can cut into the shelves without pulling down the arena.
use crate::noise::{fade, fbm_2d, lerp, value_noise_2d};

fn blend(from: f64, to: f64, at: f64) -> f64 {
    fade(((at - from) / (to - from)).clamp(0.0, 1.0))
}

/// Signed angle from the nearest of the fight's twenty gateway directions.
/// Cover the rounding of both the inner block and the projected outer exit;
/// the core owns the actual cells and creates the portals.
fn gateway_angle(x: f64, z: f64) -> f64 {
    let step = std::f64::consts::TAU / 20.0;
    let angle = z.atan2(x);
    angle - (angle / step).round() * step
}

/// Sample the shoreline on a ring. Broad lobes and finer bays have a shared
/// radial slope. Leave shoulders under the gateway approaches even where a
/// bay cuts deep, and a wider headland under the east arrival platform.
fn inland(seed: i64, x: f64, z: f64, r: f64) -> f64 {
    if r < 56.0 {
        return 28.0;
    }
    let (u, v) = (x / r, z / r);
    let coast = 3.35 * fbm_2d(u * 1.4, v * 1.4, seed ^ 0x5839_aa31, 5, 0.66);
    let shore = 105.0 + 23.0 * coast / (1.0 + coast * coast).sqrt();
    let drift = value_noise_2d(u * 4.8, v * 4.8, seed ^ 0x5530_18b9);
    let arc = gateway_angle(x, z) * 96.0;
    let shoulder = 101.0 + 2.0 * drift - (0.069 + 0.046 * drift) * arc * arc;
    let distance = shore.max(shoulder) - r;
    if x < 48.0 || z.abs() > 29.0 {
        return distance;
    }
    let bend = 4.0 * value_noise_2d(x / 25.0, 0.0, seed ^ 0x1c23_738a);
    let width = 20.0 + 5.0 * value_noise_2d(x / 16.0, z / 16.0, seed ^ 0x625d_18b9);
    distance.max(width - (x - 101.0).max(0.0).hypot(z + bend))
}

/// Inclusive bottom and top, in world coordinates. The fountain occupies the
/// central terrace; the full spike ring has stone both above and below its
/// footings. Only the outer shelves descend in large steps.
pub(super) fn central(seed: i64, x: f64, z: f64) -> Option<(i32, i32)> {
    let r = x.hypot(z);
    let land = inland(seed, x, z, r);
    if land <= 0.0 {
        return None;
    }
    // Rotate the relief lattice away from chunk axes and the coastline grid.
    let u = 0.8 * x + 0.6 * z;
    let v = 0.8 * z - 0.6 * x;
    let hills = 4.2 * fbm_2d(u / 39.0, v / 39.0, seed ^ 0x780d_6fee, 2, 0.48);
    let rock = value_noise_2d(u / 11.0, v / 11.0, seed ^ 0x3d17_ca23);
    let shelf = land + 3.0 * rock;
    let drop = 5.5 * blend(60.0, 88.0, r)
        + 4.0 * blend(22.0, 6.0, shelf) * blend(83.0, 104.0, r)
        + 9.0 * blend(9.0, 0.0, shelf) * blend(96.0, 102.0, r);
    let terrace =
        63.0 + blend(5.0, 29.0, r) * (hills - 2.4) + 1.6 * rock * blend(50.0, 75.0, r) - drop;

    // Grade the whole spur, blending out into its two flanks. The last few
    // blocks lie one below the platform, with clear sky also on return trips.
    let approach = blend(46.0, 62.0, x) * blend(27.0, 6.0, z.abs());
    let grade = 47.0 + ((96.0 - x) / 40.0).clamp(0.0, 1.0) * (13.5 + 0.65 * hills);
    let top = lerp(terrace, grade, approach);

    // Deep off-centre roots break into smaller ribs and finally a thin lip.
    let root = fbm_2d(x / 32.0, z / 32.0, seed ^ 0x5c32_3f61, 3, 0.62);
    let keel = 15.0 + 0.215 * r + 11.0 * root + 3.0 * rock;
    let lip = top - 5.0 - 2.0 * rock;
    let bottom = lerp(lip, keel.min(lip), blend(0.0, 24.0, land));
    Some((bottom.round() as i32, top.round() as i32))
}

/// Low broken shelves on the far side of the moat. Their broad cores catch
/// the projected gateway exits (including the inner ring's floor rounding);
/// the spaces between them remain available to ordinary islands and void.
pub(super) fn landing(x: f64, z: f64, radius: f64, rock: f64) -> f64 {
    if radius >= 1072.0 {
        return 0.0;
    }
    let lateral = gateway_angle(x, z) * 1024.0;
    let width = 30.0 + 5.0 * rock;
    let distance = (radius - 1032.0).hypot(lateral * 0.86);
    (1.0 - distance / width).max(0.0)
}
