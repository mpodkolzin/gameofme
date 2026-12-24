//! The `adaptation` object of a run (milestone 8, design section 6.1): when it is present,
//! that it has one entry per reading, the trace and its cap, and the closed-loop test of
//! section 8. The figures themselves are unit tested on hand-made series in the module.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gameofme_runner::adaptation::{AdaptationFigures, Trace};
use gameofme_runner::{MAX_ADAPTATION_READINGS, Report, RunError, RunSettings, Setting, run};
use gameofme_sim::{Adaptation, MetricsConfig, RuleSet, Simulation, World};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");

/// The key as it appears in compact JSON.
const KEY: &str = "\"adaptation\":";

/// The controller of the closed-loop test.
const HOLD: Adaptation = Adaptation {
    low: 0.3,
    high: 0.7,
    every: 20,
    integral_gain: 0.06,
    proportional_gain: 0.1,
    bias_limit: 2.0,
};

fn repo_file(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn drifters() -> RuleSet {
    gameofme_rules::load(&repo_file("rules/drifters.toml"))
        .expect("the library entry loads")
        .rules
}

fn with(adaptation: Adaptation) -> RuleSet {
    drifters()
        .with_adaptation(Some(adaptation))
        .expect("the controller is valid")
}

/// 100 particles at the standard density for 100 steps, burn-in 50, two seeds.
fn small() -> RunSettings {
    RunSettings {
        world: (506.0, 285.0),
        particles: 100,
        steps: 100,
        burn_in: 50,
        sample_every: 25,
        seeds: vec![1, 2],
        jobs: 2,
        ..RunSettings::defaults_for(&drifters())
    }
}

fn traced(settings: RunSettings) -> RunSettings {
    RunSettings {
        adaptation_trace: true,
        ..settings
    }
}

fn all_figures(report: &Report) -> Vec<&AdaptationFigures> {
    report
        .runs
        .iter()
        .map(|run| run.adaptation.as_ref().expect("the rule set adapts"))
        .collect()
}

#[test]
fn a_rule_set_without_an_adaptation_has_no_object_and_the_trace_changes_nothing() {
    let plain = run(&drifters(), &small()).unwrap();
    assert!(plain.runs.iter().all(|run| run.adaptation.is_none()));
    let json = plain.to_json("drifters", false);
    assert!(!json.contains("adaptation"));
    let asked = run(&drifters(), &traced(small())).unwrap();
    assert_eq!(asked.to_json("drifters", false), json);
}

#[test]
fn the_object_is_the_only_addition_and_has_the_documented_keys_in_order() {
    // With both gains at 0 the controller never acts, so everything else must match the run
    // without it.
    let idle = Adaptation {
        integral_gain: 0.0,
        proportional_gain: 0.0,
        ..HOLD
    };
    let mut report = run(&with(idle), &traced(small())).unwrap();
    let json = report.to_json("drifters", false);
    assert_eq!(json.matches(KEY).count(), 2, "one per seed");
    let object = &json[json.find(KEY).unwrap()..];
    let mut from = 0;
    for key in [
        "{\"reached_at\":null,",
        ",\"held\":",
        ",\"in_band\":",
        ",\"saturated\":0.0,",
        ",\"bias_last\":0.0,",
        ",\"bias_min\":0.0,",
        ",\"bias_max\":0.0,",
        ",\"trace\":{\"reading\":[",
        "],\"bias\":[0.0,0.0,0.0,0.0,0.0]}}",
    ] {
        // Neighbouring keys share a comma, so the search starts one byte back.
        let at = object[from..]
            .find(key)
            .unwrap_or_else(|| panic!("{key} is missing or out of order in {object}"));
        from += at + key.len() - 1;
    }
    let document: Value = serde_json::from_str(&json).unwrap();
    let object = document["runs"][0]["adaptation"].as_object().unwrap();
    assert_eq!(object.len(), 8);

    for run in &mut report.runs {
        run.adaptation = None;
    }
    assert_eq!(report, run(&drifters(), &small()).unwrap());
}

#[test]
fn the_trace_is_present_only_when_asked_for_and_changes_no_figure() {
    let rules = with(HOLD);
    let plain = run(&rules, &small()).unwrap();
    let mut asked = run(&rules, &traced(small())).unwrap();
    for (without, with) in all_figures(&plain).into_iter().zip(all_figures(&asked)) {
        assert!(without.trace.is_none() && with.trace.is_some());
    }
    assert!(!plain.to_json("x", false).contains("trace"));
    for run in &mut asked.runs {
        run.adaptation.as_mut().unwrap().trace = None;
    }
    assert_eq!(asked, plain);
}

/// The trace of `rules` stepped by hand: the core's status after each multiple of `every`.
fn trace_by_hand(rules: &RuleSet, settings: &RunSettings, seed: u64) -> Trace {
    let every = u64::from(rules.adaptation().unwrap().every);
    let world = World::new(settings.world.0, settings.world.1).unwrap();
    let mut sim =
        Simulation::from_seed(world, rules.clone(), settings.particles, settings.dt, seed).unwrap();
    let mut trace = Trace::default();
    for _ in 0..settings.steps / every {
        for _ in 0..every {
            sim.step();
        }
        let status = sim.adaptation().unwrap();
        trace.reading.push(status.reading.unwrap());
        trace.bias.push(status.bias);
    }
    trace
}

#[test]
fn there_is_one_entry_per_reading() {
    // (every, steps, readings): dividing the run, not dividing it, every step, exactly at
    // the last step, and beyond it.
    for (every, steps, readings) in [
        (20, 100, 5),
        (30, 100, 3),
        (1, 40, 40),
        (100, 100, 1),
        (101, 100, 0),
        (u32::MAX, 100, 0),
        (1, 0, 0),
    ] {
        let rules = with(Adaptation { every, ..HOLD });
        let settings = RunSettings {
            steps,
            burn_in: steps / 2,
            ..traced(small())
        };
        let report = run(&rules, &settings).unwrap();
        for (figures, &seed) in all_figures(&report).into_iter().zip(&settings.seeds) {
            let trace = figures.trace.as_ref().unwrap();
            let name = format!("every {every}, steps {steps}, seed {seed}");
            assert_eq!(trace.reading.len(), readings, "{name}");
            assert_eq!(trace, &trace_by_hand(&rules, &settings, seed), "{name}");
            assert_eq!(
                figures.bias_last,
                trace.bias.last().copied().unwrap_or(0.0),
                "{name}"
            );
        }
    }
}

#[test]
fn a_run_without_readings_reports_null_and_zeros() {
    let rules = with(Adaptation { every: 101, ..HOLD });
    let json = run(&rules, &small()).unwrap().to_json("x", false);
    let expected = concat!(
        r#""adaptation":{"reached_at":null,"held":0.0,"in_band":0.0,"saturated":0.0,"#,
        r#""bias_last":0.0,"bias_min":0.0,"bias_max":0.0}"#
    );
    assert_eq!(json.matches(expected).count(), 2, "{json}");
}

#[test]
fn held_includes_the_reading_exactly_at_the_burn_in() {
    // `drifters` starts below the band and climbs into it within 800 steps. The burn-in is
    // put at the last reading outside the band, so counting that reading or not decides
    // whether `held` is 1.
    let rules = with(HOLD);
    for seed in [1, 2] {
        let figures = |burn_in: u64| {
            let settings = RunSettings {
                world: (876.0, 493.0),
                particles: 300,
                steps: 800,
                burn_in,
                seeds: vec![seed],
                ..traced(small())
            };
            all_figures(&run(&rules, &settings).unwrap())[0].clone()
        };
        let readings = figures(0).trace.unwrap().reading;
        let last_outside = readings
            .iter()
            .rposition(|&reading| !HOLD.contains(reading))
            .expect("the run starts outside the band");
        let after = readings.len() - last_outside - 1;
        assert!(after > 0, "seed {seed} ends outside the band: {readings:?}");
        let step = (last_outside as u64 + 1) * u64::from(HOLD.every);

        let with_it = after as f64 / (after + 1) as f64;
        assert!(0.0 < with_it && with_it < 1.0);
        assert_eq!(figures(step - 1).held, with_it, "seed {seed}");
        assert_eq!(figures(step).held, with_it, "seed {seed}");
        assert_eq!(figures(step + 1).held, 1.0, "seed {seed}");
    }
}

#[test]
fn a_reading_at_a_sample_is_the_sampled_clustered_share() {
    // One reading and one sample, both at the last step, under the same cluster definition.
    let rules = with(Adaptation { every: 100, ..HOLD });
    let settings = RunSettings {
        burn_in: 100,
        metrics: MetricsConfig::for_params(rules.params()),
        ..traced(small())
    };
    for run in &run(&rules, &settings).unwrap().runs {
        let trace = run.adaptation.as_ref().unwrap().trace.as_ref().unwrap();
        assert_eq!(trace.reading, [run.metrics.clustered_fraction.last]);
    }
}

#[test]
fn a_trace_above_the_cap_is_refused_before_anything_runs() {
    let rules = with(Adaptation { every: 1, ..HOLD });
    let settings = |steps: u64| RunSettings {
        steps,
        burn_in: steps,
        particles: 0,
        seeds: vec![1],
        ..traced(small())
    };
    let above = settings(MAX_ADAPTATION_READINGS + 1);
    let error = run(&rules, &above).unwrap_err();
    let RunError::InvalidSetting { setting, message } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(*setting, Setting::AdaptationTrace);
    assert_eq!(
        message,
        "steps 100001 and the rule set's adaptation every 1 give 100001 readings; at most \
         100000 are allowed in a trace, so lower steps, raise every or leave the trace out"
    );

    // Exactly the cap is fine, and so is a longer run without the trace, or with the trace
    // for a rule set that takes no readings.
    let at_cap = run(&rules, &settings(MAX_ADAPTATION_READINGS)).unwrap();
    let trace = all_figures(&at_cap)[0].trace.as_ref().unwrap();
    assert_eq!(trace.reading.len() as u64, MAX_ADAPTATION_READINGS);
    let untraced = RunSettings {
        adaptation_trace: false,
        ..above.clone()
    };
    assert!(run(&rules, &untraced).is_ok());
    assert!(run(&drifters(), &above).is_ok());
}

/// Section 8 of the design: from about 10% clustered, the controller brings `drifters` into
/// the band by step 1,000 and holds it, and the same run without gains does not.
#[test]
fn the_controller_holds_drifters_in_the_band_and_the_control_does_not() {
    let settings = RunSettings {
        world: (876.0, 493.0),
        particles: 300,
        steps: 2000,
        burn_in: 1000,
        seeds: vec![1, 2, 3, 4],
        ..RunSettings::defaults_for(&drifters())
    };
    let control = Adaptation {
        integral_gain: 0.0,
        proportional_gain: 0.0,
        ..HOLD
    };
    let held = run(&with(HOLD), &settings).unwrap();
    let idle = run(&with(control), &settings).unwrap();
    for (report, name) in [(&held, "controller"), (&idle, "control")] {
        for run in &report.runs {
            println!("{name} seed {}: {:?}", run.seed, run.adaptation);
        }
    }
    for (run, figures) in held.runs.iter().zip(all_figures(&held)) {
        assert!(figures.held >= 0.8, "seed {}: {figures:?}", run.seed);
    }
    for (run, figures) in idle.runs.iter().zip(all_figures(&idle)) {
        assert!(
            figures.held <= 0.2,
            "control, seed {}: {figures:?}",
            run.seed
        );
    }
}

// The binary.

const SMALL: [&str; 10] = [
    "--particles",
    "100",
    "--world",
    "506x285",
    "--steps",
    "100",
    "--burn-in",
    "50",
    "--seeds",
    "1-2",
];

/// Writes `drifters` with this controller to a file named for the calling test.
fn adapting_file(name: &str, adaptation: Adaptation) -> String {
    let mut file = gameofme_rules::load(&repo_file("rules/drifters.toml")).unwrap();
    file.rules = with(adaptation);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("adaptation_{name}.toml"));
    std::fs::write(&path, gameofme_rules::to_toml(&file)).unwrap();
    path.to_str().expect("the path is UTF-8").to_owned()
}

fn run_bin(file: &str, extra: &[&str]) -> Output {
    Command::new(BIN)
        .arg(file)
        .args(extra)
        .output()
        .expect("the binary starts")
}

#[test]
fn the_flag_adds_the_trace_and_the_same_command_gives_the_same_bytes() {
    let file = adapting_file("same_bytes", HOLD);
    let call = |extra: &[&str]| {
        let output = run_bin(&file, &[&SMALL, extra].concat());
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        output.stdout
    };
    let traced = call(&["--adaptation-trace"]);
    assert_eq!(traced, call(&["--adaptation-trace"]));
    assert_eq!(traced, call(&["--adaptation-trace", "--jobs", "1"]));
    let plain = call(&[]);
    assert_eq!(plain, call(&[]));

    let traced: Value = serde_json::from_slice(&traced).unwrap();
    let plain: Value = serde_json::from_slice(&plain).unwrap();
    for run in 0..2 {
        let object = &traced["runs"][run]["adaptation"];
        for series in ["reading", "bias"] {
            assert_eq!(object["trace"][series].as_array().unwrap().len(), 5);
        }
        assert!(plain["runs"][run]["adaptation"].is_object());
        assert!(plain["runs"][run]["adaptation"].get("trace").is_none());
    }
}

#[test]
fn the_flag_changes_no_byte_for_a_file_without_an_adaptation() {
    let file = repo_file("rules/drifters.toml");
    let file = file.to_str().unwrap();
    let plain = run_bin(file, &SMALL);
    let asked = run_bin(file, &[&SMALL[..], &["--adaptation-trace"]].concat());
    assert_eq!(plain.status.code(), Some(0));
    assert_eq!(asked.status.code(), Some(0));
    assert_eq!(asked.stdout, plain.stdout);
    assert_eq!(asked.stderr, b"");
}

#[test]
fn a_trace_above_the_cap_is_one_line_and_exit_code_2() {
    let file = adapting_file("cap", Adaptation { every: 1, ..HOLD });
    let output = run_bin(&file, &["--adaptation-trace", "--steps", "100001"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, b"");
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(
        message.starts_with("error: --adaptation-trace: steps 100001 "),
        "{message}"
    );
    assert_eq!(message.lines().count(), 1, "{message}");
}
