//! The population series of a rule set that converts (milestone 7, task 4): the first runs in
//! which the series is not constant.
//!
//! The rule set is built in-process, since rule files cannot yet hold conversions. It has
//! four colours: 0, 1 and 2 form a cycle (0 converts 1, 1 converts 2, 2 converts 0, each into
//! its own colour) and colour 3 is a bystander that no rule names.

use gameofme_runner::{RunSettings, run};
use gameofme_sim::{
    Conversion, ConversionSet, Params, Rng, RuleSet, Simulation, World, colour_counts,
};

const PARTICLES: usize = 300;
const BYSTANDER: usize = 3;

fn cycle_with_a_bystander() -> RuleSet {
    let rule = |by, from| Conversion {
        by,
        from,
        to: by,
        probability: 0.05,
        gain: 0.0,
    };
    let cycle = ConversionSet::new(25.0, vec![rule(0, 1), rule(1, 2), rule(2, 0)]).unwrap();
    RuleSet::random(4, Params::default(), &mut Rng::new(7))
        .unwrap()
        .with_conversions(Some(cycle))
        .unwrap()
}

/// 300 particles in a 500 x 400 world for 400 steps, a record every 10 steps (41 records),
/// figures over the records from step 100 on, three seeds.
fn settings(rules: &RuleSet) -> RunSettings {
    RunSettings {
        world: (500.0, 400.0),
        particles: PARTICLES,
        steps: 400,
        burn_in: 100,
        sample_every: 100,
        seeds: vec![1, 2, 3],
        jobs: 2,
        population_every: Some(10),
        ..RunSettings::defaults_for(rules)
    }
}

#[test]
fn a_converting_rule_set_gives_a_series_that_changes_and_still_sums_to_the_particle_count() {
    let rules = cycle_with_a_bystander();
    assert_eq!(rules.participating_colours(), vec![0, 1, 2]);
    let settings = settings(&rules);
    let report = run(&rules, &settings).unwrap();
    assert_eq!(report.runs.len(), 3);

    for (run, &seed) in report.runs.iter().zip(&settings.seeds) {
        let population = run.population.as_ref().expect("the series was asked for");
        assert_eq!(population.every, 10);
        assert_eq!(population.counts.len(), 4, "seed {seed}");
        for series in &population.counts {
            assert_eq!(series.len(), 41, "seed {seed}");
        }
        for record in 0..41 {
            let total: u32 = population.counts.iter().map(|series| series[record]).sum();
            assert_eq!(total as usize, PARTICLES, "seed {seed}, record {record}");
        }

        // The colours of the cycle move; the bystander does not.
        for (colour, series) in population.counts.iter().enumerate().take(3) {
            let (min, max) = (series.iter().min().unwrap(), series.iter().max().unwrap());
            assert!(
                max - min >= 10,
                "seed {seed}, colour {colour}: the series stays within {min}..={max}"
            );
        }
        let bystander = &population.counts[BYSTANDER];
        assert!(bystander[0] > 0, "seed {seed}: no bystander was spawned");
        assert_eq!(bystander, &vec![bystander[0]; 41], "seed {seed}");
    }
}

#[test]
fn the_series_is_the_one_the_core_gives_for_the_same_seed() {
    // The runner builds with `Simulation::from_seed`, so the seed is also the chance seed.
    // Stepping the core directly must give the same counts at the same steps.
    let rules = cycle_with_a_bystander();
    let settings = settings(&rules);
    let report = run(&rules, &settings).unwrap();
    let world = World::new(settings.world.0, settings.world.1).unwrap();

    for (run, &seed) in report.runs.iter().zip(&settings.seeds) {
        let counts = &run.population.as_ref().unwrap().counts;
        let mut sim =
            Simulation::from_seed(world, rules.clone(), PARTICLES, settings.dt, seed).unwrap();
        assert_eq!(sim.chance_seed(), seed);
        for record in 0..41 {
            let expected = colour_counts(sim.particles(), 4);
            let recorded: Vec<u32> = counts.iter().map(|series| series[record]).collect();
            assert_eq!(recorded, expected, "seed {seed}, step {}", record * 10);
            for _ in 0..10 {
                sim.step();
            }
        }

        // With another chance seed the same spawn gives another series, so the agreement
        // above depends on the seed reaching the draws.
        let mut other = Simulation::from_seed(world, rules.clone(), PARTICLES, settings.dt, seed)
            .unwrap()
            .with_chance_seed(seed + 100);
        for _ in 0..400 {
            other.step();
        }
        let last: Vec<u32> = counts.iter().map(|series| series[40]).collect();
        assert_ne!(colour_counts(other.particles(), 4), last, "seed {seed}");
    }
}

#[test]
fn a_bystander_colour_does_not_lower_the_minimum_amplitude() {
    let rules = cycle_with_a_bystander();
    let settings = settings(&rules);
    let report = run(&rules, &settings).unwrap();

    for (run, &seed) in report.runs.iter().zip(&settings.seeds) {
        let population = run.population.as_ref().unwrap();
        let figures = &population.colours;
        assert_eq!(figures.len(), 4, "seed {seed}");

        // The bystander's own amplitude is exactly zero, and would be the minimum if it
        // were counted.
        assert_eq!(figures[BYSTANDER].amplitude, 0.0, "seed {seed}");
        let of_the_cycle = figures[..3]
            .iter()
            .map(|colour| colour.amplitude)
            .fold(f64::INFINITY, f64::min);
        assert!(
            of_the_cycle >= 0.03,
            "seed {seed}: the smallest amplitude in the cycle is {of_the_cycle}"
        );
        assert_eq!(population.min_amplitude, of_the_cycle, "seed {seed}");
    }

    let summary = report.summary.population.expect("the series was asked for");
    assert!(
        summary.min_amplitude.min >= 0.03,
        "the summary's smallest minimum amplitude is {}",
        summary.min_amplitude.min
    );
}

#[test]
fn a_converting_report_is_the_same_for_any_number_of_jobs_and_from_run_to_run() {
    let rules = cycle_with_a_bystander();
    let base = settings(&rules);
    let one = run(
        &rules,
        &RunSettings {
            jobs: 1,
            ..base.clone()
        },
    )
    .unwrap();
    let three = run(
        &rules,
        &RunSettings {
            jobs: 3,
            ..base.clone()
        },
    )
    .unwrap();
    let again = run(&rules, &base).unwrap();
    let json = |report: &gameofme_runner::Report| report.to_json("cycle", true);
    assert_eq!(json(&one), json(&three));
    assert_eq!(json(&one), json(&again));
}

#[test]
fn removing_the_conversions_makes_the_series_constant_again() {
    let rules = cycle_with_a_bystander().with_conversions(None).unwrap();
    let report = run(&rules, &settings(&rules)).unwrap();
    for run in &report.runs {
        let population = run.population.as_ref().unwrap();
        for series in &population.counts {
            assert_eq!(series, &vec![series[0]; 41]);
        }
        assert_eq!(population.min_amplitude, 0.0);
    }
}
