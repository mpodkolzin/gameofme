//! Tests of the dynamic entries of the rule library: the rule files in `rules/` whose rule set
//! has conversions (a `[conversion]` table), so that particles change colour as they run.
//!
//! The specification is `docs/design/07-dynamic-rules.md`: section 6 for the population
//! figures, section 8 ("Done when") for what an entry must show, and task 7 of section 10 for
//! this file. The static entries (no conversions) belong to `tests/rule_library.rs`, whose
//! boxes are ranges of speed and clustering. A dynamic entry is judged on how its colours'
//! populations move instead, so its box is a row of [`DYNAMIC`] here:
//!
//! - **survival**: `summary.population.survival_fraction`, the share of the seeds in which
//!   every colour present at the spawn is present at the last record;
//! - **amplitude**: in every surviving seed, `runs[i].population.min_amplitude`, the smallest
//!   swing in share (`max_share - min_share`) among the colours the conversions act on;
//! - **cycles**: in every surviving seed, `runs[i].population.min_cycles`, the fewest whole
//!   swings among those colours.
//!
//! A seed that did not survive counts against the survival limit and is left out of the other
//! two. A run in which no seed survived fails whatever the survival limit is: the amplitude
//! and cycle limits would otherwise pass with nothing to check.
//!
//! **The split.** Which table an entry belongs to is decided by loading its file and asking
//! `rules.conversions().is_some()`. A dynamic file needs a row in [`DYNAMIC`] and a static
//! file needs a row in `TARGETS` (`tests/rule_library.rs`); the directory test here fails,
//! naming the file, when a dynamic file has no row, when a row names no file, and when a row
//! names a static file. Today `rules/` has one dynamic entry, `cycle`. With an empty table every
//! test that walks it passes and says in its output that there is nothing to run.
//!
//! **The figures are weak in known ways**, and a box built on them inherits every one. They
//! are listed under "Known weaknesses of these definitions" in section 6 of the design; when
//! a box behaves oddly, read that list before changing a limit:
//!
//! - a regular train of sparse spikes (under about 1/17 of the records) reports 0 cycles;
//! - an oscillation on a steady trend reports 0 cycles;
//! - `cycles` undercounts: a window of N whole periods reports N-1 or N-2;
//! - noise wider than the band adds cycles, so a cycle limit means little without an
//!   amplitude limit beside it (the row check here refuses a row that has one without the
//!   other);
//! - `survived` reads the last record and not the last step, and a window with no record in
//!   it gives zeros that read as "nothing swings" (the row check here refuses such a window);
//! - the summary's spreads of `min_amplitude` and `min_cycles` cover all seeds, surviving or
//!   not, which is why this suite reads the per-seed figures and not those spreads.
//!
//! # Adding a dynamic entry
//!
//! The steps a rule-designer follows, in order:
//!
//! 1. Write `rules/<slug>.toml` in format 2 with its `[conversion]` table (the format is in
//!    `rules/README.md`); `name` is the slug, and `description` is not empty.
//! 2. Add a row to [`DYNAMIC`] with [`entry`], using the design's starting limits
//!    (`at_least(0.6)`, `at_least(0.15)`, `at_least(3.0)`) until there are measurements. The
//!    run settings are [`STANDARD_SHAPE`] and the seeds [`TUNING_SEEDS`] and
//!    [`HELD_OUT_SEEDS`] unless the row says otherwise; open question 1 of the design allows
//!    an entry 2,000 particles, written as
//!    `DynamicTarget { shape: RunShape { particles: 2000, ..STANDARD_SHAPE }, ..entry(..) }`.
//! 3. Run the fast tests. The directory check must pass, and the quick check runs the entry
//!    small (see [`quick_shape`]) for about a second:
//!
//!    ```text
//!    cargo test -p gameofme-runner --test dynamic_library
//!    cargo test -p gameofme-runner --test rule_library
//!    ```
//!
//! 4. Tune the file on the tuning seeds only, with the runner or with the full-size check on
//!    those seeds, which prints the figures of every seed:
//!
//!    ```text
//!    cargo run -q --release -p gameofme-runner -- rules/<slug>.toml --seeds 1-20 --steps 6000 --burn-in 1000 --population-every 10
//!    cargo test --release -p gameofme-runner --test dynamic_library -- --ignored --nocapture dynamic_entries_stay_in_their_boxes_on_the_tuning_seeds
//!    ```
//!
//! 5. Set the row's limits from what was measured, then run the held-out check once. Do not
//!    tune the file or the box on the held-out seeds: a file or a limit changed after looking
//!    at them needs fresh held-out seeds in its row.
//!
//!    ```text
//!    cargo test --release -p gameofme-runner --test dynamic_library -- --ignored --nocapture dynamic_entries_stay_in_their_boxes_on_held_out_seeds
//!    ```
//!
//! 6. Add the `## <slug>` section to `rules/LIBRARY.md` with the measured figures
//!    (`tests/rule_library.rs` requires the heading), add the entry's row to
//!    `tests/golden_state.rs` and raise the counts that pin the library's size (that file's
//!    table check, `load_dir_on_the_library_gives_eleven_files_in_name_order` in
//!    `crates/rules/tests/dir_and_save.rs`, and the tests of `crates/app` that list the
//!    library the native host reads: in `host.rs`, `main.rs` and `verifier_m6.rs`).
//!
//! All ignored tests of this file at once, the static control included (see
//! [`static_rule_sets_have_zero_amplitude_under_the_dynamic_run_settings`]):
//!
//! ```text
//! cargo test --release -p gameofme-runner --test dynamic_library -- --ignored --nocapture
//! ```

use std::fmt::Write as _;
use std::fs;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use gameofme_rules::{RuleFile, load_dir, to_toml};
use gameofme_runner::{Report, RunSettings, default_jobs, run};
use gameofme_sim::{Conversion, ConversionSet, Params, RuleSet};

// ---------------------------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------------------------

/// The size and length of a run, and how often the colours are counted.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RunShape {
    /// `--particles`.
    particles: usize,
    /// `--world`.
    world: (f32, f32),
    /// `--steps`.
    steps: u64,
    /// `--burn-in`: the figures are taken over the records from this step on.
    burn_in: u64,
    /// `--population-every`.
    population_every: u64,
}

/// The run of section 8 of the design: 1,000 particles in 1600x900 for 6,000 steps, the
/// figures taken from step 1,000 on over a record every 10 steps.
const STANDARD_SHAPE: RunShape = RunShape {
    particles: 1000,
    world: (1600.0, 900.0),
    steps: 6000,
    burn_in: 1000,
    population_every: 10,
};

/// The 20 seeds an entry and its box are tuned on.
const TUNING_SEEDS: RangeInclusive<u64> = 1..=20;

/// The 20 seeds nobody tunes on: the box is asserted on these once the file and the limits
/// are settled. They start where the static suite's held-out seeds start.
const HELD_OUT_SEEDS: RangeInclusive<u64> = 101..=120;

/// The box of one dynamic entry, with the runs it is checked on.
///
/// A limit is an inclusive `(low, high)` range, as in the static suite. A side left open is
/// 0 below and `f64::INFINITY` above ([`at_least`] gives the usual lower limit).
#[derive(Debug, Clone, PartialEq)]
struct DynamicTarget {
    /// The entry's name: its file is `rules/<slug>.toml` and the file's `name` is the slug.
    slug: &'static str,
    /// The run. [`STANDARD_SHAPE`] unless the entry needs otherwise.
    shape: RunShape,
    /// The seeds the entry and this box were tuned on. [`TUNING_SEEDS`] by default.
    tuning_seeds: RangeInclusive<u64>,
    /// Seeds that were not looked at while tuning. [`HELD_OUT_SEEDS`] by default.
    held_out_seeds: RangeInclusive<u64>,
    /// Bounds on `summary.population.survival_fraction`, over all the seeds of a run.
    survival: (f64, f64),
    /// Bounds on `population.min_amplitude` of every surviving seed.
    min_amplitude: (f64, f64),
    /// Bounds on `population.min_cycles` of every surviving seed.
    min_cycles: (f64, f64),
}

/// A range bounded below only.
const fn at_least(low: f64) -> (f64, f64) {
    (low, f64::INFINITY)
}

/// A row with the standard run and seeds. `survival` is capped at 1, which is all a fraction
/// can be; the other two are as given.
const fn entry(
    slug: &'static str,
    survival: (f64, f64),
    min_amplitude: (f64, f64),
    min_cycles: (f64, f64),
) -> DynamicTarget {
    DynamicTarget {
        slug,
        shape: STANDARD_SHAPE,
        tuning_seeds: TUNING_SEEDS,
        held_out_seeds: HELD_OUT_SEEDS,
        survival: (survival.0, survival.1.min(1.0)),
        min_amplitude,
        min_cycles,
    }
}

/// The dynamic library: one row per file in `rules/` that has a `[conversion]` table. A new
/// row starts with the design's limits until there are measurements:
///
/// ```text
/// entry("<slug>", at_least(0.6), at_least(0.15), at_least(3.0)),
/// ```
const DYNAMIC: &[DynamicTarget] = &[
    // `cycle`: the standard run and seeds. The limits are the designer's, set from
    // measurement and below every figure measured before the held-out seeds were run:
    // - tuning seeds 1-20: survival 1.0 (20 of 20), lowest `min_amplitude` 0.351, lowest
    //   `min_cycles` 20;
    // - the designer's confirmation seeds 201-264: 64 of 64 survived, lowest `min_amplitude`
    //   0.318, lowest `min_cycles` 19.
    // The held-out seeds 101-120 were then run once, on 2026-12-17: 20 of 20 survived,
    // `min_amplitude` 0.360 to 0.570, `min_cycles` 20 to 26.
    // The quick check runs it at 300 particles, where the designer measured that only 5 of
    // 20 seeds keep all three colours over 6,000 steps; the quick check asserts nothing
    // about survival, and nothing at that size should.
    entry("cycle", at_least(0.9), at_least(0.25), at_least(15.0)),
];

/// The table as a function's result, so that code which asks whether it is empty asks at run
/// time and reads the same for any table.
fn dynamic_table() -> &'static [DynamicTarget] {
    DYNAMIC
}

fn rules_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules")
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

/// Says on standard error (shown for a failing test, and with `--nocapture`) that a test had
/// nothing to run because the table is empty. That no rule file is waiting for a row is the
/// directory test's to check.
fn announce_none(test: &str) {
    eprintln!(
        "dynamic_library: {test}: there are no dynamic entries (DYNAMIC has no row), so \
         nothing was run"
    );
}

// ---------------------------------------------------------------------------------------------
// The directory and the table
// ---------------------------------------------------------------------------------------------

/// A rule file of a library directory: its stem, and the file or why it does not load.
type Entry = (String, Result<RuleFile, String>);

/// Every `*.toml` of `dir` in name order, loaded.
fn library_entries(dir: &Path) -> Vec<Entry> {
    load_dir(dir)
        .unwrap_or_else(|error| panic!("cannot list {}: {error}", dir.display()))
        .into_iter()
        .map(|(path, loaded)| {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_else(|| panic!("{} has no UTF-8 file stem", path.display()))
                .to_owned();
            let loaded = loaded.map_err(|error| error.one_line(&path));
            (stem, loaded)
        })
        .collect()
}

/// Whether a loaded rule file is a dynamic entry.
fn is_dynamic(file: &RuleFile) -> bool {
    file.rules.conversions().is_some()
}

/// Checks a directory's rule files against the rows of a table (`slugs`, in table order):
///
/// - a dynamic file (one with a `[conversion]` table) has exactly one row;
/// - a row names a file of the directory, and that file loads and is dynamic.
///
/// A static file without a row here is not a failure of this check: it answers to `TARGETS`
/// in `tests/rule_library.rs`. A file that does not load and has no row is that suite's to
/// report too, since nothing says which kind it is.
fn table_failures(entries: &[Entry], slugs: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (stem, loaded) in entries {
        if loaded.as_ref().is_ok_and(is_dynamic) && !slugs.contains(&stem.as_str()) {
            failures.push(format!(
                "{stem}.toml: a dynamic rule file (it has a [conversion] table) with no row in \
                 DYNAMIC in crates/runner/tests/dynamic_library.rs"
            ));
        }
    }
    for (index, slug) in slugs.iter().enumerate() {
        if slugs[..index].contains(slug) {
            failures.push(format!("{slug}: listed more than once in DYNAMIC"));
            continue;
        }
        match entries.iter().find(|(stem, _)| stem == slug) {
            None => failures.push(format!(
                "{slug}: a row in DYNAMIC that names no file: there is no {slug}.toml in the \
                 library directory"
            )),
            Some((_, Err(error))) => failures.push(format!(
                "{slug}: a row in DYNAMIC whose file does not load: {error}"
            )),
            Some((_, Ok(file))) if !is_dynamic(file) => failures.push(format!(
                "{slug}: a row in DYNAMIC, but {slug}.toml has no [conversion] table: it is a \
                 static entry, and its row belongs in TARGETS in \
                 crates/runner/tests/rule_library.rs"
            )),
            Some((_, Ok(_))) => {}
        }
    }
    failures
}

/// [`table_failures`] for the rule files of `dir` and the rows of `table`.
fn directory_failures(dir: &Path, table: &[DynamicTarget]) -> Vec<String> {
    let slugs: Vec<&str> = table.iter().map(|target| target.slug).collect();
    table_failures(&library_entries(dir), &slugs)
}

/// Appends one line per thing wrong with a row as data, before anything is run with it.
fn row_failures(failures: &mut Vec<String>, target: &DynamicTarget) {
    let slug = target.slug;
    let shape = &target.shape;
    let mut fail = |what: String| failures.push(format!("{slug}: {what}"));

    if shape.particles == 0 {
        fail("particles is 0".to_owned());
    }
    if shape.population_every == 0 {
        fail("population_every is 0".to_owned());
    } else if shape.burn_in > shape.steps
        || (shape.steps - shape.burn_in) / shape.population_every < MIN_WINDOW_RECORDS
    {
        // An empty window gives figures of zero that read as "nothing swings".
        fail(format!(
            "steps {}, burn_in {} and population_every {} leave fewer than \
             {MIN_WINDOW_RECORDS} records after the burn-in",
            shape.steps, shape.burn_in, shape.population_every
        ));
    }
    for (name, seeds) in [
        ("tuning", &target.tuning_seeds),
        ("held-out", &target.held_out_seeds),
    ] {
        if seeds.is_empty() {
            fail(format!("no {name} seeds"));
        }
    }
    let shared: Vec<u64> = target
        .held_out_seeds
        .clone()
        .filter(|seed| target.tuning_seeds.contains(seed))
        .collect();
    if !shared.is_empty() {
        fail(format!(
            "seeds {shared:?} are both tuning and held-out seeds"
        ));
    }
    for (figure, (low, high), top) in [
        ("survival_fraction", target.survival, 1.0),
        ("min_amplitude", target.min_amplitude, f64::INFINITY),
        ("min_cycles", target.min_cycles, f64::INFINITY),
    ] {
        let is_range = low.is_finite() && low >= 0.0 && high >= low && high <= top;
        if !is_range {
            fail(format!("{figure} bounds {low}..{high} are not a range"));
        }
    }
    // A share cannot swing by more than everything.
    if target.min_amplitude.0 > 1.0 {
        fail(format!(
            "min_amplitude lower bound {} is above 1",
            target.min_amplitude.0
        ));
    }
    if target.survival.0 <= 0.0 {
        fail(
            "survival_fraction has no lower bound: the box would accept an entry that \
              always collapses"
                .to_owned(),
        );
    }
    if target.min_amplitude.0 <= 0.0 {
        // Design section 6: noise wider than the band adds cycles, so a count of cycles
        // alone does not show that anything swings.
        fail(
            "min_amplitude has no lower bound: a cycle count means little without it (design \
             section 6, known weaknesses)"
                .to_owned(),
        );
    }
}

/// The fewest records a row's window (the records from the burn-in on) may hold. Ten is far
/// too few to count cycles in; it is here to refuse a window that is empty or nearly so.
const MIN_WINDOW_RECORDS: u64 = 10;

/// Everything the directory test reports for the rule files `entries` and the rows of
/// `table`: [`table_failures`], then [`row_failures`] of every row in table order.
fn library_failures(entries: &[Entry], table: &[DynamicTarget]) -> Vec<String> {
    let slugs: Vec<&str> = table.iter().map(|target| target.slug).collect();
    let mut failures = table_failures(entries, &slugs);
    for target in table {
        row_failures(&mut failures, target);
    }
    failures
}

#[test]
fn every_dynamic_rule_file_has_a_row_and_every_row_a_dynamic_file() {
    let table = dynamic_table();
    let entries = library_entries(&rules_dir());
    fail_if_any(
        "rules/ against DYNAMIC (crates/runner/tests/dynamic_library.rs)",
        &library_failures(&entries, table),
    );

    // Reached only when the two agree, so an empty table means no dynamic file either.
    if table.is_empty() {
        eprintln!(
            "dynamic_library: rules/ has no dynamic entry: none of its {} rule files has a \
             [conversion] table, and DYNAMIC has no row",
            entries.len()
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The checks, as functions of figures
// ---------------------------------------------------------------------------------------------

/// One seed's figures that the box reads.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SeedFigures {
    seed: u64,
    /// `runs[i].population.survived`.
    survived: bool,
    /// `runs[i].population.min_amplitude`.
    min_amplitude: f64,
    /// `runs[i].population.min_cycles`.
    min_cycles: f64,
}

/// The figures of one run that the box reads. The checks take these and not a [`Report`], so
/// the fast tests can feed them made-up numbers.
#[derive(Debug, Clone, PartialEq)]
struct Figures {
    /// `summary.population.survival_fraction`.
    survival_fraction: f64,
    /// One entry per seed, in the run's seed order.
    seeds: Vec<SeedFigures>,
}

impl Figures {
    /// The figures of a report, or `None` when it has no population (the run was made
    /// without `population_every`).
    fn of(report: &Report) -> Option<Figures> {
        let summary = report.summary.population?;
        let seeds = report
            .runs
            .iter()
            .map(|run| {
                let population = run.population.as_ref()?;
                Some(SeedFigures {
                    seed: run.seed,
                    survived: population.survived,
                    min_amplitude: population.min_amplitude,
                    min_cycles: population.min_cycles as f64,
                })
            })
            .collect::<Option<Vec<SeedFigures>>>()?;
        Some(Figures {
            survival_fraction: summary.survival_fraction,
            seeds,
        })
    }

    fn survivors(&self) -> impl Iterator<Item = &SeedFigures> {
        self.seeds.iter().filter(|seed| seed.survived)
    }
}

/// True when `value` is inside the inclusive range. A NaN is outside every range.
fn inside((low, high): (f64, f64), value: f64) -> bool {
    value >= low && value <= high
}

/// The survival limit: the share of all the run's seeds that survived is inside the box, and
/// at least one seed survived whatever the box says.
fn check_survival(
    failures: &mut Vec<String>,
    target: &DynamicTarget,
    run_name: &str,
    figures: &Figures,
) {
    let slug = target.slug;
    let (low, high) = target.survival;
    let survivors = figures.survivors().count();
    let seeds = figures.seeds.len();
    if !inside(target.survival, figures.survival_fraction) {
        failures.push(format!(
            "{slug} | {run_name} | all seeds | survival_fraction = {} ({survivors} of {seeds} \
             seeds survived) | box {low}..{high}",
            figures.survival_fraction
        ));
    }
    if survivors == 0 {
        failures.push(format!(
            "{slug} | {run_name} | all seeds | surviving seeds = 0 (of {seeds}) | at least 1, \
             or min_amplitude and min_cycles are checked on nothing"
        ));
    }
}

/// The amplitude and cycle limits: every surviving seed's two minimums are inside the box.
/// A seed that did not survive is not looked at.
fn check_swings(
    failures: &mut Vec<String>,
    target: &DynamicTarget,
    run_name: &str,
    figures: &Figures,
) {
    let slug = target.slug;
    for seed in figures.survivors() {
        for (figure, value, bounds) in [
            ("min_amplitude", seed.min_amplitude, target.min_amplitude),
            ("min_cycles", seed.min_cycles, target.min_cycles),
        ] {
            if !inside(bounds, value) {
                failures.push(format!(
                    "{slug} | {run_name} | seed {} | {figure} = {value} | box {}..{}",
                    seed.seed, bounds.0, bounds.1
                ));
            }
        }
    }
}

/// The whole box for one run of one entry, on figures.
fn check_figures(
    failures: &mut Vec<String>,
    target: &DynamicTarget,
    run_name: &str,
    figures: &Figures,
) {
    check_survival(failures, target, run_name, figures);
    check_swings(failures, target, run_name, figures);
}

/// The whole box for one run of one entry: the only place it is applied to a report. The
/// report must be of the row's seeds of that set, in order: a box checked on other seeds than
/// the ones named is a failure, whatever the figures are.
fn check_report(
    failures: &mut Vec<String>,
    target: &DynamicTarget,
    seeds: SeedSet,
    report: &Report,
) {
    let run_name = seeds.name();
    let expected = seeds.of(target);
    let ran: Vec<u64> = report.runs.iter().map(|run| run.seed).collect();
    if ran != expected {
        failures.push(format!(
            "{} | {run_name} | all seeds | the report's seeds are {ran:?} | the row's \
             {run_name} seeds {expected:?}",
            target.slug
        ));
    }
    match Figures::of(report) {
        Some(figures) => check_figures(failures, target, run_name, &figures),
        None => failures.push(format!(
            "{} | {run_name} | all seeds | the report has no population | the run must set \
             population_every",
            target.slug
        )),
    }
}

/// The control of section 8 of the design: a rule set without conversions shows no swing at
/// all. Appends one line per colour of a seed whose amplitude is not exactly 0.
fn check_constant(failures: &mut Vec<String>, name: &str, run_name: &str, report: &Report) {
    for run in &report.runs {
        let Some(population) = run.population.as_ref() else {
            failures.push(format!(
                "{name} | {run_name} | seed {} | the report has no population | the run must \
                 set population_every",
                run.seed
            ));
            continue;
        };
        for (colour, figures) in population.colours.iter().enumerate() {
            // Exactly 0: a constant series must not pick up a rounding error.
            if figures.amplitude != 0.0 {
                failures.push(format!(
                    "{name} | {run_name} | seed {} | amplitude of colour {colour} = {} | \
                     exactly 0 without conversions",
                    run.seed, figures.amplitude
                ));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------------

/// The settings of a run of `rules` in `shape` on `seeds`, one worker per seed up to the
/// available cores. Everything not in the shape is the runner's default.
fn settings_for(rules: &RuleSet, shape: &RunShape, seeds: Vec<u64>) -> RunSettings {
    RunSettings {
        world: shape.world,
        particles: shape.particles,
        steps: shape.steps,
        burn_in: shape.burn_in,
        // `defaults_for` sizes `jobs` for its own five default seeds, not for these.
        jobs: default_jobs(seeds.len()),
        seeds,
        population_every: Some(shape.population_every),
        ..RunSettings::defaults_for(rules)
    }
}

fn run_shape(rules: &RuleSet, shape: &RunShape, seeds: Vec<u64>) -> Result<Report, String> {
    run(rules, &settings_for(rules, shape, seeds)).map_err(|error| error.to_string())
}

/// The rule file of a row in `dir`, or a failure line.
fn load_entry(dir: &Path, slug: &str) -> Result<RuleFile, String> {
    let path = dir.join(format!("{slug}.toml"));
    gameofme_rules::load(&path).map_err(|error| error.one_line(&path))
}

// ---------------------------------------------------------------------------------------------
// The quick check, run by every `cargo test`
// ---------------------------------------------------------------------------------------------

/// The most particles of a quick run.
const QUICK_PARTICLES: usize = 300;
/// The length of a quick run, its burn-in and its recording interval.
const QUICK_STEPS: u64 = 300;
const QUICK_BURN_IN: u64 = 100;
const QUICK_EVERY: u64 = 10;
/// The seeds of a quick run: the first of the row's tuning seeds.
const QUICK_SEEDS: usize = 2;

/// A row's run made small: at most [`QUICK_PARTICLES`] particles in a world shrunk to hold
/// the row's density, for [`QUICK_STEPS`] steps.
fn quick_shape(shape: &RunShape) -> RunShape {
    let particles = shape.particles.min(QUICK_PARTICLES);
    let scale = if shape.particles == 0 {
        1.0
    } else {
        (particles as f32 / shape.particles as f32).sqrt()
    };
    RunShape {
        particles,
        world: (shape.world.0 * scale, shape.world.1 * scale),
        steps: QUICK_STEPS,
        burn_in: QUICK_BURN_IN,
        population_every: QUICK_EVERY,
    }
}

/// What the quick check reads from the report of a quick run, as failure lines. `participating`
/// is the rule set's `participating_colours()`: the colours a conversion rule names as `from`
/// or `to`.
///
/// - the counts of each record sum to the particle count of `shape`;
/// - in every seed some colour's count changes;
/// - no colour outside `participating` changes.
fn quick_report_failures(
    slug: &str,
    shape: &RunShape,
    participating: &[usize],
    report: &Report,
) -> Vec<String> {
    let mut failures = Vec::new();
    for run in &report.runs {
        let seed = run.seed;
        let Some(population) = run.population.as_ref() else {
            failures.push(format!("{slug} | quick | seed {seed} | no population"));
            continue;
        };
        let records = population.counts.first().map_or(0, Vec::len);
        for record in 0..records {
            let total: u64 = population
                .counts
                .iter()
                .map(|series| u64::from(series[record]))
                .sum();
            if total != shape.particles as u64 {
                failures.push(format!(
                    "{slug} | quick | seed {seed} | the counts of record {record} sum to \
                     {total} | the particle count {}",
                    shape.particles
                ));
            }
        }
        let changes = |series: &Vec<u32>| series.iter().any(|count| *count != series[0]);
        if !population.counts.iter().any(changes) {
            failures.push(format!(
                "{slug} | quick | seed {seed} | no colour's count changed in {QUICK_STEPS} \
                 steps | a dynamic entry converts"
            ));
        }
        for (colour, series) in population.counts.iter().enumerate() {
            if !participating.contains(&colour) && changes(series) {
                failures.push(format!(
                    "{slug} | quick | seed {seed} | the count of colour {colour} changed | no \
                     conversion rule names it as `from` or `to`"
                ));
            }
        }
    }
    failures
}

/// The quick check of one entry: only what holds at any size. The box is not looked at; a
/// run this small and short says nothing about survival or cycles.
///
/// - the file loads, is named after its file and has conversions;
/// - in every seed the counts of each record sum to the particle count;
/// - in every seed some colour's count changes (a conversion took place), and no colour
///   outside the conversions changes;
/// - a second run gives the same report;
/// - the same rules with the conversions removed show an amplitude of exactly 0.
fn quick_failures_of(dir: &Path, target: &DynamicTarget) -> Vec<String> {
    let slug = target.slug;
    let mut failures = Vec::new();
    let file = match load_entry(dir, slug) {
        Ok(file) => file,
        Err(error) => return vec![format!("{slug} | quick | does not load | {error}")],
    };
    if file.name != slug {
        failures.push(format!(
            "{slug} | quick | `name` is {:?} | the file stem {slug:?}",
            file.name
        ));
    }
    if !is_dynamic(&file) {
        failures.push(format!(
            "{slug} | quick | no [conversion] table | a row in DYNAMIC is a dynamic entry"
        ));
        return failures;
    }

    let shape = quick_shape(&target.shape);
    let seeds: Vec<u64> = target.tuning_seeds.clone().take(QUICK_SEEDS).collect();
    let report = match run_shape(&file.rules, &shape, seeds.clone()) {
        Ok(report) => report,
        Err(error) => {
            failures.push(format!("{slug} | quick | the run failed | {error}"));
            return failures;
        }
    };
    failures.extend(quick_report_failures(
        slug,
        &shape,
        &file.rules.participating_colours(),
        &report,
    ));
    match run_shape(&file.rules, &shape, seeds.clone()) {
        Ok(again) if again == report => {}
        Ok(_) => failures.push(format!(
            "{slug} | quick | a second run gave a different report | the run is deterministic"
        )),
        Err(error) => failures.push(format!("{slug} | quick | the second run failed | {error}")),
    }
    match file
        .rules
        .with_conversions(None)
        .map_err(|error| error.to_string())
        .and_then(|plain| run_shape(&plain, &shape, seeds))
    {
        Ok(plain) => check_constant(&mut failures, slug, "quick, conversions removed", &plain),
        Err(error) => failures.push(format!(
            "{slug} | quick, conversions removed | the run failed | {error}"
        )),
    }
    failures
}

/// [`quick_failures_of`] for every row of `table`.
fn quick_failures(dir: &Path, table: &[DynamicTarget]) -> Vec<String> {
    table
        .iter()
        .flat_map(|target| quick_failures_of(dir, target))
        .collect()
}

/// The quick check of a whole table: the number of rows checked, or the failure text when any
/// row failed.
fn quick_check(dir: &Path, table: &[DynamicTarget]) -> Result<usize, String> {
    let failures = quick_failures(dir, table);
    if failures.is_empty() {
        Ok(table.len())
    } else {
        Err(format!(
            "quick check (entry | run | what | expected): {} failure(s)\n{}",
            failures.len(),
            failures.join("\n")
        ))
    }
}

#[test]
fn every_dynamic_entry_passes_its_quick_check_or_there_are_none() {
    let table = dynamic_table();
    if table.is_empty() {
        announce_none("every_dynamic_entry_passes_its_quick_check_or_there_are_none");
    }
    // Every row of the real table was checked, not some other table and not none of it.
    assert_eq!(quick_check(&rules_dir(), table), Ok(DYNAMIC.len()));
}

// ---------------------------------------------------------------------------------------------
// Full-size tests
// ---------------------------------------------------------------------------------------------

/// Which of a row's two seed ranges a full-size run uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeedSet {
    /// The seeds the file and the box were tuned on.
    Tuning,
    /// The seeds nobody tuned on.
    HeldOut,
}

impl SeedSet {
    fn name(self) -> &'static str {
        match self {
            SeedSet::Tuning => "tuning",
            SeedSet::HeldOut => "held-out",
        }
    }

    fn of(self, target: &DynamicTarget) -> Vec<u64> {
        match self {
            SeedSet::Tuning => target.tuning_seeds.clone().collect(),
            SeedSet::HeldOut => target.held_out_seeds.clone().collect(),
        }
    }
}

/// Every full-size run uses one worker per seed, up to the available cores, so the full-size
/// tests take turns.
static FULL_SIZE: Mutex<()> = Mutex::new(());

const TABLE_HEADER: &str = "\
| Entry | Run | particles | survival_fraction | surviving seeds | min_amplitude | min_cycles |
|---|---|---|---|---|---|---|";

const SEED_TABLE_HEADER: &str = "\
| Entry | Run | seed | survived | min_amplitude | min_cycles |
|---|---|---|---|---|---|";

/// One Markdown row of an entry's figures: the survival fraction, then the lowest and highest
/// of each minimum over the surviving seeds (a dash when none survived).
fn table_row(target: &DynamicTarget, run_name: &str, figures: &Figures) -> String {
    let range = |value: fn(&SeedFigures) -> f64, digits: usize| {
        let values: Vec<f64> = figures.survivors().map(value).collect();
        if values.is_empty() {
            return "-".to_owned();
        }
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        format!("{low:.digits$} to {high:.digits$}")
    };
    format!(
        "| `{}` | {run_name} | {} | {:.3} | {} of {} | {} | {} |",
        target.slug,
        target.shape.particles,
        figures.survival_fraction,
        figures.survivors().count(),
        figures.seeds.len(),
        range(|seed| seed.min_amplitude, 3),
        range(|seed| seed.min_cycles, 0),
    )
}

/// One Markdown row per seed of a run.
fn seed_rows(target: &DynamicTarget, run_name: &str, figures: &Figures) -> String {
    let mut rows = String::new();
    for seed in &figures.seeds {
        write!(
            rows,
            "\n| `{}` | {run_name} | {} | {} | {:.3} | {} |",
            target.slug,
            seed.seed,
            if seed.survived { "yes" } else { "no" },
            seed.min_amplitude,
            seed.min_cycles
        )
        .expect("writing to a String");
    }
    rows
}

/// Runs every row of `table` at full size on one of its seed sets and checks its box with
/// [`check_report`]. Returns what to print (the two tables) and the failures.
fn run_table(dir: &Path, table: &[DynamicTarget], seeds: SeedSet) -> (String, Vec<String>) {
    let run_name = seeds.name();
    let mut failures = Vec::new();
    let mut summary_table = String::from(TABLE_HEADER);
    let mut seed_table = String::from(SEED_TABLE_HEADER);
    for target in table {
        let slug = target.slug;
        let mut bad_row = Vec::new();
        row_failures(&mut bad_row, target);
        if !bad_row.is_empty() {
            failures.extend(
                bad_row.into_iter().map(|failure| {
                    format!("{slug} | {run_name} | the row is not valid | {failure}")
                }),
            );
            continue;
        }
        let file = match load_entry(dir, slug) {
            Ok(file) => file,
            Err(error) => {
                failures.push(format!("{slug} | {run_name} | does not load | {error}"));
                continue;
            }
        };
        if !is_dynamic(&file) {
            failures.push(format!(
                "{slug} | {run_name} | no [conversion] table | a row in DYNAMIC is a dynamic \
                 entry"
            ));
            continue;
        }
        eprintln!("dynamic_library: running {slug} on its {run_name} seeds");
        match run_shape(&file.rules, &target.shape, seeds.of(target)) {
            Ok(report) => {
                if let Some(figures) = Figures::of(&report) {
                    write!(summary_table, "\n{}", table_row(target, run_name, &figures))
                        .expect("writing to a String");
                    seed_table.push_str(&seed_rows(target, run_name, &figures));
                }
                check_report(&mut failures, target, seeds, &report);
            }
            Err(error) => failures.push(format!("{slug} | {run_name} | the run failed | {error}")),
        }
    }
    (format!("{summary_table}\n\n{seed_table}"), failures)
}

/// The full-size test of the real library on one seed set.
fn run_dynamic_library(title: &str, seeds: SeedSet) {
    let _turn = FULL_SIZE.lock().unwrap_or_else(PoisonError::into_inner);
    run_library(title, &rules_dir(), dynamic_table(), seeds);
}

/// [`run_table`] as a test: prints the tables and the failures, and panics when there is a
/// failure. An empty table runs nothing and passes.
fn run_library(title: &str, dir: &Path, table: &[DynamicTarget], seeds: SeedSet) {
    if table.is_empty() {
        announce_none(title);
        println!("\n{title}\n\nNo dynamic entries: DYNAMIC has no row.\n");
        return;
    }
    let (tables, failures) = run_table(dir, table, seeds);
    println!("\n{title}\n\n{tables}\n");
    if !failures.is_empty() {
        println!(
            "{title}: {} failure(s)\nentry | run | seed | value | bound\n{}\n",
            failures.len(),
            failures.join("\n")
        );
    }
    fail_if_any(
        &format!("{title} (entry | run | seed | value | bound)"),
        &failures,
    );
}

#[test]
#[ignore = "full size: steps every dynamic entry for 6,000 steps on its 20 tuning seeds; with no dynamic entry it runs nothing and passes"]
fn dynamic_entries_stay_in_their_boxes_on_the_tuning_seeds_or_there_are_none() {
    run_dynamic_library("Dynamic entries, tuning seeds", SeedSet::Tuning);
}

#[test]
#[ignore = "full size: steps every dynamic entry for 6,000 steps on its 20 held-out seeds; with no dynamic entry it runs nothing and passes"]
fn dynamic_entries_stay_in_their_boxes_on_held_out_seeds_or_there_are_none() {
    run_dynamic_library("Dynamic entries, held-out seeds", SeedSet::HeldOut);
}

/// The control of section 8 of the design, at full size: under the dynamic run settings
/// ([`STANDARD_SHAPE`], the 20 [`TUNING_SEEDS`]) every static rule file of `rules/`, the
/// sample included, has an amplitude of exactly 0 for every colour, and so does every dynamic
/// entry with its conversions removed, under its own row's settings.
///
/// The same property is asserted at a small size by every `cargo test`: for the nine static
/// entries and the sample by
/// `a_static_entry_reports_amplitude_and_cycles_of_exactly_zero_and_full_survival` in
/// `tests/population.rs` (200 particles, 60 steps), and for a dynamic entry without its
/// conversions by the quick check here. This test adds only the size the design names.
#[test]
#[ignore = "full size: steps every static rule file for 6,000 steps on 20 seeds; several minutes on 8 cores"]
fn static_rule_sets_have_zero_amplitude_under_the_dynamic_run_settings() {
    let _turn = FULL_SIZE.lock().unwrap_or_else(PoisonError::into_inner);
    let table = dynamic_table();
    let mut failures = Vec::new();
    let mut checked = 0;
    for (stem, loaded) in library_entries(&rules_dir()) {
        let file = match loaded {
            Ok(file) => file,
            Err(error) => {
                failures.push(format!("{stem} | control | does not load | {error}"));
                continue;
            }
        };
        let (rules, shape, seeds, run_name) = if is_dynamic(&file) {
            // Without a row there are no settings to run it under; the directory test
            // reports the missing row.
            let Some(target) = table.iter().find(|target| target.slug == stem) else {
                continue;
            };
            let plain = match file.rules.with_conversions(None) {
                Ok(plain) => plain,
                Err(error) => {
                    failures.push(format!("{stem} | control | conversions removed | {error}"));
                    continue;
                }
            };
            (
                plain,
                target.shape,
                SeedSet::Tuning.of(target),
                "control, conversions removed",
            )
        } else {
            (
                file.rules,
                STANDARD_SHAPE,
                TUNING_SEEDS.collect(),
                "control",
            )
        };
        eprintln!("dynamic_library: running {stem} ({run_name})");
        match run_shape(&rules, &shape, seeds) {
            Ok(report) => {
                check_constant(&mut failures, &stem, run_name, &report);
                checked += 1;
            }
            Err(error) => failures.push(format!("{stem} | {run_name} | the run failed | {error}")),
        }
    }
    println!("\nStatic control: {checked} rule sets without conversions were run\n");
    assert!(checked > 0, "no rule file was run");
    fail_if_any(
        "static control (entry | run | seed | value | bound)",
        &failures,
    );
}

// ---------------------------------------------------------------------------------------------
// Fast tests of the table and of the checks, on made-up figures
// ---------------------------------------------------------------------------------------------

/// A box bounded on every side, so each bound can be broken in turn.
fn boxed() -> DynamicTarget {
    DynamicTarget {
        survival: (0.6, 0.9),
        min_amplitude: (0.15, 0.8),
        min_cycles: (3.0, 40.0),
        ..entry("boxed", at_least(0.0), at_least(0.0), at_least(0.0))
    }
}

/// A seed that survived with figures well inside [`boxed`].
fn alive(seed: u64) -> SeedFigures {
    SeedFigures {
        seed,
        survived: true,
        min_amplitude: 0.3,
        min_cycles: 8.0,
    }
}

/// A seed that collapsed, with the zeros a collapse gives: outside [`boxed`] on both
/// figures, so that looking at it would fail.
fn dead(seed: u64) -> SeedFigures {
    SeedFigures {
        seed,
        survived: false,
        min_amplitude: 0.0,
        min_cycles: 0.0,
    }
}

/// Figures of `seeds` with the survival fraction they give.
fn figures_of(seeds: Vec<SeedFigures>) -> Figures {
    let survivors = seeds.iter().filter(|seed| seed.survived).count();
    Figures {
        survival_fraction: survivors as f64 / seeds.len() as f64,
        seeds,
    }
}

/// Ten seeds numbered from 101, the first `survivors` of them alive.
fn ten_seeds(survivors: u64) -> Figures {
    figures_of(
        (0..10)
            .map(|index| {
                if index < survivors {
                    alive(101 + index)
                } else {
                    dead(101 + index)
                }
            })
            .collect(),
    )
}

/// The failures [`check_figures`] reports for [`boxed`] on a run called `held-out`.
fn boxed_failures(figures: &Figures) -> Vec<String> {
    let mut failures = Vec::new();
    check_figures(&mut failures, &boxed(), "held-out", figures);
    failures
}

#[test]
fn the_defaults_are_those_of_the_design() {
    // Section 8: 1,000 particles, 1600x900, 6,000 steps, burn-in 1,000, every 10, 20 seeds.
    assert_eq!(
        STANDARD_SHAPE,
        RunShape {
            particles: 1000,
            world: (1600.0, 900.0),
            steps: 6000,
            burn_in: 1000,
            population_every: 10,
        }
    );
    assert_eq!(TUNING_SEEDS.count(), 20);
    assert_eq!(HELD_OUT_SEEDS.count(), 20);
    let mut tuning = TUNING_SEEDS;
    assert!(tuning.all(|seed| !HELD_OUT_SEEDS.contains(&seed)));

    // A row made by `entry` carries them, and the design's starting limits are a valid row.
    let row = entry("cycle", at_least(0.6), at_least(0.15), at_least(3.0));
    assert_eq!(row.shape, STANDARD_SHAPE);
    assert_eq!(row.tuning_seeds, TUNING_SEEDS);
    assert_eq!(row.held_out_seeds, HELD_OUT_SEEDS);
    assert_eq!(row.survival, (0.6, 1.0));
    assert_eq!(row.min_amplitude, (0.15, f64::INFINITY));
    assert_eq!(row.min_cycles, (3.0, f64::INFINITY));
    let mut failures = Vec::new();
    row_failures(&mut failures, &row);
    assert_eq!(failures, Vec::<String>::new());

    // What the runner is given for such a row is that run and nothing else of note.
    let rules = RuleSet::new(1, vec![0.0], Params::default()).unwrap();
    let settings = settings_for(&rules, &row.shape, SeedSet::HeldOut.of(&row));
    assert_eq!(settings.particles, 1000);
    assert_eq!(settings.world, (1600.0, 900.0));
    assert_eq!((settings.steps, settings.burn_in), (6000, 1000));
    assert_eq!(settings.population_every, Some(10));
    assert_eq!(settings.seeds, (101..=120).collect::<Vec<u64>>());
    assert_eq!(SeedSet::Tuning.of(&row), (1..=20).collect::<Vec<u64>>());
    assert_eq!(
        settings.validate().map_err(|error| error.to_string()),
        Ok(())
    );

    // An entry may override the size (open question 1 of the design).
    let larger = DynamicTarget {
        shape: RunShape {
            particles: 2000,
            ..STANDARD_SHAPE
        },
        ..row
    };
    let mut failures = Vec::new();
    row_failures(&mut failures, &larger);
    assert_eq!(failures, Vec::<String>::new());
    assert_eq!(settings_for(&rules, &larger.shape, vec![1]).particles, 2000);
}

#[test]
fn the_row_check_refuses_rows_that_cannot_be_run_or_assert_nothing() {
    let good = || entry("e", at_least(0.6), at_least(0.15), at_least(3.0));
    let check = |target: DynamicTarget| {
        let mut failures = Vec::new();
        row_failures(&mut failures, &target);
        failures
    };
    let shaped = |shape: RunShape| DynamicTarget { shape, ..good() };
    assert_eq!(check(good()), Vec::<String>::new());

    assert_eq!(
        check(shaped(RunShape {
            particles: 0,
            ..STANDARD_SHAPE
        })),
        ["e: particles is 0"]
    );
    assert_eq!(
        check(shaped(RunShape {
            population_every: 0,
            ..STANDARD_SHAPE
        })),
        ["e: population_every is 0"]
    );
    // The window: at least ten records after the burn-in. 100 steps at every 10 is ten.
    let window = |steps, burn_in| {
        check(shaped(RunShape {
            steps,
            burn_in,
            ..STANDARD_SHAPE
        }))
    };
    assert_eq!(window(1100, 1000), Vec::<String>::new());
    assert_eq!(
        window(1099, 1000),
        [
            "e: steps 1099, burn_in 1000 and population_every 10 leave fewer than 10 records \
          after the burn-in"
        ]
    );
    assert_eq!(window(1000, 1000).len(), 1);
    assert_eq!(window(500, 1000).len(), 1);

    // Seeds: neither range empty, and no seed in both.
    #[expect(clippy::reversed_empty_ranges, reason = "an empty range is the case")]
    let empty = 5..=4;
    assert_eq!(
        check(DynamicTarget {
            tuning_seeds: empty.clone(),
            ..good()
        }),
        ["e: no tuning seeds"]
    );
    assert_eq!(
        check(DynamicTarget {
            held_out_seeds: empty,
            ..good()
        }),
        ["e: no held-out seeds"]
    );
    assert_eq!(
        check(DynamicTarget {
            held_out_seeds: 19..=22,
            ..good()
        }),
        ["e: seeds [19, 20] are both tuning and held-out seeds"]
    );

    // Bounds that are not ranges, one figure at a time.
    assert_eq!(
        check(DynamicTarget {
            survival: (0.6, 1.5),
            ..good()
        }),
        ["e: survival_fraction bounds 0.6..1.5 are not a range"]
    );
    assert_eq!(
        check(DynamicTarget {
            min_amplitude: (0.5, 0.2),
            ..good()
        }),
        ["e: min_amplitude bounds 0.5..0.2 are not a range"]
    );
    assert_eq!(
        check(DynamicTarget {
            min_cycles: (f64::NAN, 5.0),
            ..good()
        }),
        ["e: min_cycles bounds NaN..5 are not a range"]
    );
    assert_eq!(
        check(DynamicTarget {
            min_amplitude: at_least(1.01),
            ..good()
        }),
        ["e: min_amplitude lower bound 1.01 is above 1"]
    );

    // A box with nothing below it. No lower bound on the cycles alone is allowed.
    assert_eq!(
        check(DynamicTarget {
            min_cycles: at_least(0.0),
            ..good()
        }),
        Vec::<String>::new()
    );
    let open = check(entry("e", at_least(0.0), at_least(0.0), at_least(3.0)));
    assert_eq!(open.len(), 2, "{open:?}");
    assert!(open[0].starts_with("e: survival_fraction has no lower bound"));
    assert!(open[1].starts_with("e: min_amplitude has no lower bound"));
}

/// A rule file for the table checks: three colours, converting or not.
fn file_named(name: &str, converting: bool) -> RuleFile {
    let rules = if converting {
        proof_rules()
    } else {
        proof_rules().with_conversions(None).unwrap()
    };
    RuleFile {
        name: name.to_owned(),
        description: "A file of the dynamic library's own tests.".to_owned(),
        rules,
    }
}

#[test]
fn the_table_check_names_each_file_or_row_that_is_out_of_place() {
    let entries = |list: &[(&str, bool)]| -> Vec<Entry> {
        list.iter()
            .map(|&(stem, converting)| (stem.to_owned(), Ok(file_named(stem, converting))))
            .collect()
    };
    let none = Vec::<String>::new();
    let library = entries(&[("cycle", true), ("frost", false), ("sample", false)]);

    // Every dynamic file has its row; the static ones are not this table's business.
    assert_eq!(table_failures(&library, &["cycle"]), none);
    // A library without dynamic files and a table without rows agree.
    assert_eq!(table_failures(&entries(&[("frost", false)]), &[]), none);
    assert_eq!(table_failures(&[], &[]), none);

    // A dynamic file without a row.
    assert_eq!(
        table_failures(&library, &[]),
        [
            "cycle.toml: a dynamic rule file (it has a [conversion] table) with no row in DYNAMIC \
          in crates/runner/tests/dynamic_library.rs"
        ]
    );
    // A row that names no file.
    assert_eq!(
        table_failures(&library, &["cycle", "gone"]),
        [
            "gone: a row in DYNAMIC that names no file: there is no gone.toml in the library \
          directory"
        ]
    );
    // A row for a static file.
    assert_eq!(
        table_failures(&library, &["cycle", "frost"]),
        [
            "frost: a row in DYNAMIC, but frost.toml has no [conversion] table: it is a static \
          entry, and its row belongs in TARGETS in crates/runner/tests/rule_library.rs"
        ]
    );
    // A row listed twice.
    assert_eq!(
        table_failures(&library, &["cycle", "cycle"]),
        ["cycle: listed more than once in DYNAMIC"]
    );
    // A row whose file does not load; without the row it is the static suite's to report.
    let broken: Vec<Entry> = vec![("cycle".to_owned(), Err("cycle.toml: bad".to_owned()))];
    assert_eq!(
        table_failures(&broken, &["cycle"]),
        ["cycle: a row in DYNAMIC whose file does not load: cycle.toml: bad"]
    );
    assert_eq!(table_failures(&broken, &[]), none);
    // Everything at once: files first, then rows in table order.
    assert_eq!(
        table_failures(&library, &["frost", "gone"]).len(),
        3,
        "{:?}",
        table_failures(&library, &["frost", "gone"])
    );
}

#[test]
fn the_survival_limit_counts_every_seed_and_is_inclusive() {
    let none = Vec::<String>::new();
    // The box is 0.6 to 0.9: six, seven and nine of ten pass, five and ten of ten do not.
    assert_eq!(boxed_failures(&ten_seeds(6)), none);
    assert_eq!(boxed_failures(&ten_seeds(7)), none);
    assert_eq!(boxed_failures(&ten_seeds(9)), none);
    assert_eq!(
        boxed_failures(&ten_seeds(5)),
        [
            "boxed | held-out | all seeds | survival_fraction = 0.5 (5 of 10 seeds survived) | \
          box 0.6..0.9"
        ]
    );
    assert_eq!(
        boxed_failures(&ten_seeds(10)),
        [
            "boxed | held-out | all seeds | survival_fraction = 1 (10 of 10 seeds survived) | \
          box 0.6..0.9"
        ]
    );

    // An open upper side takes full survival, and a NaN is outside every range.
    let open = entry("open", at_least(0.6), at_least(0.15), at_least(3.0));
    let check = |figures: &Figures| {
        let mut failures = Vec::new();
        check_figures(&mut failures, &open, "held-out", figures);
        failures
    };
    assert_eq!(check(&ten_seeds(10)), none);
    assert_eq!(check(&ten_seeds(6)), none);
    assert_eq!(check(&ten_seeds(5)).len(), 1);
    let nan = Figures {
        survival_fraction: f64::NAN,
        ..ten_seeds(10)
    };
    assert_eq!(check(&nan).len(), 1);
}

#[test]
fn no_surviving_seed_fails_even_in_a_box_that_asks_for_no_survival() {
    // A box with no lower limit on survival (the row check refuses one, but the checks do
    // not rely on that): nothing survived, so nothing was checked, and that is a failure.
    let lax = DynamicTarget {
        survival: (0.0, 1.0),
        ..boxed()
    };
    let mut failures = Vec::new();
    check_figures(&mut failures, &lax, "held-out", &ten_seeds(0));
    assert_eq!(
        failures,
        [
            "boxed | held-out | all seeds | surviving seeds = 0 (of 10) | at least 1, or \
          min_amplitude and min_cycles are checked on nothing"
        ]
    );
    // One survivor is enough for that line to go.
    let mut failures = Vec::new();
    check_figures(&mut failures, &lax, "held-out", &ten_seeds(1));
    assert_eq!(failures, Vec::<String>::new());

    // In the ordinary box both lines appear: the fraction, and the empty check.
    let failures = boxed_failures(&ten_seeds(0));
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains("survival_fraction = 0 (0 of 10 seeds survived)"));
    assert!(failures[1].contains("surviving seeds = 0 (of 10)"));

    // A run with no seeds at all has no survivor either.
    let empty = Figures {
        survival_fraction: 1.0,
        seeds: Vec::new(),
    };
    let mut failures = Vec::new();
    check_figures(&mut failures, &lax, "held-out", &empty);
    assert_eq!(failures.len(), 1, "{failures:?}");
}

#[test]
fn the_amplitude_and_cycle_limits_apply_to_each_surviving_seed_and_are_inclusive() {
    let none = Vec::<String>::new();
    // Seven of ten alive, so the survival limit holds throughout; seed 103 is the one varied.
    let with = |min_amplitude: f64, min_cycles: f64| {
        let mut figures = ten_seeds(7);
        figures.seeds[2] = SeedFigures {
            min_amplitude,
            min_cycles,
            ..alive(103)
        };
        figures
    };

    // The box is 0.15 to 0.8 and 3 to 40: on each bound and between.
    assert_eq!(boxed_failures(&with(0.15, 3.0)), none);
    assert_eq!(boxed_failures(&with(0.8, 40.0)), none);
    assert_eq!(boxed_failures(&with(0.3, 8.0)), none);
    // Just outside, one bound at a time.
    assert_eq!(
        boxed_failures(&with(0.149, 8.0)),
        ["boxed | held-out | seed 103 | min_amplitude = 0.149 | box 0.15..0.8"]
    );
    assert_eq!(
        boxed_failures(&with(0.801, 8.0)),
        ["boxed | held-out | seed 103 | min_amplitude = 0.801 | box 0.15..0.8"]
    );
    assert_eq!(
        boxed_failures(&with(0.3, 2.0)),
        ["boxed | held-out | seed 103 | min_cycles = 2 | box 3..40"]
    );
    assert_eq!(
        boxed_failures(&with(0.3, 41.0)),
        ["boxed | held-out | seed 103 | min_cycles = 41 | box 3..40"]
    );
    // Both at once, and a NaN is outside every range.
    assert_eq!(boxed_failures(&with(0.0, 0.0)).len(), 2);
    assert_eq!(boxed_failures(&with(f64::NAN, 8.0)).len(), 1);

    // Every surviving seed is checked, not only the worst or the first.
    let mut two = ten_seeds(7);
    two.seeds[0].min_cycles = 1.0;
    two.seeds[6].min_amplitude = 0.1;
    assert_eq!(
        boxed_failures(&two),
        [
            "boxed | held-out | seed 101 | min_cycles = 1 | box 3..40",
            "boxed | held-out | seed 107 | min_amplitude = 0.1 | box 0.15..0.8",
        ]
    );

    // An open upper side takes any swing.
    let open = entry("open", at_least(0.6), at_least(0.15), at_least(3.0));
    let mut failures = Vec::new();
    check_figures(&mut failures, &open, "held-out", &with(1.0, 1e6));
    assert_eq!(failures, none);
}

#[test]
fn a_seed_that_did_not_survive_counts_for_survival_and_is_not_checked_for_swings() {
    // Three dead seeds with zeros for both figures: far outside the box, and not a failure,
    // because seven of ten is inside the survival limit.
    let figures = ten_seeds(7);
    assert!(figures.seeds[7..].iter().all(|seed| !seed.survived));
    assert_eq!(boxed_failures(&figures), Vec::<String>::new());

    // The same zeros in a seed that survived do fail.
    let mut alive_but_flat = figures.clone();
    alive_but_flat.seeds[7].survived = true;
    alive_but_flat.survival_fraction = 0.8;
    assert_eq!(
        boxed_failures(&alive_but_flat),
        [
            "boxed | held-out | seed 108 | min_amplitude = 0 | box 0.15..0.8",
            "boxed | held-out | seed 108 | min_cycles = 0 | box 3..40",
        ]
    );

    // A dead seed with fine figures still counts against survival: five of ten fails.
    let mut swinging_dead = ten_seeds(5);
    for seed in &mut swinging_dead.seeds[5..] {
        seed.min_amplitude = 0.3;
        seed.min_cycles = 8.0;
    }
    let failures = boxed_failures(&swinging_dead);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("survival_fraction = 0.5"));
}

// ---------------------------------------------------------------------------------------------
// The scaffolding proved on a rule set of its own, in a scratch directory
// ---------------------------------------------------------------------------------------------

/// A dynamic rule set that is not in `rules/`: three colours in a cycle, each converting the
/// next into itself on contact.
fn proof_rules() -> RuleSet {
    let rule = |by, from| Conversion {
        by,
        from,
        to: by,
        probability: 0.2,
    };
    let cycle = ConversionSet::new(20.0, vec![rule(0, 1), rule(1, 2), rule(2, 0)]).unwrap();
    RuleSet::new(
        3,
        vec![0.3, 0.6, -0.4, -0.4, 0.3, 0.6, 0.6, -0.4, 0.3],
        Params::default(),
    )
    .unwrap()
    .with_conversions(Some(cycle))
    .unwrap()
}

/// The run of the proofs: small enough for a debug build, at the default density.
const PROOF_SHAPE: RunShape = RunShape {
    particles: 300,
    world: (876.0, 493.0),
    steps: 400,
    burn_in: 100,
    population_every: 10,
};

/// A row for the proof entry: the proof's run on two tuning and two held-out seeds, and a box
/// with nothing above it and only "something survives and something swings" below.
fn proof_row(slug: &'static str) -> DynamicTarget {
    DynamicTarget {
        shape: PROOF_SHAPE,
        tuning_seeds: 1..=2,
        held_out_seeds: 101..=102,
        ..entry(slug, at_least(0.5), at_least(0.01), at_least(0.0))
    }
}

/// A fresh, empty library directory under Cargo's directory for test files, removed when the
/// guard is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dynamic-library-{tag}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    /// Writes `<name>.toml` as the rule-file writer gives it.
    fn add(&self, name: &str, converting: bool) {
        self.add_file(&file_named(name, converting));
    }

    /// Writes `file` as `<its name>.toml`, as the rule-file writer gives it.
    fn add_file(&self, file: &RuleFile) {
        fs::write(self.0.join(format!("{}.toml", file.name)), to_toml(file)).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_library_with_a_dynamic_entry_passes_with_its_row_and_fails_without_it() {
    let dir = Scratch::new("rows");
    dir.add("proof", true);
    dir.add("plain", false);
    let none = Vec::<String>::new();

    // The file on disk is format 2 with the table, and loads as a dynamic entry.
    let text = fs::read_to_string(dir.0.join("proof.toml")).unwrap();
    assert!(text.contains("\nformat = 2\n") && text.contains("\n[conversion]\n"));
    let entries = library_entries(&dir.0);
    let kinds: Vec<(&str, bool)> = entries
        .iter()
        .map(|(stem, loaded)| (stem.as_str(), is_dynamic(loaded.as_ref().unwrap())))
        .collect();
    assert_eq!(kinds, [("plain", false), ("proof", true)]);

    // With its row: nothing to report, and the row itself is sound.
    let table = [proof_row("proof")];
    assert_eq!(directory_failures(&dir.0, &table), none);
    let mut failures = Vec::new();
    row_failures(&mut failures, &table[0]);
    assert_eq!(failures, none);

    // Without a row: the file is named.
    assert_eq!(
        directory_failures(&dir.0, &[]),
        [
            "proof.toml: a dynamic rule file (it has a [conversion] table) with no row in DYNAMIC \
          in crates/runner/tests/dynamic_library.rs"
        ]
    );
    // A row for the static file beside it, and a row for a file that is not there.
    assert_eq!(
        directory_failures(&dir.0, &[proof_row("proof"), proof_row("plain")]),
        [
            "plain: a row in DYNAMIC, but plain.toml has no [conversion] table: it is a static \
          entry, and its row belongs in TARGETS in crates/runner/tests/rule_library.rs"
        ]
    );
    assert_eq!(
        directory_failures(&dir.0, &[proof_row("proof"), proof_row("absent")]),
        [
            "absent: a row in DYNAMIC that names no file: there is no absent.toml in the library \
          directory"
        ]
    );
}

#[test]
fn the_quick_check_passes_a_dynamic_entry_and_fails_a_static_or_missing_one() {
    let dir = Scratch::new("quick");
    dir.add("proof", true);
    dir.add("plain", false);

    // A quick run is the row's run made small at the same density.
    let quick = quick_shape(&STANDARD_SHAPE);
    assert_eq!(
        (quick.particles, quick.steps, quick.burn_in),
        (300, 300, 100)
    );
    assert_eq!(quick.population_every, 10);
    let density = |shape: &RunShape| shape.particles as f32 / (shape.world.0 * shape.world.1);
    assert!((density(&quick) / density(&STANDARD_SHAPE) - 1.0).abs() < 1e-3);
    // A row already smaller than that is not made larger.
    let tiny = RunShape {
        particles: 100,
        ..PROOF_SHAPE
    };
    assert_eq!(quick_shape(&tiny).particles, 100);
    assert_eq!(quick_shape(&tiny).world, tiny.world);

    assert_eq!(
        quick_failures(&dir.0, &[proof_row("proof")]),
        Vec::<String>::new()
    );
    // An empty table has nothing to fail.
    assert_eq!(quick_failures(&dir.0, &[]), Vec::<String>::new());

    assert_eq!(
        quick_failures(&dir.0, &[proof_row("plain")]),
        ["plain | quick | no [conversion] table | a row in DYNAMIC is a dynamic entry"]
    );
    let missing = quick_failures(&dir.0, &[proof_row("absent")]);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(
        missing[0].starts_with("absent | quick | does not load | "),
        "{missing:?}"
    );
}

#[test]
fn a_full_run_of_a_dynamic_entry_passes_its_box_and_a_box_too_tight_names_seed_figure_limit_and_value()
 {
    let dir = Scratch::new("full");
    dir.add("proof", true);

    // The run the table would make, kept to read the expected values from.
    let row = proof_row("proof");
    let report = run_shape(&proof_rules(), &PROOF_SHAPE, vec![101, 102]).unwrap();
    let figures = Figures::of(&report).expect("the run records the population");
    assert_eq!(
        figures
            .seeds
            .iter()
            .map(|seed| seed.seed)
            .collect::<Vec<u64>>(),
        [101, 102]
    );
    assert_eq!(figures.survival_fraction, 1.0, "{figures:?}");
    for seed in &figures.seeds {
        assert!(seed.survived && seed.min_amplitude > 0.01, "{seed:?}");
    }

    // In its own box, on both seed sets.
    for seeds in [SeedSet::Tuning, SeedSet::HeldOut] {
        let (tables, failures) = run_table(&dir.0, std::slice::from_ref(&row), seeds);
        assert_eq!(failures, Vec::<String>::new(), "{}", seeds.name());
        assert!(tables.starts_with(TABLE_HEADER), "{tables}");
        assert!(
            tables.contains(&format!(
                "| `proof` | {} | 300 | 1.000 | 2 of 2 |",
                seeds.name()
            )),
            "{tables}"
        );
    }

    // A box too tight on both figures: every surviving seed is named with the figure, its
    // value and the limit.
    let tight = DynamicTarget {
        min_amplitude: at_least(0.99),
        min_cycles: at_least(1000.0),
        ..row.clone()
    };
    let (_, failures) = run_table(&dir.0, &[tight], SeedSet::HeldOut);
    let expected: Vec<String> = figures
        .seeds
        .iter()
        .flat_map(|seed| {
            [
                format!(
                    "proof | held-out | seed {} | min_amplitude = {} | box 0.99..inf",
                    seed.seed, seed.min_amplitude
                ),
                format!(
                    "proof | held-out | seed {} | min_cycles = {} | box 1000..inf",
                    seed.seed, seed.min_cycles
                ),
            ]
        })
        .collect();
    assert_eq!(failures, expected);
    assert!(failures[0].starts_with("proof | held-out | seed 101 | min_amplitude = 0."));

    // A survival limit the run cannot meet: full survival against a ceiling of 0.9.
    let capped = DynamicTarget {
        survival: (0.5, 0.9),
        ..row.clone()
    };
    let (_, failures) = run_table(&dir.0, &[capped], SeedSet::HeldOut);
    assert_eq!(
        failures,
        [
            "proof | held-out | all seeds | survival_fraction = 1 (2 of 2 seeds survived) | box \
          0.5..0.9"
        ]
    );

    // A row that is not valid is refused before anything runs, and a row without a file or
    // for a static file is a failure line, not a panic.
    let invalid = DynamicTarget {
        held_out_seeds: 2..=3,
        ..row.clone()
    };
    let (_, failures) = run_table(&dir.0, &[invalid], SeedSet::HeldOut);
    assert_eq!(
        failures,
        [
            "proof | held-out | the row is not valid | proof: seeds [2] are both tuning and \
          held-out seeds"
        ]
    );
    let (_, failures) = run_table(&dir.0, &[proof_row("absent")], SeedSet::HeldOut);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("absent | held-out | does not load | "));
}

#[test]
fn a_report_without_a_population_fails_the_box_and_the_control() {
    // The same run without `population_every`: nothing to judge, which is a failure and not
    // a pass.
    let rules = proof_rules();
    let settings = RunSettings {
        population_every: None,
        steps: 20,
        burn_in: 0,
        ..settings_for(&rules, &PROOF_SHAPE, vec![1])
    };
    let report = run(&rules, &settings).unwrap();
    assert_eq!(Figures::of(&report), None);

    // The row's tuning seeds are the report's one seed, so only the population is missing.
    let row = DynamicTarget {
        tuning_seeds: 1..=1,
        ..proof_row("proof")
    };
    let mut failures = Vec::new();
    check_report(&mut failures, &row, SeedSet::Tuning, &report);
    assert_eq!(
        failures,
        [
            "proof | tuning | all seeds | the report has no population | the run must set \
          population_every"
        ]
    );
    let mut failures = Vec::new();
    check_constant(&mut failures, "proof", "control", &report);
    assert_eq!(
        failures,
        [
            "proof | control | seed 1 | the report has no population | the run must set \
          population_every"
        ]
    );
}

#[test]
fn the_control_passes_rules_without_conversions_and_names_each_colour_that_swings() {
    let seeds = vec![1, 2];
    // Without the conversions nothing changes colour: exactly 0 everywhere.
    let plain = proof_rules().with_conversions(None).unwrap();
    let report = run_shape(&plain, &PROOF_SHAPE, seeds.clone()).unwrap();
    let mut failures = Vec::new();
    check_constant(&mut failures, "plain", "control", &report);
    assert_eq!(failures, Vec::<String>::new());

    // With them every colour of the cycle swings in every seed, and each is named.
    let report = run_shape(&proof_rules(), &PROOF_SHAPE, seeds).unwrap();
    let mut failures = Vec::new();
    check_constant(&mut failures, "proof", "control", &report);
    let expected: Vec<String> = report
        .runs
        .iter()
        .flat_map(|run| {
            let population = run.population.as_ref().unwrap();
            population
                .colours
                .iter()
                .enumerate()
                .map(move |(colour, figures)| {
                    format!(
                        "proof | control | seed {} | amplitude of colour {colour} = {} | \
                         exactly 0 without conversions",
                        run.seed, figures.amplitude
                    )
                })
        })
        .collect();
    assert_eq!(expected.len(), 6);
    assert_eq!(failures, expected);
}

// ---------------------------------------------------------------------------------------------
// What a report says, on reports that were changed by hand
// ---------------------------------------------------------------------------------------------
//
// Added after mutation testing: each test below fails for one change to the scaffolding that
// the real entries, being good, did not notice.

/// The report of the proof entry on the two tuning seeds of [`proof_row`].
fn proof_report() -> Report {
    run_shape(&proof_rules(), &PROOF_SHAPE, vec![1, 2]).unwrap()
}

/// `report` with the seed at `index` made to read as collapsed: not survived, with zeros for
/// both figures, and the summary's survival fraction set to `fraction`.
fn with_dead_seed(mut report: Report, index: usize, fraction: f64) -> Report {
    let population = report.runs[index].population.as_mut().unwrap();
    population.survived = false;
    population.min_amplitude = 0.0;
    population.min_cycles = 0;
    report
        .summary
        .population
        .as_mut()
        .unwrap()
        .survival_fraction = fraction;
    report
}

#[test]
fn a_report_with_a_dead_seed_is_read_as_such_and_fails_a_survival_limit_above_its_fraction() {
    let report = with_dead_seed(proof_report(), 1, 0.5);

    // Both the per-seed flag and the summary's fraction come from the report.
    let figures = Figures::of(&report).unwrap();
    assert_eq!(figures.survival_fraction, 0.5);
    assert_eq!(
        figures
            .seeds
            .iter()
            .map(|seed| (seed.seed, seed.survived))
            .collect::<Vec<_>>(),
        [(1, true), (2, false)]
    );
    assert_eq!(figures.seeds[1].min_amplitude, 0.0);

    // The proof row takes a survival of 0.5, and the dead seed's zeros are not looked at.
    let row = proof_row("proof");
    let mut failures = Vec::new();
    check_report(&mut failures, &row, SeedSet::Tuning, &report);
    assert_eq!(failures, Vec::<String>::new());

    // The limit of the `cycle` row does not take it.
    let strict = DynamicTarget {
        survival: (0.9, 1.0),
        ..row
    };
    let mut failures = Vec::new();
    check_report(&mut failures, &strict, SeedSet::Tuning, &report);
    assert_eq!(
        failures,
        [
            "proof | tuning | all seeds | survival_fraction = 0.5 (1 of 2 seeds survived) | box \
             0.9..1"
        ]
    );

    // A fraction under the limit fails even when every seed's own flag says it survived.
    let mut only_fraction = proof_report();
    only_fraction
        .summary
        .population
        .as_mut()
        .unwrap()
        .survival_fraction = 0.85;
    let mut failures = Vec::new();
    check_report(&mut failures, &strict, SeedSet::Tuning, &only_fraction);
    assert_eq!(
        failures,
        [
            "proof | tuning | all seeds | survival_fraction = 0.85 (2 of 2 seeds survived) | \
             box 0.9..1"
        ]
    );
}

#[test]
fn a_report_of_other_seeds_than_the_rows_fails_the_box() {
    // The tuning seeds' report offered as the held-out run, with figures inside the box.
    let row = proof_row("proof");
    let report = proof_report();
    let mut failures = Vec::new();
    check_report(&mut failures, &row, SeedSet::Tuning, &report);
    assert_eq!(failures, Vec::<String>::new());
    let mut failures = Vec::new();
    check_report(&mut failures, &row, SeedSet::HeldOut, &report);
    assert_eq!(
        failures,
        [
            "proof | held-out | all seeds | the report's seeds are [1, 2] | the row's held-out \
             seeds [101, 102]"
        ]
    );

    // A seed missing, and the right seeds in another order.
    let mut short = report.clone();
    short.runs.pop();
    let mut failures = Vec::new();
    check_report(&mut failures, &row, SeedSet::Tuning, &short);
    assert_eq!(
        failures,
        ["proof | tuning | all seeds | the report's seeds are [1] | the row's tuning seeds [1, 2]"]
    );
    let mut swapped = report;
    swapped.runs.reverse();
    let mut failures = Vec::new();
    check_report(&mut failures, &row, SeedSet::Tuning, &swapped);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("the report's seeds are [2, 1]"));

    // The table runner gives each seed set its own seeds, so it never trips this.
    let dir = Scratch::new("seeds");
    dir.add("proof", true);
    for seeds in [SeedSet::Tuning, SeedSet::HeldOut] {
        let (_, failures) = run_table(&dir.0, std::slice::from_ref(&row), seeds);
        assert_eq!(failures, Vec::<String>::new(), "{}", seeds.name());
    }
}

#[test]
fn the_quick_check_fails_an_entry_whose_conversions_never_happen() {
    // A dynamic file by its table, and inert: every rule has probability 0.
    let rule = |by, from| Conversion {
        by,
        from,
        to: by,
        probability: 0.0,
    };
    let never = ConversionSet::new(20.0, vec![rule(0, 1), rule(1, 2), rule(2, 0)]).unwrap();
    let inert = RuleFile {
        name: "inert".to_owned(),
        description: "A file of the dynamic library's own tests.".to_owned(),
        rules: proof_rules().with_conversions(Some(never)).unwrap(),
    };
    assert!(is_dynamic(&inert));
    let dir = Scratch::new("inert");
    dir.add_file(&inert);

    let expected = [
        "inert | quick | seed 1 | no colour's count changed in 300 steps | a dynamic entry \
         converts",
        "inert | quick | seed 2 | no colour's count changed in 300 steps | a dynamic entry \
         converts",
    ];
    assert_eq!(quick_failures(&dir.0, &[proof_row("inert")]), expected);

    // As a test it fails with those lines; with a good entry beside it, only they are listed.
    dir.add("proof", true);
    assert_eq!(quick_check(&dir.0, &[proof_row("proof")]), Ok(1));
    assert_eq!(quick_check(&dir.0, &[]), Ok(0));
    assert_eq!(
        quick_check(&dir.0, &[proof_row("proof"), proof_row("inert")]),
        Err(format!(
            "quick check (entry | run | what | expected): 2 failure(s)\n{}",
            expected.join("\n")
        ))
    );
}

#[test]
fn the_quick_check_fails_a_report_in_which_a_colour_outside_the_conversions_changes() {
    // Four colours; the conversions are a cycle of 0, 1 and 2, and colour 3 is in no rule.
    let rule = |by, from| Conversion {
        by,
        from,
        to: by,
        probability: 0.2,
    };
    let cycle = ConversionSet::new(20.0, vec![rule(0, 1), rule(1, 2), rule(2, 0)]).unwrap();
    let rules = RuleSet::new(4, vec![0.0; 16], Params::default())
        .unwrap()
        .with_conversions(Some(cycle))
        .unwrap();
    let participating = rules.participating_colours();
    assert_eq!(participating, [0, 1, 2]);

    // A real run: colour 3 keeps its count, and nothing is reported.
    let report = run_shape(&rules, &PROOF_SHAPE, vec![1]).unwrap();
    let check =
        |report: &Report| quick_report_failures("four", &PROOF_SHAPE, &participating, report);
    assert_eq!(check(&report), Vec::<String>::new());

    // The same report with one particle moved from colour 0 to colour 3 in the second record:
    // the sums still hold, and colour 3 is named.
    let mut moved = report.clone();
    let counts = &mut moved.runs[0].population.as_mut().unwrap().counts;
    assert!(counts[0][1] > 0, "{:?}", counts[0]);
    counts[0][1] -= 1;
    counts[3][1] += 1;
    assert_eq!(
        check(&moved),
        [
            "four | quick | seed 1 | the count of colour 3 changed | no conversion rule names it \
             as `from` or `to`"
        ]
    );

    // A report in which no count changes at all, and one whose counts do not add up.
    let mut still = report.clone();
    for series in &mut still.runs[0].population.as_mut().unwrap().counts {
        let first = series[0];
        series.fill(first);
    }
    assert_eq!(
        check(&still),
        [
            "four | quick | seed 1 | no colour's count changed in 300 steps | a dynamic entry \
             converts"
        ]
    );
    let mut lost = report;
    lost.runs[0].population.as_mut().unwrap().counts[1][2] += 1;
    let failures = check(&lost);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("four | quick | seed 1 | the counts of record 2 sum to 301 | "),
        "{failures:?}"
    );
}

#[test]
fn the_control_fails_an_amplitude_that_is_small_and_not_zero() {
    let plain = proof_rules().with_conversions(None).unwrap();
    let mut report = run_shape(&plain, &PROOF_SHAPE, vec![1, 2]).unwrap();
    report.runs[1].population.as_mut().unwrap().colours[2].amplitude = 0.005;
    let mut failures = Vec::new();
    check_constant(&mut failures, "plain", "control", &report);
    assert_eq!(
        failures,
        [
            "plain | control | seed 2 | amplitude of colour 2 = 0.005 | exactly 0 without \
             conversions"
        ]
    );

    // The smallest amplitude there is fails too: the limit is 0, not a tolerance.
    report.runs[1].population.as_mut().unwrap().colours[2].amplitude = f64::MIN_POSITIVE;
    let mut failures = Vec::new();
    check_constant(&mut failures, "plain", "control", &report);
    assert_eq!(failures.len(), 1, "{failures:?}");
}

#[test]
fn the_directory_check_reports_a_row_that_is_not_valid() {
    // The file and the row agree, and the row cannot be run: the directory check says so.
    let entries: Vec<Entry> = vec![("proof".to_owned(), Ok(file_named("proof", true)))];
    assert_eq!(
        library_failures(&entries, &[proof_row("proof")]),
        Vec::<String>::new()
    );
    let invalid = DynamicTarget {
        held_out_seeds: 2..=3,
        ..proof_row("proof")
    };
    assert_eq!(
        library_failures(&entries, std::slice::from_ref(&invalid)),
        ["proof: seeds [2] are both tuning and held-out seeds"]
    );
    // Both kinds of failure together: the files and rows first, then each row's own.
    assert_eq!(
        library_failures(&[], &[invalid]),
        [
            "proof: a row in DYNAMIC that names no file: there is no proof.toml in the library \
             directory",
            "proof: seeds [2] are both tuning and held-out seeds",
        ]
    );
}

#[test]
fn the_full_size_wrapper_passes_a_table_in_its_boxes_and_an_empty_one() {
    let dir = Scratch::new("wrapper-pass");
    dir.add("proof", true);
    run_library(
        "proof, tuning",
        &dir.0,
        &[proof_row("proof")],
        SeedSet::Tuning,
    );
    run_library("nothing", &dir.0, &[], SeedSet::Tuning);
}

#[test]
#[should_panic(expected = "proof | held-out | seed 101 | min_cycles = ")]
fn the_full_size_wrapper_fails_a_table_with_an_entry_outside_its_box() {
    let dir = Scratch::new("wrapper-fail");
    dir.add("proof", true);
    let tight = DynamicTarget {
        min_cycles: at_least(1000.0),
        ..proof_row("proof")
    };
    run_library("proof, held-out", &dir.0, &[tight], SeedSet::HeldOut);
}
