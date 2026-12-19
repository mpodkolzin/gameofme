//! Tests of the `gameofme-run` binary as a child process: its output, its errors and exit
//! codes, and three behaviour predictions read from its JSON.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");

/// Small settings: 200 particles in a 400 x 300 world for 60 steps, sampled after steps 20,
/// 40 and 60, two seeds.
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
    "1-2",
];

fn repo_file(relative: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
        .to_str()
        .expect("the repository path is UTF-8")
        .to_owned()
}

fn sample() -> String {
    repo_file("rules/sample.toml")
}

fn fixture(name: &str) -> String {
    repo_file(&format!("crates/runner/tests/fixtures/{name}"))
}

/// Writes a file for one test under the build's temporary directory.
fn temp_file(name: &str, bytes: &[u8]) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, bytes).expect("the temporary directory is writable");
    path.to_str()
        .expect("the temporary path is UTF-8")
        .to_owned()
}

fn run_bin(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("the binary starts")
}

/// The sample rule file with the small settings and then `extra`.
fn run_small(extra: &[&str]) -> Output {
    let file = sample();
    let mut args = vec![file.as_str()];
    args.extend(SMALL);
    args.extend(extra);
    run_bin(&args)
}

fn stdout(output: &Output) -> &str {
    std::str::from_utf8(&output.stdout).expect("stdout is UTF-8")
}

fn stderr(output: &Output) -> &str {
    std::str::from_utf8(&output.stderr).expect("stderr is UTF-8")
}

/// Asserts a clean success and returns the parsed document.
fn success(output: &Output) -> Value {
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(output));
    assert_eq!(stderr(output), "", "stderr must be empty on success");
    serde_json::from_str(stdout(output)).expect("stdout is one JSON document")
}

/// Asserts a failure with this exit code: nothing on stdout, and exactly one line on stderr
/// that starts with `error: ` and contains every needle. Returns the line.
fn failure(output: &Output, code: i32, needles: &[&str]) -> String {
    let line = stderr(output);
    assert_eq!(output.status.code(), Some(code), "stderr: {line}");
    assert_eq!(stdout(output), "", "stdout must be empty on failure");
    assert!(line.starts_with("error: "), "stderr: {line:?}");
    assert!(line.ends_with('\n'), "stderr: {line:?}");
    assert_eq!(line.lines().count(), 1, "stderr must be one line: {line:?}");
    for needle in needles {
        assert!(line.contains(needle), "{needle:?} is not in {line:?}");
    }
    line.to_owned()
}

/// Every key path in a document. Array elements share the path `parent[]`.
fn key_paths(value: &Value, prefix: &str, paths: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                key_paths(child, &path, paths);
                paths.insert(path);
            }
        }
        Value::Array(items) => {
            for item in items {
                key_paths(item, &format!("{prefix}[]"), paths);
            }
        }
        _ => {}
    }
}

fn number(value: &Value) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("{value} is not a number"))
}

#[test]
fn the_same_command_twice_gives_identical_bytes() {
    let first = run_small(&[]);
    let second = run_small(&[]);
    success(&first);
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(second.stderr, b"");

    // Neither the job count nor the way a flag's value is attached changes a byte.
    let one_job = run_small(&["--jobs", "1"]);
    let four_jobs = run_small(&["--jobs=4"]);
    assert_eq!(one_job.stdout, first.stdout);
    assert_eq!(four_jobs.stdout, first.stdout);

    let file = sample();
    let inline = run_bin(&[
        "--particles=200",
        "--world=400x300",
        "--steps=60",
        "--burn-in=20",
        "--sample-every=20",
        "--seeds=1,2",
        &file,
    ]);
    assert_eq!(inline.stdout, first.stdout);
}

#[test]
fn stdout_is_one_compact_json_document_and_a_newline() {
    let output = run_small(&[]);
    let document = success(&output);
    let text = stdout(&output);
    assert!(text.ends_with("}\n"));
    assert_eq!(text.lines().count(), 1);
    assert!(text.starts_with(r#"{"schema":1,"rules":{"name":"sample","colours":3},"settings":{"#));

    assert_eq!(document["schema"], 1);
    assert_eq!(document["rules"]["name"], "sample");
    assert_eq!(document["rules"]["colours"], 3);
    let settings = &document["settings"];
    assert_eq!(settings["world"], serde_json::json!([400.0, 300.0]));
    assert_eq!(settings["particles"], 200);
    assert_eq!(settings["steps"], 60);
    assert_eq!(settings["burn_in"], 20);
    assert_eq!(settings["sample_every"], 20);
    assert_eq!(settings["samples"], 3);
    assert_eq!(settings["link_radius"], 18.75);
    assert_eq!(settings["min_cluster_size"], 10);
    assert_eq!(settings["seeds"], serde_json::json!([1, 2]));
    assert!(text.contains(r#""dt":0.016666668,"#));

    let runs = document["runs"].as_array().expect("runs is an array");
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["seed"], 1);
    assert_eq!(runs[1]["seed"], 2);
    // The simulation ran: particles move after 60 steps.
    assert!(number(&runs[0]["metrics"]["mean_speed"]["last"]) > 1.0);
    // No value is ever missing or non-finite.
    assert!(!text.contains("null"));
}

#[test]
fn the_set_of_key_paths_is_the_documented_one() {
    const METRICS: [&str; 6] = [
        "mean_speed",
        "mean_kinetic_energy",
        "cluster_count",
        "largest_cluster_fraction",
        "clustered_fraction",
        "mean_cluster_size",
    ];
    let mut expected: BTreeSet<String> = [
        "schema",
        "rules",
        "rules.name",
        "rules.colours",
        "settings",
        "settings.world",
        "settings.particles",
        "settings.dt",
        "settings.steps",
        "settings.burn_in",
        "settings.sample_every",
        "settings.samples",
        "settings.link_radius",
        "settings.min_cluster_size",
        "settings.seeds",
        "summary",
        "summary.cluster_size_histogram",
        "summary.cluster_size_histogram.bin_min",
        "summary.cluster_size_histogram.mean_count",
        "runs",
        "runs[].seed",
        "runs[].metrics",
        "runs[].cluster_size_histogram",
        "runs[].cluster_size_histogram.bin_min",
        "runs[].cluster_size_histogram.mean_count",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for metric in METRICS {
        expected.insert(format!("summary.{metric}"));
        expected.insert(format!("runs[].metrics.{metric}"));
        for key in ["mean", "std", "min", "max"] {
            expected.insert(format!("summary.{metric}.{key}"));
            expected.insert(format!("runs[].metrics.{metric}.{key}"));
        }
        expected.insert(format!("runs[].metrics.{metric}.last"));
    }
    assert_eq!(expected.len(), 25 + 6 * 11);

    let document = success(&run_small(&[]));
    let mut found = BTreeSet::new();
    key_paths(&document, "", &mut found);
    assert_eq!(found, expected);
}

#[test]
fn top_level_keys_come_in_the_documented_order() {
    let output = run_small(&[]);
    success(&output);
    let text = stdout(&output);
    let position = |key: &str| {
        text.find(&format!("\"{key}\":"))
            .unwrap_or_else(|| panic!("{key} is missing"))
    };
    let order = ["schema", "rules", "settings", "summary", "runs"].map(position);
    assert!(order.is_sorted(), "{order:?}");
    assert_eq!(order[0], 1);
}

#[test]
fn pretty_output_is_the_same_document_indented() {
    let compact = run_small(&[]);
    let pretty = run_small(&["--pretty"]);
    assert_eq!(success(&pretty), success(&compact));
    let text = stdout(&pretty);
    assert!(text.starts_with("{\n  \"schema\": 1,\n"));
    assert!(text.ends_with("\n}\n"));
    let squeezed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(squeezed, stdout(&compact).trim_end());
}

#[test]
fn no_particles_and_no_steps_succeed() {
    let file = sample();
    let empty = success(&run_bin(&[&file, "--particles", "0", "--steps", "40"]));
    assert_eq!(empty["settings"]["particles"], 0);
    assert_eq!(empty["summary"]["mean_speed"]["mean"], 0.0);
    assert_eq!(
        empty["summary"]["cluster_size_histogram"]["bin_min"],
        serde_json::json!([])
    );

    // --steps 0 on its own samples the spawn: the default burn-in gives way.
    let spawn = success(&run_bin(&[
        &file,
        "--steps",
        "0",
        "--particles",
        "200",
        "--world",
        "400x300",
    ]));
    assert_eq!(spawn["settings"]["steps"], 0);
    assert_eq!(spawn["settings"]["burn_in"], 0);
    assert_eq!(spawn["settings"]["samples"], 1);
    assert_eq!(spawn["runs"].as_array().map(Vec::len), Some(5));
    assert_eq!(spawn["summary"]["mean_speed"]["max"], 0.0);

    let both = success(&run_bin(&[&file, "--steps=0", "--particles=0"]));
    assert_eq!(both["settings"]["samples"], 1);
}

#[test]
fn a_short_run_without_burn_in_samples_its_final_state() {
    let file = sample();
    let document = success(&run_bin(&[
        &file,
        "--steps",
        "60",
        "--particles",
        "200",
        "--world",
        "400x300",
        "--seeds",
        "3",
    ]));
    assert_eq!(document["settings"]["burn_in"], 60);
    assert_eq!(document["settings"]["samples"], 1);
    assert_eq!(document["runs"][0]["metrics"]["mean_speed"]["std"], 0.0);
}

#[test]
fn flags_set_the_cluster_definition() {
    let document = success(&run_small(&["--link-radius", "30", "--min-cluster=3"]));
    assert_eq!(document["settings"]["link_radius"], 30.0);
    assert_eq!(document["settings"]["min_cluster_size"], 3);
    let default = success(&run_small(&[]));
    assert!(
        number(&document["summary"]["clustered_fraction"]["mean"])
            > number(&default["summary"]["clustered_fraction"]["mean"])
    );
}

#[test]
fn the_default_link_radius_comes_from_the_rule_file() {
    let text = std::fs::read_to_string(sample())
        .unwrap()
        .replace("r_repel = 25.0", "r_repel = 10.0");
    let file = temp_file("narrow_repel.toml", text.as_bytes());
    let mut args = vec![file.as_str()];
    args.extend(SMALL);
    let document = success(&run_bin(&args));
    assert_eq!(document["settings"]["link_radius"], 7.5);
}

#[test]
fn help_prints_the_usage_on_stdout() {
    for args in [&["--help"][..], &["nope.toml", "--steps", "x", "--help"]] {
        let output = run_bin(args);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stderr(&output), "");
        let text = stdout(&output);
        assert!(text.starts_with("gameofme-run <RULE_FILE> [options]\n"));
        for flag in [
            "--seeds",
            "--steps",
            "--burn-in",
            "--sample-every",
            "--particles",
            "--world",
            "--link-radius",
            "--min-cluster",
            "--jobs",
            "--pretty",
            "--help",
        ] {
            assert!(text.contains(flag), "{flag} is missing from the usage");
        }
    }
}

#[test]
fn each_bad_flag_exits_2_and_is_named() {
    let cases: [(&[&str], &[&str]); 40] = [
        // Values of the wrong form.
        (&["--seeds", "5-1"], &["--seeds", "'5-1'"]),
        (&["--seeds", "1-"], &["--seeds", "'1-'"]),
        (&["--seeds", "1,,2"], &["--seeds", "'1,,2'"]),
        (&["--seeds", "1-100000"], &["--seeds", "more than 1000"]),
        (&["--seeds", "1,2,1"], &["--seeds", "seed 1"]),
        (&["--seeds=3-5,4"], &["--seeds", "seed 4"]),
        (&["--seeds", ""], &["--seeds"]),
        (&["--steps", "many"], &["--steps", "'many'"]),
        (&["--steps", "-1"], &["--steps", "'-1'"]),
        (
            &["--steps", "99999999999999999999"],
            &["--steps", "too large"],
        ),
        (&["--burn-in", "1.5"], &["--burn-in", "'1.5'"]),
        (&["--sample-every", "x"], &["--sample-every", "'x'"]),
        (&["--particles", "-1"], &["--particles", "'-1'"]),
        (&["--particles", "1e3"], &["--particles", "'1e3'"]),
        (&["--world", "1600"], &["--world", "'1600'"]),
        (&["--world", "1600x"], &["--world", "'1600x'"]),
        (&["--link-radius", "wide"], &["--link-radius", "'wide'"]),
        (&["--min-cluster", "-3"], &["--min-cluster", "'-3'"]),
        (&["--jobs", "all"], &["--jobs", "'all'"]),
        // Values of the right form that are out of range.
        (&["--particles", "1000001"], &["--particles", "1000001"]),
        (
            &["--particles", "18446744073709551615"],
            &["--particles", "18446744073709551615"],
        ),
        (&["--world", "0x0"], &["--world", "width is 0.0"]),
        (&["--world", "NaNxNaN"], &["--world", "NaN"]),
        (&["--world", "infx1"], &["--world", "inf"]),
        (&["--world", "1e-45x1"], &["--world", "1e-45"]),
        (&["--world", "400x-300"], &["--world", "height is -300.0"]),
        (
            &["--steps", "10000001"],
            &["--steps", "10000001", "at most 10000000"],
        ),
        (
            &["--steps", "18446744073709551615", "--sample-every", "1"],
            &["--steps", "18446744073709551615", "at most 10000000"],
        ),
        (&["--burn-in", "61"], &["--burn-in", "61", "60"]),
        (&["--sample-every", "0"], &["--sample-every", "0"]),
        (&["--link-radius", "nan"], &["--link-radius", "NaN"]),
        (&["--link-radius", "inf"], &["--link-radius", "inf"]),
        (&["--link-radius", "-1"], &["--link-radius", "-1.0"]),
        (&["--jobs", "0"], &["--jobs", "0"]),
        // The shape of the command line.
        (&["--steps"], &["--steps", "needs a value"]),
        (
            &["--steps", "1", "--steps", "2"],
            &["--steps", "more than once"],
        ),
        (&["--pretty", "--pretty"], &["--pretty", "more than once"]),
        (&["--stpes", "5"], &["'--stpes'", "unknown flag"]),
        (&["-p"], &["'-p'", "unknown flag"]),
        (&["second.toml"], &["'second.toml'", "exactly one"]),
    ];
    let file = sample();
    for (extra, needles) in cases {
        // Each case stands alone after the rule file, so no flag is repeated by accident.
        let mut args = vec![file.as_str(), "--particles", "200", "--steps", "60"];
        if extra
            .first()
            .is_some_and(|flag| flag.starts_with("--particles") || flag.starts_with("--steps"))
        {
            args.truncate(1);
        }
        args.extend(extra);
        failure(&run_bin(&args), 2, needles);
    }
}

#[test]
fn too_many_samples_exits_2_and_says_how_to_fix_it() {
    let file = sample();
    let output = run_bin(&[&file, "--steps", "2000000", "--sample-every", "1"]);
    failure(&output, 2, &["--sample-every", "samples", "10000"]);
}

#[test]
fn no_arguments_exits_2() {
    failure(
        &run_bin(&[]),
        2,
        &["no rule file", "gameofme-run <RULE_FILE>"],
    );
    failure(&run_bin(&["--pretty"]), 2, &["no rule file"]);
}

#[test]
fn a_bad_command_line_is_reported_before_the_file_is_opened() {
    let output = run_bin(&["no/such/file.toml", "--particles", "1000001"]);
    failure(&output, 2, &["--particles"]);
}

#[test]
fn each_bad_file_exits_1_and_is_named() {
    let good = std::fs::read_to_string(sample()).unwrap();
    let typo = temp_file(
        "typo.toml",
        good.replace("friction = 2.0", "frictoin = 2.0").as_bytes(),
    );
    let future = temp_file(
        "future.toml",
        good.replace("format = 1", "format = 3").as_bytes(),
    );
    let ragged = temp_file(
        "ragged.toml",
        good.replace("[ 0.7, -0.5,  0.4],", "[ 0.7, -0.5],")
            .as_bytes(),
    );
    let negative = temp_file(
        "negative.toml",
        good.replace("friction = 2.0", "friction = -2.0").as_bytes(),
    );
    let not_toml = temp_file("not_toml.toml", b"this is = = not toml\n");
    let empty = temp_file("empty.toml", b"");
    let not_utf8 = temp_file("not_utf8.toml", b"format = 1\nname = \"\xff\"\n");
    let directory = env!("CARGO_TARGET_TMPDIR");
    let bad_weight = repo_file("crates/rules/tests/fixtures/bad_weight.toml");
    let missing = repo_file("rules/no-such-rule-file.toml");

    let cases: [(&str, &[&str]); 10] = [
        (&missing, &["No such file"]),
        (directory, &["cannot read"]),
        (&bad_weight, &["row 1, column 2", "1.5"]),
        (&typo, &["line 23", "frictoin"]),
        (&future, &["unsupported format 3"]),
        (&ragged, &["matrix row 2 has 2 entries"]),
        (&negative, &["friction", "-2.0"]),
        (&not_toml, &["line 1"]),
        (&empty, &["format"]),
        (&not_utf8, &["UTF-8", "line 2"]),
    ];
    for (path, needles) in cases {
        let mut args = vec![path];
        args.extend(SMALL);
        let line = failure(&run_bin(&args), 1, needles);
        assert!(line.contains(path), "{path:?} is not in {line:?}");
    }
}

// Behaviour through the metrics: 1,000 particles in the default 1600 x 900 world, 3 seeds.
// These directions are predictions from the force model, not tuned results.

fn behaviour_run(rule_file: &str, extra: &[&str]) -> Value {
    let mut args = vec![rule_file, "--seeds", "1-3"];
    args.extend(extra);
    let document = success(&run_bin(&args));
    assert_eq!(document["settings"]["particles"], 1000);
    assert_eq!(
        document["settings"]["world"],
        serde_json::json!([1600.0, 900.0])
    );
    assert_eq!(document["settings"]["link_radius"], 18.75);
    assert_eq!(document["settings"]["min_cluster_size"], 10);
    document
}

/// The final-state value of `metric` for each of the three seeds.
fn last_per_seed(document: &Value, metric: &str) -> Vec<f64> {
    let runs = document["runs"].as_array().expect("runs is an array");
    assert_eq!(runs.len(), 3);
    runs.iter()
        .map(|run| number(&run["metrics"][metric]["last"]))
        .collect()
}

#[test]
fn behaviour_the_spawn_is_almost_unclustered() {
    for rule_file in [sample(), fixture("attract.toml"), fixture("inert.toml")] {
        let document = behaviour_run(&rule_file, &["--steps", "0"]);
        assert_eq!(document["settings"]["samples"], 1);
        for (index, clustered) in last_per_seed(&document, "clustered_fraction")
            .into_iter()
            .enumerate()
        {
            assert!(
                clustered < 0.05,
                "{rule_file}, seed {}: clustered_fraction {clustered} at the spawn",
                index + 1
            );
        }
        assert!(number(&document["summary"]["clustered_fraction"]["max"]) < 0.05);
    }
}

#[test]
fn behaviour_self_attraction_ends_clustered_and_a_zero_matrix_does_not() {
    let attract = behaviour_run(&fixture("attract.toml"), &[]);
    let inert = behaviour_run(&fixture("inert.toml"), &[]);
    assert_eq!(attract["rules"]["colours"], 1);
    assert_eq!(inert["rules"]["colours"], 1);
    assert_eq!(attract["settings"]["steps"], 2000);

    // A one-colour rule set with self-weight 1 ends with most of its particles in clusters,
    // and a zero matrix with almost none, on every seed. Measured on seeds 1 to 3: 0.956,
    // 0.958 and 0.973 against 0.0; the floors leave room for a change in the defaults
    // without letting "0.01 against 0" pass as clustering.
    let attract_clustered = last_per_seed(&attract, "clustered_fraction");
    let inert_clustered = last_per_seed(&inert, "clustered_fraction");
    for seed in 0..3 {
        assert!(
            attract_clustered[seed] > 0.5,
            "seed {}: attract ends with clustered_fraction {}",
            seed + 1,
            attract_clustered[seed]
        );
        assert!(
            inert_clustered[seed] < 0.05,
            "seed {}: inert ends with clustered_fraction {}",
            seed + 1,
            inert_clustered[seed]
        );
        assert!(
            attract_clustered[seed] > inert_clustered[seed],
            "seed {}: attract {} against inert {}",
            seed + 1,
            attract_clustered[seed],
            inert_clustered[seed]
        );
    }

    // The zero matrix ends slower than the self-attracting one. This is a comparison only:
    // both are nearly at rest by the end (speeds around 1e-3 and 1e-6 or less), so it does
    // not show that the self-attracting rule set keeps moving.
    let attract_speed = last_per_seed(&attract, "mean_speed");
    let inert_speed = last_per_seed(&inert, "mean_speed");
    for seed in 0..3 {
        assert!(
            inert_speed[seed] < attract_speed[seed],
            "seed {}: inert {} against attract {}",
            seed + 1,
            inert_speed[seed],
            attract_speed[seed]
        );
    }
    assert!(
        number(&inert["summary"]["mean_speed"]["mean"])
            < number(&attract["summary"]["mean_speed"]["mean"])
    );
}
