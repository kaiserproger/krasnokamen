use crate::vanilla_climate::noise::{ImprovedNoise, NoiseFactory, wrap};

/// The legacy octave initialization used by 26.1.2 `BlendedNoise`, even with
/// the overworld's modern xoroshiro positional random source.
pub(super) struct BlendedNoise {
    pub(super) min: [ImprovedNoise; 16],
    pub(super) max: [ImprovedNoise; 16],
    pub(super) main: [ImprovedNoise; 8],
    pub(super) xz: f64,
    pub(super) y: f64,
    pub(super) xz_factor: f64,
    pub(super) y_factor: f64,
    pub(super) smear: f64,
}

#[cfg(test)]
thread_local! {
    pub(super) static SAMPLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl BlendedNoise {
    pub(super) fn new(
        factory: &NoiseFactory,
        xz: f64,
        y: f64,
        xz_factor: f64,
        y_factor: f64,
        smear: f64,
    ) -> Self {
        let mut random = factory.random("minecraft:terrain");
        Self {
            min: std::array::from_fn(|_| ImprovedNoise::new(&mut random)),
            max: std::array::from_fn(|_| ImprovedNoise::new(&mut random)),
            main: std::array::from_fn(|_| ImprovedNoise::new(&mut random)),
            xz: 684.412 * xz,
            y: 684.412 * y,
            xz_factor,
            y_factor,
            smear,
        }
    }

    /// Limit for the air proof, not a clamp on numerical samples. Bound
    /// coordinates before wrap by 2^47 for every i32, and the two smear
    /// steps (including all octave shifts) by [2^-15, 2^15].
    pub(super) fn lattice_bound(&self) -> Option<f32> {
        let smear = self.y * self.smear;
        let scales = [
            self.xz,
            self.y,
            self.xz / self.xz_factor,
            self.y / self.y_factor,
        ];
        if !scales.iter().all(|v| v.abs() <= 65536.0)
            || !(1.0..=32768.0).contains(&smear)
            || !(1.0..=32768.0).contains(&(smear / self.y_factor))
        {
            return None;
        }
        // limited <= yr <= 1. A step >= 2 gives delta=0; otherwise
        // floor(limited/step + 1e-7)*step <= yr + 1e-6 including f32
        // rounding. Thus each two-axis dot has magnitude <= 2.00001.
        // Horner fade on [0,1] differs by < 1e-5 (intermediates <= 15).
        // Three lerps, 16 ordered adds with normalized absolute weights
        // summing to 65535/65536 and one clamped lerp fit well inside 2.01.
        Some(2.01)
    }

    pub(super) fn sample(&self, x: i32, y: i32, z: i32) -> f32 {
        self.row([x], y, z)[0]
    }

    /// Adjacent lattice queries often have the same Y and Z. Prepare that
    /// part once per octave, keeping a separate ordered sum for each X.
    #[inline]
    pub(super) fn row<const N: usize>(&self, xs: [i32; N], y: i32, z: i32) -> [f32; N] {
        #[cfg(test)]
        SAMPLED.set(SAMPLED.get() + N);
        let x = xs.map(|x| f64::from(x) * self.xz);
        let y = f64::from(y) * self.y;
        let z = f64::from(z) * self.xz;
        let mx = x.map(|x| x / self.xz_factor);
        let my = y / self.y_factor;
        let mz = z / self.xz_factor;
        let smear = self.y * self.smear;
        let main_smear = smear / self.y_factor;
        let mut main = [0.0; N];
        let mut scale = 1.0;
        for octave in &self.main {
            let mut sample = octave.x_line::<N>(
                wrap(my * scale),
                wrap(mz * scale),
                main_smear * scale,
                my * scale,
            );
            for lane in 0..N {
                main[lane] += sample(wrap(mx[lane] * scale)) / scale as f32;
            }
            scale /= 2.0;
        }
        let alpha = main.map(|v| (v / 10.0 + 1.0) / 2.0);
        let need_min = alpha.iter().any(|a| *a < 1.0);
        let need_max = alpha.iter().any(|a| *a > 0.0);
        let mut min = [0.0; N];
        let mut max = [0.0; N];
        scale = 1.0;
        for i in 0..16 {
            let sx = x.map(|v| wrap(v * scale));
            let sy = wrap(y * scale);
            let sz = wrap(z * scale);
            if need_min {
                let mut sample = self.min[i].x_line::<N>(sy, sz, smear * scale, y * scale);
                for lane in 0..N {
                    if alpha[lane] < 1.0 {
                        min[lane] += sample(sx[lane]) / scale as f32;
                    }
                }
            }
            if need_max {
                let mut sample = self.max[i].x_line::<N>(sy, sz, smear * scale, y * scale);
                for lane in 0..N {
                    if alpha[lane] > 0.0 {
                        max[lane] += sample(sx[lane]) / scale as f32;
                    }
                }
            }
            scale /= 2.0;
        }
        std::array::from_fn(|lane| {
            let alpha = alpha[lane].clamp(0.0, 1.0);
            let (min, max) = (min[lane], max[lane]);
            (min / 512.0 + alpha * (max / 512.0 - min / 512.0)) / 128.0
        })
    }
}
