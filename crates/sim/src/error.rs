//! The error type returned by the validating constructors.

use std::fmt;

/// Why a value could not be built. `Simulation::step` itself never fails: every input is
/// checked when it enters the core.
#[derive(Debug, Clone, PartialEq)]
pub enum SimError {
    /// World width or height is not finite, not positive, or above `f32::MAX / 4`.
    InvalidWorld,
    /// A parameter is negative, not finite or subnormal, or the radii are not ordered.
    InvalidParams,
    /// The matrix has the wrong length or holds a weight outside `[-1, 1]`.
    InvalidMatrix,
    /// The colour count is outside `1..=256`.
    InvalidColourCount,
    /// Particle arrays differ in length or hold a non-finite component.
    InvalidParticles,
    /// A particle's colour is not below the rule set's colour count.
    ColourOutOfRange,
    /// The timestep is not finite or not positive.
    InvalidTimestep,
}

impl fmt::Display for SimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            SimError::InvalidWorld => {
                "world width and height must be finite, positive and at most f32::MAX / 4"
            }
            SimError::InvalidParams => {
                "parameters must be finite, non-negative and not subnormal, with r_repel <= r_peak <= r_attract"
            }
            SimError::InvalidMatrix => {
                "matrix must hold colours * colours finite weights in [-1, 1]"
            }
            SimError::InvalidColourCount => "colour count must be between 1 and 256",
            SimError::InvalidParticles => {
                "particle arrays must have equal lengths and finite components"
            }
            SimError::ColourOutOfRange => {
                "a particle colour is not below the rule set's colour count"
            }
            SimError::InvalidTimestep => "timestep must be finite and positive",
        };
        f.write_str(message)
    }
}

impl std::error::Error for SimError {}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [SimError; 7] = [
        SimError::InvalidWorld,
        SimError::InvalidParams,
        SimError::InvalidMatrix,
        SimError::InvalidColourCount,
        SimError::InvalidParticles,
        SimError::ColourOutOfRange,
        SimError::InvalidTimestep,
    ];

    #[test]
    fn every_variant_has_a_distinct_non_empty_message() {
        let messages: Vec<String> = ALL.iter().map(|e| e.to_string()).collect();
        for (i, message) in messages.iter().enumerate() {
            assert!(!message.is_empty());
            for other in &messages[i + 1..] {
                assert_ne!(message, other);
            }
        }
    }

    #[test]
    fn is_a_std_error() {
        let boxed: Box<dyn std::error::Error> = Box::new(SimError::InvalidWorld);
        assert_eq!(boxed.to_string(), SimError::InvalidWorld.to_string());
    }
}
