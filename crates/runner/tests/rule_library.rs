//! Tests of the rule library in `rules/`: every entry loads, is named after its file, owns a
//! "box" of metric ranges that is separated from every other entry's box, and stays inside
//! that box when it is run.
//!
//! **Static and dynamic entries.** This suite owns the *static* entries: the rule files
//! with neither a `[conversion]` nor an `[energy]` table, whose colours never change. A
//! *dynamic* entry (a file whose rule set has `conversions()` or `energy()`; see
//! [`is_dynamic`]) is told apart by loading it, has no row in [`TARGETS`] and is
//! not run here: its box is a row of `DYNAMIC` in `tests/dynamic_library.rs`, which checks
//! population figures instead of these metrics. The two tables are disjoint, and between them
//! they cover every file but the sample: a static file without a row fails here, a dynamic
//! file without a row fails there, and a row in the wrong table fails in both. What this
//! suite still checks for every file, dynamic ones included, is that it loads, is named after
//! its file, round-trips and has its `## <slug>` section in `rules/LIBRARY.md`.
//!
//! The specification is `docs/design/05-rule-library.md`, sections 2.1 to 2.7, with two
//! amendments to the stability rules of its section 2.2:
//!
//! - **Rule 5, no drift between the standard and the late run.** Using `summary.<metric>.mean`
//!   of the two runs: when either run's `mean_speed.mean` is above 3 (the at-rest speed of
//!   rule 2), the late value divided by the standard value is within 1/1.25 to 1.25 inclusive;
//!   and when either run's `cluster_count.mean` is at least 5, the same holds for the cluster
//!   count. Below those floors a ratio is noise over nearly nothing and is not taken.
//!
//!   The reason: rule 1 looks at two windows, and a wide box hides steady drift between them.
//!   A target called `crawlers` met its box in both the standard and the late run while its
//!   mean speed rose 1.65 times and its cluster count fell to 0.72 of its value; it was still
//!   coarsening and had left the box by step 20,000. Rule 5 rejects it at step 8,000.
//! - **Rule 3 (not the speed cap) is checked on the held-out run as well**, not only on the
//!   standard and late runs.
//!
//! The fast tests run in every `cargo test`. The full-size tests step every entry at the
//! runner's defaults and take minutes on one core per seed, so they are ignored by default. Every
//! stability check is a function of figures ([`Figures`]) and not of a run, and [`check_run`]
//! is the one place that applies rules 1 to 4 to a run, so the fast tests feed the checks
//! made-up figures on each side of every limit. The full-size tests add only the running:
//!
//! ```text
//! cargo test --release -p gameofme-runner --test rule_library -- --ignored --nocapture
//! ```
//!
//! With `--nocapture` they print one Markdown table row per entry and run, and a second table
//! of the rule 5 ratios, which is where the figures in the library index (`rules/LIBRARY.md`)
//! come from.
//!
//! A third ignored test, `herds_stays_in_its_box_in_the_late_run_on_unseen_seeds`, is a
//! regression test for one entry on seeds 401-408; see [`HERDS_UNSEEN_LATE`].
//!
//! Adding a static entry is one new row in [`TARGETS`] next to its file in `rules/`, and one
//! `## <slug>` section in `rules/LIBRARY.md`. For a dynamic entry see the header of
//! `tests/dynamic_library.rs`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use gameofme_rules::{RuleFile, load, parse, to_toml};
use gameofme_runner::{Report, RunSettings, Spread, default_jobs, run};

/// The box of one library entry: an inclusive `(low, high)` range per metric.
///
/// A side the design leaves unbounded is 0 below (no metric is ever negative) and
/// `f64::INFINITY` above.
struct Target {
    /// The entry's name: its file is `rules/<slug>.toml` and the file's `name` is the slug.
    slug: &'static str,
    /// Bounds on `mean_speed`.
    speed: (f64, f64),
    /// Bounds on `clustered_fraction`.
    clustered: (f64, f64),
    /// Bounds on `cluster_count`.
    clusters: (f64, f64),
}

/// A range with no bound on either side.
const ANY: (f64, f64) = (0.0, f64::INFINITY);

/// A range bounded above only.
const fn at_most(high: f64) -> (f64, f64) {
    (0.0, high)
}

/// A range bounded below only.
const fn at_least(low: f64) -> (f64, f64) {
    (low, f64::INFINITY)
}

/// The static library: one row per file in `rules/` with neither a `[conversion]` nor an
/// `[energy]` table, other than `sample.toml`. Bounds are those of section 2.5 of the design.
/// A file with either table is a dynamic entry and has its row in `tests/dynamic_library.rs`
/// instead.
#[rustfmt::skip]
const TARGETS: &[Target] = &[
    Target { slug: "frost",       speed: at_most(3.0),    clustered: at_most(0.02),  clusters: ANY },
    Target { slug: "droplets",    speed: at_most(3.0),    clustered: at_least(0.85), clusters: at_least(25.0) },
    Target { slug: "continents",  speed: at_most(3.0),    clustered: at_least(0.90), clusters: at_most(10.0) },
    Target { slug: "archipelago", speed: at_most(3.0),    clustered: (0.30, 0.65),   clusters: ANY },
    Target { slug: "hot-gas",     speed: at_least(100.0), clustered: at_most(0.10),  clusters: ANY },
    Target { slug: "chasers",     speed: (25.0, 65.0),    clustered: at_most(0.25),  clusters: ANY },
    Target { slug: "herds",       speed: (25.0, 65.0),    clustered: at_least(0.60), clusters: ANY },
    Target { slug: "drifters",    speed: (5.0, 16.0),     clustered: at_most(0.25),  clusters: ANY },
    Target { slug: "boil",        speed: at_least(25.0),  clustered: (0.35, 0.50),   clusters: ANY },
];

/// The one file in `rules/` that is the format sample and not a library entry.
const SAMPLE: &str = "sample";

/// Section 2.5: an entry has 2 to 6 colours.
const ENTRY_COLOURS: std::ops::RangeInclusive<usize> = 2..=6;

/// Section 2.5: the longest reach a library file may have.
const MAX_R_ATTRACT: f32 = 300.0;

// Section 2.3: how far apart two boxes must be on a metric to count as separated on it.

/// Speed: the upper bound of one box times this is at most the lower bound of the other.
const SPEED_RATIO: f64 = 1.5;
/// Clustered fraction: the lower bound of one box is at least this far above the upper bound
/// of the other.
const CLUSTERED_GAP: f64 = 0.10;
/// Cluster count: the upper bound of one box times this is at most the lower bound of the
/// other.
const CLUSTERS_RATIO: f64 = 2.0;
/// Slack for the three comparisons above, so that bounds written as decimals compare as the
/// decimals do: `0.25 + 0.10 <= 0.35` must hold, and in binary it depends on the rounding of
/// the last bit. It is a million times smaller than any difference between two bounds.
const BOUND_SLACK: f64 = 1e-9;

// Section 2.2 and the amendments in the header: the stability rules.

/// Rule 2: the standard deviation of speed across seeds, as a share of its mean.
const MAX_SPEED_SPREAD: f64 = 0.2;
/// Rule 2: at or below this top speed the entry is at rest and the spread ratio is not used.
const REST_SPEED: f64 = 3.0;
/// Rule 3: the share of the file's `max_speed` the fastest seed may reach.
const MAX_SHARE_OF_SPEED_CAP: f64 = 0.9;
/// Rule 4: the highest clustered fraction the spawn alone may show.
const MAX_SPAWN_CLUSTERED: f64 = 0.05;
/// Rule 5: the late mean divided by the standard mean is within `1 / MAX_DRIFT_RATIO` to
/// `MAX_DRIFT_RATIO`, both inclusive. The speed part applies when either mean is above
/// [`REST_SPEED`].
const MAX_DRIFT_RATIO: f64 = 1.25;
/// Rule 5: the cluster count part applies when either run's mean count is at least this.
const DRIFT_MIN_CLUSTERS: f64 = 5.0;

fn rules_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules")
}

/// The file stems of every `rules/*.toml`, sorted.
fn rule_file_stems() -> Vec<String> {
    let dir = rules_dir();
    let entries =
        fs::read_dir(&dir).unwrap_or_else(|error| panic!("cannot list {}: {error}", dir.display()));
    let mut stems: Vec<String> = entries
        .map(|entry| entry.expect("a readable directory entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .map(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_else(|| panic!("{} has no UTF-8 file stem", path.display()))
                .to_owned()
        })
        .collect();
    stems.sort();
    stems
}

fn rule_path(stem: &str) -> PathBuf {
    rules_dir().join(format!("{stem}.toml"))
}

/// Whether a loaded rule file is a dynamic entry: its rule set has conversions or energy
/// rules, either of which changes colours during a run (design 07, section 12.7). The same
/// question is asked the same way by `tests/dynamic_library.rs`.
fn is_dynamic(file: &RuleFile) -> bool {
    file.rules.conversions().is_some() || file.rules.energy().is_some()
}

/// The stems of the dynamic entries of `rules/`, sorted: the files for which [`is_dynamic`]
/// holds. A file that does not load is not listed, so it is treated as static and
/// `every_rule_file_loads_and_is_named_after_its_file` reports it.
fn dynamic_stems() -> Vec<String> {
    rule_file_stems()
        .into_iter()
        .filter(|stem| load(&rule_path(stem)).is_ok_and(|file| is_dynamic(&file)))
        .collect()
}

/// Checks the split of `rules/` between the two tables, as this suite sees it: no slug of
/// [`TARGETS`] (given as `slugs`) may be a dynamic entry (`dynamic`, the stems of the files
/// with a `[conversion]` or an `[energy]` table), and the sample may not be dynamic either, since nothing
/// would then check it.
fn split_failures(slugs: &[&str], dynamic: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for slug in slugs {
        if dynamic.contains(slug) {
            failures.push(format!(
                "{slug}: has a row in TARGETS, but rules/{slug}.toml has a [conversion] or an \
                 [energy] table: it is a dynamic entry, and its row belongs in DYNAMIC in \
                 crates/runner/tests/dynamic_library.rs"
            ));
        }
    }
    if dynamic.contains(&SAMPLE) {
        failures.push(format!(
            "{SAMPLE}: rules/{SAMPLE}.toml has a [conversion] or an [energy] table; the format \
             sample is static"
        ));
    }
    failures
}

/// Panics with every collected failure, one per line, or returns when there is none.
#[track_caller]
fn fail_if_any(what: &str, failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{what}: {} failure(s)\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ---------------------------------------------------------------------------------------------
// Fast tests
// ---------------------------------------------------------------------------------------------

#[test]
fn every_rule_file_loads_and_is_named_after_its_file() {
    let stems = rule_file_stems();
    assert!(
        !stems.is_empty(),
        "no rule files in {}",
        rules_dir().display()
    );

    let mut failures = Vec::new();
    for stem in &stems {
        let path = rule_path(stem);
        let file = match load(&path) {
            Ok(file) => file,
            Err(error) => {
                failures.push(format!("{stem}: does not load: {}", error.one_line(&path)));
                continue;
            }
        };
        if file.name != *stem {
            failures.push(format!(
                "{stem}: `name` is {:?}, expected the file stem {stem:?}",
                file.name
            ));
        }
        if file.description.trim().is_empty() {
            failures.push(format!("{stem}: `description` is empty"));
        }
        let colours = file.rules.colours();
        if stem != SAMPLE && !ENTRY_COLOURS.contains(&colours) {
            failures.push(format!(
                "{stem}: {colours} colours, an entry has {} to {}",
                ENTRY_COLOURS.start(),
                ENTRY_COLOURS.end()
            ));
        }
        let r_attract = file.rules.params().r_attract;
        if r_attract > MAX_R_ATTRACT {
            failures.push(format!(
                "{stem}: r_attract is {r_attract}, the limit is {MAX_R_ATTRACT}"
            ));
        }
        match parse(&to_toml(&file)) {
            Ok(again) if again == file => {}
            Ok(_) => failures.push(format!(
                "{stem}: parse(to_toml(file)) differs from the file"
            )),
            Err(error) => failures.push(format!(
                "{stem}: to_toml output does not parse: {}",
                error.one_line(&path)
            )),
        }
    }
    fail_if_any("rule files", &failures);
}

/// The two documents `rules/` holds beside the rule files.
const DOCUMENTS: [&str; 2] = ["README.md", "LIBRARY.md"];

/// Checks a listing of `rules/` for anything that does not belong there. An entry of the
/// listing is a name and whether it is a file. What belongs: `<stem>.toml` for each of
/// `stems`, as a file and with the extension in lower case, and the two [`DOCUMENTS`].
/// Anything else is a failure: a subdirectory, a file of another kind, a `.TOML`.
///
/// A hidden name (a leading dot) is passed over, as [`rule_file_stems`] passes it over,
/// unless its extension is `toml`; then it is a rule file nobody listed, and fails.
fn directory_failures(listing: &[(String, bool)], stems: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (name, is_file) in listing {
        let extension_is_toml = Path::new(name)
            .extension()
            .is_some_and(|extension| extension == "toml");
        if name.starts_with('.') && !extension_is_toml {
            continue;
        }
        if !is_file {
            failures.push(format!("{name}: not a file"));
        } else if let Some(stem) = name.strip_suffix(".toml") {
            if !stems.contains(&stem) {
                failures.push(format!(
                    "{name}: a rule file with no row in TARGETS (and not {SAMPLE:?})"
                ));
            }
        } else if !DOCUMENTS.contains(&name.as_str()) {
            failures.push(format!(
                "{name}: neither a `.toml` rule file nor one of {DOCUMENTS:?}"
            ));
        }
    }
    failures.sort();
    failures
}

#[test]
fn the_directory_check_rejects_strays() {
    let stems = ["frost", "sample"];
    let listing = |names: &[(&str, bool)]| -> Vec<(String, bool)> {
        names
            .iter()
            .map(|&(name, is_file)| (name.to_owned(), is_file))
            .collect()
    };
    let good = listing(&[
        ("frost.toml", true),
        ("sample.toml", true),
        ("README.md", true),
        ("LIBRARY.md", true),
        (".DS_Store", true),
        (".cache", false),
    ]);
    assert_eq!(directory_failures(&good, &stems), Vec::<String>::new());

    let strays = listing(&[
        ("frost.toml", true),
        ("notes.txt", true),
        ("stray.TOML", true),
        ("frost.Toml", true),
        ("sub", false),
        ("herds.toml", false),
        ("stray.toml", true),
        (".hidden.toml", true),
        ("readme.md", true),
        ("LIBRARY.md.bak", true),
        ("frost", true),
    ]);
    assert_eq!(
        directory_failures(&strays, &stems),
        [
            ".hidden.toml: a rule file with no row in TARGETS (and not \"sample\")",
            "LIBRARY.md.bak: neither a `.toml` rule file nor one of [\"README.md\", \"LIBRARY.md\"]",
            "frost.Toml: neither a `.toml` rule file nor one of [\"README.md\", \"LIBRARY.md\"]",
            "frost: neither a `.toml` rule file nor one of [\"README.md\", \"LIBRARY.md\"]",
            "herds.toml: not a file",
            "notes.txt: neither a `.toml` rule file nor one of [\"README.md\", \"LIBRARY.md\"]",
            "readme.md: neither a `.toml` rule file nor one of [\"README.md\", \"LIBRARY.md\"]",
            "stray.TOML: neither a `.toml` rule file nor one of [\"README.md\", \"LIBRARY.md\"]",
            "stray.toml: a rule file with no row in TARGETS (and not \"sample\")",
            "sub: not a file",
        ]
    );
}

#[test]
fn the_split_check_rejects_a_dynamic_entry_in_the_static_table() {
    let none = Vec::<String>::new();
    assert_eq!(split_failures(&["frost", "herds"], &[]), none);
    assert_eq!(split_failures(&["frost", "herds"], &["cycle"]), none);
    assert_eq!(
        split_failures(&["frost", "cycle"], &["cycle"]),
        [
            "cycle: has a row in TARGETS, but rules/cycle.toml has a [conversion] or an \
             [energy] table: it is a dynamic entry, and its row belongs in DYNAMIC in \
             crates/runner/tests/dynamic_library.rs"
        ]
    );
    assert_eq!(
        split_failures(&["frost"], &["sample"]),
        [
            "sample: rules/sample.toml has a [conversion] or an [energy] table; the format \
             sample is static"
        ]
    );
}

/// A rule file of format 3 with an `[energy]` table and no `[conversion]` table: three
/// colours, each turning into the next when its energy runs out.
const ENERGY_ALONE: &str = r#"format = 3
name = "timers"
description = "A file of the rule library's own tests."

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

[energy]
initial = [2.0, 2.0, 2.0]
drain = [1.0, 1.0, 1.0]
starve_to = [1, 2, 0]
"#;

#[test]
fn a_rule_file_is_dynamic_when_it_has_conversions_or_energy() {
    // Energy alone: no conversions, and still not this table's to run.
    let timers = parse(ENERGY_ALONE).expect("the energy file loads");
    assert!(timers.rules.conversions().is_none() && timers.rules.energy().is_some());
    assert!(is_dynamic(&timers));

    // The same file without its table is static.
    let plain = RuleFile {
        rules: timers.rules.with_energy(None).unwrap(),
        ..timers
    };
    assert!(!is_dynamic(&plain));

    // In `rules/`: the sample is static, and `cycle` is dynamic by its conversions alone.
    assert!(!is_dynamic(&load(&rule_path(SAMPLE)).unwrap()));
    let cycle = load(&rule_path("cycle")).unwrap();
    assert!(cycle.rules.conversions().is_some() && cycle.rules.energy().is_none());
    assert!(is_dynamic(&cycle));
    assert!(dynamic_stems().contains(&"cycle".to_owned()));
    assert!(!dynamic_stems().contains(&SAMPLE.to_owned()));
}

#[test]
fn the_directory_and_the_table_agree() {
    let mut expected: Vec<String> = TARGETS
        .iter()
        .map(|target| target.slug.to_owned())
        .chain([SAMPLE.to_owned()])
        .collect();
    expected.sort();

    // The dynamic entries are not this table's: `tests/dynamic_library.rs` requires a row for
    // each. Here they only have to stay out of TARGETS.
    let dynamic = dynamic_stems();
    let dynamic: Vec<&str> = dynamic.iter().map(String::as_str).collect();
    let slugs: Vec<&str> = TARGETS.iter().map(|target| target.slug).collect();
    fail_if_any(
        "the split between TARGETS and DYNAMIC",
        &split_failures(&slugs, &dynamic),
    );

    // Nothing in `rules/` but the rule files of the table, the dynamic entries, the sample
    // and the two documents.
    let dir = rules_dir();
    let listing: Vec<(String, bool)> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("cannot list {}: {error}", dir.display()))
        .map(|entry| {
            let entry = entry.expect("a readable directory entry");
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path().is_file(),
            )
        })
        .collect();
    let stems: Vec<&str> = expected
        .iter()
        .map(String::as_str)
        .chain(dynamic.iter().copied())
        .collect();
    fail_if_any("rules/", &directory_failures(&listing, &stems));

    // Sorted lists, not sets: a slug listed twice in the table fails here too.
    let static_stems: Vec<String> = rule_file_stems()
        .into_iter()
        .filter(|stem| !dynamic.contains(&stem.as_str()))
        .collect();
    assert_eq!(
        static_stems, expected,
        "left: the stems of the rules/*.toml with neither a [conversion] nor an [energy] \
         table; right: the slugs in TARGETS plus {SAMPLE:?}"
    );
}

#[test]
fn there_are_at_least_eight_entries() {
    assert!(
        TARGETS.len() >= 8,
        "the library has {} entries, the milestone needs 8",
        TARGETS.len()
    );
}

/// True when `low` lies above `high` by the factor `ratio`.
///
/// Reading of section 2.3 for the sides a box leaves open:
///
/// - An unbounded upper side is `f64::INFINITY`, which is never below another box's lower
///   bound. So a box that is open above can only be the upper box of a separated pair, never
///   the lower one, which is what "unbounded" means.
/// - An unbounded lower side is 0. A ratio cannot separate anything from 0: `high * ratio <=
///   0` holds only for `high == 0`, where the two ranges share the value 0. So the upper box
///   needs a lower bound above 0, and a box that is open below can only be the lower box of
///   a pair.
fn separated_by_ratio(high: f64, low: f64, ratio: f64) -> bool {
    high.is_finite() && low > 0.0 && high * ratio <= low + BOUND_SLACK
}

/// True when `low` lies at least `gap` above `high`. An unbounded `high` is never below
/// anything, and a `low` of 0 is never above anything.
fn separated_by_gap(high: f64, low: f64, gap: f64) -> bool {
    high.is_finite() && high + gap <= low + BOUND_SLACK
}

/// The metrics on which two boxes are separated, by the rule of section 2.3.
fn separating_metrics(a: &Target, b: &Target) -> Vec<&'static str> {
    let mut metrics = Vec::new();
    if separated_by_ratio(a.speed.1, b.speed.0, SPEED_RATIO)
        || separated_by_ratio(b.speed.1, a.speed.0, SPEED_RATIO)
    {
        metrics.push("mean_speed");
    }
    if separated_by_gap(a.clustered.1, b.clustered.0, CLUSTERED_GAP)
        || separated_by_gap(b.clustered.1, a.clustered.0, CLUSTERED_GAP)
    {
        metrics.push("clustered_fraction");
    }
    if separated_by_ratio(a.clusters.1, b.clusters.0, CLUSTERS_RATIO)
        || separated_by_ratio(b.clusters.1, a.clusters.0, CLUSTERS_RATIO)
    {
        metrics.push("cluster_count");
    }
    metrics
}

fn describe_box(target: &Target) -> String {
    format!(
        "S {}..{}, C {}..{}, N {}..{}",
        target.speed.0,
        target.speed.1,
        target.clustered.0,
        target.clustered.1,
        target.clusters.0,
        target.clusters.1
    )
}

#[test]
fn boxes_are_pairwise_distinct() {
    let mut failures = Vec::new();

    // A box must be a real range before separation means anything.
    for target in TARGETS {
        for (metric, (low, high)) in [
            ("mean_speed", target.speed),
            ("clustered_fraction", target.clustered),
            ("cluster_count", target.clusters),
        ] {
            let is_range = low.is_finite() && low >= 0.0 && high >= low;
            if !is_range {
                failures.push(format!(
                    "{}: {metric} bounds {low}..{high} are not a range",
                    target.slug
                ));
            }
        }
        if target.clustered.1.is_finite() && target.clustered.1 > 1.0 {
            failures.push(format!(
                "{}: clustered_fraction upper bound {} is above 1",
                target.slug, target.clustered.1
            ));
        }
    }

    for (index, a) in TARGETS.iter().enumerate() {
        for b in &TARGETS[index + 1..] {
            if separating_metrics(a, b).is_empty() {
                failures.push(format!(
                    "{} ({}) and {} ({}) are not separated on any metric",
                    a.slug,
                    describe_box(a),
                    b.slug,
                    describe_box(b)
                ));
            }
        }
    }
    fail_if_any("boxes", &failures);
}

#[test]
fn the_separation_rule_handles_open_sides() {
    // The thresholds of section 2.3, at and just inside the limit.
    assert!(separated_by_ratio(16.0, 24.0, SPEED_RATIO));
    assert!(!separated_by_ratio(16.0, 23.9, SPEED_RATIO));
    assert!(separated_by_ratio(10.0, 20.0, CLUSTERS_RATIO));
    assert!(!separated_by_ratio(10.0, 19.9, CLUSTERS_RATIO));
    assert!(separated_by_gap(0.25, 0.35, CLUSTERED_GAP));
    assert!(separated_by_gap(0.50, 0.60, CLUSTERED_GAP));
    assert!(!separated_by_gap(0.25, 0.34, CLUSTERED_GAP));

    // An open upper side is never below another box.
    assert!(!separated_by_ratio(f64::INFINITY, 100.0, SPEED_RATIO));
    assert!(!separated_by_ratio(
        f64::INFINITY,
        f64::INFINITY,
        SPEED_RATIO
    ));
    assert!(!separated_by_gap(f64::INFINITY, 1.0, CLUSTERED_GAP));
    // An open lower side is never above another box, not even above a box pinned at 0.
    assert!(!separated_by_ratio(3.0, 0.0, SPEED_RATIO));
    assert!(!separated_by_ratio(0.0, 0.0, SPEED_RATIO));
    assert!(!separated_by_gap(0.0, 0.0, CLUSTERED_GAP));

    // Two boxes open on every side are not distinct; two that differ on one metric are.
    let open = |slug| Target {
        slug,
        speed: ANY,
        clustered: ANY,
        clusters: ANY,
    };
    assert!(separating_metrics(&open("a"), &open("b")).is_empty());
    let few = Target {
        clusters: at_most(10.0),
        ..open("few")
    };
    let many = Target {
        clusters: at_least(25.0),
        ..open("many")
    };
    assert_eq!(separating_metrics(&few, &many), ["cluster_count"]);
    assert_eq!(separating_metrics(&many, &few), ["cluster_count"]);
    assert!(separating_metrics(&few, &open("b")).is_empty());
}

/// The text of each `## ` heading in a Markdown document, outside fenced code blocks.
fn level_two_headings(markdown: &str) -> Vec<&str> {
    let mut headings = Vec::new();
    let mut in_fence = false;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence && let Some(text) = line.strip_prefix("## ") {
            headings.push(text.trim());
        }
    }
    headings
}

/// The rule file a heading names, if it names one.
///
/// Reading of section 2.7: a heading names a rule file when its text, without code quotes,
/// a `rules/` prefix or a `.toml` suffix, is the stem of a file in `rules/` or the slug of an
/// entry, or when it ends in `.toml` at all. Any other heading ("Metric gaps", "How to read
/// this") is prose and is not checked.
fn rule_file_named_by(heading: &str, known: &BTreeSet<&str>) -> Option<String> {
    let text = heading.trim().trim_matches('`').trim();
    let text = text.strip_prefix("rules/").unwrap_or(text);
    match text.strip_suffix(".toml") {
        Some(stem) => Some(stem.to_owned()),
        None => known.contains(text).then(|| text.to_owned()),
    }
}

/// Checks an index against the entries: one `## <slug>` heading per entry, and no other
/// heading that names a rule file. `known` is every name a heading could mean a file by.
/// `slugs` are the entries of both kinds: the rows of [`TARGETS`] and the dynamic entries.
fn index_failures(markdown: &str, slugs: &[&str], known: &BTreeSet<&str>) -> Vec<String> {
    let named: Vec<String> = level_two_headings(markdown)
        .into_iter()
        .filter_map(|heading| rule_file_named_by(heading, known))
        .collect();

    let mut failures = Vec::new();
    for slug in slugs {
        match named.iter().filter(|name| name == slug).count() {
            1 => {}
            0 => failures.push(format!("{slug}: no `## {slug}` heading")),
            count => failures.push(format!("{slug}: {count} `## {slug}` headings")),
        }
    }
    let extra: BTreeSet<&String> = named
        .iter()
        .filter(|name| !slugs.contains(&name.as_str()))
        .collect();
    for name in extra {
        failures.push(format!(
            "{name}: has a `## ` heading but is not an entry (a row in TARGETS, or a dynamic \
             rule file)"
        ));
    }
    failures
}

#[test]
fn the_index_check_reads_headings() {
    let slugs = ["frost", "hot-gas"];
    let known = BTreeSet::from(["frost", "hot-gas", "sample", "stray"]);
    let good = "# Library\n\n## How to read this\n\n## frost\n\ntext\n\n## `hot-gas`\n\n\
                ```\n## sample\n```\n\n### sample\n\n## Metric gaps\n";
    assert_eq!(index_failures(good, &slugs, &known), Vec::<String>::new());

    let missing = "## frost\n";
    assert_eq!(
        index_failures(missing, &slugs, &known),
        ["hot-gas: no `## hot-gas` heading"]
    );
    let twice = "## frost\n## hot-gas\n## rules/frost.toml\n";
    assert_eq!(
        index_failures(twice, &slugs, &known),
        ["frost: 2 `## frost` headings"]
    );
    let extra = "## frost\n## hot-gas\n## sample\n## stray\n## gone.toml\n";
    assert_eq!(
        index_failures(extra, &slugs, &known),
        [
            "gone: has a `## ` heading but is not an entry (a row in TARGETS, or a dynamic rule \
             file)",
            "sample: has a `## ` heading but is not an entry (a row in TARGETS, or a dynamic \
             rule file)",
            "stray: has a `## ` heading but is not an entry (a row in TARGETS, or a dynamic rule \
             file)",
        ]
    );
}

#[test]
fn the_index_lists_exactly_the_entries() {
    let path = rules_dir().join("LIBRARY.md");
    let markdown = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));

    // An entry of either kind has its section: the static ones and the dynamic ones.
    let dynamic = dynamic_stems();
    let slugs: Vec<&str> = TARGETS
        .iter()
        .map(|target| target.slug)
        .chain(dynamic.iter().map(String::as_str))
        .collect();
    let stems = rule_file_stems();
    let known: BTreeSet<&str> = stems
        .iter()
        .map(String::as_str)
        .chain(slugs.iter().copied())
        .collect();
    fail_if_any(
        "rules/LIBRARY.md",
        &index_failures(&markdown, &slugs, &known),
    );
}

/// Rule 5 of the stability rules (see the header): the late / standard ratio of each figure
/// the rule applies to, and `None` where it does not apply.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drift {
    /// `mean_speed.mean` of the late run over that of the standard run.
    speed: Option<f64>,
    /// `cluster_count.mean` of the late run over that of the standard run.
    clusters: Option<f64>,
}

/// The rule 5 ratios for the means of a standard and a late run.
///
/// The speed ratio is taken when either speed is above [`REST_SPEED`], the count ratio when
/// either count is at least [`DRIFT_MIN_CLUSTERS`]. A standard value of 0 under a late value
/// that applies gives an infinite ratio, which is outside the allowed range.
fn drift(standard_speed: f64, late_speed: f64, standard_count: f64, late_count: f64) -> Drift {
    let speed_applies = standard_speed > REST_SPEED || late_speed > REST_SPEED;
    let count_applies = standard_count >= DRIFT_MIN_CLUSTERS || late_count >= DRIFT_MIN_CLUSTERS;
    Drift {
        speed: speed_applies.then(|| late_speed / standard_speed),
        clusters: count_applies.then(|| late_count / standard_count),
    }
}

/// True when a rule 5 ratio is allowed: absent, or within `1 / MAX_DRIFT_RATIO` to
/// `MAX_DRIFT_RATIO` inclusive. A NaN is not allowed.
fn steady(ratio: Option<f64>) -> bool {
    ratio.is_none_or(|ratio| (1.0 / MAX_DRIFT_RATIO..=MAX_DRIFT_RATIO).contains(&ratio))
}

#[test]
fn the_drift_rule_rejects_crawlers_and_accepts_a_steady_pair() {
    // `crawlers`, the rejected target the rule was written for: both parts apply and fail.
    let crawlers = drift(6.72, 11.08, 33.9, 24.5);
    let speed = crawlers.speed.expect("the speed part applies");
    let clusters = crawlers.clusters.expect("the count part applies");
    assert!((speed - 1.649).abs() < 0.001, "speed ratio {speed}");
    assert!((clusters - 0.723).abs() < 0.001, "count ratio {clusters}");
    assert!(!steady(crawlers.speed));
    assert!(!steady(crawlers.clusters));

    // `herds`: both parts apply and pass.
    let herds = drift(42.26, 42.18, 20.59, 20.65);
    assert!(herds.speed.is_some() && herds.clusters.is_some());
    assert!(steady(herds.speed));
    assert!(steady(herds.clusters));

    // `frost`: at rest with no clusters, so neither part applies, although its speed falls to
    // a seventeenth and its count ratio would be 0 / 0.
    let frost = drift(0.53, 0.03, 0.0, 0.0);
    assert_eq!(
        frost,
        Drift {
            speed: None,
            clusters: None
        }
    );
    assert!(steady(frost.speed) && steady(frost.clusters));

    // `hot-gas`: the speed part applies and passes; a count below 1 is not compared.
    let hot_gas = drift(139.9, 140.1, 0.22, 0.28);
    assert!(hot_gas.speed.is_some());
    assert!(steady(hot_gas.speed));
    assert_eq!(hot_gas.clusters, None);

    // The floors: speed applies strictly above the at-rest speed, the count from 5 up, and
    // one run over the floor is enough.
    assert_eq!(drift(3.0, 3.0, 4.9, 4.9).speed, None);
    assert_eq!(drift(3.0, 3.0, 4.9, 4.9).clusters, None);
    assert!(drift(1.0, 3.1, 0.0, 0.0).speed.is_some());
    assert!(drift(3.1, 1.0, 0.0, 0.0).speed.is_some());
    assert!(drift(0.0, 0.0, 5.0, 4.0).clusters.is_some());
    assert!(drift(0.0, 0.0, 4.0, 5.0).clusters.is_some());

    // The limits are inclusive on both sides, and anything beyond them fails.
    assert!(steady(drift(4.0, 5.0, 4.0, 5.0).speed));
    assert!(steady(drift(4.0, 5.0, 4.0, 5.0).clusters));
    assert!(steady(drift(5.0, 4.0, 5.0, 4.0).speed));
    assert!(steady(drift(5.0, 4.0, 5.0, 4.0).clusters));
    assert!(!steady(drift(4.0, 5.01, 0.0, 0.0).speed));
    assert!(!steady(drift(5.01, 4.0, 0.0, 0.0).speed));
    // Something out of nothing is drift: the ratio is infinite, or NaN, and neither passes.
    assert!(!steady(drift(0.0, 10.0, 0.0, 10.0).speed));
    assert!(!steady(drift(0.0, 10.0, 0.0, 10.0).clusters));
    assert!(!steady(drift(10.0, 0.0, 10.0, 0.0).clusters));
    assert!(!steady(Some(f64::NAN)));
}

// ---------------------------------------------------------------------------------------------
// Full-size tests
// ---------------------------------------------------------------------------------------------

/// One of the named runs of section 2.1, or the spawn run of rule 4. Everything not listed
/// is the runner's default, including the cluster definition.
struct RunSpec {
    name: &'static str,
    seeds: std::ops::RangeInclusive<u64>,
    steps: u64,
    burn_in: u64,
}

/// `--seeds 1-8 --steps 0`: the spawn alone.
const SPAWN: RunSpec = RunSpec {
    name: "spawn",
    seeds: 1..=8,
    steps: 0,
    burn_in: 0,
};
/// `--seeds 1-8`.
const STANDARD: RunSpec = RunSpec {
    name: "standard",
    seeds: 1..=8,
    steps: 2000,
    burn_in: 1000,
};
/// `--seeds 1-8 --steps 8000 --burn-in 7000`.
const LATE: RunSpec = RunSpec {
    name: "late",
    seeds: 1..=8,
    steps: 8000,
    burn_in: 7000,
};
/// `--seeds 101-108`: seeds no designer tuned on.
const HELD_OUT: RunSpec = RunSpec {
    name: "held-out",
    seeds: 101..=108,
    steps: 2000,
    burn_in: 1000,
};

/// The slug of the entry [`HERDS_UNSEEN_LATE`] is run for.
const HERDS: &str = "herds";

/// `--seeds 401-408 --steps 8000 --burn-in 7000`: the late run on seeds nobody tuned on, for
/// `herds` alone.
///
/// Why these seeds: they are where the first `herds` file was caught. It passed the standard,
/// late and held-out runs, and on these eight seeds a fast train formed late in the run and
/// took the mean speed to 85.8 against the box's ceiling of 65 (and the spread across seeds to
/// 0.298 of the mean against rule 2's 0.2). About 1 unseen seed in 25 did the same. The file
/// was retuned in commit `f528929` and has passed here since. The run is kept as a regression
/// test because eight tuning seeds and eight held-out seeds did not show the fault.
const HERDS_UNSEEN_LATE: RunSpec = RunSpec {
    name: "late, seeds 401-408",
    seeds: 401..=408,
    ..LATE
};

/// Every full-size run uses one worker per seed, up to the available cores (see
/// [`run_spec`]), so the full-size tests take turns.
static FULL_SIZE: Mutex<()> = Mutex::new(());

/// Runs `file` as `spec` says, on one worker per seed up to the available cores. The report
/// does not depend on the number of workers.
fn run_spec(file: &RuleFile, spec: &RunSpec) -> Result<Report, String> {
    let seeds: Vec<u64> = spec.seeds.clone().collect();
    let settings = RunSettings {
        // `defaults_for` sizes `jobs` for its own five default seeds, not for these.
        jobs: default_jobs(seeds.len()),
        seeds,
        steps: spec.steps,
        burn_in: spec.burn_in,
        ..RunSettings::defaults_for(&file.rules)
    };
    run(&file.rules, &settings).map_err(|error| error.to_string())
}

/// The figures of one run that the stability rules read: the spread across seeds of each box
/// metric. The checks below take these and not a [`Report`], so the fast tests can feed them
/// made-up numbers.
#[derive(Debug, Clone, Copy)]
struct Figures {
    /// `summary.mean_speed`.
    speed: Spread,
    /// `summary.clustered_fraction`.
    clustered: Spread,
    /// `summary.cluster_count`.
    clusters: Spread,
}

impl Figures {
    fn of(report: &Report) -> Self {
        Self {
            speed: report.summary.mean_speed,
            clustered: report.summary.clustered_fraction,
            clusters: report.summary.cluster_count,
        }
    }
}

/// Appends one line per bound a metric breaks. A NaN is outside every range.
fn check_range(
    failures: &mut Vec<String>,
    slug: &str,
    run_name: &str,
    metric: &str,
    spread: &Spread,
    (low, high): (f64, f64),
) {
    let inside = |value: f64| value >= low && value <= high;
    if !inside(spread.min) {
        failures.push(format!(
            "{slug} | {run_name} | {metric}.min = {} | box {low}..{high}",
            spread.min
        ));
    }
    if !inside(spread.max) {
        failures.push(format!(
            "{slug} | {run_name} | {metric}.max = {} | box {low}..{high}",
            spread.max
        ));
    }
}

/// Rule 1 of section 2.2: every seed's run mean is inside the box.
fn check_in_box(failures: &mut Vec<String>, target: &Target, run_name: &str, figures: &Figures) {
    for (metric, spread, bounds) in [
        ("mean_speed", &figures.speed, target.speed),
        ("clustered_fraction", &figures.clustered, target.clustered),
        ("cluster_count", &figures.clusters, target.clusters),
    ] {
        check_range(failures, target.slug, run_name, metric, spread, bounds);
    }
}

/// Rule 2 of section 2.2: speed differs little between seeds, unless the entry is at rest.
fn check_speed_spread(failures: &mut Vec<String>, slug: &str, run_name: &str, speed: &Spread) {
    let limit = MAX_SPEED_SPREAD * speed.mean;
    let steady = speed.std <= limit;
    let at_rest = speed.max <= REST_SPEED;
    if !(steady || at_rest) {
        failures.push(format!(
            "{slug} | {run_name} | mean_speed.std = {} | at most {MAX_SPEED_SPREAD} * mean = \
             {limit} (or mean_speed.max = {} at most {REST_SPEED})",
            speed.std, speed.max
        ));
    }
}

/// Rule 3 of section 2.2: the speed is set by the rules and not by the clamp. `max_speed` is
/// the file's.
fn check_speed_cap(
    failures: &mut Vec<String>,
    slug: &str,
    run_name: &str,
    max_speed: f64,
    speed: &Spread,
) {
    let limit = MAX_SHARE_OF_SPEED_CAP * max_speed;
    let fastest = speed.max;
    let below_cap = fastest <= limit;
    if !below_cap {
        failures.push(format!(
            "{slug} | {run_name} | mean_speed.max = {fastest} | at most \
             {MAX_SHARE_OF_SPEED_CAP} * max_speed = {limit}"
        ));
    }
}

/// Rule 4 of section 2.2: the spawn alone does not read as clustered.
fn check_spawn(failures: &mut Vec<String>, slug: &str, run_name: &str, clustered: &Spread) {
    let clustered = clustered.max;
    let unclustered = clustered <= MAX_SPAWN_CLUSTERED;
    if !unclustered {
        failures.push(format!(
            "{slug} | {run_name} | clustered_fraction.max = {clustered} | at most \
             {MAX_SPAWN_CLUSTERED} at the spawn"
        ));
    }
}

/// Rule 5 (see the header): no drift between the standard and the late run. Returns the
/// ratios for the drift table.
fn check_drift(
    failures: &mut Vec<String>,
    slug: &str,
    standard: &Figures,
    late: &Figures,
) -> Drift {
    let speeds = (standard.speed.mean, late.speed.mean);
    let counts = (standard.clusters.mean, late.clusters.mean);
    let ratios = drift(speeds.0, speeds.1, counts.0, counts.1);
    for (metric, ratio, (before, after)) in [
        ("mean_speed", ratios.speed, speeds),
        ("cluster_count", ratios.clusters, counts),
    ] {
        if !steady(ratio) {
            failures.push(format!(
                "{slug} | late / standard | {metric}.mean ratio = {} ({after} / {before}) | \
                 within {}..{MAX_DRIFT_RATIO}",
                ratio.unwrap_or(f64::NAN),
                1.0 / MAX_DRIFT_RATIO
            ));
        }
    }
    ratios
}

/// Rules 1 to 4 for one run of one entry, the only place they are applied: the spawn run
/// (no steps) answers to rule 4 alone, and every stepped run (standard, late and held-out)
/// to rules 1, 2 and 3. `max_speed` is the file's.
fn check_run(
    failures: &mut Vec<String>,
    target: &Target,
    max_speed: f64,
    spec: &RunSpec,
    figures: &Figures,
) {
    if spec.steps == 0 {
        check_spawn(failures, target.slug, spec.name, &figures.clustered);
    } else {
        check_in_box(failures, target, spec.name, figures);
        check_speed_spread(failures, target.slug, spec.name, &figures.speed);
        check_speed_cap(failures, target.slug, spec.name, max_speed, &figures.speed);
    }
}

const DRIFT_TABLE_HEADER: &str = "\
| Entry | mean_speed late / standard | cluster_count late / standard |
|---|---|---|";

/// One Markdown row of rule 5 ratios, with a dash where a part of the rule does not apply.
fn drift_row(slug: &str, ratios: Drift) -> String {
    let cell = |ratio: Option<f64>| ratio.map_or_else(|| "-".to_owned(), |r| format!("{r:.3}"));
    format!(
        "| `{slug}` | {} | {} |",
        cell(ratios.speed),
        cell(ratios.clusters)
    )
}

const TABLE_HEADER: &str = "\
| Entry | Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|---|";

/// One Markdown row of figures: the lowest and highest per-seed run mean of the three box
/// metrics, then the mean across seeds of the two recorded ones.
fn table_row(slug: &str, run_name: &str, report: &Report) -> String {
    let summary = &report.summary;
    format!(
        "| `{slug}` | {run_name} | {:.3} to {:.3} | {:.3} to {:.3} | {:.1} to {:.1} | {:.3} | {:.1} |",
        summary.mean_speed.min,
        summary.mean_speed.max,
        summary.clustered_fraction.min,
        summary.clustered_fraction.max,
        summary.cluster_count.min,
        summary.cluster_count.max,
        summary.largest_cluster_fraction.mean,
        summary.mean_cluster_size.mean,
    )
}

/// Runs every entry through `specs`, one run at a time, prints the table of figures and
/// panics with every failure [`check_run`] collects.
///
/// When `specs` holds both the standard and the late run, rule 5 is checked between them and
/// a second table of its ratios is printed.
fn run_library(title: &str, specs: &[&RunSpec]) {
    let _turn = FULL_SIZE.lock().unwrap_or_else(PoisonError::into_inner);

    let mut failures = Vec::new();
    let mut table = String::from(TABLE_HEADER);
    let mut drift_table = String::new();
    for target in TARGETS {
        let path = rule_path(target.slug);
        let file = match load(&path) {
            Ok(file) => file,
            Err(error) => {
                failures.push(format!(
                    "{} | all runs | does not load | {}",
                    target.slug,
                    error.one_line(&path)
                ));
                continue;
            }
        };
        let max_speed = f64::from(file.rules.params().max_speed);
        let mut standard = None;
        let mut late = None;
        for spec in specs {
            eprintln!(
                "rule_library: {title}: running {} {}",
                target.slug, spec.name
            );
            match run_spec(&file, spec) {
                Ok(report) => {
                    write!(table, "\n{}", table_row(target.slug, spec.name, &report))
                        .expect("writing to a String");
                    let figures = Figures::of(&report);
                    check_run(&mut failures, target, max_speed, spec, &figures);
                    if spec.name == STANDARD.name {
                        standard = Some(figures);
                    } else if spec.name == LATE.name {
                        late = Some(figures);
                    }
                }
                Err(error) => failures.push(format!(
                    "{} | {} | the run failed | {error}",
                    target.slug, spec.name
                )),
            }
        }
        // A run that failed is already a failure above; rule 5 needs both.
        if let (Some(standard), Some(late)) = (&standard, &late) {
            let ratios = check_drift(&mut failures, target.slug, standard, late);
            write!(drift_table, "\n{}", drift_row(target.slug, ratios))
                .expect("writing to a String");
        }
    }

    println!("\n{title}\n\n{table}\n");
    if !drift_table.is_empty() {
        println!(
            "Drift between the standard and the late run (rule 5; a dash where it does not \
             apply)\n\n{DRIFT_TABLE_HEADER}{drift_table}\n"
        );
    }
    if !failures.is_empty() {
        println!(
            "{title}: {} failure(s)\nentry | run | value | bound\n{}\n",
            failures.len(),
            failures.join("\n")
        );
    }
    fail_if_any(&format!("{title} (entry | run | value | bound)"), &failures);
}

#[test]
#[ignore = "full size: steps every entry for 8 seeds, spawn, standard and late; minutes on one core per seed"]
fn entries_stay_in_their_boxes() {
    run_library(
        "Spawn, standard and late runs (seeds 1-8)",
        &[&SPAWN, &STANDARD, &LATE],
    );
}

#[test]
#[ignore = "full size: steps every entry for 8 held-out seeds; a minute or more on one core per seed"]
fn entries_stay_in_their_boxes_on_held_out_seeds() {
    run_library("Held-out run (seeds 101-108)", &[&HELD_OUT]);
}

/// The regression test of [`HERDS_UNSEEN_LATE`]: `herds` against its own row of [`TARGETS`],
/// through [`check_run`], so rules 1 to 3 apply as they do to the late run, a NaN fails, and
/// a change to the box reaches this test.
#[test]
#[ignore = "full size: steps herds for 8,000 steps on seeds 401-408; about a minute of 8 cores"]
fn herds_stays_in_its_box_in_the_late_run_on_unseen_seeds() {
    let _turn = FULL_SIZE.lock().unwrap_or_else(PoisonError::into_inner);

    let spec = &HERDS_UNSEEN_LATE;
    let target = TARGETS
        .iter()
        .find(|target| target.slug == HERDS)
        .unwrap_or_else(|| panic!("no {HERDS:?} row in TARGETS"));
    let path = rule_path(target.slug);
    let file = load(&path).unwrap_or_else(|error| panic!("{}", error.one_line(&path)));
    let max_speed = f64::from(file.rules.params().max_speed);

    eprintln!("rule_library: running {} {}", target.slug, spec.name);
    let report = run_spec(&file, spec).unwrap_or_else(|error| {
        panic!("{} | {} | the run failed | {error}", target.slug, spec.name)
    });
    let title = format!("{} on unseen seeds ({})", target.slug, spec.name);
    println!(
        "\n{title}\n\n{TABLE_HEADER}\n{}\n",
        table_row(target.slug, spec.name, &report)
    );

    let mut failures = Vec::new();
    check_run(
        &mut failures,
        target,
        max_speed,
        spec,
        &Figures::of(&report),
    );
    fail_if_any(&format!("{title} (entry | run | value | bound)"), &failures);
}

// ---------------------------------------------------------------------------------------------
// Fast tests of the stability checks, on made-up figures
// ---------------------------------------------------------------------------------------------

/// A spread with the given lowest and highest per-seed mean, and a mean and deviation that
/// break nothing: the mean is halfway and the deviation is 0.
fn spread(min: f64, max: f64) -> Spread {
    Spread {
        mean: f64::midpoint(min, max),
        std: 0.0,
        min,
        max,
    }
}

/// A box bounded on every side, so each bound can be broken in turn.
const BOXED: Target = Target {
    slug: "boxed",
    speed: (25.0, 65.0),
    clustered: (0.60, 0.90),
    clusters: (5.0, 50.0),
};

/// The `max_speed` of the made-up file `BOXED` stands for.
const BOXED_MAX_SPEED: f64 = 200.0;

/// Figures well inside `BOXED` that break no rule.
fn inside() -> Figures {
    Figures {
        speed: Spread {
            mean: 40.0,
            std: 2.0,
            min: 36.0,
            max: 44.0,
        },
        clustered: spread(0.70, 0.80),
        clusters: spread(18.0, 22.0),
    }
}

/// The failures [`check_run`] reports for `BOXED`.
fn boxed_failures(spec: &RunSpec, max_speed: f64, figures: &Figures) -> Vec<String> {
    let mut failures = Vec::new();
    check_run(&mut failures, &BOXED, max_speed, spec, figures);
    failures
}

/// Asserts that there is exactly one failure and that it starts with `start`.
#[track_caller]
fn assert_one_failure(failures: &[String], start: &str) {
    assert!(
        failures.len() == 1 && failures[0].starts_with(start),
        "expected one failure starting {start:?}, got {failures:?}"
    );
}

#[test]
fn the_limits_are_those_of_the_design() {
    // Section 2.2 and the header. A changed limit must be changed here and in the design.
    assert_eq!(MAX_SPEED_SPREAD.to_string(), "0.2");
    assert_eq!(REST_SPEED.to_string(), "3");
    assert_eq!(MAX_SHARE_OF_SPEED_CAP.to_string(), "0.9");
    assert_eq!(MAX_SPAWN_CLUSTERED.to_string(), "0.05");
    assert_eq!(MAX_DRIFT_RATIO.to_string(), "1.25");
    assert_eq!(DRIFT_MIN_CLUSTERS.to_string(), "5");
}

#[test]
fn the_runs_are_those_of_the_design() {
    // Section 2.1, and the spawn run of rule 4.
    let settings = |spec: &RunSpec| {
        (
            spec.name,
            spec.seeds.clone().collect::<Vec<u64>>(),
            spec.steps,
            spec.burn_in,
        )
    };
    let tuning: Vec<u64> = (1..=8).collect();
    assert_eq!(settings(&SPAWN), ("spawn", tuning.clone(), 0, 0));
    assert_eq!(
        settings(&STANDARD),
        ("standard", tuning.clone(), 2000, 1000)
    );
    assert_eq!(settings(&LATE), ("late", tuning, 8000, 7000));
    assert_eq!(
        settings(&HELD_OUT),
        ("held-out", (101..=108).collect(), 2000, 1000)
    );
}

#[test]
fn the_unseen_late_run_is_the_late_run_on_other_seeds() {
    // The same steps and burn-in as the late run, so `check_run` applies rules 1 to 3 to it.
    assert_eq!(
        (HERDS_UNSEEN_LATE.steps, HERDS_UNSEEN_LATE.burn_in),
        (LATE.steps, LATE.burn_in)
    );
    assert_eq!(
        HERDS_UNSEEN_LATE.seeds.clone().collect::<Vec<u64>>(),
        (401..=408).collect::<Vec<u64>>()
    );
    // Seeds no named run uses.
    for other in [&SPAWN, &STANDARD, &LATE, &HELD_OUT] {
        assert!(
            HERDS_UNSEEN_LATE
                .seeds
                .clone()
                .all(|seed| !other.seeds.contains(&seed)),
            "the unseen late run shares a seed with the {} run",
            other.name
        );
    }
    // The entry it is run for has a box.
    assert!(
        TARGETS.iter().any(|target| target.slug == HERDS),
        "no {HERDS:?} row in TARGETS"
    );
}

#[test]
fn held_out_seeds_are_not_tuning_seeds() {
    assert!(!HELD_OUT.seeds.is_empty(), "no held-out seeds");
    for tuned_on in [&SPAWN, &STANDARD, &LATE] {
        let shared: Vec<u64> = HELD_OUT
            .seeds
            .clone()
            .filter(|seed| tuned_on.seeds.contains(seed))
            .collect();
        assert!(
            shared.is_empty(),
            "the held-out run shares seeds {shared:?} with the {} run",
            tuned_on.name
        );
    }
}

#[test]
fn the_range_check_is_inclusive_and_names_the_broken_side() {
    let check = |min: f64, max: f64, bounds: (f64, f64)| {
        let mut failures = Vec::new();
        check_range(
            &mut failures,
            "e",
            "run",
            "metric",
            &spread(min, max),
            bounds,
        );
        failures
    };
    let none = Vec::<String>::new();

    // On the bounds and between them.
    assert_eq!(check(25.0, 65.0, (25.0, 65.0)), none);
    assert_eq!(check(30.0, 60.0, (25.0, 65.0)), none);
    // Just outside, one side at a time and then both.
    assert_eq!(
        check(24.99, 65.0, (25.0, 65.0)),
        ["e | run | metric.min = 24.99 | box 25..65"]
    );
    assert_eq!(
        check(25.0, 65.01, (25.0, 65.0)),
        ["e | run | metric.max = 65.01 | box 25..65"]
    );
    assert_eq!(
        check(10.0, 70.0, (25.0, 65.0)),
        [
            "e | run | metric.min = 10 | box 25..65",
            "e | run | metric.max = 70 | box 25..65"
        ]
    );
    // All seeds on one side of the box break both ends.
    assert_eq!(check(70.0, 80.0, (25.0, 65.0)).len(), 2);
    assert_eq!(check(1.0, 2.0, (25.0, 65.0)).len(), 2);

    // Open sides: nothing is too high for one, and 0 is not too low for the other.
    assert_eq!(check(100.0, 1e12, at_least(100.0)), none);
    assert_eq!(check(99.9, 1e12, at_least(100.0)).len(), 1);
    assert_eq!(check(0.0, 0.02, at_most(0.02)), none);
    assert_eq!(check(0.0, 0.021, at_most(0.02)).len(), 1);
    assert_eq!(check(0.0, 1e12, ANY), none);
    // A NaN is outside every range, an open one too.
    assert_eq!(check(f64::NAN, f64::NAN, ANY).len(), 2);
}

#[test]
fn the_speed_spread_check_allows_a_fifth_of_the_mean_or_rest() {
    let check = |mean: f64, std: f64, max: f64| {
        let speed = Spread {
            mean,
            std,
            min: 0.0,
            max,
        };
        let mut failures = Vec::new();
        check_speed_spread(&mut failures, "e", "run", &speed);
        failures
    };
    let none = Vec::<String>::new();

    // A deviation of 0.2 of the mean is allowed, more is not.
    assert_eq!(check(40.0, 8.0, 60.0), none);
    assert_eq!(check(40.0, 7.9, 60.0), none);
    assert_one_failure(&check(40.0, 8.1, 60.0), "e | run | mean_speed.std = 8.1 |");
    // The 27% of `sample.toml` and the 65% of the bistable pair fail; 13% passes.
    assert_eq!(check(100.0, 13.0, 130.0), none);
    assert_eq!(check(100.0, 27.0, 130.0).len(), 1);
    assert_eq!(check(100.0, 65.0, 180.0).len(), 1);

    // At rest the ratio is not used: every seed at or below 3, whatever the deviation.
    assert_eq!(check(1.0, 0.9, 3.0), none);
    assert_eq!(check(1.0, 0.9, 3.01).len(), 1);
    // A NaN deviation is not steady.
    assert_eq!(check(40.0, f64::NAN, 60.0).len(), 1);
}

#[test]
fn the_speed_cap_check_allows_nine_tenths_of_max_speed() {
    let check = |max_speed: f64, fastest: f64| {
        let mut failures = Vec::new();
        check_speed_cap(&mut failures, "e", "run", max_speed, &spread(0.0, fastest));
        failures
    };
    let none = Vec::<String>::new();

    assert_eq!(check(200.0, 180.0), none);
    assert_eq!(check(200.0, 179.9), none);
    assert_one_failure(&check(200.0, 180.1), "e | run | mean_speed.max = 180.1 |");
    // The fast 3-colour cycle of the design: 182 against a cap of 200.
    assert_eq!(check(200.0, 182.0).len(), 1);
    // The limit follows the file's cap.
    assert_eq!(check(50.0, 45.0), none);
    assert_eq!(check(50.0, 45.1).len(), 1);
    assert_eq!(check(200.0, f64::NAN).len(), 1);
}

#[test]
fn the_spawn_check_allows_a_twentieth_clustered() {
    let check = |highest: f64| {
        let mut failures = Vec::new();
        check_spawn(&mut failures, "e", "spawn", &spread(0.0, highest));
        failures
    };
    let none = Vec::<String>::new();

    assert_eq!(check(0.0), none);
    assert_eq!(check(0.05), none);
    assert_one_failure(
        &check(0.051),
        "e | spawn | clustered_fraction.max = 0.051 |",
    );
    assert_eq!(check(1.0).len(), 1);
    assert_eq!(check(f64::NAN).len(), 1);
}

#[test]
fn a_stepped_run_answers_to_rules_one_two_and_three() {
    // The held-out run answers to the same three rules as the standard and the late run.
    for spec in [&STANDARD, &LATE, &HELD_OUT] {
        let start = |rest: &str| format!("boxed | {} | {rest}", spec.name);
        let none = Vec::<String>::new();
        assert_eq!(boxed_failures(spec, BOXED_MAX_SPEED, &inside()), none);

        // Rule 1, one bound of the box at a time.
        let mut figures = inside();
        figures.speed.min = 24.9;
        assert_one_failure(
            &boxed_failures(spec, BOXED_MAX_SPEED, &figures),
            &start("mean_speed.min = 24.9 |"),
        );
        let mut figures = inside();
        figures.speed.max = 65.1;
        assert_one_failure(
            &boxed_failures(spec, BOXED_MAX_SPEED, &figures),
            &start("mean_speed.max = 65.1 |"),
        );
        let mut figures = inside();
        figures.clustered.min = 0.59;
        assert_one_failure(
            &boxed_failures(spec, BOXED_MAX_SPEED, &figures),
            &start("clustered_fraction.min = 0.59 |"),
        );
        let mut figures = inside();
        figures.clustered.max = 0.91;
        assert_one_failure(
            &boxed_failures(spec, BOXED_MAX_SPEED, &figures),
            &start("clustered_fraction.max = 0.91 |"),
        );
        let mut figures = inside();
        figures.clusters.min = 4.9;
        assert_one_failure(
            &boxed_failures(spec, BOXED_MAX_SPEED, &figures),
            &start("cluster_count.min = 4.9 |"),
        );
        let mut figures = inside();
        figures.clusters.max = 50.1;
        assert_one_failure(
            &boxed_failures(spec, BOXED_MAX_SPEED, &figures),
            &start("cluster_count.max = 50.1 |"),
        );

        // Rule 2: the deviation of speed, 0.2 of a mean of 40 being 8.
        let mut figures = inside();
        figures.speed.std = 8.0;
        assert_eq!(boxed_failures(spec, BOXED_MAX_SPEED, &figures), none);
        figures.speed.std = 8.1;
        assert_one_failure(
            &boxed_failures(spec, BOXED_MAX_SPEED, &figures),
            &start("mean_speed.std = 8.1 |"),
        );

        // Rule 3: the fastest seed, 44, against 0.9 of the file's cap.
        assert_eq!(boxed_failures(spec, 49.0, &inside()), none);
        assert_one_failure(
            &boxed_failures(spec, 48.0, &inside()),
            &start("mean_speed.max = 44 | at most 0.9 * max_speed"),
        );

        // Rule 4 is the spawn's: a stepped run may be as clustered as its box allows.
        assert!(inside().clustered.max > MAX_SPAWN_CLUSTERED);

        // Every rule broken at once: each reports, none hides another.
        let broken = Figures {
            speed: Spread {
                mean: 60.0,
                std: 30.0,
                min: 10.0,
                max: 190.0,
            },
            clustered: spread(0.1, 0.95),
            clusters: spread(1.0, 60.0),
        };
        let failures = boxed_failures(spec, BOXED_MAX_SPEED, &broken);
        let starts: Vec<&str> = failures
            .iter()
            .map(|failure| {
                let value = failure.find(" = ").expect("a failure names a figure");
                &failure[..value]
            })
            .collect();
        let name = spec.name;
        assert_eq!(
            starts,
            [
                format!("boxed | {name} | mean_speed.min"),
                format!("boxed | {name} | mean_speed.max"),
                format!("boxed | {name} | clustered_fraction.min"),
                format!("boxed | {name} | clustered_fraction.max"),
                format!("boxed | {name} | cluster_count.min"),
                format!("boxed | {name} | cluster_count.max"),
                format!("boxed | {name} | mean_speed.std"),
                format!("boxed | {name} | mean_speed.max"),
            ]
        );
    }
}

#[test]
fn the_spawn_run_answers_to_rule_four_alone() {
    let none = Vec::<String>::new();
    let spawn = |highest: f64| Figures {
        speed: spread(0.0, 0.0),
        clustered: spread(0.0, highest),
        clusters: spread(0.0, 0.0),
    };
    // A spawn is far outside `BOXED` (no speed, nothing clustered) and that is not a failure.
    assert_eq!(boxed_failures(&SPAWN, BOXED_MAX_SPEED, &spawn(0.0)), none);
    assert_eq!(boxed_failures(&SPAWN, BOXED_MAX_SPEED, &spawn(0.05)), none);
    assert_one_failure(
        &boxed_failures(&SPAWN, BOXED_MAX_SPEED, &spawn(0.06)),
        "boxed | spawn | clustered_fraction.max = 0.06 |",
    );
}

#[test]
fn the_drift_check_reports_each_part_that_drifts() {
    let means = |speed: f64, count: f64| Figures {
        speed: Spread {
            mean: speed,
            ..spread(0.0, 0.0)
        },
        clustered: spread(0.0, 0.0),
        clusters: Spread {
            mean: count,
            ..spread(0.0, 0.0)
        },
    };
    let check = |standard: Figures, late: Figures| {
        let mut failures = Vec::new();
        let ratios = check_drift(&mut failures, "e", &standard, &late);
        (failures, ratios)
    };

    // `crawlers`: both parts drift, and the ratios returned are late over standard.
    let (failures, ratios) = check(means(6.72, 33.9), means(11.08, 24.5));
    assert_eq!(ratios, drift(6.72, 11.08, 33.9, 24.5));
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].starts_with("e | late / standard | mean_speed.mean ratio = 1.64"),
        "{failures:?}"
    );
    assert!(
        failures[1].starts_with("e | late / standard | cluster_count.mean ratio = 0.72"),
        "{failures:?}"
    );

    // One part at a time, just beyond the limit of 1.25, and nothing on the limit.
    let (failures, _) = check(means(40.0, 20.0), means(50.1, 20.0));
    assert_one_failure(&failures, "e | late / standard | mean_speed.mean ratio");
    let (failures, _) = check(means(40.0, 20.0), means(40.0, 25.1));
    assert_one_failure(&failures, "e | late / standard | cluster_count.mean ratio");
    let (failures, ratios) = check(means(40.0, 20.0), means(50.0, 25.0));
    assert_eq!(failures, Vec::<String>::new());
    assert_eq!(
        ratios,
        Drift {
            speed: Some(1.25),
            clusters: Some(1.25)
        }
    );

    // `frost`: neither part applies, so a large fall is not drift.
    let (failures, ratios) = check(means(0.53, 0.0), means(0.03, 0.0));
    assert_eq!(failures, Vec::<String>::new());
    assert_eq!(
        ratios,
        Drift {
            speed: None,
            clusters: None
        }
    );
}
