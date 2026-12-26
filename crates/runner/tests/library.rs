//! Tests of the runner library: `run`, the sampling rule, the aggregation and the JSON.

use gameofme_runner::{
    Histogram, MAX_PARTICLES, MAX_SAMPLES, MAX_SEEDS, MAX_STEPS, Report, ReportSettings, RunError,
    RunSettings, SeedMetrics, SeedRun, Series, Setting, Spread, Summary, run,
};
use gameofme_sim::{
    Metrics, MetricsConfig, Params, Rng, RuleSet, Simulation, World, measure, size_histogram,
};

/// Six colours with random weights: enough structure that the metrics differ between seeds
/// and between samples.
fn lively_rules() -> RuleSet {
    RuleSet::random(6, Params::default(), &mut Rng::new(77)).unwrap()
}

/// 150 particles in a 400 x 300 world, 60 steps, sampled after steps 20, 40 and 60.
fn small(rules: &RuleSet) -> RunSettings {
    RunSettings {
        world: (400.0, 300.0),
        particles: 150,
        steps: 60,
        burn_in: 20,
        sample_every: 20,
        seeds: vec![1, 2, 3],
        jobs: 2,
        ..RunSettings::defaults_for(rules)
    }
}

/// The six reported values of one state, in the order of `SeedMetrics`' fields.
fn values(metrics: &Metrics) -> [f64; 6] {
    [
        metrics.mean_speed,
        metrics.mean_kinetic_energy,
        metrics.cluster_count as f64,
        metrics.largest_cluster_fraction,
        metrics.clustered_fraction,
        metrics.mean_cluster_size,
    ]
}

fn series_of(metrics: &SeedMetrics) -> [Series; 6] {
    [
        metrics.mean_speed,
        metrics.mean_kinetic_energy,
        metrics.cluster_count,
        metrics.largest_cluster_fraction,
        metrics.clustered_fraction,
        metrics.mean_cluster_size,
    ]
}

fn spreads_of(summary: &Summary) -> [Spread; 6] {
    [
        summary.mean_speed,
        summary.mean_kinetic_energy,
        summary.cluster_count,
        summary.largest_cluster_fraction,
        summary.clustered_fraction,
        summary.mean_cluster_size,
    ]
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// Population standard deviation: divide by the count, not by one less.
fn population_std(values: &[f64]) -> f64 {
    let mean = mean(values);
    let squares: f64 = values.iter().map(|v| (v - mean) * (v - mean)).sum();
    (squares / values.len() as f64).sqrt()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs())
}

fn invalid_setting(settings: &RunSettings) -> (Setting, String) {
    match settings.validate() {
        Err(RunError::InvalidSetting { setting, message }) => (setting, message),
        other => panic!("expected an invalid setting, got {other:?}"),
    }
}

#[test]
fn defaults_match_the_design() {
    let rules = lively_rules();
    let settings = RunSettings::defaults_for(&rules);
    assert_eq!(settings.world, (1600.0, 900.0));
    assert_eq!(settings.particles, 1000);
    assert_eq!(settings.dt, 1.0 / 60.0);
    assert_eq!(settings.steps, 2000);
    assert_eq!(settings.burn_in, 1000);
    assert_eq!(settings.sample_every, 100);
    assert_eq!(settings.seeds, [1, 2, 3, 4, 5]);
    assert_eq!(settings.metrics, MetricsConfig::for_params(rules.params()));
    assert_eq!(settings.metrics.link_radius, 18.75);
    assert!((1..=5).contains(&settings.jobs));
    assert_eq!(settings.validate(), Ok(()));
    assert_eq!(
        settings.sample_steps(),
        [
            1000, 1100, 1200, 1300, 1400, 1500, 1600, 1700, 1800, 1900, 2000
        ]
    );

    // The link radius follows the rule set's parameters.
    let narrow = RuleSet::new(
        1,
        vec![0.0],
        Params {
            r_repel: 8.0,
            ..Params::default()
        },
    )
    .unwrap();
    assert_eq!(RunSettings::defaults_for(&narrow).metrics.link_radius, 6.0);
}

#[test]
fn running_twice_gives_equal_reports() {
    let rules = lively_rules();
    let settings = small(&rules);
    let first = run(&rules, &settings).unwrap();
    let second = run(&rules, &settings).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.to_json("x", false), second.to_json("x", false));

    // The comparison would be empty if nothing moved or every seed gave the same numbers.
    assert!(first.summary.mean_speed.mean > 1.0);
    assert!(first.summary.mean_speed.std > 0.0);
    assert!(first.runs[0].metrics.mean_speed.std > 0.0);
}

#[test]
fn the_job_count_does_not_change_a_byte() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    settings.seeds = vec![1, 2, 3, 4, 5, 6, 7];
    settings.jobs = 1;
    let one = run(&rules, &settings).unwrap();
    for jobs in [2, 4, 7, 64] {
        settings.jobs = jobs;
        let many = run(&rules, &settings).unwrap();
        assert_eq!(many, one, "jobs {jobs}");
        assert_eq!(many.to_json("x", false), one.to_json("x", false));
        assert_eq!(many.to_json("x", true), one.to_json("x", true));
    }
    assert!(!one.to_json("x", true).contains("jobs"));
}

#[test]
fn runs_are_in_seed_order_and_each_equals_that_seed_alone() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    settings.seeds = vec![9, 1, 5, 3];
    settings.jobs = 4;
    let together = run(&rules, &settings).unwrap();
    assert_eq!(together.settings.seeds, [9, 1, 5, 3]);
    assert_eq!(
        together.runs.iter().map(|r| r.seed).collect::<Vec<_>>(),
        [9, 1, 5, 3]
    );
    for (index, &seed) in settings.seeds.iter().enumerate() {
        let alone = run(
            &rules,
            &RunSettings {
                seeds: vec![seed],
                jobs: 1,
                ..settings.clone()
            },
        )
        .unwrap();
        assert_eq!(together.runs[index], alone.runs[0], "seed {seed}");
    }
    // Different seeds must give different numbers, or the order check proves nothing.
    assert_ne!(together.runs[0].metrics, together.runs[1].metrics);
}

#[test]
fn sample_steps_count_back_from_the_last_step() {
    let cases: [(u64, u64, u64, &[u64]); 12] = [
        (0, 0, 100, &[0]),
        (0, 0, 1, &[0]),
        (10, 0, 3, &[1, 4, 7, 10]),
        (10, 4, 3, &[4, 7, 10]),
        (10, 5, 3, &[7, 10]),
        (10, 10, 3, &[10]),
        (10, 0, 100, &[10]),
        (10, 0, 10, &[0, 10]),
        (7, 0, 1, &[0, 1, 2, 3, 4, 5, 6, 7]),
        (500, 300, 100, &[300, 400, 500]),
        (30, 5, 10, &[10, 20, 30]),
        (u64::MAX, u64::MAX - 2, 2, &[u64::MAX - 2, u64::MAX]),
    ];
    let rules = lively_rules();
    for (steps, burn_in, sample_every, expected) in cases {
        let settings = RunSettings {
            steps,
            burn_in,
            sample_every,
            ..RunSettings::defaults_for(&rules)
        };
        assert_eq!(
            settings.sample_steps(),
            expected,
            "steps {steps}, burn-in {burn_in}, every {sample_every}"
        );
        // The sampling rule holds up to u64::MAX, but a run that long is refused.
        if steps <= MAX_STEPS {
            assert_eq!(settings.validate(), Ok(()));
        } else {
            assert_eq!(invalid_setting(&settings).0, Setting::Steps);
        }
    }
}

/// Recomputes one seed by stepping a simulation by hand and measuring at the steps the
/// sampling rule names, then compares every reported figure.
#[test]
fn a_seed_reports_the_statistics_of_measurements_at_the_sample_steps() {
    let rules = lively_rules();
    // Samples after steps 10, 20 and 30: anchored on the last step, not on the burn-in
    // (which would give 5, 15 and 25).
    let settings = RunSettings {
        world: (400.0, 300.0),
        particles: 150,
        steps: 30,
        burn_in: 5,
        sample_every: 10,
        seeds: vec![4],
        jobs: 1,
        ..RunSettings::defaults_for(&rules)
    };
    let report = run(&rules, &settings).unwrap();
    assert_eq!(report.settings.samples, 3);

    let world = World::new(400.0, 300.0).unwrap();
    let mut sim = Simulation::from_seed(world, rules.clone(), 150, settings.dt, 4).unwrap();
    let mut samples: Vec<[f64; 6]> = Vec::new();
    let mut bins = [0.0f64; 8]; // ilog2(150) + 1
    for step in 1..=30 {
        sim.step();
        if [10, 20, 30].contains(&step) {
            let metrics = measure(&sim, &settings.metrics);
            samples.push(values(&metrics));
            for (bin, count) in bins
                .iter_mut()
                .zip(size_histogram(&metrics.component_sizes, 150))
            {
                *bin += count as f64;
            }
        }
    }

    let seed_run = &report.runs[0];
    for (index, series) in series_of(&seed_run.metrics).iter().enumerate() {
        let column: Vec<f64> = samples.iter().map(|sample| sample[index]).collect();
        assert_eq!(series.mean, mean(&column), "metric {index}");
        assert_eq!(series.last, column[2], "metric {index}");
        assert_eq!(
            series.min,
            column.iter().copied().fold(f64::INFINITY, f64::min)
        );
        assert_eq!(
            series.max,
            column.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        );
        assert!(
            close(series.std, population_std(&column)),
            "metric {index}: {} against {}",
            series.std,
            population_std(&column)
        );
    }
    // The state changes between samples, so a wrong anchor or a sample deviation would show.
    assert!(seed_run.metrics.mean_speed.std > 0.0);
    assert!(seed_run.metrics.mean_speed.min < seed_run.metrics.mean_speed.max);

    let histogram = &seed_run.cluster_size_histogram;
    assert_eq!(histogram.bin_min, [1, 2, 4, 8, 16, 32, 64, 128]);
    let expected: Vec<f64> = bins.iter().map(|total| total / 3.0).collect();
    assert_eq!(histogram.mean_count, expected);
    // Every particle is in exactly one component at every sample.
    let particles: f64 = histogram
        .mean_count
        .iter()
        .zip(&histogram.bin_min)
        .map(|(count, min)| count * *min as f64)
        .sum();
    assert!(particles <= 150.0 && particles > 150.0 / 2.0);
}

#[test]
fn one_sample_and_one_seed_give_deviations_of_exactly_zero() {
    let rules = lively_rules();
    let settings = RunSettings {
        world: (400.0, 300.0),
        particles: 150,
        steps: 40,
        burn_in: 40,
        sample_every: 7,
        seeds: vec![6],
        jobs: 1,
        ..RunSettings::defaults_for(&rules)
    };
    let report = run(&rules, &settings).unwrap();
    assert_eq!(report.settings.samples, 1);
    let seed_run = &report.runs[0];
    let across = spreads_of(&report.summary);
    for (index, series) in series_of(&seed_run.metrics).iter().enumerate() {
        assert_eq!(series.std, 0.0, "metric {index}");
        assert_eq!(series.mean, series.last);
        assert_eq!(series.min, series.last);
        assert_eq!(series.max, series.last);
        assert_eq!(across[index].std, 0.0, "metric {index}");
        assert_eq!(across[index].mean, series.mean);
        assert_eq!(across[index].min, series.mean);
        assert_eq!(across[index].max, series.mean);
    }
    assert!(seed_run.metrics.mean_speed.last > 0.0);
    assert_eq!(
        report.summary.cluster_size_histogram,
        seed_run.cluster_size_histogram
    );
}

#[test]
fn the_summary_is_the_statistics_of_the_per_seed_means() {
    let rules = lively_rules();
    let settings = small(&rules);
    let report = run(&rules, &settings).unwrap();
    assert_eq!(report.runs.len(), 3);

    let per_seed: Vec<[Series; 6]> = report.runs.iter().map(|r| series_of(&r.metrics)).collect();
    for (index, spread) in spreads_of(&report.summary).iter().enumerate() {
        let means: Vec<f64> = per_seed.iter().map(|series| series[index].mean).collect();
        assert_eq!(spread.mean, mean(&means), "metric {index}");
        assert_eq!(
            spread.min,
            means.iter().copied().fold(f64::INFINITY, f64::min)
        );
        assert_eq!(
            spread.max,
            means.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        );
        assert!(
            close(spread.std, population_std(&means)),
            "metric {index}: {} against {}",
            spread.std,
            population_std(&means)
        );
    }
    assert!(report.summary.mean_speed.std > 0.0);

    let bins = report.summary.cluster_size_histogram.mean_count.len();
    assert_eq!(bins, 8);
    for bin in 0..bins {
        let counts: Vec<f64> = report
            .runs
            .iter()
            .map(|r| r.cluster_size_histogram.mean_count[bin])
            .collect();
        assert_eq!(
            report.summary.cluster_size_histogram.mean_count[bin],
            mean(&counts)
        );
    }
}

#[test]
fn two_seeds_give_half_their_difference_as_the_deviation() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    settings.seeds = vec![1, 2];
    let report = run(&rules, &settings).unwrap();
    let (a, b) = (
        report.runs[0].metrics.mean_speed.mean,
        report.runs[1].metrics.mean_speed.mean,
    );
    assert_ne!(a, b);
    // Population deviation of two values is |a - b| / 2; the sample deviation would be
    // larger by a factor of sqrt(2).
    assert!(close(report.summary.mean_speed.std, (a - b).abs() / 2.0));
}

#[test]
fn the_report_echoes_the_settings_and_the_colour_count() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    settings.metrics = MetricsConfig {
        link_radius: 12.5,
        min_cluster_size: 4,
    };
    let report = run(&rules, &settings).unwrap();
    assert_eq!(report.colours, 6);
    assert_eq!(
        report.settings,
        ReportSettings {
            world: [400.0, 300.0],
            particles: 150,
            dt: 1.0 / 60.0,
            steps: 60,
            burn_in: 20,
            sample_every: 20,
            samples: 3,
            link_radius: 12.5,
            min_cluster_size: 4,
            seeds: vec![1, 2, 3],
        }
    );
}

#[test]
fn the_cluster_definition_is_passed_to_the_metrics() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    settings.metrics.link_radius = 0.0;
    let nothing_links = run(&rules, &settings).unwrap();
    assert_eq!(nothing_links.summary.clustered_fraction.max, 0.0);
    // Every component is a single particle: 150 in the first bin.
    assert_eq!(
        nothing_links.summary.cluster_size_histogram.mean_count,
        [150.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    );

    settings.metrics = MetricsConfig {
        link_radius: 1000.0,
        min_cluster_size: 150,
    };
    let everything_links = run(&rules, &settings).unwrap();
    assert_eq!(everything_links.summary.clustered_fraction.min, 1.0);
    assert_eq!(everything_links.summary.cluster_count.mean, 1.0);
    assert_eq!(everything_links.summary.mean_cluster_size.mean, 150.0);
}

#[test]
fn no_steps_measures_the_spawn_and_no_particles_measures_zeros() {
    let rules = lively_rules();
    let spawn = run(
        &rules,
        &RunSettings {
            steps: 0,
            burn_in: 0,
            ..small(&rules)
        },
    )
    .unwrap();
    assert_eq!(spawn.settings.samples, 1);
    // Particles spawn at rest.
    assert_eq!(spawn.summary.mean_speed.max, 0.0);
    assert_eq!(spawn.summary.mean_kinetic_energy.max, 0.0);
    assert!(spawn.summary.largest_cluster_fraction.min > 0.0);

    let empty = run(
        &rules,
        &RunSettings {
            particles: 0,
            ..small(&rules)
        },
    )
    .unwrap();
    for spread in spreads_of(&empty.summary) {
        assert_eq!(
            spread,
            Spread {
                mean: 0.0,
                std: 0.0,
                min: 0.0,
                max: 0.0
            }
        );
    }
    assert!(empty.summary.cluster_size_histogram.bin_min.is_empty());
    assert!(empty.summary.cluster_size_histogram.mean_count.is_empty());
    assert!(empty.runs[0].cluster_size_histogram.bin_min.is_empty());
    assert!(!empty.to_json("empty", false).contains("null"));
}

#[test]
fn each_bad_setting_is_named() {
    let rules = lively_rules();
    let good = small(&rules);
    assert_eq!(good.validate(), Ok(()));
    let with = |change: fn(&mut RunSettings)| {
        let mut settings = small(&rules);
        change(&mut settings);
        invalid_setting(&settings)
    };

    type Change = fn(&mut RunSettings);
    let cases: [(Change, Setting, &str); 21] = [
        (|s| s.world = (0.0, 300.0), Setting::World, "width is 0.0"),
        (
            |s| s.world = (400.0, -1.0),
            Setting::World,
            "height is -1.0",
        ),
        (
            |s| s.world = (f32::NAN, 300.0),
            Setting::World,
            "width is NaN",
        ),
        (
            |s| s.world = (400.0, f32::INFINITY),
            Setting::World,
            "height is inf",
        ),
        (
            |s| s.world = (1e-45, 300.0),
            Setting::World,
            "width is 1e-45",
        ),
        (
            |s| s.particles = MAX_PARTICLES + 1,
            Setting::Particles,
            "1000001",
        ),
        (
            |s| s.particles = usize::MAX,
            Setting::Particles,
            "at most 1000000",
        ),
        (|s| s.dt = 0.0, Setting::Dt, "timestep is 0.0"),
        (|s| s.dt = f32::NAN, Setting::Dt, "timestep is NaN"),
        (|s| s.dt = 1e-45, Setting::Dt, "timestep is 1e-45"),
        (
            |s| s.steps = MAX_STEPS + 1,
            Setting::Steps,
            "steps is 10000001; at most 10000000",
        ),
        (
            // Too many steps is reported before a burn-in above them.
            |s| {
                s.steps = u64::MAX;
                s.burn_in = u64::MAX;
            },
            Setting::Steps,
            "steps is 18446744073709551615",
        ),
        (
            |s| s.burn_in = 61,
            Setting::BurnIn,
            "burn_in is 61 but steps is 60",
        ),
        (
            |s| s.sample_every = 0,
            Setting::SampleEvery,
            "sample_every is 0",
        ),
        (
            |s| {
                s.steps = 10_000;
                s.burn_in = 0;
                s.sample_every = 1;
            },
            Setting::SampleEvery,
            "10001 samples",
        ),
        (|s| s.seeds.clear(), Setting::Seeds, "empty"),
        (
            |s| s.seeds = (0..=MAX_SEEDS as u64).collect(),
            Setting::Seeds,
            "1001 seeds",
        ),
        (
            |s| s.seeds = vec![4, 8, 4],
            Setting::Seeds,
            "seed 4 is listed more than once",
        ),
        (
            |s| s.metrics.link_radius = f32::NAN,
            Setting::LinkRadius,
            "link_radius is NaN",
        ),
        (
            |s| s.metrics.link_radius = -1.0,
            Setting::LinkRadius,
            "link_radius is -1.0",
        ),
        (|s| s.jobs = 0, Setting::Jobs, "jobs is 0"),
    ];
    for (index, (change, setting, needle)) in cases.into_iter().enumerate() {
        let (found, message) = with(change);
        assert_eq!(found, setting, "case {index}: {message}");
        assert!(message.contains(needle), "case {index}: {message}");
    }

    let (setting, message) = with(|s| s.metrics.link_radius = f32::INFINITY);
    assert_eq!(setting, Setting::LinkRadius);
    assert!(message.contains("inf"), "{message}");
}

#[test]
fn the_limits_themselves_are_accepted() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    settings.particles = MAX_PARTICLES;
    settings.seeds = (1..=MAX_SEEDS as u64).collect();
    settings.steps = MAX_SAMPLES - 1;
    settings.burn_in = 0;
    settings.sample_every = 1;
    settings.metrics.link_radius = 0.0;
    settings.metrics.min_cluster_size = usize::MAX;
    settings.jobs = usize::MAX;
    assert_eq!(settings.validate(), Ok(()));
    assert_eq!(settings.sample_steps().len() as u64, MAX_SAMPLES);

    // The step cap itself passes validation. It is not run: that would take hours.
    let mut settings = small(&rules);
    settings.steps = MAX_STEPS;
    settings.sample_every = MAX_STEPS;
    assert_eq!(settings.validate(), Ok(()));
    assert_eq!(settings.sample_steps(), [MAX_STEPS]);
    settings.burn_in = MAX_STEPS;
    assert_eq!(settings.validate(), Ok(()));
    settings.steps = MAX_STEPS + 1;
    let (setting, message) = invalid_setting(&settings);
    assert_eq!(setting, Setting::Steps);
    assert!(message.contains("steps is 10000001"), "{message}");
}

#[test]
fn run_rejects_bad_settings_before_simulating() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    // Were this run, ten million steps would take hours; the error must come first.
    settings.steps = MAX_STEPS;
    settings.burn_in = settings.steps + 1;
    let error = run(&rules, &settings).unwrap_err();
    assert!(matches!(
        error,
        RunError::InvalidSetting {
            setting: Setting::BurnIn,
            ..
        }
    ));
    assert!(error.to_string().contains("burn_in"));
}

#[test]
fn extreme_legal_parameters_give_finite_numbers() {
    let params = Params {
        r_repel: 0.0,
        r_peak: 0.0,
        r_attract: 75.0,
        force_strength: f32::MAX,
        friction: 0.0,
        max_speed: f32::MAX,
    };
    let rules = RuleSet::new(2, vec![1.0, -1.0, 1.0, -1.0], params).unwrap();
    let mut settings = small(&rules);
    settings.metrics.link_radius = 18.75;
    let report = run(&rules, &settings).unwrap();
    for spread in spreads_of(&report.summary) {
        for value in [spread.mean, spread.std, spread.min, spread.max] {
            assert!(value.is_finite(), "{spread:?}");
        }
    }
    assert!(
        report.summary.mean_speed.max > 1e30,
        "the run must be extreme"
    );
    assert!(!report.to_json("extreme", false).contains("null"));
}

/// A hand-built report, so the expected text can be written out in full.
fn hand_built_report() -> Report {
    let spread = |mean: f64| Spread {
        mean,
        std: 0.5,
        min: mean - 1.5,
        max: mean + 1.5,
    };
    let series = |mean: f64| Series {
        mean,
        std: 0.25,
        min: mean - 1.0,
        max: mean + 1.0,
        last: mean + 0.5,
    };
    Report {
        colours: 3,
        settings: ReportSettings {
            world: [876.0, 493.0],
            particles: 300,
            dt: 1.0 / 60.0,
            steps: 500,
            burn_in: 300,
            sample_every: 100,
            samples: 3,
            link_radius: 18.75,
            min_cluster_size: 10,
            seeds: vec![7],
        },
        summary: Summary {
            mean_speed: spread(40.0),
            mean_kinetic_energy: spread(1010.0),
            cluster_count: spread(6.5),
            largest_cluster_fraction: spread(2.0),
            clustered_fraction: spread(3.0),
            mean_cluster_size: spread(27.5),
            cluster_size_histogram: Histogram {
                bin_min: vec![1, 2, 4],
                mean_count: vec![70.0, 12.5, 0.1],
            },
            population: None,
        },
        runs: vec![SeedRun {
            seed: 7,
            metrics: SeedMetrics {
                mean_speed: series(41.5),
                mean_kinetic_energy: series(1070.0),
                cluster_count: series(7.0),
                largest_cluster_fraction: series(2.0),
                clustered_fraction: series(3.0),
                mean_cluster_size: series(27.25),
            },
            cluster_size_histogram: Histogram {
                bin_min: vec![1, 2, 4],
                mean_count: vec![66.0, 12.0, 1e-7],
            },
            population: None,
            adaptation: None,
            groups: None,
        }],
    }
}

#[test]
fn the_json_has_the_documented_keys_in_the_documented_order() {
    let expected = concat!(
        r#"{"schema":1,"#,
        r#""rules":{"name":"sample","colours":3},"#,
        r#""settings":{"world":[876.0,493.0],"particles":300,"dt":0.016666668,"steps":500,"#,
        r#""burn_in":300,"sample_every":100,"samples":3,"link_radius":18.75,"#,
        r#""min_cluster_size":10,"seeds":[7]},"#,
        r#""summary":{"#,
        r#""mean_speed":{"mean":40.0,"std":0.5,"min":38.5,"max":41.5},"#,
        r#""mean_kinetic_energy":{"mean":1010.0,"std":0.5,"min":1008.5,"max":1011.5},"#,
        r#""cluster_count":{"mean":6.5,"std":0.5,"min":5.0,"max":8.0},"#,
        r#""largest_cluster_fraction":{"mean":2.0,"std":0.5,"min":0.5,"max":3.5},"#,
        r#""clustered_fraction":{"mean":3.0,"std":0.5,"min":1.5,"max":4.5},"#,
        r#""mean_cluster_size":{"mean":27.5,"std":0.5,"min":26.0,"max":29.0},"#,
        r#""cluster_size_histogram":{"bin_min":[1,2,4],"mean_count":[70.0,12.5,0.1]}},"#,
        r#""runs":[{"seed":7,"metrics":{"#,
        r#""mean_speed":{"mean":41.5,"std":0.25,"min":40.5,"max":42.5,"last":42.0},"#,
        r#""mean_kinetic_energy":{"mean":1070.0,"std":0.25,"min":1069.0,"max":1071.0,"last":1070.5},"#,
        r#""cluster_count":{"mean":7.0,"std":0.25,"min":6.0,"max":8.0,"last":7.5},"#,
        r#""largest_cluster_fraction":{"mean":2.0,"std":0.25,"min":1.0,"max":3.0,"last":2.5},"#,
        r#""clustered_fraction":{"mean":3.0,"std":0.25,"min":2.0,"max":4.0,"last":3.5},"#,
        r#""mean_cluster_size":{"mean":27.25,"std":0.25,"min":26.25,"max":28.25,"last":27.75}},"#,
        r#""cluster_size_histogram":{"bin_min":[1,2,4],"mean_count":[66.0,12.0,1e-7]}}]}"#,
    );
    assert_eq!(hand_built_report().to_json("sample", false), expected);
}

#[test]
fn pretty_json_is_the_same_document_indented() {
    let report = hand_built_report();
    let compact = report.to_json("sample", false);
    let pretty = report.to_json("sample", true);
    assert!(!compact.contains('\n'));
    assert!(pretty.starts_with("{\n  \"schema\": 1,\n  \"rules\": {\n    \"name\": \"sample\","));
    assert!(!pretty.ends_with('\n'));
    // Outside strings the two differ only in white space, and this report has no white
    // space inside a string.
    let squeezed: String = pretty.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(squeezed, compact);
}

#[test]
fn the_rule_name_is_escaped_in_the_json() {
    let json = hand_built_report().to_json("a \"quoted\" name\nwith a break \\ and é", false);
    assert!(json.contains(r#""name":"a \"quoted\" name\nwith a break \\ and é""#));
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        parsed["rules"]["name"],
        "a \"quoted\" name\nwith a break \\ and é"
    );
}

#[test]
fn seeds_at_the_ends_of_the_range_are_written_as_integers() {
    let rules = lively_rules();
    let mut settings = small(&rules);
    settings.steps = 2;
    settings.burn_in = 2;
    settings.seeds = vec![0, u64::MAX];
    let json = run(&rules, &settings).unwrap().to_json("x", false);
    assert!(json.contains(r#""seeds":[0,18446744073709551615]"#));
    assert!(json.contains(r#""seed":18446744073709551615,"#));
}
