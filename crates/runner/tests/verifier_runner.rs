//! Verifier's checks on the runner (milestone 4, second part).
//!
//! The main check rebuilds the whole JSON document without the runner's library: the rule set
//! is built in code (not through the loader), each seed is spawned with
//! `Simulation::from_seed`, stepped and measured at sample steps listed by brute force, and
//! the statistics and the histogram are computed here. The text is then compared byte for
//! byte with what the `gameofme-run` binary prints for the same rule file and flags.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output};

use gameofme_sim::{MetricsConfig, Params, RuleSet, Simulation, World, measure};

const BIN: &str = env!("CARGO_BIN_EXE_gameofme-run");

fn repo_file(relative: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
        .to_str()
        .unwrap()
        .to_owned()
}

fn temp_file(name: &str, text: &str) -> String {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("verifier_runner");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_owned()
}

fn run_bin(args: &[String]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

/// A number as `serde_json` writes it. Only the formatting is shared with the runner.
fn f64_text(value: f64) -> String {
    assert!(value.is_finite(), "{value} would not be a JSON number");
    serde_json::to_string(&value).unwrap()
}

fn f32_text(value: f32) -> String {
    serde_json::to_string(&value).unwrap()
}

struct Stats {
    mean: f64,
    std: f64,
    min: f64,
    max: f64,
    last: f64,
}

/// Mean, population deviation, minimum, maximum and last value, written out longhand.
fn stats(values: &[f64]) -> Stats {
    let n = values.len() as f64;
    let mut sum = 0.0;
    for value in values {
        sum += value;
    }
    let mean = sum / n;
    let mut squares = 0.0;
    for value in values {
        squares += (value - mean) * (value - mean);
    }
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for &value in values {
        if value < min {
            min = value;
        }
        if value > max {
            max = value;
        }
    }
    Stats {
        mean,
        std: (squares / n).sqrt(),
        min,
        max,
        last: values[values.len() - 1],
    }
}

fn stats_text(stats: &Stats, with_last: bool) -> String {
    let mut text = format!(
        "{{\"mean\":{},\"std\":{},\"min\":{},\"max\":{}",
        f64_text(stats.mean),
        f64_text(stats.std),
        f64_text(stats.min),
        f64_text(stats.max)
    );
    if with_last {
        let _ = write!(text, ",\"last\":{}", f64_text(stats.last));
    }
    text.push('}');
    text
}

fn histogram_text(mean_count: &[f64]) -> String {
    let bin_min: Vec<String> = (0..mean_count.len())
        .map(|bin| (1u64 << bin).to_string())
        .collect();
    let counts: Vec<String> = mean_count.iter().map(|count| f64_text(*count)).collect();
    format!(
        "{{\"bin_min\":[{}],\"mean_count\":[{}]}}",
        bin_min.join(","),
        counts.join(",")
    )
}

const METRIC_NAMES: [&str; 6] = [
    "mean_speed",
    "mean_kinetic_energy",
    "cluster_count",
    "largest_cluster_fraction",
    "clustered_fraction",
    "mean_cluster_size",
];

struct Case {
    name: &'static str,
    rules: RuleSet,
    world: (f32, f32),
    particles: usize,
    steps: u64,
    burn_in: u64,
    sample_every: u64,
    seeds: Vec<u64>,
    link_radius: f32,
    min_cluster: usize,
}

/// The whole document, computed without the runner's library.
fn expected_document(case: &Case) -> String {
    let dt = 1.0_f32 / 60.0;
    let config = MetricsConfig {
        link_radius: case.link_radius,
        min_cluster_size: case.min_cluster,
    };
    // Brute force over every step count: the design's definition, read literally.
    let sample_steps: Vec<u64> = (0..=case.steps)
        .filter(|s| *s >= case.burn_in && (case.steps - s).is_multiple_of(case.sample_every))
        .collect();
    let bins = if case.particles == 0 {
        0
    } else {
        // floor(log2(particles)) + 1, by counting halvings.
        let mut bins = 0;
        let mut n = case.particles;
        while n > 0 {
            bins += 1;
            n /= 2;
        }
        bins
    };

    let mut runs = Vec::new();
    let mut seed_means: Vec<Vec<f64>> = vec![Vec::new(); 6];
    let mut seed_histograms: Vec<Vec<f64>> = Vec::new();
    for &seed in &case.seeds {
        let world = World::new(case.world.0, case.world.1).unwrap();
        let mut sim =
            Simulation::from_seed(world, case.rules.clone(), case.particles, dt, seed).unwrap();
        let mut series: Vec<Vec<f64>> = vec![Vec::new(); 6];
        let mut bin_counts = vec![0u64; bins];
        let mut done = 0u64;
        for &at in &sample_steps {
            while done < at {
                sim.step();
                done += 1;
            }
            let m = measure(&sim, &config);
            let row = [
                m.mean_speed,
                m.mean_kinetic_energy,
                m.cluster_count as f64,
                m.largest_cluster_fraction,
                m.clustered_fraction,
                m.mean_cluster_size,
            ];
            for (list, value) in series.iter_mut().zip(row) {
                list.push(value);
            }
            for &size in &m.component_sizes {
                let mut bin = 0;
                let mut s = size;
                while s > 1 {
                    bin += 1;
                    s /= 2;
                }
                bin_counts[bin] += 1;
            }
        }
        let histogram: Vec<f64> = bin_counts
            .iter()
            .map(|&count| count as f64 / sample_steps.len() as f64)
            .collect();
        let mut metrics = Vec::new();
        for (index, name) in METRIC_NAMES.iter().enumerate() {
            let s = stats(&series[index]);
            seed_means[index].push(s.mean);
            metrics.push(format!("\"{name}\":{}", stats_text(&s, true)));
        }
        runs.push(format!(
            "{{\"seed\":{seed},\"metrics\":{{{}}},\"cluster_size_histogram\":{}}}",
            metrics.join(","),
            histogram_text(&histogram)
        ));
        seed_histograms.push(histogram);
    }

    let mut summary = Vec::new();
    for (index, name) in METRIC_NAMES.iter().enumerate() {
        summary.push(format!(
            "\"{name}\":{}",
            stats_text(&stats(&seed_means[index]), false)
        ));
    }
    let mean_histogram: Vec<f64> = (0..bins)
        .map(|bin| {
            let mut sum = 0.0;
            for histogram in &seed_histograms {
                sum += histogram[bin];
            }
            sum / seed_histograms.len() as f64
        })
        .collect();
    summary.push(format!(
        "\"cluster_size_histogram\":{}",
        histogram_text(&mean_histogram)
    ));

    let seeds: Vec<String> = case.seeds.iter().map(u64::to_string).collect();
    format!(
        "{{\"schema\":1,\"rules\":{{\"name\":\"{}\",\"colours\":{}}},\"settings\":{{\"world\":[{},{}],\
         \"particles\":{},\"dt\":{},\"steps\":{},\"burn_in\":{},\"sample_every\":{},\"samples\":{},\
         \"link_radius\":{},\"min_cluster_size\":{},\"seeds\":[{}]}},\"summary\":{{{}}},\"runs\":[{}]}}\n",
        case.name,
        case.rules.colours(),
        f32_text(case.world.0),
        f32_text(case.world.1),
        case.particles,
        f32_text(dt),
        case.steps,
        case.burn_in,
        case.sample_every,
        sample_steps.len(),
        f32_text(case.link_radius),
        case.min_cluster,
        seeds.join(","),
        summary.join(","),
        runs.join(",")
    )
}

fn assert_binary_prints(case: &Case, args: &[&str], jobs: &str) {
    let mut args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    args.push("--jobs".to_owned());
    args.push(jobs.to_owned());
    let output = run_bin(&args);
    assert!(
        output.status.success(),
        "{}: {}",
        case.name,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let printed = String::from_utf8(output.stdout).unwrap();
    let expected = expected_document(case);
    if printed != expected {
        // Find the first difference so the failure is readable.
        let at = printed
            .bytes()
            .zip(expected.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(printed.len().min(expected.len()));
        let from = at.saturating_sub(120);
        panic!(
            "{} (--jobs {jobs}): output differs at byte {at}\n runner:   ...{}\n expected: ...{}",
            case.name,
            &printed[from..(at + 80).min(printed.len())],
            &expected[from..(at + 80).min(expected.len())]
        );
    }
}

fn sample_rules() -> RuleSet {
    RuleSet::new(
        3,
        vec![0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4],
        Params::default(),
    )
    .unwrap()
}

/// The sample file under the runner's defaults for everything but the length of the run:
/// world, particle count, link radius, minimum size and seeds are not given on the line.
#[test]
fn recomputed_document_equals_the_runners_for_the_sample_file_with_default_settings() {
    let case = Case {
        name: "sample",
        rules: sample_rules(),
        world: (1600.0, 900.0),
        particles: 1000,
        steps: 330,
        burn_in: 100,
        sample_every: 100,
        seeds: vec![1, 2, 3, 4, 5],
        link_radius: 18.75,
        min_cluster: 10,
    };
    let file = repo_file("rules/sample.toml");
    // Samples after steps 130, 230 and 330: the anchor is the last step, not the burn-in.
    let args = [file.as_str(), "--steps", "330", "--burn-in", "100"];
    assert_binary_prints(&case, &args, "1");
    assert_binary_prints(&case, &args, "8");
}

/// An asymmetric four-colour file with its own parameters, seeds out of order and at the ends
/// of the range, and every flag given. The matrix has no symmetry, so reading it transposed
/// gives a different run.
#[test]
fn recomputed_document_equals_the_runners_for_an_asymmetric_file_with_every_flag() {
    let text = "\
format = 1
name = \"lopsided\"
matrix = [
    [ 1.0, -0.25,  0.5,   0.0],
    [-1.0,  0.75, -0.5,   0.125],
    [ 0.25, 1.0,  -0.75,  0.5],
    [-0.5,  0.0,   1.0,  -0.125],
]

[params]
r_repel = 10
r_peak = 22.5
r_attract = 40.0
force_strength = 60.0
friction = 1.5
max_speed = 150.0
";
    let rules = RuleSet::new(
        4,
        vec![
            1.0, -0.25, 0.5, 0.0, -1.0, 0.75, -0.5, 0.125, 0.25, 1.0, -0.75, 0.5, -0.5, 0.0, 1.0,
            -0.125,
        ],
        Params {
            r_repel: 10.0,
            r_peak: 22.5,
            r_attract: 40.0,
            force_strength: 60.0,
            friction: 1.5,
            max_speed: 150.0,
        },
    )
    .unwrap();
    let case = Case {
        name: "lopsided",
        rules,
        world: (500.0, 350.5),
        particles: 317,
        steps: 257,
        burn_in: 40,
        sample_every: 31,
        seeds: vec![u64::MAX, 0, 77, 3],
        link_radius: 9.5,
        min_cluster: 4,
    };
    let file = temp_file("lopsided.toml", text);
    let args = [
        "--seeds=18446744073709551615,0,77,3",
        "--steps",
        "257",
        "--burn-in=40",
        "--sample-every",
        "31",
        "--particles",
        "317",
        file.as_str(),
        "--world",
        "500x350.5",
        "--link-radius",
        "9.5",
        "--min-cluster=4",
    ];
    assert_binary_prints(&case, &args, "1");
    assert_binary_prints(&case, &args, "3");
}

/// Without --link-radius the default is 0.75 of the file's own r_repel, and without
/// --burn-in a short run samples its last step only.
#[test]
fn recomputed_document_equals_the_runners_for_the_attract_fixture_on_a_short_run() {
    let case = Case {
        name: "attract",
        rules: RuleSet::new(1, vec![1.0], Params::default()).unwrap(),
        world: (300.0, 200.0),
        particles: 150,
        steps: 90,
        burn_in: 90,
        sample_every: 100,
        seeds: vec![9],
        link_radius: 18.75,
        min_cluster: 10,
    };
    let file = repo_file("crates/runner/tests/fixtures/attract.toml");
    let args = [
        file.as_str(),
        "--world",
        "300x200",
        "--particles",
        "150",
        "--steps",
        "90",
        "--seeds",
        "9",
    ];
    assert_binary_prints(&case, &args, "1");
}

/// Extreme but legal rule files and settings through the binary: the output must be JSON with
/// no `null` and no non-finite number, and nothing on stderr.
#[test]
fn extreme_legal_files_print_finite_json() {
    let file = |name: &str, weights: &str, params: [&str; 6]| -> String {
        temp_file(
            name,
            &format!(
                "format = 1\nname = \"x\"\nmatrix = {weights}\n[params]\nr_repel = {}\nr_peak = {}\n\
                 r_attract = {}\nforce_strength = {}\nfriction = {}\nmax_speed = {}\n",
                params[0], params[1], params[2], params[3], params[4], params[5]
            ),
        )
    };
    let max = "3.4028235e38";
    let files = [
        file(
            "fast.toml",
            "[[1.0, -1.0], [1.0, -1.0]]",
            ["25", "50", "75", max, "0", max],
        ),
        file(
            "zero_radii.toml",
            "[[1.0, -1.0], [1.0, -1.0]]",
            ["0", "0", "0", "100", "2", "200"],
        ),
        file("all_zero.toml", "[[0]]", ["0", "0", "0", "0", "0", "0"]),
        file(
            "huge_radii.toml",
            "[[-1.0, 1.0], [1.0, 1.0]]",
            [max, max, max, max, "0", max],
        ),
        file(
            "max_friction.toml",
            "[[1.0]]",
            ["25", "50", "75", "100", max, "200"],
        ),
    ];
    let worlds = [
        "200x200",
        "8.5e37x8.5e37",
        "1.1754944e-38x1.1754944e-38",
        "1e-30x8e37",
    ];
    for path in &files {
        for world in worlds {
            for extra in [
                &[][..],
                &["--link-radius", "3.4028235e38"],
                &["--link-radius", "0", "--min-cluster", "0"],
            ] {
                let mut args: Vec<String> = [
                    path.as_str(),
                    "--world",
                    world,
                    "--particles",
                    "120",
                    "--steps",
                    "60",
                    "--burn-in",
                    "0",
                    "--sample-every",
                    "20",
                    "--seeds",
                    "1-3",
                ]
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect();
                args.extend(extra.iter().map(|arg| (*arg).to_owned()));
                let output = run_bin(&args);
                let what = format!("{path} {world} {extra:?}");
                assert!(
                    output.status.success(),
                    "{what}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert!(output.stderr.is_empty(), "{what}");
                let text = String::from_utf8(output.stdout).unwrap();
                assert!(!text.contains("null"), "{what}: null in {text}");
                assert!(!text.contains("NaN") && !text.contains("inf"), "{what}");
                let value: serde_json::Value =
                    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_all_numbers_finite(&value, &what);
            }
        }
    }
}

fn assert_all_numbers_finite(value: &serde_json::Value, what: &str) {
    match value {
        serde_json::Value::Null => panic!("{what}: null"),
        serde_json::Value::Number(number) => {
            assert!(number.as_f64().is_some_and(f64::is_finite), "{what}")
        }
        serde_json::Value::Array(items) => items
            .iter()
            .for_each(|item| assert_all_numbers_finite(item, what)),
        serde_json::Value::Object(map) => map
            .values()
            .for_each(|item| assert_all_numbers_finite(item, what)),
        _ => {}
    }
}

/// Every failing invocation prints nothing on stdout and exactly one line on stderr, which
/// starts with `error: `, and exits with the specified code.
#[test]
fn failures_print_one_error_line_and_nothing_on_stdout() {
    let good = repo_file("rules/sample.toml");
    let multi_line = temp_file("multi.toml", "format = 1\nname = \"a\nb\"\n");
    let odd_key = temp_file("odd_key.toml", "format = 1\n\"a\\nb\\rc\" = 1\n");
    let usage: [&[&str]; 14] = [
        &[],
        &[&good, &good],
        &[&good, "--bogus"],
        &[&good, "--steps"],
        &[&good, "--steps", "1", "--steps", "1"],
        &[&good, "--seeds", "1,1"],
        &[&good, "--seeds", "1-3,2"],
        &[&good, "--particles", "1000001"],
        &[&good, "--world", "0x0"],
        &[&good, "--link-radius", "inf"],
        &[&good, "--link-radius", "nan"],
        &[&good, "--link-radius", "-1"],
        &[&good, "--jobs", "0"],
        &[&good, "--steps", "5", "--burn-in", "6"],
    ];
    let file: [&[&str]; 4] = [
        &["no/such/file.toml"],
        &[&multi_line],
        &[&odd_key],
        &[env!("CARGO_TARGET_TMPDIR")],
    ];
    for (code, lines) in [(2, &usage[..]), (1, &file[..])] {
        for line in lines {
            let args: Vec<String> = line.iter().map(|arg| (*arg).to_owned()).collect();
            let output = run_bin(&args);
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(output.status.code(), Some(code), "{line:?}: {stderr}");
            assert!(output.stdout.is_empty(), "{line:?}");
            assert!(stderr.starts_with("error: "), "{line:?}: {stderr}");
            assert!(stderr.ends_with('\n'), "{line:?}: {stderr}");
            assert_eq!(stderr.matches('\n').count(), 1, "{line:?}: {stderr:?}");
            assert!(!stderr.contains('\r'), "{line:?}: {stderr:?}");
        }
    }
}

/// The runner's defaults are the app's `SimConfig::default()` values (crates/app/src/
/// simulation.rs): 1,000 particles in 1600 x 900 at 1/60. The app is a binary crate, so the
/// values are written here; if either side changes, this or the app's own tests go red.
#[test]
fn default_settings_are_the_apps_defaults() {
    let settings = gameofme_runner::RunSettings::defaults_for(&sample_rules());
    assert_eq!(settings.world, (1600.0, 900.0));
    assert_eq!(settings.particles, 1000);
    assert_eq!(settings.dt.to_bits(), ((1.0_f64 / 60.0) as f32).to_bits());
    assert_eq!(settings.dt.to_bits(), (1.0_f32 / 60.0).to_bits());
}

/// A TOML syntax error is flattened to the position and the reason: the parser's source
/// snippet (the lines with a `|` gutter) is dropped, not merely joined onto the line.
#[test]
fn a_syntax_error_keeps_the_position_and_drops_the_snippet() {
    let path = temp_file("broken.toml", "format = 1\nname = \n");
    let output = run_bin(std::slice::from_ref(&path));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(
        stderr.starts_with(&format!(
            "error: {path}: TOML parse error at line 2, column "
        )),
        "{stderr}"
    );
    assert!(!stderr.contains('|'), "{stderr}");
    assert!(
        !stderr.contains("  "),
        "a run of spaces is left: {stderr:?}"
    );
    assert_eq!(stderr.matches('\n').count(), 1, "{stderr:?}");
}
