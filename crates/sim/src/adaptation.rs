//! The adaptation controller: a band for the share of clustered particles, and the control law
//! that turns a reading of that share into one bias for every matrix weight.
//!
//! This module holds data and pure functions only. It takes no reading itself.

use crate::SimError;
use crate::rules::is_valid_value;

/// The largest size of a bias, and so the largest `bias_limit`. Weights are in `[-1, 1]`, so a
/// bias of 2 already takes every weight to one end.
pub(crate) const MAX_BIAS: f32 = 2.0;

/// A proportional-integral controller that holds the share of clustered particles
/// ([`Metrics::clustered_fraction`](crate::Metrics::clustered_fraction)) between `low` and
/// `high` by adding one bias to every weight of the matrix.
///
/// The fields are public because an adaptation is only checked when it enters a
/// [`RuleSet`](crate::RuleSet), or by [`Adaptation::validate`]. With both gains at zero from
/// the start of a run the controller measures and never acts; a bias carried over by
/// [`Simulation::set_rules`](crate::Simulation::set_rules) is held, not removed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adaptation {
    /// The lower end of the band; `0 <= low < high`.
    pub low: f32,
    /// The upper end of the band; `low < high <= 1`.
    pub high: f32,
    /// Steps between readings, at least 1.
    pub every: u32,
    /// Bias per second, per unit of error. Not negative.
    pub integral_gain: f32,
    /// Bias per unit of error. Not negative.
    pub proportional_gain: f32,
    /// The bias stays in `[-bias_limit, bias_limit]`. In `[0, 2]`.
    pub bias_limit: f32,
}

impl Adaptation {
    /// Checks every field, then the band.
    ///
    /// The first failure is reported: the six fields in declaration order as
    /// [`SimError::InvalidAdaptation`] with the field's name, then `low < high` as
    /// [`SimError::EmptyAdaptationBand`]. A float must be finite, not negative, and zero or a
    /// normal number, like a [`Params`](crate::Params) value; `low` and `high` must also be at
    /// most 1 and `bias_limit` at most 2. `every` must be at least 1.
    pub fn validate(&self) -> Result<(), SimError> {
        let in_range = |value: f32, max: f32| is_valid_value(value) && value <= max;
        let all = [
            ("low", f64::from(self.low), in_range(self.low, 1.0)),
            ("high", f64::from(self.high), in_range(self.high, 1.0)),
            ("every", f64::from(self.every), self.every >= 1),
            (
                "integral_gain",
                f64::from(self.integral_gain),
                is_valid_value(self.integral_gain),
            ),
            (
                "proportional_gain",
                f64::from(self.proportional_gain),
                is_valid_value(self.proportional_gain),
            ),
            (
                "bias_limit",
                f64::from(self.bias_limit),
                in_range(self.bias_limit, MAX_BIAS),
            ),
        ];
        for (field, value, valid) in all {
            if !valid {
                return Err(SimError::InvalidAdaptation { field, value });
            }
        }
        if self.low < self.high {
            Ok(())
        } else {
            Err(SimError::EmptyAdaptationBand {
                low: self.low,
                high: self.high,
            })
        }
    }

    /// Whether a reading is in the band, both ends included.
    ///
    /// The comparison is made in `f32`, the type of the ends: `0.4_f32` is slightly above
    /// 0.4, so comparing in `f64` would put a reading of exactly 0.4 outside a band that
    /// starts at 0.4. NaN is in no band.
    pub fn contains(&self, reading: f64) -> bool {
        (self.low..=self.high).contains(&(reading as f32))
    }

    /// The control law, and the only place it lives. Returns the new `(integral, bias)`.
    ///
    /// `integral` is the value returned by the previous call (0 at the start), `reading` the
    /// measured share, and `period` the time between readings in seconds. The error is the
    /// middle of the band minus the reading, so too few clustered particles raise the bias.
    ///
    /// The integral is clamped to the same limit as the bias, so it cannot wind up while the
    /// target is out of reach. All arguments must be finite, and the adaptation valid.
    pub(crate) fn update(&self, integral: f64, reading: f64, period: f64) -> (f64, f32) {
        let limit = f64::from(self.bias_limit);
        let error = (f64::from(self.low) + f64::from(self.high)) / 2.0 - reading;
        let integral =
            (integral + f64::from(self.integral_gain) * period * error).clamp(-limit, limit);
        let bias = (integral + f64::from(self.proportional_gain) * error).clamp(-limit, limit);
        // The limit is an `f32`, so rounding cannot take the bias past it.
        (integral, bias as f32)
    }
}

/// What the controller of a running simulation last measured and did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptationStatus {
    /// The last measured share of clustered particles, or `None` before the first reading.
    pub reading: Option<f64>,
    /// The bias in force.
    pub bias: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A valid controller whose numbers are exact in binary, with the middle of the band at
    /// 0.5.
    fn exact() -> Adaptation {
        Adaptation {
            low: 0.25,
            high: 0.75,
            every: 20,
            integral_gain: 0.5,
            proportional_gain: 0.25,
            bias_limit: 2.0,
        }
    }

    type Setter = fn(&mut Adaptation, f32);

    /// One setter per float field, in declaration order, with the field's largest value.
    const FLOATS: [(&str, Setter, f32); 5] = [
        ("low", |a, v| a.low = v, 1.0),
        ("high", |a, v| a.high = v, 1.0),
        ("integral_gain", |a, v| a.integral_gain = v, f32::MAX),
        (
            "proportional_gain",
            |a, v| a.proportional_gain = v,
            f32::MAX,
        ),
        ("bias_limit", |a, v| a.bias_limit = v, 2.0),
    ];

    /// Asserts that `validate` names this field and value. Compares by bits, since the value
    /// can be NaN.
    fn assert_rejected(adaptation: &Adaptation, name: &str, bad: f64) {
        let result = adaptation.validate();
        assert!(
            matches!(
                result,
                Err(SimError::InvalidAdaptation { field, value })
                    if field == name && value.to_bits() == bad.to_bits()
            ),
            "{name} = {bad:?}: {result:?}"
        );
    }

    #[test]
    fn update_follows_the_formula() {
        // error = 0.5, integral = 0.125 + 0.5 * 2 * 0.5, bias = integral + 0.25 * 0.5.
        assert_eq!(exact().update(0.125, 0.0, 2.0), (0.625, 0.75));
        // error = -0.25, integral = 0.125 - 0.25, bias = integral - 0.0625.
        assert_eq!(exact().update(0.125, 0.75, 2.0), (-0.125, -0.1875));
    }

    #[test]
    fn a_low_reading_raises_the_bias_and_a_high_one_lowers_it() {
        let (integral, bias) = exact().update(0.0, 0.1, 1.0 / 3.0);
        assert!(integral > 0.0 && bias > 0.0, "{integral}, {bias}");
        let (integral, bias) = exact().update(0.0, 0.9, 1.0 / 3.0);
        assert!(integral < 0.0 && bias < 0.0, "{integral}, {bias}");
        // At the middle of the band the integral keeps its value and is the whole bias.
        assert_eq!(exact().update(0.375, 0.5, 1.0 / 3.0), (0.375, 0.375));
    }

    #[test]
    fn integral_and_bias_are_clamped_separately() {
        let limited = Adaptation {
            bias_limit: 0.5,
            ..exact()
        };
        // The integral alone goes past the limit: 0.5 * 100 * 0.5 = 25.
        assert_eq!(limited.update(0.0, 0.0, 100.0), (0.5, 0.5));
        assert_eq!(limited.update(0.0, 1.0, 100.0), (-0.5, -0.5));
        // The integral stays inside at 0.4375 and only the sum, 0.5625, goes past.
        assert_eq!(limited.update(0.3125, 0.0, 0.5), (0.4375, 0.5));
        assert_eq!(limited.update(-0.3125, 1.0, 0.5), (-0.4375, -0.5));
        // The integral is clamped before the proportional part is added: 0.5 - 0.125, and not
        // the clamped value of 10 - 0.125.
        let no_integral = Adaptation {
            integral_gain: 0.0,
            ..limited
        };
        assert_eq!(no_integral.update(10.0, 1.0, 1.0), (0.5, 0.375));
    }

    #[test]
    fn a_limit_that_is_not_exact_in_binary_is_never_passed() {
        let limited = Adaptation {
            bias_limit: 0.1,
            ..exact()
        };
        assert_eq!(limited.update(0.0, 0.0, 1e6), (f64::from(0.1_f32), 0.1));
        assert_eq!(limited.update(0.0, 1.0, 1e6), (f64::from(-0.1_f32), -0.1));
    }

    #[test]
    fn the_integral_does_not_wind_up() {
        // Readings of 1 needed to bring the bias below zero after `stuck` readings of 0.
        let recovery = |stuck: u32| {
            let mut integral = 0.0;
            for _ in 0..stuck {
                (integral, _) = exact().update(integral, 0.0, 1.0);
            }
            assert_eq!(integral, 2.0);
            let mut count = 0;
            loop {
                let (next, bias) = exact().update(integral, 1.0, 1.0);
                integral = next;
                count += 1;
                if bias < 0.0 {
                    return count;
                }
            }
        };
        // The integral falls by 0.25 per reading from 2, and the proportional part is
        // -0.125, so the bias is 0.125 after 7 readings and -0.125 after 8.
        assert_eq!(recovery(8), 8);
        assert_eq!(recovery(10_000), 8);
    }

    #[test]
    fn zero_gains_never_move_the_bias() {
        let idle = Adaptation {
            integral_gain: 0.0,
            proportional_gain: 0.0,
            ..exact()
        };
        let mut integral = 0.0;
        for reading in [0.0, 1.0, 0.3, 0.5, 0.9] {
            let (next, bias) = idle.update(integral, reading, 1.0 / 3.0);
            assert_eq!((next, bias), (0.0, 0.0));
            integral = next;
        }
        // Each gain works alone.
        let integral_only = Adaptation {
            proportional_gain: 0.0,
            ..exact()
        };
        assert_eq!(integral_only.update(0.0, 0.0, 1.0), (0.25, 0.25));
        let proportional_only = Adaptation {
            integral_gain: 0.0,
            ..exact()
        };
        assert_eq!(proportional_only.update(0.0, 0.0, 1.0), (0.0, 0.125));
    }

    #[test]
    fn a_limit_of_zero_holds_the_bias_at_zero() {
        let held = Adaptation {
            bias_limit: 0.0,
            ..exact()
        };
        assert_eq!(held.validate(), Ok(()));
        for reading in [0.0, 0.5, 1.0] {
            assert_eq!(held.update(0.0, reading, 1.0), (0.0, 0.0));
        }
    }

    #[test]
    fn update_stays_finite_for_the_largest_valid_values() {
        let extreme = Adaptation {
            integral_gain: f32::MAX,
            proportional_gain: f32::MAX,
            ..exact()
        };
        assert_eq!(extreme.validate(), Ok(()));
        let period = f64::from(u32::MAX) * f64::from(f32::MAX);
        assert_eq!(extreme.update(0.0, 0.0, period), (2.0, 2.0));
        assert_eq!(extreme.update(2.0, 1.0, period), (-2.0, -2.0));
    }

    #[test]
    fn contains_includes_both_ends() {
        let band = Adaptation {
            low: 0.4,
            high: 0.6,
            ..exact()
        };
        // 0.4 as f64 is below 0.4 as f32, which is what makes the f32 comparison necessary.
        assert!(0.4_f64 < f64::from(0.4_f32));
        for inside in [0.4, f64::from(0.4_f32), 0.5, 0.6, f64::from(0.6_f32)] {
            assert!(band.contains(inside), "{inside}");
        }
        for outside in [
            0.0,
            0.399,
            f64::from(0.4_f32.next_down()),
            f64::from(0.6_f32.next_up()),
            0.601,
            1.0,
            f64::NAN,
        ] {
            assert!(!band.contains(outside), "{outside}");
        }
        let whole = Adaptation {
            low: 0.0,
            high: 1.0,
            ..exact()
        };
        assert!(whole.contains(0.0) && whole.contains(1.0));
    }

    #[test]
    fn validate_accepts_the_ends_of_every_range() {
        assert_eq!(exact().validate(), Ok(()));
        let least = Adaptation {
            low: 0.0,
            high: f32::MIN_POSITIVE,
            every: 1,
            integral_gain: 0.0,
            proportional_gain: 0.0,
            bias_limit: 0.0,
        };
        assert_eq!(least.validate(), Ok(()));
        let most = Adaptation {
            low: 1.0_f32.next_down(),
            high: 1.0,
            every: u32::MAX,
            integral_gain: f32::MAX,
            proportional_gain: f32::MAX,
            bias_limit: 2.0,
        };
        assert_eq!(most.validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_a_bad_value_in_every_field() {
        for (name, set, max) in FLOATS {
            for bad in [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                -1.0,
                -f32::MIN_POSITIVE,
                f32::from_bits(1),
                // Above the largest value; infinity for a gain, which has no other bound.
                max.next_up(),
            ] {
                let mut adaptation = exact();
                set(&mut adaptation, bad);
                assert_rejected(&adaptation, name, f64::from(bad));
            }
        }
        let never = Adaptation {
            every: 0,
            ..exact()
        };
        assert_rejected(&never, "every", 0.0);
    }

    #[test]
    fn validate_rejects_an_empty_band() {
        for (low, high) in [(0.5, 0.5), (0.6, 0.4), (0.0, 0.0), (1.0, 1.0)] {
            let empty = Adaptation {
                low,
                high,
                ..exact()
            };
            assert_eq!(
                empty.validate(),
                Err(SimError::EmptyAdaptationBand { low, high })
            );
        }
    }

    #[test]
    fn validate_reports_fields_in_declaration_order_and_the_band_last() {
        // Everything is wrong; mending the reported field uncovers the next one.
        let mut adaptation = Adaptation {
            low: -1.0,
            high: -2.0,
            every: 0,
            integral_gain: -3.0,
            proportional_gain: -4.0,
            bias_limit: -5.0,
        };
        assert_rejected(&adaptation, "low", -1.0);
        adaptation.low = 0.75;
        assert_rejected(&adaptation, "high", -2.0);
        adaptation.high = 0.25;
        assert_rejected(&adaptation, "every", 0.0);
        adaptation.every = 1;
        assert_rejected(&adaptation, "integral_gain", -3.0);
        adaptation.integral_gain = 0.0;
        assert_rejected(&adaptation, "proportional_gain", -4.0);
        adaptation.proportional_gain = 0.0;
        assert_rejected(&adaptation, "bias_limit", -5.0);
        adaptation.bias_limit = 0.0;
        assert_eq!(
            adaptation.validate(),
            Err(SimError::EmptyAdaptationBand {
                low: 0.75,
                high: 0.25
            })
        );
        adaptation.low = 0.125;
        assert_eq!(adaptation.validate(), Ok(()));
    }
}
