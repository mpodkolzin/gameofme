//! The archive of the best rule set of each kind, and one generation of the search (design
//! sections 3 and 5.1).
//!
//! A generation is three calls:
//!
//! 1. [`propose`] makes the candidates from the archive.
//! 2. [`evaluate`] simulates them, in four stages so that bad ones leave early, and compares
//!    each with the archive as it stands before the generation.
//! 3. [`Archive::insert`] takes the results one by one, in the order `evaluate` returns them.
//!
//! The result depends on the run's seed, the strategy, the sizes and the [`Protocol`], and not
//! on the number of worker threads. No generator state is carried between generations: each
//! candidate has its own generator, derived from the run's seed, the generation and its index.

use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use gameofme_rules::{RuleFile, to_toml};
use gameofme_sim::{Rng, RuleSet};
use serde::{Deserialize, Serialize};

use super::genome::{founder, mutate, recombine};
use super::measure::{
    Cell, Gate, Judged, Run, SeedFigures, Window, check_runs, check_spread, judge, quality_bound,
    ungated_cell,
};
use crate::{RunError, RunSettings, Setting, run};

/// The share of founders in each generation after the first, under [`Strategy::Evolve`].
const FOUNDER_SHARE: f64 = 0.1;
/// The share of children made by recombination, when there is a second parent.
const RECOMBINED_SHARE: f64 = 0.2;

/// The stream tag of the candidates' generators ("evolve01" in ASCII).
const CANDIDATE_STREAM: u64 = 0x6576_6F6C_7665_3031;

/// Who writes the candidates of the generations after the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Strategy {
    /// The operators of [`genome`](super::genome), from parents in the archive.
    Evolve,
    /// Founders only, whatever is in the archive: the control.
    Random,
    /// Someone outside this program; [`propose`] refuses to stand in for them.
    External,
}

impl Strategy {
    /// Every strategy.
    pub const ALL: [Strategy; 3] = [Strategy::Evolve, Strategy::Random, Strategy::External];

    /// The name used in files and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Strategy::Evolve => "evolve",
            Strategy::Random => "random",
            Strategy::External => "external",
        }
    }
}

/// Which candidate of a run: its generation, from 1, and its place in it, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateId {
    /// The generation, from 1.
    pub generation: u32,
    /// The place within the generation, from 0.
    pub index: usize,
}

impl fmt::Display for CandidateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "candidate {} of generation {}",
            self.index, self.generation
        )
    }
}

/// How a candidate was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Operator {
    /// [`founder`]: at random, with no parent.
    Founder,
    /// [`mutate`], from one parent.
    Mutation,
    /// [`recombine`], from two parents.
    Recombination,
    /// Written by someone outside this program; see [`proposal`](super::proposal). What they
    /// made it from is not known, so no parents are recorded.
    External,
}

/// A rule set to be evaluated, and where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Its generation and index.
    pub id: CandidateId,
    /// How it was made.
    pub operator: Operator,
    /// The candidates it was made from, as many as `operator` takes and in the order it took
    /// them.
    pub parents: Vec<CandidateId>,
    /// The rule set.
    pub rules: RuleSet,
}

impl Candidate {
    /// The rule set as the text of a rule file, named after the candidate.
    pub fn rule_text(&self) -> String {
        rule_text(self.id.to_string(), &self.rules)
    }
}

/// A rule set as the text of a rule file with this name.
fn rule_text(name: String, rules: &RuleSet) -> String {
    to_toml(&RuleFile {
        name,
        description: String::new(),
        rules: rules.clone(),
    })
}

/// Why [`propose`] made no candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposeError {
    /// Generations are numbered from 1.
    GenerationZero,
    /// Under [`Strategy::External`] the candidates of this generation come from outside.
    External {
        /// The generation asked for.
        generation: u32,
    },
}

impl fmt::Display for ProposeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProposeError::GenerationZero => f.write_str("generations are numbered from 1"),
            ProposeError::External { generation } => write!(
                f,
                "the candidates of generation {generation} of an external run must be supplied"
            ),
        }
    }
}

impl std::error::Error for ProposeError {}

/// The `size` candidates of a generation, in index order. `seed` is the run's seed.
///
/// Generation 1 is all founders, and the same for every strategy and archive. After it,
/// [`Strategy::Random`] goes on with founders. Under [`Strategy::Evolve`] each candidate is a
/// founder with probability 0.1, and otherwise a child of an elite drawn uniformly from the
/// occupied cells. With probability 0.2 the child has a second parent, drawn uniformly from
/// the elites of the other cells with the same colour count; if there is none, or otherwise,
/// it is a mutant. With an empty archive every candidate is a founder.
///
/// A candidate does not depend on `size` or on the other candidates.
///
/// # Errors
///
/// [`ProposeError::External`] for a generation after the first of an external run, and
/// [`ProposeError::GenerationZero`].
pub fn propose(
    archive: &Archive,
    strategy: Strategy,
    seed: u64,
    generation: u32,
    size: usize,
) -> Result<Vec<Candidate>, ProposeError> {
    let founders_only = match (generation, strategy) {
        (0, _) => return Err(ProposeError::GenerationZero),
        (1, _) | (_, Strategy::Random) => true,
        (_, Strategy::Evolve) => false,
        (_, Strategy::External) => return Err(ProposeError::External { generation }),
    };
    let elites: Vec<&Elite> = if founders_only {
        Vec::new()
    } else {
        archive.elites().map(|(_, elite)| elite).collect()
    };
    Ok((0..size)
        .map(|index| {
            let id = CandidateId { generation, index };
            let mut rng = candidate_rng(seed, id);
            let (operator, parents, rules) = make(&elites, &mut rng);
            Candidate {
                id,
                operator,
                parents,
                rules,
            }
        })
        .collect())
}

/// One rule set from these possible parents, which are in different cells.
fn make(elites: &[&Elite], rng: &mut Rng) -> (Operator, Vec<CandidateId>, RuleSet) {
    if elites.is_empty() || happens(FOUNDER_SHARE, rng) {
        return (Operator::Founder, Vec::new(), founder(rng));
    }
    let at = draw_below(elites.len(), rng);
    let first = &elites[at].candidate;
    if happens(RECOMBINED_SHARE, rng) {
        let mates: Vec<&Candidate> = elites
            .iter()
            .enumerate()
            .filter(|&(other, _)| other != at)
            .map(|(_, elite)| &elite.candidate)
            .filter(|mate| mate.rules.colours() == first.rules.colours())
            .collect();
        if !mates.is_empty() {
            let second = mates[draw_below(mates.len(), rng)];
            if let Some(child) = recombine(&first.rules, &second.rules, rng) {
                return (Operator::Recombination, vec![first.id, second.id], child);
            }
        }
    }
    (
        Operator::Mutation,
        vec![first.id],
        mutate(&first.rules, rng),
    )
}

/// The generator of one candidate. Each number is folded in with a full round of mixing, so
/// ids that differ in one bit give unrelated states, and no two numbers can trade places.
fn candidate_rng(seed: u64, id: CandidateId) -> Rng {
    let mix = |z: u64| Rng::new(z).next_u64();
    let state = mix(seed ^ CANDIDATE_STREAM);
    let state = mix(state ^ u64::from(id.generation));
    Rng::new(mix(state ^ id.index as u64))
}

/// True with this probability; one draw.
fn happens(probability: f64, rng: &mut Rng) -> bool {
    f64::from(rng.next_f32()) < probability
}

/// An index below `count`, which is at most the number of cells; one draw.
fn draw_below(count: usize, rng: &mut Rng) -> usize {
    rng.next_below(count as u32) as usize
}

/// The length of a run in steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Length {
    /// Steps taken; see [`RunSettings::steps`].
    pub steps: u64,
    /// Steps before the first sample; see [`RunSettings::burn_in`].
    pub burn_in: u64,
}

/// How candidates are simulated. Figures are comparable only under one protocol, so one
/// archive should see one protocol. What is not here has the runner's default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protocol {
    /// World width and height.
    pub world: (f32, f32),
    /// Particles per simulation.
    pub particles: usize,
    /// The length of [`Run::Standard`].
    pub standard: Length,
    /// The length of [`Run::Late`].
    pub late: Length,
    /// The seeds, at least one and no repeats. The first is the one that screens candidates.
    pub seeds: Vec<u64>,
}

impl Protocol {
    /// The design's settings with these seeds: 1,000 particles in 1600x900, a standard run of
    /// 2,000 steps with burn-in 1,000 and a late run of 8,000 with burn-in 7,000.
    pub fn full_size(seeds: Vec<u64>) -> Protocol {
        Protocol {
            world: (1600.0, 900.0),
            particles: 1000,
            standard: Length {
                steps: 2000,
                burn_in: 1000,
            },
            late: Length {
                steps: 8000,
                burn_in: 7000,
            },
            seeds,
        }
    }

    /// The settings of the search: [`full_size`](Self::full_size) on seeds 1 to 3.
    pub fn selection() -> Protocol {
        Protocol::full_size(vec![1, 2, 3])
    }

    /// Checks everything about the runs that does not depend on the rule set.
    ///
    /// # Errors
    ///
    /// The runner's reason to refuse a setting.
    pub fn validate(&self) -> Result<(), RunError> {
        // The one setting that comes from a rule set, the cluster definition, is valid for any.
        let rules = founder(&mut Rng::new(0));
        for run in [Run::Standard, Run::Late] {
            self.settings(&rules, run, self.seeds.clone(), 1)
                .validate()?;
        }
        Ok(())
    }

    /// The runner's settings for one of the two runs of `rules`.
    fn settings(&self, rules: &RuleSet, run: Run, seeds: Vec<u64>, jobs: usize) -> RunSettings {
        let length = match run {
            Run::Standard => self.standard,
            Run::Late => self.late,
        };
        RunSettings {
            world: self.world,
            particles: self.particles,
            steps: length.steps,
            burn_in: length.burn_in,
            seeds,
            jobs,
            group_metrics: true,
            ..RunSettings::defaults_for(rules)
        }
    }
}

/// The stages of an evaluation, in order. Each adds simulations to those before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Stage {
    /// The standard run of the first seed.
    FirstStandard,
    /// The standard runs of the other seeds.
    AllStandard,
    /// The late run of the first seed.
    FirstLate,
    /// The late runs of the other seeds.
    AllLate,
}

/// What an evaluation found.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Verdict {
    /// The candidate went through every stage and passed every gate. It may still be no
    /// better than the elite of its cell, or have a quality of 0.
    Judged(Judged),
    /// A gate failed.
    Rejected {
        /// The stage after which it was seen.
        stage: Stage,
        /// The first gate that failed on the figures there were.
        gate: Gate,
    },
    /// The candidate has a run with no group motion, so its quality is 0 and it cannot enter
    /// the archive. The remaining stages were left out. Whether it would have passed their
    /// gates is not known.
    NoGroupMotion {
        /// The stage after which it was seen.
        stage: Stage,
    },
    /// The candidate could no longer beat the elite of its cell, so the remaining stages were
    /// left out. Whether it would have passed their gates is not known.
    Outclassed {
        /// The stage after which it was seen.
        stage: Stage,
        /// The candidate's cell.
        cell: Cell,
        /// The highest quality it could still have reached.
        bound: f64,
        /// The elite's quality, at least `bound`.
        elite: f64,
    },
    /// The simulation of one run panicked, which is a bug in this program. The candidate is out,
    /// so that the search can go on: the same candidate would panic again after every resume.
    /// The panic's message is not kept here; see [`Panic`].
    Panicked {
        /// The stage in which it happened.
        stage: Stage,
        /// Which of the two runs.
        run: Run,
        /// The seed of the run, the first in this stage that panicked.
        seed: u64,
    },
}

/// A candidate with everything its evaluation found.
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluated {
    /// The candidate.
    pub candidate: Candidate,
    /// The figures of the runs that were made, in the order of [`Protocol::seeds`]. A seed
    /// with no run is absent, and one with no late run has `None` there. After a panic these
    /// are the runs before the one that panicked, in the order of the stages and the seeds.
    pub figures: Vec<SeedFigures>,
    /// The result, or why the evaluation stopped.
    pub verdict: Verdict,
}

/// Why [`evaluate`] has no result.
#[derive(Debug, Clone, PartialEq)]
pub enum EvaluateError {
    /// The protocol or the number of jobs is outside what the runner accepts. Nothing was
    /// simulated.
    Settings(RunError),
    /// The runner refused one run.
    Run {
        /// Which run.
        at: FailedRun,
        /// The runner's reason.
        source: RunError,
    },
    /// The code of one run panicked: a bug. Only [`measure_ungated`] stops for one;
    /// [`evaluate`] gives the candidate [`Verdict::Panicked`].
    Panicked(Panic),
    /// Every candidate given to [`evaluate`] panicked, so the fault is not in a candidate.
    AllPanicked {
        /// The number of candidates.
        candidates: usize,
        /// The first panic.
        first: Panic,
    },
}

/// A run that panicked.
#[derive(Debug, Clone, PartialEq)]
pub struct Panic {
    /// Which run.
    pub at: FailedRun,
    /// The panic's message.
    pub message: String,
}

impl fmt::Display for Panic {
    /// One line, unless the message has more, without the rule set.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} panicked: {}", self.at, self.message)
    }
}

/// The run an [`EvaluateError`] or a [`Panic`] is about, with what is needed to repeat it.
#[derive(Debug, Clone, PartialEq)]
pub struct FailedRun {
    /// Whose run it was.
    pub subject: Subject,
    /// Which of the two runs.
    pub run: Run,
    /// The seed of the run.
    pub seed: u64,
    /// The rule set, as the text of a rule file.
    pub rules: String,
}

/// What was being simulated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// A candidate given to [`evaluate`].
    Candidate(CandidateId),
    /// The rule set at this place, from 0, of the list given to [`measure_ungated`].
    RuleSet(usize),
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Subject::Candidate(id) => id.fmt(f),
            Subject::RuleSet(index) => write!(f, "rule set {index}"),
        }
    }
}

impl fmt::Display for FailedRun {
    /// One line, without the rule set.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let run = match self.run {
            Run::Standard => "standard",
            Run::Late => "late",
        };
        write!(f, "{}, {run} run of seed {}", self.subject, self.seed)
    }
}

impl fmt::Display for EvaluateError {
    /// The reason on one line. After a failed run the rule set follows, as a rule file.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EvaluateError::Settings(source) => source.fmt(f),
            EvaluateError::Run { at, source } => write!(f, "{at}: {source}\n{}", at.rules),
            EvaluateError::Panicked(panic) => write!(f, "{panic}\n{}", panic.at.rules),
            EvaluateError::AllPanicked { candidates, first } => write!(
                f,
                "every candidate panicked, {candidates} in all, so the generation is not stored; \
                 {first}\n{}",
                first.at.rules
            ),
        }
    }
}

impl std::error::Error for EvaluateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EvaluateError::Settings(source) | EvaluateError::Run { source, .. } => Some(source),
            EvaluateError::Panicked(_) | EvaluateError::AllPanicked { .. } => None,
        }
    }
}

/// Simulates the candidates on up to `jobs` threads, the calling one included, and judges
/// them. The results are in the order of `candidates` and do not depend on `jobs`.
///
/// After each [`Stage`] a candidate stops if it failed a gate that more figures cannot mend, if
/// a run had no group motion, or, once its cell is known, if it can no longer beat the elite
/// `archive` has in that cell; a tie does not beat it. So a candidate stops early only if
/// [`judge`] on the figures of all its runs would have rejected it, given it a quality of 0 or
/// found it no better than that elite. The gate named can be another one than `judge` would
/// name, because `judge` sees more figures.
///
/// A candidate also stops when one of its runs panics, with [`Verdict::Panicked`]. The others go
/// on. [`evaluate_watched`] returns the messages.
///
/// # Errors
///
/// [`EvaluateError::Settings`] before anything is simulated, unless there are no candidates.
/// Otherwise the error of the first run that the runner refused, in the order of the candidates
/// and then the seeds, within the first stage with a refusal; no further runs are started after
/// one. [`EvaluateError::AllPanicked`] when no candidate is left without a panic.
pub fn evaluate(
    candidates: Vec<Candidate>,
    archive: &Archive,
    protocol: &Protocol,
    jobs: usize,
) -> Result<Vec<Evaluated>, EvaluateError> {
    let watch: &Watch = &|_, _, simulate| simulate();
    evaluate_watched(candidates, archive, protocol, jobs, watch).map(|(evaluated, _)| evaluated)
}

/// What [`evaluate_watched`] and [`measure_ungated_watched`] call for each simulation, on the
/// thread that makes it: with the run, the seed, and the simulation, which it must call. It sees
/// no figures and cannot change any. A panic in it counts as one of the simulation, and so does
/// not calling the simulation.
pub type Watch<'a> = dyn Fn(Run, u64, &mut dyn FnMut()) + Sync + 'a;

/// [`evaluate`] with a look at each simulation as it is made, for measuring how long they take.
/// Returns also every panic, in the order of the stages, the candidates and the seeds.
///
/// # Errors
///
/// As for [`evaluate`].
pub fn evaluate_watched(
    candidates: Vec<Candidate>,
    archive: &Archive,
    protocol: &Protocol,
    jobs: usize,
    watch: &Watch,
) -> Result<(Vec<Evaluated>, Vec<Panic>), EvaluateError> {
    let (evaluated, panics) =
        evaluate_with(candidates, archive, protocol, jobs, |rules, run, seed| {
            simulate_watched(rules, protocol, run, seed, watch)
        })?;
    match panics.first() {
        Some(first) if all_panicked(evaluated.iter().map(|one| &one.verdict)) => {
            Err(EvaluateError::AllPanicked {
                candidates: evaluated.len(),
                first: first.clone(),
            })
        }
        _ => Ok((evaluated, panics)),
    }
}

/// Whether these are the verdicts of a generation that is not to be stored: there is at least one,
/// and each is a panic.
pub fn all_panicked<'a>(verdicts: impl IntoIterator<Item = &'a Verdict>) -> bool {
    let mut verdicts = verdicts.into_iter().peekable();
    verdicts.peek().is_some() && verdicts.all(|verdict| matches!(verdict, Verdict::Panicked { .. }))
}

fn simulate_watched(
    rules: &RuleSet,
    protocol: &Protocol,
    run: Run,
    seed: u64,
    watch: &Watch,
) -> Result<Window, RunError> {
    let mut result = None;
    watch(run, seed, &mut || {
        result = Some(simulate(rules, protocol, run, seed));
    });
    result.expect("the watcher makes the simulation")
}

/// The verdict [`evaluate`] reaches when the simulations of `candidate` give `figures`, without
/// making any. `None` when these are not the figures `evaluate` leaves behind: a run it would
/// have made is missing, or there is one it would have left out.
///
/// `panicked` is the run and the seed that a recorded [`Verdict::Panicked`] names. That it did
/// panic is taken as recorded, like the figures; that the evaluation would have got there is
/// checked.
pub fn rejudge(
    candidate: &Candidate,
    figures: &[SeedFigures],
    panicked: Option<(Run, u64)>,
    archive: &Archive,
    protocol: &Protocol,
) -> Option<Verdict> {
    let recorded = |run, seed| {
        let of_seed = figures.iter().find(|figures| figures.seed == seed)?;
        match run {
            Run::Standard => Some(of_seed.standard),
            Run::Late => of_seed.late,
        }
    };
    let place = |seed| protocol.seeds.iter().position(|&known| known == seed);
    let made = evaluate_with(
        vec![candidate.clone()],
        archive,
        protocol,
        1,
        |_, run, seed| {
            if let Some(window) = recorded(run, seed) {
                return Ok(window);
            }
            // The later seeds of the stage did run, but nothing is recorded of them. This way
            // of panicking prints nothing.
            let is_after = |first| place(first).is_some_and(|first| place(seed) >= Some(first));
            if panicked.is_some_and(|(at, first)| at == run && is_after(first)) {
                resume_unwind(Box::new("recorded"));
            }
            Err(RunError::InvalidSetting {
                setting: Setting::Seeds,
                message: "this run is not recorded".to_owned(),
            })
        },
    );
    let one = made.ok()?.0.pop()?;
    // Not the figures themselves, which may be NaN.
    let runs = |figures: &[SeedFigures]| -> Vec<(u64, bool)> {
        figures.iter().map(|f| (f.seed, f.late.is_some())).collect()
    };
    (runs(&one.figures) == runs(figures)).then_some(one.verdict)
}

/// One run of one seed.
fn simulate(
    rules: &RuleSet,
    protocol: &Protocol,
    which: Run,
    seed: u64,
) -> Result<Window, RunError> {
    let report = run(rules, &protocol.settings(rules, which, vec![seed], 1))?;
    // A run without them would be a bug, and the caller turns the panic into an error.
    Ok(Window::of(&report.runs[0]).expect("the settings ask for the group metrics"))
}

/// Runs every rule set on every seed, both runs, whatever the figures are: no gate is applied
/// and nothing stops early, so **the result says nothing about whether a rule set is
/// acceptable**. It is for the library entries that set the bar; candidates go through
/// [`evaluate`]. Read the figures with
/// [`ungated_quality`](super::measure::ungated_quality) and [`ungated_cell`], or give them to
/// [`judge`] for the verdict.
///
/// The figures are in the order of `rules`, and those of a rule set in the order of
/// [`Protocol::seeds`], each with its late run. They do not depend on `jobs`.
///
/// # Errors
///
/// [`EvaluateError::Settings`] before anything is simulated, unless there are no rule sets.
/// Otherwise the error of the first run that the runner refused or that panicked, in the order of
/// the rule sets and then the seeds, with the standard runs before the late ones. No further runs
/// are started after a failure.
pub fn measure_ungated(
    rules: &[RuleSet],
    protocol: &Protocol,
    jobs: usize,
) -> Result<Vec<Vec<SeedFigures>>, EvaluateError> {
    measure_ungated_watched(rules, protocol, jobs, &|_, _, simulate| simulate())
}

/// [`measure_ungated`] with a look at each simulation as it is made.
///
/// # Errors
///
/// As for [`measure_ungated`].
pub fn measure_ungated_watched(
    rules: &[RuleSet],
    protocol: &Protocol,
    jobs: usize,
    watch: &Watch,
) -> Result<Vec<Vec<SeedFigures>>, EvaluateError> {
    measure_ungated_with(rules, protocol, jobs, |rules, run, seed| {
        simulate_watched(rules, protocol, run, seed, watch)
    })
}

/// [`measure_ungated`] with the simulation as an argument.
fn measure_ungated_with(
    rules: &[RuleSet],
    protocol: &Protocol,
    jobs: usize,
    simulate: impl Fn(&RuleSet, Run, u64) -> Result<Window, RunError> + Sync,
) -> Result<Vec<Vec<SeedFigures>>, EvaluateError> {
    if let Some(first) = rules.first() {
        validate(first, protocol, jobs)?;
    }
    let mut figures = vec![Vec::new(); rules.len()];
    let tasks: Vec<Task> = rules
        .iter()
        .enumerate()
        .flat_map(|(at, rules)| {
            protocol.seeds.iter().map(move |&seed| Task {
                at,
                subject: Subject::RuleSet(at),
                rules,
                seed,
            })
        })
        .collect();
    for run in [Run::Standard, Run::Late] {
        let windows = in_parallel(&tasks, jobs, |task| make_run(task, run, &simulate))?;
        for (task, window) in tasks.iter().zip(windows) {
            add_window(&mut figures[task.at], run, task.seed, window);
        }
    }
    Ok(figures)
}

/// Checks everything about the runs that does not depend on the rule set, before the first.
fn validate(rules: &RuleSet, protocol: &Protocol, jobs: usize) -> Result<(), EvaluateError> {
    for run in [Run::Standard, Run::Late] {
        protocol
            .settings(rules, run, protocol.seeds.clone(), jobs)
            .validate()
            .map_err(EvaluateError::Settings)?;
    }
    Ok(())
}

/// One seed of one rule set to be run.
struct Task<'a> {
    /// The place of the rule set's figures.
    at: usize,
    subject: Subject,
    rules: &'a RuleSet,
    seed: u64,
}

/// Makes one run. A panic becomes [`EvaluateError::Panicked`].
fn make_run(
    task: &Task,
    run: Run,
    simulate: &impl Fn(&RuleSet, Run, u64) -> Result<Window, RunError>,
) -> Result<Window, EvaluateError> {
    let failed = || FailedRun {
        subject: task.subject,
        run,
        seed: task.seed,
        rules: rule_text(task.subject.to_string(), task.rules),
    };
    catch_unwind(AssertUnwindSafe(|| simulate(task.rules, run, task.seed)))
        .map_err(|payload| {
            EvaluateError::Panicked(Panic {
                at: failed(),
                message: panic_message(payload.as_ref()),
            })
        })?
        .map_err(|source| EvaluateError::Run {
            at: failed(),
            source,
        })
}

/// Adds what a run found to the figures of its rule set: a standard run as a new entry, a late run
/// to the entry of its seed.
fn add_window(figures: &mut Vec<SeedFigures>, run: Run, seed: u64, window: Window) {
    match run {
        Run::Standard => figures.push(SeedFigures {
            seed,
            standard: window,
            late: None,
        }),
        Run::Late => {
            let of_seed = figures.iter_mut().find(|f| f.seed == seed);
            of_seed.expect("the standard run came first").late = Some(window);
        }
    }
}

/// [`evaluate_watched`] with the simulation as an argument, and without its look at whether every
/// candidate panicked.
fn evaluate_with(
    candidates: Vec<Candidate>,
    archive: &Archive,
    protocol: &Protocol,
    jobs: usize,
    simulate: impl Fn(&RuleSet, Run, u64) -> Result<Window, RunError> + Sync,
) -> Result<(Vec<Evaluated>, Vec<Panic>), EvaluateError> {
    if let Some(candidate) = candidates.first() {
        validate(&candidate.rules, protocol, jobs)?;
    }
    let (first, others) = protocol.seeds.split_at(protocol.seeds.len().min(1));
    let stages = [
        (Stage::FirstStandard, Run::Standard, first),
        (Stage::AllStandard, Run::Standard, others),
        (Stage::FirstLate, Run::Late, first),
        (Stage::AllLate, Run::Late, others),
    ];

    let mut figures: Vec<Vec<SeedFigures>> = vec![Vec::new(); candidates.len()];
    let mut verdicts: Vec<Option<Verdict>> = vec![None; candidates.len()];
    let mut panics = Vec::new();
    for (stage, run, seeds) in stages {
        let open: Vec<usize> = (0..candidates.len())
            .filter(|&at| verdicts[at].is_none())
            .collect();
        let tasks: Vec<Task> = open
            .iter()
            .flat_map(|&at| {
                let candidate = &candidates[at];
                seeds.iter().map(move |&seed| Task {
                    at,
                    subject: Subject::Candidate(candidate.id),
                    rules: &candidate.rules,
                    seed,
                })
            })
            .collect();
        // A panic is a result here: every other run of the stage is made, so the outcome does not
        // depend on which came first.
        let results = in_parallel(&tasks, jobs, |task| match make_run(task, run, &simulate) {
            Err(EvaluateError::Panicked(panic)) => Ok(Err(panic)),
            other => other.map(Ok),
        })?;
        for (&Task { at, seed, .. }, result) in tasks.iter().zip(results) {
            match result {
                Ok(window) if verdicts[at].is_none() => {
                    add_window(&mut figures[at], run, seed, window);
                }
                // After a panic in an earlier seed.
                Ok(_) => {}
                Err(panic) => {
                    panics.push(panic);
                    verdicts[at].get_or_insert(Verdict::Panicked { stage, run, seed });
                }
            }
        }
        for at in open {
            if verdicts[at].is_some() {
                continue;
            }
            let max_speed = candidates[at].rules.params().max_speed;
            verdicts[at] = settle(stage, &figures[at], max_speed, archive)
                .unwrap_or_else(|gate| Some(Verdict::Rejected { stage, gate }));
        }
    }

    let evaluated = candidates
        .into_iter()
        .zip(figures)
        .zip(verdicts)
        .map(|((candidate, figures), verdict)| Evaluated {
            candidate,
            figures,
            verdict: verdict.expect("the last stage always gives a verdict"),
        })
        .collect();
    Ok((evaluated, panics))
}

/// What the figures after `stage` say: a verdict, `None` to go on, or the gate that failed.
/// Before the last stage it asks only what later figures cannot change.
fn settle(
    stage: Stage,
    figures: &[SeedFigures],
    max_speed: f32,
    archive: &Archive,
) -> Result<Option<Verdict>, Gate> {
    if stage == Stage::AllLate {
        return judge(figures, max_speed).map(|judged| Some(Verdict::Judged(judged)));
    }
    check_runs(figures, max_speed)?;
    // More figures can only lower the bound, and 0 enters no cell.
    let bound = quality_bound(figures)?;
    let motionless = (bound <= 0.0).then_some(Verdict::NoGroupMotion { stage });
    if stage == Stage::FirstStandard {
        // The spread and the cell need the standard runs of all seeds.
        return Ok(motionless);
    }
    check_spread(figures, Run::Standard)?;
    let cell = ungated_cell(figures)?;
    let outclassed = archive
        .elite(cell)
        .map(|elite| elite.judged.lowest)
        .filter(|&elite| bound <= elite)
        .map(|elite| Verdict::Outclassed {
            stage,
            cell,
            bound,
            elite,
        });
    Ok(motionless.or(outclassed))
}

/// Applies `work` to every task on up to `jobs` threads, the calling one included. The results
/// are in the order of `tasks`.
///
/// The error is that of the first task, in that order, that fails. No task is started after a
/// failure was seen, which cannot hide an earlier one: tasks are taken in order, and a task
/// that was taken is finished. `work` must not panic.
fn in_parallel<T: Sync, R: Send, E: Send>(
    tasks: &[T],
    jobs: usize,
    work: impl Fn(&T) -> Result<R, E> + Sync,
) -> Result<Vec<R>, E> {
    let slots: Vec<Mutex<Option<Result<R, E>>>> = tasks.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let worker = || {
        while !failed.load(Ordering::Relaxed) {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(task) = tasks.get(index) else {
                break;
            };
            let result = work(task);
            if result.is_err() {
                failed.store(true, Ordering::Relaxed);
            }
            *slots[index].lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        }
    };
    thread::scope(|scope| {
        for _ in 1..jobs.min(tasks.len()) {
            // As in `run`: the threads that did start take the tasks of one that did not.
            if thread::Builder::new().spawn_scoped(scope, worker).is_err() {
                break;
            }
        }
        worker();
    });
    // A slot is empty only after a failure, and then the failure comes before it.
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .unwrap_or_else(PoisonError::into_inner)
                .expect("tasks are taken in order until one fails")
        })
        .collect()
}

/// The text of a panic, which is a string unless the code panicked with another value.
fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "no message".to_owned()
    }
}

/// A candidate that is, or was, the best of its cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Elite {
    /// The candidate.
    pub candidate: Candidate,
    /// The figures of all its seeds, both runs.
    pub figures: Vec<SeedFigures>,
    /// Its cell and quality.
    pub judged: Judged,
}

/// What [`Archive::insert`] did with a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    /// It is the first elite of its cell.
    Filled {
        /// The cell.
        cell: Cell,
    },
    /// It replaced the elite of its cell.
    Improved {
        /// The cell.
        cell: Cell,
        /// The quality of the elite it replaced.
        from: f64,
    },
    /// It is not better than the elite of its cell. A tie keeps the elite.
    NotBetter {
        /// The cell.
        cell: Cell,
    },
    /// Its quality is 0: in at least one run nothing moved as a group. It enters no cell, not
    /// even an empty one.
    NoGroupMotion,
    /// It failed this gate.
    Rejected {
        /// The gate.
        gate: Gate,
    },
    /// One of its simulations panicked; see [`Verdict::Panicked`].
    Panicked,
}

/// The best candidate found in each cell, with the ones it replaced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Archive {
    /// For each occupied cell its elites, oldest first. Each is strictly better than the one
    /// before it, and there is at least one.
    cells: BTreeMap<Cell, Vec<Elite>>,
}

impl Archive {
    /// An archive with no elites.
    pub fn new() -> Archive {
        Archive::default()
    }

    /// Offers a candidate to its cell. It enters if its lowest-seed quality is above 0 and,
    /// when the cell is occupied, above the elite's.
    ///
    /// The results of one generation must be offered in index order: of two equally good ones
    /// the first stays.
    pub fn insert(&mut self, evaluated: &Evaluated) -> Outcome {
        let judged = match evaluated.verdict {
            Verdict::Judged(judged) if judged.lowest > 0.0 => judged,
            Verdict::Judged(_) | Verdict::NoGroupMotion { .. } => return Outcome::NoGroupMotion,
            Verdict::Rejected { gate, .. } => return Outcome::Rejected { gate },
            // Elites only improve, so a later insert into the cell does not change this.
            Verdict::Outclassed { cell, .. } => return Outcome::NotBetter { cell },
            Verdict::Panicked { .. } => return Outcome::Panicked,
        };
        let cell = judged.cell;
        let elites = self.cells.entry(cell).or_default();
        let outcome = match elites.last() {
            None => Outcome::Filled { cell },
            Some(elite) if judged.lowest > elite.judged.lowest => Outcome::Improved {
                cell,
                from: elite.judged.lowest,
            },
            Some(_) => return Outcome::NotBetter { cell },
        };
        elites.push(Elite {
            candidate: evaluated.candidate.clone(),
            figures: evaluated.figures.clone(),
            judged,
        });
        outcome
    }

    /// The elite of a cell; `None` when it is empty.
    pub fn elite(&self, cell: Cell) -> Option<&Elite> {
        self.cells.get(&cell)?.last()
    }

    /// The elite of every occupied cell, in the order of the cells.
    pub fn elites(&self) -> impl Iterator<Item = (Cell, &Elite)> {
        self.cells
            .iter()
            .filter_map(|(&cell, elites)| Some((cell, elites.last()?)))
    }

    /// Every candidate that has been the elite of a cell, best first: the present elite, then
    /// the one it replaced, and so on.
    pub fn history(&self, cell: Cell) -> impl Iterator<Item = &Elite> {
        self.cells.get(&cell).into_iter().flatten().rev()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evolution::measure::Drift;
    use gameofme_sim::Params;

    const GOOD: Window = Window {
        mean_speed: 20.0,
        at_speed_cap: 0.0,
        clustered_fraction: 0.4,
        cluster_count: 20.0,
        largest_cluster_fraction: 0.1,
        group_motion: 0.3,
    };
    /// The cell of [`GOOD`].
    const S1C1: Cell = Cell {
        speed: 1,
        clustered: 1,
    };
    const STRATEGIES: [Strategy; 3] = [Strategy::Evolve, Strategy::Random, Strategy::External];

    /// [`super::evaluate_with`] without the panics.
    fn evaluate_with(
        candidates: Vec<Candidate>,
        archive: &Archive,
        protocol: &Protocol,
        jobs: usize,
        simulate: impl Fn(&RuleSet, Run, u64) -> Result<Window, RunError> + Sync,
    ) -> Result<Vec<Evaluated>, EvaluateError> {
        super::evaluate_with(candidates, archive, protocol, jobs, simulate).map(|made| made.0)
    }

    fn id(generation: u32, index: usize) -> CandidateId {
        CandidateId { generation, index }
    }

    /// A rule set that carries a number below 40,000, which [`number`] reads back: a stand-in
    /// for its behaviour in tests with made-up figures.
    fn numbered(number: usize, colours: usize) -> RuleSet {
        let mut matrix = vec![0.0; colours * colours];
        matrix[0] = (number % 200) as f32 / 100.0 - 1.0;
        matrix[1] = (number / 200) as f32 / 100.0 - 1.0;
        RuleSet::new(colours, matrix, Params::default()).unwrap()
    }

    fn number(rules: &RuleSet) -> usize {
        let digit = |weight: f32| ((weight + 1.0) * 100.0).round() as usize;
        digit(rules.matrix()[0]) + 200 * digit(rules.matrix()[1])
    }

    fn candidate(generation: u32, index: usize, rules: RuleSet) -> Candidate {
        Candidate {
            id: id(generation, index),
            operator: Operator::Founder,
            parents: Vec::new(),
            rules,
        }
    }

    /// `count` candidates of generation 2, numbered by their index.
    fn candidates(count: usize) -> Vec<Candidate> {
        (0..count)
            .map(|index| candidate(2, index, numbered(index, 3)))
            .collect()
    }

    /// The rule file of one of [`candidates`] in an error.
    fn rule_text(index: usize) -> String {
        to_toml(&RuleFile {
            name: format!("candidate {index} of generation 2"),
            description: String::new(),
            rules: numbered(index, 3),
        })
    }

    fn judged(candidate: Candidate, cell: Cell, lowest: f64) -> Evaluated {
        Evaluated {
            candidate,
            figures: Vec::new(),
            verdict: Verdict::Judged(Judged {
                cell,
                lowest,
                mean: lowest,
            }),
        }
    }

    /// An archive with one elite of this quality, in [`S1C1`].
    fn archive_with(lowest: f64) -> Archive {
        let mut archive = Archive::new();
        archive.insert(&judged(candidate(1, 0, numbered(0, 3)), S1C1, lowest));
        archive
    }

    /// An archive with an elite from generation 1 in each of the first cells, one for each of
    /// these colour counts; the index is the place in the list.
    fn archive_of(colours: &[usize]) -> Archive {
        let mut archive = Archive::new();
        for (index, &colours) in colours.iter().enumerate() {
            let cell = Cell {
                speed: (index / 4) as u8,
                clustered: (index % 4) as u8,
            };
            archive.insert(&judged(
                candidate(1, index, numbered(index, colours)),
                cell,
                0.1,
            ));
        }
        archive
    }

    /// 150 particles at the standard density for a few steps, on three seeds.
    fn tiny() -> Protocol {
        Protocol {
            world: (620.0, 348.0),
            particles: 150,
            standard: Length {
                steps: 200,
                burn_in: 100,
            },
            late: Length {
                steps: 300,
                burn_in: 200,
            },
            seeds: vec![1, 2, 3],
        }
    }

    /// Large and long enough for some founders to pass every gate: with run seed 1, those at
    /// index 5 and 6 of generation 1 do.
    fn small() -> Protocol {
        Protocol {
            world: (800.0, 450.0),
            particles: 250,
            standard: Length {
                steps: 400,
                burn_in: 200,
            },
            late: Length {
                steps: 600,
                burn_in: 400,
            },
            seeds: vec![1, 2, 3],
        }
    }

    // --- propose ---

    #[test]
    fn generation_1_is_the_same_founders_for_every_strategy_and_archive() {
        let expected = propose(&Archive::new(), Strategy::Evolve, 5, 1, 24).unwrap();
        assert_eq!(expected.len(), 24);
        for (index, candidate) in expected.iter().enumerate() {
            assert_eq!(candidate.id, id(1, index));
            assert_eq!(candidate.operator, Operator::Founder);
            assert_eq!(candidate.parents, []);
        }
        for strategy in STRATEGIES {
            for archive in [Archive::new(), archive_of(&[3, 3, 4])] {
                assert_eq!(propose(&archive, strategy, 5, 1, 24).unwrap(), expected);
            }
        }
    }

    #[test]
    fn a_proposal_depends_on_the_seed_the_generation_and_the_index_only() {
        let archive = archive_of(&[3, 3, 4, 5]);
        let rules = |seed, generation, size| -> Vec<RuleSet> {
            propose(&archive, Strategy::Evolve, seed, generation, size)
                .unwrap()
                .into_iter()
                .map(|candidate| candidate.rules)
                .collect()
        };
        let base = rules(7, 2, 48);
        assert_eq!(rules(7, 2, 48), base);
        assert_eq!(rules(7, 2, 10), base[..10]);
        for other in [rules(8, 2, 48), rules(7, 3, 48)] {
            let equal = other.iter().zip(&base).filter(|(a, b)| a == b).count();
            assert_eq!(equal, 0);
        }
        for (index, rules) in base.iter().enumerate() {
            assert!(!base[..index].contains(rules), "{index}");
        }
    }

    #[test]
    fn neighbouring_candidates_have_unrelated_generators() {
        let first = |seed, generation, index| candidate_rng(seed, id(generation, index)).next_u64();
        let mut seen = std::collections::BTreeSet::new();
        let (mut flipped, mut pairs) = (0, 0);
        for seed in 0..16 {
            for generation in 0..16 {
                for index in 0..16 {
                    let value = first(seed, generation, index);
                    assert!(seen.insert(value), "{seed} {generation} {index}");
                    for other in [
                        first(seed + 1, generation, index),
                        first(seed, generation + 1, index),
                        first(seed, generation, index + 1),
                    ] {
                        let bits = (value ^ other).count_ones();
                        assert!((8..=56).contains(&bits), "{bits} bits differ");
                        flipped += bits;
                        pairs += 1;
                    }
                }
            }
        }
        let mean = f64::from(flipped) / f64::from(pairs);
        assert!((mean - 32.0).abs() < 0.3, "{mean} of 64 bits differ");
    }

    #[test]
    fn evolve_uses_the_stated_shares_and_takes_parents_uniformly() {
        const SIZE: usize = 20_000;
        // Elites 0 to 2 can mate with each other, and 3 and 4 with nobody.
        let colours = [3, 3, 3, 4, 5];
        let mut archive = archive_of(&colours);
        // Elite 0 replaces another one, which must not be a parent any more.
        let cell = Cell {
            speed: 0,
            clustered: 0,
        };
        let newer = judged(candidate(2, 77, numbered(9, 3)), cell, 0.2);
        archive.insert(&newer);
        let ids = [id(2, 77), id(1, 1), id(1, 2), id(1, 3), id(1, 4)];

        let (mut founders, mut recombined) = (0, 0);
        let (mut firsts, mut seconds) = ([0; 5], [0; 5]);
        for made in propose(&archive, Strategy::Evolve, 3, 9, SIZE).unwrap() {
            let at: Vec<usize> = made
                .parents
                .iter()
                .map(|parent| ids.iter().position(|id| id == parent).unwrap())
                .collect();
            match (made.operator, at[..].split_first()) {
                (Operator::Founder, None) => founders += 1,
                (Operator::Mutation, Some((&first, []))) => firsts[first] += 1,
                (Operator::Recombination, Some((&first, &[second]))) => {
                    assert_ne!(first, second);
                    recombined += 1;
                    firsts[first] += 1;
                    seconds[second] += 1;
                }
                other => panic!("{other:?}"),
            }
            for parent in at {
                assert_eq!(made.rules.colours(), colours[parent]);
            }
        }
        let near = |count: i32, share: f64| {
            let actual = f64::from(count) / SIZE as f64;
            assert!((actual - share).abs() < 0.01, "{actual} against {share}");
        };
        near(founders, 0.1);
        for count in firsts {
            near(count, 0.9 / 5.0);
        }
        // A fifth of the children whose first parent has a mate.
        near(recombined, 0.9 * 0.2 * 3.0 / 5.0);
        for count in &seconds[..3] {
            near(*count, 0.9 * 0.2 / 5.0);
        }
        assert_eq!(seconds[3..], [0, 0]);
    }

    #[test]
    fn an_empty_archive_gives_founders() {
        let made = propose(&Archive::new(), Strategy::Evolve, 1, 2, 100).unwrap();
        assert_eq!(made.len(), 100);
        assert!(made.iter().all(|c| c.operator == Operator::Founder));
    }

    #[test]
    fn random_ignores_the_archive() {
        let full = archive_of(&[3; 16]);
        let made = propose(&full, Strategy::Random, 4, 6, 200).unwrap();
        assert!(made.iter().all(|c| c.operator == Operator::Founder));
        let empty = propose(&Archive::new(), Strategy::Random, 4, 6, 200).unwrap();
        assert_eq!(made, empty);
    }

    #[test]
    fn external_candidates_and_generation_0_are_refused() {
        let archive = archive_of(&[3]);
        assert_eq!(
            propose(&archive, Strategy::External, 1, 2, 24),
            Err(ProposeError::External { generation: 2 })
        );
        for strategy in STRATEGIES {
            assert_eq!(
                propose(&archive, strategy, 1, 0, 24),
                Err(ProposeError::GenerationZero)
            );
        }
    }

    // --- evaluate ---

    #[test]
    fn the_search_runs_at_the_settings_of_the_design() {
        let protocol = Protocol::selection();
        assert_eq!(protocol.seeds, [1, 2, 3]);
        let rules = numbered(0, 3);
        for (run, steps, burn_in) in [(Run::Standard, 2000, 1000), (Run::Late, 8000, 7000)] {
            let expected = RunSettings {
                world: (1600.0, 900.0),
                particles: 1000,
                steps,
                burn_in,
                seeds: vec![2],
                jobs: 1,
                group_metrics: true,
                ..RunSettings::defaults_for(&rules)
            };
            assert_eq!(protocol.settings(&rules, run, vec![2], 1), expected);
        }
    }

    #[test]
    fn a_window_holds_the_means_of_a_run_and_is_absent_without_the_group_figures() {
        let rules = founder(&mut Rng::new(1));
        let settings = tiny().settings(&rules, Run::Standard, vec![1], 1);
        let report = run(&rules, &settings).unwrap();
        let (metrics, groups) = (&report.runs[0].metrics, report.runs[0].groups.unwrap());
        let window = Window::of(&report.runs[0]).unwrap();
        let expected = Window {
            mean_speed: metrics.mean_speed.mean,
            at_speed_cap: groups.at_speed_cap,
            clustered_fraction: metrics.clustered_fraction.mean,
            cluster_count: metrics.cluster_count.mean,
            largest_cluster_fraction: metrics.largest_cluster_fraction.mean,
            group_motion: groups.group_motion,
        };
        assert_eq!(window, expected);
        assert!(window.mean_speed > 0.0);

        let plain = RunSettings {
            group_metrics: false,
            ..settings
        };
        assert_eq!(Window::of(&run(&rules, &plain).unwrap().runs[0]), None);
    }

    /// Evaluates one candidate with `figures(run, seed)` against `archive`.
    fn evaluate_one(
        archive: &Archive,
        figures: impl Fn(Run, u64) -> Window + Sync,
    ) -> (Verdict, Vec<SeedFigures>) {
        let made = evaluate_with(candidates(1), archive, &tiny(), 1, |_, run, seed| {
            Ok(figures(run, seed))
        });
        let one = made.unwrap().remove(0);
        (one.verdict, one.figures)
    }

    /// Which runs there are: the seeds with a standard run, and those with a late run.
    fn runs_of(figures: &[SeedFigures]) -> (Vec<u64>, Vec<u64>) {
        let late = figures.iter().filter(|f| f.late.is_some());
        (
            figures.iter().map(|f| f.seed).collect(),
            late.map(|f| f.seed).collect(),
        )
    }

    #[test]
    fn each_early_exit_happens_and_leaves_the_later_runs_out() {
        let rejected = |stage, gate| Verdict::Rejected { stage, gate };
        let slow = Window {
            mean_speed: 1.0,
            ..GOOD
        };
        let weak = Window {
            group_motion: 0.2,
            ..GOOD
        };
        let with = |at: (Run, u64), odd: Window| {
            move |run, seed| if (run, seed) == at { odd } else { GOOD }
        };
        let empty = Archive::new();
        let elite = archive_with(0.25);

        // Stage 1: a gate on the first seed.
        let (run, seed) = (Run::Standard, 1);
        let (verdict, figures) = evaluate_one(&empty, with((run, seed), slow));
        let gate = Gate::Frozen { seed, run };
        assert_eq!(verdict, rejected(Stage::FirstStandard, gate));
        assert_eq!(runs_of(&figures), (vec![1], vec![]));
        assert_eq!(figures[0].standard, slow);

        // Stage 2: a gate on another seed, the spread, and the elite of the cell.
        let (verdict, figures) = evaluate_one(&empty, with((run, 3), slow));
        let gate = Gate::Frozen { seed: 3, run };
        assert_eq!(verdict, rejected(Stage::AllStandard, gate));
        assert_eq!(runs_of(&figures), (vec![1, 2, 3], vec![]));

        let fast = Window {
            mean_speed: 60.0,
            ..GOOD
        };
        let (verdict, figures) = evaluate_one(&empty, with((run, 2), fast));
        let gate = Gate::SeedSpread { run };
        assert_eq!(verdict, rejected(Stage::AllStandard, gate));
        assert_eq!(runs_of(&figures), (vec![1, 2, 3], vec![]));

        let (verdict, figures) = evaluate_one(&elite, with((run, 2), weak));
        let outclassed = |stage| Verdict::Outclassed {
            stage,
            cell: S1C1,
            bound: 0.2,
            elite: 0.25,
        };
        assert_eq!(verdict, outclassed(Stage::AllStandard));
        assert_eq!(runs_of(&figures), (vec![1, 2, 3], vec![]));

        // Stage 3: the same two reasons in the first late run.
        let run = Run::Late;
        let (verdict, figures) = evaluate_one(&empty, with((run, seed), slow));
        let gate = Gate::Frozen { seed, run };
        assert_eq!(verdict, rejected(Stage::FirstLate, gate));
        assert_eq!(runs_of(&figures), (vec![1, 2, 3], vec![1]));

        let (verdict, figures) = evaluate_one(&elite, with((run, seed), weak));
        assert_eq!(verdict, outclassed(Stage::FirstLate));
        assert_eq!(runs_of(&figures), (vec![1, 2, 3], vec![1]));

        // Stage 4: a gate that needs all late runs, and a judgement, better or not.
        let crowded = Window {
            clustered_fraction: 0.52,
            ..GOOD
        };
        let (verdict, figures) = evaluate_one(&elite, |run, _| match run {
            Run::Standard => GOOD,
            Run::Late => crowded,
        });
        let gate = Gate::Drift(Drift::ClusteredFraction);
        assert_eq!(verdict, rejected(Stage::AllLate, gate));
        assert_eq!(runs_of(&figures), (vec![1, 2, 3], vec![1, 2, 3]));
        for (odd, lowest) in [(GOOD, 0.3), (weak, 0.2)] {
            let (verdict, figures) = evaluate_one(&elite, with((run, 3), odd));
            assert!(
                matches!(verdict, Verdict::Judged(j) if j.lowest == lowest && j.cell == S1C1),
                "{verdict:?}"
            );
            assert_eq!(runs_of(&figures), (vec![1, 2, 3], vec![1, 2, 3]));
            assert_eq!(figures[2].late, Some(odd));
        }
    }

    #[test]
    fn a_tie_with_the_elite_stops_early_and_anything_above_it_does_not() {
        let just_below = f64::from_bits(0.3_f64.to_bits() - 1);
        for (elite, stops) in [(0.3, true), (just_below, false)] {
            let (verdict, _) = evaluate_one(&archive_with(elite), |_, _| GOOD);
            assert_eq!(matches!(verdict, Verdict::Outclassed { .. }), stops);
        }
    }

    #[test]
    fn one_seed_goes_through_every_stage() {
        let protocol = Protocol {
            seeds: vec![9],
            ..tiny()
        };
        let made = evaluate_with(candidates(1), &Archive::new(), &protocol, 4, |_, _, _| {
            Ok(GOOD)
        });
        let one = made.unwrap().remove(0);
        assert!(matches!(one.verdict, Verdict::Judged(_)));
        assert_eq!(runs_of(&one.figures), (vec![9], vec![9]));
    }

    /// Made-up figures for candidate `number`: most runs are good, many are close to a limit,
    /// and some are far off. A candidate's own level is shared by its runs, so that enough of
    /// them get past the gates that compare runs.
    fn made_up(number: usize, run: Run, seed: u64) -> Window {
        let mut own = Rng::new(number as u64).next_u64();
        let mut level = || {
            own = Rng::new(own).next_u64();
            (own >> 40) as f64 / 16_777_216.0
        };
        let (speed, clustered, count, motion) = (level(), level(), level(), level());
        let late = u64::from(run == Run::Late);
        let mut rng = Rng::new(own ^ (seed * 2 + late));
        rng = Rng::new(rng.next_u64());
        let mut noise = |size: f64| 1.0 + size * (f64::from(rng.next_f32()) * 2.0 - 1.0);
        Window {
            mean_speed: (4.8 + 30.0 * speed) * noise(0.3),
            at_speed_cap: (0.03 * noise(0.8)).max(0.0),
            clustered_fraction: ((0.06 + 0.5 * clustered) * noise(0.2)).min(1.0),
            cluster_count: (3.2 + 10.0 * count) * noise(0.2),
            largest_cluster_fraction: 0.17 * noise(0.5),
            // Now and then a run with none at all.
            group_motion: if noise(1.0) < 0.05 {
                0.0
            } else {
                0.5 * motion * noise(0.5) / 0.75
            },
        }
    }

    #[test]
    fn stopping_early_never_changes_who_gets_in() {
        const COUNT: usize = 20_000;
        let mut archive = Archive::new();
        for (speed, clustered, lowest) in [(0, 0, 0.1), (0, 1, 0.3), (1, 0, 0.02), (1, 1, 0.2)] {
            let cell = Cell { speed, clustered };
            let elite = candidate(1, 0, numbered(0, 3));
            archive.insert(&judged(elite, cell, lowest));
        }
        let protocol = tiny();
        let made = evaluate_with(
            candidates(COUNT),
            &archive,
            &protocol,
            4,
            |rules, run, s| Ok(made_up(number(rules), run, s)),
        )
        .unwrap();

        let mut stopped = BTreeMap::new();
        let (mut entered, mut judged_not_better) = (0, 0);
        for (at, one) in made.iter().enumerate() {
            let full: Vec<SeedFigures> = protocol
                .seeds
                .iter()
                .map(|&seed| SeedFigures {
                    seed,
                    standard: made_up(at, Run::Standard, seed),
                    late: Some(made_up(at, Run::Late, seed)),
                })
                .collect();
            let whole = judge(&full, 200.0);
            let better = |judged: &Judged| {
                judged.lowest > 0.0
                    && archive
                        .elite(judged.cell)
                        .is_none_or(|elite| judged.lowest > elite.judged.lowest)
            };
            match one.verdict {
                Verdict::Judged(judged) => {
                    assert_eq!(whole, Ok(judged), "{at}");
                    assert_eq!(one.figures, full, "{at}");
                    if better(&judged) {
                        entered += 1;
                    } else {
                        judged_not_better += 1;
                    }
                }
                Verdict::Rejected { stage, .. } => {
                    assert!(whole.is_err(), "{at}: {whole:?}");
                    *stopped.entry((stage, "gate")).or_insert(0) += 1;
                }
                Verdict::NoGroupMotion { stage } => {
                    assert!(whole.is_err() || whole.unwrap().lowest == 0.0, "{at}");
                    *stopped.entry((stage, "still")).or_insert(0) += 1;
                }
                Verdict::Outclassed {
                    stage, cell, bound, ..
                } => {
                    if let Ok(whole) = whole {
                        assert!(!better(&whole), "{at}: {whole:?}");
                        assert_eq!(whole.cell, cell, "{at}");
                        assert!(whole.lowest <= bound, "{at}");
                    }
                    *stopped.entry((stage, "elite")).or_insert(0) += 1;
                }
                Verdict::Panicked { .. } => panic!("{at}: nothing here panics"),
            }
        }
        // Every way out was taken often enough for the comparison to mean something.
        assert_eq!(stopped.len(), 9, "{stopped:?}");
        assert!(stopped.values().all(|&count| count >= 50), "{stopped:?}");
        assert!(entered >= 50 && judged_not_better >= 50);
    }

    #[test]
    fn two_real_generations_are_the_same_with_1_and_4_jobs() {
        let mut archive = Archive::new();
        let mut verdicts = Vec::new();
        for (generation, size) in [(1, 7), (2, 6)] {
            let made = propose(&archive, Strategy::Evolve, 1, generation, size).unwrap();
            let one = evaluate(made.clone(), &archive, &small(), 1).unwrap();
            let four = evaluate(made.clone(), &archive, &small(), 4).unwrap();
            assert_eq!(four, one);
            assert!(one.iter().map(|e| &e.candidate).eq(&made));
            for evaluated in &one {
                archive.insert(evaluated);
                verdicts.push((generation, evaluated.candidate.operator, evaluated.verdict));
            }
        }
        let seen = |wanted: fn(Operator, Verdict) -> bool| {
            verdicts.iter().any(|&(generation, operator, verdict)| {
                generation == 2 && wanted(operator, verdict)
            })
        };
        assert!(seen(|operator, _| operator == Operator::Mutation));
        assert!(seen(|_, verdict| matches!(
            verdict,
            Verdict::Outclassed { .. }
        )));
        assert!(seen(|_, verdict| matches!(verdict, Verdict::Judged(_))));
    }

    #[test]
    fn a_run_without_group_motion_stops_the_candidate_and_never_enters() {
        let still = Window {
            group_motion: 0.0,
            ..GOOD
        };
        for archive in [Archive::new(), archive_with(0.25)] {
            for (at, stage, runs) in [
                ((Run::Standard, 1), Stage::FirstStandard, (1, 0)),
                ((Run::Standard, 3), Stage::AllStandard, (3, 0)),
                ((Run::Late, 1), Stage::FirstLate, (3, 1)),
            ] {
                let (verdict, figures) =
                    evaluate_one(
                        &archive,
                        |run, seed| {
                            if (run, seed) == at { still } else { GOOD }
                        },
                    );
                assert_eq!(verdict, Verdict::NoGroupMotion { stage });
                let (standard, late) = runs_of(&figures);
                assert_eq!((standard.len(), late.len()), runs);
            }
            // Seen only in the last stage, it is judged, and stays out all the same.
            let made = evaluate_with(candidates(1), &archive, &tiny(), 1, |_, run, seed| {
                Ok(if (run, seed) == (Run::Late, 3) {
                    still
                } else {
                    GOOD
                })
            })
            .unwrap();
            assert!(matches!(made[0].verdict, Verdict::Judged(j) if j.lowest == 0.0));
            let mut after = archive.clone();
            assert_eq!(after.insert(&made[0]), Outcome::NoGroupMotion);
            assert_eq!(after, archive);
        }
    }

    #[test]
    fn measuring_without_gates_makes_every_run_whatever_the_figures() {
        let frozen = Window {
            mean_speed: 0.0,
            group_motion: 0.0,
            ..GOOD
        };
        let rules = [numbered(0, 3), numbered(1, 3)];
        for jobs in [1, 4] {
            let made = measure_ungated_with(&rules, &tiny(), jobs, |rules, _, _| {
                Ok([frozen, GOOD][number(rules)])
            });
            let expected = [frozen, GOOD].map(|window| {
                [1, 2, 3]
                    .map(|seed| SeedFigures {
                        seed,
                        standard: window,
                        late: Some(window),
                    })
                    .to_vec()
            });
            assert_eq!(made.unwrap(), expected);
        }
    }

    #[test]
    fn measuring_without_gates_agrees_with_an_evaluation_that_went_all_the_way() {
        let protocol = small();
        let made = propose(&Archive::new(), Strategy::Random, 1, 1, 6).unwrap();
        let evaluated = evaluate(made, &Archive::new(), &protocol, 4).unwrap();
        let (whole, stopped): (Vec<_>, Vec<_>) = evaluated
            .iter()
            .partition(|one| matches!(one.verdict, Verdict::Judged(_)));
        let chosen = [whole[0], stopped[0]];
        let rules = chosen.map(|one| one.candidate.rules.clone());
        let figures = measure_ungated(&rules, &protocol, 4).unwrap();
        assert_eq!(figures[0], whole[0].figures);
        assert_eq!(runs_of(&figures[1]), (vec![1, 2, 3], vec![1, 2, 3]));
        assert_eq!(figures[1][0].standard, stopped[0].figures[0].standard);
    }

    #[test]
    fn measuring_without_gates_reports_errors_like_an_evaluation() {
        let rules = [numbered(0, 3), numbered(1, 3)];
        let error = measure_ungated_with(&rules, &tiny(), 4, |rules, run, _| {
            match (number(rules), run) {
                (1, Run::Late) => panic!("broke"),
                _ => Ok(GOOD),
            }
        })
        .unwrap_err();
        let text = error.to_string();
        assert!(
            text.starts_with("rule set 1, late run of seed 1 panicked: broke\n# gameofme"),
            "{text}"
        );
        let no_seeds = Protocol {
            seeds: vec![],
            ..tiny()
        };
        assert!(matches!(
            measure_ungated(&rules, &no_seeds, 1),
            Err(EvaluateError::Settings(_))
        ));
        assert_eq!(measure_ungated(&[], &tiny(), 1), Ok(Vec::new()));
    }

    #[test]
    fn the_first_failure_is_reported_whatever_the_number_of_jobs() {
        let refuse = |message: &str| {
            Err(RunError::InvalidSetting {
                setting: Setting::World,
                message: message.to_owned(),
            })
        };
        for jobs in [1, 4] {
            // Later tasks fail at once, the first failure takes its time.
            let made = evaluate_with(
                candidates(40),
                &Archive::new(),
                &tiny(),
                jobs,
                |rules, run, seed| match (number(rules), run, seed) {
                    // A panic does not hide it, and is not reported instead.
                    (3, Run::Standard, 1) => panic!("candidate 3 broke"),
                    (5, Run::Standard, 2) => {
                        thread::sleep(std::time::Duration::from_millis(20));
                        refuse("no particles")
                    }
                    (6.., Run::Standard, 2) => refuse("no world"),
                    _ => Ok(GOOD),
                },
            );
            let error = made.unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "candidate 5 of generation 2, standard run of seed 2: {}\n{}",
                    refuse("no particles").unwrap_err(),
                    rule_text(5)
                )
            );
            // The text is a rule file of the very rule set that failed.
            let EvaluateError::Run { at, .. } = error else {
                panic!("{error:?}");
            };
            let file = gameofme_rules::parse(&at.rules).unwrap();
            assert_eq!(file.rules, numbered(5, 3));
        }
    }

    #[test]
    fn a_panic_rejects_its_candidate_and_the_others_go_on() {
        // Each breaks in one stage, 3 in two seeds of it, and 4 not at all.
        let breaks = |number, run, seed| {
            matches!(
                (number, run, seed),
                (0, Run::Standard, 1)
                    | (1, Run::Standard, 3)
                    | (2, Run::Late, 1)
                    | (3, Run::Late, 2 | 3)
            )
        };
        let expected = [
            (Stage::FirstStandard, Run::Standard, 1, (vec![], vec![])),
            // Seed 2 ran, and so did seed 3 of candidate 3 after its panic in seed 2.
            (Stage::AllStandard, Run::Standard, 3, (vec![1, 2], vec![])),
            (Stage::FirstLate, Run::Late, 1, (vec![1, 2, 3], vec![])),
            (Stage::AllLate, Run::Late, 2, (vec![1, 2, 3], vec![1])),
        ];
        let empty = Archive::new();
        let protocol = tiny();
        for jobs in [1, 4] {
            let (made, panics) = super::evaluate_with(
                candidates(5),
                &empty,
                &protocol,
                jobs,
                |rules, run, seed| {
                    let number = number(rules);
                    if breaks(number, run, seed) {
                        // Not `panic!`, which would fill the output of the tests.
                        resume_unwind(Box::new(format!("{number} broke in {seed}")));
                    }
                    Ok(GOOD)
                },
            )
            .unwrap();
            for (one, (stage, run, seed, runs)) in made.iter().zip(&expected) {
                let (stage, run, seed) = (*stage, *run, *seed);
                assert_eq!(one.verdict, Verdict::Panicked { stage, run, seed });
                assert_eq!(&runs_of(&one.figures), runs);

                // Read back without a simulation, and only where the evaluation got to.
                let again = |figures: &[SeedFigures], panicked| {
                    rejudge(&one.candidate, figures, panicked, &empty, &protocol)
                };
                assert_eq!(again(&one.figures, Some((run, seed))), Some(one.verdict));
                assert_eq!(again(&one.figures, None), None);
                assert_ne!(again(&one.figures, Some((run, 9))), Some(one.verdict));
                assert_ne!(
                    again(&made[4].figures, Some((run, seed))),
                    Some(one.verdict)
                );
            }
            assert!(matches!(made[4].verdict, Verdict::Judged(_)));
            let said: Vec<String> = panics.iter().map(Panic::to_string).collect();
            assert_eq!(
                said,
                [
                    "candidate 0 of generation 2, standard run of seed 1 panicked: 0 broke in 1",
                    "candidate 1 of generation 2, standard run of seed 3 panicked: 1 broke in 3",
                    "candidate 2 of generation 2, late run of seed 1 panicked: 2 broke in 1",
                    "candidate 3 of generation 2, late run of seed 2 panicked: 3 broke in 2",
                    "candidate 3 of generation 2, late run of seed 3 panicked: 3 broke in 3",
                ]
            );
            assert_eq!(panics[1].at.rules, rule_text(1));
        }
    }

    #[test]
    fn a_panic_of_every_candidate_is_an_error() {
        let watch: &Watch = &|_, seed, _| {
            resume_unwind(Box::new(format!("no seed {seed} today")));
        };
        let made = evaluate_watched(candidates(3), &Archive::new(), &tiny(), 2, watch);
        let text = made.unwrap_err().to_string();
        let start = "every candidate panicked, 3 in all, so the generation is not stored; \
                     candidate 0 of generation 2, standard run of seed 1 panicked: no seed 1 today";
        assert_eq!(text, format!("{start}\n{}", rule_text(0)));
        let none = evaluate_watched(Vec::new(), &Archive::new(), &tiny(), 1, watch);
        assert_eq!(none, Ok((Vec::new(), Vec::new())));
    }

    #[test]
    fn an_error_of_the_runner_is_passed_on() {
        let refusal = RunError::InvalidSetting {
            setting: Setting::World,
            message: "no world".to_owned(),
        };
        let made = evaluate_with(
            candidates(3),
            &Archive::new(),
            &tiny(),
            4,
            |_, run, _| match run {
                Run::Standard => Ok(GOOD),
                Run::Late => Err(refusal.clone()),
            },
        );
        let expected = EvaluateError::Run {
            at: FailedRun {
                subject: Subject::Candidate(id(2, 0)),
                run: Run::Late,
                seed: 1,
                rules: rule_text(0),
            },
            source: refusal.clone(),
        };
        assert_eq!(made, Err(expected));
    }

    #[test]
    fn settings_the_runner_refuses_are_an_error_before_any_run() {
        let evaluate = |protocol: &Protocol, jobs| {
            evaluate_with(candidates(2), &Archive::new(), protocol, jobs, |_, _, _| {
                panic!("nothing may run")
            })
        };
        let bad_late = Length {
            steps: 10,
            burn_in: 11,
        };
        for (protocol, jobs, setting) in [
            (
                Protocol {
                    seeds: vec![],
                    ..tiny()
                },
                1,
                Setting::Seeds,
            ),
            (
                Protocol {
                    seeds: vec![4, 4],
                    ..tiny()
                },
                1,
                Setting::Seeds,
            ),
            (
                Protocol {
                    late: bad_late,
                    ..tiny()
                },
                1,
                Setting::BurnIn,
            ),
            (tiny(), 0, Setting::Jobs),
        ] {
            match evaluate(&protocol, jobs) {
                Err(EvaluateError::Settings(RunError::InvalidSetting { setting: s, .. })) => {
                    assert_eq!(s, setting);
                }
                other => panic!("{other:?}"),
            }
        }
        let none = super::evaluate(Vec::new(), &Archive::new(), &tiny(), 1);
        assert_eq!(none, Ok(Vec::new()));
    }

    // --- insert ---

    #[test]
    fn insert_fills_improves_and_keeps_the_incumbent_on_a_tie() {
        let mut archive = Archive::new();
        let offer = |index, lowest| judged(candidate(1, index, numbered(index, 3)), S1C1, lowest);
        let cell = S1C1;
        for (index, lowest, expected) in [
            (0, 0.1, Outcome::Filled { cell }),
            (1, 0.1, Outcome::NotBetter { cell }),
            (2, 0.3, Outcome::Improved { cell, from: 0.1 }),
            (3, 0.2, Outcome::NotBetter { cell }),
            (4, 0.3, Outcome::NotBetter { cell }),
            (5, 0.4, Outcome::Improved { cell, from: 0.3 }),
        ] {
            assert_eq!(archive.insert(&offer(index, lowest)), expected, "{index}");
        }
        assert_eq!(archive.elite(cell).unwrap().candidate.id.index, 5);
        let history: Vec<(usize, f64)> = archive
            .history(cell)
            .map(|elite| (elite.candidate.id.index, elite.judged.lowest))
            .collect();
        assert_eq!(history, [(5, 0.4), (2, 0.3), (0, 0.1)]);

        let other = Cell {
            speed: 0,
            clustered: 3,
        };
        assert!(archive.elite(other).is_none() && archive.history(other).next().is_none());
        archive.insert(&judged(candidate(1, 6, numbered(6, 3)), other, 0.05));
        let cells: Vec<Cell> = archive.elites().map(|(cell, _)| cell).collect();
        assert_eq!(cells, [other, cell]);
    }

    #[test]
    fn a_candidate_that_was_stopped_never_enters() {
        let stage = Stage::AllStandard;
        let gate = Gate::NoCell;
        let cell = S1C1;
        for (verdict, outcome) in [
            (
                Verdict::Rejected { stage, gate },
                Outcome::Rejected { gate },
            ),
            (Verdict::NoGroupMotion { stage }, Outcome::NoGroupMotion),
            (
                Verdict::Outclassed {
                    stage,
                    cell,
                    bound: 0.2,
                    elite: 0.3,
                },
                Outcome::NotBetter { cell },
            ),
            (
                Verdict::Panicked {
                    stage,
                    run: Run::Standard,
                    seed: 2,
                },
                Outcome::Panicked,
            ),
        ] {
            let mut archive = Archive::new();
            let evaluated = Evaluated {
                candidate: candidate(1, 0, numbered(0, 3)),
                figures: Vec::new(),
                verdict,
            };
            assert_eq!(archive.insert(&evaluated), outcome);
            assert_eq!(archive, Archive::new());
        }
    }

    #[test]
    fn candidates_for_one_cell_in_one_generation_are_settled_in_index_order() {
        // All four beat the elite the generation started with, so all are judged.
        let quality = [0.3, 0.4, 0.4, 0.35];
        let mut archive = archive_with(0.25);
        let made = evaluate_with(candidates(4), &archive, &tiny(), 4, |rules, _, _| {
            Ok(Window {
                group_motion: quality[number(rules)],
                ..GOOD
            })
        })
        .unwrap();
        let cell = S1C1;
        let outcomes: Vec<Outcome> = made.iter().map(|one| archive.insert(one)).collect();
        let expected = [
            Outcome::Improved { cell, from: 0.25 },
            Outcome::Improved { cell, from: 0.3 },
            Outcome::NotBetter { cell },
            Outcome::NotBetter { cell },
        ];
        assert_eq!(outcomes, expected);
        let elite = archive.elite(cell).unwrap();
        assert_eq!(elite.candidate, made[1].candidate);
        assert_eq!(elite.figures, made[1].figures);
    }
}
