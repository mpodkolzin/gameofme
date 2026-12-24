//! The error type returned by the validating constructors.

use std::fmt;

/// Why a value could not be built. `Simulation::step` itself never fails: every input is
/// checked when it enters the core.
///
/// Each variant carries the value that was rejected, so a message can name it. When several
/// values are bad, the first one in a fixed order is reported; each constructor documents its
/// order.
///
/// A payload can be NaN, and NaN is not equal to itself, so two errors that print the same
/// may compare unequal. Match on the variant and its field name instead of using `==`.
#[derive(Debug, Clone, PartialEq)]
pub enum SimError {
    /// A world size is not a normal number, not positive, or above `f32::MAX / 4`.
    /// `field` is `"width"` or `"height"`.
    InvalidWorld {
        /// Which size was rejected.
        field: &'static str,
        /// The rejected value.
        value: f32,
    },
    /// A parameter is negative, not finite or subnormal. `field` is the name of the
    /// [`Params`](crate::Params) field.
    InvalidParam {
        /// Which parameter was rejected.
        field: &'static str,
        /// The rejected value.
        value: f32,
    },
    /// Each radius is valid on its own, but `r_repel <= r_peak <= r_attract` does not hold.
    UnorderedRadii {
        /// The rule set's `r_repel`.
        r_repel: f32,
        /// The rule set's `r_peak`.
        r_peak: f32,
        /// The rule set's `r_attract`.
        r_attract: f32,
    },
    /// The colour count is outside `1..=256`.
    InvalidColourCount {
        /// The rejected colour count.
        colours: usize,
    },
    /// The matrix does not hold `colours * colours` weights.
    InvalidMatrixLength {
        /// The colour count the matrix was given with.
        colours: usize,
        /// The number of weights the matrix holds.
        len: usize,
    },
    /// A weight is outside `[-1, 1]` or not finite. `subject` is the row and `other` the
    /// column, both counted from zero.
    InvalidWeight {
        /// The row: the colour the force acts on.
        subject: usize,
        /// The column: the colour the force comes from.
        other: usize,
        /// The rejected weight.
        value: f32,
    },
    /// Particle arrays differ in length or hold a non-finite component.
    InvalidParticles,
    /// A particle's colour is not below the rule set's colour count.
    ColourOutOfRange,
    /// The timestep is not a normal number or not positive.
    InvalidTimestep {
        /// The rejected timestep.
        value: f32,
    },
    /// Memory for this many particles could not be reserved.
    TooManyParticles {
        /// The particle count that was asked for.
        count: usize,
    },
    /// The contact radius of a conversion set is negative, not finite or subnormal
    /// (`r_attract` is `None`), or it is above the rule set's `r_attract` (`Some`).
    InvalidContactRadius {
        /// The rejected contact radius.
        value: f32,
        /// The `r_attract` it exceeds, or `None` when the radius is bad on its own.
        r_attract: Option<f32>,
    },
    /// A conversion set was given an empty rule list. A rule set without conversions has no
    /// conversion set at all.
    NoConversions,
    /// A conversion rule names a colour that is not below the rule set's colour count.
    /// `field` is `"by"`, `"from"` or `"to"`.
    ConversionColourOutOfRange {
        /// The rule's position in the list, from zero.
        rule: usize,
        /// Which colour of the rule was rejected.
        field: &'static str,
        /// The rejected colour.
        value: usize,
        /// The rule set's colour count.
        colours: usize,
    },
    /// A conversion rule has the same `from` and `to`, so it would change nothing.
    ConversionWithoutEffect {
        /// The rule's position in the list, from zero.
        rule: usize,
    },
    /// A conversion rule's probability is outside `[0, 1]` or NaN.
    InvalidProbability {
        /// The rule's position in the list, from zero.
        rule: usize,
        /// The rejected probability.
        value: f32,
    },
    /// Two conversion rules have the same `by` and `from`.
    DuplicateConversion {
        /// The position of the later rule, from zero.
        rule: usize,
        /// The position of the earlier rule with the same pair.
        first: usize,
    },
    /// A conversion rule's gain is negative, not finite or subnormal.
    InvalidGain {
        /// The rule's position in the list, from zero.
        rule: usize,
        /// The rejected gain.
        value: f32,
    },
    /// A conversion rule has a gain that is not `+0.0` (by its bits), in a rule set without
    /// an energy table. The gain would have no effect, so it is refused instead of ignored.
    GainWithoutEnergy {
        /// The rule's position in the list, from zero.
        rule: usize,
        /// The rejected gain.
        value: f32,
    },
    /// An array of an energy table has the wrong number of entries. From
    /// [`EnergySet::new`](crate::EnergySet::new), `field` is `"drain"` or `"starve_to"` and
    /// `expected` is the length of `initial`; from a rule set, `field` is `"initial"` (the
    /// three arrays have one length by then) and `expected` is the colour count.
    InvalidEnergyLength {
        /// Which array was rejected.
        field: &'static str,
        /// The number of entries it holds.
        len: usize,
        /// The number of entries it must hold.
        expected: usize,
    },
    /// An energy value is negative, not finite or subnormal. `field` is `"initial"` or
    /// `"drain"`.
    InvalidEnergyValue {
        /// Which array the value is in.
        field: &'static str,
        /// The colour the value belongs to, from zero.
        colour: usize,
        /// The rejected value.
        value: f32,
    },
    /// A `starve_to` of an energy table is not below the rule set's colour count.
    StarveColourOutOfRange {
        /// The colour whose `starve_to` was rejected, from zero.
        colour: usize,
        /// The rejected `starve_to`.
        value: usize,
        /// The rule set's colour count.
        colours: usize,
    },
    /// A value of an adaptation is out of its range, not finite or subnormal. `field` is the
    /// name of the [`Adaptation`](crate::Adaptation) field, or `"bias"` for the argument of
    /// [`RuleSet::adapted`](crate::RuleSet::adapted).
    InvalidAdaptation {
        /// Which value was rejected.
        field: &'static str,
        /// The rejected value, widened from the field's own type.
        value: f64,
    },
    /// Each end of an adaptation's band is valid on its own, but `low < high` does not hold.
    EmptyAdaptationBand {
        /// The lower end.
        low: f32,
        /// The upper end.
        high: f32,
    },
}

impl fmt::Display for SimError {
    /// Floats are written with `{:?}`, the shortest text that reads back as the same value,
    /// so a subnormal prints as `1e-45` and not as a row of zeros.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SimError::InvalidWorld { field, value } => write!(
                f,
                "world {field} is {value:?}; it must be a normal number, greater than zero \
                 and at most f32::MAX / 4"
            ),
            SimError::InvalidParam { field, value } => write!(
                f,
                "parameter {field} is {value:?}; it must be finite, not negative and not \
                 subnormal"
            ),
            SimError::UnorderedRadii {
                r_repel,
                r_peak,
                r_attract,
            } => write!(
                f,
                "radii are out of order: r_repel is {r_repel:?}, r_peak is {r_peak:?}, \
                 r_attract is {r_attract:?}; r_repel <= r_peak <= r_attract is required"
            ),
            SimError::InvalidColourCount { colours } => {
                write!(f, "colour count is {colours}; it must be between 1 and 256")
            }
            SimError::InvalidMatrixLength { colours, len } => write!(
                f,
                "matrix holds {len} weights; {colours} colours need {colours} x {colours}"
            ),
            SimError::InvalidWeight {
                subject,
                other,
                value,
            } => write!(
                f,
                "matrix row {subject}, column {other} is {value:?}; weights must be in [-1, 1]"
            ),
            SimError::InvalidParticles => {
                f.write_str("particle arrays must have equal lengths and finite components")
            }
            SimError::ColourOutOfRange => {
                f.write_str("a particle colour is not below the rule set's colour count")
            }
            SimError::InvalidTimestep { value } => write!(
                f,
                "timestep is {value:?}; it must be a normal number greater than zero"
            ),
            SimError::TooManyParticles { count } => {
                write!(f, "cannot reserve memory for {count} particles")
            }
            SimError::InvalidContactRadius {
                value,
                r_attract: None,
            } => write!(
                f,
                "conversion radius is {value:?}; it must be finite, not negative and not \
                 subnormal"
            ),
            SimError::InvalidContactRadius {
                value,
                r_attract: Some(r_attract),
            } => write!(
                f,
                "conversion radius is {value:?}; it must be at most r_attract, which is \
                 {r_attract:?}"
            ),
            SimError::NoConversions => f.write_str(
                "the list of conversion rules is empty; a rule set without conversions has \
                 no conversion set",
            ),
            SimError::ConversionColourOutOfRange {
                rule,
                field,
                value,
                colours,
            } => write!(
                f,
                "conversion rule {rule}: {field} is {value}; with {colours} colours it must \
                 be below {colours} (rules and colours count from 0)"
            ),
            SimError::ConversionWithoutEffect { rule } => write!(
                f,
                "conversion rule {rule}: from and to are the same colour, so the rule would \
                 change nothing"
            ),
            SimError::InvalidProbability { rule, value } => write!(
                f,
                "conversion rule {rule}: probability is {value:?}; it must be in [0, 1]"
            ),
            SimError::DuplicateConversion { rule, first } => write!(
                f,
                "conversion rule {rule} has the same by and from as rule {first}; a pair may \
                 have one rule"
            ),
            SimError::InvalidGain { rule, value } => write!(
                f,
                "conversion rule {rule}: gain is {value:?}; it must be finite, not negative \
                 and not subnormal"
            ),
            SimError::GainWithoutEnergy { rule, value } => write!(
                f,
                "conversion rule {rule}: gain is {value:?}, but the rule set has no energy \
                 table; without one every gain must be 0.0"
            ),
            SimError::InvalidEnergyLength {
                field,
                len,
                expected,
            } => write!(
                f,
                "energy {field} holds {len} entries; it must hold {expected}, one per colour"
            ),
            SimError::InvalidEnergyValue {
                field,
                colour,
                value,
            } => write!(
                f,
                "energy {field} of colour {colour} is {value:?}; it must be finite, not \
                 negative and not subnormal"
            ),
            SimError::StarveColourOutOfRange {
                colour,
                value,
                colours,
            } => write!(
                f,
                "energy starve_to of colour {colour} is {value}; with {colours} colours it \
                 must be below {colours} (colours count from 0)"
            ),
            SimError::InvalidAdaptation { field, value } => {
                let required = match *field {
                    "low" | "high" => "in [0, 1] and not subnormal",
                    "every" => "at least 1",
                    "bias_limit" => "in [0, 2] and not subnormal",
                    "bias" => "in [-2, 2]",
                    _ => "finite, not negative and not subnormal",
                };
                if *field == "every" {
                    // A whole number, and a rule file refuses it written as 0.0.
                    return write!(f, "adaptation {field} is {value:.0}; it must be {required}");
                }
                // Every float field is an `f32`. Printed as one, 1.1 reads as 1.1 and not as
                // 1.100000023841858.
                let value = *value as f32;
                write!(f, "adaptation {field} is {value:?}; it must be {required}")
            }
            SimError::EmptyAdaptationBand { low, high } => write!(
                f,
                "adaptation band is empty: low is {low:?} and high is {high:?}; low < high is \
                 required"
            ),
        }
    }
}

impl std::error::Error for SimError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// One value of every variant, with payloads that are easy to find in a message.
    fn all() -> [SimError; 24] {
        [
            SimError::InvalidWorld {
                field: "width",
                value: -3.5,
            },
            SimError::InvalidParam {
                field: "friction",
                value: -7.25,
            },
            SimError::UnorderedRadii {
                r_repel: 61.5,
                r_peak: 52.5,
                r_attract: 43.5,
            },
            SimError::InvalidColourCount { colours: 257 },
            SimError::InvalidMatrixLength {
                colours: 3,
                len: 11,
            },
            SimError::InvalidWeight {
                subject: 2,
                other: 4,
                value: 1.5,
            },
            SimError::InvalidParticles,
            SimError::ColourOutOfRange,
            SimError::InvalidTimestep { value: -0.125 },
            SimError::TooManyParticles { count: 987_654 },
            SimError::InvalidContactRadius {
                value: -8.75,
                r_attract: None,
            },
            SimError::InvalidContactRadius {
                value: 90.5,
                r_attract: Some(75.25),
            },
            SimError::NoConversions,
            SimError::ConversionColourOutOfRange {
                rule: 13,
                field: "from",
                value: 300,
                colours: 6,
            },
            SimError::ConversionWithoutEffect { rule: 14 },
            SimError::InvalidProbability {
                rule: 15,
                value: 1.125,
            },
            SimError::DuplicateConversion {
                rule: 16,
                first: 12,
            },
            SimError::InvalidGain {
                rule: 17,
                value: -2.75,
            },
            SimError::GainWithoutEnergy {
                rule: 18,
                value: 1.625,
            },
            SimError::InvalidEnergyLength {
                field: "starve_to",
                len: 19,
                expected: 21,
            },
            SimError::InvalidEnergyValue {
                field: "drain",
                colour: 23,
                value: -4.375,
            },
            SimError::StarveColourOutOfRange {
                colour: 24,
                value: 301,
                colours: 7,
            },
            SimError::InvalidAdaptation {
                field: "integral_gain",
                value: -5.375,
            },
            SimError::EmptyAdaptationBand {
                low: 0.875,
                high: 0.375,
            },
        ]
    }

    #[test]
    fn every_variant_has_a_distinct_non_empty_message() {
        let messages: Vec<String> = all().iter().map(|e| e.to_string()).collect();
        for (i, message) in messages.iter().enumerate() {
            assert!(!message.is_empty());
            for other in &messages[i + 1..] {
                assert_ne!(message, other);
            }
        }
    }

    #[test]
    fn every_message_contains_its_payload() {
        let expected: [&[&str]; 24] = [
            &["width", "-3.5"],
            &["friction", "-7.25"],
            &["r_repel", "61.5", "r_peak", "52.5", "r_attract", "43.5"],
            &["257"],
            &["3 colours", "11"],
            &["row 2", "column 4", "1.5"],
            &[],
            &[],
            &["-0.125"],
            &["987654"],
            &["conversion radius", "-8.75"],
            &["conversion radius", "90.5", "r_attract", "75.25"],
            &["conversion"],
            &["rule 13", "from", "300", "6 colours"],
            &["rule 14", "from", "to"],
            &["rule 15", "probability", "1.125"],
            &["rule 16", "rule 12", "by", "from"],
            &["rule 17", "gain", "-2.75"],
            &["rule 18", "gain", "1.625", "energy"],
            &["energy", "starve_to", "19", "21"],
            &["energy", "drain", "colour 23", "-4.375"],
            &["energy", "starve_to", "colour 24", "301", "7 colours"],
            &["adaptation", "integral_gain", "-5.375"],
            &["adaptation", "low", "0.875", "high", "0.375"],
        ];
        for (error, parts) in all().iter().zip(expected) {
            let message = error.to_string();
            for part in parts {
                assert!(message.contains(part), "{message:?} lacks {part:?}");
            }
        }
    }

    #[test]
    fn messages_match_the_documented_wording() {
        let weight = SimError::InvalidWeight {
            subject: 2,
            other: 4,
            value: 1.5,
        };
        assert_eq!(
            weight.to_string(),
            "matrix row 2, column 4 is 1.5; weights must be in [-1, 1]"
        );
        let param = SimError::InvalidParam {
            field: "friction",
            value: f32::NAN,
        };
        assert!(
            param.to_string().starts_with("parameter friction is NaN"),
            "{param}"
        );
    }

    #[test]
    fn conversion_messages_match_the_documented_wording() {
        let colour = SimError::ConversionColourOutOfRange {
            rule: 2,
            field: "to",
            value: 3,
            colours: 3,
        };
        assert_eq!(
            colour.to_string(),
            "conversion rule 2: to is 3; with 3 colours it must be below 3 (rules and colours \
             count from 0)"
        );
        for (field, others) in [
            ("by", ["from is", "to is"]),
            ("from", ["by is", "to is"]),
            ("to", ["by is", "from is"]),
        ] {
            let message = SimError::ConversionColourOutOfRange {
                rule: 0,
                field,
                value: 9,
                colours: 3,
            }
            .to_string();
            assert!(message.contains(&format!("{field} is 9")), "{message:?}");
            for other in others {
                assert!(!message.contains(other), "{message:?} names {other}");
            }
        }
        let probability = SimError::InvalidProbability {
            rule: 4,
            value: f32::NAN,
        };
        assert_eq!(
            probability.to_string(),
            "conversion rule 4: probability is NaN; it must be in [0, 1]"
        );
        let alone = SimError::InvalidContactRadius {
            value: f32::from_bits(1),
            r_attract: None,
        };
        assert!(
            alone.to_string().starts_with("conversion radius is 1e-45;"),
            "{alone}"
        );
        let above = SimError::InvalidContactRadius {
            value: 80.0,
            r_attract: Some(75.0),
        };
        assert_eq!(
            above.to_string(),
            "conversion radius is 80.0; it must be at most r_attract, which is 75.0"
        );
    }

    #[test]
    fn energy_messages_match_the_documented_wording() {
        let gain = SimError::InvalidGain {
            rule: 3,
            value: f32::NAN,
        };
        assert_eq!(
            gain.to_string(),
            "conversion rule 3: gain is NaN; it must be finite, not negative and not subnormal"
        );
        // A negative zero is refused without a table, and the message must show the sign.
        let alone = SimError::GainWithoutEnergy {
            rule: 1,
            value: -0.0,
        };
        assert_eq!(
            alone.to_string(),
            "conversion rule 1: gain is -0.0, but the rule set has no energy table; without \
             one every gain must be 0.0"
        );
        let length = SimError::InvalidEnergyLength {
            field: "drain",
            len: 2,
            expected: 3,
        };
        assert_eq!(
            length.to_string(),
            "energy drain holds 2 entries; it must hold 3, one per colour"
        );
        let value = SimError::InvalidEnergyValue {
            field: "initial",
            colour: 2,
            value: f32::from_bits(1),
        };
        assert_eq!(
            value.to_string(),
            "energy initial of colour 2 is 1e-45; it must be finite, not negative and not \
             subnormal"
        );
        let starve = SimError::StarveColourOutOfRange {
            colour: 0,
            value: 3,
            colours: 3,
        };
        assert_eq!(
            starve.to_string(),
            "energy starve_to of colour 0 is 3; with 3 colours it must be below 3 (colours \
             count from 0)"
        );
        // Each array's name appears alone in its message.
        for (field, others) in [
            ("initial", ["drain", "starve_to"]),
            ("drain", ["initial", "starve_to"]),
            ("starve_to", ["initial", "drain"]),
        ] {
            let message = SimError::InvalidEnergyLength {
                field,
                len: 1,
                expected: 2,
            }
            .to_string();
            assert!(message.contains(field), "{message:?}");
            for other in others {
                assert!(!message.contains(other), "{message:?} names {other}");
            }
        }
    }

    #[test]
    fn adaptation_messages_match_the_documented_wording() {
        for (field, value, expected) in [
            (
                "low",
                f64::NAN,
                "is NaN; it must be in [0, 1] and not subnormal",
            ),
            (
                "high",
                f64::from(1.1_f32),
                "is 1.1; it must be in [0, 1] and not subnormal",
            ),
            ("every", 0.0, "is 0; it must be at least 1"),
            (
                "integral_gain",
                f64::from(f32::from_bits(1)),
                "is 1e-45; it must be finite, not negative and not subnormal",
            ),
            (
                "proportional_gain",
                f64::INFINITY,
                "is inf; it must be finite, not negative and not subnormal",
            ),
            (
                "bias_limit",
                2.5,
                "is 2.5; it must be in [0, 2] and not subnormal",
            ),
            ("bias", -2.5, "is -2.5; it must be in [-2, 2]"),
        ] {
            assert_eq!(
                SimError::InvalidAdaptation { field, value }.to_string(),
                format!("adaptation {field} {expected}")
            );
        }
        let band = SimError::EmptyAdaptationBand {
            low: 0.6,
            high: 0.4,
        };
        assert_eq!(
            band.to_string(),
            "adaptation band is empty: low is 0.6 and high is 0.4; low < high is required"
        );
    }

    #[test]
    fn messages_name_the_field_and_not_only_the_variant() {
        let width = SimError::InvalidWorld {
            field: "width",
            value: 0.0,
        };
        let height = SimError::InvalidWorld {
            field: "height",
            value: 0.0,
        };
        assert_ne!(width.to_string(), height.to_string());
        assert!(height.to_string().contains("height"));

        let names = [
            "r_repel",
            "r_peak",
            "r_attract",
            "force_strength",
            "friction",
            "max_speed",
        ];
        for field in names {
            let message = SimError::InvalidParam { field, value: -1.0 }.to_string();
            assert!(message.contains(field), "{message:?}");
            for other in names.iter().filter(|other| !other.contains(field)) {
                assert!(!message.contains(other), "{message:?} names {other}");
            }
        }
    }

    #[test]
    fn messages_print_special_floats_readably() {
        let message = |value: f32| SimError::InvalidTimestep { value }.to_string();
        assert!(message(f32::NAN).contains("NaN"));
        assert!(message(f32::INFINITY).contains("inf"));
        assert!(message(f32::NEG_INFINITY).contains("-inf"));
        assert!(message(f32::from_bits(1)).contains("1e-45"));
    }

    #[test]
    fn is_a_std_error() {
        let error = SimError::InvalidWorld {
            field: "width",
            value: 0.0,
        };
        let boxed: Box<dyn std::error::Error> = Box::new(error.clone());
        assert_eq!(boxed.to_string(), error.to_string());
    }
}
