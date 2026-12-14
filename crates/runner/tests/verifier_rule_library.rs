//! Verifier's checks on the rule library (milestone 5).
//!
//! One finding is recorded here as a test that FAILS at commit `8fe9084` on the machine it was
//! found on (Apple M1 Pro, release build): `herds` leaves its box in the late run on seeds
//! nobody tuned or tested on. It is ignored by default, like the full-size tests in
//! `rule_library.rs`, because it steps 1,000 particles for 8,000 steps on eight seeds:
//!
//! ```text
//! cargo test --release -p gameofme-runner --test verifier_rule_library -- --ignored --nocapture
//! ```
//!
//! The same figures from the command line:
//!
//! ```text
//! cargo run -q --release -p gameofme-runner -- rules/herds.toml --seeds 401-408 --steps 8000 --burn-in 7000
//! ```
//!
//! Per-seed figures change with the machine and the build, so on another machine these eight
//! seeds may pass. The finding does not depend on them: over seeds 301-428 at the same
//! settings, 5 of 128 seeds had a mean speed above the ceiling of 65, and 4 of the 16 blocks of
//! eight consecutive seeds failed.

use std::path::Path;

use gameofme_rules::load;
use gameofme_runner::{RunSettings, run};

/// The `herds` box on `mean_speed`, copied from `TARGETS` in `rule_library.rs`.
const HERDS_SPEED: (f64, f64) = (25.0, 65.0);
/// Rule 2 of the stability rules: the spread of speed across seeds, as a share of its mean.
const MAX_SPEED_SPREAD: f64 = 0.2;

#[test]
#[ignore = "full size, and fails at 8fe9084: herds leaves its speed box on seeds 401-408 late"]
fn herds_stays_in_its_speed_box_in_the_late_run_on_seeds_401_to_408() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/herds.toml");
    let file = load(&path).unwrap_or_else(|error| panic!("{}", error.one_line(&path)));
    // The late run of `rule_library.rs`, on other seeds.
    let settings = RunSettings {
        seeds: (401..=408).collect(),
        steps: 8000,
        burn_in: 7000,
        ..RunSettings::defaults_for(&file.rules)
    };
    let report = run(&file.rules, &settings).expect("the run succeeds");
    let speed = &report.summary.mean_speed;
    println!(
        "herds, late run, seeds 401-408: mean_speed {:.3} to {:.3}, mean {:.3}, std {:.3}",
        speed.min, speed.max, speed.mean, speed.std
    );

    let mut failures = Vec::new();
    if speed.min < HERDS_SPEED.0 || speed.max > HERDS_SPEED.1 {
        failures.push(format!(
            "rule 1: mean_speed {} to {} is outside the box {} to {}",
            speed.min, speed.max, HERDS_SPEED.0, HERDS_SPEED.1
        ));
    }
    if speed.std > MAX_SPEED_SPREAD * speed.mean {
        failures.push(format!(
            "rule 2: mean_speed.std {} is above {MAX_SPEED_SPREAD} * mean = {}",
            speed.std,
            MAX_SPEED_SPREAD * speed.mean
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
