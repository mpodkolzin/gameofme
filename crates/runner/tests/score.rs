//! Scoring a controller over several starts (milestone 8, design section 6.2): the library
//! function on a small setting, and the document and errors of `--score-starts`. How the
//! figures are judged is unit tested on hand-made ones in the module.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gameofme_runner::adaptation::{AdaptationFigures, ScoreReport, score};
use gameofme_runner::{RunError, RunSettings, Setting, run};
use gameofme_sim::{Adaptation, RuleSet};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");

/// The controller of the closed-loop test in `adaptation.rs`.
const HOLD: Adaptation = Adaptation {
    low: 0.3,
    high: 0.7,
    every: 20,
    integral_gain: 0.06,
    proportional_gain: 0.1,
    bias_limit: 2.0,
};

const IDLE: Adaptation = Adaptation {
    integral_gain: 0.0,
    proportional_gain: 0.0,
    ..HOLD
};

fn repo_file(relative: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
        .to_str()
        .expect("the repository path is UTF-8")
        .to_owned()
}

fn rules(name: &str) -> RuleSet {
    gameofme_rules::load(Path::new(&repo_file(&format!("rules/{name}.toml"))))
        .expect("the library entry loads")
        .rules
}

fn start(name: &str) -> (String, RuleSet) {
    (name.to_owned(), rules(name))
}

/// 300 particles at the standard density, as in the closed-loop test.
fn settings(steps: u64, burn_in: u64, seeds: &[u64]) -> RunSettings {
    RunSettings {
        world: (876.0, 493.0),
        particles: 300,
        steps,
        burn_in,
        seeds: seeds.to_vec(),
        ..RunSettings::defaults_for(&rules("drifters"))
    }
}

fn figures(rules: &RuleSet, adaptation: Adaptation, at: &RunSettings) -> Vec<AdaptationFigures> {
    let rules = rules.with_adaptation(Some(adaptation)).unwrap();
    let report = run(&rules, at).unwrap();
    report
        .runs
        .into_iter()
        .map(|run| run.adaptation.unwrap())
        .collect()
}

#[test]
fn a_controller_that_holds_drifters_passes_and_the_same_without_gains_does_not() {
    let at = settings(2000, 1000, &[1, 2]);
    let starts = [start("drifters")];
    let good = score(&HOLD, &starts, &at).unwrap();
    assert!(good.passed, "{good:?}");
    let idle = score(&IDLE, &starts, &at).unwrap();
    assert!(!idle.passed, "{idle:?}");
    assert!(good.score > idle.score, "{good:?} {idle:?}");
    // The control of any controller is that controller without gains.
    assert_eq!(
        good.starts[0].max_control_held,
        idle.starts[0].max_control_held
    );
}

#[test]
fn the_figures_are_those_of_run_with_the_controller_and_with_gains_at_zero() {
    let at = settings(2000, 1000, &[1, 2]);
    // A start with an adaptation of its own, which must not matter.
    let own = Adaptation {
        low: 0.0,
        high: 1.0,
        every: 7,
        ..HOLD
    };
    let adapting = rules("drifters").with_adaptation(Some(own)).unwrap();
    let starts = [
        start("drifters"),
        ("own".to_owned(), adapting),
        start("chasers"),
    ];
    // A limit low enough to be reached, so that `saturated` is not 0; and a band the
    // control holds too, so that its `held` is not 0.
    let limited = Adaptation {
        bias_limit: 0.1,
        ..HOLD
    };
    let wide = Adaptation { low: 0.0, ..HOLD };
    for controller in [limited, wide] {
        let report = score(&controller, &starts, &at).unwrap();
        assert_eq!(report.controller, controller);
        assert_eq!(report.starts.len(), 3);
        let idle = Adaptation {
            integral_gain: 0.0,
            proportional_gain: 0.0,
            ..controller
        };

        let mut in_band = Vec::new();
        for ((name, rules), found) in starts.iter().zip(&report.starts) {
            let controlled = figures(rules, controller, &at);
            let control = figures(rules, idle, &at);
            assert_eq!(&found.name, name);
            assert_eq!(found.min_held, controlled[0].held.min(controlled[1].held));
            assert_eq!(found.max_control_held, control[0].held.max(control[1].held));
            assert_eq!(
                found.max_saturated,
                controlled[0].saturated.max(controlled[1].saturated)
            );
            let reached = controlled[0].reached_at.zip(controlled[1].reached_at);
            assert_eq!(found.latest_reached_at, reached.map(|(a, b)| a.max(b)));
            in_band.extend(controlled.iter().map(|run| run.in_band));
        }
        assert_eq!(report.score, in_band.iter().sum::<f64>() / 6.0);
        // The start's own controller was replaced, so it scores as the plain rule set does.
        let mut own = report.starts[1].clone();
        own.name = report.starts[0].name.clone();
        assert_eq!(own, report.starts[0]);

        // The comparisons above were not between zeros and nulls.
        let drifters = &report.starts[0];
        assert!(drifters.min_held > 0.0, "{drifters:?}");
        assert!(drifters.mean_in_band > 0.0, "{drifters:?}");
        assert!(drifters.latest_reached_at.is_some(), "{drifters:?}");
        if controller == limited {
            assert!(drifters.max_saturated > 0.0, "{drifters:?}");
        } else {
            assert!(drifters.max_control_held > 0.0, "{drifters:?}");
        }
    }
}

#[test]
fn a_band_the_control_holds_by_itself_does_not_pass() {
    // `drifters` stays below 0.7 without a controller, so with the lower end at 0 it is
    // always in the band. The controller does well too, and must fail for the control alone.
    let easy = Adaptation { low: 0.0, ..HOLD };
    let at = settings(2000, 1000, &[1, 2]);
    let report = score(&easy, &[start("drifters")], &at).unwrap();
    let found = &report.starts[0];
    assert_eq!(found.max_control_held, 1.0);
    assert!(found.min_held >= 0.8, "{found:?}");
    assert!(
        found.latest_reached_at.is_some_and(|step| step <= 1000),
        "{found:?}"
    );
    assert!(!report.passed);
}

#[test]
fn neither_the_threads_nor_the_settings_without_effect_change_the_report() {
    let at = settings(2000, 1000, &[3, 1, 2]);
    let starts = [start("drifters"), start("chasers")];
    let of = |settings: &RunSettings| -> ScoreReport { score(&HOLD, &starts, settings).unwrap() };
    let report = of(&RunSettings {
        jobs: 1,
        ..at.clone()
    });
    assert_eq!(report.settings.seeds, [3, 1, 2]);
    assert!(report.starts[0].min_held > 0.0, "{report:?}");
    assert!(report.starts[0].latest_reached_at.is_some(), "{report:?}");
    let mut other = RunSettings {
        jobs: 3,
        sample_every: 0,
        population_every: Some(0),
        adaptation_trace: true,
        group_metrics: true,
        ..at
    };
    other.metrics.link_radius = f32::NAN;
    assert_eq!(of(&other), report);
}

fn refused(result: Result<ScoreReport, RunError>) -> (Setting, String) {
    match result {
        Err(RunError::InvalidSetting { setting, message }) => (setting, message),
        other => panic!("{other:?}"),
    }
}

#[test]
fn bad_arguments_are_refused() {
    let at = settings(400, 100, &[1]);
    assert_eq!(refused(score(&HOLD, &[], &at)).0, Setting::ScoreStarts);
    let starts = [start("drifters")];
    let bad = Adaptation { every: 0, ..HOLD };
    assert_eq!(refused(score(&bad, &starts, &at)).0, Setting::Controller);
    let late = settings(100, 101, &[1]);
    assert_eq!(refused(score(&HOLD, &starts, &late)).0, Setting::BurnIn);
    let twins = [
        start("drifters"),
        start("frost"),
        ("drifters".to_owned(), rules("chasers")),
    ];
    let (setting, message) = refused(score(&HOLD, &twins, &at));
    assert_eq!(setting, Setting::ScoreStarts);
    assert!(message.contains("'drifters'"), "{message}");
}

#[test]
fn fewer_than_ten_readings_from_the_burn_in_on_are_refused() {
    // Readings are at 20, 40 and so on. (steps, burn_in, readings from the burn-in on).
    for (steps, burn_in, readings) in [
        (300, 120, 10),
        (300, 121, 9),
        (1000, 1000, 1),
        (200, 0, 10),
        // The spawn is not a reading.
        (199, 0, 9),
        (0, 0, 0),
    ] {
        let at = RunSettings {
            particles: 10,
            ..settings(steps, burn_in, &[1])
        };
        let result = score(&HOLD, &[start("drifters")], &at);
        if readings >= 10 {
            assert!(result.is_ok(), "{steps} {burn_in}: {result:?}");
            continue;
        }
        let (setting, message) = refused(result);
        assert_eq!(setting, Setting::BurnIn);
        assert_eq!(
            message,
            format!(
                "steps {steps}, burn_in {burn_in} and the controller's every 20 give too few \
                 readings from the burn-in on ({readings}); at least 10 are needed, so lower \
                 burn_in or raise steps"
            )
        );
    }
}

// The binary.

/// The settings of the closed-loop test, with two seeds.
const SMALL: [&str; 10] = [
    "--particles",
    "300",
    "--world",
    "876x493",
    "--steps",
    "2000",
    "--burn-in",
    "1000",
    "--seeds",
    "1-2",
];

fn controller() -> String {
    repo_file("controllers/hold-half.toml")
}

/// Writes a controller file of this name for one test, so that no test depends on the gains
/// in `controllers/`, which are tuned.
fn controller_file(name: &str, adaptation: Adaptation) -> String {
    let mut file = gameofme_rules::load(Path::new(&controller())).unwrap();
    file.name = name.to_owned();
    file.rules = file.rules.with_adaptation(Some(adaptation)).unwrap();
    temp_file(name, &gameofme_rules::to_toml(&file))
}

fn temp_file(name: &str, text: &str) -> String {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("score_{name}.toml"));
    std::fs::write(&path, text).unwrap();
    path.to_str().expect("the path is UTF-8").to_owned()
}

fn run_bin(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("the binary starts")
}

/// Asserts exit code `code`, nothing on stdout and exactly this line on stderr.
fn failure(args: &[&str], code: i32, message: &str) {
    let output = run_bin(args);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert_eq!(output.stdout, b"", "{args:?}");
    assert_eq!(stderr, format!("error: {message}\n"), "{args:?}");
}

#[test]
fn the_controller_file_loads_with_its_target() {
    let path = PathBuf::from(controller());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\nformat = 4\n"));
    let file = gameofme_rules::load(&path).unwrap();
    assert_eq!(file.name, "hold-half");
    let adaptation = file.rules.adaptation().expect("it has a controller");
    // The gains are what tuning changes, so only the target is pinned.
    assert_eq!((adaptation.low, adaptation.high), (0.4, 0.6));
}

#[test]
fn the_command_prints_the_documented_document_and_the_same_bytes_every_time() {
    let file = controller_file("document", HOLD);
    let drifters = repo_file("rules/drifters.toml");
    let starts = format!("{drifters},{}", repo_file("rules/frost.toml"));
    let call = |extra: &[&str]| {
        let line = [&[&file, "--score-starts", &starts][..], &SMALL, extra].concat();
        let output = run_bin(&line);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(output.stderr, b"");
        String::from_utf8(output.stdout).unwrap()
    };
    let text = call(&[]);
    assert_eq!(text, call(&[]));
    assert_eq!(text, call(&["--jobs", "1"]));
    assert!(text.ends_with("}\n") && text.lines().count() == 1);
    assert!(
        text.starts_with(
            r#"{"schema":1,"kind":"adaptation-score","controller":{"name":"document","#
        )
    );

    let document: Value = serde_json::from_str(&text).unwrap();
    let pretty: Value = serde_json::from_str(&call(&["--pretty"])).unwrap();
    assert_eq!(document, pretty);

    // The same numbers as the library, under the documented keys and no others.
    let at = settings(2000, 1000, &[1, 2]);
    let report = score(&HOLD, &[start("drifters"), start("frost")], &at).unwrap();
    assert_eq!(text, format!("{}\n", report.to_json("document", false)));
    // The bytes compared above hold more than zeros and nulls.
    let drifters = &document["starts"][0];
    assert!(drifters["min_held"].as_f64().unwrap() > 0.0, "{text}");
    assert!(drifters["latest_reached_at"].is_u64(), "{text}");
    assert!(document["score"].as_f64().unwrap() > 0.0, "{text}");
    let keys = |value: &Value| -> Vec<String> {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort_unstable();
        keys
    };
    assert_eq!(
        keys(&document),
        [
            "controller",
            "kind",
            "passed",
            "schema",
            "score",
            "settings",
            "starts"
        ]
    );
    assert_eq!(
        keys(&document["controller"]),
        [
            "bias_limit",
            "clustered_fraction",
            "every",
            "integral_gain",
            "name",
            "proportional_gain"
        ]
    );
    assert_eq!(
        document["controller"]["clustered_fraction"],
        json!([0.3, 0.7])
    );
    assert_eq!(
        keys(&document["settings"]),
        ["burn_in", "dt", "particles", "seeds", "steps", "world"]
    );
    assert_eq!(document["settings"]["seeds"], json!([1, 2]));
    assert_eq!(document["starts"].as_array().unwrap().len(), 2);
    for (found, name) in document["starts"]
        .as_array()
        .unwrap()
        .iter()
        .zip(["drifters", "frost"])
    {
        assert_eq!(found["name"], name);
        assert_eq!(
            keys(found),
            [
                "latest_reached_at",
                "max_control_held",
                "max_saturated",
                "mean_in_band",
                "min_held",
                "name"
            ]
        );
    }
}

#[test]
fn a_seed_that_never_reaches_the_band_is_a_null_in_the_document() {
    // Without gains nothing moves `frost`, which has no clusters.
    let output = run_bin(&[
        &controller_file("never", IDLE),
        "--score-starts",
        &repo_file("rules/frost.toml"),
        "--particles=50",
        "--steps=400",
        "--burn-in=200",
        "--seeds=1",
    ]);
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    let found = document["starts"][0].as_object().unwrap();
    assert_eq!(found.get("latest_reached_at"), Some(&Value::Null));
    assert_eq!(document["passed"], false);
}

#[test]
fn a_bad_list_or_combination_exits_2_before_any_file_is_opened() {
    let missing = "no/such/controller.toml";
    for (list, message) in [
        (
            "",
            "--score-starts: '' has an empty entry; write rule files separated by commas",
        ),
        (
            "a.toml,,b.toml",
            "--score-starts: 'a.toml,,b.toml' has an empty entry; write rule files separated by \
             commas",
        ),
        (
            "a.toml,",
            "--score-starts: 'a.toml,' has an empty entry; write rule files separated by commas",
        ),
        (
            "a.toml,b.toml,a.toml",
            "--score-starts: 'a.toml' is listed more than once",
        ),
    ] {
        failure(&[missing, "--score-starts", list], 2, message);
    }
    failure(
        &[missing, "--score-starts"],
        2,
        "--score-starts needs a value",
    );
    for flag in [
        "--sample-every=5",
        "--link-radius=5",
        "--min-cluster=5",
        "--population-every=5",
        "--adaptation-trace",
    ] {
        let name = flag.split('=').next().unwrap();
        failure(
            &[missing, flag, "--score-starts", "a.toml"],
            2,
            &format!("{name} has no effect on a score; leave it out with --score-starts"),
        );
    }
    failure(
        &[missing, "--score-starts=a.toml", "--steps=5", "--burn-in=6"],
        2,
        "--burn-in: burn_in is 6 but steps is 5; burn_in must not be above steps",
    );
}

#[test]
fn a_long_score_is_not_refused_for_samples_it_does_not_report() {
    // The default interval would give 20,001 samples, above the cap. The error is the next
    // one, the missing file.
    let line = [
        "no-such.toml",
        "--score-starts=a.toml",
        "--steps=2000000",
        "--burn-in=0",
    ];
    let output = run_bin(&line);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

#[test]
fn a_bad_file_exits_1_and_is_named() {
    let frost = repo_file("rules/frost.toml");
    failure(
        &[&frost, "--score-starts", &frost],
        1,
        &format!("{frost}: there is no [adaptation] table; --score-starts needs one to score"),
    );

    // A good start before the bad one, so the message must name the right file.
    let missing = repo_file("rules/no-such-start.toml");
    let invalid = repo_file("crates/rules/tests/fixtures/bad_weight.toml");
    for (path, needle) in [(&missing, "No such file"), (&invalid, "1.5")] {
        let output = run_bin(&[&controller(), "--score-starts", &format!("{frost},{path}")]);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert_eq!(output.stdout, b"");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(stderr.starts_with("error: "), "{stderr}");
        assert!(stderr.contains(path.as_str()), "{stderr}");
        assert!(stderr.contains(needle), "{stderr}");
        assert!(!stderr.contains("frost"), "{stderr}");
    }
}

#[test]
fn a_run_too_short_to_judge_exits_2() {
    // Without --burn-in, 1,000 steps leave the reading at step 1,000 alone.
    failure(
        &[
            &controller_file("short", HOLD),
            "--score-starts",
            &repo_file("rules/drifters.toml"),
            "--steps=1000",
        ],
        2,
        "--burn-in: steps 1000, burn_in 1000 and the controller's every 20 give too few readings \
         from the burn-in on (1); at least 10 are needed, so lower burn_in or raise steps",
    );
}

#[test]
fn one_start_under_two_spellings_or_two_of_one_name_exit_2() {
    let frost = repo_file("rules/frost.toml");
    let respelled = repo_file("rules/../rules/./frost.toml");
    let file = controller();
    failure(
        &[&file, "--score-starts", &format!("{frost},{respelled}")],
        2,
        &format!("--score-starts: '{frost}' and '{respelled}' are the same file"),
    );

    // Another file, with the name of the first inside.
    let copy = temp_file("copy", &std::fs::read_to_string(&frost).unwrap());
    failure(
        &[&file, "--score-starts", &format!("{frost},{copy}")],
        2,
        "--score-starts: two starts are named 'frost'; the names must differ, because the report \
         identifies the starts by them",
    );
}
