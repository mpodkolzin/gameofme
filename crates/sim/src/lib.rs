//! Particle-life simulation core.
//!
//! This crate must stay free of any engine, window or GPU dependency, and must be
//! deterministic: the same seed, rule set and step count give the same state.
//!
//! Randomness comes only from an [`Rng`] that the caller seeds and passes in, and the
//! timestep is fixed when the [`Simulation`] is built. The guarantee holds for the same build
//! on the same machine.
//!
//! # Example
//!
//! ```
//! use gameofme_sim::{Params, Particles, Rng, RuleSet, Simulation, SimError, World};
//!
//! fn run(seed: u64, steps: u32) -> Result<Simulation, SimError> {
//!     let world = World::new(400.0, 300.0)?;
//!     let mut rng = Rng::new(seed);
//!     // Rules first, so the rule set for a seed does not depend on the particle count.
//!     let rules = RuleSet::random(6, Params::default(), &mut rng)?;
//!     let particles = Particles::spawn_uniform(&world, 100, 6, &mut rng)?;
//!     let mut sim = Simulation::new(world, rules, particles, 1.0 / 60.0)?;
//!     for _ in 0..steps {
//!         sim.step();
//!     }
//!     Ok(sim)
//! }
//!
//! let a = run(42, 30)?;
//! let b = run(42, 30)?;
//! assert_eq!(a.step_count(), 30);
//! assert_eq!(a.particles(), b.particles());
//!
//! // `weight(subject, other)` is the force on `subject` from `other`; positive attracts.
//! let weight = a.rules().weight(0, 1);
//! assert!((-1.0..=1.0).contains(&weight));
//! # Ok::<(), SimError>(())
//! ```

mod adaptation;
mod error;
mod grid;
mod metrics;
mod neighbours;
mod particles;
mod rng;
mod rules;
mod sim;
mod vec2;
mod world;

pub use adaptation::{Adaptation, AdaptationStatus};
pub use error::SimError;
pub use grid::SpatialGrid;
pub use metrics::{
    GroupMetrics, Metrics, MetricsConfig, colour_counts, mean_energy, measure, measure_groups,
    size_histogram,
};
pub use neighbours::{AllPairs, NeighbourSearch};
pub use particles::Particles;
pub use rng::Rng;
pub use rules::{Conversion, ConversionSet, EnergySet, Params, RuleSet, force};
pub use sim::Simulation;
pub use vec2::Vec2;
pub use world::World;
