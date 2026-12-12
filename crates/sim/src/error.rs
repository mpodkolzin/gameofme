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
        }
    }
}

impl std::error::Error for SimError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// One value of every variant, with payloads that are easy to find in a message.
    fn all() -> [SimError; 10] {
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
        let expected: [&[&str]; 10] = [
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
