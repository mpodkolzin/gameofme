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

/// The stream tag of the conversion draw. A later mechanism that needs its own stateless
/// draws takes another tag, so the two never share values for the same arguments.
const CONVERSION_STREAM: u64 = 0x636F_6E76_6572_7431;

/// One frozen SplitMix64 round: the first output of a generator seeded with `z`.
fn mix(z: u64) -> u64 {
    Rng::new(z).next_u64()
}

/// A uniform value in `[0, 1)` that depends only on its arguments: whether the particle with
/// index `source` converts the one with index `target` in the step taken from step count
/// `step`, under the chance seed `seed`.
///
/// It holds no state and advances no [`Rng`], so the value cannot depend on the order in which
/// pairs are visited, on the neighbour search, or on any other draw. The result is below 1,
/// so a probability of `1.0` always passes `chance(..) < probability` and `0.0` never does.
///
/// The definition is frozen by the reference-vector test below: the tag is mixed with the
/// seed, then the step, the target and the source are folded in with one round each, and the
/// top 24 bits are scaled as [`Rng::next_f32`] scales them.
pub(crate) fn chance(seed: u64, step: u64, target: usize, source: usize) -> f32 {
    let mut h = mix(seed ^ CONVERSION_STREAM);
    h = mix(h ^ step);
    h = mix(h ^ target as u64);
    h = mix(h ^ source as u64);
    (h >> 40) as f32 * (1.0 / 16_777_216.0)
}

/// The stream tag of the spawn-energy stagger ("energy01" in ASCII).
const ENERGY_STREAM: u64 = 0x656E_6572_6779_3031;

/// A value in `(0, 1]` that depends only on the particle index: the share of its colour's
/// initial energy a particle starts a run with (design 07, section 12.1).
///
/// Like [`chance`] it holds no state and advances no [`Rng`], so the spawn stream is
/// untouched by it. It does not take the chance seed, which is set after construction: the
/// stagger is the same for every seed. The value is one minus a 24-bit fraction in `[0, 1)`,
/// which is exact in `f32`, so the smallest result is `2^-24` and the largest is 1.
pub(crate) fn spawn_fraction(index: usize) -> f32 {
    1.0 - (mix(ENERGY_STREAM ^ index as u64) >> 40) as f32 * (1.0 / 16_777_216.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SplitMix64's output for a state that already had the increment added, written out
    /// here so the reference below does not call the code under test.
    fn reference_round(z: u64) -> u64 {
        let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The 64 bits behind `chance`, by the arithmetic of the design (section 3.2) written
    /// out independently of `chance`, `mix` and `Rng`.
    fn reference_bits(seed: u64, step: u64, target: u64, source: u64) -> u64 {
        // "convert1" in ASCII.
        let tag = u64::from_be_bytes(*b"convert1");
        let h = reference_round(seed ^ tag);
        let h = reference_round(h ^ step);
        let h = reference_round(h ^ target);
        reference_round(h ^ source)
    }

    fn reference_chance(seed: u64, step: u64, target: u64, source: u64) -> f32 {
        (reference_bits(seed, step, target, source) >> 40) as f32 / 16_777_216.0
    }

    #[test]
    fn the_conversion_tag_is_the_design_constant() {
        assert_eq!(CONVERSION_STREAM, 0x636F_6E76_6572_7431);
        assert_eq!(CONVERSION_STREAM, u64::from_be_bytes(*b"convert1"));
    }

    #[test]
    fn chance_matches_reference_vectors() {
        // Pinned bit patterns: a change to the tag, the order of the mixes or the scaling
        // changes these. Each value is also checked against the arithmetic written out in
        // `reference_chance`, so the pins and that arithmetic guard each other.
        let pinned: [((u64, u64, usize, usize), u32); 6] = [
            ((0, 0, 0, 0), PINNED[0]),
            ((1, 0, 0, 1), PINNED[1]),
            ((1, 1, 0, 1), PINNED[2]),
            ((1, 0, 1, 0), PINNED[3]),
            ((42, 5_999, 999, 0), PINNED[4]),
            // The largest indices that are the same on 32-bit and 64-bit hosts.
            (
                (u64::MAX, u64::MAX, u32::MAX as usize, u32::MAX as usize),
                PINNED[5],
            ),
        ];
        for ((seed, step, target, source), bits) in pinned {
            let value = chance(seed, step, target, source);
            assert_eq!(
                value.to_bits(),
                reference_chance(seed, step, target as u64, source as u64).to_bits(),
                "chance({seed}, {step}, {target}, {source}) against the written-out arithmetic"
            );
            assert_eq!(
                value.to_bits(),
                bits,
                "chance({seed}, {step}, {target}, {source}) = {value} ({:#010X})",
                value.to_bits()
            );
        }
    }

    /// `f32::to_bits` of the six reference vectors above: 0.41842043, 0.4942001, 0.7263525,
    /// 0.18746424, 0.38524252 and 0.20790678. Computed outside this crate (the same arithmetic
    /// in a Python script) when the function was written, on 2026-12-16; the last row was
    /// recomputed the same way when its indices changed from `usize::MAX` to `u32::MAX`.
    const PINNED: [u32; 6] = [
        0x3ED6_3B34,
        0x3EFD_07CC,
        0x3F39_F23D,
        0x3E3F_F6A0,
        0x3EC5_3E82,
        0x3E54_E584,
    ];

    #[test]
    fn chance_agrees_with_the_written_out_arithmetic_over_many_arguments() {
        let mut rng = Rng::new(2026);
        for _ in 0..2_000 {
            let (seed, step) = (rng.next_u64(), rng.next_u64() >> 40);
            let (target, source) = (rng.next_below(5_000), rng.next_below(5_000));
            assert_eq!(
                chance(seed, step, target as usize, source as usize).to_bits(),
                reference_chance(seed, step, target as u64, source as u64).to_bits(),
                "chance({seed}, {step}, {target}, {source})"
            );
        }
    }

    #[test]
    fn chance_is_in_the_unit_interval_and_never_one() {
        let (mut min, mut max) = (f32::MAX, f32::MIN);
        let mut sum = 0.0_f64;
        let mut count = 0_u32;
        for step in 0..50 {
            for target in 0..40 {
                for source in 0..40 {
                    let value = chance(7, step, target, source);
                    assert!(
                        (0.0..1.0).contains(&value),
                        "chance(7, {step}, {target}, {source}) = {value}"
                    );
                    min = min.min(value);
                    max = max.max(value);
                    sum += value as f64;
                    count += 1;
                }
            }
        }
        // 80,000 draws spread over the interval and average one half.
        assert!(min < 0.001, "smallest draw was {min}");
        assert!(max > 0.999, "largest draw was {max}");
        let mean = sum / count as f64;
        assert!((mean - 0.5).abs() < 0.01, "mean draw was {mean}");
    }

    #[test]
    fn the_largest_possible_chance_is_below_one() {
        // The top 24 bits all set is the largest value the scaling can produce.
        let largest = (u64::MAX >> 40) as f32 * (1.0 / 16_777_216.0);
        assert!(largest < 1.0);
        assert_eq!(largest, 1.0 - 1.0 / 16_777_216.0);
    }

    #[test]
    fn chance_passes_about_the_stated_share_of_draws() {
        for probability in [0.1_f32, 0.3, 0.9] {
            let passed = (0..100_000)
                .filter(|&source| chance(3, 17, 5, source) < probability)
                .count();
            let share = passed as f64 / 100_000.0;
            assert!(
                (share - probability as f64).abs() < 0.01,
                "probability {probability}: {share} of the draws passed"
            );
        }
    }

    #[test]
    fn every_argument_of_chance_matters() {
        // Changing one argument at a time changes nearly every value; equal values would
        // mean that argument is not mixed in.
        let differing = |other: &dyn Fn(u64) -> f32| -> usize {
            (0..1_000_u64)
                .filter(|&k| chance(k, k + 1, k as usize + 2, k as usize + 3) != other(k))
                .count()
        };
        let by_seed = differing(&|k| chance(k + 1_000, k + 1, k as usize + 2, k as usize + 3));
        let by_step = differing(&|k| chance(k, k + 2, k as usize + 2, k as usize + 3));
        let by_target = differing(&|k| chance(k, k + 1, k as usize + 3, k as usize + 3));
        let by_source = differing(&|k| chance(k, k + 1, k as usize + 2, k as usize + 4));
        for (name, count) in [
            ("seed", by_seed),
            ("step", by_step),
            ("target", by_target),
            ("source", by_source),
        ] {
            assert!(count >= 999, "{name}: only {count} of 1000 values changed");
        }
    }

    #[test]
    fn target_and_source_are_not_interchangeable() {
        // Who converts whom is a different draw from the reverse.
        let swapped = (0..1_000)
            .filter(|&k| chance(9, 4, k, k + 1) == chance(9, 4, k + 1, k))
            .count();
        assert!(swapped <= 1, "{swapped} of 1000 swapped pairs were equal");
    }

    #[test]
    fn chance_is_a_pure_function() {
        assert_eq!(
            chance(11, 22, 33, 44).to_bits(),
            chance(11, 22, 33, 44).to_bits()
        );
    }

    // --- spawn_fraction ---

    /// `spawn_fraction` by the arithmetic of the design (section 12.1) written out
    /// independently of `spawn_fraction`, `mix` and `Rng`.
    fn reference_fraction(index: u64) -> f32 {
        let tag = u64::from_be_bytes(*b"energy01");
        1.0 - (reference_round(tag ^ index) >> 40) as f32 / 16_777_216.0
    }

    #[test]
    fn the_energy_tag_is_the_design_constant_and_not_the_conversion_tag() {
        assert_eq!(ENERGY_STREAM, 0x656E_6572_6779_3031);
        assert_eq!(ENERGY_STREAM, u64::from_be_bytes(*b"energy01"));
        assert_ne!(ENERGY_STREAM, CONVERSION_STREAM);
    }

    #[test]
    fn spawn_fraction_matches_reference_vectors() {
        // `f32::to_bits` of 0.92608523, 0.27190721, 0.5424354, 0.09427017, 0.48318797 and
        // 0.05197561. Computed outside this crate (the same arithmetic in a Python script)
        // when the function was written, on 2026-12-18. The last index is the largest that
        // is the same on 32-bit and 64-bit hosts.
        let pinned: [(usize, u32); 6] = [
            (0, 0x3F6D_13EC),
            (1, 0x3E8B_376C),
            (2, 0x3F0A_DD0C),
            (999, 0x3DC1_10B8),
            (4_999, 0x3EF7_646A),
            (u32::MAX as usize, 0x3D54_E460),
        ];
        for (index, bits) in pinned {
            let value = spawn_fraction(index);
            assert_eq!(
                value.to_bits(),
                reference_fraction(index as u64).to_bits(),
                "spawn_fraction({index}) against the written-out arithmetic"
            );
            assert_eq!(
                value.to_bits(),
                bits,
                "spawn_fraction({index}) = {value} ({:#010X})",
                value.to_bits()
            );
        }
    }

    #[test]
    fn spawn_fraction_is_above_zero_and_at_most_one() {
        let (mut min, mut max) = (f32::MAX, f32::MIN);
        let mut sum = 0.0_f64;
        for index in 0..100_000 {
            let value = spawn_fraction(index);
            assert!(
                value > 0.0 && value <= 1.0,
                "spawn_fraction({index}) = {value}"
            );
            assert_eq!(
                value.to_bits(),
                reference_fraction(index as u64).to_bits(),
                "spawn_fraction({index})"
            );
            min = min.min(value);
            max = max.max(value);
            sum += value as f64;
        }
        // 100,000 values spread over the interval and average one half.
        assert!(min < 0.001, "smallest fraction was {min}");
        assert!(max > 0.999, "largest fraction was {max}");
        let mean = sum / 100_000.0;
        assert!((mean - 0.5).abs() < 0.01, "mean fraction was {mean}");
    }

    #[test]
    fn the_extreme_spawn_fractions_are_exact_and_inside_the_range() {
        // The 24-bit fraction is exact in `f32`, and so is one minus it: the two ends of
        // what the scaling can produce are 1 and 2^-24, never 0.
        let scale = 1.0_f32 / 16_777_216.0;
        let smallest = 1.0 - (u64::MAX >> 40) as f32 * scale;
        let largest = 1.0 - 0.0 * scale;
        assert_eq!(smallest, scale);
        assert!(smallest > 0.0);
        assert_eq!(largest, 1.0);
    }

    #[test]
    fn spawn_fraction_is_a_pure_function_of_the_index() {
        assert_eq!(spawn_fraction(77).to_bits(), spawn_fraction(77).to_bits());
        let differing = (0..1_000)
            .filter(|&index| spawn_fraction(index) != spawn_fraction(index + 1))
            .count();
        assert!(
            differing >= 999,
            "only {differing} of 1000 neighbours differ"
        );
    }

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
