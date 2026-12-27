//! Evolution of rule sets (milestone 9, `docs/design/09-evolution.md`).
//!
//! - [`measure`]: what makes one rule set better than another, and what disqualifies it.
//! - [`genome`]: how new rule sets are made, at random or from existing ones.
//! - [`archive`]: the best rule set of each kind, and one generation of the search: propose,
//!   evaluate, insert.
//! - [`proposal`]: the rule files that somebody outside this program proposes for a generation.
//! - [`store`]: a run on disk, one file per generation, from which it can be resumed.
//! - [`judge`]: what a finished run is worth: confirmation, the held-out test against the
//!   library, and the comparison of strategies.
//! - [`brief`]: what `show` prints about an external run, for the one who proposes.
//! - [`cli`]: the `gameofme-evolve` command line, with the clock behind its progress lines.
//!
//! [`measure`], [`genome`] and [`archive`] are functions of their arguments and touch no file, clock or global random
//! number generator, and neither does [`judge`]. In them only the `evaluate` and
//! `measure_ungated` functions of [`archive`] run simulations and start threads.

pub mod archive;
pub mod brief;
pub mod cli;
pub mod genome;
pub mod judge;
pub mod measure;
pub mod proposal;
pub mod store;

#[cfg(test)]
mod tests {
    use gameofme_sim::Rng;

    /// Figures are stored as JSON and compared after they are read back, so every value must
    /// come back bit for bit. `serde_json` promises that only with its `float_roundtrip`
    /// feature.
    #[test]
    fn numbers_survive_json_exactly() {
        let mut rng = Rng::new(1);
        let mut checked = 0;
        while checked < 200_000 {
            let bits = rng.next_u64();
            // Any double at all, and one in [0, 1) as most figures are.
            for value in [f64::from_bits(bits), (bits >> 11) as f64 / 2f64.powi(53)] {
                if value.is_finite() {
                    let text = serde_json::to_string(&value).unwrap();
                    let back: f64 = serde_json::from_str(&text).unwrap();
                    assert_eq!(back.to_bits(), value.to_bits(), "{text}");
                    checked += 1;
                }
            }
        }
    }
}
