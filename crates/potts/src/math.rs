//! Random numbers, the exponential and logarithms, with results fixed to the bit.
//!
//! The standard library does not specify `exp` and `ln` to the bit, so two targets may differ.
//! Everything here is built from `+ - * /`, conversions and bit operations, which do not.

use std::f64::consts::{LN_2, SQRT_2};

/// A SplitMix64 generator. The whole state is one word.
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
        mix(self.state)
    }

    /// A uniform value in `[0, 1)`, built from the top 53 bits of one draw.
    pub fn next_f64(&mut self) -> f64 {
        const SCALE: f64 = 1.0 / (1u64 << 53) as f64;
        (self.next_u64() >> 11) as f64 * SCALE
    }

    /// A value in `[0, n)`, using one draw. Returns 0 when `n == 0`.
    pub fn next_below(&mut self, n: u64) -> u64 {
        ((u128::from(self.next_u64()) * u128::from(n)) >> 64) as u64
    }

    /// The whole state, for hashing.
    pub(crate) fn state(&self) -> u64 {
        self.state
    }
}

/// SplitMix64's output function: a bijection that spreads every input bit over the word.
pub(crate) fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Above this, `exp(-x)` is close to the smallest normal `f64` and `exp_neg` returns 0.
const EXP_CUTOFF: f64 = 708.0;

/// `exp(-x)` for `x >= 0`, within 1e-12 relative.
///
/// Returns 1 for a negative `x` (a probability never exceeds 1) and 0 for `x > 708`, infinity
/// included. NaN gives NaN.
pub fn exp_neg(x: f64) -> f64 {
    // ln 2 in two parts. The first ends in enough zero bits that `k * LN2_HIGH` is exact.
    const LN2_HIGH: f64 = f64::from_bits(0x3FE6_2E42_FEE0_0000);
    const LN2_LOW: f64 = f64::from_bits(0x3DEA_39EF_3579_3C76);
    if x <= 0.0 {
        return 1.0;
    }
    if x > EXP_CUTOFF {
        return 0.0;
    }
    if x.is_nan() {
        return x;
    }
    // x = k ln 2 + r with |r| <= ln 2 / 2, so exp(-x) = 2^-k exp(-r).
    let k = (x / LN_2 + 0.5) as u64;
    let r = (x - k as f64 * LN2_HIGH) - k as f64 * LN2_LOW;
    // Taylor series of exp(-r), innermost term first. The first term left out is below 1e-17.
    let mut sum = 1.0;
    let mut n = 14.0;
    while n > 0.0 {
        sum = 1.0 - r / n * sum;
        n -= 1.0;
    }
    // k <= 1021 here, so the exponent stays in the normal range.
    sum * f64::from_bits((1023 - k) << 52)
}

/// Natural logarithms of the whole numbers `0..=max`.
#[derive(Debug, Clone, PartialEq)]
pub struct LnTable {
    values: Vec<f64>,
}

impl LnTable {
    /// Computes the table. Each entry is within 1e-12 relative of the true value.
    pub fn new(max: u32) -> LnTable {
        LnTable {
            values: (0..=max).map(ln_whole).collect(),
        }
    }

    /// `ln(n)`; negative infinity for 0. Panics when `n` is above the table's `max`.
    pub fn ln(&self, n: u32) -> f64 {
        self.values[n as usize]
    }
}

fn ln_whole(n: u32) -> f64 {
    if n == 0 {
        return f64::NEG_INFINITY;
    }
    // n = m 2^k with m in (sqrt(2)/2, sqrt(2)]. Halving is exact.
    let mut m = f64::from(n);
    let mut k = 0.0;
    while m > SQRT_2 {
        m *= 0.5;
        k += 1.0;
    }
    // ln m = 2 atanh(s) = 2 (s + s^3/3 + s^5/5 + ...) with |s| < 0.172.
    let s = (m - 1.0) / (m + 1.0);
    let square = s * s;
    let mut sum = 0.0;
    let mut odd = 25.0;
    while odd > 0.0 {
        sum = sum * square + 1.0 / odd;
        odd -= 2.0;
    }
    k * LN_2 + 2.0 * s * sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(ours: f64, std: f64, what: &str) {
        assert!(
            (ours - std).abs() <= 1e-12 * std.abs(),
            "{what}: {ours:e} against {std:e}"
        );
    }

    #[test]
    fn rng_matches_published_splitmix64_outputs() {
        // The widely published reference outputs for seed 1234567.
        let mut rng = Rng::new(1_234_567);
        let expected = [
            6_457_827_717_110_365_317,
            3_203_168_211_198_807_973,
            9_817_491_932_198_370_423,
            4_593_380_528_125_082_431,
            16_408_922_859_458_223_821,
        ];
        for value in expected {
            assert_eq!(rng.next_u64(), value);
        }
        // And for seed 0.
        assert_eq!(Rng::new(0).next_u64(), 0xE220_A839_7B1D_CDAF);
    }

    #[test]
    fn unit_draws_use_53_bits_and_stay_below_one() {
        let mut rng = Rng::new(3);
        let mut bits = Rng::new(3);
        let mut sum = 0.0;
        for _ in 0..10_000 {
            let value = rng.next_f64();
            assert_eq!(value * 2f64.powi(53), (bits.next_u64() >> 11) as f64);
            assert!((0.0..1.0).contains(&value));
            sum += value;
        }
        assert!((sum / 10_000.0 - 0.5).abs() < 0.01, "mean {}", sum / 1e4);
    }

    #[test]
    fn next_below_covers_its_range_evenly() {
        let mut rng = Rng::new(4);
        let mut counts = [0u32; 7];
        for _ in 0..70_000 {
            counts[rng.next_below(7) as usize] += 1;
        }
        for count in counts {
            assert!((9_500..10_500).contains(&count), "{counts:?}");
        }
        assert_eq!(rng.next_below(0), 0);
        assert_eq!(rng.next_below(1), 0);
        assert!(rng.next_below(u64::MAX) < u64::MAX);
    }

    #[test]
    fn exp_neg_agrees_with_std() {
        for i in 0..=708_000 {
            let x = f64::from(i) * 0.001;
            assert_close(exp_neg(x), (-x).exp(), &format!("exp_neg({x})"));
        }
        for x in [f64::MIN_POSITIVE, 1e-300, 1e-17, 1e-9, 1e-5] {
            assert_close(exp_neg(x), (-x).exp(), &format!("exp_neg({x})"));
        }
    }

    #[test]
    fn exp_neg_at_and_beyond_its_range() {
        assert_eq!(exp_neg(0.0), 1.0);
        assert_eq!(exp_neg(-0.0), 1.0);
        assert_eq!(exp_neg(-3.0), 1.0);
        assert!(exp_neg(708.0) > 0.0);
        for x in [708.1, 745.0, 1e300, f64::INFINITY] {
            assert_eq!(exp_neg(x), 0.0);
        }
        assert!(exp_neg(f64::NAN).is_nan());
    }

    #[test]
    fn ln_table_agrees_with_std() {
        let table = LnTable::new(100_000);
        assert_eq!(table.ln(0), f64::NEG_INFINITY);
        assert_eq!(table.ln(1), 0.0);
        for n in 2..=100_000 {
            assert_close(table.ln(n), f64::from(n).ln(), &format!("ln({n})"));
        }
        assert_close(LnTable::new(3).ln(3), 3f64.ln(), "ln(3)");
        assert_close(ln_whole(u32::MAX), f64::from(u32::MAX).ln(), "ln(u32::MAX)");
    }
}
