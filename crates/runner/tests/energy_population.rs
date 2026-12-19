//! The `energy` object of a population (milestone 7, stage 2, design section 12.5): present
//! only for a rule set with energy rules and only with `--population-every`, with counts
//! that match an independent count, and absent from every document the runner gave before.
//!
//! Two rule sets are used. The chain is the example file of design section 12.4, as inline
//! text. The timer is built in-process: it has no conversions, and every figure it gives can
//! be worked out by hand.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gameofme_runner::{Report, RunSettings, run};
use gameofme_sim::{EnergySet, Params, RuleSet, Simulation, World, colour_counts, mean_energy};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");

/// The example of design section 12.4: predator (0), prey (1), grass (2).
const CHAIN: &str = r#"# gameofme rule file. Format reference: rules/README.md
format = 3
name = "chain"
description = "Predator (0), prey (1), grass (2). Predators turn prey into predators and gain energy; a starving predator becomes grass; grass regrows into prey."

matrix = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

[conversion]
radius = 60.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.008, gain = 1.5 },
]

[energy]
initial = [3.0, 0.0, 6.0]
drain = [1.0, 0.0, 1.0]
starve_to = [2, 1, 1]
"#;

const PREDATOR: u8 = 0;
const PREY: u8 = 1;
const GRASS: u8 = 2;

fn chain() -> RuleSet {
    gameofme_rules::parse(CHAIN)
        .expect("the example file loads")
        .rules
}

/// The chain without its energy: the gain goes first, because a gain without an energy
/// table is refused.
fn chain_without_energy() -> RuleSet {
    let rules = chain();
    let conversions = rules.conversions().expect("the chain converts");
    let mut plain = conversions.rules().to_vec();
    for rule in &mut plain {
        rule.gain = 0.0;
    }
    let plain = gameofme_sim::ConversionSet::new(conversions.radius(), plain).unwrap();
    rules
        .with_conversions(Some(plain))
        .unwrap()
        .with_energy(None)
        .unwrap()
}

/// 300 particles in an 876 x 493 world (the standard density) for 600 steps, a record every
/// 20 steps (31 records), figures and event counts from step 200 on, three seeds.
fn chain_settings(rules: &RuleSet) -> RunSettings {
    RunSettings {
        world: (876.0, 493.0),
        particles: 300,
        steps: 600,
        burn_in: 200,
        sample_every: 200,
        seeds: vec![1, 2, 3],
        jobs: 2,
        population_every: Some(20),
        ..RunSettings::defaults_for(rules)
    }
}

/// Two colours and no conversions. Colour 0 loses 1 energy per second from at most 0.5, and
/// at zero becomes colour 1; colour 1 never drains and holds 2.0 when a particle becomes it.
fn timer() -> RuleSet {
    let energy = EnergySet::new(vec![0.5, 2.0], vec![1.0, 0.0], vec![1, 1]).unwrap();
    RuleSet::new(2, vec![0.0; 4], Params::default())
        .unwrap()
        .with_energy(Some(energy))
        .unwrap()
}

/// 200 particles for 40 steps with a record after every step (41 records), one seed.
fn timer_settings(rules: &RuleSet, burn_in: u64) -> RunSettings {
    RunSettings {
        world: (400.0, 300.0),
        particles: 200,
        steps: 40,
        burn_in,
        sample_every: 10,
        seeds: vec![5],
        jobs: 1,
        population_every: Some(1),
        ..RunSettings::defaults_for(rules)
    }
}

fn repo_file(relative: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
        .to_str()
        .expect("the repository path is UTF-8")
        .to_owned()
}

fn run_bin(args: &[&str]) -> Output {
    let output = Command::new(BIN)
        .args(args)
        .output()
        .expect("the binary starts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// The key of the object, as it would appear in compact JSON. The bare word is no use:
/// `mean_kinetic_energy` is in every document.
const ENERGY_KEY: &str = "\"energy\":";

#[test]
fn the_energy_object_is_present_only_with_energy_and_only_with_the_series() {
    let rules = chain();
    assert!(rules.energy().is_some());
    let settings = chain_settings(&rules);

    // With energy and the series: every run has it, at the end of its population.
    let report = run(&rules, &settings).unwrap();
    for run in &report.runs {
        let population = run.population.as_ref().expect("the series was asked for");
        assert!(population.energy.is_some(), "seed {}", run.seed);
    }
    let json = report.to_json("chain", false);
    assert_eq!(json.matches(ENERGY_KEY).count(), 3, "one per seed");
    // It is the last key of a population, after `min_cycles`, and its own keys are in the
    // order starved, converted, mean.
    let energy = &report.runs[0].population.as_ref().unwrap().energy;
    let energy = energy.as_ref().unwrap();
    let opening = format!(
        ",\"min_cycles\":{},\"energy\":{{\"starved\":{},\"converted\":{},\"mean\":[[",
        report.runs[0].population.as_ref().unwrap().min_cycles,
        energy.starved,
        energy.converted
    );
    assert!(json.contains(&opening), "{opening} is not in {json}");
    assert!(json.starts_with("{\"schema\":1,"));
    // Nothing is added to the summary. A parsed object lists its keys in sorted order.
    let document: Value = serde_json::from_str(&json).unwrap();
    let keys =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(
        keys(&document["summary"]["population"]),
        ["min_amplitude", "min_cycles", "survival_fraction"]
    );
    assert_eq!(
        keys(&document["runs"][0]["population"]["energy"]),
        ["converted", "mean", "starved"]
    );

    // With energy and without the series: no population, so nowhere to put it.
    let bare = run(
        &rules,
        &RunSettings {
            population_every: None,
            ..settings.clone()
        },
    )
    .unwrap();
    assert!(bare.runs.iter().all(|run| run.population.is_none()));
    assert!(!bare.to_json("chain", false).contains(ENERGY_KEY));

    // The same conversions without energy, with the series: a population and no object.
    let plain = chain_without_energy();
    assert!(plain.energy().is_none() && plain.conversions().is_some());
    let report = run(&plain, &chain_settings(&plain)).unwrap();
    for run in &report.runs {
        let population = run.population.as_ref().expect("the series was asked for");
        assert_eq!(population.energy, None, "seed {}", run.seed);
    }
    assert!(!report.to_json("chain", false).contains(ENERGY_KEY));
}

#[test]
fn the_mean_arrays_have_the_length_of_the_count_series_and_hold_the_cores_means() {
    let rules = chain();
    let settings = chain_settings(&rules);
    let report = run(&rules, &settings).unwrap();
    let world = World::new(settings.world.0, settings.world.1).unwrap();

    for (run, &seed) in report.runs.iter().zip(&settings.seeds) {
        let population = run.population.as_ref().unwrap();
        let energy = population.energy.as_ref().unwrap();
        assert_eq!(population.counts.len(), 3, "seed {seed}");
        assert_eq!(energy.mean.len(), 3, "seed {seed}");
        for (means, counts) in energy.mean.iter().zip(&population.counts) {
            assert_eq!(counts.len(), 31, "seed {seed}");
            assert_eq!(means.len(), counts.len(), "seed {seed}");
            for (&mean, &count) in means.iter().zip(counts) {
                assert!(mean.is_finite() && mean >= 0.0, "seed {seed}: {mean}");
                if count == 0 {
                    assert_eq!(mean, 0.0, "seed {seed}: a colour with no particle");
                }
            }
        }
        // Prey has an initial energy of 0 and no drain. A spawned prey has 0 times its
        // stagger and one that regrew from grass has exactly 0, so the mean is always 0.
        assert_eq!(energy.mean[usize::from(PREY)], vec![0.0; 31], "seed {seed}");
        // Predators and grass spawn with a positive energy.
        assert!(energy.mean[usize::from(PREDATOR)][0] > 0.0, "seed {seed}");
        assert!(energy.mean[usize::from(GRASS)][0] > 0.0, "seed {seed}");

        // Stepping the core directly gives the same means at the same steps.
        let mut sim = Simulation::from_seed(world, rules.clone(), 300, settings.dt, seed).unwrap();
        for record in 0..31 {
            let expected = mean_energy(sim.particles(), 3);
            let recorded: Vec<f64> = energy.mean.iter().map(|series| series[record]).collect();
            assert_eq!(recorded, expected, "seed {seed}, step {}", record * 20);
            for _ in 0..20 {
                sim.step();
            }
        }
    }
}

/// Counts the events of one step from the colours before and after it. In the chain a
/// particle changes colour at most once per step, and each change has one cause: prey to
/// predator is the conversion, predator to grass and grass to prey are starvations. No
/// colour starves into itself, so no starvation is invisible.
fn events_of_a_step(before: &[u8], after: &[u8]) -> (u64, u64) {
    let (mut starved, mut converted) = (0, 0);
    for (&was, &is) in before.iter().zip(after) {
        match (was, is) {
            _ if was == is => {}
            (PREY, PREDATOR) => converted += 1,
            (PREDATOR, GRASS) | (GRASS, PREY) => starved += 1,
            _ => panic!("no rule of the chain turns colour {was} into {is}"),
        }
    }
    (starved, converted)
}

#[test]
fn starved_and_converted_match_a_count_made_by_diffing_colours_step_by_step() {
    let rules = chain();
    let base = chain_settings(&rules);
    let world = World::new(base.world.0, base.world.1).unwrap();

    // The window is steps `burn_in..steps`: the whole run, the standard one, one that
    // starts between two records, the last step alone, and nothing.
    for burn_in in [0, 200, 333, 599, 600] {
        let settings = RunSettings {
            burn_in,
            sample_every: 1000,
            ..base.clone()
        };
        let report = run(&rules, &settings).unwrap();
        for (run, &seed) in report.runs.iter().zip(&settings.seeds) {
            let mut sim =
                Simulation::from_seed(world, rules.clone(), 300, settings.dt, seed).unwrap();
            let (mut starved, mut converted) = (0, 0);
            for step in 0..600 {
                let before = sim.particles().colours().to_vec();
                sim.step();
                if step >= burn_in {
                    let (s, c) = events_of_a_step(&before, sim.particles().colours());
                    starved += s;
                    converted += c;
                }
            }
            let energy = run.population.as_ref().unwrap().energy.as_ref().unwrap();
            assert_eq!(
                (energy.starved, energy.converted),
                (starved, converted),
                "seed {seed}, burn-in {burn_in}"
            );
            if burn_in == 0 {
                // The run is not a quiet one, so the agreement above is not 0 against 0.
                assert!(starved >= 100, "seed {seed}: {starved} starvations");
                assert!(converted >= 10, "seed {seed}: {converted} conversions");
            }
            if burn_in == 600 {
                assert_eq!((energy.starved, energy.converted), (0, 0), "seed {seed}");
            }
        }
    }
}

#[test]
fn a_timer_colour_starves_once_per_particle_and_the_window_counts_only_what_is_left() {
    // Colour 0 starts with at most 0.5 and loses 1/60 per step, so every particle of it
    // has become colour 1 within 31 steps, and colour 1 never changes: by step 40 the
    // starvations are exactly the particles spawned as colour 0. The starvations after a
    // burn-in are the particles still of colour 0 at that step.
    let rules = timer();
    let whole = run(&rules, &timer_settings(&rules, 0)).unwrap();
    let population = whole.runs[0].population.as_ref().unwrap();
    let energy = population.energy.as_ref().unwrap();
    let zeros = &population.counts[0];
    let spawned = zeros[0];
    assert!(
        (60..=140).contains(&spawned),
        "{spawned} of 200 are colour 0"
    );
    assert_eq!(zeros[40], 0);
    assert!(zeros[10] > 0 && zeros[10] < spawned, "{zeros:?}");
    assert_eq!(energy.starved, u64::from(spawned));
    assert_eq!(energy.converted, 0);

    // The same spawn, counted by the core's own means.
    let world = World::new(400.0, 300.0).unwrap();
    let sim = Simulation::from_seed(world, rules.clone(), 200, 1.0 / 60.0, 5).unwrap();
    assert_eq!(colour_counts(sim.particles(), 2)[0], spawned);

    // Mean energy. Colour 0 spawns in (0, 0.5] and has no particle at the end. Colour 1
    // spawns in (0, 2] and never drains, and every arrival holds exactly 2.
    assert_eq!(energy.mean[0].len(), 41);
    assert_eq!(energy.mean[1].len(), 41);
    assert!(energy.mean[0][0] > 0.0 && energy.mean[0][0] <= 0.5);
    assert_eq!(energy.mean[0][40], 0.0);
    assert!(energy.mean[1][0] > 0.0 && energy.mean[1][0] <= 2.0);
    assert!(energy.mean[1][40] > energy.mean[1][0]);
    assert!(energy.mean[1][40] <= 2.0);

    for burn_in in [1, 10, 20, 40] {
        let report = run(&rules, &timer_settings(&rules, burn_in)).unwrap();
        let population = report.runs[0].population.as_ref().unwrap();
        let energy = population.energy.as_ref().unwrap();
        // The series does not depend on the burn-in; only the two counts do.
        assert_eq!(population.counts[0], *zeros, "burn-in {burn_in}");
        assert_eq!(
            energy.starved,
            u64::from(zeros[burn_in as usize]),
            "burn-in {burn_in}"
        );
        assert_eq!(energy.converted, 0, "burn-in {burn_in}");
    }
}

#[test]
fn a_report_with_energy_is_the_same_for_any_number_of_jobs_and_from_run_to_run() {
    let rules = chain();
    let base = chain_settings(&rules);
    let with_jobs = |jobs: usize| -> Report {
        run(
            &rules,
            &RunSettings {
                jobs,
                ..base.clone()
            },
        )
        .unwrap()
    };
    let one = with_jobs(1);
    let json = |report: &Report| report.to_json("chain", true);
    assert_eq!(json(&one), json(&with_jobs(2)));
    assert_eq!(json(&one), json(&with_jobs(3)));
    assert_eq!(json(&one), json(&with_jobs(1)));
    assert!(json(&one).contains("\"energy\": {"));
}

#[test]
fn the_binary_prints_the_energy_object_for_a_format_3_file_whatever_the_jobs() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("energy_population_chain.toml");
    std::fs::write(&path, CHAIN).expect("the temporary directory is writable");
    let file = path.to_str().expect("the temporary path is UTF-8");
    let args = |jobs: &'static str, flag: bool| -> Vec<&str> {
        let mut args = vec![
            file,
            "--seeds",
            "1-3",
            "--steps",
            "300",
            "--burn-in",
            "100",
            "--particles",
            "300",
            "--world",
            "876x493",
            "--jobs",
            jobs,
        ];
        if flag {
            args.extend(["--population-every", "50"]);
        }
        args
    };

    let one = run_bin(&args("1", true)).stdout;
    assert_eq!(one, run_bin(&args("3", true)).stdout);
    let text = std::str::from_utf8(&one).unwrap();
    let document: Value = serde_json::from_str(text).unwrap();
    assert_eq!(document["schema"], 1);
    for run in document["runs"].as_array().unwrap() {
        let energy = &run["population"]["energy"];
        assert!(energy["starved"].is_u64() && energy["converted"].is_u64());
        let mean = energy["mean"].as_array().unwrap();
        assert_eq!(mean.len(), 3);
        for series in mean {
            // Steps 0, 50, ..., 300.
            assert_eq!(series.as_array().unwrap().len(), 7);
        }
    }

    // Without the flag there is no population, and so no energy object.
    let bare = run_bin(&args("1", false)).stdout;
    assert!(!std::str::from_utf8(&bare).unwrap().contains(ENERGY_KEY));
}

/// The arguments the two `cycle_before_energy*` fixtures were recorded with.
const CYCLE_ARGS: [&str; 12] = [
    "--seeds",
    "1-2",
    "--steps",
    "600",
    "--burn-in",
    "200",
    "--sample-every",
    "200",
    "--particles",
    "300",
    "--world",
    "876x493",
];

/// `rules/cycle.toml` has conversions and no energy, so its output must not have changed.
///
/// The two fixtures are the standard output of the build before the `energy` object
/// existed, recorded on 2026-12-18 on one machine (macOS, aarch64) with the arguments
/// above. The text holds floats that went through the platform's maths library (the phases
/// of the population figures), so, like the fingerprints of `golden_state.rs`, a failure on
/// another machine may be the machine and not the code: compare against a build of the
/// previous commit there before concluding anything.
#[test]
fn a_file_with_conversions_and_no_energy_prints_the_bytes_it_printed_before() {
    let cycle = repo_file("rules/cycle.toml");
    let mut args = vec![cycle.as_str()];
    args.extend(CYCLE_ARGS);

    let before = include_str!("fixtures/cycle_before_energy.json");
    let now = run_bin(&args).stdout;
    assert_eq!(std::str::from_utf8(&now).unwrap(), before);

    args.extend(["--population-every", "20"]);
    let before = include_str!("fixtures/cycle_before_energy_population.json");
    let now = run_bin(&args).stdout;
    assert_eq!(std::str::from_utf8(&now).unwrap(), before);
    assert!(before.contains("\"population\":{\"every\":20,"));
    assert!(!before.contains(ENERGY_KEY));
}
