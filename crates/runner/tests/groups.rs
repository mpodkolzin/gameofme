//! The `groups` object of a run (milestone 9, design section 2.2): when it is present, that
//! nothing else changes with it, and that its values are the means over the run's samples.
//! The two measurements themselves are unit tested in the core.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gameofme_runner::{GroupFigures, RunSettings, run};
use gameofme_sim::{MetricsConfig, RuleSet, Simulation, World, measure_groups};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");

/// 200 particles at the standard density for 400 steps, sampled after steps 200, 300 and
/// 400, two seeds.
const SMALL: [&str; 12] = [
    "--particles",
    "200",
    "--world",
    "716x402",
    "--steps",
    "400",
    "--burn-in",
    "200",
    "--sample-every",
    "100",
    "--seeds",
    "1-2",
];

fn repo_file(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn herds() -> RuleSet {
    gameofme_rules::load(&repo_file("rules/herds.toml"))
        .expect("the library entry loads")
        .rules
}

/// The settings of [`SMALL`].
fn small(rules: &RuleSet) -> RunSettings {
    RunSettings {
        world: (716.0, 402.0),
        particles: 200,
        steps: 400,
        burn_in: 200,
        sample_every: 100,
        seeds: vec![1, 2],
        ..RunSettings::defaults_for(rules)
    }
}

fn grouped(settings: RunSettings) -> RunSettings {
    RunSettings {
        group_metrics: true,
        ..settings
    }
}

fn run_bin(file: &str, extra: &[&str]) -> Output {
    Command::new(BIN)
        .arg(repo_file(file))
        .args(SMALL)
        .args(extra)
        .output()
        .expect("the binary starts")
}

/// Runs `rules` at the settings of [`SMALL`] and asserts that every seed's figures are the
/// means over the samples of a simulation stepped here. Returns those means, one per seed.
fn assert_means_over_the_samples(rules: &RuleSet) -> Vec<GroupFigures> {
    // A cluster definition of its own, so that a run using the default would be noticed.
    let metrics = MetricsConfig {
        link_radius: 22.0,
        min_cluster_size: 4,
    };
    let settings = RunSettings {
        metrics,
        ..grouped(small(rules))
    };
    let report = run(rules, &settings).unwrap();
    assert_eq!(settings.sample_steps(), [200, 300, 400]);
    let mut means = Vec::new();
    for run in &report.runs {
        let world = World::new(716.0, 402.0).unwrap();
        let mut sim =
            Simulation::from_seed(world, rules.clone(), 200, settings.dt, run.seed).unwrap();
        let (mut motion, mut cap) = (0.0, 0.0);
        for at in settings.sample_steps() {
            while sim.step_count() < at {
                sim.step();
            }
            let groups = measure_groups(&sim, &metrics);
            motion += groups.group_motion;
            cap += groups.at_speed_cap;
        }
        let expected = GroupFigures {
            group_motion: motion / 3.0,
            at_speed_cap: cap / 3.0,
        };
        assert_eq!(run.groups, Some(expected), "seed {}", run.seed);
        means.push(expected);
    }
    assert_eq!(means.len(), 2);
    means
}

#[test]
fn the_figures_are_the_means_over_the_samples_of_the_other_metrics() {
    for figures in assert_means_over_the_samples(&herds()) {
        assert!(figures.group_motion > 0.05, "{figures:?}");
    }
}

#[test]
fn the_speed_cap_share_is_the_mean_over_the_samples_where_particles_reach_the_cap() {
    // `herds` never comes near its cap, so there the comparison is between zeros.
    let hot_gas = gameofme_rules::load(&repo_file("rules/hot-gas.toml"))
        .expect("the library entry loads")
        .rules;
    for figures in assert_means_over_the_samples(&hot_gas) {
        assert!(figures.at_speed_cap > 0.0, "{figures:?}");
    }
}

#[test]
fn the_object_is_the_only_addition_and_does_not_depend_on_the_jobs() {
    let rules = herds();
    let plain = run(&rules, &small(&rules)).unwrap();
    assert!(plain.runs.iter().all(|run| run.groups.is_none()));

    let mut asked = run(&rules, &grouped(small(&rules))).unwrap();
    let one_job = RunSettings {
        jobs: 1,
        ..grouped(small(&rules))
    };
    assert_eq!(asked, run(&rules, &one_job).unwrap());
    for run in &mut asked.runs {
        assert!(run.groups.take().is_some());
    }
    assert_eq!(asked, plain);
}

#[test]
fn the_spawn_and_an_empty_world_give_zeros() {
    let zeros = Some(GroupFigures {
        group_motion: 0.0,
        at_speed_cap: 0.0,
    });
    let rules = herds();
    let spawn = RunSettings {
        steps: 0,
        burn_in: 0,
        ..grouped(small(&rules))
    };
    let empty = RunSettings {
        particles: 0,
        ..grouped(small(&rules))
    };
    for settings in [spawn, empty] {
        let report = run(&rules, &settings).unwrap();
        assert!(report.runs.iter().all(|run| run.groups == zeros));
    }
}

#[test]
fn the_flag_adds_one_object_per_run_and_no_other_byte() {
    for file in [
        "rules/herds.toml",
        "rules/cycle.toml",
        "rules/chain.toml",
        "controllers/hold-half.toml",
    ] {
        let plain = run_bin(file, &[]);
        let asked = run_bin(file, &["--group-metrics"]);
        for output in [&plain, &asked] {
            assert_eq!(output.status.code(), Some(0), "{file}: {output:?}");
            assert_eq!(output.stderr, b"", "{file}");
        }
        let plain = String::from_utf8(plain.stdout).unwrap();
        let mut asked = String::from_utf8(asked.stdout).unwrap();
        assert!(!plain.contains("group"), "{file}");

        let document: Value = serde_json::from_str(&asked).unwrap();
        for run in document["runs"].as_array().unwrap() {
            let object = run["groups"].as_object().unwrap();
            assert_eq!(object.len(), 2, "{file}");
            for key in ["group_motion", "at_speed_cap"] {
                let value = object[key].as_f64().unwrap();
                assert!((0.0..=1.0).contains(&value), "{file}: {key} is {value}");
            }
        }

        // Cutting the objects out must leave exactly the bytes printed without the flag.
        let mut cut = 0;
        while let Some(start) = asked.find(",\"groups\":{\"group_motion\":") {
            let end = start + asked[start..].find('}').unwrap() + 1;
            asked.replace_range(start..end, "");
            cut += 1;
        }
        assert_eq!(cut, 2, "{file}: one object per seed");
        assert_eq!(asked, plain, "{file}");
    }
}
