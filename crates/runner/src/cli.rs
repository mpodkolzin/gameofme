//! The `gameofme-run` command line: hand-parsed flags around [`run`](crate::run) and
//! [`score`](crate::adaptation::score).
//!
//! [`execute`] does everything except touch stdout and stderr, so it can be tested without a
//! child process: it returns the text for stdout, or a one-line message and an exit code.
//!
//! The order of work is: parse the arguments, check the settings they give, read the rule
//! file, run. A bad command line is therefore reported before the file is opened.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use gameofme_sim::MetricsConfig;

use crate::adaptation::{score, score_settings};
use crate::{MAX_SEEDS, RunError, RunSettings, Setting, default_jobs, run};

/// Exit code for a rule file that could not be read, parsed or validated, or a run that
/// could not be built.
pub const EXIT_FAILURE: u8 = 1;

/// Exit code for a bad command line.
pub const EXIT_USAGE: u8 = 2;

/// What `--help` prints.
pub const USAGE: &str = "\
gameofme-run <RULE_FILE> [options]

Steps a rule file over several seeds and prints metrics as one JSON document.

  --seeds LIST        numbers and inclusive ranges, comma-separated: 1-5 or 3,7,42   [1-5]
  --steps N           total steps per seed, at most 10000000                         [2000]
  --burn-in N         steps before the first sample              [1000, or --steps if lower]
  --sample-every N    steps between samples, counted back from the last step         [100]
  --particles N       at most 1000000                                                [1000]
  --world WxH         world size, for example 1600x900                               [1600x900]
  --link-radius R     cluster link distance                                          [0.75 * r_repel]
  --min-cluster N     smallest component counted as a cluster                        [10]
  --jobs N            worker threads                                                 [min(seeds, cores)]
  --population-every N
                      also report the count of each colour every N steps, from step 0;
                      at most 100000 records per seed; for a rule file with an
                      [energy] table also the mean energy of each colour at each record
                      and the starvations and conversions after the burn-in          [off]
  --adaptation-trace  for a rule file with an [adaptation] table, also report every
                      reading of the controller and the bias after it; at most
                      100000 readings per seed; no effect on other rule files
  --group-metrics     also report per run, as means over the samples: group_motion, the
                      share of all kinetic energy carried by clusters moving as wholes
                      (0 to 1), and at_speed_cap, the share of particles at 0.99 of
                      max_speed or faster
  --score-starts LIST
                      score the controller in RULE_FILE over these rule files,
                      comma-separated, and print a score document instead; see below
  --pretty            indent the JSON
  --help

For a rule file with an [adaptation] table each run also reports how well the controller
reached and held its band. Its readings always use the default cluster definition, whatever
--link-radius and --min-cluster are.

With --score-starts only the [adaptation] table of RULE_FILE is used. Each start file is run
with that table in place of any of its own, and again with both gains at 0 as the control.
The document has \"kind\": \"adaptation-score\", and:
  score    the mean share of readings in the band (in_band), over all starts and seeds
  passed   true if for every start and seed the band was reached by --burn-in, at least 0.8
           of the readings from there on were in it, and at most 0.2 of the control's were
  starts   per start file, over its seeds: the lowest share held after the burn-in, the mean
           in_band, the latest step at which the band was reached (null if any seed never
           reached it), the highest share held by the control and the highest share of
           readings with the bias at its limit
At least 10 readings of the controller must fall on or after --burn-in, so give --burn-in
when --steps is 1000 or less. The start files must be different files with different names.
It does not go with --sample-every, --link-radius, --min-cluster, --population-every,
--adaptation-trace or --group-metrics, which have no effect on a score. A path cannot
contain a comma.

A flag takes its value as `--flag value` or `--flag=value`. --steps 0 measures the spawn.
The output is the same bytes for the same build, machine, arguments and file.

Exit codes: 0 success; 1 a rule file could not be read, parsed or validated, or has no
[adaptation] table to score, or the run could not be built; 2 bad command line.
";

/// The arguments of a run, as given. `None` means the flag was absent.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The positional argument.
    pub rule_file: PathBuf,
    /// `--seeds`, expanded, in the order written.
    pub seeds: Option<Vec<u64>>,
    /// `--steps`.
    pub steps: Option<u64>,
    /// `--burn-in`.
    pub burn_in: Option<u64>,
    /// `--sample-every`.
    pub sample_every: Option<u64>,
    /// `--particles`.
    pub particles: Option<usize>,
    /// `--world`.
    pub world: Option<(f32, f32)>,
    /// `--link-radius`.
    pub link_radius: Option<f32>,
    /// `--min-cluster`.
    pub min_cluster: Option<usize>,
    /// `--jobs`.
    pub jobs: Option<usize>,
    /// `--population-every`.
    pub population_every: Option<u64>,
    /// `--adaptation-trace`.
    pub adaptation_trace: bool,
    /// `--group-metrics`.
    pub group_metrics: bool,
    /// `--score-starts`, split at the commas, in the order written.
    pub score_starts: Option<Vec<PathBuf>>,
    /// `--pretty`.
    pub pretty: bool,
}

/// What the command line asks for.
// One value per process, so the size of the larger variant costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `--help` was given, anywhere.
    Help,
    /// A run, or a score when [`Options::score_starts`] is set.
    Run(Options),
}

/// A failure of [`execute`]: one line for stderr, without the `error: ` prefix, and the
/// process exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    /// [`EXIT_FAILURE`] or [`EXIT_USAGE`].
    pub code: u8,
    /// What went wrong, naming the flag or the file and the bad value. Never contains a
    /// line break.
    pub message: String,
}

impl CliError {
    fn usage(message: String) -> CliError {
        CliError {
            code: EXIT_USAGE,
            message: one_line(&message),
        }
    }

    fn failure(message: String) -> CliError {
        CliError {
            code: EXIT_FAILURE,
            message: one_line(&message),
        }
    }
}

/// Runs the command line `args` (without the program name) and returns what to print on
/// stdout: the usage for `--help`, otherwise one JSON document and a newline.
pub fn execute(args: &[OsString]) -> Result<String, CliError> {
    let options = match parse_args(args).map_err(CliError::usage)? {
        Command::Help => return Ok(USAGE.to_owned()),
        Command::Run(options) => options,
    };
    if let Some(starts) = &options.score_starts {
        return execute_score(&options, starts);
    }

    // Every check on the settings is independent of the rule file, so they are made first,
    // around a placeholder cluster definition that the file's parameters replace below.
    let settings = settings_from(&options, None);
    settings.validate().map_err(usage_error)?;

    let file = gameofme_rules::load(&options.rule_file)
        .map_err(|error| CliError::failure(error.one_line(&options.rule_file)))?;
    let settings = settings_from(
        &options,
        Some(MetricsConfig::for_params(file.rules.params())),
    );

    let report = run(&file.rules, &settings).map_err(|error| match error {
        RunError::InvalidSetting { .. } => usage_error(error),
        RunError::Build { .. } => CliError::failure(error.to_string()),
    })?;
    let mut json = report.to_json(&file.name, options.pretty);
    json.push('\n');
    Ok(json)
}

/// [`execute`] for a command line with `--score-starts`.
fn execute_score(options: &Options, start_files: &[PathBuf]) -> Result<String, CliError> {
    // The settings are checked before a file is opened, as for a run. The cluster definition
    // of a start file has no effect on a score, so these are also the final ones.
    let settings = score_settings(&settings_from(options, None));
    settings.validate().map_err(usage_error)?;

    let load = |path: &Path| {
        gameofme_rules::load(path).map_err(|error| CliError::failure(error.one_line(path)))
    };
    let file = load(&options.rule_file)?;
    let Some(controller) = file.rules.adaptation() else {
        return Err(CliError::failure(format!(
            "{}: there is no [adaptation] table; --score-starts needs one to score",
            options.rule_file.display()
        )));
    };
    let starts = start_files
        .iter()
        .map(|path| load(path).map(|start| (start.name, start.rules)))
        .collect::<Result<Vec<_>, _>>()?;
    refuse_repeated_files(start_files)?;

    let report = score(controller, &starts, &settings).map_err(usage_error)?;
    let mut json = report.to_json(&file.name, options.pretty);
    json.push('\n');
    Ok(json)
}

/// Refuses two paths that lead to the same file under different spellings, which would count
/// one start double. The files must exist.
fn refuse_repeated_files(paths: &[PathBuf]) -> Result<(), CliError> {
    let mut resolved: Vec<PathBuf> = Vec::with_capacity(paths.len());
    for path in paths {
        let real = path.canonicalize().map_err(|error| {
            CliError::failure(format!("cannot resolve {}: {error}", path.display()))
        })?;
        if let Some(earlier) = resolved.iter().position(|earlier| *earlier == real) {
            return Err(CliError::usage(format!(
                "--score-starts: '{}' and '{}' are the same file",
                paths[earlier].display(),
                path.display()
            )));
        }
        resolved.push(real);
    }
    Ok(())
}

/// The run settings for `options`: the defaults, with every given flag applied.
///
/// `file_metrics` is the default cluster definition from the rule file's parameters; before
/// the file is read, `None` stands in with a link radius of 0, which is always valid.
fn settings_from(options: &Options, file_metrics: Option<MetricsConfig>) -> RunSettings {
    let mut settings = RunSettings::with_metrics(file_metrics.unwrap_or(MetricsConfig {
        link_radius: 0.0,
        min_cluster_size: 10,
    }));
    if let Some(seeds) = &options.seeds {
        settings.seeds = seeds.clone();
    }
    if let Some(steps) = options.steps {
        settings.steps = steps;
    }
    // Without --burn-in, a run shorter than the default burn-in samples its final state
    // only; this is what makes `--steps 0` on its own measure the spawn.
    settings.burn_in = options
        .burn_in
        .unwrap_or_else(|| settings.burn_in.min(settings.steps));
    if let Some(sample_every) = options.sample_every {
        settings.sample_every = sample_every;
    }
    if let Some(particles) = options.particles {
        settings.particles = particles;
    }
    if let Some(world) = options.world {
        settings.world = world;
    }
    if let Some(link_radius) = options.link_radius {
        settings.metrics.link_radius = link_radius;
    }
    if let Some(min_cluster) = options.min_cluster {
        settings.metrics.min_cluster_size = min_cluster;
    }
    settings.jobs = options
        .jobs
        .unwrap_or_else(|| default_jobs(settings.seeds.len()));
    settings.population_every = options.population_every;
    settings.adaptation_trace = options.adaptation_trace;
    settings.group_metrics = options.group_metrics;
    settings
}

/// A rejected setting as a command-line error naming the flag that sets it.
fn usage_error(error: RunError) -> CliError {
    let flag = match &error {
        RunError::InvalidSetting { setting, .. } => match setting {
            Setting::World => "--world",
            Setting::Particles => "--particles",
            // There is no flag for the timestep; the default is always valid.
            Setting::Dt => "dt",
            Setting::Steps => "--steps",
            Setting::BurnIn => "--burn-in",
            Setting::SampleEvery => "--sample-every",
            Setting::Seeds => "--seeds",
            Setting::LinkRadius => "--link-radius",
            Setting::Jobs => "--jobs",
            Setting::PopulationEvery => "--population-every",
            Setting::AdaptationTrace => "--adaptation-trace",
            // There is no flag for the controller; one from a rule file is always valid.
            Setting::Controller => "controller",
            Setting::ScoreStarts => "--score-starts",
        },
        RunError::Build { .. } => return CliError::failure(error.to_string()),
    };
    CliError::usage(format!("{flag}: {error}"))
}

/// Replaces line breaks, so that a message built from a path or an operating-system error
/// is still one line.
fn one_line(message: &str) -> String {
    message.replace(['\n', '\r'], " ")
}

/// The flags that take a value, in the order of the usage text.
const VALUE_FLAGS: [&str; 11] = [
    "--seeds",
    "--steps",
    "--burn-in",
    "--sample-every",
    "--particles",
    "--world",
    "--link-radius",
    "--min-cluster",
    "--jobs",
    "--population-every",
    "--score-starts",
];

/// The flags that take no value.
const SWITCHES: [&str; 4] = [
    "--adaptation-trace",
    "--group-metrics",
    "--pretty",
    "--help",
];

/// The flags that have no effect on a score, and so are refused next to `--score-starts`.
const NOT_WITH_SCORE: [&str; 6] = [
    "--sample-every",
    "--link-radius",
    "--min-cluster",
    "--population-every",
    "--adaptation-trace",
    "--group-metrics",
];

/// Parses the arguments (without the program name).
///
/// - `--help` anywhere gives [`Command::Help`], whatever else is on the line.
/// - An argument starting with `-` (other than a lone `-`) is a flag; a file whose name
///   starts with `-` can be given as `./-name`.
/// - A value flag takes the rest of its argument after `=`, or the whole next argument,
///   even one starting with `-`.
///
/// The error is one message naming the flag and the bad value. Only the form of each value
/// is checked here; ranges (a particle count above the cap, a world of zero size) are
/// checked by [`RunSettings::validate`].
pub fn parse_args(args: &[OsString]) -> Result<Command, String> {
    if args.iter().any(|arg| arg == "--help") {
        return Ok(Command::Help);
    }

    let mut rule_file: Option<PathBuf> = None;
    let mut seen: Vec<&str> = Vec::new();
    let mut options = Options {
        rule_file: PathBuf::new(),
        seeds: None,
        steps: None,
        burn_in: None,
        sample_every: None,
        particles: None,
        world: None,
        link_radius: None,
        min_cluster: None,
        jobs: None,
        population_every: None,
        adaptation_trace: false,
        group_metrics: false,
        score_starts: None,
        pretty: false,
    };

    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let text = arg.to_str();
        let is_flag = match text {
            Some(text) => text.starts_with('-') && text != "-",
            // Not UTF-8: flags are ASCII, so this can only be a path.
            None => false,
        };
        if !is_flag {
            if let Some(first) = &rule_file {
                return Err(format!(
                    "unexpected argument '{}': the rule file is already '{}', and exactly \
                     one is taken",
                    Path::new(arg).display(),
                    first.display()
                ));
            }
            rule_file = Some(PathBuf::from(arg));
            continue;
        }
        let text = text.unwrap_or_default();
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (text, None),
        };

        let known = VALUE_FLAGS
            .iter()
            .chain(&SWITCHES)
            .copied()
            .find(|known| *known == name);
        let Some(flag) = known else {
            return Err(format!("unknown flag '{name}'; see --help for the flags"));
        };
        if seen.contains(&flag) {
            return Err(format!("{flag} is given more than once"));
        }
        seen.push(flag);

        if SWITCHES.contains(&flag) {
            if inline.is_some() {
                return Err(format!("{flag} takes no value, but got '{text}'"));
            }
            // `--help` returned above; `--help=x` was rejected just now.
            match flag {
                "--adaptation-trace" => options.adaptation_trace = true,
                "--group-metrics" => options.group_metrics = true,
                "--pretty" => options.pretty = true,
                _ => unreachable!("every switch is handled"),
            }
            continue;
        }

        let value = match inline {
            Some(value) => value,
            None => match rest.next() {
                Some(next) => next
                    .to_str()
                    .ok_or_else(|| format!("{flag}: the value is not valid UTF-8"))?,
                None => return Err(format!("{flag} needs a value")),
            },
        };
        let named = |message: String| format!("{flag}: {message}");
        match flag {
            "--seeds" => options.seeds = Some(parse_seeds(value).map_err(named)?),
            "--steps" => options.steps = Some(parse_whole(value).map_err(named)?),
            "--burn-in" => options.burn_in = Some(parse_whole(value).map_err(named)?),
            "--sample-every" => options.sample_every = Some(parse_whole(value).map_err(named)?),
            "--particles" => options.particles = Some(parse_count(value).map_err(named)?),
            "--world" => options.world = Some(parse_world(value).map_err(named)?),
            "--link-radius" => options.link_radius = Some(parse_number(value).map_err(named)?),
            "--min-cluster" => options.min_cluster = Some(parse_count(value).map_err(named)?),
            "--jobs" => options.jobs = Some(parse_count(value).map_err(named)?),
            "--population-every" => {
                options.population_every = Some(parse_whole(value).map_err(named)?);
            }
            "--score-starts" => options.score_starts = Some(parse_files(value).map_err(named)?),
            _ => unreachable!("every value flag is handled"),
        }
    }

    if options.score_starts.is_some()
        && let Some(flag) = NOT_WITH_SCORE.iter().find(|flag| seen.contains(flag))
    {
        return Err(format!(
            "{flag} has no effect on a score; leave it out with --score-starts"
        ));
    }

    match rule_file {
        Some(rule_file) => {
            options.rule_file = rule_file;
            Ok(Command::Run(options))
        }
        None => Err("no rule file given; usage: gameofme-run <RULE_FILE> [options]".to_owned()),
    }
}

/// A whole number written in decimal digits only: no sign, no exponent, no separators.
pub(crate) fn parse_whole(text: &str) -> Result<u64, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "'{text}' is not a whole number; use decimal digits only"
        ));
    }
    text.parse::<u64>()
        .map_err(|_| format!("'{text}' is too large; the largest value is {}", u64::MAX))
}

/// A whole number that fits a `usize`.
pub(crate) fn parse_count(text: &str) -> Result<usize, String> {
    let value = parse_whole(text)?;
    usize::try_from(value)
        .map_err(|_| format!("'{text}' is too large; the largest value is {}", usize::MAX))
}

/// A decimal number. `nan` and `inf` parse here and are rejected by the range checks.
fn parse_number(text: &str) -> Result<f32, String> {
    text.parse::<f32>()
        .map_err(|_| format!("'{text}' is not a number"))
}

/// `WxH`, two numbers around a lowercase `x`.
fn parse_world(text: &str) -> Result<(f32, f32), String> {
    let form = || format!("'{text}' is not a world size; write WIDTHxHEIGHT, for example 1600x900");
    let (width, height) = text.split_once('x').ok_or_else(form)?;
    let width = width.parse::<f32>().map_err(|_| form())?;
    let height = height.parse::<f32>().map_err(|_| form())?;
    Ok((width, height))
}

/// A comma-separated list of paths, in the order written. Rejects an empty entry and a path
/// written twice, which would count one start double.
fn parse_files(text: &str) -> Result<Vec<PathBuf>, String> {
    let entries: Vec<&str> = text.split(',').collect();
    if entries.contains(&"") {
        return Err(format!(
            "'{text}' has an empty entry; write rule files separated by commas"
        ));
    }
    for (index, entry) in entries.iter().enumerate() {
        if entries[..index].contains(entry) {
            return Err(format!("'{entry}' is listed more than once"));
        }
    }
    Ok(entries.into_iter().map(PathBuf::from).collect())
}

/// A comma-separated list of seeds and inclusive ranges, in the order written.
///
/// Rejects an empty entry, a range that runs backwards, a seed listed twice and more than
/// [`MAX_SEEDS`] seeds; the count is checked before a range is expanded, so `1-99999999999`
/// allocates nothing.
fn parse_seeds(text: &str) -> Result<Vec<u64>, String> {
    let too_many = || format!("'{text}' lists more than {MAX_SEEDS} seeds, the most allowed");
    let mut seeds: Vec<u64> = Vec::new();
    for entry in text.split(',') {
        if entry.is_empty() {
            return Err(format!(
                "'{text}' has an empty entry; write numbers and ranges such as 1-5 or 3,7,42"
            ));
        }
        let (first, last) = match entry.split_once('-') {
            Some((first, last)) => {
                let bound = |bound: &str| {
                    parse_whole(bound)
                        .map_err(|message| format!("in the range '{entry}', {message}"))
                };
                (bound(first)?, bound(last)?)
            }
            None => {
                let seed = parse_whole(entry)?;
                (seed, seed)
            }
        };
        if first > last {
            return Err(format!(
                "the range '{entry}' runs backwards; write the smaller seed first"
            ));
        }
        if last - first >= MAX_SEEDS as u64 {
            return Err(too_many());
        }
        seeds.extend(first..=last);
        if seeds.len() > MAX_SEEDS {
            return Err(too_many());
        }
    }
    let mut sorted = seeds.clone();
    sorted.sort_unstable();
    if let Some(pair) = sorted.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(format!("seed {} is listed more than once", pair[0]));
    }
    Ok(seeds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &[&str]) -> Vec<OsString> {
        line.iter().map(OsString::from).collect()
    }

    fn options(line: &[&str]) -> Options {
        match parse_args(&args(line)) {
            Ok(Command::Run(options)) => options,
            other => panic!("expected a run for {line:?}, got {other:?}"),
        }
    }

    fn error(line: &[&str]) -> String {
        match parse_args(&args(line)) {
            Err(message) => message,
            other => panic!("expected an error for {line:?}, got {other:?}"),
        }
    }

    #[test]
    fn a_lone_rule_file_leaves_every_flag_absent() {
        assert_eq!(
            options(&["rules/sample.toml"]),
            Options {
                rule_file: PathBuf::from("rules/sample.toml"),
                seeds: None,
                steps: None,
                burn_in: None,
                sample_every: None,
                particles: None,
                world: None,
                link_radius: None,
                min_cluster: None,
                jobs: None,
                population_every: None,
                adaptation_trace: false,
                group_metrics: false,
                score_starts: None,
                pretty: false,
            }
        );
    }

    #[test]
    fn every_flag_is_read_in_both_forms() {
        let expected = Options {
            rule_file: PathBuf::from("a.toml"),
            seeds: Some(vec![3, 7, 42]),
            steps: Some(500),
            burn_in: Some(300),
            sample_every: Some(50),
            particles: Some(300),
            world: Some((876.0, 493.5)),
            link_radius: Some(12.5),
            min_cluster: Some(4),
            jobs: Some(2),
            population_every: Some(25),
            adaptation_trace: true,
            group_metrics: true,
            score_starts: None,
            pretty: true,
        };
        let spaced = options(&[
            "--seeds",
            "3,7,42",
            "--steps",
            "500",
            "--burn-in",
            "300",
            "--sample-every",
            "50",
            "a.toml",
            "--particles",
            "300",
            "--world",
            "876x493.5",
            "--link-radius",
            "12.5",
            "--min-cluster",
            "4",
            "--jobs",
            "2",
            "--population-every",
            "25",
            "--adaptation-trace",
            "--group-metrics",
            "--pretty",
        ]);
        assert_eq!(spaced, expected);
        let inline = options(&[
            "a.toml",
            "--pretty",
            "--seeds=3,7,42",
            "--steps=500",
            "--burn-in=300",
            "--sample-every=50",
            "--particles=300",
            "--world=876x493.5",
            "--link-radius=12.5",
            "--min-cluster=4",
            "--jobs=2",
            "--population-every=25",
            "--adaptation-trace",
            "--group-metrics",
        ]);
        assert_eq!(inline, expected);
    }

    #[test]
    fn the_start_files_are_split_at_the_commas() {
        let expected = Some(vec![PathBuf::from("b.toml"), PathBuf::from("dir/c d.toml")]);
        for line in [
            &["a.toml", "--score-starts", "b.toml,dir/c d.toml"][..],
            &["--score-starts=b.toml,dir/c d.toml", "a.toml", "--jobs=2"],
        ] {
            let options = options(line);
            assert_eq!(options.score_starts, expected);
            assert_eq!(options.rule_file, PathBuf::from("a.toml"));
        }
    }

    #[test]
    fn flags_without_effect_on_a_score_are_refused_next_to_it() {
        for flag in NOT_WITH_SCORE {
            let mut line = vec!["a.toml", flag];
            if VALUE_FLAGS.contains(&flag) {
                line.push("5");
            }
            // Fine on its own, refused with a score.
            options(&line);
            line.extend(["--score-starts", "b.toml"]);
            assert_eq!(
                error(&line),
                format!("{flag} has no effect on a score; leave it out with --score-starts")
            );
        }
    }

    #[test]
    fn the_usage_names_the_limits_of_a_score() {
        use crate::adaptation::{PASS_MAX_CONTROL_HELD, PASS_MIN_HELD, REACH_READINGS};
        assert!(USAGE.contains(&format!("At least {REACH_READINGS} readings")));
        assert!(USAGE.contains(&format!("at least {PASS_MIN_HELD}\n")));
        assert!(USAGE.contains(&format!("at most {PASS_MAX_CONTROL_HELD} ")));
    }

    #[test]
    fn help_wins_wherever_it_is() {
        assert_eq!(parse_args(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(
            parse_args(&args(&["a.toml", "--bogus", "--help"])),
            Ok(Command::Help)
        );
        assert!(error(&["a.toml", "--help=yes"]).contains("--help"));
    }

    #[test]
    fn seed_lists_expand_in_the_order_written() {
        let seeds = |text: &str| parse_seeds(text);
        assert_eq!(seeds("1-5"), Ok(vec![1, 2, 3, 4, 5]));
        assert_eq!(seeds("3,7,42"), Ok(vec![3, 7, 42]));
        assert_eq!(seeds("9,1-3,5-5"), Ok(vec![9, 1, 2, 3, 5]));
        assert_eq!(seeds("0"), Ok(vec![0]));
        assert_eq!(seeds("18446744073709551615"), Ok(vec![u64::MAX]));
        assert_eq!(
            seeds("18446744073709551614-18446744073709551615"),
            Ok(vec![u64::MAX - 1, u64::MAX])
        );
        assert_eq!(seeds("1-1000").map(|seeds| seeds.len()), Ok(1000));
    }

    #[test]
    fn bad_seed_lists_say_what_is_wrong() {
        for (text, needle) in [
            ("", "empty entry"),
            ("1,,2", "empty entry"),
            ("1,", "empty entry"),
            ("5-1", "runs backwards"),
            ("1-", "''"),
            ("-5", "''"),
            ("1-2-3", "'2-3'"),
            ("a", "'a'"),
            ("1,x", "'x'"),
            ("+1", "'+1'"),
            ("1e3", "'1e3'"),
            ("18446744073709551616", "too large"),
            ("1-1001", "more than 1000"),
            ("1-100000", "more than 1000"),
            ("0-18446744073709551615", "more than 1000"),
            ("1-600,601-1001", "more than 1000"),
            ("1,2,1", "seed 1 is listed more than once"),
            ("1-3,2", "seed 2 is listed more than once"),
        ] {
            let message = parse_seeds(text).unwrap_err();
            assert!(message.contains(needle), "{text:?} gave {message:?}");
        }
    }

    #[test]
    fn whole_numbers_are_digits_only() {
        assert_eq!(parse_whole("0"), Ok(0));
        assert_eq!(parse_whole("007"), Ok(7));
        assert_eq!(parse_whole("18446744073709551615"), Ok(u64::MAX));
        for text in ["", "-1", "+1", "1e3", "1.0", "1_000", "0x10", " 1", "١"] {
            assert!(parse_whole(text).is_err(), "{text:?}");
        }
        assert!(
            parse_whole("18446744073709551616")
                .unwrap_err()
                .contains("too large")
        );
    }

    #[test]
    fn world_sizes_are_two_numbers_around_an_x() {
        assert_eq!(parse_world("1600x900"), Ok((1600.0, 900.0)));
        assert_eq!(parse_world("0.5x1e3"), Ok((0.5, 1000.0)));
        // Well-formed but unusable sizes parse; the range check rejects them.
        assert_eq!(parse_world("0x0"), Ok((0.0, 0.0)));
        assert_eq!(parse_world("infx1"), Ok((f32::INFINITY, 1.0)));
        assert!(parse_world("NaNxNaN").is_ok_and(|(w, h)| w.is_nan() && h.is_nan()));
        for text in ["", "1600", "1600x", "x900", "1600X900", "1600x900x2", "axb"] {
            let message = parse_world(text).unwrap_err();
            assert!(
                message.contains("WIDTHxHEIGHT"),
                "{text:?} gave {message:?}"
            );
        }
    }

    #[test]
    fn a_value_may_start_with_a_dash_and_is_then_judged_as_a_value() {
        assert_eq!(
            options(&["a.toml", "--link-radius", "-1"]).link_radius,
            Some(-1.0)
        );
        let message = error(&["a.toml", "--particles", "-1"]);
        assert!(message.contains("--particles") && message.contains("'-1'"));
    }

    #[test]
    fn command_line_mistakes_name_the_flag() {
        for (line, needles) in [
            (
                &["a.toml", "--steps"][..],
                &["--steps", "needs a value"][..],
            ),
            (
                &["a.toml", "--steps", "1", "--steps", "2"],
                &["--steps", "more than once"],
            ),
            (
                &["a.toml", "--steps=1", "--steps", "2"],
                &["--steps", "more than once"],
            ),
            (
                &["a.toml", "--pretty", "--pretty"],
                &["--pretty", "more than once"],
            ),
            (&["a.toml", "--pretty=yes"], &["--pretty", "takes no value"]),
            (
                &["a.toml", "--adaptation-trace=1"],
                &["--adaptation-trace", "takes no value"],
            ),
            (
                &["a.toml", "--adaptation-trace", "--adaptation-trace"],
                &["--adaptation-trace", "more than once"],
            ),
            (
                &["a.toml", "--group-metrics=1"],
                &["--group-metrics", "takes no value"],
            ),
            (
                &["a.toml", "--group-metrics", "--group-metrics"],
                &["--group-metrics", "more than once"],
            ),
            (&["a.toml", "--stpes", "5"], &["unknown flag", "'--stpes'"]),
            (&["a.toml", "-h"], &["unknown flag", "'-h'"]),
            (&["a.toml", "--"], &["unknown flag", "'--'"]),
            (&["a.toml", "--dt", "0.1"], &["unknown flag", "'--dt'"]),
            (
                &["a.toml", "b.toml"],
                &["'b.toml'", "'a.toml'", "exactly one"],
            ),
            (&[], &["no rule file"]),
            (&["--pretty"], &["no rule file"]),
            (&["a.toml", "--steps", "abc"], &["--steps", "'abc'"]),
            (&["a.toml", "--steps="], &["--steps", "''"]),
            (&["a.toml", "--burn-in", "1.5"], &["--burn-in", "'1.5'"]),
            (
                &["a.toml", "--sample-every", "x"],
                &["--sample-every", "'x'"],
            ),
            (&["a.toml", "--particles", "1e3"], &["--particles", "'1e3'"]),
            (
                &["a.toml", "--particles", "18446744073709551616"],
                &["--particles", "too large"],
            ),
            (&["a.toml", "--world", "1600"], &["--world", "'1600'"]),
            (
                &["a.toml", "--link-radius", "wide"],
                &["--link-radius", "'wide'"],
            ),
            (
                &["a.toml", "--min-cluster", "-3"],
                &["--min-cluster", "'-3'"],
            ),
            (&["a.toml", "--jobs", "many"], &["--jobs", "'many'"]),
            (&["a.toml", "--seeds", "1,1"], &["--seeds", "seed 1"]),
            (
                &["a.toml", "--population-every"],
                &["--population-every", "needs a value"],
            ),
            (
                &["a.toml", "--population-every", "often"],
                &["--population-every", "'often'"],
            ),
            (
                &["a.toml", "--population-every", "-1"],
                &["--population-every", "'-1'"],
            ),
            (
                &["a.toml", "--population-every=5", "--population-every", "6"],
                &["--population-every", "more than once"],
            ),
        ] {
            let message = error(line);
            for needle in needles {
                assert!(message.contains(needle), "{line:?} gave {message:?}");
            }
        }
    }

    #[test]
    fn a_lone_dash_is_a_file_name() {
        assert_eq!(options(&["-"]).rule_file, PathBuf::from("-"));
    }

    #[test]
    fn burn_in_defaults_to_the_shorter_of_1000_and_steps() {
        let settings = |line: &[&str]| settings_from(&options(line), None);
        assert_eq!(settings(&["a.toml"]).burn_in, 1000);
        assert_eq!(settings(&["a.toml", "--steps", "5000"]).burn_in, 1000);
        assert_eq!(settings(&["a.toml", "--steps", "60"]).burn_in, 60);
        assert_eq!(settings(&["a.toml", "--steps", "0"]).burn_in, 0);
        // An explicit value is kept, so that validation can reject it.
        assert_eq!(
            settings(&["a.toml", "--steps", "60", "--burn-in", "70"]).burn_in,
            70
        );
    }

    #[test]
    fn jobs_default_to_one_per_seed_up_to_the_cores() {
        let settings = |line: &[&str]| settings_from(&options(line), None);
        assert_eq!(settings(&["a.toml", "--seeds", "7"]).jobs, 1);
        assert_eq!(
            settings(&["a.toml", "--seeds", "1-2", "--jobs", "64"]).jobs,
            64
        );
        let many = settings(&["a.toml", "--seeds", "1-1000"]).jobs;
        assert!((1..=1000).contains(&many));
    }

    #[test]
    fn the_file_supplies_the_cluster_definition_unless_a_flag_does() {
        let from_file = MetricsConfig {
            link_radius: 7.5,
            min_cluster_size: 10,
        };
        let plain = settings_from(&options(&["a.toml"]), Some(from_file));
        assert_eq!(plain.metrics, from_file);
        let flagged = settings_from(
            &options(&["a.toml", "--link-radius", "3", "--min-cluster", "2"]),
            Some(from_file),
        );
        assert_eq!(flagged.metrics.link_radius, 3.0);
        assert_eq!(flagged.metrics.min_cluster_size, 2);
    }

    #[test]
    fn errors_are_one_line() {
        assert_eq!(one_line("a\nb\r\nc"), "a b  c");
        let error = CliError::failure("first\nsecond".to_owned());
        assert_eq!(error.message, "first second");
        assert_eq!(error.code, EXIT_FAILURE);
    }

    #[test]
    fn a_step_count_above_the_cap_is_a_usage_error_naming_the_flag() {
        let above = (crate::MAX_STEPS + 1).to_string();
        let error = execute(&args(&["no-such-file.toml", "--steps", &above])).unwrap_err();
        assert_eq!(error.code, EXIT_USAGE);
        assert_eq!(
            error.message,
            "--steps: steps is 10000001; at most 10000000 are allowed"
        );
        // The usage text names the same cap.
        assert!(USAGE.contains(&format!("at most {}", crate::MAX_STEPS)));
    }

    #[test]
    fn the_population_flag_sets_the_setting_and_is_off_without_it() {
        let settings = |line: &[&str]| settings_from(&options(line), None);
        assert_eq!(settings(&["a.toml"]).population_every, None);
        assert_eq!(
            settings(&["a.toml", "--population-every", "100"]).population_every,
            Some(100)
        );
        // Zero is kept, so that validation can reject it.
        assert_eq!(
            settings(&["a.toml", "--population-every=0"]).population_every,
            Some(0)
        );
    }

    #[test]
    fn a_bad_population_interval_is_a_usage_error_naming_the_flag() {
        let zero = execute(&args(&["no-such-file.toml", "--population-every", "0"])).unwrap_err();
        assert_eq!(zero.code, EXIT_USAGE);
        assert_eq!(
            zero.message,
            "--population-every: population_every is 0; it must be at least 1"
        );
        let many = execute(&args(&[
            "no-such-file.toml",
            "--steps",
            "100000",
            "--population-every",
            "1",
        ]))
        .unwrap_err();
        assert_eq!(many.code, EXIT_USAGE);
        assert_eq!(
            many.message,
            "--population-every: steps 100000 and population_every 1 give 100001 population \
             records; at most 100000 are allowed, so raise population_every"
        );
        // The usage text names the same cap.
        assert!(USAGE.contains(&format!("at most {}", crate::MAX_POPULATION_RECORDS)));
    }

    #[test]
    fn the_switches_are_independent() {
        let traced = options(&["a.toml", "--adaptation-trace"]);
        assert_eq!((traced.adaptation_trace, traced.pretty), (true, false));
        assert!(settings_from(&traced, None).adaptation_trace);
        let pretty = options(&["a.toml", "--pretty"]);
        assert_eq!((pretty.adaptation_trace, pretty.pretty), (false, true));
        assert!(!settings_from(&pretty, None).adaptation_trace);
        for other in [&traced, &pretty] {
            assert!(!other.group_metrics && !settings_from(other, None).group_metrics);
        }
        let grouped = options(&["a.toml", "--group-metrics"]);
        assert_eq!((grouped.adaptation_trace, grouped.pretty), (false, false));
        assert!(grouped.group_metrics && settings_from(&grouped, None).group_metrics);
    }

    #[test]
    fn usage_lists_every_flag() {
        for flag in VALUE_FLAGS.iter().chain(&SWITCHES) {
            assert!(USAGE.contains(flag), "{flag} is missing from the usage");
        }
        assert_eq!(execute(&args(&["--help"])), Ok(USAGE.to_owned()));
    }
}
