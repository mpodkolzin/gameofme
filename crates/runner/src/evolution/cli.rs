//! The `gameofme-evolve` command line: `start`, `resume`, `step` and `show` around
//! [`store`](super::store), and `confirm`, `holdout` and `compare` around
//! [`judge`](super::judge).
//!
//! [`execute`] returns an exit code with the text for stdout or a message, and writes progress to
//! the writer it is given. Times are measured here and go nowhere else: no file and no result
//! depends on them.
//!
//! # Where the marker of the held-out test is
//!
//! At `evolution-runs/holdout-6001-6016.json` in the repository this program was **built from**:
//! the path is fixed when it is compiled. So it does not depend on the working directory, on
//! where the runs are, or on where the program was copied to. If that repository is not there any
//! more, the test is refused. It cannot see that the marker was deleted (`evolution-runs/` is
//! ignored by git, so `git clean -x` would do it), or that another clone or worktree with its own
//! build has spent the seeds.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use gameofme_sim::RuleSet;
use serde::Serialize;

use super::archive::{
    CandidateId, EvaluateError, Operator, Outcome, Panic, Protocol, Strategy, Verdict,
    measure_ungated_watched,
};
use super::brief;
use super::judge::{
    AttemptResult, COMPARED_GENERATIONS, COMPARISON_SEEDS, CONFIRM_SEEDS, CellConfirmation,
    ComparisonFile, ConfirmFile, Contest, ContestResult, Entrant, Entry, HOLDOUT_SEEDS,
    HoldoutFile, HoldoutMarker, HoldoutPlan, TARGET_HASHES, TARGETS, WINS_NEEDED, check_comparable,
    protocol_on, score_run,
};
use super::measure::{Cell, Gate, Run, SeedFigures};
use super::proposal::{self, MAX_EXPECTATION, one_line};
use super::store::{
    CONFIRMATION, HOLDOUT, HOLDOUT_PLAN, History, MAX_GENERATIONS, MAX_POPULATION, Manifest,
    Scored, Store, StoreError, hash_of, is_unfinished_start, publish, render, sync_dir,
};
use crate::cli::{EXIT_FAILURE, EXIT_USAGE, parse_count, parse_whole};
use crate::{RunError, Setting, default_jobs};

/// The number of cells an archive can fill.
pub(super) const CELLS: usize = 16;

/// The exit code of a search that `--max-hours` stopped before it had all its generations.
pub const EXIT_STOPPED: u8 = 3;

/// What `--help` prints.
pub const USAGE: &str = "\
gameofme-evolve start DIR --seed N --generations G --population P [options]
gameofme-evolve resume DIR --generations G [--jobs N] [--max-hours H]
gameofme-evolve step DIR --proposals PDIR [--jobs N]
gameofme-evolve show DIR
gameofme-evolve confirm DIR [--jobs N]
gameofme-evolve holdout DIR --run ID [--below-bar] [--jobs N]
gameofme-evolve compare DIR DIR ... [--jobs N]

Evolves rule sets and keeps the best of each kind of behaviour. A run is a directory with a
manifest and one file per generation.

  start     creates DIR, which must not exist, and makes generations 1 to G
  resume    goes on with the run in DIR until it has G generations, which may be more than it
            was started for; the number asked for is not recorded, so it must be given. A run
            that confirm or holdout has judged gets no more generations
  step      external runs only: makes the next generation from the rule files in PDIR, which it
            only reads. Each file takes one of the P places of the generation, in the order of
            the bytes of the names; names that start with a dot are ignored. A file that is no
            rule set evolution could have made, and a place without a file, are recorded with the
            reason and use up their place. More than P files, or a PDIR without one regular file
            named *.toml, are refused before anything runs. The description in a file is kept as what its author expects, up to
            500 characters. A file must be a regular one, named *.toml, of at most 16384 bytes.
            An external run has at most 10 generations, the first included
  show      prints the run's id, the archive and the outcomes of the last generation as JSON; for
            an external run in words, and without the seeds

  confirm   runs the best rule set of each cell on 16 new seeds, 5001 to 5016. One that fails a
            gate or leaves its cell gives way to the one it had replaced, up to three in all.
            Writes DIR/confirm.json and the confirmed rule sets as DIR/elites/<cell>.toml. It
            can take over half an hour, and nothing is stored before its end, or at all if the
            run gains a generation meanwhile. Prints the run's id, and which of the four cells
            of holdout have a confirmed rule set. Does nothing if all of it is there already
  holdout   the final test, ONCE EVER, for one run: the confirmed rule sets of four cells against
            the library's chasers, herds, drifters and boil on seeds 6001 to 6016. Reads the
            library from rules/ in the working directory, whose four files must be unchanged.
            Marks the seeds as spent, in evolution-runs/ of the repository this program was
            built from; from then on every other run is refused. Then writes
            DIR/holdout-started.json, runs, and writes DIR/holdout.json. If it is cut short,
            nothing has been shown, and the same command repeats it, but only with the same rule
            sets, settings and build. Refused when fewer than 3 of the four cells have a
            confirmed rule set, because 3 must be won; see --below-bar
  compare   scores the last archives of runs of different strategies on seeds 6101 to 6108. The
            runs must have the same sizes and the same build. Writes comparison.json into the
            first DIR. It names winners only among strategies with 3 runs each, of 10 generations
            of 24, with the same three run seeds; anything else gets scores

  --seed N          the run's seed: the same seed and sizes give the same run
  --generations G   the generations the run has at the end, at most 9999
  --population P    candidates per generation, at most 10000
  --strategy S      evolve: children of the archive's rule sets, and some random ones
                    random: random rule sets only, as a control
                    external: generation 1, which is random, is made here, and the others by
                    step, from rule files that somebody else writes              [evolve]
  --proposals PDIR  a directory of rule files, not inside a run
  --run ID          the id of the run to test, from show or confirm
  --below-bar       run holdout although fewer than 3 cells can be won, so that it is certain to
                    miss its bar and spends the seeds for good. That is for the user to decide,
                    never for a script or an agent. The result file records it
  --jobs N          worker threads                                               [all cores]
  --max-hours H     start no further generation after this many hours; at least one is made.
                    Time in which the machine sleeps may not count
  --help

The seed, the population and the strategy of a run cannot change. --generations, --jobs and
--max-hours only say when to stop and how fast to go, and leave no trace in the files.

A flag takes its value as `--flag value` or `--flag=value`. Progress goes to stderr, for a
search a line per generation; its times are wall-clock times, and `idle` is the share of the
workers' time in which they had no simulation to do. A search can be killed at any moment: it
loses only the generation in progress. Closing the terminal kills it, unless it was started with
nohup. Only the build that started a run can resume or judge it, on the same machine. No file is
ever replaced.

A candidate whose simulation panics, which is a bug in this program, is rejected and recorded, with
a WARNING on stderr, and the search goes on.

Exit codes:
  0  success. For start and resume: the run has the generations asked for (an external run: its
     generation 1)
  1  the run could not be read, stored or continued, or a simulation failed
  2  bad command line
  3  start and resume only: stopped by --max-hours with generations still to make; resume goes on
";

/// A failure of [`execute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    /// [`EXIT_FAILURE`] or [`EXIT_USAGE`].
    pub code: u8,
    /// What went wrong, without the `error: ` prefix. One line, except that a failed simulation
    /// is followed by its rule file.
    pub message: String,
}

impl CliError {
    fn usage(message: String) -> CliError {
        CliError {
            code: EXIT_USAGE,
            message,
        }
    }

    fn failure(message: String) -> CliError {
        CliError {
            code: EXIT_FAILURE,
            message,
        }
    }
}

impl From<StoreError> for CliError {
    fn from(error: StoreError) -> CliError {
        match error {
            StoreError::Settings(message) => CliError::usage(message),
            other => CliError::failure(other.to_string()),
        }
    }
}

/// What a command that did not fail leaves for the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// The text for stdout; empty except for `show` and `--help`.
    pub stdout: String,
    /// 0, or [`EXIT_STOPPED`].
    pub code: u8,
}

impl Finished {
    fn printing(stdout: String) -> Finished {
        Finished { stdout, code: 0 }
    }

    fn silent(code: u8) -> Finished {
        Finished {
            stdout: String::new(),
            code,
        }
    }
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq)]
enum Command {
    Help,
    Start {
        dir: PathBuf,
        seed: u64,
        population: usize,
        strategy: Strategy,
        limits: Limits,
    },
    Resume {
        dir: PathBuf,
        limits: Limits,
    },
    Step {
        dir: PathBuf,
        proposals: PathBuf,
        jobs: usize,
    },
    Show {
        dir: PathBuf,
    },
    Confirm {
        dir: PathBuf,
        jobs: usize,
    },
    Holdout {
        dir: PathBuf,
        run: String,
        below_bar: bool,
        jobs: usize,
    },
    Compare {
        dirs: Vec<PathBuf>,
        jobs: usize,
    },
}

/// What no flag sets, so that tests can: everything about the simulations, and where the
/// library is.
struct Settings {
    /// The protocol of a new run. A run is judged at the settings in its manifest, on the seeds
    /// below.
    search: Protocol,
    confirm_seeds: Vec<u64>,
    holdout_seeds: Vec<u64>,
    comparison_seeds: Vec<u64>,
    library: PathBuf,
    /// The marker of the held-out test, the same for all runs. The directory above its own must
    /// be there.
    holdout_marker: PathBuf,
}

impl Settings {
    /// The settings of the design.
    fn design() -> Settings {
        Settings {
            search: Protocol::selection(),
            confirm_seeds: CONFIRM_SEEDS.collect(),
            holdout_seeds: HOLDOUT_SEEDS.collect(),
            comparison_seeds: COMPARISON_SEEDS.collect(),
            library: PathBuf::from("rules"),
            holdout_marker: holdout_marker(),
        }
    }
}

/// See the [module documentation](self).
fn holdout_marker() -> PathBuf {
    let runner = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repository = runner.ancestors().nth(2).unwrap_or(runner);
    let (first, last) = (HOLDOUT_SEEDS.start(), HOLDOUT_SEEDS.end());
    repository
        .join("evolution-runs")
        .join(format!("holdout-{first}-{last}.json"))
}

/// When to stop and how fast to go: what no file may depend on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Limits {
    /// The generations the run has at the end.
    generations: u32,
    jobs: usize,
    max_hours: Option<f64>,
}

/// Runs the command line `args` (without the program name) and writes progress to `progress`. Its
/// errors are ignored, so a line that cannot be written does not end a run. That is not enough to
/// survive the closing of the terminal, which sends SIGHUP and so ends the process; `nohup`
/// prevents that.
///
/// # Errors
///
/// A bad command line, before anything is created, or whatever ended the run. The generations
/// stored before an error remain.
pub fn execute(args: &[OsString], progress: &mut (dyn Write + Send)) -> Result<Finished, CliError> {
    execute_with(args, &Settings::design(), progress)
}

/// [`execute`] with the settings as an argument, for tests.
fn execute_with(
    args: &[OsString],
    settings: &Settings,
    progress: &mut (dyn Write + Send),
) -> Result<Finished, CliError> {
    let clock = Instant::now();
    match parse_args(args).map_err(CliError::usage)? {
        Command::Help => return Ok(Finished::printing(USAGE.to_owned())),
        Command::Show { dir } => {
            return Ok(Finished::printing(show(&History::read(&dir)?)));
        }
        Command::Start {
            dir,
            seed,
            population,
            strategy,
            limits,
        } => {
            // Before the fingerprint, which takes a moment. `create` is what makes it certain.
            if is_unfinished_start(&dir) {
                return Err(StoreError::UnfinishedStart { path: dir }.into());
            }
            if dir.symlink_metadata().is_ok() {
                return Err(StoreError::Exists { path: dir }.into());
            }
            let manifest = Manifest::new(seed, strategy, population, settings.search.clone())?;
            let mut store = Store::create(&dir, manifest)?;
            let code = go_on(&mut store, limits, &clock, &|_, _| {}, progress)?;
            return Ok(Finished::silent(code));
        }
        Command::Resume { dir, limits } => {
            let mut store = Store::open(&dir)?;
            let done = store.history().generations;
            if limits.generations < done {
                return Err(CliError::usage(format!(
                    "--generations is {}, but the run already has {done}; it can only grow",
                    limits.generations
                )));
            }
            let is_external = store.history().manifest.strategy == Strategy::External;
            if is_external && done > 0 && limits.generations > done {
                return Err(CliError::failure(format!(
                    "this is an external run with {done} generations done: {EXTERNAL}"
                )));
            }
            let code = go_on(&mut store, limits, &clock, &|_, _| {}, progress)?;
            return Ok(Finished::silent(code));
        }
        Command::Step {
            dir,
            proposals,
            jobs,
        } => {
            let progress = Progress::new(progress);
            step(&dir, &proposals, jobs, &|_, _| {}, &progress)?;
        }
        Command::Confirm { dir, jobs } => {
            confirm(&dir, settings, jobs, &Progress::new(progress))?;
        }
        Command::Holdout {
            dir,
            run,
            below_bar,
            jobs,
        } => {
            let progress = Progress::new(progress);
            holdout(&dir, &run, below_bar, settings, jobs, &progress)?;
        }
        Command::Compare { dirs, jobs } => {
            compare(&dirs, settings, jobs, &Progress::new(progress))?;
        }
    }
    Ok(Finished::silent(0))
}

const EXTERNAL: &str = "after generation 1 its candidates come from outside, one generation at a \
                        time, with `gameofme-evolve step`";

/// Makes generations until a limit is reached, and returns the exit code that tells which.
/// `before` is called before each simulation, on its thread; it is there for tests, and does
/// nothing otherwise.
fn go_on(
    store: &mut Store,
    limits: Limits,
    clock: &Instant,
    before: &(dyn Fn(Run, u64) + Sync),
    progress: &mut dyn Write,
) -> Result<u8, CliError> {
    // One write per line, so that the lines of two processes do not mix.
    let mut say = |line: String| {
        let _ = progress.write_all(format!("{line}\n").as_bytes());
    };
    let Limits {
        generations,
        jobs,
        max_hours,
    } = limits;
    let manifest = store.history().manifest.clone();
    say(format!(
        "{} run, seed {}, {} candidates per generation, build {}; {} generations done, {jobs} jobs",
        manifest.strategy.name(),
        manifest.seed,
        manifest.population,
        manifest.build_fingerprint,
        store.history().generations,
    ));
    if manifest.protocol != Protocol::selection() {
        say("note: this run does not use the protocol of the search; see its manifest".to_owned());
    }
    let external = manifest.strategy == Strategy::External;
    let first = store.history().generations + 1;
    let last = if external { 1 } else { generations };
    for generation in first..=last {
        if let Some(hours) = max_hours
            && generation > first
            && clock.elapsed().as_secs_f64() >= hours * 3600.0
        {
            say(format!(
                "stopped by --max-hours {hours} with {} of {last} generations done; resume goes on",
                generation - 1
            ));
            return Ok(EXIT_STOPPED);
        }
        let watch = Stopwatch::default();
        let started = Instant::now();
        let panics = store.advance(jobs, &|run, seed, simulate| {
            before(run, seed);
            watch.time(run, seed, simulate);
        })?;
        for panic in &panics {
            say(panic_warning(panic, generation));
        }
        let work = watch.work(
            started.elapsed().as_secs_f64(),
            jobs,
            manifest.protocol.seeds[0],
        );
        say(progress_line(
            store.history(),
            last,
            &work,
            clock.elapsed().as_secs_f64(),
        ));
    }
    if external && generations > store.history().generations {
        say(format!("stopped after generation 1: {EXTERNAL}"));
    } else {
        say(format!(
            "done: the run has {} generations",
            store.history().generations
        ));
    }
    Ok(0)
}

fn panic_warning(panic: &Panic, generation: u32) -> String {
    format!(
        "WARNING: {panic}\nWARNING: this is a bug in the simulation. The candidate is rejected and \
         the search goes on; its rule set is in generations/{generation:04}.json"
    )
}

/// Why simulations failed, on one line and without a seed or a rule set.
fn without_seeds(error: &EvaluateError) -> String {
    let refusal = |source: &RunError| match source {
        RunError::InvalidSetting {
            setting: Setting::Seeds,
            ..
        } => "its starts are not accepted".to_owned(),
        RunError::InvalidSetting { message, .. } => message.clone(),
        RunError::Build { source, .. } => source.to_string(),
    };
    let reason = match error {
        EvaluateError::Settings(source) => {
            format!("the settings were refused: {}", refusal(source))
        }
        EvaluateError::Run { at, source } => {
            format!(
                "the simulation of {} was refused: {}",
                at.subject,
                refusal(source)
            )
        }
        EvaluateError::Panicked(panic) => {
            format!(
                "the simulation of {} panicked: {}",
                panic.at.subject, panic.message
            )
        }
        EvaluateError::AllPanicked { candidates, first } => format!(
            "every candidate panicked, {candidates} in all; the first was {}: {}",
            first.at.subject, first.message
        ),
    };
    one_line(&reason, MAX_EXPECTATION)
}

/// The error of [`step`]. Other commands name the seed of a failed simulation; the one who
/// proposes must not learn it.
fn step_failure(what: &str, error: StoreError) -> CliError {
    let StoreError::Evaluate(error) = error else {
        return error.into();
    };
    CliError::failure(format!(
        "{what}: {}. This is a fault in the program, not in a proposal; nothing was stored",
        without_seeds(&error)
    ))
}

/// Makes one generation of an external run from the files in `proposals`. Unlike the other
/// commands it names no seed: its output is for the one who proposes. `before` is as for
/// [`go_on`].
fn step(
    dir: &Path,
    proposals: &Path,
    jobs: usize,
    before: &(dyn Fn(Run, u64) + Sync),
    progress: &Progress,
) -> Result<(), CliError> {
    let mut store = Store::open(dir)
        .map_err(|error| step_failure("the program's check of itself failed", error))?;
    let generation = store.check_step()?;
    let place = |path: &Path| {
        fs::canonicalize(path).map_err(|error| StoreError::io("resolve", path, &error))
    };
    let (run, from) = (place(dir)?, place(proposals)?);
    // A mistake that would use up a generation on the files of a run.
    if from.starts_with(&run) || run.starts_with(&from) {
        return Err(CliError::failure(format!(
            "{} and the run in {} are one inside the other; proposals belong in a directory of \
             their own. Nothing was scored",
            proposals.display(),
            dir.display()
        )));
    }
    let read = proposal::read_dir(proposals, store.history().manifest.population)?;
    let usable = read.iter().filter(|one| one.unusable.is_none()).count();
    progress.say(&format!(
        "generation {generation} of {COMPARED_GENERATIONS}: {usable} of {} places have a usable \
         rule set, {jobs} jobs",
        read.len()
    ));
    for one in &read {
        let name = one.file.as_deref().unwrap_or("no file");
        if let Some(reason) = &one.unusable {
            progress.say(&format!(
                "place {} ({name}) is used up without a simulation: {reason}",
                one.index
            ));
        } else if one.expectation.as_deref() == Some("") {
            progress.say(&format!(
                "note: place {} ({name}) has no description, so no expectation is recorded",
                one.index
            ));
        }
    }
    let watch = Stopwatch::default();
    let started = Instant::now();
    let panics = store
        .step(read, jobs, &|run, seed, simulate| {
            before(run, seed);
            watch.time(run, seed, simulate);
        })
        .map_err(|error| step_failure(&format!("generation {generation} was not made"), error))?;
    for panic in &panics {
        progress.say(&format!(
            "WARNING: the simulation of {} panicked: {}. This is a bug in the program; the \
             candidate is rejected",
            panic.at.subject,
            one_line(&panic.message, MAX_EXPECTATION)
        ));
    }
    let first_seed = store.history().manifest.protocol.seeds[0];
    let work = watch.work(started.elapsed().as_secs_f64(), jobs, first_seed);
    progress.say(&progress_line(
        store.history(),
        COMPARED_GENERATIONS,
        &work,
        progress.clock.elapsed().as_secs_f64(),
    ));
    let left = COMPARED_GENERATIONS - generation;
    progress.say(&if left == 0 {
        "done: the budget of this run is used up".to_owned()
    } else {
        format!("stored; {left} generations are left")
    });
    Ok(())
}

/// Progress lines from any thread.
struct Progress<'a> {
    out: Mutex<&'a mut (dyn Write + Send)>,
    clock: Instant,
}

impl<'a> Progress<'a> {
    fn new(out: &'a mut (dyn Write + Send)) -> Progress<'a> {
        Progress {
            out: Mutex::new(out),
            clock: Instant::now(),
        }
    }

    fn say(&self, line: &str) {
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = out.write_all(format!("{line}\n").as_bytes());
    }

    fn say_if_not_the_search(&self, search_protocol: bool) {
        if !search_protocol {
            self.say(
                "note: these are not the seeds and settings of the design, so the result is no \
                 evidence for its claims; the file says so in `search_protocol`",
            );
        }
    }
}

/// Runs every rule set on every seed of `protocol`, both lengths, with a line at each tenth of
/// the work. The lines give no figures.
fn measure(
    what: &str,
    rules: &[RuleSet],
    protocol: &Protocol,
    jobs: usize,
    progress: &Progress,
) -> Result<Vec<Vec<SeedFigures>>, StoreError> {
    let total = 2 * rules.len() * protocol.seeds.len();
    progress.say(&format!(
        "{what}: {} rule sets on {} seeds, {total} simulations, {jobs} jobs",
        rules.len(),
        protocol.seeds.len()
    ));
    let done = AtomicUsize::new(0);
    measure_ungated_watched(rules, protocol, jobs, &|_, _, simulate| {
        simulate();
        let before = done.fetch_add(1, Ordering::Relaxed);
        if 10 * (before + 1) / total > 10 * before / total {
            progress.say(&format!(
                "{what}: {} of {total} simulations, {:.1} s in all",
                before + 1,
                progress.clock.elapsed().as_secs_f64()
            ));
        }
    })
    .map_err(StoreError::Evaluate)
}

const ELITES: &str = "elites";
const COMPARISON: &str = "comparison.json";

/// The text of a file; `None` when there is none.
fn read_text(path: &Path) -> Result<Option<String>, StoreError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(StoreError::io("read", path, &error)),
    }
}

/// Fails when there is anything at `path`: called before the work whose result will go there.
/// Storing it is what makes certain that nothing is replaced.
fn check_free(path: PathBuf) -> Result<(), StoreError> {
    if path.symlink_metadata().is_ok() {
        return Err(StoreError::Exists { path });
    }
    Ok(())
}

/// The run's confirm.json, checked, with the hash of its text; `None` when there is none.
fn read_confirmation(
    store: &Store,
    settings: &Settings,
) -> Result<Option<(ConfirmFile, String)>, StoreError> {
    let path = store.dir().join(CONFIRMATION);
    let Some(text) = read_text(&path)? else {
        return Ok(None);
    };
    let history = store.history();
    let protocol = protocol_on(&history.manifest, &settings.confirm_seeds);
    let file = ConfirmFile::read(&text, store.run_id(), history, &protocol)
        .map_err(|reason| StoreError::corrupt(&path, reason))?;
    Ok(Some((file, hash_of(&text))))
}

/// The files that belong into `elites/`, as name and text, of which there are none yet. One that
/// is there with another text is an error.
fn missing_elites(dir: &Path, file: &ConfirmFile) -> Result<Vec<(String, String)>, StoreError> {
    let mut missing = Vec::new();
    for cell in &file.cells {
        let Some(attempt) = cell.winner() else {
            continue;
        };
        let name = format!("{}.toml", cell.cell);
        let path = dir.join(ELITES).join(&name);
        match read_text(&path)? {
            None => missing.push((name, attempt.rules.clone())),
            Some(text) if text == attempt.rules => {}
            Some(_) => {
                return Err(StoreError::corrupt(
                    &path,
                    format!("it is not the rule set in {CONFIRMATION}"),
                ));
            }
        }
    }
    Ok(missing)
}

fn write_elites(dir: &Path, missing: Vec<(String, String)>) -> Result<(), StoreError> {
    let elites = dir.join(ELITES);
    if let Err(error) = fs::create_dir(&elites)
        && error.kind() != ErrorKind::AlreadyExists
    {
        return Err(StoreError::io("create", &elites, &error));
    }
    for (name, text) in missing {
        publish(&elites, &name, text.as_bytes())?;
    }
    sync_dir(dir)
}

/// confirm.json is stored first and is the record; the files in `elites/` are copies, which a
/// second call writes if the first was killed in between. A call that finds everything there does
/// nothing.
fn confirm(
    dir: &Path,
    settings: &Settings,
    jobs: usize,
    progress: &Progress,
) -> Result<(), CliError> {
    let store = Store::open(dir)?;
    let history = store.history();
    if let Some((file, _)) = read_confirmation(&store, settings)? {
        let missing = missing_elites(dir, &file)?;
        if missing.is_empty() {
            progress.say(&format!(
                "already confirmed, nothing to do; see {}",
                dir.join(CONFIRMATION).display()
            ));
        } else {
            let count = missing.len();
            write_elites(dir, missing)?;
            progress.say(&format!(
                "{CONFIRMATION} was there; wrote the {count} missing files of {ELITES}/"
            ));
        }
        progress.say(&targets_line(&file));
        progress.say(&run_id_line(&store));
        return Ok(());
    }
    if history.generations == 0 {
        return Err(CliError::failure(
            "the run has no generations yet, so there is nothing to confirm".to_owned(),
        ));
    }
    for (cell, _) in history.archive.elites() {
        check_free(dir.join(ELITES).join(format!("{cell}.toml")))?;
    }

    let protocol = protocol_on(&history.manifest, &settings.confirm_seeds);
    let mut round = 0;
    let file = ConfirmFile::make(store.run_id(), history, &protocol, |elites| {
        round += 1;
        let rules: Vec<RuleSet> = elites
            .iter()
            .map(|elite| elite.candidate.rules.clone())
            .collect();
        let what = format!("confirm, attempt {round}");
        let figures = measure(&what, &rules, &protocol, jobs, progress)?;
        // A later generation would make confirm.json worthless, and it closes the run.
        store.check_unchanged()?;
        Ok::<_, StoreError>(figures)
    })?;
    let text = render(&file);
    ConfirmFile::read(&text, store.run_id(), history, &protocol).map_err(|reason| {
        StoreError::Unreadable {
            path: dir.join(CONFIRMATION),
            reason,
        }
    })?;
    // The run may have no elites, and so no round.
    store.check_unchanged()?;
    publish(dir, CONFIRMATION, text.as_bytes())?;
    write_elites(dir, missing_elites(dir, &file)?)?;

    for cell in &file.cells {
        progress.say(&confirmation_line(cell));
    }
    progress.say(&format!(
        "confirmed {} of {} occupied cells; see {}",
        file.cells.iter().filter(|cell| cell.confirmed).count(),
        file.cells.len(),
        dir.join(CONFIRMATION).display()
    ));
    progress.say(&targets_line(&file));
    progress.say(&run_id_line(&store));
    progress.say_if_not_the_search(file.search_protocol);
    Ok(())
}

/// How many cells the held-out test could win.
fn targets_line(file: &ConfirmFile) -> String {
    let ready: Vec<String> = TARGETS
        .into_iter()
        .filter(|(_, cell)| file.confirmed(*cell).is_some())
        .map(|(name, cell)| format!("{cell} ({name})"))
        .collect();
    let which = if ready.is_empty() {
        String::new()
    } else {
        format!(": {}", ready.join(", "))
    };
    format!(
        "{} of the {} target cells of holdout have a confirmed rule set{which}; it needs {WINS_NEEDED}",
        ready.len(),
        TARGETS.len()
    )
}

fn run_id_line(store: &Store) -> String {
    format!("the id of this run is {}", store.run_id())
}

fn confirmation_line(cell: &CellConfirmation) -> String {
    let attempts: Vec<String> = cell
        .attempts
        .iter()
        .map(|attempt| {
            let result = match attempt.result {
                AttemptResult::Confirmed(judged) => format!(
                    "confirmed, lowest quality {:.3}, was {:.3}",
                    judged.lowest, attempt.selection.lowest
                ),
                AttemptResult::Rejected { gate } => format!("fails {}", gate_name(gate)),
                AttemptResult::LeftCell(judged) => format!("is in {}", judged.cell),
            };
            format!("{} {result}", attempt.candidate)
        })
        .collect();
    format!("{}: {}", cell.cell, attempts.join("; "))
}

/// The library entries of [`TARGETS`] with their rule sets. Their texts must be those of
/// [`TARGET_HASHES`].
fn load_library(library: &Path) -> Result<Vec<(Entry, RuleSet)>, CliError> {
    TARGETS
        .into_iter()
        .zip(TARGET_HASHES)
        .map(|((name, _), pinned)| {
            let path = library.join(format!("{name}.toml"));
            let text = read_text(&path)?.ok_or_else(|| {
                CliError::failure(format!(
                    "there is no {}: holdout must be run where the library is, at the root of \
                     the repository",
                    path.display()
                ))
            })?;
            let found = hash_of(&text);
            if found != pinned {
                return Err(CliError::failure(format!(
                    "{} is not the entry the test is about: its hash is {found}, not {pinned}. \
                     Restore it; the held-out seeds were not used",
                    path.display()
                )));
            }
            let rules = gameofme_rules::parse(&text)
                .map_err(|error| CliError::failure(error.one_line(&path)))?
                .rules;
            let name = name.to_owned();
            Ok((Entry { name, rules: text }, rules))
        })
        .collect()
}

/// Whether the plan is stored in the run's directory. Another one there is an error.
fn is_started(dir: &Path, plan: &HoldoutPlan) -> Result<bool, CliError> {
    let path = dir.join(HOLDOUT_PLAN);
    let Some(text) = read_text(&path)? else {
        return Ok(false);
    };
    let differences = plan.differences(&text);
    if differences.is_empty() {
        return Ok(true);
    }
    Err(CliError::failure(format!(
        "{} records an attempt that was cut short, with other inputs ({} differ). The held-out \
         test can only be repeated exactly as it was started",
        path.display(),
        differences.join(", ")
    )))
}

/// Stores the marker that the held-out seeds are spent on this plan. Returns whether it was
/// there; one for another plan is an error.
fn spend_the_seeds(path: &Path, plan: &HoldoutPlan) -> Result<bool, CliError> {
    let (Some(home), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return Err(CliError::failure(format!(
            "{} cannot be the marker of the held-out test",
            path.display()
        )));
    };
    // Not the directories above it: without them this is not the place it was, and a marker that
    // is not found there says nothing.
    if let Err(error) = fs::create_dir(home)
        && error.kind() != ErrorKind::AlreadyExists
    {
        let reason = StoreError::io("create", home, &error);
        return Err(CliError::failure(format!(
            "{reason}. The marker of the held-out test belongs there, in the repository this \
             program was built from; the held-out seeds were not used"
        )));
    }
    if let Some(above) = home.parent() {
        sync_dir(above)?;
    }
    let marker = HoldoutMarker::new(plan);
    match publish(home, name, render(&marker).as_bytes()) {
        Ok(()) => Ok(false),
        Err(StoreError::Exists { .. }) => {
            let text = read_text(path)?.unwrap_or_default();
            marker.check(&text).map(|()| true).map_err(|reason| {
                CliError::failure(format!(
                    "{}: {reason}. The test runs once ever; only an attempt that was cut short can \
                     be repeated, with the same plan",
                    path.display()
                ))
            })
        }
        Err(error) => Err(error.into()),
    }
}

/// The error of the held-out test's simulations. After a panic it says what can be done.
fn holdout_failure(error: StoreError, marker: &Path) -> CliError {
    let StoreError::Evaluate(EvaluateError::Panicked(panic)) = error else {
        return error.into();
    };
    CliError::failure(format!(
        "{panic}. This is a bug in the simulation. The test stopped without a result and nothing \
         has been shown, so the same command may be repeated with the same plan. If it panics \
         every time, the user may delete the marker {} by hand once the bug is fixed; the rule \
         set follows\n{}",
        marker.display(),
        panic.at.rules
    ))
}

/// See [`judge`](super::judge) for why and how this runs once. `run` is the id the person gave,
/// and `below_bar` whether they want the test although it cannot meet the bar.
fn holdout(
    dir: &Path,
    run: &str,
    below_bar: bool,
    settings: &Settings,
    jobs: usize,
    progress: &Progress,
) -> Result<(), CliError> {
    let result_path = dir.join(HOLDOUT);
    if result_path.symlink_metadata().is_ok() {
        return Err(CliError::failure(format!(
            "{} is there: the held-out test runs once ever, and this run has had it",
            result_path.display()
        )));
    }
    let store = Store::open(dir)?;
    let history = store.history();
    if run != store.run_id() {
        return Err(CliError::failure(format!(
            "--run is '{run}', but the id of the run in {} is {}; the held-out seeds were not used",
            dir.display(),
            store.run_id()
        )));
    }
    if history.manifest.protocol != settings.search {
        return Err(CliError::failure(
            "the run was not searched at the settings of the design, so it cannot meet the bar; \
             the held-out seeds were not used"
                .to_owned(),
        ));
    }
    let (confirmed, confirmation) = read_confirmation(&store, settings)?.ok_or_else(|| {
        CliError::failure(format!(
            "there is no {}: run confirm first",
            dir.join(CONFIRMATION).display()
        ))
    })?;
    if let Some((name, _)) = missing_elites(dir, &confirmed)?.first() {
        return Err(CliError::failure(format!(
            "{} is missing; confirm writes it again",
            dir.join(ELITES).join(name).display()
        )));
    }
    let (entries, library): (Vec<Entry>, Vec<RuleSet>) =
        load_library(&settings.library)?.into_iter().unzip();
    let protocol = protocol_on(&history.manifest, &settings.holdout_seeds);
    let plan = HoldoutPlan::new(history, &confirmed, confirmation, entries, protocol);

    // The library first, then the challengers there are.
    let mut rules = library;
    for challenger in plan.pairings.iter().filter_map(|p| p.evolved.as_ref()) {
        let parsed = gameofme_rules::parse(&challenger.rules)
            .map_err(|error| CliError::failure(error.one_line(&dir.join(CONFIRMATION))))?;
        rules.push(parsed.rules);
    }
    let challengers = plan.challengers();
    if challengers == 0 {
        return Err(CliError::failure(
            "no rule set is confirmed in a cell of the library's four entries, so none can be \
             won; the held-out seeds were not used"
                .to_owned(),
        ));
    }

    if challengers < WINS_NEEDED && !below_bar {
        return Err(CliError::failure(format!(
            "{}, so the test cannot meet its bar; the held-out seeds were not used. To spend them \
             all the same is for the user to decide, with --below-bar",
            targets_line(&confirmed)
        )));
    }

    let mut is_repeat = is_started(dir, &plan)?;
    is_repeat |= spend_the_seeds(&settings.holdout_marker, &plan)?;
    match publish(dir, HOLDOUT_PLAN, render(&plan).as_bytes()) {
        // One that came between is this one too, or an error.
        Err(StoreError::Exists { .. }) => is_repeat = is_started(dir, &plan)?,
        stored => stored?,
    }
    if is_repeat {
        progress.say(
            "this very test was started before, and there is no result here; repeating it with \
             the same inputs",
        );
    }

    let speed_caps: Vec<f32> = rules.iter().map(|rules| rules.params().max_speed).collect();
    let figures = measure("holdout", &rules, &plan.protocol, jobs, progress)
        .map_err(|error| holdout_failure(error, &settings.holdout_marker))?;
    let mut measured = figures.into_iter().zip(speed_caps);
    let library: Vec<_> = measured.by_ref().take(TARGETS.len()).collect();
    let contests = plan
        .pairings
        .iter()
        .zip(library)
        .map(|(pairing, library)| {
            let evolved = pairing.evolved.as_ref().and_then(|_| measured.next());
            Contest::settle(&pairing.entry.name, pairing.target, library, evolved)
        })
        .collect();
    let file = HoldoutFile::new(plan, contests);
    // Nothing about the figures is said before this.
    publish(dir, HOLDOUT, render(&file).as_bytes())?;

    for contest in &file.contests {
        progress.say(&contest_line(contest));
    }
    progress.say(&format!(
        "{} of {} cells won, {} needed: the bar is {}; see {}",
        file.wins,
        file.contests.len(),
        file.wins_needed,
        if file.bar_met { "met" } else { "not met" },
        result_path.display()
    ));
    progress.say_if_not_the_search(file.search_protocol);
    Ok(())
}

fn contest_line(contest: &Contest) -> String {
    let result = match contest.result {
        ContestResult::Won => {
            let lowest = contest.evolved.as_ref().and_then(|evolved| evolved.quality);
            format!("won, lowest seed {:.3}", lowest.map_or(0.0, |q| q.min))
        }
        ContestResult::NoChallenger => "not won, no confirmed rule set".to_owned(),
        ContestResult::Rejected { gate } => {
            format!("not won, the evolved rule set fails {}", gate_name(gate))
        }
        ContestResult::WrongCell { cell } => {
            format!("not won, the evolved rule set is in {cell}")
        }
        ContestResult::NotAbove { lowest, .. } => format!("not won, lowest seed {lowest:.3}"),
        ContestResult::NoBar => "not won, the entry has no quality to compare with".to_owned(),
    };
    let bar = contest
        .bar
        .map_or_else(String::new, |bar| format!(" against a mean of {bar:.3}"));
    let mut notes = String::new();
    if let Some(gate) = contest.library.gate {
        notes.push_str(&format!("; the entry fails {}", gate_name(gate)));
    }
    match contest.library.cell {
        Some(cell) if cell == contest.target => {}
        Some(cell) => notes.push_str(&format!("; the entry is in {cell}")),
        None => notes.push_str("; the entry is in no cell"),
    }
    format!(
        "{} ({}): {result}{bar}{notes}",
        contest.entry, contest.target
    )
}

fn compare(
    dirs: &[PathBuf],
    settings: &Settings,
    jobs: usize,
    progress: &Progress,
) -> Result<(), CliError> {
    let home = &dirs[0];
    check_free(home.join(COMPARISON))?;
    let stores = dirs
        .iter()
        .map(|dir| {
            Store::open(dir).map_err(|error| {
                let CliError { code, message } = error.into();
                let message = format!("{}: {message}", dir.display());
                CliError { code, message }
            })
        })
        .collect::<Result<Vec<Store>, CliError>>()?;
    let names: Vec<(String, PathBuf)> = dirs
        .iter()
        .map(|dir| {
            let place = fs::canonicalize(dir).map_err(|e| StoreError::io("resolve", dir, &e))?;
            Ok((dir.display().to_string(), place))
        })
        .collect::<Result<_, StoreError>>()?;
    let entrants: Vec<Entrant> = stores
        .iter()
        .zip(&names)
        .map(|(store, (name, dir))| Entrant {
            name,
            dir,
            history: store.history(),
        })
        .collect();
    check_comparable(&entrants).map_err(CliError::failure)?;

    let like = stores[0].history();
    let protocol = protocol_on(&like.manifest, &settings.comparison_seeds);
    let rules: Vec<RuleSet> = entrants
        .iter()
        .flat_map(|entrant| entrant.history.archive.elites())
        .map(|(_, elite)| elite.candidate.rules.clone())
        .collect();
    let mut figures = measure("compare", &rules, &protocol, jobs, progress)?.into_iter();
    let runs = entrants
        .iter()
        .map(|entrant| {
            let count = entrant.history.archive.elites().count();
            score_run(*entrant, figures.by_ref().take(count).collect())
        })
        .collect();
    let file = ComparisonFile::new(&like.manifest, like.generations, protocol, runs);
    publish(home, COMPARISON, render(&file).as_bytes())?;

    for run in &file.runs {
        progress.say(&format!(
            "{} ({}, seed {}): score {:.3}, {} cells filled here, {} in its archive; {} \
             simulated steps, seconds not recorded; {} places used up without a usable rule set",
            run.name,
            run.strategy.name(),
            run.seed,
            run.score,
            run.cells.len(),
            run.archive_cells.len(),
            run.compute.steps,
            run.unusable
        ));
    }
    for verdict in &file.verdicts {
        let [a, b] = verdict.arms.map(Strategy::name);
        progress.say(&format!("{a} against {b}: {}", verdict.verdict));
    }
    if !file.design_comparison {
        progress.say(&format!(
            "no verdict, because this is not the comparison of the design: {}",
            file.not_the_design.join("; ")
        ));
    }
    progress.say(&format!("see {}", home.join(COMPARISON).display()));
    progress.say_if_not_the_search(file.search_protocol);
    Ok(())
}

/// Records when each simulation of a generation ran.
#[derive(Default)]
struct Stopwatch {
    spans: Mutex<Vec<Span>>,
}

struct Span {
    run: Run,
    seed: u64,
    start: Instant,
    end: Instant,
}

/// How the workers spent a generation, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Work {
    /// From the start of the generation to its file being stored.
    wall: f64,
    /// The length of all simulations together.
    busy: f64,
    /// The share of all workers' time without a simulation.
    idle: f64,
    /// The part of `idle` between the first start and the last end of each stage's simulations.
    idle_by_stage: [f64; 4],
}

impl Stopwatch {
    fn time(&self, run: Run, seed: u64, simulate: &mut dyn FnMut()) {
        let start = Instant::now();
        simulate();
        let end = Instant::now();
        let mut spans = self.spans.lock().unwrap_or_else(PoisonError::into_inner);
        spans.push(Span {
            run,
            seed,
            start,
            end,
        });
    }

    /// `first` is the seed that has the first and third stage to itself.
    fn work(self, wall: f64, jobs: usize, first: u64) -> Work {
        let spans = self
            .spans
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let available = (jobs as f64 * wall).max(f64::MIN_POSITIVE);
        let mut total = 0.0;
        let idle_by_stage = [
            (Run::Standard, true),
            (Run::Standard, false),
            (Run::Late, true),
            (Run::Late, false),
        ]
        .map(|(run, is_first)| {
            let stage = || {
                spans
                    .iter()
                    .filter(move |span| span.run == run && (span.seed == first) == is_first)
            };
            let busy: f64 = stage()
                .map(|span| (span.end - span.start).as_secs_f64())
                .sum();
            total += busy;
            let start = stage().map(|span| span.start).min();
            let end = stage().map(|span| span.end).max();
            let length = start.zip(end).map_or(0.0, |(a, b)| (b - a).as_secs_f64());
            ((jobs as f64 * length - busy) / available).max(0.0)
        });
        Work {
            wall,
            busy: total,
            idle: (1.0 - total / available).max(0.0),
            idle_by_stage,
        }
    }
}

/// The line about the last finished generation.
fn progress_line(history: &History, last: u32, work: &Work, elapsed: f64) -> String {
    let counts = Counts::of(&history.last);
    let gates: Vec<String> = counts
        .rejected_by
        .iter()
        .map(|(gate, count)| format!("{gate} {count}"))
        .collect();
    let gates = if gates.is_empty() {
        String::new()
    } else {
        format!(" ({})", gates.join(", "))
    };
    let percent = |share: f64| format!("{:.0}", 100.0 * share);
    format!(
        "generation {} of {last}: {:.1} s, {:.1} s in all; {} of {CELLS} cells, qualities sum to \
         {:.3}; filled {}, improved {}, not better {}, no group motion {}, rejected {}{gates}, \
         panicked {}; {:.1} s of simulation per candidate, idle {}% (by stage {})",
        history.generations,
        work.wall,
        elapsed,
        history.archive.elites().count(),
        sum_of_qualities(history),
        counts.filled,
        counts.improved,
        counts.not_better,
        counts.no_group_motion,
        counts.rejected,
        counts.panicked,
        work.busy / history.last.len().max(1) as f64,
        percent(work.idle),
        work.idle_by_stage.map(percent).join(" + "),
    )
}

pub(super) fn sum_of_qualities(history: &History) -> f64 {
    // `Sum` of nothing is -0.
    history
        .archive
        .elites()
        .fold(0.0, |sum, (_, elite)| sum + elite.judged.lowest)
}

/// The candidates of a generation by outcome.
#[derive(Debug, Default, PartialEq, Serialize)]
pub(super) struct Counts {
    filled: usize,
    improved: usize,
    not_better: usize,
    no_group_motion: usize,
    rejected: usize,
    /// The rejected ones by gate.
    rejected_by: BTreeMap<&'static str, usize>,
    panicked: usize,
}

impl Counts {
    pub(super) fn of(scored: &[Scored]) -> Counts {
        let mut counts = Counts::default();
        for one in scored {
            match one.outcome {
                Outcome::Filled { .. } => counts.filled += 1,
                Outcome::Improved { .. } => counts.improved += 1,
                Outcome::NotBetter { .. } => counts.not_better += 1,
                Outcome::NoGroupMotion => counts.no_group_motion += 1,
                Outcome::Rejected { gate } => {
                    counts.rejected += 1;
                    *counts.rejected_by.entry(gate_name(gate)).or_default() += 1;
                }
                Outcome::Panicked => counts.panicked += 1,
            }
        }
        counts
    }
}

/// The names used in the files.
fn gate_name(gate: Gate) -> &'static str {
    match gate {
        Gate::NoSeeds => "no_seeds",
        Gate::Unmeasured { .. } => "unmeasured",
        Gate::MissingLate { .. } => "missing_late",
        Gate::Frozen { .. } => "frozen",
        Gate::SpeedCap { .. } => "speed_cap",
        Gate::Gas { .. } => "gas",
        Gate::OneClump { .. } => "one_clump",
        Gate::SeedSpread { .. } => "seed_spread",
        Gate::Drift(_) => "drift",
        Gate::NoCell => "no_cell",
    }
}

/// What `show` prints.
#[derive(Serialize)]
struct Shown<'a> {
    kind: &'static str,
    /// What `holdout --run` asks for.
    run_id: &'a str,
    run: &'a Manifest,
    /// Whether the run has the protocol of the search; the figures of one that has not cannot
    /// be compared with it.
    search_protocol: bool,
    generations: u32,
    cells_filled: usize,
    cells: usize,
    sum_of_qualities: f64,
    archive: Vec<ShownElite<'a>>,
    last_generation: Option<ShownGeneration<'a>>,
}

#[derive(Serialize)]
struct ShownElite<'a> {
    cell: Cell,
    /// The quality of the worst seed, which selection compares.
    lowest: f64,
    mean: f64,
    candidate: CandidateId,
    operator: Operator,
    parents: &'a [CandidateId],
    /// The number of earlier elites of the cell.
    replaced: usize,
    figures: &'a [SeedFigures],
    rules: String,
}

#[derive(Serialize)]
struct ShownGeneration<'a> {
    generation: u32,
    counts: Counts,
    candidates: Vec<ShownCandidate<'a>>,
}

#[derive(Serialize)]
struct ShownCandidate<'a> {
    index: usize,
    operator: Operator,
    parents: &'a [CandidateId],
    outcome: Outcome,
    verdict: Verdict,
    figures: &'a [SeedFigures],
}

fn show(history: &History) -> String {
    if history.manifest.strategy == Strategy::External {
        return brief::show(history);
    }
    let shown = Shown {
        kind: "gameofme-evolution-archive",
        run_id: &history.run,
        run: &history.manifest,
        search_protocol: history.manifest.protocol == Protocol::selection(),
        generations: history.generations,
        cells_filled: history.archive.elites().count(),
        cells: CELLS,
        sum_of_qualities: sum_of_qualities(history),
        archive: history
            .archive
            .elites()
            .map(|(cell, elite)| ShownElite {
                cell,
                lowest: elite.judged.lowest,
                mean: elite.judged.mean,
                candidate: elite.candidate.id,
                operator: elite.candidate.operator,
                parents: &elite.candidate.parents,
                replaced: history.archive.history(cell).count() - 1,
                figures: &elite.figures,
                rules: elite.candidate.rule_text(),
            })
            .collect(),
        last_generation: (history.generations > 0).then(|| ShownGeneration {
            generation: history.generations,
            counts: Counts::of(&history.last),
            candidates: history
                .last
                .iter()
                .map(|Scored { evaluated, outcome }| ShownCandidate {
                    index: evaluated.candidate.id.index,
                    operator: evaluated.candidate.operator,
                    parents: &evaluated.candidate.parents,
                    outcome: *outcome,
                    verdict: evaluated.verdict,
                    figures: &evaluated.figures,
                })
                .collect(),
        }),
    };
    let mut text = serde_json::to_string_pretty(&shown)
        .expect("the document has string keys and stored figures only");
    text.push('\n');
    text
}

const COMMANDS: [&str; 7] = [
    "start", "resume", "step", "show", "confirm", "holdout", "compare",
];
/// [`COMMANDS`] in a sentence.
const COMMAND_LIST: &str = "start, resume, step, show, confirm, holdout or compare";

/// Every flag that takes a value, with the commands that know it.
const FLAGS: [(&str, &[&str]); 8] = [
    ("--proposals", &["step"]),
    ("--run", &["holdout"]),
    ("--seed", &["start"]),
    ("--population", &["start"]),
    ("--strategy", &["start"]),
    ("--generations", &["start", "resume"]),
    (
        "--jobs",
        &["start", "resume", "step", "confirm", "holdout", "compare"],
    ),
    ("--max-hours", &["start", "resume"]),
];

/// The one flag without a value, of `holdout`.
const BELOW_BAR: &str = "--below-bar";

/// Parses and checks the arguments (without the program name). The rules for flags and values
/// are those of [`crate::cli::parse_args`]; the command comes first.
fn parse_args(args: &[OsString]) -> Result<Command, String> {
    if args.iter().any(|arg| arg == "--help") {
        return Ok(Command::Help);
    }
    let Some((command, rest)) = args.split_first() else {
        return Err(format!(
            "no command given; it is {COMMAND_LIST}, see --help"
        ));
    };
    let Some(command) = COMMANDS.into_iter().find(|known| command == known) else {
        return Err(format!(
            "unknown command '{}'; it is {COMMAND_LIST}, see --help",
            command.display()
        ));
    };

    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut values: BTreeMap<&str, &str> = BTreeMap::new();
    let mut below_bar = false;
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        // Not UTF-8: flags are ASCII, so this can only be a path.
        let flag = arg
            .to_str()
            .filter(|text| text.starts_with('-') && *text != "-");
        let Some(text) = flag else {
            if command != "compare"
                && let Some(first) = dirs.first()
            {
                return Err(format!(
                    "unexpected argument '{}': the directory is already '{}'",
                    arg.display(),
                    first.display()
                ));
            }
            if arg.is_empty() {
                return Err("the directory is an empty name".to_owned());
            }
            dirs.push(PathBuf::from(arg));
            continue;
        };
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (text, None),
        };
        if name == BELOW_BAR {
            if command != "holdout" {
                return Err(format!("{command} does not take {BELOW_BAR}"));
            }
            if inline.is_some() {
                return Err(format!("{BELOW_BAR} takes no value"));
            }
            if std::mem::replace(&mut below_bar, true) {
                return Err(format!("{BELOW_BAR} is given more than once"));
            }
            continue;
        }
        let Some((flag, commands)) = FLAGS.into_iter().find(|(known, _)| *known == name) else {
            return Err(format!("unknown flag '{name}'; see --help for the flags"));
        };
        if !commands.contains(&command) {
            return Err(match command {
                "resume" => format!("{flag} cannot change when a run is resumed; leave it out"),
                _ => format!("{command} does not take {flag}"),
            });
        }
        let value = match inline {
            Some(value) => value,
            None => rest
                .next()
                .ok_or_else(|| format!("{flag} needs a value"))?
                .to_str()
                .ok_or_else(|| format!("{flag}: the value is not valid UTF-8"))?,
        };
        if values.insert(flag, value).is_some() {
            return Err(format!("{flag} is given more than once"));
        }
    }

    if command == "compare" && dirs.len() < 2 {
        return Err("compare needs the directories of at least two runs".to_owned());
    }
    let dir = dirs
        .first()
        .cloned()
        .ok_or_else(|| format!("{command} needs the directory of the run"))?;
    let required = |flag: &str| {
        values
            .get(flag)
            .copied()
            .ok_or_else(|| format!("{command} needs {flag}"))
    };
    let jobs = || match values.get("--jobs") {
        Some(text) => in_range("--jobs", text, usize::MAX),
        None => Ok(default_jobs(usize::MAX)),
    };
    let limits = || -> Result<Limits, String> {
        Ok(Limits {
            generations: in_range(
                "--generations",
                required("--generations")?,
                MAX_GENERATIONS as usize,
            )? as u32,
            jobs: jobs()?,
            max_hours: values
                .get("--max-hours")
                .map(|text| parse_hours(text))
                .transpose()?,
        })
    };
    Ok(match command {
        "start" => Command::Start {
            dir,
            seed: parse_whole(required("--seed")?)
                .map_err(|message| format!("--seed: {message}"))?,
            population: in_range("--population", required("--population")?, MAX_POPULATION)?,
            strategy: match values.get("--strategy") {
                Some(name) => Strategy::ALL
                    .into_iter()
                    .find(|known| known.name() == *name)
                    .ok_or_else(|| {
                        format!("--strategy: '{name}' is not evolve, random or external")
                    })?,
                None => Strategy::Evolve,
            },
            limits: limits()?,
        },
        "resume" => Command::Resume {
            dir,
            limits: limits()?,
        },
        "step" => Command::Step {
            dir,
            proposals: match required("--proposals")? {
                "" => return Err("--proposals is an empty name".to_owned()),
                name => PathBuf::from(name),
            },
            jobs: jobs()?,
        },
        "confirm" => Command::Confirm { dir, jobs: jobs()? },
        "holdout" => Command::Holdout {
            dir,
            run: required("--run")?.to_owned(),
            below_bar,
            jobs: jobs()?,
        },
        "compare" => Command::Compare {
            dirs,
            jobs: jobs()?,
        },
        _ => Command::Show { dir },
    })
}

/// A whole number from 1 to `most`.
fn in_range(flag: &str, text: &str, most: usize) -> Result<usize, String> {
    let value = parse_count(text).map_err(|message| format!("{flag}: {message}"))?;
    if value == 0 {
        Err(format!("{flag} is 0; it must be at least 1"))
    } else if value > most {
        Err(format!("{flag} is {value}; at most {most} is allowed"))
    } else {
        Ok(value)
    }
}

fn parse_hours(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|hours| hours.is_finite() && *hours > 0.0)
        .ok_or_else(|| format!("--max-hours: '{text}' is not a number of hours above 0"))
}

#[cfg(test)]
mod tests {
    use super::super::store::testing::{
        POPULATION, TempDir, contents, copy_of_finished, figures_in, finished, made_up_run, small,
    };
    use super::*;
    use crate::evolution::archive::{Archive, FailedRun, Subject, measure_ungated, propose};
    use crate::evolution::measure::judge;
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::Duration;

    /// The settings of the small runs, with a few seeds of their own and the marker of the
    /// held-out test in `root`, the directory that the runs are in.
    fn tiny(root: &Path) -> Settings {
        Settings {
            search: small(),
            confirm_seeds: vec![31, 32],
            holdout_seeds: vec![41, 42],
            comparison_seeds: vec![51, 52],
            library: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules"),
            holdout_marker: marker(root),
        }
    }

    fn marker(root: &Path) -> PathBuf {
        root.join("markers/holdout.json")
    }

    /// Runs a command line with the settings for the directory above `dir`, `DIR` standing for
    /// `dir` and `ID` for the id of the run in it. Returns the text for stdout and the progress.
    fn run(dir: &Path, line: &str) -> (Result<String, CliError>, String) {
        let args: Vec<OsString> = line
            .split(' ')
            .map(|arg| match arg {
                "DIR" => dir.into(),
                "ID" => History::read(dir).unwrap().run.into(),
                _ => arg.into(),
            })
            .collect();
        run_with(&args, &tiny(dir.parent().unwrap()))
    }

    fn run_with(args: &[OsString], settings: &Settings) -> (Result<String, CliError>, String) {
        let mut progress = Vec::new();
        let result = execute_with(args, settings, &mut progress);
        let result = result.map(|finished| finished.stdout);
        (result, String::from_utf8(progress).unwrap())
    }

    /// A copy of the finished run's first generation, confirmed: one elite, in the cell of
    /// `boil`.
    fn confirmed_run(temp: &TempDir) -> PathBuf {
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 1);
        run(&dir, "confirm DIR").0.unwrap();
        dir
    }

    fn cell(id: &str) -> Cell {
        Cell::try_from(id.to_owned()).unwrap()
    }

    /// Founder 15 of run seed 2 is confirmed in the cell of `herds`, founder 16 in that of
    /// `drifters` and founder 77 in that of `boil`, all on made-up figures. On the held-out seeds
    /// of the tests the first wins, the second is somewhere else, and the third is not good
    /// enough. There is nobody in the cell of `chasers`.
    const CHALLENGERS: [(usize, &str); 3] = [(15, "s2c2"), (16, "s0c0"), (77, "s2c1")];

    fn run_with_challengers(dir: &Path) {
        run_confirmed_with(&CHALLENGERS, dir);
    }

    fn run_confirmed_with(challengers: &[(usize, &str)], dir: &Path) {
        let elites: Vec<(usize, Cell)> = challengers
            .iter()
            .map(|(index, id)| (*index, cell(id)))
            .collect();
        made_up_run(dir, Strategy::Evolve, 2, 78, &elites);
        let history = History::read(dir).unwrap();
        let seeds = tiny(dir).confirm_seeds;
        let protocol = protocol_on(&history.manifest, &seeds);
        let file = ConfirmFile::make(&history.run, &history, &protocol, |elites| {
            let figures = elites
                .iter()
                .map(|elite| figures_in(elite.judged.cell, &seeds, 0.4));
            Ok::<_, StoreError>(figures.collect())
        })
        .unwrap();
        publish(dir, CONFIRMATION, render(&file).as_bytes()).unwrap();
        write_elites(dir, missing_elites(dir, &file).unwrap()).unwrap();
    }

    /// The figures of one rule file, simulated on its own.
    fn alone(rules: &str, protocol: &Protocol) -> Vec<SeedFigures> {
        let rules = gameofme_rules::parse(rules).unwrap().rules;
        measure_ungated(&[rules], protocol, 2).unwrap().remove(0)
    }

    fn json(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn error(line: &str) -> String {
        let args: Vec<OsString> = line.split_whitespace().map(OsString::from).collect();
        parse_args(&args).unwrap_err()
    }

    const START: &str = "start DIR --seed 1 --generations 2 --population 7 --jobs 4";

    #[test]
    fn a_run_stopped_by_the_clock_and_extended_has_the_bytes_of_one_that_was_not() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        // The limit has passed as soon as it is looked at, which is after the first generation.
        let line = format!("{START} --max-hours 1e-9").replace("DIR", dir.to_str().unwrap());
        let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
        let mut progress = Vec::new();
        let result = execute_with(&args, &tiny(&temp.0), &mut progress);
        assert_eq!(result, Ok(Finished::silent(EXIT_STOPPED)));
        let progress = String::from_utf8(progress).unwrap();
        let lines: Vec<&str> = progress.lines().collect();
        assert!(lines[0].starts_with("evolve run, seed 1, 7 candidates per generation, build "));
        assert!(lines[1].starts_with("note: this run does not use the protocol of the search"));
        assert!(lines[2].starts_with("generation 1 of 2: "), "{progress}");
        assert!(lines[3].contains("1 of 2 generations done"), "{progress}");
        assert_eq!(lines.len(), 4);

        let (result, progress) = run(&dir, "resume DIR --generations 3 --jobs 2");
        assert_eq!(result, Ok(String::new()));
        assert!(progress.contains("\ngeneration 2 of 3: "), "{progress}");
        assert!(progress.ends_with("done: the run has 3 generations\n"));
        assert_eq!(&contents(&dir), finished());

        // Nothing is left to do, and a run does not shrink.
        assert!(run(&dir, "resume DIR --generations 3").0.is_ok());
        let refused = run(&dir, "resume DIR --generations 2").0.unwrap_err();
        assert_eq!(refused.code, EXIT_USAGE);
        assert!(refused.message.contains("already has 3"), "{refused:?}");
        assert_eq!(&contents(&dir), finished());
    }

    #[test]
    fn start_refuses_a_directory_that_is_there() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 1);
        let before = contents(&dir);
        let refused = run(&dir, START).0.unwrap_err();
        assert_eq!(refused.code, EXIT_FAILURE);
        assert!(refused.message.contains("already exists"), "{refused:?}");
        assert_eq!(contents(&dir), before);
    }

    #[test]
    fn confirm_writes_every_attempt_and_the_confirmed_rule_sets_once() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 3);
        let (result, progress) = run(&dir, "confirm DIR --jobs 1");
        assert_eq!(result, Ok(String::new()));
        assert!(progress.contains("confirm, attempt 1: "), "{progress}");
        assert!(progress.contains("note: these are not the seeds"));
        let after = contents(&dir);

        let file = json(&dir.join(CONFIRMATION));
        assert_eq!(file["search_protocol"], false);
        assert_eq!(file["generations"], 3);
        let history = History::read(&dir).unwrap();
        let cells = file["cells"].as_array().unwrap();
        assert_eq!(cells.len(), history.archive.elites().count());
        let mut confirmed = 0;
        for cell in cells {
            let name = format!("{}.toml", cell["cell"].as_str().unwrap());
            let text = fs::read_to_string(dir.join(ELITES).join(name));
            assert_eq!(cell["confirmed"] == true, text.is_ok());
            if let Ok(text) = text {
                confirmed += 1;
                let attempts = cell["attempts"].as_array().unwrap();
                assert_eq!(attempts.last().unwrap()["rules"], text);
                assert!(gameofme_rules::parse(&text).is_ok());
            }
        }
        assert!(confirmed > 0, "{progress}");

        // Again: nothing to do. Then anew, and with another number of jobs.
        let id = format!("the id of this run is {}\n", history.run);
        let (result, progress) = run(&dir, "confirm DIR");
        assert_eq!(result, Ok(String::new()));
        assert!(progress.starts_with("already confirmed"), "{progress}");
        assert!(progress.ends_with(&id) && !progress.contains("simulations"));
        assert_eq!(contents(&dir), after);
        fs::remove_file(dir.join(CONFIRMATION)).unwrap();
        let refused = run(&dir, "confirm DIR").0.unwrap_err();
        assert!(refused.message.contains(".toml already exists"));
        fs::remove_dir_all(dir.join(ELITES)).unwrap();
        assert!(run(&dir, "confirm DIR --jobs 5").0.is_ok());
        assert_eq!(contents(&dir), after);

        // Killed between the record and the copies: the copies are made, without a simulation.
        fs::remove_dir_all(dir.join(ELITES)).unwrap();
        let (result, progress) = run(&dir, "confirm DIR");
        assert!(result.is_ok() && !progress.contains("simulations"));
        assert_eq!(contents(&dir), after);
    }

    #[test]
    fn confirm_wants_a_generation_but_accepts_an_empty_archive() {
        let temp = TempDir::new();
        let dir = temp.0.join("new");
        copy_of_finished(&dir, 0);
        let refused = run(&dir, "confirm DIR").0.unwrap_err();
        assert!(refused.message.contains("no generations"), "{refused:?}");

        // Its one candidate is rejected.
        let dir = temp.0.join("empty");
        let start = "start DIR --seed 1 --generations 1 --population 1";
        run(&dir, start).0.unwrap();
        let (result, progress) = run(&dir, "confirm DIR");
        assert!(result.is_ok());
        assert!(progress.contains("confirmed 0 of 0"), "{progress}");
        assert_eq!(json(&dir.join(CONFIRMATION))["cells"], Value::Array(vec![]));

        // So there is nothing to hold out, and nothing is spent on finding that out.
        let before = contents(&dir);
        let (result, progress) = run(&dir, "holdout DIR --run ID --below-bar");
        assert!(result.unwrap_err().message.contains("were not used"));
        assert_eq!(progress, "");
        assert_eq!(contents(&dir), before);
        assert!(!marker(&temp.0).exists());
    }

    /// Looks at the run's directory whenever a line of progress is written.
    struct Lookout<'a> {
        dir: &'a Path,
        lines: String,
    }

    impl Write for Lookout<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let line = std::str::from_utf8(bytes).unwrap();
            if line.starts_with("holdout: ") {
                // While it simulates the plan is stored, and there is no result.
                assert!(self.dir.join(HOLDOUT_PLAN).exists());
                assert!(!self.dir.join(HOLDOUT).exists());
            } else {
                assert!(self.dir.join(HOLDOUT).exists(), "too early: {line}");
            }
            self.lines.push_str(line);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn holdout_shows_nothing_before_its_result_is_stored_and_runs_once() {
        let temp = TempDir::new();
        let dir = confirmed_run(&temp);
        let settings = tiny(&temp.0);
        let id = History::read(&dir).unwrap().run;
        let args = ["holdout", dir.to_str().unwrap(), "--run", &id, BELOW_BAR].map(OsString::from);
        let mut lookout = Lookout {
            dir: &dir,
            lines: String::new(),
        };
        let result = execute_with(&args, &settings, &mut lookout);
        assert_eq!(result, Ok(Finished::silent(0)));
        let progress = lookout.lines;
        assert!(progress.contains("holdout: 5 rule sets on 2 seeds, 20 simulations"));
        assert!(progress.contains("\nchasers (s2c0): not won, no confirmed rule set"));
        assert!(progress.contains(" of 4 cells won, 3 needed: the bar is not met"));

        let file = json(&dir.join(HOLDOUT));
        assert_eq!(file["search_protocol"], false);
        assert_eq!(file["bar_met"], false);
        assert_eq!(file["below_bar"], true);
        assert_eq!(
            file["plan"]["protocol"]["seeds"],
            serde_json::json!([41, 42])
        );
        for (at, (name, cell)) in TARGETS.into_iter().enumerate() {
            let contest = &file["contests"][at];
            assert_eq!(contest["entry"], name);
            assert_eq!(contest["target"], cell.to_string());
            assert!(contest["bar"].is_f64());
            assert_eq!(contest["evolved"].is_null(), name != "boil");
            // The entry is recorded as it is on disk.
            let path = settings.library.join(format!("{name}.toml"));
            let text = fs::read_to_string(path).unwrap();
            assert_eq!(file["plan"]["pairings"][at]["entry"]["rules"], text);
        }

        let after = contents(&dir);
        let (result, progress) = run(&dir, "holdout DIR --run ID");
        assert!(result.unwrap_err().message.contains("runs once ever"));
        assert_eq!(progress, "");
        assert_eq!(contents(&dir), after);
    }

    /// The library files of [`TARGETS`], copied into `root`.
    fn copy_of_library(root: &Path) -> PathBuf {
        let library = root.join("library");
        fs::create_dir(&library).unwrap();
        for (name, _) in TARGETS {
            let name = format!("{name}.toml");
            fs::copy(tiny(root).library.join(&name), library.join(&name)).unwrap();
        }
        library
    }

    /// The refusal of `holdout`, which leaves everything in `root` as it was.
    fn refused_holdout(root: &Path, dir: &Path, id: &str, settings: &Settings) -> String {
        let before = contents(root);
        let args = ["holdout", dir.to_str().unwrap(), "--run", id, BELOW_BAR].map(OsString::from);
        let (result, progress) = run_with(&args, settings);
        let error = result.unwrap_err();
        assert_eq!(error.code, EXIT_FAILURE);
        assert_eq!(progress, "");
        assert_eq!(contents(root), before);
        error.message
    }

    #[test]
    fn every_challenger_meets_the_entry_of_its_own_cell() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        run_with_challengers(&dir);
        let (result, progress) = run(&dir, "holdout DIR --run ID");
        assert_eq!(result, Ok(String::new()));
        assert!(progress.contains("holdout: 7 rule sets on 2 seeds"));
        assert!(progress.contains("1 of 4 cells won, 3 needed: the bar is not met"));

        let file = json(&dir.join(HOLDOUT));
        assert_eq!(
            (&file["wins"], &file["below_bar"]),
            (&json!(1), &json!(false))
        );
        let protocol = protocol_on(&History::read(&dir).unwrap().manifest, &[41, 42]);
        let founders = propose(&Archive::new(), Strategy::Evolve, 2, 1, 78).unwrap();
        let mut seen: Vec<Vec<SeedFigures>> = Vec::new();
        for (at, (name, target)) in TARGETS.into_iter().enumerate() {
            let contest = &file["contests"][at];
            assert_eq!(contest["entry"], name);
            assert_eq!(contest["target"], target.to_string());

            let entry = tiny(&temp.0).library.join(format!("{name}.toml"));
            let entry = alone(&fs::read_to_string(entry).unwrap(), &protocol);
            assert_eq!(contest["library"]["figures"], json!(entry), "{name}");
            seen.push(entry);

            let founder = CHALLENGERS
                .into_iter()
                .find(|(_, id)| *id == target.to_string())
                .map(|(index, _)| founders[index].rule_text());
            let challenger = &file["plan"]["pairings"][at]["evolved"]["rules"];
            assert_eq!(challenger, &json!(founder), "{name}");
            if let Some(founder) = founder {
                let evolved = alone(&founder, &protocol);
                assert_eq!(contest["evolved"]["figures"], json!(evolved), "{name}");
                seen.push(evolved);
            }
        }
        // No two rule sets have the same figures, so none can be taken for another.
        assert_eq!(seen.len(), 7);
        for (at, figures) in seen.iter().enumerate() {
            assert!(!seen[..at].contains(figures));
        }
        let result = |at: usize| &file["contests"][at]["result"];
        assert_eq!(result(0), "no_challenger");
        assert_eq!(result(1), "won");
        assert_eq!(result(2), &json!({"wrong_cell": {"cell": "s2c0"}}));
        assert!(result(3)["not_above"]["bar"].is_f64());
        assert_eq!(result(3)["not_above"]["bar"], file["contests"][3]["bar"]);
    }

    const HELPER_ROOT: &str = "GAMEOFME_TEST_HELPER_ROOT";
    const HELPER_ARGS: &str = "GAMEOFME_TEST_HELPER_ARGS";
    const HELPER_STOPS_AT: &str = "GAMEOFME_TEST_HELPER_STOPS_AT";

    /// Passes the progress on to stderr. After a line with the text `stops_at` it does not
    /// return, and so holds up the simulations.
    struct Obstacle {
        stops_at: Option<String>,
    }

    impl Write for Obstacle {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            std::io::stderr().write_all(bytes)?;
            let line = std::str::from_utf8(bytes).unwrap();
            if self.stops_at.as_ref().is_some_and(|at| line.contains(at)) {
                // It is killed long before. If not, it must not stay for ever.
                std::thread::sleep(Duration::from_secs(60));
                std::process::exit(9);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Not a test: the process that [`helper`] starts, which is this very test program with this
    /// name as its filter. It runs a command line with the settings of [`tiny`], which the real
    /// program has no flag for. Without the environment of a helper it does nothing.
    #[test]
    fn helper_process() {
        let Some(root) = std::env::var_os(HELPER_ROOT) else {
            return;
        };
        let args = std::env::var(HELPER_ARGS).unwrap();
        let args: Vec<OsString> = args.lines().map(OsString::from).collect();
        let mut progress = Obstacle {
            stops_at: std::env::var(HELPER_STOPS_AT).ok(),
        };
        let result = execute_with(&args, &tiny(Path::new(&root)), &mut progress);
        assert_eq!(result, Ok(Finished::silent(0)));
    }

    fn helper(root: &Path, args: &[&str]) -> std::process::Command {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["evolution::cli::tests::helper_process", "--exact"])
            .env(HELPER_ROOT, root)
            .env(HELPER_ARGS, args.join("\n"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command
    }

    /// Runs the command in a process of its own and kills it when some simulations are done and
    /// others are not. Then runs it again, to the end, in this process.
    fn kill_and_repeat(root: &Path, args: &[&str], after_the_kill: impl FnOnce()) {
        let mut killed = helper(root, args)
            .env(HELPER_STOPS_AT, " of ")
            .spawn()
            .unwrap();
        let lines = BufReader::new(killed.stderr.take().unwrap()).lines();
        let last = lines
            .map(|line| line.unwrap())
            .find(|line| line.contains(" of "))
            .expect("it gets to the simulations");
        assert!(last.contains(" simulations, "), "{last}");
        killed.kill().unwrap();
        // Not an exit of its own.
        assert_eq!(killed.wait().unwrap().code(), None);
        after_the_kill();

        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        assert_eq!(run_with(&args, &tiny(root)).0, Ok(String::new()));
    }

    #[test]
    fn a_confirm_that_is_killed_and_repeated_has_the_bytes_of_one_that_was_not() {
        let temp = TempDir::new();
        let [whole, killed] = ["whole", "killed"].map(|name| temp.0.join(name).join("run"));
        for dir in [&whole, &killed] {
            copy_of_finished(dir, 1);
        }
        run(&whole, "confirm DIR").0.unwrap();
        let before = contents(&killed);
        let root = killed.parent().unwrap();
        let args = ["confirm", killed.to_str().unwrap(), "--jobs=2"];
        kill_and_repeat(root, &args, || assert_eq!(contents(&killed), before));
        assert_ne!(contents(&killed), before);
        assert_eq!(contents(&killed), contents(&whole));
    }

    #[test]
    fn a_holdout_that_is_killed_and_repeated_has_the_bytes_of_one_that_was_not() {
        let temp = TempDir::new();
        let roots = ["whole", "killed"].map(|name| temp.0.join(name));
        for root in &roots {
            run_with_challengers(&root.join("run"));
        }
        let [whole, killed] = &roots;
        let dir = killed.join("run");
        let id = History::read(&dir).unwrap().run;
        run(&whole.join("run"), "holdout DIR --run ID").0.unwrap();
        let args = ["holdout", dir.to_str().unwrap(), "--run", &id, "--jobs=2"];
        kill_and_repeat(killed, &args, || {
            assert!(marker(killed).exists() && dir.join(HOLDOUT_PLAN).exists());
            assert!(!dir.join(HOLDOUT).exists());
        });
        // The marker too.
        assert_eq!(contents(killed), contents(whole));
        assert!(dir.join(HOLDOUT).exists());
    }

    #[test]
    fn a_holdout_that_was_cut_short_is_repeated_with_the_same_inputs_only() {
        let temp = TempDir::new();
        let dir = confirmed_run(&temp);
        let id = History::read(&dir).unwrap().run;
        let on_seed = |seed| Settings {
            holdout_seeds: vec![seed],
            ..tiny(&temp.0)
        };
        let holdout = |jobs: &str| {
            let args = [
                "holdout",
                dir.to_str().unwrap(),
                "--run",
                &id,
                BELOW_BAR,
                jobs,
            ];
            run_with(&args.map(OsString::from), &on_seed(41))
        };
        assert!(holdout("--jobs=1").0.is_ok());
        let after = contents(&temp.0);

        // As a kill leaves it: during the simulations or while the result was being stored, and
        // between the marker and the plan. Then as an older build left it, without a marker.
        let [plan, result] = [HOLDOUT_PLAN, HOLDOUT].map(|name| dir.join(name));
        let marker = marker(&temp.0);
        for (missing, reason) in [
            (vec![&result], "exactly as it was started"),
            (vec![&result, &plan], "the held-out seeds were spent on run"),
            (vec![&result, &marker], "exactly as it was started"),
        ] {
            for path in missing {
                fs::remove_file(path).unwrap();
            }
            let message = refused_holdout(&temp.0, &dir, &id, &on_seed(43));
            assert!(message.contains(reason), "{message}");
            let (result, progress) = holdout("--jobs=5");
            assert!(result.is_ok());
            assert!(progress.starts_with("this very test was started before"));
            assert_eq!(contents(&temp.0), after);
        }
    }

    #[test]
    fn the_held_out_seeds_are_spent_on_one_run_wherever_the_others_are() {
        let temp = TempDir::new();
        let dir = confirmed_run(&temp);
        let settings = Settings {
            holdout_seeds: vec![41],
            ..tiny(&temp.0)
        };
        let id = History::read(&dir).unwrap().run;
        let holdout = |dir: &Path| {
            let args =
                ["holdout", dir.to_str().unwrap(), "--run", &id, BELOW_BAR].map(OsString::from);
            run_with(&args, &settings).0
        };

        // Another run, confirmed too, in the same place.
        let other = temp.0.join("other");
        copy_of_finished(&other, 2);
        run(&other, "confirm DIR").0.unwrap();
        // A copy of the first one, made before the test, elsewhere.
        let copy = temp.0.join("far/away/copy");
        for (name, bytes) in contents(&dir) {
            let path = copy.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }

        assert!(holdout(&dir).is_ok());
        let marked = json(&settings.holdout_marker);
        assert_eq!(marked["seeds"], json!([41]));
        assert_eq!(marked["run"], id);
        let plan = fs::read_to_string(dir.join(HOLDOUT_PLAN)).unwrap();
        assert_eq!(marked["plan"], hash_of(&plan));

        // It has the same id, because it has the same manifest, but another plan.
        let message = refused_holdout(&temp.0, &other, &id, &settings);
        assert!(message.contains("runs once ever"), "{message}");
        assert!(message.contains(&format!("spent on run {id}")), "{message}");

        // The copy is the same test: it computes the same bytes and shows nothing new.
        assert!(holdout(&copy).is_ok());
        assert_eq!(contents(&copy), contents(&dir));
    }

    #[test]
    fn holdout_checks_its_inputs_before_it_starts() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 1);
        let id = History::read(&dir).unwrap().run;
        let refused = |settings: &Settings, needle: &str| {
            let message = refused_holdout(&temp.0, &dir, &id, settings);
            assert!(message.contains(needle), "{needle}: {message}");
        };
        let settings = tiny(&temp.0);
        refused(&settings, "run confirm first");
        let progress = run(&dir, "confirm DIR").1;
        assert!(progress.contains(&format!("the id of this run is {id}\n")));

        let message = refused_holdout(&temp.0, &dir, "0123", &settings);
        assert!(message.contains("--run is '0123'"), "{message}");
        assert!(message.contains(&id), "{message}");
        let design = Settings {
            search: Protocol::selection(),
            ..tiny(&temp.0)
        };
        refused(&design, "not searched at the settings of the design");
        let nowhere = Settings {
            holdout_marker: temp.0.join("no/such/marker.json"),
            ..tiny(&temp.0)
        };
        refused(&nowhere, "the held-out seeds were not used");

        // Every entry is pinned, to the byte.
        let elsewhere = Settings {
            library: copy_of_library(&temp.0),
            ..tiny(&temp.0)
        };
        for (name, _) in TARGETS {
            let path = elsewhere.library.join(format!("{name}.toml"));
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{text}\n")).unwrap();
            refused(
                &elsewhere,
                &format!("{name}.toml is not the entry the test is about"),
            );
            fs::remove_file(&path).unwrap();
            refused(&elsewhere, &format!("{name}.toml: holdout must be run"));
            fs::write(&path, text).unwrap();
        }

        let elite = dir.join(ELITES).join("s2c1.toml");
        let text = fs::read_to_string(&elite).unwrap();
        fs::write(&elite, "other").unwrap();
        refused(&settings, "not the rule set in confirm.json");
        fs::remove_file(&elite).unwrap();
        refused(&settings, "s2c1.toml is missing");
        fs::write(&elite, text).unwrap();

        let path = dir.join(CONFIRMATION);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replacen("0.", "0.0", 1)).unwrap();
        refused(&settings, "confirm.json: ");
        fs::write(&path, text).unwrap();
        // A generation from elsewhere, for a judged run gets none from `resume`.
        let second = Path::new("generations/0002.json");
        fs::write(dir.join(second), &finished()[second]).unwrap();
        refused(&settings, "now it has 2");
    }

    /// Calls `act` with each line of progress, before the simulations go on.
    struct Meanwhile<F>(F);

    impl<F: FnMut(&str)> Write for Meanwhile<F> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            (self.0)(std::str::from_utf8(bytes).unwrap());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn confirm_stores_nothing_when_a_generation_arrives_meanwhile() {
        let temp = TempDir::new();
        let third = Path::new("generations/0003.json");
        let args = |dir: &Path| [OsString::from("confirm"), OsString::from(dir)];

        // The last elite of s2c1 fails, so that there is a second attempt, or would be.
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 2);
        let mut lines = String::new();
        let mut progress = Meanwhile(|line: &str| {
            lines.push_str(line);
            if line.starts_with("confirm, attempt 1: ") {
                fs::write(dir.join(third), &finished()[third]).unwrap();
            }
        });
        let result = execute_with(&args(&dir), &tiny(&temp.0), &mut progress);
        let refused = result.unwrap_err();
        assert_eq!(refused.code, EXIT_FAILURE);
        let reason = "it had 2 generations, and now it has 3. Nothing was stored";
        assert!(refused.message.contains(reason), "{refused:?}");
        assert!(!lines.contains("attempt 2"), "{lines}");
        // The generation is there, and nothing else: the run is not closed.
        assert_eq!(&contents(&dir), finished());
        assert!(run(&dir, "confirm DIR").0.is_ok());
    }

    #[test]
    fn a_holdout_that_cannot_meet_the_bar_needs_the_word_of_the_user() {
        let temp = TempDir::new();
        // Two of the three challengers, so one too few.
        let dir = temp.0.join("run");
        run_confirmed_with(&CHALLENGERS[..2], &dir);
        let before = contents(&temp.0);
        let line = "2 of the 4 target cells of holdout have a confirmed rule set: s2c2 (herds), \
                    s0c0 (drifters); it needs 3";
        let (result, progress) = run(&dir, "confirm DIR");
        assert!(result.is_ok() && progress.contains(line), "{progress}");
        let (result, progress) = run(&dir, "holdout DIR --run ID");
        let refused = result.unwrap_err();
        assert_eq!((refused.code, progress.as_str()), (EXIT_FAILURE, ""));
        assert!(refused.message.starts_with(line), "{refused:?}");
        assert!(
            refused
                .message
                .contains("for the user to decide, with --below-bar")
        );
        // Neither a marker nor a plan.
        assert_eq!(contents(&temp.0), before);

        assert!(run(&dir, "holdout DIR --run ID --below-bar").0.is_ok());
        assert_eq!(json(&dir.join(HOLDOUT))["below_bar"], true);
    }

    #[test]
    fn a_panic_in_holdout_shows_nothing_and_says_what_can_be_done() {
        let temp = TempDir::new();
        let dir = confirmed_run(&temp);
        let id = History::read(&dir).unwrap().run;
        let args = ["holdout", dir.to_str().unwrap(), "--run", &id, BELOW_BAR];
        let args = args.map(OsString::from);
        let mut lines = 0;
        // The lines are written on the threads of the simulations, so this is a panic in one.
        let mut progress = Meanwhile(|line: &str| {
            lines += 1;
            if line.contains(" of 20 simulations") {
                std::panic::resume_unwind(Box::new("not today"));
            }
        });
        let result = execute_with(&args, &tiny(&temp.0), &mut progress);
        let refused = result.unwrap_err();
        assert_eq!(refused.code, EXIT_FAILURE);
        let marker = marker(&temp.0);
        for needle in [
            " panicked: not today. ",
            "nothing has been shown",
            "may be repeated with the same plan",
            &format!(
                "the user may delete the marker {} by hand",
                marker.display()
            ),
            "\nmatrix = [",
        ] {
            assert!(refused.message.contains(needle), "{needle}: {refused:?}");
        }
        assert!(marker.exists() && !dir.join(HOLDOUT).exists());
        assert!(lines >= 2);
        // And the repeat is allowed.
        assert!(run_with(&args, &tiny(&temp.0)).0.is_ok());
        assert!(dir.join(HOLDOUT).exists());
    }

    #[test]
    fn a_judged_run_is_closed() {
        let temp = TempDir::new();
        let dir = confirmed_run(&temp);
        let before = contents(&dir);
        let refused = run(&dir, "resume DIR --generations 2").0.unwrap_err();
        assert_eq!(refused.code, EXIT_FAILURE);
        assert!(refused.message.contains("confirm.json is there"));
        assert!(refused.message.contains("start a new run"), "{refused:?}");
        // To have no more than it has is no change.
        assert!(run(&dir, "resume DIR --generations 1").0.is_ok());
        assert_eq!(contents(&dir), before);
    }

    #[test]
    fn a_panic_is_said_loudly_and_the_search_goes_on() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 0);
        let mut store = Store::open(&dir).unwrap();
        let limits = Limits {
            generations: 2,
            jobs: 4,
            max_hours: None,
        };
        let before = |run, seed| {
            if (run, seed) == (Run::Standard, 2) {
                std::panic::resume_unwind(Box::new("not today"));
            }
        };
        let mut progress = Vec::new();
        let clock = Instant::now();
        let code = go_on(&mut store, limits, &clock, &before, &mut progress);
        assert_eq!((code, store.history().generations), (Ok(0), 2));
        let progress = String::from_utf8(progress).unwrap();
        let warnings = progress
            .lines()
            .filter(|line| {
                line.starts_with("WARNING: candidate ")
                    && line.ends_with("standard run of seed 2 panicked: not today")
            })
            .count();
        assert!(warnings >= 2, "{progress}");
        assert!(progress.contains("its rule set is in generations/0002.json"));
        let panicked = Counts::of(&store.history().last).panicked;
        assert!(progress.contains(&format!("panicked {panicked}; ")) && panicked > 0);

        // When nothing works, it stops.
        let limits = Limits {
            generations: 3,
            ..limits
        };
        let before = |_, _| std::panic::resume_unwind(Box::new("never"));
        let stopped = go_on(&mut store, limits, &clock, &before, &mut Vec::new());
        let error = stopped.unwrap_err();
        assert_eq!(error.code, EXIT_FAILURE);
        assert!(error.message.starts_with("every candidate panicked"));
        assert_eq!(History::read(&dir).unwrap().generations, 2);
    }

    #[test]
    fn what_a_killed_start_leaves_is_called_empty() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        fs::create_dir_all(dir.join("generations")).unwrap();
        for line in [
            START,
            "resume DIR --generations 2",
            "show DIR",
            "confirm DIR",
        ] {
            let refused = run(&dir, line).0.unwrap_err();
            assert_eq!(refused.code, EXIT_FAILURE);
            let expected = "holds no results and can be deleted";
            assert!(refused.message.contains(expected), "{refused:?}");
        }
        assert_eq!(contents(&dir).len(), 0);
    }

    #[test]
    fn compare_scores_runs_of_two_strategies_whatever_the_jobs() {
        let temp = TempDir::new();
        let [ours, theirs] = ["evolve", "random"].map(|name| temp.0.join(name));
        copy_of_finished(&ours, 1);
        let start = "start DIR --seed 2 --generations 1 --population 7 --strategy random";
        run(&theirs, start).0.unwrap();
        let compare = |dirs: &[&PathBuf], jobs: &str| {
            let mut args = vec![OsString::from("compare"), jobs.into()];
            args.extend(dirs.iter().map(OsString::from));
            run_with(&args, &tiny(&temp.0))
        };
        let (result, progress) = compare(&[&ours, &theirs], "--jobs=1");
        assert_eq!(result, Ok(String::new()));
        assert!(!progress.contains("evolve against random"), "{progress}");
        assert!(progress.contains("no verdict, because"), "{progress}");
        assert!(progress.contains("seconds not recorded"), "{progress}");
        let path = ours.join(COMPARISON);
        let text = fs::read(&path).unwrap();
        let file = json(&path);
        assert_eq!(file["search_protocol"], false);
        assert_eq!(file["design_comparison"], false);
        assert_eq!(file["verdicts"], Value::Array(vec![]));
        // Protocol, sizes, two numbers of runs and their seeds.
        assert_eq!(file["not_the_design"].as_array().unwrap().len(), 5);
        assert_eq!(file["runs"][0]["compute"]["seconds"], Value::Null);
        let history = History::read(&ours).unwrap();
        assert!(history.simulations.standard >= 7);
        assert_eq!(
            file["runs"][0]["compute"]["simulations"]["standard"],
            history.simulations.standard
        );
        assert_eq!(file["arms"].as_array().unwrap().len(), 2);
        assert!(!theirs.join(COMPARISON).exists());

        let refused = compare(&[&ours, &theirs], "--jobs=1").0.unwrap_err();
        assert!(refused.message.contains("already exists"), "{refused:?}");
        fs::remove_file(&path).unwrap();
        assert!(compare(&[&ours, &theirs], "--jobs=5").0.is_ok());
        assert_eq!(fs::read(&path).unwrap(), text);

        // Refusals name the run and store nothing.
        fs::remove_file(&path).unwrap();
        run(&theirs, "resume DIR --generations 2").0.unwrap();
        let refused = compare(&[&ours, &theirs], "--jobs=1").0.unwrap_err();
        assert!(refused.message.contains("number of generations"));
        let nowhere = temp.0.join("nowhere");
        let refused = compare(&[&ours, &nowhere], "--jobs=1").0.unwrap_err();
        assert!(refused.message.starts_with(&nowhere.display().to_string()));
        assert!(!path.exists());
    }

    #[test]
    fn the_score_of_each_of_several_runs_is_that_of_its_own_elites() {
        let temp = TempDir::new();
        // Founders with the cells their archive has them in. On the comparison seeds some are in
        // one cell with another one, and some fail a gate.
        type Elites = &'static [(usize, &'static str)];
        let runs: [(&str, Strategy, u64, Elites); 4] = [
            (
                "a",
                Strategy::Evolve,
                2,
                &[(2, "s1c2"), (13, "s2c0"), (50, "s2c2"), (51, "s2c1")],
            ),
            (
                "b",
                Strategy::Random,
                1,
                &[(37, "s0c0"), (57, "s2c0"), (10, "s3c3")],
            ),
            ("c", Strategy::Evolve, 3, &[(27, "s1c1")]),
            ("d", Strategy::Random, 3, &[(30, "s0c0"), (31, "s0c1")]),
        ];
        let mut args = vec![OsString::from("compare")];
        for (name, strategy, seed, elites) in runs {
            let elites: Vec<(usize, Cell)> =
                elites.iter().map(|(at, id)| (*at, cell(id))).collect();
            let dir = temp.0.join(name);
            made_up_run(&dir, strategy, seed, 61, &elites);
            args.push(dir.into());
        }
        run_with(&args, &tiny(&temp.0)).0.unwrap();
        let file = json(&temp.0.join("a").join(COMPARISON));

        let protocol = Protocol {
            seeds: vec![51, 52],
            ..small()
        };
        let (mut shared, mut failed) = (0, 0);
        let mut scores = Vec::new();
        for (at, (name, strategy, seed, elites)) in runs.into_iter().enumerate() {
            let founders = propose(&Archive::new(), strategy, seed, 1, 61).unwrap();
            // The highest mean in each cell.
            let mut best: BTreeMap<String, f64> = BTreeMap::new();
            for (index, _) in elites {
                let founder = &founders[*index];
                let figures = alone(&founder.rule_text(), &protocol);
                match judge(&figures, founder.rules.params().max_speed) {
                    Ok(judged) => {
                        let so_far = best.entry(judged.cell.to_string()).or_insert(0.0);
                        shared += usize::from(*so_far > 0.0);
                        *so_far = so_far.max(judged.mean);
                    }
                    Err(_) => failed += 1,
                }
            }
            let expected: f64 = best.values().sum();
            let found = &file["runs"][at];
            assert_eq!(
                (&found["seed"], &found["strategy"]),
                (&json!(seed), &json!(strategy))
            );
            let score = found["score"].as_f64().unwrap();
            assert!(
                (score - expected).abs() < 1e-12,
                "{name}: {score} {expected}"
            );
            assert_eq!(found["cells"], json!(best.keys().collect::<Vec<_>>()));
            scores.push(score);
        }
        assert!(shared >= 2 && failed >= 1, "{shared} {failed}");
        assert!(scores.iter().all(|score| *score > 0.1), "{scores:?}");
        assert_eq!(file["arms"][0]["scores"], json!([scores[0], scores[2]]));
        assert_eq!(file["arms"][1]["scores"], json!([scores[1], scores[3]]));
    }

    #[test]
    fn the_program_judges_on_the_seeds_of_the_design() {
        let design = Settings::design();
        assert_eq!(design.search, Protocol::selection());
        assert!(design.confirm_seeds.into_iter().eq(5001..=5016));
        assert!(design.holdout_seeds.into_iter().eq(6001..=6016));
        assert!(design.comparison_seeds.into_iter().eq(6101..=6108));
        assert_eq!(design.library, Path::new("rules"));
        // In this repository, wherever the program is run. Looked at only by its name.
        let marker = design.holdout_marker;
        assert!(marker.is_absolute() && marker.ends_with("evolution-runs/holdout-6001-6016.json"));
        let repository = marker.ancestors().nth(2).unwrap();
        assert!(repository.join("crates/runner/Cargo.toml").exists());
    }

    #[test]
    fn a_bad_command_line_creates_nothing() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        for (from, to) in [
            ("--population 7", "--population 0"),
            ("--population 7", "--population 10001"),
            ("--generations 2", "--generations 0"),
            ("--generations 2", "--generations 10000"),
            ("--jobs 4", "--jobs 0"),
            ("--jobs 4", "--max-hours 0"),
            ("--jobs 4", "--strategy other"),
            ("--seed 1 ", ""),
        ] {
            let line = START.replace(from, to);
            let refused = run(&dir, &line).0.unwrap_err();
            assert_eq!(refused.code, EXIT_USAGE, "{line}");
            assert!(!dir.exists(), "{line}");
        }
    }

    #[test]
    fn an_external_run_stops_after_generation_1_and_says_who_goes_on() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        let (result, progress) = run(&dir, &format!("{START} --strategy external"));
        assert!(result.is_ok());
        assert!(progress.contains("gameofme-evolve step"), "{progress}");
        let before = contents(&dir);
        assert_eq!(before.len(), 2);
        // Generation 1 is what it has, so to ask for no more is to ask for nothing.
        assert!(run(&dir, "resume DIR --generations 1").0.is_ok());
        let refused = run(&dir, "resume DIR --generations 2").0.unwrap_err();
        assert_eq!(refused.code, EXIT_FAILURE);
        assert!(refused.message.contains("gameofme-evolve step"));
        assert_eq!(contents(&dir), before);
    }

    /// A rule file with this description around a founder of run seed 1. The one at index 6
    /// passes every gate of the small protocol.
    fn proposal_text(founder: usize, description: &str) -> String {
        let founders = propose(&Archive::new(), Strategy::Random, 1, 1, POPULATION).unwrap();
        gameofme_rules::to_toml(&gameofme_rules::RuleFile {
            name: "mine".to_owned(),
            description: description.to_owned(),
            rules: founders[founder].rules.clone(),
        })
    }

    /// Starts an external run in `root/name` and writes one good, one invalid, one out-of-range and
    /// one hostile proposal, which leaves three places without a file.
    fn external_run(root: &Path, name: &str) -> (PathBuf, PathBuf) {
        let dir = root.join(name);
        let start = "start DIR --seed 2 --generations 1 --population 7 --strategy external";
        run(&dir, start).0.unwrap();
        let proposals = root.join(format!("{name}-proposals"));
        fs::create_dir(&proposals).unwrap();
        let good = proposal_text(6, "Small groups\nchase each other.");
        let fast = good.replace("max_speed = 200.0", "max_speed = 900.0");
        assert_ne!(fast, good);
        for (name, text) in [
            ("b.toml", good.as_str()),
            ("a.toml", "format = 1\nmatrix = 3"),
            ("c.toml", &fast),
            ("d.toml", "name = \"\u{1b}[31m\""),
            (".hidden.toml", "nothing"),
        ] {
            fs::write(proposals.join(name), text).unwrap();
        }
        (dir, proposals)
    }

    fn step(dir: &Path, proposals: &Path, jobs: &str) -> (Result<String, CliError>, String) {
        let mut args = vec![OsString::from("step"), dir.into(), "--proposals".into()];
        args.extend([proposals.into(), jobs.into()]);
        run_with(&args, &tiny(dir.parent().unwrap()))
    }

    #[test]
    fn a_step_scores_what_is_usable_records_the_rest_and_shows_it_in_words() {
        let temp = TempDir::new();
        let (dir, proposals) = external_run(&temp.0, "run");
        let given = contents(&proposals);
        let (result, progress) = step(&dir, &proposals, "--jobs=1");
        assert_eq!(result, Ok(String::new()));
        assert!(progress.starts_with("generation 2 of 10: 1 of 7 places"));
        assert!(
            progress.contains("place 0 (a.toml) is used up"),
            "{progress}"
        );
        assert!(progress.contains("place 6 (no file) is used up"));
        assert!(progress.ends_with("stored; 8 generations are left\n"));
        assert!(!progress.contains("seed"), "{progress}");
        assert_eq!(contents(&proposals), given);

        // Another number of jobs gives the same bytes.
        let (again, others) = external_run(&temp.0, "again");
        step(&again, &others, "--jobs=5").0.unwrap();
        assert_eq!(contents(&again), contents(&dir));

        let text = run(&dir, "show DIR").0.unwrap();
        assert!(!text.contains("seed") && !text.contains('\u{1b}'), "{text}");
        let shown: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(shown["generations_left"], 8);
        let last = &shown["last_generation"];
        assert_eq!(
            (&last["unusable"], &last["generation"]),
            (&json!(6), &json!(2))
        );
        let candidates = last["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), POPULATION);
        for (index, needle) in [
            (0, "used up: "),
            (1, "entered: "),
            (2, "max_speed is 900; it must be 200"),
            (3, "line 1 has the character U+001B"),
            (4, "no file was proposed"),
        ] {
            let result = candidates[index]["result"].as_str().unwrap();
            assert_eq!(candidates[index]["index"], index);
            assert!(result.contains(needle), "{result}");
        }
        assert_eq!(candidates[1]["file"], "b.toml");
        let expectation = "Small groups chase each other.";
        assert_eq!(candidates[1]["expectation"], expectation);
        // The rule set is in the archive, and the figures are there without their seeds.
        let archive = shown["archive"].as_array().unwrap();
        let ours = archive
            .iter()
            .find(|elite| elite["candidate"] == "candidate 1 of generation 2")
            .unwrap();
        let rules = gameofme_rules::parse(ours["rules"].as_str().unwrap()).unwrap();
        let written = gameofme_rules::parse(&proposal_text(6, "")).unwrap();
        assert_eq!(rules.rules, written.rules);
        assert_eq!(ours["figures"].as_array().unwrap().len(), 2);

        // A judged run is closed; confirm and the other commands take it as any other.
        run(&dir, "confirm DIR").0.unwrap();
        let confirmed = json(&dir.join(CONFIRMATION));
        assert_eq!(confirmed["cells"].as_array().unwrap().len(), archive.len());
        let before = contents(&dir);
        let (refused, progress) = step(&dir, &proposals, "--jobs=1");
        assert!(
            refused
                .unwrap_err()
                .message
                .contains("confirm.json is there")
        );
        assert_eq!(progress, "");
        assert!(run(&dir, "resume DIR --generations 2").0.is_ok());
        assert_eq!(contents(&dir), before);

        // Against a run of the plain code with the same sizes. The two external runs are copies.
        let ours = temp.0.join("evolve");
        copy_of_finished(&ours, 2);
        let compare = |a: &Path, b: &Path| {
            run_with(&["compare".into(), a.into(), b.into()], &tiny(&temp.0)).0
        };
        assert!(
            compare(&dir, &again)
                .unwrap_err()
                .message
                .contains("same run")
        );
        let (compared, progress) = run_with(
            &["compare".into(), (&ours).into(), (&dir).into()],
            &tiny(&temp.0),
        );
        compared.unwrap();
        let file = json(&ours.join(COMPARISON));
        // Three bad files and three missing ones.
        assert_eq!(file["runs"][0]["unusable"], 0);
        assert_eq!(file["runs"][1]["unusable"], 6);
        for needle in ["0 places used up without", "6 places used up without"] {
            assert!(progress.contains(needle), "{progress}");
        }
        assert_eq!(file["runs"][1]["strategy"], "external");
        let elites = file["runs"][1]["elites"].as_array().unwrap();
        assert_eq!(elites.len(), archive.len());
    }

    #[test]
    fn a_step_that_is_refused_uses_up_nothing() {
        let temp = TempDir::new();
        let (dir, proposals) = external_run(&temp.0, "run");
        let evolve = temp.0.join("evolve");
        copy_of_finished(&evolve, 1);
        let random = temp.0.join("random");
        let start = "start DIR --seed 1 --generations 1 --population 1 --strategy random";
        run(&random, start).0.unwrap();
        let empty = temp.0.join("empty");
        fs::create_dir(&empty).unwrap();
        fs::write(empty.join(".DS_Store"), "").unwrap();
        let surplus = temp.0.join("surplus");
        fs::create_dir(&surplus).unwrap();
        for index in 0..=POPULATION {
            fs::write(surplus.join(format!("{index}.toml")), proposal_text(6, "")).unwrap();
        }
        let above = temp.0.join("above");
        fs::create_dir_all(above.join("02")).unwrap();
        fs::write(above.join("02/00.toml"), proposal_text(6, "")).unwrap();
        let before = contents(&temp.0);
        let refused = |dir: &Path, proposals: &Path, needle: &str| {
            let (result, progress) = step(dir, proposals, "--jobs=2");
            let error = result.unwrap_err();
            assert_eq!(error.code, EXIT_FAILURE);
            assert!(error.message.contains(needle), "{error:?}");
            assert_eq!(progress, "");
            assert_eq!(contents(&temp.0), before);
        };
        refused(&evolve, &proposals, "a run of strategy evolve");
        refused(&random, &proposals, "a run of strategy random");
        refused(&dir, &surplus, "more than 7 files");
        refused(&dir, &empty, "no regular file named *.toml");
        // The directory above the one that was meant.
        refused(&dir, &above, "no regular file named *.toml");
        refused(&dir, &temp.0.join("nowhere"), "nowhere");
        refused(&dir, &dir, "one inside the other");
        refused(&dir, &dir.join("generations"), "one inside the other");
        refused(&dir, &temp.0, "one inside the other");
        assert_eq!(History::read(&dir).unwrap().generations, 1);

        // With one rule file there, even an invalid one, the generation is spent.
        fs::write(above.join("z.toml"), "nothing").unwrap();
        step(&dir, &above, "--jobs=2").0.unwrap();
        let history = History::read(&dir).unwrap();
        assert_eq!((history.generations, history.unusable), (2, 7));
    }

    #[test]
    fn a_step_that_fails_names_the_candidate_and_no_seed() {
        let temp = TempDir::new();
        let (dir, proposals) = external_run(&temp.0, "run");
        let stored = contents(&dir);
        let mut out = Vec::new();
        let before = |_, _| std::panic::resume_unwind(Box::new("not today"));
        let failed = super::step(&dir, &proposals, 2, &before, &Progress::new(&mut out));
        let error = failed.unwrap_err();
        assert_eq!(error.code, EXIT_FAILURE);
        assert_eq!(
            error.message,
            "generation 2 was not made: every candidate panicked, 1 in all; the first was \
             candidate 1 of generation 2: not today. This is a fault in the program, not in a \
             proposal; nothing was stored"
        );
        assert!(!String::from_utf8(out).unwrap().contains("seed"));
        assert_eq!(contents(&dir), stored);
    }

    #[test]
    fn no_failed_simulation_tells_its_seed_in_a_step() {
        let at = FailedRun {
            subject: Subject::Candidate(CandidateId {
                generation: 2,
                index: 5,
            }),
            run: Run::Standard,
            seed: 987,
            rules: "the rule file".to_owned(),
        };
        let panic = Panic {
            at: at.clone(),
            message: "not\ntoday".to_owned(),
        };
        let build = RunError::Build {
            seed: 987,
            source: RuleSet::new(0, vec![], gameofme_sim::Params::default()).unwrap_err(),
        };
        let setting = |setting| RunError::InvalidSetting {
            setting,
            message: "seeds holds 987 twice".to_owned(),
        };
        for (error, names_it) in [
            (EvaluateError::Settings(setting(Setting::Seeds)), false),
            (
                EvaluateError::Run {
                    at: at.clone(),
                    source: setting(Setting::Seeds),
                },
                true,
            ),
            (EvaluateError::Run { at, source: build }, true),
            (EvaluateError::Panicked(panic.clone()), true),
            (
                EvaluateError::AllPanicked {
                    candidates: 3,
                    first: panic,
                },
                true,
            ),
        ] {
            let error = StoreError::Evaluate(error);
            // As the other commands say it.
            assert!(CliError::from(error.clone()).message.contains("987"));
            let message = step_failure("generation 2 was not made", error).message;
            assert!(
                !message.contains("987") && !message.contains("seed"),
                "{message}"
            );
            assert!(message.contains("a fault in the program"), "{message}");
            assert!(!message.contains('\n'), "{message}");
            let named = message.contains("candidate 5 of generation 2");
            assert_eq!(named, names_it, "{message}");
        }
        // What is no failed simulation is said as elsewhere.
        let other = StoreError::Propose("no".to_owned());
        assert_eq!(step_failure("x", other.clone()), other.into());
    }

    #[test]
    fn show_prints_the_archive_and_the_last_outcomes_and_changes_nothing() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 3);
        let (result, progress) = run(&dir, "show DIR");
        assert_eq!(progress, "");
        assert_eq!(&contents(&dir), finished());

        let shown: Value = serde_json::from_str(&result.unwrap()).unwrap();
        let history = History::read(&dir).unwrap();
        assert_eq!(shown["search_protocol"], false);
        assert_eq!(shown["run_id"], history.run);
        assert_eq!(shown["run"]["protocol"]["particles"], 250);
        assert_eq!(shown["generations"], 3);
        let archive = shown["archive"].as_array().unwrap();
        assert_eq!(archive.len(), history.archive.elites().count());
        assert!(!archive.is_empty());
        for (shown, (cell, elite)) in archive.iter().zip(history.archive.elites()) {
            assert_eq!(shown["cell"], cell.to_string());
            assert_eq!(shown["lowest"], elite.judged.lowest);
            let rules = gameofme_rules::parse(shown["rules"].as_str().unwrap()).unwrap();
            assert_eq!(rules.rules, elite.candidate.rules);
        }
        let last = &shown["last_generation"];
        assert_eq!(last["candidates"].as_array().unwrap().len(), POPULATION);
        let counts = &last["counts"];
        let total: u64 = [
            "filled",
            "improved",
            "not_better",
            "no_group_motion",
            "rejected",
            "panicked",
        ]
        .iter()
        .map(|kind| counts[kind].as_u64().unwrap())
        .sum();
        assert_eq!(total, POPULATION as u64);
    }

    #[test]
    fn show_works_before_the_first_generation() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        copy_of_finished(&dir, 0);
        let shown: Value = serde_json::from_str(&run(&dir, "show DIR").0.unwrap()).unwrap();
        assert_eq!(shown["last_generation"], Value::Null);
        assert_eq!(shown["sum_of_qualities"].to_string(), "0.0");
    }

    #[test]
    fn idle_time_is_what_the_simulations_leave_of_the_workers_time() {
        let zero = Instant::now();
        let at = |seconds: u64| zero + Duration::from_secs(seconds);
        let span = |run, seed, start, end| Span {
            run,
            seed,
            start: at(start),
            end: at(end),
        };
        let watch = Stopwatch::default();
        // Two workers for 10 s: 20 s in all, of which 11 s are used.
        *watch.spans.lock().unwrap() = vec![
            span(Run::Standard, 1, 0, 2),
            span(Run::Standard, 1, 0, 1),
            span(Run::Standard, 2, 2, 4),
            span(Run::Standard, 3, 2, 4),
            span(Run::Late, 1, 4, 8),
        ];
        let work = watch.work(10.0, 2, 1);
        assert_eq!((work.wall, work.busy), (10.0, 11.0));
        assert!((work.idle - 0.45).abs() < 1e-12);
        // The rest, 0.2, is the 2 s in which no stage ran.
        for (found, expected) in work.idle_by_stage.iter().zip([0.05, 0.0, 0.2, 0.0]) {
            assert!((found - expected).abs() < 1e-12, "{work:?}");
        }
    }

    #[test]
    fn mistakes_name_the_flag_or_the_command() {
        for (line, needle) in [
            ("", "no command given"),
            ("stop DIR", "unknown command 'stop'"),
            ("--jobs 2 resume DIR", "unknown command '--jobs'"),
            ("show", "show needs the directory"),
            ("show DIR DIR2", "unexpected argument 'DIR2'"),
            ("show DIR --jobs 2", "show does not take --jobs"),
            ("resume DIR", "resume needs --generations"),
            ("resume DIR --generations", "--generations needs a value"),
            ("resume DIR --generations 1e3", "--generations: '1e3'"),
            (
                "resume DIR --generations 2 --generations=3",
                "more than once",
            ),
            ("resume DIR --seed 2", "--seed cannot change"),
            ("resume DIR --population=2", "--population cannot change"),
            ("resume DIR --strategy random", "--strategy cannot change"),
            ("start DIR --sead 1", "unknown flag '--sead'"),
            ("step DIR", "step needs --proposals"),
            ("step DIR --proposals=", "--proposals is an empty name"),
            (
                "step DIR --generations 2",
                "step does not take --generations",
            ),
            ("resume DIR --proposals x", "--proposals"),
            ("confirm", "confirm needs the directory"),
            ("holdout DIR DIR2", "unexpected argument 'DIR2'"),
            ("holdout DIR --seed 1", "holdout does not take --seed"),
            ("holdout DIR", "holdout needs --run"),
            ("holdout DIR --below-bar=1 --run 1", "takes no value"),
            ("holdout DIR --below-bar --below-bar", "more than once"),
            ("confirm DIR --below-bar", "confirm does not take --below"),
            ("confirm DIR --run 1", "confirm does not take --run"),
            ("compare DIR", "at least two runs"),
            ("compare DIR DIR2 --jobs 0", "--jobs is 0"),
            (
                "start DIR --generations 1 --population 1",
                "start needs --seed",
            ),
            ("start DIR --seed -1", "'-1'"),
            ("resume DIR --generations 1 --max-hours nan", "'nan'"),
            ("resume DIR --generations 1 --max-hours -1", "'-1'"),
        ] {
            let line = if line.starts_with("start DIR --seed") {
                format!("{line} --generations 1 --population 1")
            } else {
                line.to_owned()
            };
            let message = error(&line);
            assert!(message.contains(needle), "{line:?} gave {message:?}");
        }
    }

    #[test]
    fn usage_lists_every_flag_and_limit() {
        for (flag, _) in FLAGS {
            assert!(USAGE.contains(flag), "{flag}");
        }
        assert!(USAGE.contains(BELOW_BAR));
        for command in COMMANDS {
            assert!(USAGE.contains(&format!("gameofme-evolve {command} DIR")));
        }
        assert!(USAGE.contains(&format!("at most {MAX_GENERATIONS}\n")));
        assert!(USAGE.contains(&format!("at most {MAX_POPULATION}\n")));
        assert!(USAGE.contains(&format!(
            "of at most {} bytes",
            proposal::MAX_PROPOSAL_BYTES
        )));
        assert!(USAGE.contains(&format!("{MAX_EXPECTATION} characters")));
        assert!(USAGE.contains(&format!("at most {COMPARED_GENERATIONS} generations")));
        let help = [OsString::from("start"), OsString::from("--help")];
        let finished = execute(&help, &mut Vec::new()).unwrap();
        assert_eq!((finished.stdout.as_str(), finished.code), (USAGE, 0));
    }
}
