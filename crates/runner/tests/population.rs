//! Tests of the population series: the per-colour particle counts a run records when
//! `RunSettings::population_every` (`--population-every N`) is set, and the promise that a
//! run without it reports exactly what it did before the setting existed.
//!
//! No rule set used here has conversions, so every series here is constant. What is
//! checked is where the records fall, that they are counts of the real state, and that they
//! do not disturb anything else.

use std::path::Path;
use std::process::{Command, Output};

use gameofme_runner::{MAX_POPULATION_RECORDS, RunError, RunSettings, Setting, run};
use gameofme_sim::{RuleSet, Simulation, World, colour_counts};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");

fn repo_file(relative: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
        .to_str()
        .expect("the repository path is UTF-8")
        .to_owned()
}

/// The rules of a file in the library directory.
fn library_rules(name: &str) -> RuleSet {
    gameofme_rules::load(Path::new(&repo_file(&format!("rules/{name}"))))
        .unwrap_or_else(|error| panic!("{name} does not load: {error:?}"))
        .rules
}

/// 200 particles in a 400 x 300 world, 60 steps, sampled after steps 20, 40 and 60, three
/// seeds, no population records.
fn small(rules: &RuleSet) -> RunSettings {
    RunSettings {
        world: (400.0, 300.0),
        particles: 200,
        steps: 60,
        burn_in: 20,
        sample_every: 20,
        seeds: vec![1, 2, 3],
        jobs: 2,
        ..RunSettings::defaults_for(rules)
    }
}

/// The counts of each colour in the spawn of `seed` under `settings`, taken from the core
/// directly.
fn spawn_counts(rules: &RuleSet, settings: &RunSettings, seed: u64) -> Vec<u32> {
    let world = World::new(settings.world.0, settings.world.1).unwrap();
    let sim =
        Simulation::from_seed(world, rules.clone(), settings.particles, settings.dt, seed).unwrap();
    colour_counts(sim.particles(), rules.colours())
}

fn invalid_setting(settings: &RunSettings) -> (Setting, String) {
    match settings.validate() {
        Err(RunError::InvalidSetting { setting, message }) => (setting, message),
        other => panic!("expected an invalid setting, got {other:?}"),
    }
}

#[test]
fn the_default_is_off_and_then_no_run_has_a_population() {
    let rules = library_rules("sample.toml");
    assert_eq!(RunSettings::defaults_for(&rules).population_every, None);
    let settings = small(&rules);
    assert_eq!(settings.population_steps(), Vec::<u64>::new());
    let report = run(&rules, &settings).unwrap();
    assert_eq!(report.runs.len(), 3);
    assert!(report.runs.iter().all(|run| run.population.is_none()));
    for pretty in [false, true] {
        let json = report.to_json("sample", pretty);
        assert!(!json.contains("population"), "{json}");
    }
}

#[test]
fn recording_changes_nothing_else_in_the_report() {
    let rules = library_rules("sample.toml");
    let plain = run(&rules, &small(&rules)).unwrap();
    for every in [1, 7, 20, 1000] {
        let settings = RunSettings {
            population_every: Some(every),
            ..small(&rules)
        };
        let mut recorded = run(&rules, &settings).unwrap();
        assert!(recorded.runs.iter().all(|run| run.population.is_some()));
        assert!(recorded.summary.population.is_some());
        for run in &mut recorded.runs {
            run.population = None;
        }
        recorded.summary.population = None;
        assert_eq!(recorded, plain, "every {every}");
        assert_eq!(
            recorded.to_json("sample", false),
            plain.to_json("sample", false),
            "every {every}"
        );
    }
}

#[test]
fn a_static_rule_set_gives_a_constant_series_that_sums_to_the_particle_count() {
    // sample.toml has three colours; chasers.toml is one of the nine library entries.
    for name in ["sample.toml", "chasers.toml"] {
        let rules = library_rules(name);
        let settings = RunSettings {
            population_every: Some(20),
            ..small(&rules)
        };
        let report = run(&rules, &settings).unwrap();
        assert_eq!(report.runs.len(), settings.seeds.len());
        for (run, &seed) in report.runs.iter().zip(&settings.seeds) {
            let population = run
                .population
                .as_ref()
                .unwrap_or_else(|| panic!("{name}, seed {seed}: no population"));
            assert_eq!(population.every, 20);
            assert_eq!(population.counts.len(), rules.colours(), "{name}");

            let spawn = spawn_counts(&rules, &settings, seed);
            assert_eq!(spawn.iter().sum::<u32>(), 200);
            for (colour, series) in population.counts.iter().enumerate() {
                // Records at steps 0, 20, 40 and 60, all equal to the spawn's count.
                assert_eq!(
                    series,
                    &vec![spawn[colour]; 4],
                    "{name}, seed {seed}, colour {colour}"
                );
            }
            for record in 0..4 {
                let total: u32 = population.counts.iter().map(|series| series[record]).sum();
                assert_eq!(total, 200, "{name}, seed {seed}, record {record}");
            }
        }
        // The seeds are separate spawns, so the series are per seed and not one shared copy.
        let first = &report.runs[0].population.as_ref().unwrap().counts;
        assert!(
            report.runs[1..]
                .iter()
                .any(|run| &run.population.as_ref().unwrap().counts != first),
            "{name}: every seed has the same counts"
        );
    }
}

#[test]
fn records_fall_on_every_multiple_from_step_0_up_to_and_including_steps() {
    let rules = library_rules("sample.toml");
    let cases: [(u64, u64, &[u64]); 9] = [
        (0, 1, &[0]),
        (0, 7, &[0]),
        (60, 20, &[0, 20, 40, 60]),
        (60, 25, &[0, 25, 50]),
        (60, 60, &[0, 60]),
        (60, 61, &[0]),
        (59, 20, &[0, 20, 40]),
        (61, 20, &[0, 20, 40, 60]),
        (5, 1, &[0, 1, 2, 3, 4, 5]),
    ];
    for (steps, every, expected) in cases {
        let settings = RunSettings {
            steps,
            burn_in: steps.min(20),
            seeds: vec![4],
            population_every: Some(every),
            ..small(&rules)
        };
        assert_eq!(
            settings.population_steps(),
            expected,
            "steps {steps}, every {every}"
        );
        let report = run(&rules, &settings).unwrap();
        let population = report.runs[0].population.as_ref().unwrap();
        assert_eq!(population.every, every);
        assert_eq!(population.counts.len(), 3);
        for series in &population.counts {
            assert_eq!(series.len(), expected.len(), "steps {steps}, every {every}");
        }
    }
}

#[test]
fn records_do_not_depend_on_burn_in_or_on_the_sampling_interval() {
    let rules = library_rules("sample.toml");
    let population = |burn_in: u64, sample_every: u64| {
        let settings = RunSettings {
            burn_in,
            sample_every,
            seeds: vec![1, 2],
            population_every: Some(15),
            ..small(&rules)
        };
        let report = run(&rules, &settings).unwrap();
        report
            .runs
            .into_iter()
            .map(|run| run.population.expect("the setting is on"))
            .collect::<Vec<_>>()
    };
    let reference = population(20, 20);
    // Records at steps 0, 15, 30, 45 and 60: before, across and after the burn-in.
    assert!(
        reference
            .iter()
            .all(|population| population.counts.iter().all(|series| series.len() == 5))
    );
    for (burn_in, sample_every) in [(0, 1), (0, 7), (59, 1), (60, 1), (60, 1000), (37, 4)] {
        assert_eq!(
            population(burn_in, sample_every),
            reference,
            "burn_in {burn_in}, sample_every {sample_every}"
        );
    }
}

#[test]
fn no_particles_give_zero_counts_at_every_record() {
    let rules = library_rules("sample.toml");
    let settings = RunSettings {
        particles: 0,
        seeds: vec![1],
        population_every: Some(30),
        ..small(&rules)
    };
    let report = run(&rules, &settings).unwrap();
    let population = report.runs[0].population.as_ref().unwrap();
    assert_eq!(population.counts, vec![vec![0u32; 3]; 3]);
}

#[test]
fn the_report_is_the_same_for_any_number_of_jobs_and_from_run_to_run() {
    let rules = library_rules("sample.toml");
    let json = |jobs: usize| {
        let settings = RunSettings {
            seeds: vec![5, 1, 9, 2, 7],
            jobs,
            population_every: Some(10),
            ..small(&rules)
        };
        run(&rules, &settings).unwrap().to_json("sample", false)
    };
    let reference = json(1);
    assert!(reference.contains("\"population\":{\"every\":10,\"counts\":[["));
    for jobs in [1, 2, 3, 5, 64] {
        assert_eq!(json(jobs), reference, "jobs {jobs}");
    }
}

#[test]
fn the_json_puts_population_last_in_each_run_with_every_then_counts() {
    let rules = library_rules("sample.toml");
    let settings = RunSettings {
        seeds: vec![3, 8],
        population_every: Some(30),
        ..small(&rules)
    };
    let report = run(&rules, &settings).unwrap();
    let json = report.to_json("sample", false);

    // The exact text of each run's population, built from the core's own counts: one array
    // per colour, each with the three records (steps 0, 30 and 60).
    let mut ends = Vec::new();
    for seed in [3, 8] {
        let spawn = spawn_counts(&rules, &settings, seed);
        let series: Vec<String> = spawn
            .iter()
            .map(|count| format!("[{count},{count},{count}]"))
            .collect();
        // A constant series: the three shares are the spawn's share, and the rest is zero.
        let colours: Vec<String> = spawn
            .iter()
            .map(|&count| {
                let share = serde_json::to_string(&(f64::from(count) / 200.0)).unwrap();
                format!(
                    r#"{{"min_share":{share},"max_share":{share},"mean_share":{share},"amplitude":0.0,"cycles":0,"period_steps":0.0,"phase":0.0}}"#
                )
            })
            .collect();
        // After the colours, the seed's two minimums: a constant series has neither.
        ends.push(format!(
            r#","population":{{"every":30,"counts":[{}],"survived":true,"colours":[{}],"min_amplitude":0.0,"min_cycles":0}}}}"#,
            series.join(","),
            colours.join(",")
        ));
    }
    assert!(
        json.ends_with(&format!("{}]}}", ends[1])),
        "the document must end with the second run's population: {json}"
    );
    assert!(
        json.contains(&format!("{},{{\"seed\":8,", ends[0])),
        "the first run must end with its population: {json}"
    );
    // One per run, and one in the summary.
    assert_eq!(json.matches("\"population\"").count(), 3);
    let zero = r#"{"mean":0.0,"std":0.0,"min":0.0,"max":0.0}"#;
    assert!(
        json.contains(&format!(
            r#"]}},"population":{{"survival_fraction":1.0,"min_amplitude":{zero},"min_cycles":{zero}}}}},"runs":[{{"seed":3,"#
        )),
        "the summary must end with its population, after the histogram: {json}"
    );

    let document: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(document["schema"], 1);
    let summary: Vec<&String> = document["summary"]["population"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(
        summary,
        ["min_amplitude", "min_cycles", "survival_fraction"],
        "exactly these three keys"
    );
    assert!(document["settings"].get("population_every").is_none());
    for run in document["runs"].as_array().unwrap() {
        let keys: Vec<&String> = run["population"].as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            [
                "colours",
                "counts",
                "every",
                "min_amplitude",
                "min_cycles",
                "survived"
            ],
            "exactly these six keys"
        );
    }

    // Pretty output is the same document.
    let pretty: Value = serde_json::from_str(&report.to_json("sample", true)).unwrap();
    assert_eq!(pretty, document);
}

#[test]
fn an_interval_of_zero_is_rejected() {
    let rules = library_rules("sample.toml");
    let settings = RunSettings {
        population_every: Some(0),
        ..small(&rules)
    };
    assert_eq!(
        invalid_setting(&settings),
        (
            Setting::PopulationEvery,
            "population_every is 0; it must be at least 1".to_owned()
        )
    );
    assert_eq!(settings.population_steps(), Vec::<u64>::new());
    assert_eq!(
        run(&rules, &settings),
        Err(RunError::InvalidSetting {
            setting: Setting::PopulationEvery,
            message: "population_every is 0; it must be at least 1".to_owned(),
        })
    );
}

#[test]
fn more_than_the_cap_of_records_is_rejected_and_the_cap_itself_is_not() {
    assert_eq!(MAX_POPULATION_RECORDS, 100_000);
    let rules = library_rules("sample.toml");
    let with = |steps: u64, every: u64| RunSettings {
        steps,
        burn_in: steps,
        population_every: Some(every),
        ..small(&rules)
    };

    // Records at 0..=99_999: exactly the cap. Checked, not run.
    assert_eq!(with(99_999, 1).validate(), Ok(()));
    assert_eq!(with(10_000_000, 101).validate(), Ok(()));
    assert_eq!(with(0, 1).validate(), Ok(()));

    let (setting, message) = invalid_setting(&with(100_000, 1));
    assert_eq!(setting, Setting::PopulationEvery);
    assert_eq!(
        message,
        "steps 100000 and population_every 1 give 100001 population records; at most 100000 \
         are allowed, so raise population_every"
    );
    let (setting, message) = invalid_setting(&with(10_000_000, 100));
    assert_eq!(setting, Setting::PopulationEvery);
    assert!(
        message.contains("give 100001 population records"),
        "{message}"
    );

    // Without the setting, the same step counts are fine.
    let off = RunSettings {
        population_every: None,
        sample_every: 1_000_000,
        ..with(10_000_000, 1)
    };
    assert_eq!(off.validate(), Ok(()));
}

#[test]
fn the_population_check_comes_after_the_older_checks() {
    let rules = library_rules("sample.toml");
    let settings = RunSettings {
        jobs: 0,
        population_every: Some(0),
        ..small(&rules)
    };
    assert_eq!(invalid_setting(&settings).0, Setting::Jobs);
}

// The binary.

const SMALL: [&str; 12] = [
    "--particles",
    "200",
    "--world",
    "400x300",
    "--steps",
    "60",
    "--burn-in",
    "20",
    "--sample-every",
    "20",
    "--seeds",
    "1-3",
];

/// The sample rule file with the small settings and then `extra`.
fn run_small(extra: &[&str]) -> Output {
    let file = repo_file("rules/sample.toml");
    let mut args = vec![file.as_str()];
    args.extend(SMALL);
    args.extend(extra);
    Command::new(BIN)
        .args(&args)
        .output()
        .expect("the binary starts")
}

/// Asserts a clean success and returns stdout.
fn success(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "stderr: {stderr}");
    assert_eq!(stderr, "", "stderr must be empty on success");
    String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8")
}

/// Asserts exit code 2, nothing on stdout, and one `error: ` line holding every needle.
fn usage_failure(output: &Output, needles: &[&str]) {
    let line = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "stderr: {line}");
    assert!(output.stdout.is_empty(), "stdout must be empty on failure");
    assert!(line.starts_with("error: "), "stderr: {line:?}");
    assert_eq!(line.lines().count(), 1, "stderr must be one line: {line:?}");
    for needle in needles {
        assert!(line.contains(needle), "{needle:?} is not in {line:?}");
    }
}

#[test]
fn the_flag_adds_population_to_each_run_and_nothing_else() {
    let plain_text = success(&run_small(&[]));
    assert!(!plain_text.contains("population"));
    let text = success(&run_small(&["--population-every", "20"]));
    assert!(text.ends_with("}\n") && !text.trim_end().contains('\n'));

    let plain: Value = serde_json::from_str(&plain_text).unwrap();
    let mut document: Value = serde_json::from_str(&text).unwrap();
    for run in document["runs"].as_array_mut().unwrap() {
        let population = run
            .as_object_mut()
            .unwrap()
            .remove("population")
            .expect("each run has a population");
        assert_eq!(population["every"], 20);
        let counts = population["counts"].as_array().unwrap();
        assert_eq!(counts.len(), 3, "one series per colour");
        let series: Vec<Vec<u64>> = counts
            .iter()
            .map(|series| {
                series
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|count| count.as_u64().expect("a count is a whole number"))
                    .collect()
            })
            .collect();
        for one in &series {
            assert_eq!(one.len(), 4, "records at steps 0, 20, 40 and 60");
            assert!(one.iter().all(|&count| count == one[0]), "{one:?}");
        }
        for record in 0..4 {
            assert_eq!(series.iter().map(|one| one[record]).sum::<u64>(), 200);
        }
    }
    let summary = document["summary"]
        .as_object_mut()
        .unwrap()
        .remove("population")
        .expect("the summary has a population");
    assert_eq!(summary["survival_fraction"], 1.0);
    // With the populations taken out, the document is the one printed without the flag.
    assert_eq!(document, plain);
}

#[test]
fn the_flag_takes_both_forms_and_the_output_is_the_same_bytes_for_any_jobs() {
    let reference = success(&run_small(&["--population-every", "10"]));
    assert!(reference.contains("\"population\":{\"every\":10,\"counts\":[["));
    assert_eq!(success(&run_small(&["--population-every=10"])), reference);
    assert_eq!(
        success(&run_small(&["--population-every", "10"])),
        reference
    );
    for jobs in ["1", "2", "3", "16"] {
        assert_eq!(
            success(&run_small(&["--population-every", "10", "--jobs", jobs])),
            reference,
            "--jobs {jobs}"
        );
    }
}

#[test]
fn the_spawn_alone_gives_one_record() {
    let file = repo_file("rules/sample.toml");
    for every in ["1", "100"] {
        let output = Command::new(BIN)
            .args([
                file.as_str(),
                "--steps",
                "0",
                "--particles",
                "200",
                "--world",
                "400x300",
                "--seeds",
                "6",
                "--population-every",
                every,
            ])
            .output()
            .expect("the binary starts");
        let document: Value = serde_json::from_str(&success(&output)).unwrap();
        let counts = document["runs"][0]["population"]["counts"]
            .as_array()
            .unwrap();
        assert_eq!(counts.len(), 3);
        let mut total = 0;
        for series in counts {
            let series = series.as_array().unwrap();
            assert_eq!(series.len(), 1, "--population-every {every}");
            total += series[0].as_u64().unwrap();
        }
        assert_eq!(total, 200);
    }
}

#[test]
fn a_bad_interval_exits_2_and_names_the_flag() {
    let cases: [(&[&str], &[&str]); 8] = [
        (
            &["--population-every", "0"],
            &["--population-every", "population_every is 0", "at least 1"],
        ),
        (
            &["--population-every", "often"],
            &["--population-every", "'often'"],
        ),
        (
            &["--population-every", "-5"],
            &["--population-every", "'-5'"],
        ),
        (
            &["--population-every", "1.5"],
            &["--population-every", "'1.5'"],
        ),
        (&["--population-every="], &["--population-every", "''"]),
        (
            &["--population-every"],
            &["--population-every", "needs a value"],
        ),
        (
            &["--population-every", "5", "--population-every", "5"],
            &["--population-every", "more than once"],
        ),
        (
            &["--population-every", "99999999999999999999"],
            &["--population-every", "too large"],
        ),
    ];
    for (extra, needles) in cases {
        usage_failure(&run_small(extra), needles);
    }
}

#[test]
fn too_many_records_exits_2_before_anything_runs_and_says_how_to_fix_it() {
    let file = repo_file("rules/sample.toml");
    let output = Command::new(BIN)
        .args([
            file.as_str(),
            "--steps",
            "100000",
            "--population-every",
            "1",
        ])
        .output()
        .expect("the binary starts");
    usage_failure(
        &output,
        &[
            "--population-every",
            "100001 population records",
            "at most 100000",
            "raise population_every",
        ],
    );
    // The same mistake is reported before the rule file is opened.
    let output = Command::new(BIN)
        .args(["no-such-file.toml", "--population-every", "0"])
        .output()
        .expect("the binary starts");
    usage_failure(&output, &["--population-every"]);
}

#[test]
fn help_lists_the_flag() {
    let output = Command::new(BIN)
        .arg("--help")
        .output()
        .expect("the binary starts");
    let text = success(&output);
    assert!(text.contains("--population-every N"), "{text}");
    assert!(text.contains("at most 100000 records"), "{text}");
}

// The figures.

/// The nine static entries of the rule library, by name and not read from the directory, so
/// that an entry which does change colours can be added there without touching this list.
const STATIC_ENTRIES: [&str; 9] = [
    "archipelago.toml",
    "boil.toml",
    "chasers.toml",
    "continents.toml",
    "drifters.toml",
    "droplets.toml",
    "frost.toml",
    "herds.toml",
    "hot-gas.toml",
];

#[test]
fn a_static_entry_reports_amplitude_and_cycles_of_exactly_zero_and_full_survival() {
    for name in STATIC_ENTRIES.into_iter().chain(["sample.toml"]) {
        let rules = library_rules(name);
        let settings = RunSettings {
            population_every: Some(10),
            ..small(&rules)
        };
        let report = run(&rules, &settings).unwrap();

        let summary = report
            .summary
            .population
            .unwrap_or_else(|| panic!("{name}: no population in the summary"));
        assert_eq!(summary.survival_fraction, 1.0, "{name}");
        for spread in [summary.min_amplitude, summary.min_cycles] {
            assert_eq!(
                (spread.mean, spread.std, spread.min, spread.max),
                (0.0, 0.0, 0.0, 0.0),
                "{name}"
            );
        }

        for (run, &seed) in report.runs.iter().zip(&settings.seeds) {
            let population = run.population.as_ref().unwrap();
            assert!(population.survived, "{name}, seed {seed}");
            assert_eq!(population.colours.len(), rules.colours(), "{name}");
            let spawn = spawn_counts(&rules, &settings, seed);
            let mut total_share = 0.0;
            for (colour, figures) in population.colours.iter().enumerate() {
                let at = format!("{name}, seed {seed}, colour {colour}");
                // Exact comparisons: a constant series must not pick up a rounding error.
                assert_eq!(figures.amplitude, 0.0, "{at}");
                assert_eq!(figures.cycles, 0, "{at}");
                assert_eq!(figures.period_steps, 0.0, "{at}");
                assert_eq!(figures.phase, 0.0, "{at}");
                let share = f64::from(spawn[colour]) / 200.0;
                assert_eq!(figures.min_share, share, "{at}");
                assert_eq!(figures.max_share, share, "{at}");
                assert_eq!(figures.mean_share, share, "{at}");
                total_share += figures.mean_share;
            }
            assert!((total_share - 1.0).abs() < 1e-12, "{name}, seed {seed}");
        }
    }
}

#[test]
fn the_figures_do_not_depend_on_the_sampling_interval_but_the_window_follows_burn_in() {
    let rules = library_rules("sample.toml");
    let colours = |burn_in: u64, sample_every: u64| {
        let settings = RunSettings {
            burn_in,
            sample_every,
            seeds: vec![2],
            population_every: Some(25),
            ..small(&rules)
        };
        let report = run(&rules, &settings).unwrap();
        let population = report.runs[0].population.clone().unwrap();
        assert!(population.survived);
        population.colours
    };
    // Records at steps 0, 25 and 50.
    let reference = colours(20, 20);
    assert!(reference.iter().any(|figures| figures.mean_share > 0.0));
    assert_eq!(colours(20, 1), reference);
    assert_eq!(colours(0, 7), reference);
    assert_eq!(colours(50, 1), reference);
    // A burn-in past the last record leaves an empty window: every figure is 0, and the run
    // has still survived.
    for burn_in in [51, 60] {
        for figures in colours(burn_in, 1) {
            assert_eq!(
                (figures.min_share, figures.max_share, figures.mean_share),
                (0.0, 0.0, 0.0)
            );
            assert_eq!((figures.amplitude, figures.cycles), (0.0, 0));
        }
    }
}

#[test]
fn no_particles_give_figures_of_zero_and_valid_json() {
    let rules = library_rules("sample.toml");
    let settings = RunSettings {
        particles: 0,
        seeds: vec![1, 2],
        population_every: Some(30),
        ..small(&rules)
    };
    let report = run(&rules, &settings).unwrap();
    let json = report.to_json("sample", false);
    assert!(!json.contains("null") && !json.contains("NaN"), "{json}");
    let document: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(document["summary"]["population"]["survival_fraction"], 1.0);
    for run in document["runs"].as_array().unwrap() {
        assert_eq!(run["population"]["survived"], true);
        for figures in run["population"]["colours"].as_array().unwrap() {
            for key in ["min_share", "max_share", "mean_share", "amplitude"] {
                assert_eq!(figures[key], 0.0, "{key}");
            }
            assert_eq!(figures["cycles"], 0);
        }
    }
}

#[test]
fn the_json_keys_of_the_figures_come_in_the_documented_order() {
    let rules = library_rules("sample.toml");
    let settings = RunSettings {
        seeds: vec![1],
        population_every: Some(30),
        ..small(&rules)
    };
    let json = run(&rules, &settings).unwrap().to_json("sample", false);
    let position = |needle: &str| {
        json.rfind(needle)
            .unwrap_or_else(|| panic!("{needle} is not in {json}"))
    };
    // Within the run: every, counts, survived, colours with each colour's figures, and then
    // the seed's two minimums, which close the run. Their text differs from the summary's
    // keys of the same names, which hold a spread and not a number.
    let run_keys = [
        "\"every\":",
        "\"counts\":",
        "\"survived\":",
        "\"colours\":[{",
        "}],\"min_amplitude\":0.0,",
        ",\"min_cycles\":0}}]}",
    ]
    .map(position);
    assert!(run_keys.is_sorted(), "{run_keys:?}");
    assert!(json.ends_with(",\"min_amplitude\":0.0,\"min_cycles\":0}}]}"));
    let last_colour = &json[json.rfind("{\"min_share\"").unwrap()..];
    let figure_keys = [
        "\"min_share\":",
        "\"max_share\":",
        "\"mean_share\":",
        "\"amplitude\":",
        "\"cycles\":",
        "\"period_steps\":",
        "\"phase\":",
    ]
    .map(|key| last_colour.find(key).unwrap());
    assert!(figure_keys.is_sorted(), "{figure_keys:?}");
    // Within the summary: after the histogram, the fraction and then the two spreads.
    let summary_keys = [
        "\"cluster_size_histogram\":{\"bin_min\":[1,2,4,8,16,32,64,128],\"mean_count\"",
        "\"population\":{\"survival_fraction\":",
        "\"min_amplitude\":{\"mean\":",
        "\"min_cycles\":{\"mean\":",
        "\"runs\":[",
    ]
    .map(|key| {
        json.find(key)
            .unwrap_or_else(|| panic!("{key} is not in {json}"))
    });
    assert!(summary_keys.is_sorted(), "{summary_keys:?}");
}

#[test]
fn each_runs_minimums_are_the_values_the_summary_spreads_are_built_from() {
    // Every colour participates, so a run's two fields are the minimums over all of its
    // colours, and the summary's spreads are the spreads of those fields across the seeds.
    // No rule set changes a colour yet, so the values are all 0 here; the agreement with
    // values that differ is tested on hand-built runs beside `population::summarise`.
    for name in ["sample.toml", "chasers.toml"] {
        let rules = library_rules(name);
        let settings = RunSettings {
            seeds: vec![1, 2, 3, 4],
            population_every: Some(10),
            ..small(&rules)
        };
        let report = run(&rules, &settings).unwrap();
        let summary = report.summary.population.unwrap();
        let all: Vec<usize> = (0..rules.colours()).collect();
        let mut amplitudes = Vec::new();
        let mut cycles = Vec::new();
        for run in &report.runs {
            let population = run.population.as_ref().unwrap();
            let (amplitude, fewest) =
                gameofme_runner::population::seed_minimums(&population.colours, &all);
            assert_eq!(population.min_amplitude, amplitude, "{name}");
            assert_eq!(population.min_cycles as f64, fewest, "{name}");
            let smallest = population
                .colours
                .iter()
                .map(|figures| figures.amplitude)
                .fold(f64::INFINITY, f64::min);
            assert_eq!(population.min_amplitude, smallest, "{name}");
            let least = population
                .colours
                .iter()
                .map(|figures| figures.cycles)
                .min();
            assert_eq!(Some(population.min_cycles), least, "{name}");
            amplitudes.push(population.min_amplitude);
            cycles.push(population.min_cycles as f64);
        }
        for (spread, values) in [
            (summary.min_amplitude, &amplitudes),
            (summary.min_cycles, &cycles),
        ] {
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            let min = values.iter().copied().fold(f64::INFINITY, f64::min);
            let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            assert_eq!((spread.mean, spread.min, spread.max), (mean, min, max));
            assert_eq!(spread.std, 0.0, "{name}: a static entry has no spread");
        }

        // In the JSON the fields are numbers, the second a whole one.
        let document: Value = serde_json::from_str(&report.to_json(name, false)).unwrap();
        for run in document["runs"].as_array().unwrap() {
            assert_eq!(run["population"]["min_amplitude"], 0.0);
            assert!(run["population"]["min_cycles"].is_u64());
            assert_eq!(run["population"]["min_cycles"], 0);
        }
    }
}
