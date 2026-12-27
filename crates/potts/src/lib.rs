//! Cellular Potts model with the Act extension: a prototype of amoeba-like cells.
//!
//! Every site of a wrapped square grid holds a cell id, 0 being the medium. A step tries as
//! many random copies of an id to a neighbouring site as there are sites, and accepts them by
//! their energy (adhesion, area, perimeter) and by how recently each side moved (Act). The
//! design is `docs/design/10-cellular-potts-prototype.md`; the model is from
//! <https://journals.plos.org/ploscompbiol/article?id=10.1371/journal.pcbi.1004280>.
//!
//! The model is deterministic: the same parameters, setup and step count give the same state.
//! The simulation path uses only integers and `+ - * /` on `f64`, which IEEE 754 specifies to
//! the bit, so that a native build and a browser build can agree.
//!
//! # Example
//!
//! ```
//! use gameofme_potts::{Potts, PottsError, PottsParams, Setup};
//!
//! let setup = Setup { width: 200, height: 200, cells: vec![0], seed: 1 };
//! let mut a = Potts::new(PottsParams::default(), &setup)?;
//! let mut b = a.clone();
//! for _ in 0..10 {
//!     a.step();
//!     b.step();
//! }
//! assert_eq!(a.step_count(), 10);
//! assert_eq!(a.state_hash(), b.state_hash());
//! # Ok::<(), PottsError>(())
//! ```

mod lattice;
mod math;
mod metrics;
mod model;
mod params;
mod picture;
#[cfg(all(feature = "web-page", target_arch = "wasm32"))]
mod web;

pub use lattice::{Lattice, MEDIUM};
pub use math::{LnTable, Rng, exp_neg};
pub use metrics::{
    BURN_IN, CONTROL_MAX_CRAWL, CONTROL_MAX_ELONGATION_CHANGE, CONTROL_MAX_PERSISTENCE,
    CROWD_STEPS, CellFigures, Check, Gates, HELD_OUT_SEEDS, LONE_STEPS, Limit,
    MAX_AREA_ERROR_PERCENT, MAX_REFUSED_PERCENT, MIN_CRAWL, MIN_ELONGATION, MIN_ELONGATION_CHANGE,
    MIN_PERSISTENCE, RunFigures, SAMPLE_EVERY, Tracker, measured_steps, run_figures,
    standard_setup,
};
pub use model::Potts;
pub use params::{Kind, PottsError, PottsParams, Setup};
pub use picture::render;
