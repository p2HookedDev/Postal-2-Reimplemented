//! C runtime `rand()` / 32767, so a value can be 1.0.

/// One generator per emitter and per VM, not retail's one global state, so retail's exact sequence is not reproduced.
#[derive(Debug, Clone)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    #[inline]
    pub fn rand(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.0 >> 16) & 0x7fff) as i32
    }

    #[inline]
    pub fn frand(&mut self) -> f32 {
        self.rand() as f32 / 32767.0
    }
}

/// A 32-bit LCG as retail: the low 23 bits become the mantissa of a float in [1, 2), minus 1.
#[derive(Debug, Clone)]
pub struct SRand(u32);

impl SRand {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub fn frand(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(0x0bb3_8435).wrapping_add(0x3619_636b);
        f32::from_bits(0x3f80_0000 | (self.0 & 0x007f_ffff)) - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msvc_sequence() {
        let mut rng = Rng::new(1);
        assert_eq!([rng.rand(), rng.rand(), rng.rand()], [41, 18467, 6334]);
    }

    #[test]
    fn srand_is_mantissa_of_lcg() {
        let mut rng = SRand::new(0);
        assert_eq!(rng.frand(), f32::from_bits(0x3f80_0000 | 0x19_636b) - 1.0);
        let values: Vec<f32> = (0..1000).map(|_| rng.frand()).collect();
        assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
    }
}
