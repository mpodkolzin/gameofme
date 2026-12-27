//! What a finished run is worth (design sections 2.5 and 6): the confirmation of its elites,
//! the held-out test against the library, and the comparison of strategies.
//!
//! ```text
//! <run>/confirm.json            every elite tried on the confirmation seeds: [`ConfirmFile`]
//! <run>/elites/<cell>.toml      the confirmed ones, copied out of confirm.json
//! <run>/holdout-started.json    what the held-out test runs: [`HoldoutPlan`]
//! <run>/holdout.json            what it found: [`HoldoutFile`]
//! <run>/comparison.json         in the first run given to `compare`: [`ComparisonFile`]
//! ```
//!
//! Everything here is a function of its arguments. The simulations and the files are the
//! business of [`cli`](super::cli).
//!
//! Each file says in `search_protocol` whether the run was searched, and here judged, at the
//! settings of the design. Figures of a file where it is `false` prove nothing about the claim.
//!
//! # The held-out test runs once
//!
//! Its seeds are worth something only while nobody can choose anything after seeing their
//! figures. So the test runs once ever, for one run, and not once for each. Three files see to
//! that, stored in this order:
//!
//! 1. The marker, outside the run's directory, at one place for all runs: [`HoldoutMarker`]. It
//!    names the seeds, the run and the hash of the plan. Any other run or plan is refused from
//!    then on, wherever its directory is.
//! 2. The plan, before the first simulation. It holds everything the result depends on: the
//!    rule sets of both sides, the protocol, the build, and the hash of confirm.json.
//! 3. The result, whole, after the last simulation. Until then no figure is printed.
//!
//! With a result there, the test is refused. Without one, an attempt was cut short, and it may be
//! repeated with **exactly the same plan**. A repeat computes the same bytes, so it is the same
//! test and not a second one, even for somebody who found the figures in a temporary file.
//!
//! A simulation that panics stops the test without a result, so nothing was shown. When it panics
//! on every repeat, only a person can free the seeds, by deleting the marker.
//!
//! This guards against accidents. It cannot see a marker that was deleted, or one that belongs to
//! another copy of the repository; see [`cli`](super::cli) for where it is.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::archive::{Archive, CandidateId, Elite, Protocol, Strategy};
use super::measure::{
    Cell, Gate, Judged, MEASURE_VERSION, SeedFigures, judge, ungated_cell, ungated_quality,
};
use super::store::{History, Manifest, NOT_AS_WRITTEN, Simulations, hash_of, render};
use crate::Spread;

/// The seeds of `confirm`.
pub const CONFIRM_SEEDS: RangeInclusive<u64> = 5001..=5016;
/// The seeds of `holdout`, to be used once.
pub const HOLDOUT_SEEDS: RangeInclusive<u64> = 6001..=6016;
/// The seeds of `compare`.
pub const COMPARISON_SEEDS: RangeInclusive<u64> = 6101..=6108;

/// The most elites of one cell that `confirm` tries, the present one included.
pub const MAX_ATTEMPTS: usize = 3;
/// The cells of [`TARGETS`] that must be won.
pub const WINS_NEEDED: usize = 3;
/// The runs of each strategy in the comparison of the design.
pub const RUNS_PER_ARM: usize = 3;
/// The generations of each run in the comparison of the design.
pub const COMPARED_GENERATIONS: u32 = 10;
/// The candidates of each generation in the comparison of the design.
pub const COMPARED_POPULATION: usize = 24;

/// The library entries to be beaten, each with the cell to beat it in. The cell is fixed: an
/// entry that lands elsewhere on the held-out seeds does not move it.
pub const TARGETS: [(&str, Cell); 4] = [
    ("chasers", cell(2, 0)),
    ("herds", cell(2, 2)),
    ("drifters", cell(0, 0)),
    ("boil", cell(2, 1)),
];

/// The hashes of the texts of the rule files of [`TARGETS`], in their order, as they were on
/// 2026-12-25. The bar is these texts: an entry that was edited since is refused. To change one
/// is to change the claim.
pub const TARGET_HASHES: [&str; 4] = [
    "ae787a1dc3a3fc44",
    "8afa7d30d7a51553",
    "2f9a6e923f481bdc",
    "dfd0c4a4b5ebf3f7",
];

/// The version of the files described here.
const FORMAT: u32 = 1;

const fn cell(speed: u8, clustered: u8) -> Cell {
    Cell { speed, clustered }
}

/// The settings to judge a run at: those of its search, on other seeds.
pub fn protocol_on(manifest: &Manifest, seeds: &[u64]) -> Protocol {
    Protocol {
        seeds: seeds.to_vec(),
        ..manifest.protocol.clone()
    }
}

/// Whether a run has the settings of the design, and is judged on the seeds meant for it.
fn is_search_protocol(manifest: &Manifest, judged: &Protocol, seeds: RangeInclusive<u64>) -> bool {
    manifest.protocol == Protocol::selection() && *judged == Protocol::full_size(seeds.collect())
}

/// One elite on the confirmation seeds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    /// The elite.
    pub candidate: CandidateId,
    /// What the search found, on its own seeds.
    pub selection: Judged,
    /// What the confirmation seeds say.
    pub result: AttemptResult,
    /// The figures of the confirmation seeds.
    pub figures: Vec<SeedFigures>,
    /// The text of a rule file.
    pub rules: String,
}

/// Whether an elite was confirmed, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AttemptResult {
    /// It passed every gate and is in its cell.
    Confirmed(Judged),
    /// It failed this gate, the first that [`judge`] names.
    Rejected {
        /// The gate.
        gate: Gate,
    },
    /// It passed every gate, in another cell.
    LeftCell(Judged),
}

/// The elites of one cell that were tried, best first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellConfirmation {
    /// The cell.
    pub cell: Cell,
    /// Whether the last attempt was confirmed. If not, the cell ends empty.
    pub confirmed: bool,
    /// At least one and at most [`MAX_ATTEMPTS`].
    pub attempts: Vec<Attempt>,
}

impl CellConfirmation {
    /// The attempt that was confirmed.
    pub fn winner(&self) -> Option<&Attempt> {
        self.attempts.last().filter(|_| self.confirmed)
    }
}

/// Tries the elites of every occupied cell, best first, until one is confirmed or
/// [`MAX_ATTEMPTS`] have failed.
///
/// `measure` gives the figures of these elites on all confirmation seeds, in their order. It is
/// called with the present elites of all cells, then with the second of the cells still open,
/// and so on.
///
/// # Errors
///
/// Those of `measure`.
pub fn confirm<E>(
    archive: &Archive,
    mut measure: impl FnMut(&[&Elite]) -> Result<Vec<Vec<SeedFigures>>, E>,
) -> Result<Vec<CellConfirmation>, E> {
    let mut cells: Vec<CellConfirmation> = archive
        .elites()
        .map(|(cell, _)| CellConfirmation {
            cell,
            confirmed: false,
            attempts: Vec::new(),
        })
        .collect();
    for round in 0..MAX_ATTEMPTS {
        let (open, elites): (Vec<&mut CellConfirmation>, Vec<&Elite>) = cells
            .iter_mut()
            .filter(|cell| !cell.confirmed)
            .filter_map(|cell| {
                let elite = archive.history(cell.cell).nth(round)?;
                Some((cell, elite))
            })
            .unzip();
        if open.is_empty() {
            break;
        }
        let measured = measure(&elites)?;
        assert_eq!(measured.len(), elites.len(), "one set of figures per elite");
        for ((cell, elite), figures) in open.into_iter().zip(elites).zip(measured) {
            let result = match judge(&figures, elite.candidate.rules.params().max_speed) {
                Ok(judged) if judged.cell == cell.cell => AttemptResult::Confirmed(judged),
                Ok(judged) => AttemptResult::LeftCell(judged),
                Err(gate) => AttemptResult::Rejected { gate },
            };
            cell.confirmed = matches!(result, AttemptResult::Confirmed(_));
            cell.attempts.push(Attempt {
                candidate: elite.candidate.id,
                selection: elite.judged,
                result,
                figures,
                rules: elite.candidate.rule_text(),
            });
        }
    }
    Ok(cells)
}

/// The contents of confirm.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmFile {
    kind: String,
    format: u32,
    /// The hash of the run's manifest, which names the build, the measure and the search.
    pub run: String,
    /// The generations the run had.
    pub generations: u32,
    /// See the [module documentation](self).
    pub search_protocol: bool,
    /// How the elites were simulated.
    pub protocol: Protocol,
    /// The occupied cells, in order.
    pub cells: Vec<CellConfirmation>,
}

impl ConfirmFile {
    const KIND: &str = "gameofme-evolution-confirmation";

    /// Confirms the elites of a run on these settings; see [`confirm`].
    ///
    /// # Errors
    ///
    /// Those of `measure`.
    pub fn make<E>(
        run: &str,
        history: &History,
        protocol: &Protocol,
        measure: impl FnMut(&[&Elite]) -> Result<Vec<Vec<SeedFigures>>, E>,
    ) -> Result<ConfirmFile, E> {
        Ok(ConfirmFile {
            kind: ConfirmFile::KIND.to_owned(),
            format: FORMAT,
            run: run.to_owned(),
            generations: history.generations,
            search_protocol: is_search_protocol(&history.manifest, protocol, CONFIRM_SEEDS),
            protocol: protocol.clone(),
            cells: confirm(&history.archive, measure)?,
        })
    }

    /// Reads the file's text and checks that this run and this build give exactly this file
    /// when the simulations give the figures recorded in it. The figures themselves are taken as
    /// recorded.
    ///
    /// # Errors
    ///
    /// What is wrong with it, on one line.
    pub fn read(
        text: &str,
        run: &str,
        history: &History,
        protocol: &Protocol,
    ) -> Result<ConfirmFile, String> {
        let file: ConfirmFile = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if file.kind != ConfirmFile::KIND || file.format != FORMAT {
            return Err(format!(
                "it is '{}' of format {}, not '{}' of format {FORMAT}",
                file.kind,
                file.format,
                ConfirmFile::KIND
            ));
        }
        if file.run != run {
            return Err("it belongs to another run".to_owned());
        }
        if file.generations != history.generations {
            return Err(format!(
                "it was made when the run had {} generations, and now it has {}: its elites are \
                 not the run's any more",
                file.generations, history.generations
            ));
        }
        if file.protocol != *protocol {
            return Err("it was made with other seeds or settings".to_owned());
        }
        let recorded: BTreeMap<CandidateId, &Vec<SeedFigures>> = file
            .cells
            .iter()
            .flat_map(|cell| &cell.attempts)
            .map(|attempt| (attempt.candidate, &attempt.figures))
            .collect();
        let replayed = ConfirmFile::make(run, history, protocol, |elites| {
            elites
                .iter()
                .map(|elite| {
                    let id = elite.candidate.id;
                    let figures = *recorded.get(&id).ok_or_else(|| {
                        format!("{id} should have been tried, and there is no record of it")
                    })?;
                    let is_whole = figures.iter().map(|f| f.seed).eq(protocol.seeds.clone())
                        && figures.iter().all(|f| f.late.is_some());
                    if is_whole {
                        Ok(figures.clone())
                    } else {
                        Err(format!("the figures of {id} are not those of every seed"))
                    }
                })
                .collect::<Result<_, _>>()
        })?;
        if render(&replayed) == text {
            Ok(file)
        } else {
            Err(format!(
                "{NOT_AS_WRITTEN}, or it does not follow from the run and the recorded figures"
            ))
        }
    }

    /// The confirmed elite of a cell.
    pub fn confirmed(&self, cell: Cell) -> Option<&Attempt> {
        self.cells.iter().find(|one| one.cell == cell)?.winner()
    }
}

/// A library entry as it is on disk.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    /// The name in [`TARGETS`].
    pub name: String,
    /// The text of its rule file.
    pub rules: String,
}

/// An evolved rule set to be tested.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Challenger {
    /// Which candidate of the run it is.
    pub candidate: CandidateId,
    /// The text of a rule file.
    pub rules: String,
}

/// One of the four cells of the held-out test, before it is run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pairing {
    /// The cell to win.
    pub target: Cell,
    /// The library entry that sets the bar.
    pub entry: Entry,
    /// The confirmed elite of the cell; `None` when there is none, and then it cannot be won.
    pub evolved: Option<Challenger>,
}

/// The contents of holdout-started.json: everything the result of the test depends on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HoldoutPlan {
    kind: &'static str,
    format: u32,
    /// The hash of the run's manifest.
    pub run: String,
    /// The generations of the run.
    pub generations: u32,
    /// The hash of confirm.json.
    pub confirmation: String,
    /// The version of the gates, the cells and the quality.
    pub measure_version: u32,
    /// The build that makes the test.
    pub build_fingerprint: String,
    /// See the [module documentation](self).
    pub search_protocol: bool,
    /// How both sides are simulated.
    pub protocol: Protocol,
    /// In the order of [`TARGETS`].
    pub pairings: Vec<Pairing>,
}

impl HoldoutPlan {
    /// The plan for a confirmed run and the entries of [`TARGETS`], in their order.
    /// `confirmation` is the hash of the text of `confirmed`.
    pub fn new(
        history: &History,
        confirmed: &ConfirmFile,
        confirmation: String,
        entries: Vec<Entry>,
        protocol: Protocol,
    ) -> HoldoutPlan {
        let manifest = &history.manifest;
        HoldoutPlan {
            kind: "gameofme-evolution-holdout-plan",
            format: FORMAT,
            run: confirmed.run.clone(),
            generations: history.generations,
            confirmation,
            measure_version: MEASURE_VERSION,
            build_fingerprint: manifest.build_fingerprint.clone(),
            search_protocol: confirmed.search_protocol
                && is_search_protocol(manifest, &protocol, HOLDOUT_SEEDS),
            protocol,
            pairings: TARGETS
                .into_iter()
                .zip(entries)
                .map(|((_, target), entry)| Pairing {
                    target,
                    entry,
                    evolved: confirmed.confirmed(target).map(|attempt| Challenger {
                        candidate: attempt.candidate,
                        rules: attempt.rules.clone(),
                    }),
                })
                .collect(),
        }
    }

    /// The parts in which the plan stored as `text` differs from this one, for an error
    /// message. Empty when they are the same, byte for byte.
    pub fn differences(&self, text: &str) -> Vec<String> {
        let ours = render(self);
        if ours == text {
            return Vec::new();
        }
        let parsed = |text: &str| -> BTreeMap<String, Value> {
            serde_json::from_str(text).unwrap_or_default()
        };
        let (ours, stored) = (parsed(&ours), parsed(text));
        let differing: Vec<String> = ours
            .iter()
            .filter(|(key, value)| stored.get(*key) != Some(value))
            .map(|(key, _)| key.clone())
            .collect();
        if differing.is_empty() {
            vec!["the layout of the file".to_owned()]
        } else {
            differing
        }
    }
}

impl HoldoutPlan {
    /// The target cells that somebody can win.
    pub fn challengers(&self) -> usize {
        self.pairings.iter().filter(|p| p.evolved.is_some()).count()
    }
}

/// The contents of the marker that says that the held-out seeds are spent, and on what.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldoutMarker {
    kind: String,
    format: u32,
    /// The held-out seeds.
    pub seeds: Vec<u64>,
    /// The hash of the run's manifest.
    pub run: String,
    /// The hash of the text of the run's holdout-started.json.
    pub plan: String,
}

impl HoldoutMarker {
    /// The marker for this plan.
    pub fn new(plan: &HoldoutPlan) -> HoldoutMarker {
        HoldoutMarker {
            kind: "gameofme-evolution-holdout-marker".to_owned(),
            format: FORMAT,
            seeds: plan.protocol.seeds.clone(),
            run: plan.run.clone(),
            plan: hash_of(&render(plan)),
        }
    }

    /// Whether the marker stored as `text` is this one.
    ///
    /// # Errors
    ///
    /// What the seeds were spent on instead, on one line.
    pub fn check(&self, text: &str) -> Result<(), String> {
        if render(self) == text {
            return Ok(());
        }
        Err(match serde_json::from_str::<HoldoutMarker>(text) {
            Ok(stored) => format!(
                "the held-out seeds were spent on run {} with plan {}, and this is run {} with \
                 plan {}",
                stored.run, stored.plan, self.run, self.plan
            ),
            Err(error) => format!("the held-out seeds were spent, on what cannot be read: {error}"),
        })
    }
}

/// What the held-out seeds say about one rule set, whatever it is. That it has a quality and a
/// cell does not mean that it is acceptable: `gate` tells.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Standing {
    /// The first gate it fails; `None` when it passes all.
    pub gate: Option<Gate>,
    /// The cell it is in; `None` when it is in no cell.
    pub cell: Option<Cell>,
    /// The spread of its quality over seeds; `None` when a figure is no measurement.
    pub quality: Option<Spread>,
    /// The figures.
    pub figures: Vec<SeedFigures>,
}

impl Standing {
    fn of(figures: Vec<SeedFigures>, max_speed: f32) -> Standing {
        Standing {
            gate: judge(&figures, max_speed).err(),
            cell: ungated_cell(&figures).ok(),
            quality: ungated_quality(&figures).ok(),
            figures,
        }
    }
}

/// Who won a cell, and if the library did, on which count first.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContestResult {
    /// The evolved rule set won.
    Won,
    /// No elite of the cell was confirmed.
    NoChallenger,
    /// The evolved rule set fails this gate.
    Rejected {
        /// The first gate it fails.
        gate: Gate,
    },
    /// The evolved rule set passes every gate, in this cell and not in the target.
    WrongCell {
        /// Its cell on the held-out seeds.
        cell: Cell,
    },
    /// Its lowest seed is not above the entry's mean. Being equal is not enough.
    NotAbove {
        /// The quality of its worst seed.
        lowest: f64,
        /// The entry's mean quality.
        bar: f64,
    },
    /// A figure of the entry is no measurement, so there is nothing to be above.
    NoBar,
}

/// One cell of the held-out test.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Contest {
    /// The name of the library entry.
    pub entry: String,
    /// The cell to win.
    pub target: Cell,
    /// The outcome.
    pub result: ContestResult,
    /// The entry's mean quality over seeds, whether or not it passes the gates.
    pub bar: Option<f64>,
    /// The entry on the held-out seeds.
    pub library: Standing,
    /// The evolved rule set on the held-out seeds.
    pub evolved: Option<Standing>,
}

impl Contest {
    /// Settles one cell on the figures of both sides, each with the speed cap of its rule set.
    pub fn settle(
        entry: &str,
        target: Cell,
        library: (Vec<SeedFigures>, f32),
        evolved: Option<(Vec<SeedFigures>, f32)>,
    ) -> Contest {
        let library = Standing::of(library.0, library.1);
        let bar = library.quality.map(|quality| quality.mean);
        let judged = evolved
            .as_ref()
            .map(|(figures, max_speed)| judge(figures, *max_speed));
        let result = match (judged, bar) {
            (None, _) => ContestResult::NoChallenger,
            (Some(Err(gate)), _) => ContestResult::Rejected { gate },
            (Some(Ok(Judged { cell, .. })), _) if cell != target => {
                ContestResult::WrongCell { cell }
            }
            (Some(Ok(_)), None) => ContestResult::NoBar,
            (Some(Ok(Judged { lowest, .. })), Some(bar)) if lowest > bar => ContestResult::Won,
            (Some(Ok(Judged { lowest, .. })), Some(bar)) => ContestResult::NotAbove { lowest, bar },
        };
        Contest {
            entry: entry.to_owned(),
            target,
            result,
            bar,
            library,
            evolved: evolved.map(|(figures, max_speed)| Standing::of(figures, max_speed)),
        }
    }
}

/// The contents of holdout.json.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HoldoutFile {
    kind: &'static str,
    format: u32,
    /// See the [module documentation](self).
    pub search_protocol: bool,
    /// Whether the test was run although fewer than [`WINS_NEEDED`] cells had a confirmed rule
    /// set, so that the bar was out of reach. Only the option `--below-bar` allows that.
    pub below_bar: bool,
    /// The cells won.
    pub wins: usize,
    /// [`WINS_NEEDED`].
    pub wins_needed: usize,
    /// Whether the milestone's bar is met: `wins` is at least `wins_needed`, at the settings of
    /// the design. Without `search_protocol` it never is.
    pub bar_met: bool,
    /// In the order of [`TARGETS`].
    pub contests: Vec<Contest>,
    /// What was run.
    pub plan: HoldoutPlan,
}

impl HoldoutFile {
    /// The result of the test from its settled cells.
    pub fn new(plan: HoldoutPlan, contests: Vec<Contest>) -> HoldoutFile {
        let wins = contests
            .iter()
            .filter(|contest| contest.result == ContestResult::Won)
            .count();
        HoldoutFile {
            kind: "gameofme-evolution-holdout",
            format: FORMAT,
            search_protocol: plan.search_protocol,
            below_bar: plan.challengers() < WINS_NEEDED,
            wins,
            wins_needed: WINS_NEEDED,
            bar_met: plan.search_protocol && wins >= WINS_NEEDED,
            contests,
            plan,
        }
    }
}

/// What decides who wins a cell of the held-out test, as text for the build's fingerprint:
/// [`Contest::settle`] on these figures of three seeds, each against the next, and the numbers of
/// wins and attempts.
pub(super) fn fingerprint(figures: &[Vec<SeedFigures>]) -> String {
    const CAP: f32 = 200.0;
    let mut text = format!("{WINS_NEEDED} wins, {MAX_ATTEMPTS} attempts\n");
    for (at, pair) in figures.windows(2).enumerate() {
        let [mut entry, evolved] = [pair[0].clone(), pair[1].clone()];
        let own = ungated_cell(&evolved).unwrap_or(TARGETS[0].1);
        let target = if at % 4 == 0 { TARGETS[0].1 } else { own };
        if at % 16 == 1 {
            entry[0].standard.group_motion = f64::NAN;
        }
        let evolved = (at % 16 != 2).then_some((evolved, CAP));
        let contest = Contest::settle("", target, (entry, CAP), evolved);
        text.push_str(&format!("{:?}: {:?}\n", contest.bar, contest.result));
    }
    text
}

/// A run that takes part in a comparison.
#[derive(Debug, Clone, Copy)]
pub struct Entrant<'a> {
    /// What to call it: its directory, as it was given.
    pub name: &'a str,
    /// Its directory, by the one path that has no links in it.
    pub dir: &'a Path,
    /// What it found.
    pub history: &'a History,
}

/// Whether these runs can be compared.
///
/// # Errors
///
/// The first reason why not: fewer than two runs, a setting that differs, no generations, the
/// same run twice, or only one strategy.
pub fn check_comparable(entrants: &[Entrant]) -> Result<(), String> {
    let [first, others @ ..] = entrants else {
        return Err("there are no runs to compare".to_owned());
    };
    if others.is_empty() {
        return Err("one run alone cannot be compared".to_owned());
    }
    let ours = &first.history.manifest;
    for other in others {
        let theirs = &other.history.manifest;
        let differences = [
            ("protocol", ours.protocol != theirs.protocol),
            (
                "build fingerprint",
                ours.build_fingerprint != theirs.build_fingerprint,
            ),
            (
                "measure version",
                ours.measure_version != theirs.measure_version,
            ),
            ("population", ours.population != theirs.population),
            (
                "number of generations",
                first.history.generations != other.history.generations,
            ),
        ];
        if let Some((what, _)) = differences.into_iter().find(|(_, differs)| *differs) {
            return Err(format!(
                "{} and {} differ in their {what}, so their scores cannot be compared",
                first.name, other.name
            ));
        }
    }
    if first.history.generations == 0 {
        return Err("the runs have no generations yet".to_owned());
    }
    for (at, one) in entrants.iter().enumerate() {
        if let Some(same) = entrants[..at].iter().find(|other| is_same_run(one, other)) {
            return Err(format!(
                "{} and {} are the same run, which would count twice",
                same.name, one.name
            ));
        }
    }
    if others
        .iter()
        .all(|other| other.history.manifest.strategy == ours.strategy)
    {
        return Err("all runs have the same strategy, so there is nothing to compare".to_owned());
    }
    Ok(())
}

/// Whether two entrants are one directory, or one is a copy of the other. The files of two runs
/// name their manifests, so they are equal only when strategy and seed are too.
fn is_same_run(one: &Entrant, other: &Entrant) -> bool {
    let (a, b) = (one.history, other.history);
    // Every external run with a seed starts with the same generation, before its agent has done
    // anything.
    let is_new = a.manifest.strategy == Strategy::External && a.generations <= 1;
    one.dir == other.dir || (a.run == b.run && a.files == b.files && !is_new)
}

/// One final elite on the comparison seeds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScoredElite {
    /// Its cell in the archive.
    pub archive_cell: Cell,
    /// Which candidate it is.
    pub candidate: CandidateId,
    /// Its cell and quality on these seeds; `None` when it fails a gate.
    pub judged: Option<Judged>,
    /// The first gate it fails.
    pub gate: Option<Gate>,
    /// Whether its mean quality is part of the score: it is the best of its cell.
    pub counted: bool,
    /// The figures of these seeds.
    pub figures: Vec<SeedFigures>,
    /// The text of a rule file.
    pub rules: String,
}

/// The computing a run used.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Compute {
    /// Always `None`: a run's files hold no times, so that they do not depend on the machine's
    /// load. The rest is counted from the recorded figures.
    pub seconds: Option<f64>,
    /// The simulations of the search.
    pub simulations: Simulations,
    /// The steps of all of them together.
    pub steps: u64,
}

/// A run with its score.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunScore {
    /// Its directory, as it was given.
    pub name: String,
    /// The hash of its manifest.
    pub run: String,
    /// Its seed.
    pub seed: u64,
    /// Its strategy.
    pub strategy: Strategy,
    /// The sum of the mean qualities of the elites that count.
    pub score: f64,
    /// The cells filled on the comparison seeds, by the elites that count.
    pub cells: Vec<Cell>,
    /// The cells filled in the archive.
    pub archive_cells: Vec<Cell>,
    /// What the search cost.
    pub compute: Compute,
    /// The places of its generations that were used up without a usable rule set, those without a
    /// file included; 0 for a run that makes its own candidates. For information: neither the
    /// score nor a verdict depends on it.
    pub unusable: u64,
    /// Every final elite, in the order of the archive's cells.
    pub elites: Vec<ScoredElite>,
}

/// Scores a run on the figures of its final elites, in the order of [`Archive::elites`]: the sum
/// of the mean qualities of those that pass every gate, counting the best of each cell. The cell
/// is the one on these seeds. Of two equally good ones the first counts.
pub fn score_run(entrant: Entrant, figures: Vec<Vec<SeedFigures>>) -> RunScore {
    let Entrant { name, history, .. } = entrant;
    let mut elites: Vec<ScoredElite> = history
        .archive
        .elites()
        .zip(figures)
        .map(|((archive_cell, elite), figures)| {
            let result = judge(&figures, elite.candidate.rules.params().max_speed);
            ScoredElite {
                archive_cell,
                candidate: elite.candidate.id,
                judged: result.ok(),
                gate: result.err(),
                counted: false,
                figures,
                rules: elite.candidate.rule_text(),
            }
        })
        .collect();

    // For each cell, the place of its best elite and that elite's mean quality.
    let mut best: BTreeMap<Cell, (usize, f64)> = BTreeMap::new();
    for (at, elite) in elites.iter().enumerate() {
        if let Some(Judged { cell, mean, .. }) = elite.judged
            && best.get(&cell).is_none_or(|(_, so_far)| mean > *so_far)
        {
            best.insert(cell, (at, mean));
        }
    }
    for (at, _) in best.values() {
        elites[*at].counted = true;
    }

    let Manifest {
        seed,
        strategy,
        ref protocol,
        ..
    } = history.manifest;
    let simulations = history.simulations;
    RunScore {
        name: name.to_owned(),
        run: history.run.clone(),
        seed,
        strategy,
        // `Sum` of nothing is -0.
        score: best.values().fold(0.0, |sum, (_, mean)| sum + mean),
        cells: best.keys().copied().collect(),
        archive_cells: history.archive.elites().map(|(cell, _)| cell).collect(),
        compute: Compute {
            seconds: None,
            simulations,
            steps: simulations.standard * protocol.standard.steps
                + simulations.late * protocol.late.steps,
        },
        unusable: history.unusable,
        elites,
    }
}

/// The runs of one strategy.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Arm {
    /// The strategy.
    pub strategy: Strategy,
    /// The scores of its runs, in the order the runs were given.
    pub scores: Vec<f64>,
    /// The lowest of them.
    pub worst: f64,
    /// The highest of them.
    pub best: f64,
    /// For each cell filled on the comparison seeds, by how many of the runs.
    pub cells: BTreeMap<Cell, usize>,
}

/// Two arms against each other.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArmVerdict {
    /// The two strategies.
    pub arms: [Strategy; 2],
    /// The one that won; `None` when no difference was shown.
    pub winner: Option<Strategy>,
    /// The same in words.
    pub verdict: String,
}

impl ArmVerdict {
    /// An arm wins when its worst run beats the other arm's best run; being equal is not enough.
    fn between(a: &Arm, b: &Arm) -> ArmVerdict {
        let winner = if a.worst > b.best {
            Some(a.strategy)
        } else if b.worst > a.best {
            Some(b.strategy)
        } else {
            None
        };
        ArmVerdict {
            arms: [a.strategy, b.strategy],
            winner,
            verdict: match winner {
                Some(strategy) => format!("{} wins", strategy.name()),
                None => "no difference shown".to_owned(),
            },
        }
    }
}

/// The contents of comparison.json.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ComparisonFile {
    kind: &'static str,
    format: u32,
    /// See the [module documentation](self).
    pub search_protocol: bool,
    /// The version of the gates, the cells and the quality.
    pub measure_version: u32,
    /// The build of the runs and of the comparison.
    pub build_fingerprint: String,
    /// The generations of each run.
    pub generations: u32,
    /// The candidates in each generation.
    pub population: usize,
    /// How the elites were simulated.
    pub protocol: Protocol,
    /// Whether this is the comparison of the design. If not, there are scores and no verdicts:
    /// with fewer or shorter runs, or other seeds, luck could easily make a winner.
    pub design_comparison: bool,
    /// Why it is not. Empty when it is.
    pub not_the_design: Vec<String>,
    /// Every two arms; none when `design_comparison` is false.
    pub verdicts: Vec<ArmVerdict>,
    /// The strategies there are runs of.
    pub arms: Vec<Arm>,
    /// In the order they were given.
    pub runs: Vec<RunScore>,
}

impl ComparisonFile {
    /// Compares scored runs. `like` is the manifest of any of them and `generations` their
    /// length; see [`check_comparable`].
    pub fn new(
        like: &Manifest,
        generations: u32,
        protocol: Protocol,
        runs: Vec<RunScore>,
    ) -> ComparisonFile {
        let arms: Vec<Arm> = Strategy::ALL
            .into_iter()
            .filter_map(|strategy| {
                let ours = || runs.iter().filter(|run| run.strategy == strategy);
                let scores: Vec<f64> = ours().map(|run| run.score).collect();
                let mut cells = BTreeMap::new();
                for cell in ours().flat_map(|run| &run.cells) {
                    *cells.entry(*cell).or_default() += 1;
                }
                Some(Arm {
                    strategy,
                    worst: scores.iter().copied().reduce(f64::min)?,
                    best: scores.iter().copied().reduce(f64::max)?,
                    scores,
                    cells,
                })
            })
            .collect();
        let search_protocol = is_search_protocol(like, &protocol, COMPARISON_SEEDS);
        let not_the_design =
            differences_from_the_design(like, generations, search_protocol, &arms, &runs);
        let verdicts = arms
            .iter()
            .enumerate()
            .filter(|_| not_the_design.is_empty())
            .flat_map(|(at, a)| arms[at + 1..].iter().map(|b| ArmVerdict::between(a, b)))
            .collect();
        ComparisonFile {
            kind: "gameofme-evolution-comparison",
            format: FORMAT,
            search_protocol,
            measure_version: like.measure_version,
            build_fingerprint: like.build_fingerprint.clone(),
            generations,
            population: like.population,
            protocol,
            design_comparison: not_the_design.is_empty(),
            not_the_design,
            verdicts,
            arms,
            runs,
        }
    }
}

/// Everything in which a comparison is not the one of the design (section 6), in words.
fn differences_from_the_design(
    like: &Manifest,
    generations: u32,
    search_protocol: bool,
    arms: &[Arm],
    runs: &[RunScore],
) -> Vec<String> {
    let mut reasons = Vec::new();
    if !search_protocol {
        reasons.push("the seeds or settings of the simulations are not those of the design".into());
    }
    if generations != COMPARED_GENERATIONS || like.population != COMPARED_POPULATION {
        reasons.push(format!(
            "the runs have {generations} generations of {}, not {COMPARED_GENERATIONS} of \
             {COMPARED_POPULATION}",
            like.population
        ));
    }
    let seeds_of = |arm: &Arm| -> Vec<u64> {
        let ours = runs.iter().filter(|run| run.strategy == arm.strategy);
        let mut seeds: Vec<u64> = ours.map(|run| run.seed).collect();
        seeds.sort_unstable();
        seeds
    };
    for arm in arms {
        let (name, count) = (arm.strategy.name(), arm.scores.len());
        if count != RUNS_PER_ARM {
            reasons.push(format!(
                "there are {count} runs of {name}, not {RUNS_PER_ARM}"
            ));
        }
        let mut seeds = seeds_of(arm);
        seeds.dedup();
        if seeds.len() != count {
            reasons.push(format!("two runs of {name} have the same run seed"));
        }
    }
    if arms
        .windows(2)
        .any(|two| seeds_of(&two[0]) != seeds_of(&two[1]))
    {
        reasons.push("the strategies were not run with the same run seeds".to_owned());
    }
    reasons
}

#[cfg(test)]
mod tests {
    use super::super::archive::{Candidate, Evaluated, Operator, Verdict};
    use super::super::measure::{Run, Window};
    use super::super::store::testing::small;
    use super::*;
    use gameofme_sim::{Params, RuleSet};
    use std::convert::Infallible;

    const CAP: f32 = 200.0;
    const S1C1: Cell = cell(1, 1);
    const S2C1: Cell = cell(2, 1);
    const S3C3: Cell = cell(3, 3);

    /// Figures of three seeds that pass every gate in `cell`, with these qualities.
    fn figures(cell: Cell, qualities: [f64; 3]) -> Vec<SeedFigures> {
        let window = |group_motion| Window {
            mean_speed: [10.0, 20.0, 40.0, 80.0][usize::from(cell.speed)],
            at_speed_cap: 0.0,
            clustered_fraction: [0.2, 0.4, 0.6, 0.9][usize::from(cell.clustered)],
            cluster_count: 20.0,
            largest_cluster_fraction: 0.1,
            group_motion,
        };
        (1..)
            .zip(qualities)
            .map(|(seed, quality)| SeedFigures {
                seed,
                standard: window(quality),
                late: Some(window(quality)),
            })
            .collect()
    }

    /// The same, but with one big cluster in the late run of the last seed.
    fn clumped(cell: Cell, qualities: [f64; 3]) -> Vec<SeedFigures> {
        let mut figures = figures(cell, qualities);
        figures[2].late.as_mut().unwrap().largest_cluster_fraction = 0.9;
        figures
    }

    const CLUMPED: Gate = Gate::OneClump {
        seed: 3,
        run: Run::Late,
    };

    fn id(index: usize) -> CandidateId {
        CandidateId {
            generation: 1,
            index,
        }
    }

    /// An archive into which these were inserted, with their index as the candidate's.
    fn archive(elites: &[(Cell, f64)]) -> Archive {
        let mut archive = Archive::new();
        for (index, &(cell, lowest)) in elites.iter().enumerate() {
            archive.insert(&Evaluated {
                candidate: Candidate {
                    id: id(index),
                    operator: Operator::Founder,
                    parents: Vec::new(),
                    rules: RuleSet::new(2, vec![0.01 * index as f32; 4], Params::default())
                        .unwrap(),
                },
                figures: Vec::new(),
                verdict: Verdict::Judged(Judged {
                    cell,
                    lowest,
                    mean: lowest,
                }),
            });
        }
        archive
    }

    fn history(strategy: Strategy, seed: u64, elites: &[(Cell, f64)]) -> History {
        History {
            run: format!("{strategy:?} {seed}"),
            files: (1..=4)
                .map(|at| format!("{strategy:?} {seed} {at}"))
                .collect(),
            manifest: Manifest::new(seed, strategy, 5, small()).unwrap(),
            generations: 4,
            archive: archive(elites),
            last: Vec::new(),
            proposals: Vec::new(),
            simulations: Simulations {
                standard: 10,
                late: 3,
            },
            unusable: 0,
        }
    }

    /// Confirms with these figures by candidate. Returns the cells, and which candidates each
    /// call asked for.
    fn confirm_on(
        archive: &Archive,
        figures: impl Fn(usize) -> Vec<SeedFigures>,
    ) -> (Vec<CellConfirmation>, Vec<Vec<usize>>) {
        let mut calls = Vec::new();
        let cells = confirm(archive, |elites| {
            let asked: Vec<usize> = elites.iter().map(|e| e.candidate.id.index).collect();
            let all = asked.iter().map(|&index| figures(index)).collect();
            calls.push(asked);
            Ok::<_, Infallible>(all)
        });
        (cells.unwrap(), calls)
    }

    #[test]
    fn a_failed_elite_gives_way_to_the_one_before_it_three_times_at_most() {
        // Three cells: the first is confirmed at once, the second at the third attempt, and the
        // last would be at the fourth.
        let archive = archive(&[
            (S1C1, 0.1),
            (S2C1, 0.1),
            (S2C1, 0.2),
            (S2C1, 0.3),
            (S3C3, 0.1),
            (S3C3, 0.2),
            (S3C3, 0.3),
            (S3C3, 0.4),
        ]);
        let (cells, calls) = confirm_on(&archive, |index| match index {
            0 => figures(S1C1, [0.3, 0.2, 0.4]),
            1 => figures(S2C1, [0.1; 3]),
            2 => figures(S1C1, [0.5; 3]),
            3 => clumped(S2C1, [0.5; 3]),
            4 => figures(S3C3, [0.5; 3]),
            _ => clumped(S3C3, [0.5; 3]),
        });
        assert_eq!(calls, [vec![0, 3, 7], vec![2, 6], vec![1, 5]]);

        let results = |at: usize| -> Vec<AttemptResult> {
            cells[at].attempts.iter().map(|a| a.result).collect()
        };
        let judged = |cell, lowest, mean| Judged { cell, lowest, mean };
        assert!(matches!(
            results(0)[..],
            [AttemptResult::Confirmed(Judged { cell: S1C1, lowest, .. })] if lowest == 0.2
        ));
        assert_eq!(
            results(1),
            [
                AttemptResult::Rejected { gate: CLUMPED },
                AttemptResult::LeftCell(judged(S1C1, 0.5, 0.5)),
                AttemptResult::Confirmed(judged(S2C1, 0.1, 0.1)),
            ]
        );
        assert_eq!(results(2), [AttemptResult::Rejected { gate: CLUMPED }; 3]);
        let winners: Vec<Option<CandidateId>> = cells
            .iter()
            .map(|cell| cell.winner().map(|attempt| attempt.candidate))
            .collect();
        assert_eq!(winners, [Some(id(0)), Some(id(1)), None]);
        // What the search thought of it is kept beside it.
        assert_eq!(cells[1].attempts[0].selection.lowest, 0.3);
    }

    #[test]
    fn a_cell_with_fewer_elites_ends_empty_while_the_others_go_on() {
        let archive = archive(&[(S1C1, 0.1), (S2C1, 0.1), (S2C1, 0.2)]);
        let (cells, calls) = confirm_on(&archive, |index| match index {
            1 => figures(S2C1, [0.1; 3]),
            _ => clumped(S1C1, [0.1; 3]),
        });
        assert_eq!(calls, [vec![0, 2], vec![1]]);
        assert_eq!((cells[0].confirmed, cells[0].attempts.len()), (false, 1));
        assert_eq!((cells[1].confirmed, cells[1].attempts.len()), (true, 2));
    }

    #[test]
    fn an_empty_archive_needs_no_simulation() {
        let (cells, calls) = confirm_on(&Archive::new(), |_| panic!("nothing to measure"));
        assert!(cells.is_empty() && calls.is_empty());
    }

    #[test]
    fn a_confirmation_is_read_back_only_by_its_own_run_and_unchanged() {
        let ours = history(
            Strategy::Evolve,
            1,
            &[(S1C1, 0.1), (S2C1, 0.1), (S2C1, 0.2)],
        );
        let protocol = protocol_on(&ours.manifest, &[1, 2, 3]);
        let file = ConfirmFile::make("run", &ours, &protocol, |elites| {
            Ok::<_, Infallible>(
                elites
                    .iter()
                    .map(|elite| match elite.candidate.id.index {
                        2 => clumped(S2C1, [0.5; 3]),
                        1 => figures(S2C1, [0.4; 3]),
                        _ => figures(S1C1, [0.3; 3]),
                    })
                    .collect(),
            )
        })
        .unwrap();
        assert!(!file.search_protocol);
        let text = render(&file);
        let read = |text: &str| ConfirmFile::read(text, "run", &ours, &protocol);
        assert_eq!(read(&text), Ok(file.clone()));
        let best = file.confirmed(S2C1).unwrap();
        assert_eq!(best.candidate, id(1));
        assert_eq!(file.confirmed(S3C3), None);

        for (from, to, needle) in [
            // A verdict, a figure that changes one, one that changes a quality, a rule set.
            ("\"confirmed\": true", "\"confirmed\": false", "follow"),
            ("0.9", "0.1", "follow"),
            ("\"group_motion\": 0.3", "\"group_motion\": 0.2", "follow"),
            ("r_peak = 50.0", "r_peak = 51.0", "follow"),
            ("\"seed\": 1,", "\"seed\": 4,", "not those of every seed"),
            ("\"kind\": \"gameofme", "\"kind\": \"other", "it is 'other"),
            ("\"format\": 1", "\"format\": 2", "of format 2"),
            ("\"run\"", "\"walk\"", "unknown field"),
            ("\"run\": \"run\"", "\"run\": \"x\"", "another run"),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{from}");
            let reason = read(&changed).unwrap_err();
            assert!(reason.contains(needle), "{to}: {reason}");
        }

        let mut longer = ours.clone();
        longer.generations += 1;
        let refused = ConfirmFile::read(&text, "run", &longer, &protocol).unwrap_err();
        assert!(refused.contains("had 4 generations, and now it has 5"));
        let other = protocol_on(&ours.manifest, &[1, 2, 4]);
        assert!(ConfirmFile::read(&text, "run", &ours, &other).is_err());
        let more = [(S1C1, 0.1), (S2C1, 0.1), (S2C1, 0.2), (S3C3, 0.1)];
        let grown = history(Strategy::Evolve, 1, &more);
        let refused = ConfirmFile::read(&text, "run", &grown, &protocol).unwrap_err();
        assert!(refused.contains("should have been tried"), "{refused}");
    }

    fn settle(library: Vec<SeedFigures>, evolved: Option<Vec<SeedFigures>>) -> Contest {
        Contest::settle(
            "boil",
            S2C1,
            (library, CAP),
            evolved.map(|figures| (figures, CAP)),
        )
    }

    #[test]
    fn a_win_needs_every_condition() {
        // The bar is the mean, 0.25; the entry's best seed, 0.375, does not matter.
        let entry = || figures(S2C1, [0.125, 0.25, 0.375]);
        let result = |evolved| settle(entry(), evolved).result;
        let above = [0.2501, 0.5, 0.5];
        assert_eq!(settle(entry(), None).bar, Some(0.25));

        assert_eq!(result(Some(figures(S2C1, above))), ContestResult::Won);
        assert_eq!(result(None), ContestResult::NoChallenger);
        assert_eq!(
            result(Some(clumped(S2C1, above))),
            ContestResult::Rejected { gate: CLUMPED }
        );
        assert_eq!(
            result(Some(figures(S1C1, above))),
            ContestResult::WrongCell { cell: S1C1 }
        );
        // The lowest seed counts, not the mean, and being equal is not above.
        for lowest in [0.2499, 0.25] {
            assert_eq!(
                result(Some(figures(S2C1, [lowest, 0.9, 0.9]))),
                ContestResult::NotAbove { lowest, bar: 0.25 }
            );
        }
    }

    #[test]
    fn an_entry_that_fails_a_gate_or_leaves_its_cell_still_sets_the_bar() {
        let won = figures(S2C1, [0.3; 3]);
        let lost = figures(S2C1, [0.2; 3]);
        let mut in_no_cell = figures(S2C1, [0.25; 3]);
        for figures in &mut in_no_cell {
            figures.standard.mean_speed = 1.0;
        }
        let run = Run::Standard;
        for (entry, gate, cell) in [
            (clumped(S2C1, [0.25; 3]), Some(CLUMPED), Some(S2C1)),
            (figures(S3C3, [0.25; 3]), None, Some(S3C3)),
            (in_no_cell, Some(Gate::Frozen { seed: 1, run }), None),
        ] {
            let contest = settle(entry.clone(), Some(won.clone()));
            assert_eq!(contest.bar, Some(0.25));
            assert_eq!((contest.library.gate, contest.library.cell), (gate, cell));
            assert_eq!((contest.target, contest.result), (S2C1, ContestResult::Won));
            assert!(matches!(
                settle(entry, Some(lost.clone())).result,
                ContestResult::NotAbove { .. }
            ));
        }

        // Figures that are no measurement set no bar, and then nobody wins.
        let mut broken = figures(S2C1, [0.0; 3]);
        broken[1].standard.group_motion = f64::NAN;
        let contest = settle(broken, Some(won));
        assert_eq!((contest.bar, contest.result), (None, ContestResult::NoBar));
    }

    /// The plan of a run without elites, on these seeds.
    fn plan_on(ours: &History, confirm_seeds: &[u64], holdout_seeds: &[u64]) -> HoldoutPlan {
        let protocol = protocol_on(&ours.manifest, confirm_seeds);
        let confirmed = ConfirmFile::make(&ours.run, ours, &protocol, |_| {
            Err::<Vec<_>, _>("no elites, so no call")
        })
        .unwrap();
        let entries = TARGETS.map(|(name, _)| Entry {
            name: name.to_owned(),
            rules: "text".to_owned(),
        });
        let protocol = protocol_on(&ours.manifest, holdout_seeds);
        HoldoutPlan::new(ours, &confirmed, "hash".into(), entries.into(), protocol)
    }

    #[test]
    fn three_wins_of_four_meet_the_bar_at_the_settings_of_the_design_only() {
        let mut ours = history(Strategy::Evolve, 1, &[]);
        let small_plan = plan_on(&ours, &[1, 2, 3], &[1, 2, 3]);
        ours.manifest.protocol = Protocol::selection();
        let [confirm, holdout] = [CONFIRM_SEEDS, HOLDOUT_SEEDS].map(Vec::from_iter);
        let plan = plan_on(&ours, &confirm, &holdout);
        assert!(plan.search_protocol && !small_plan.search_protocol);
        // Either set of seeds alone is not enough.
        assert!(!plan_on(&ours, &confirm, &[1]).search_protocol);
        assert!(!plan_on(&ours, &[1], &holdout).search_protocol);
        for (wins, met) in [(0, false), (2, false), (3, true), (4, true)] {
            let contests: Vec<Contest> = TARGETS
                .into_iter()
                .enumerate()
                .map(|(at, (entry, target))| {
                    let quality = if at < wins { 0.3 } else { 0.1 };
                    let entry_figures = (figures(target, [0.2; 3]), CAP);
                    let evolved = Some((figures(target, [quality; 3]), CAP));
                    Contest::settle(entry, target, entry_figures, evolved)
                })
                .collect();
            let file = HoldoutFile::new(plan.clone(), contests.clone());
            assert_eq!((file.wins, file.bar_met), (wins, met));
            let file = HoldoutFile::new(small_plan.clone(), contests);
            assert_eq!((file.wins, file.bar_met), (wins, false));
        }
    }

    #[test]
    fn a_marker_is_for_one_run_one_plan_and_its_seeds() {
        let ours = history(Strategy::Evolve, 1, &[]);
        let plan = plan_on(&ours, &[1], &[1, 2]);
        let marker = HoldoutMarker::new(&plan);
        assert_eq!((&marker.seeds, &marker.run), (&vec![1, 2], &ours.run));
        assert_eq!(marker.plan, hash_of(&render(&plan)));
        let text = render(&marker);
        assert_eq!(marker.check(&text), Ok(()));

        let theirs = history(Strategy::Evolve, 2, &[]);
        for other in [
            plan_on(&theirs, &[1], &[1, 2]),
            plan_on(&ours, &[1], &[1, 3]),
        ] {
            let reason = HoldoutMarker::new(&other).check(&text).unwrap_err();
            assert!(
                reason.contains(&format!(
                    "spent on run {} with plan {}",
                    ours.run, marker.plan
                )),
                "{reason}"
            );
        }
        for damaged in ["", "{ \"half"] {
            let reason = marker.check(damaged).unwrap_err();
            assert!(reason.contains("cannot be read"), "{reason}");
        }
    }

    #[test]
    fn the_pinned_entries_are_those_in_the_library() {
        let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules");
        let found = TARGETS.map(|(name, _)| {
            hash_of(&std::fs::read_to_string(library.join(format!("{name}.toml"))).unwrap())
        });
        assert_eq!(found, TARGET_HASHES);
    }

    #[test]
    fn the_targets_and_seeds_are_those_of_the_design() {
        let targets = TARGETS.map(|(name, cell)| format!("{name} {cell}"));
        assert_eq!(
            targets,
            ["chasers s2c0", "herds s2c2", "drifters s0c0", "boil s2c1"]
        );
        assert_eq!(CONFIRM_SEEDS, 5001..=5016);
        assert_eq!(HOLDOUT_SEEDS, 6001..=6016);
        assert_eq!(COMPARISON_SEEDS, 6101..=6108);

        // Only the whole of the design's settings counts as such.
        let mut manifest = history(Strategy::Evolve, 1, &[]).manifest;
        let on_design_seeds = |manifest: &Manifest| {
            let seeds: Vec<u64> = HOLDOUT_SEEDS.collect();
            is_search_protocol(manifest, &protocol_on(manifest, &seeds), HOLDOUT_SEEDS)
        };
        assert!(!on_design_seeds(&manifest));
        manifest.protocol = Protocol::selection();
        assert!(on_design_seeds(&manifest));
        let fewer = protocol_on(&manifest, &[6001]);
        assert!(!is_search_protocol(&manifest, &fewer, HOLDOUT_SEEDS));
    }

    fn entrant(history: &History) -> Entrant<'_> {
        Entrant {
            name: "run",
            dir: Path::new("run"),
            history,
        }
    }

    #[test]
    fn a_score_adds_the_best_accepted_elite_of_each_cell_on_these_seeds() {
        let cells = [cell(0, 0), cell(0, 1), S1C1, S2C1, S3C3];
        let ours = history(Strategy::Evolve, 1, &cells.map(|cell| (cell, 0.9)));
        let run = score_run(
            entrant(&ours),
            vec![
                figures(S1C1, [0.25; 3]),
                // The best of s1c1: by its mean, though not by its lowest seed.
                figures(S1C1, [0.0, 0.5, 1.0]),
                figures(S1C1, [0.5; 3]),
                clumped(S2C1, [1.0; 3]),
                figures(S3C3, [0.125; 3]),
            ],
        );
        assert_eq!(run.score, 0.625);
        assert_eq!(run.cells, [S1C1, S3C3]);
        assert_eq!(run.archive_cells, cells);
        let counted: Vec<bool> = run.elites.iter().map(|elite| elite.counted).collect();
        assert_eq!(counted, [false, true, false, false, true]);
        assert_eq!(run.elites[3].gate, Some(CLUMPED));
        assert_eq!(run.compute.seconds, None);
        // 10 standard and 3 late runs of the small protocol.
        assert_eq!(run.compute.steps, 10 * 400 + 3 * 600);

        let empty = history(Strategy::Random, 1, &[]);
        assert_eq!(
            score_run(entrant(&empty), vec![]).score.to_bits(),
            0f64.to_bits()
        );
    }

    /// The comparison of made-up runs at the settings of the design, each given as its strategy,
    /// its seed and its score, which must be at most 1. `change` alters what the runs share.
    fn compared(
        runs: &[(Strategy, u64, f64)],
        change: impl FnOnce(&mut Manifest, &mut u32, &mut Vec<u64>),
    ) -> ComparisonFile {
        let mut manifest = history(Strategy::Evolve, 1, &[]).manifest;
        manifest.protocol = Protocol::selection();
        manifest.population = COMPARED_POPULATION;
        let mut generations = COMPARED_GENERATIONS;
        let mut seeds = COMPARISON_SEEDS.collect();
        change(&mut manifest, &mut generations, &mut seeds);
        let runs = runs
            .iter()
            .map(|&(strategy, seed, quality)| {
                let history = history(strategy, seed, &[(S1C1, 0.1)]);
                score_run(entrant(&history), vec![figures(S1C1, [quality; 3])])
            })
            .collect();
        let protocol = protocol_on(&manifest, &seeds);
        ComparisonFile::new(&manifest, generations, protocol, runs)
    }

    /// Three runs on seeds 1 to 3.
    fn arm(strategy: Strategy, scores: [f64; 3]) -> Vec<(Strategy, u64, f64)> {
        (1..)
            .zip(scores)
            .map(|(seed, score)| (strategy, seed, score))
            .collect()
    }

    #[test]
    fn an_arm_wins_only_when_its_worst_run_beats_the_best_of_the_other() {
        use Strategy::{Evolve, External, Random};
        let runs = [
            arm(Evolve, [0.5, 0.375, 0.5]),
            arm(Random, [0.25, 0.125, 0.25]),
            arm(External, [0.375, 0.875, 0.5]),
        ]
        .concat();
        let file = compared(&runs, |_, _, _| {});
        assert!(file.design_comparison && file.search_protocol);
        assert_eq!(file.not_the_design, [""; 0]);
        let verdicts: Vec<_> = file
            .verdicts
            .iter()
            .map(|v| (v.arms, v.winner, v.verdict.as_str()))
            .collect();
        assert_eq!(
            verdicts,
            [
                ([Evolve, Random], Some(Evolve), "evolve wins"),
                ([Evolve, External], None, "no difference shown"),
                ([Random, External], Some(External), "external wins"),
            ]
        );
        assert_eq!((file.arms[0].worst, file.arms[0].best), (0.375, 0.5));
        assert_eq!(file.arms[0].cells, [(S1C1, 3)].into());

        // Equal is not better, and an arm without runs is not there.
        let runs = [arm(Evolve, [0.5; 3]), arm(Random, [0.5, 0.25, 0.25])].concat();
        let file = compared(&runs, |_, _, _| {});
        assert_eq!(file.arms.len(), 2);
        assert_eq!(file.verdicts.len(), 1);
        assert_eq!(file.verdicts[0].winner, None);
    }

    #[test]
    fn only_the_comparison_of_the_design_has_a_verdict() {
        use Strategy::{Evolve, Random};
        let whole = [arm(Evolve, [0.9; 3]), arm(Random, [0.1; 3])].concat();
        let reasons = |file: ComparisonFile, runs: usize| {
            assert!(!file.design_comparison);
            assert_eq!(file.verdicts, []);
            // The scores are there all the same.
            assert_eq!(file.runs.len(), runs);
            assert_eq!(file.arms[0].best, 0.9);
            file.not_the_design
        };

        type Change = fn(&mut Manifest, &mut u32, &mut Vec<u64>);
        let changes: [(&str, Change); 5] = [
            ("9 generations of 24", |_, generations, _| *generations = 9),
            ("11 generations of 24", |_, generations, _| {
                *generations = 11
            }),
            ("10 generations of 23", |manifest, _, _| {
                manifest.population = 23
            }),
            ("not those of the design", |manifest, _, _| {
                manifest.protocol.particles = 999
            }),
            ("not those of the design", |_, _, seeds| seeds.truncate(7)),
        ];
        for (needle, change) in changes {
            let found = reasons(compared(&whole, change), 6);
            assert!(found.len() == 1 && found[0].contains(needle), "{found:?}");
        }

        let mut other_seed = whole.clone();
        other_seed[5].1 = 4;
        let mut repeated = whole.clone();
        repeated[2].1 = 1;
        repeated[5].1 = 1;
        let mut four = whole.clone();
        four.extend([(Evolve, 4, 0.9), (Random, 4, 0.1)]);
        for (runs, expected) in [
            (
                &whole[..5],
                &["there are 2 runs of random", "the same run seeds"][..],
            ),
            (&other_seed, &["the same run seeds"]),
            (
                &repeated,
                &["of evolve have the same", "of random have the same"],
            ),
            (&four, &["4 runs of evolve", "4 runs of random"]),
        ] {
            let found = reasons(compared(runs, |_, _, _| {}), runs.len());
            assert_eq!(found.len(), expected.len(), "{found:?}");
            for (found, needle) in found.iter().zip(expected) {
                assert!(found.contains(needle), "{found}");
            }
        }
    }

    #[test]
    fn runs_that_differ_are_not_compared() {
        let ours = history(Strategy::Evolve, 1, &[(S1C1, 0.1)]);
        let theirs = history(Strategy::Random, 1, &[(S1C1, 0.1)]);
        let check_in = |dirs: &[&str], runs: &[&History]| {
            let entrants: Vec<Entrant> = dirs
                .iter()
                .zip(runs)
                .map(|(dir, history)| Entrant {
                    dir: Path::new(dir),
                    ..entrant(history)
                })
                .collect();
            check_comparable(&entrants)
        };
        // Each in its own directory.
        let check = |runs: &[&History]| check_in(&["a", "b", "c"][..runs.len()], runs);
        assert_eq!(check(&[&ours, &theirs]), Ok(()));

        type Change = fn(&mut History);
        let changes: [(&str, Change); 5] = [
            ("their protocol", |h| h.manifest.protocol.particles += 1),
            ("build fingerprint", |h| {
                h.manifest.build_fingerprint.clear()
            }),
            ("measure version", |h| h.manifest.measure_version += 1),
            ("population", |h| h.manifest.population += 1),
            ("number of generations", |h| h.generations += 1),
        ];
        for (needle, change) in changes {
            let mut other = theirs.clone();
            change(&mut other);
            let reason = check(&[&ours, &theirs, &other]).unwrap_err();
            assert!(reason.contains(needle), "{reason}");
        }

        let mut empty = [ours.clone(), theirs.clone()];
        empty.iter_mut().for_each(|h| h.generations = 0);
        for (runs, needle) in [
            (vec![], "no runs"),
            (vec![&ours], "one run alone"),
            (vec![&ours, &theirs, &ours], "the same run"),
            (vec![&empty[0], &empty[1]], "no generations"),
        ] {
            let reason = check(&runs).unwrap_err();
            assert!(reason.contains(needle), "{reason}");
        }
        let second = history(Strategy::Evolve, 2, &[(S1C1, 0.1)]);
        assert!(
            check(&[&ours, &second])
                .unwrap_err()
                .contains("same strategy")
        );

        // Two agents may start from the same founders and end with the same archive, but the
        // candidates they wrote are in their files.
        let agent = history(Strategy::External, 1, &[(S1C1, 0.1)]);
        let mut second = agent.clone();
        second.files[3].push('x');
        assert_eq!(second.archive, agent.archive);
        assert_eq!(check(&[&ours, &agent, &second]), Ok(()));
        assert!(
            check(&[&ours, &agent, &agent])
                .unwrap_err()
                .contains("same run")
        );
        let same_place = check_in(&["a", "b", "b"], &[&ours, &agent, &second]);
        assert!(same_place.unwrap_err().contains("the same run"));
        // Before the agents have written anything the files are equal too.
        let mut new = [ours, agent.clone(), agent];
        for history in &mut new {
            history.generations = 1;
            history.files.truncate(1);
        }
        assert_eq!(check(&[&new[0], &new[1], &new[2]]), Ok(()));
    }

    #[test]
    fn a_plan_names_what_differs_from_a_stored_one() {
        let ours = history(Strategy::Evolve, 1, &[]);
        let protocol = protocol_on(&ours.manifest, &[1]);
        let confirmed = ConfirmFile::make("run", &ours, &protocol, |_| Err::<Vec<_>, _>(()));
        let confirmed = confirmed.unwrap();
        let plan = |rules: &str, hash: &str| {
            let entries = TARGETS.map(|(name, _)| Entry {
                name: name.to_owned(),
                rules: rules.to_owned(),
            });
            HoldoutPlan::new(
                &ours,
                &confirmed,
                hash.into(),
                entries.into(),
                protocol.clone(),
            )
        };
        let stored = render(&plan("a", "x"));
        assert!(plan("a", "x").differences(&stored).is_empty());
        assert_eq!(plan("b", "x").differences(&stored), ["pairings"]);
        let both = plan("b", "y").differences(&stored);
        assert_eq!(both, ["confirmation", "pairings"]);
        assert_eq!(
            plan("a", "x").differences(stored.trim_end()),
            ["the layout of the file"]
        );
        assert!(!plan("a", "x").differences("{ half").is_empty());
    }
}
