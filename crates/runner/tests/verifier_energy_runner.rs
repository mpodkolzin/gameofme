//! Verifier's checks of the runner's `population.energy` object on the library entry
//! `rules/chain.toml` itself (milestone 7, stage 2, design section 12.5), through the binary.
//!
//! `energy_population.rs` checks the design's example file through `run()`. These tests take
//! the shipped entry, read the printed JSON, and count the events and the means with code of
//! their own: the events from the colour changes of each step, the means from the energy
//! array.

use std::path::Path;
use std::process::Command;

use gameofme_sim::{Simulation, World};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");
const PARTICLES: usize = 300;
const WORLD: (f32, f32) = (876.0, 493.0);
const DT: f32 = 1.0 / 60.0;

fn chain_path() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../rules/chain.toml")
        .to_str()
        .expect("the repository path is UTF-8")
        .to_owned()
}

/// Runs the binary on `chain.toml` at 300 particles in 876x493 and returns stdout.
fn chain_stdout(extra: &[&str]) -> String {
    let path = chain_path();
    let mut args = vec![path.as_str(), "--particles", "300", "--world", "876x493"];
    args.extend_from_slice(extra);
    let output = Command::new(BIN).args(&args).output().expect("runs");
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8")
}

fn chain_json(extra: &[&str]) -> Value {
    serde_json::from_str(&chain_stdout(extra)).expect("JSON")
}

/// What one seed's run should print, from the core alone.
struct Expected {
    starved: u64,
    converted: u64,
    /// `counts[c][k]`.
    counts: Vec<Vec<u64>>,
    /// `mean[c][k]`.
    mean: Vec<Vec<f64>>,
}

/// Steps the entry and counts by hand. In `chain` the only colour changes are prey to
/// predator (a conversion), predator to grass and grass to prey (starvations), and no colour
/// starves into itself, so the colour changes of a step are its events.
fn expected(seed: u64, steps: u64, burn_in: u64, every: u64) -> Expected {
    let rules = gameofme_rules::load(Path::new(&chain_path()))
        .expect("chain.toml loads")
        .rules;
    let world = World::new(WORLD.0, WORLD.1).unwrap();
    let mut sim = Simulation::from_seed(world, rules, PARTICLES, DT, seed).unwrap();
    let mut out = Expected {
        starved: 0,
        converted: 0,
        counts: vec![Vec::new(); 3],
        mean: vec![Vec::new(); 3],
    };
    let record = |sim: &Simulation, out: &mut Expected| {
        let mut sums = [0.0_f64; 3];
        let mut counts = [0u64; 3];
        let particles = sim.particles();
        for index in 0..particles.len() {
            let colour = usize::from(particles.colours()[index]);
            sums[colour] += f64::from(particles.energy()[index]);
            counts[colour] += 1;
        }
        for colour in 0..3 {
            out.counts[colour].push(counts[colour]);
            out.mean[colour].push(if counts[colour] == 0 {
                0.0
            } else {
                sums[colour] / counts[colour] as f64
            });
        }
    };
    record(&sim, &mut out);
    for step in 0..steps {
        let before = sim.particles().colours().to_vec();
        sim.step();
        for (&was, &is) in before.iter().zip(sim.particles().colours()) {
            let event = match (was, is) {
                _ if was == is => continue,
                (1, 0) => &mut out.converted,
                (0, 2) | (2, 1) => &mut out.starved,
                _ => panic!("chain has no rule turning {was} into {is}"),
            };
            if step >= burn_in {
                *event += 1;
            }
        }
        if (step + 1) % every == 0 {
            record(&sim, &mut out);
        }
    }
    out
}

fn series_u64(value: &Value) -> Vec<Vec<u64>> {
    value
        .as_array()
        .expect("an array per colour")
        .iter()
        .map(|series| {
            series
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect()
        })
        .collect()
}

fn series_f64(value: &Value) -> Vec<Vec<f64>> {
    value
        .as_array()
        .expect("an array per colour")
        .iter()
        .map(|series| {
            series
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect()
        })
        .collect()
}

/// The windows of the task: the whole run, a burn-in between two records, the standard one,
/// the last step alone and an empty window.
#[test]
fn chain_prints_the_events_and_means_of_an_independent_count_in_every_window() {
    const STEPS: u64 = 900;
    const EVERY: u64 = 7;
    for burn_in in [0, 333, 500, 899, 900] {
        let burn = burn_in.to_string();
        let stdout = chain_stdout(&[
            "--seeds",
            "9001,9002",
            "--steps",
            "900",
            "--burn-in",
            &burn,
            "--sample-every",
            "1000",
            "--population-every",
            "7",
        ]);
        let json: Value = serde_json::from_str(&stdout).expect("JSON");
        for (run, seed) in json["runs"].as_array().unwrap().iter().zip([9001, 9002]) {
            let want = expected(seed, STEPS, burn_in, EVERY);
            let population = &run["population"];
            let energy = &population["energy"];
            let context = format!("seed {seed}, burn-in {burn_in}");
            assert_eq!(energy["starved"].as_u64(), Some(want.starved), "{context}");
            assert_eq!(
                energy["converted"].as_u64(),
                Some(want.converted),
                "{context}"
            );
            assert_eq!(series_u64(&population["counts"]), want.counts, "{context}");
            // The text itself: serde_json prints the shortest digits that give the f64 back,
            // and this test's own JSON reader is not exact to the last bit, so the printed
            // digits are compared and not the parsed numbers.
            let got = series_f64(&energy["mean"]);
            assert_eq!(got.len(), 3, "{context}");
            for series in &got {
                assert_eq!(series.len(), (STEPS / EVERY + 1) as usize, "{context}");
            }
            let printed = format!(
                "\"mean\":{}",
                serde_json::to_string(&want.mean).expect("serialises")
            );
            assert!(
                stdout.contains(&printed),
                "{context}: the printed means are not those of the core"
            );
            if burn_in == 0 {
                // Not a quiet run: the agreement is not 0 against 0.
                assert!(want.starved > 300 && want.converted > 100, "{context}");
            }
            if burn_in == STEPS {
                assert_eq!((want.starved, want.converted), (0, 0), "{context}");
            }
        }
    }
}

/// `--steps 0`: one record, the spawn, with no events. The spawn energy of prey is 0 (its
/// `initial`), and that of the other two is positive and at most `initial`.
#[test]
fn chain_at_zero_steps_prints_one_record_of_spawn_energy_and_no_events() {
    let json = chain_json(&[
        "--seeds",
        "9001",
        "--steps",
        "0",
        "--population-every",
        "10",
    ]);
    let want = expected(9001, 0, 0, 10);
    let energy = &json["runs"][0]["population"]["energy"];
    assert_eq!(energy["starved"].as_u64(), Some(0));
    assert_eq!(energy["converted"].as_u64(), Some(0));
    let mean = series_f64(&energy["mean"]);
    assert_eq!(mean, want.mean);
    assert_eq!(mean.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1]);
    assert!(mean[0][0] > 0.0 && mean[0][0] <= 3.0, "{}", mean[0][0]);
    assert_eq!(mean[1][0], 0.0);
    assert!(mean[2][0] > 0.0 && mean[2][0] <= 4.0, "{}", mean[2][0]);
}

/// The same bytes whatever the number of worker threads, and without the flag no `energy`
/// and no `population` at all.
#[test]
fn chain_prints_the_same_bytes_for_any_jobs_and_no_energy_without_the_flag() {
    let args = |jobs: &'static str| {
        chain_stdout(&[
            "--seeds",
            "9001-9005",
            "--steps",
            "300",
            "--population-every",
            "10",
            "--jobs",
            jobs,
        ])
    };
    let one = args("1");
    assert!(one.contains("\"energy\""));
    assert_eq!(one, args("2"));
    assert_eq!(one, args("5"));
    assert_eq!(one, args("16"));

    let plain = chain_stdout(&["--seeds", "9001", "--steps", "300"]);
    assert!(!plain.contains("\"energy\"") && !plain.contains("\"population\""));
}
