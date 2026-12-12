//! Rule sets: the interaction matrix, the shared parameters, and the force curve.

use crate::{Rng, SimError};

/// The parameters shared by every colour pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Below this distance particles repel regardless of the matrix.
    pub r_repel: f32,
    /// The distance at which the matrix weight applies in full.
    pub r_peak: f32,
    /// At and beyond this distance there is no interaction.
    pub r_attract: f32,
    /// Multiplies the summed force before it changes the velocity.
    pub force_strength: f32,
    /// Velocity decays by `exp(-friction * dt)` every step.
    pub friction: f32,
    /// Cap on a particle's speed. After a step, speed is at most `max_speed * (1.0 + 1e-6)`:
    /// rounding in the final cast to `f32` can leave it about 6e-8 (relative) over.
    pub max_speed: f32,
}

impl Default for Params {
    fn default() -> Params {
        Params {
            r_repel: 25.0,
            r_peak: 50.0,
            r_attract: 75.0,
            force_strength: 100.0,
            friction: 2.0,
            max_speed: 200.0,
        }
    }
}

impl Params {
    /// Checks that all six values are finite, not negative, and either zero or a normal
    /// number, and that `r_repel <= r_peak <= r_attract`. Zero is allowed everywhere.
    ///
    /// Subnormal values are rejected because arithmetic on them loses too much precision for
    /// the step to keep its promises: a subnormal `max_speed`, for example, cannot be honoured.
    ///
    /// The first failure is reported: the six values in declaration order as `InvalidParam`
    /// with the field's name, then the ordering of the radii as `UnorderedRadii`.
    pub fn validate(&self) -> Result<(), SimError> {
        let all = [
            ("r_repel", self.r_repel),
            ("r_peak", self.r_peak),
            ("r_attract", self.r_attract),
            ("force_strength", self.force_strength),
            ("friction", self.friction),
            ("max_speed", self.max_speed),
        ];
        for (field, value) in all {
            if !(value.is_finite() && value >= 0.0 && (value == 0.0 || value.is_normal())) {
                return Err(SimError::InvalidParam { field, value });
            }
        }
        if self.r_repel <= self.r_peak && self.r_peak <= self.r_attract {
            Ok(())
        } else {
            Err(SimError::UnorderedRadii {
                r_repel: self.r_repel,
                r_peak: self.r_peak,
                r_attract: self.r_attract,
            })
        }
    }
}

/// An interaction matrix with its parameters. A `RuleSet` that exists is valid: the fields
/// are private and every constructor validates.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleSet {
    colours: usize,
    matrix: Vec<f32>,
    params: Params,
}

impl RuleSet {
    /// The largest colour count, set by particle colours being `u8` indices.
    pub const MAX_COLOURS: usize = 256;

    /// Builds a rule set from a row-major matrix.
    ///
    /// Requires `1 <= colours <= 256`, `matrix.len() == colours * colours`, every weight
    /// finite and in `[-1, 1]`, and valid `params`.
    ///
    /// The first failure is reported, in this order: the colour count, the matrix length, the
    /// first bad weight in row-major order (row = subject, column = other, both from zero),
    /// then the parameters in the order of [`Params::validate`].
    pub fn new(colours: usize, matrix: Vec<f32>, params: Params) -> Result<RuleSet, SimError> {
        if !(1..=Self::MAX_COLOURS).contains(&colours) {
            return Err(SimError::InvalidColourCount { colours });
        }
        if matrix.len() != colours * colours {
            return Err(SimError::InvalidMatrixLength {
                colours,
                len: matrix.len(),
            });
        }
        // `contains` is false for NaN, so this also rejects non-finite weights.
        if let Some(index) = matrix.iter().position(|w| !(-1.0..=1.0).contains(w)) {
            return Err(SimError::InvalidWeight {
                subject: index / colours,
                other: index % colours,
                value: matrix[index],
            });
        }
        params.validate()?;
        Ok(RuleSet {
            colours,
            matrix,
            params,
        })
    }

    /// Builds a rule set with random weights, drawn in row-major order as
    /// `next_f32() * 2.0 - 1.0`. Nothing is drawn if `colours` or `params` is invalid.
    pub fn random(colours: usize, params: Params, rng: &mut Rng) -> Result<RuleSet, SimError> {
        if !(1..=Self::MAX_COLOURS).contains(&colours) {
            return Err(SimError::InvalidColourCount { colours });
        }
        params.validate()?;
        let matrix = (0..colours * colours)
            .map(|_| rng.next_f32() * 2.0 - 1.0)
            .collect();
        RuleSet::new(colours, matrix, params)
    }

    /// The number of colours.
    pub fn colours(&self) -> usize {
        self.colours
    }

    /// The shared parameters.
    pub fn params(&self) -> &Params {
        &self.params
    }

    /// The weights in row-major order; the length is `colours * colours`.
    pub fn matrix(&self) -> &[f32] {
        &self.matrix
    }

    /// The weight for the force **on** a particle of colour `subject` **from** a neighbour of
    /// colour `other`. Positive means the subject is pulled toward the other.
    ///
    /// Panics if either colour is not below `colours()`.
    pub fn weight(&self, subject: u8, other: u8) -> f32 {
        let (subject, other) = (subject as usize, other as usize);
        assert!(
            subject < self.colours && other < self.colours,
            "colour out of range"
        );
        self.matrix[subject * self.colours + other]
    }

    /// The weights for the force on a particle of colour `subject`, indexed by the other
    /// particle's colour. The step fetches this once per particle instead of calling
    /// [`RuleSet::weight`] once per pair.
    ///
    /// Panics if `subject` is not below `colours()`.
    pub(crate) fn row(&self, subject: u8) -> &[f32] {
        let start = subject as usize * self.colours;
        &self.matrix[start..start + self.colours]
    }
}

/// Signed force magnitude at distance `d`. Positive pulls the subject toward the other
/// particle.
///
/// The parenthesisation is fixed by the design (section 1.3): every denominator is greater
/// than zero because of the branch that guards it, and `weight * (a / a)` is exactly
/// `weight`.
pub fn force(d: f32, weight: f32, p: &Params) -> f32 {
    if d >= p.r_attract {
        0.0
    } else if d < p.r_repel {
        d / p.r_repel - 1.0
    } else if d < p.r_peak {
        weight * ((d - p.r_repel) / (p.r_peak - p.r_repel))
    } else {
        weight * ((p.r_attract - d) / (p.r_attract - p.r_peak))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEIGHTS: [f32; 2] = [0.5, -0.5];

    fn radii(r_repel: f32, r_peak: f32, r_attract: f32) -> Params {
        Params {
            r_repel,
            r_peak,
            r_attract,
            ..Params::default()
        }
    }

    #[test]
    fn default_params_match_the_reference_values() {
        let p = Params::default();
        assert_eq!(p.r_repel, 25.0);
        assert_eq!(p.r_peak, 50.0);
        assert_eq!(p.r_attract, 75.0);
        assert_eq!(p.force_strength, 100.0);
        assert_eq!(p.friction, 2.0);
        assert_eq!(p.max_speed, 200.0);
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn force_at_each_radius_boundary() {
        let p = Params::default();
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(25.0, w, &p), 0.0);
            assert_eq!(force(50.0, w, &p), w);
            assert_eq!(force(75.0, w, &p), 0.0);
            assert_eq!(force(75.001, w, &p), 0.0);
            assert_eq!(force(1e6, w, &p), 0.0);
            assert_eq!(force(f32::MAX, w, &p), 0.0);
        }
    }

    #[test]
    fn force_at_segment_midpoints() {
        let p = Params::default();
        for w in WEIGHTS {
            assert_eq!(force(12.5, w, &p), -0.5);
            assert_eq!(force(37.5, w, &p), w / 2.0);
            assert_eq!(force(62.5, w, &p), w / 2.0);
        }
    }

    #[test]
    fn repulsion_below_r_repel_ignores_the_weight() {
        let p = Params::default();
        for d in [0.0, 1.0, 12.5, 24.0, 24.999] {
            let reference = force(d, 0.0, &p);
            assert!((-1.0..0.0).contains(&reference), "d = {d}: {reference}");
            for w in [-1.0, -0.5, 0.5, 1.0] {
                assert_eq!(force(d, w, &p), reference);
            }
        }
    }

    #[test]
    fn force_with_full_weight_peaks_at_r_peak() {
        let p = Params::default();
        assert_eq!(force(50.0, 1.0, &p), 1.0);
        assert_eq!(force(50.0, -1.0, &p), -1.0);
        for d in [26.0, 40.0, 49.0, 51.0, 60.0, 74.0] {
            let f = force(d, 1.0, &p);
            assert!(f > 0.0 && f < 1.0, "d = {d}: {f}");
        }
    }

    #[test]
    fn force_with_all_radii_zero_is_zero() {
        let p = radii(0.0, 0.0, 0.0);
        for w in WEIGHTS {
            for d in [0.0, 10.0, 20.0] {
                assert_eq!(force(d, w, &p), 0.0);
            }
        }
    }

    #[test]
    fn force_with_r_repel_equal_to_r_peak() {
        let p = radii(10.0, 10.0, 20.0);
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(10.0, w, &p), w);
            assert_eq!(force(15.0, w, &p), w / 2.0);
            assert_eq!(force(20.0, w, &p), 0.0);
        }
    }

    #[test]
    fn force_with_r_peak_equal_to_r_attract() {
        let p = radii(5.0, 10.0, 10.0);
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(7.5, w, &p), w / 2.0);
            assert_eq!(force(10.0, w, &p), 0.0);
            assert_eq!(force(20.0, w, &p), 0.0);
        }
    }

    #[test]
    fn force_with_all_radii_equal() {
        let p = radii(10.0, 10.0, 10.0);
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(5.0, w, &p), -0.5);
            assert_eq!(force(10.0, w, &p), 0.0);
            assert_eq!(force(20.0, w, &p), 0.0);
        }
    }

    #[test]
    fn force_is_finite_for_every_degenerate_shape() {
        for r in [0.0_f32, 1e-30, 10.0, 1e30, f32::MAX] {
            let shapes = [
                radii(0.0, 0.0, 0.0),
                radii(0.0, 0.0, r),
                radii(0.0, r, r),
                radii(r, r, r),
                radii(r / 2.0, r, r),
                radii(r / 2.0, r / 2.0, r),
            ];
            for p in shapes {
                assert_eq!(p.validate(), Ok(()));
                for w in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                    for d in [0.0, r / 2.0, r, r * 2.0] {
                        let f = force(d, w, &p);
                        assert!(f.is_finite(), "d = {d}, w = {w}, {p:?}: {f}");
                        assert!((-1.0..=1.0).contains(&f), "d = {d}, w = {w}, {p:?}: {f}");
                    }
                }
            }
        }
    }

    /// One setter per parameter, in declaration order.
    type Setter = fn(&mut Params, f32);

    const SETTERS: [(&str, Setter); 6] = [
        ("r_repel", |p, v| p.r_repel = v),
        ("r_peak", |p, v| p.r_peak = v),
        ("r_attract", |p, v| p.r_attract = v),
        ("force_strength", |p, v| p.force_strength = v),
        ("friction", |p, v| p.friction = v),
        ("max_speed", |p, v| p.max_speed = v),
    ];

    /// Default parameters with one field replaced. The radii below the replaced one are set
    /// to zero, so the radii stay ordered and the value under test is the only possible
    /// reason for a rejection.
    fn with_one(name: &str, set: Setter, value: f32) -> Params {
        let mut p = Params::default();
        if name == "r_peak" || name == "r_attract" {
            p.r_repel = 0.0;
        }
        if name == "r_attract" {
            p.r_peak = 0.0;
        }
        set(&mut p, value);
        assert!(p.r_repel <= p.r_peak && p.r_peak <= p.r_attract, "{p:?}");
        p
    }

    fn all_at(fill: f32) -> Params {
        Params {
            r_repel: fill,
            r_peak: fill,
            r_attract: fill,
            force_strength: fill,
            friction: fill,
            max_speed: fill,
        }
    }

    #[test]
    fn validate_rejects_a_subnormal_value_in_every_field() {
        let largest_subnormal = f32::from_bits(0x007F_FFFF);
        assert!(largest_subnormal > 0.0 && !largest_subnormal.is_normal());
        for (name, set) in SETTERS {
            for bad in [f32::from_bits(1), 1e-40, largest_subnormal] {
                let p = with_one(name, set, bad);
                assert_eq!(
                    p.validate(),
                    Err(SimError::InvalidParam {
                        field: name,
                        value: bad
                    }),
                    "{name} = {bad:e}"
                );
            }
        }
        assert_eq!(
            all_at(f32::from_bits(1)).validate(),
            Err(SimError::InvalidParam {
                field: "r_repel",
                value: f32::from_bits(1)
            })
        );
    }

    #[test]
    fn validate_accepts_zero_and_the_smallest_normal_in_every_field() {
        for (name, set) in SETTERS {
            for good in [0.0, f32::MIN_POSITIVE] {
                let p = with_one(name, set, good);
                assert_eq!(p.validate(), Ok(()), "{name} = {good:e}");
            }
        }
        assert_eq!(all_at(0.0).validate(), Ok(()));
        assert_eq!(all_at(f32::MIN_POSITIVE).validate(), Ok(()));
    }

    #[test]
    fn rule_set_constructors_reject_subnormal_params() {
        let bad = Params {
            max_speed: f32::from_bits(1),
            ..Params::default()
        };
        let expected = SimError::InvalidParam {
            field: "max_speed",
            value: f32::from_bits(1),
        };
        assert_eq!(RuleSet::new(1, vec![0.0], bad), Err(expected.clone()));
        assert_eq!(RuleSet::random(1, bad, &mut Rng::new(1)), Err(expected));
    }

    #[test]
    fn validate_accepts_zero_everywhere() {
        let p = Params {
            r_repel: 0.0,
            r_peak: 0.0,
            r_attract: 0.0,
            force_strength: 0.0,
            friction: 0.0,
            max_speed: 0.0,
        };
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_nan_infinite_and_negative_in_every_field() {
        for (name, set) in SETTERS {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
                let mut p = Params::default();
                set(&mut p, bad);
                // The payload can be NaN, which is not equal to itself, so compare by bits.
                assert!(
                    matches!(
                        p.validate(),
                        Err(SimError::InvalidParam { field, value })
                            if field == name && value.to_bits() == bad.to_bits()
                    ),
                    "{p:?}: {:?}",
                    p.validate()
                );
            }
        }
    }

    #[test]
    fn validate_rejects_unordered_radii() {
        for (r_repel, r_peak, r_attract) in
            [(60.0, 50.0, 75.0), (25.0, 80.0, 75.0), (75.0, 50.0, 25.0)]
        {
            assert_eq!(
                radii(r_repel, r_peak, r_attract).validate(),
                Err(SimError::UnorderedRadii {
                    r_repel,
                    r_peak,
                    r_attract
                })
            );
        }
    }

    #[test]
    fn new_stores_matrix_row_major() {
        let rules = RuleSet::new(2, vec![0.1, 0.2, 0.3, 0.4], Params::default()).unwrap();
        assert_eq!(rules.colours(), 2);
        assert_eq!(rules.matrix(), &[0.1, 0.2, 0.3, 0.4]);
        assert_eq!(rules.params(), &Params::default());
        assert_eq!(rules.weight(0, 0), 0.1);
        assert_eq!(rules.weight(0, 1), 0.2);
        assert_eq!(rules.weight(1, 0), 0.3);
        assert_eq!(rules.weight(1, 1), 0.4);
    }

    #[test]
    fn new_accepts_the_weight_limits_and_the_colour_limits() {
        assert!(RuleSet::new(1, vec![-1.0], Params::default()).is_ok());
        assert!(RuleSet::new(1, vec![1.0], Params::default()).is_ok());
        let big = RuleSet::new(256, vec![0.0; 256 * 256], Params::default()).unwrap();
        assert_eq!(big.weight(255, 255), 0.0);
    }

    #[test]
    fn new_rejects_bad_colour_counts() {
        assert_eq!(
            RuleSet::new(0, vec![], Params::default()),
            Err(SimError::InvalidColourCount { colours: 0 })
        );
        assert_eq!(
            RuleSet::new(257, vec![0.0; 257 * 257], Params::default()),
            Err(SimError::InvalidColourCount { colours: 257 })
        );
    }

    #[test]
    fn new_rejects_wrong_matrix_length() {
        for len in [0, 3, 5] {
            assert_eq!(
                RuleSet::new(2, vec![0.0; len], Params::default()),
                Err(SimError::InvalidMatrixLength { colours: 2, len })
            );
        }
    }

    #[test]
    fn new_rejects_out_of_range_and_non_finite_weights() {
        for bad in [
            1.5,
            -1.5,
            1.000_000_1,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            // The payload can be NaN, which is not equal to itself, so compare by bits.
            let result = RuleSet::new(2, vec![0.0, bad, 0.0, 0.0], Params::default());
            assert!(
                matches!(
                    result,
                    Err(SimError::InvalidWeight { subject: 0, other: 1, value })
                        if value.to_bits() == bad.to_bits()
                ),
                "weight {bad}: {result:?}"
            );
        }
    }

    #[test]
    fn new_rejects_invalid_params() {
        let bad = Params {
            friction: f32::NAN,
            ..Params::default()
        };
        assert!(matches!(
            RuleSet::new(1, vec![0.0], bad),
            Err(SimError::InvalidParam { field: "friction", value }) if value.is_nan()
        ));
    }

    #[test]
    #[should_panic(expected = "colour out of range")]
    fn weight_panics_on_a_colour_that_does_not_exist() {
        let rules = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
        // Without the check, (0, 2) would silently alias to (1, 0).
        rules.weight(0, 2);
    }

    #[test]
    fn row_holds_the_same_weights_as_weight() {
        let rules = RuleSet::random(5, Params::default(), &mut Rng::new(9)).unwrap();
        for subject in 0..5u8 {
            let row = rules.row(subject);
            assert_eq!(row.len(), 5);
            for other in 0..5u8 {
                assert_eq!(
                    row[other as usize].to_bits(),
                    rules.weight(subject, other).to_bits(),
                    "subject {subject}, other {other}"
                );
            }
        }
        let big = RuleSet::new(256, vec![0.5; 256 * 256], Params::default()).unwrap();
        assert_eq!(big.row(255), &[0.5; 256]);
    }

    #[test]
    #[should_panic]
    fn row_panics_on_a_colour_that_does_not_exist() {
        let rules = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
        rules.row(2);
    }

    #[test]
    fn random_is_reproducible_and_in_range() {
        let a = RuleSet::random(6, Params::default(), &mut Rng::new(77)).unwrap();
        let b = RuleSet::random(6, Params::default(), &mut Rng::new(77)).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.colours(), 6);
        assert_eq!(a.matrix().len(), 36);
        assert!(a.matrix().iter().all(|w| (-1.0..=1.0).contains(w)));
        // Both signs must appear, or the matrix is not really spanning [-1, 1].
        assert!(a.matrix().iter().any(|w| *w < 0.0));
        assert!(a.matrix().iter().any(|w| *w > 0.0));

        let c = RuleSet::random(6, Params::default(), &mut Rng::new(78)).unwrap();
        assert_ne!(a, c);
    }

    #[test]
    fn random_draws_weights_in_row_major_order() {
        let rules = RuleSet::random(3, Params::default(), &mut Rng::new(5)).unwrap();
        let mut rng = Rng::new(5);
        for subject in 0..3u8 {
            for other in 0..3u8 {
                assert_eq!(rules.weight(subject, other), rng.next_f32() * 2.0 - 1.0);
            }
        }
    }

    #[test]
    fn random_rejects_bad_input_without_drawing() {
        let mut rng = Rng::new(1);
        let untouched = rng.clone();
        assert_eq!(
            RuleSet::random(0, Params::default(), &mut rng),
            Err(SimError::InvalidColourCount { colours: 0 })
        );
        assert_eq!(
            RuleSet::random(257, Params::default(), &mut rng),
            Err(SimError::InvalidColourCount { colours: 257 })
        );
        let bad = Params {
            max_speed: -1.0,
            ..Params::default()
        };
        assert_eq!(
            RuleSet::random(6, bad, &mut rng),
            Err(SimError::InvalidParam {
                field: "max_speed",
                value: -1.0
            })
        );
        assert_eq!(rng, untouched);
    }

    // --- which value an error names, and which failure is reported first ---

    #[test]
    fn each_parameter_reports_its_own_name_for_every_kind_of_bad_value() {
        let largest_subnormal = f32::from_bits(0x007F_FFFF);
        let bad_values = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            -f32::MIN_POSITIVE,
            f32::from_bits(1),
            largest_subnormal,
        ];
        for (name, set) in SETTERS {
            for bad in bad_values {
                // Every other field keeps its default, so the radii may also be out of order;
                // the named field must still be the one reported.
                let mut p = Params::default();
                set(&mut p, bad);
                for result in [p.validate(), RuleSet::new(1, vec![0.0], p).map(|_| ())] {
                    assert!(
                        matches!(
                            result,
                            Err(SimError::InvalidParam { field, value })
                                if field == name && value.to_bits() == bad.to_bits()
                        ),
                        "{name} = {bad:e}: {result:?}"
                    );
                    let message = result.unwrap_err().to_string();
                    assert!(message.contains(name), "{message:?}");
                }
            }
        }
    }

    #[test]
    fn the_first_bad_parameter_in_declaration_order_is_reported() {
        for first in 0..SETTERS.len() {
            // Every field from `first` onward is bad; the earlier ones are zero, which is valid.
            let mut p = all_at(0.0);
            for (_, set) in &SETTERS[first..] {
                set(&mut p, -1.0);
            }
            assert_eq!(
                p.validate(),
                Err(SimError::InvalidParam {
                    field: SETTERS[first].0,
                    value: -1.0
                })
            );
        }
    }

    #[test]
    fn a_bad_parameter_is_reported_before_unordered_radii() {
        let p = Params {
            friction: -1.0,
            ..radii(75.0, 50.0, 25.0)
        };
        assert_eq!(
            p.validate(),
            Err(SimError::InvalidParam {
                field: "friction",
                value: -1.0
            })
        );
    }

    #[test]
    fn unordered_radii_report_all_three_values() {
        let error = radii(60.0, 50.0, 75.0).validate().unwrap_err();
        assert_eq!(
            error,
            SimError::UnorderedRadii {
                r_repel: 60.0,
                r_peak: 50.0,
                r_attract: 75.0
            }
        );
        let message = error.to_string();
        for part in ["60.0", "50.0", "75.0"] {
            assert!(message.contains(part), "{message:?}");
        }
    }

    #[test]
    fn a_bad_weight_reports_its_row_and_column() {
        let colours = 5;
        for subject in 0..colours {
            for other in 0..colours {
                let mut matrix = vec![0.25; colours * colours];
                matrix[subject * colours + other] = 1.5;
                let error = RuleSet::new(colours, matrix, Params::default()).unwrap_err();
                assert_eq!(
                    error,
                    SimError::InvalidWeight {
                        subject,
                        other,
                        value: 1.5
                    }
                );
                assert_eq!(
                    error.to_string(),
                    format!(
                        "matrix row {subject}, column {other} is 1.5; weights must be in [-1, 1]"
                    )
                );
            }
        }
    }

    #[test]
    fn the_reported_weight_is_the_one_weight_reads_at_that_row_and_column() {
        // Row 1, column 2 of a 3-colour matrix is index 5, not index 7.
        let mut matrix = vec![0.0; 9];
        matrix[5] = -2.0;
        assert_eq!(
            RuleSet::new(3, matrix, Params::default()),
            Err(SimError::InvalidWeight {
                subject: 1,
                other: 2,
                value: -2.0
            })
        );
    }

    #[test]
    fn with_two_bad_weights_the_row_major_first_is_reported() {
        // (2, 0) is index 6 and (0, 2) is index 2: the later row comes second even though its
        // column is smaller.
        let mut matrix = vec![0.0; 9];
        matrix[6] = 3.0;
        matrix[2] = -4.0;
        assert_eq!(
            RuleSet::new(3, matrix, Params::default()),
            Err(SimError::InvalidWeight {
                subject: 0,
                other: 2,
                value: -4.0
            })
        );

        // Same row: the smaller column wins.
        let mut matrix = vec![0.0; 9];
        matrix[5] = f32::INFINITY;
        matrix[4] = 1.25;
        assert_eq!(
            RuleSet::new(3, matrix, Params::default()),
            Err(SimError::InvalidWeight {
                subject: 1,
                other: 1,
                value: 1.25
            })
        );
    }

    #[test]
    fn new_reports_colour_count_then_length_then_weight_then_params() {
        let bad_params = Params {
            friction: -1.0,
            ..Params::default()
        };
        // Everything is wrong: the colour count is reported.
        assert_eq!(
            RuleSet::new(0, vec![9.0], bad_params),
            Err(SimError::InvalidColourCount { colours: 0 })
        );
        // Length, weight and parameters are wrong: the length is reported.
        assert_eq!(
            RuleSet::new(2, vec![9.0; 3], bad_params),
            Err(SimError::InvalidMatrixLength { colours: 2, len: 3 })
        );
        // Weight and parameters are wrong: the weight is reported.
        assert_eq!(
            RuleSet::new(2, vec![0.0, 0.0, 0.0, 9.0], bad_params),
            Err(SimError::InvalidWeight {
                subject: 1,
                other: 1,
                value: 9.0
            })
        );
        // Only the parameters are wrong.
        assert_eq!(
            RuleSet::new(2, vec![0.0; 4], bad_params),
            Err(SimError::InvalidParam {
                field: "friction",
                value: -1.0
            })
        );
    }
}
