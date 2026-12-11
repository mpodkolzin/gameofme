//! The core's own pseudo-random generator.
//!
//! SplitMix64, owned by this crate so that the bit stream and the float conversion can never
//! change underneath a seed. The output is frozen by the reference-vector test below.

/// A SplitMix64 generator. The whole state is one word, so it is trivial to clone or store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Creates a generator whose state is exactly `seed` (no scrambling).
    pub fn new(seed: u64) -> Rng {
        Rng { state: seed }
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform value in `[0, 1)`, built from the top 24 bits of one draw.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * (1.0 / 16_777_216.0)
    }

    /// A value in `[0, n)`, using one draw. Returns 0 when `n == 0`.
    pub fn next_below(&mut self, n: u32) -> u32 {
        (((self.next_u64() >> 32) * n as u64) >> 32) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_matches_reference_vectors() {
        let mut rng = Rng::new(0);
        assert_eq!(rng.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(rng.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(rng.next_u64(), 0x06C4_5D18_8009_454F);

        let mut rng = Rng::new(1_234_567);
        assert_eq!(rng.next_u64(), 0x599E_D017_FB08_FC85);
        assert_eq!(rng.next_u64(), 0x2C73_F084_5854_0FA5);
        assert_eq!(rng.next_u64(), 0x883E_BCE5_A3F2_7C77);
    }

    #[test]
    fn same_seed_gives_same_stream() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        assert_eq!(a, b);
    }

    #[test]
    fn next_f32_is_in_unit_interval() {
        let mut rng = Rng::new(7);
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        for _ in 0..10_000 {
            let f = rng.next_f32();
            assert!((0.0..1.0).contains(&f), "{f} is outside [0, 1)");
            min = min.min(f);
            max = max.max(f);
        }
        // The draws must actually spread over the interval, not sit at one value.
        assert!(min < 0.01, "smallest of 10k draws was {min}");
        assert!(max > 0.99, "largest of 10k draws was {max}");
    }

    #[test]
    fn next_f32_uses_one_draw_and_the_top_24_bits() {
        let mut a = Rng::new(99);
        let mut b = Rng::new(99);
        let expected = (b.next_u64() >> 40) as f32 / 16_777_216.0;
        assert_eq!(a.next_f32(), expected);
        assert_eq!(a, b);
    }

    #[test]
    fn next_below_stays_below_n() {
        let mut rng = Rng::new(3);
        for n in [1u32, 2, 6, 255, 256, 1_000_003, u32::MAX] {
            for _ in 0..1_000 {
                assert!(rng.next_below(n) < n);
            }
        }
    }

    #[test]
    fn next_below_reaches_every_value_of_a_small_range() {
        let mut rng = Rng::new(11);
        let mut seen = [false; 6];
        for _ in 0..1_000 {
            seen[rng.next_below(6) as usize] = true;
        }
        assert_eq!(seen, [true; 6]);
    }

    #[test]
    fn next_below_zero_is_zero_and_still_advances() {
        let mut rng = Rng::new(5);
        let before = rng.clone();
        assert_eq!(rng.next_below(0), 0);
        assert_ne!(rng, before);
    }
}
