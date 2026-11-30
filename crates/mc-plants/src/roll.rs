//! Deterministic splitmix rolls used by farming and plant rules.

/// SplitMix64 finaliser.
#[inline]
pub fn mix(z: u64) -> u64 {
    let z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
pub fn hash(parts: &[u64]) -> u64 {
    parts.iter().fold(0, |acc, part| mix(acc ^ part))
}

/// A deterministic roll stream.
pub struct Roll(u64);

impl Roll {
    #[inline]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// Seed for resuming this stream without consuming another draw.
    #[inline]
    pub fn seed(&self) -> u64 {
        self.0
    }

    /// Uniform in `0..bound`.
    #[inline]
    pub fn below(&mut self, bound: u32) -> u32 {
        self.0 = mix(self.0);
        (((self.0 >> 32) * u64::from(bound)) >> 32) as u32
    }
}
