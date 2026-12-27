//! A run of the search on disk (design sections 5.2 and 5.3).
//!
//! ```text
//! <run>/manifest.json                what the run is: see [`Manifest`]
//! <run>/generations/0001.json ...    every candidate of a generation, with its outcome
//! ```
//!
//! The files that judge a finished run (`confirm.json` and so on) are described in
//! [`judge`](super::judge); they are written by the same rules. A run that has one of
//! [`JUDGEMENTS`] is closed: [`Store::advance`] adds no generation to it.
//!
//! The generation files are the only checkpoint. [`Store::open`] rebuilds the archive from them
//! and checks everything in them that can be known without repeating their simulations: that the
//! candidates are the ones this build proposes, that each verdict follows from the recorded
//! figures and each outcome from the archive, and that the file is written exactly as this build
//! writes it. The figures themselves are taken as recorded. In an external run nobody can say what
//! would be proposed after generation 1, so there the candidates must be the ones that the
//! recorded texts of the proposals give. Anything unexpected is an error; a
//! damaged run is never repaired or started over.
//!
//! Neither kind of file holds a time, a number of jobs or the number of generations asked for,
//! so a run that was stopped and resumed has the same bytes as one that was not.
//!
//! # Writing
//!
//! A file is written under a temporary name (`.tmp-...`), synced, and hard-linked to its final
//! name, which fails if that name exists; then the directory is synced. So a file under its final
//! name is complete and is never replaced, whatever is killed and however many processes work on
//! the directory. A temporary file left by a killed process is ignored, and not deleted: it could
//! belong to a process that is still running.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread;

use gameofme_sim::Rng;
use serde::{Deserialize, Serialize};

use super::archive::{
    Archive, Candidate, CandidateId, EvaluateError, Evaluated, Length, Operator, Outcome, Panic,
    Protocol, Strategy, Verdict, Watch, all_panicked, evaluate_watched, measure_ungated, propose,
    rejudge,
};
use super::genome::{founder, mutate};
use super::judge::{self, COMPARED_GENERATIONS};
use super::measure::{Cell, Judged, MEASURE_VERSION, SeedFigures, Window};
use super::proposal::Proposal;

/// The version of the manifest and the generation files.
pub const STORE_FORMAT: u32 = 1;
/// The most candidates a generation may have.
pub const MAX_POPULATION: usize = 10_000;
/// The most generations a run may have: what four digits can name.
pub const MAX_GENERATIONS: u32 = 9_999;

/// What the manifest's `kind` says.
const KIND: &str = "gameofme-evolution";
const MANIFEST: &str = "manifest.json";
const GENERATIONS: &str = "generations";

/// What `confirm` found.
pub(super) const CONFIRMATION: &str = "confirm.json";
/// What the held-out test runs.
pub(super) const HOLDOUT_PLAN: &str = "holdout-started.json";
/// What the held-out test found.
pub(super) const HOLDOUT: &str = "holdout.json";
/// The files that close a run: they are about the archive as it was when they were made.
const JUDGEMENTS: [&str; 3] = [CONFIRMATION, HOLDOUT_PLAN, HOLDOUT];

/// What a run is. Everything in it is fixed for the life of the run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    kind: String,
    /// [`STORE_FORMAT`] of the build that started the run.
    pub format: u32,
    /// [`MEASURE_VERSION`] of the build that started the run.
    pub measure_version: u32,
    /// [`build_fingerprint`] of the build that started the run.
    pub build_fingerprint: String,
    /// The run's seed, from which every candidate is derived. It is not a seed of a simulation.
    pub seed: u64,
    /// Who writes the candidates.
    pub strategy: Strategy,
    /// Candidates per generation.
    pub population: usize,
    /// How they are simulated.
    pub protocol: Protocol,
}

impl Manifest {
    /// The manifest of a new run of this build.
    ///
    /// # Errors
    ///
    /// [`StoreError::Settings`] when the population is 0 or above [`MAX_POPULATION`] or the
    /// runner refuses the protocol; [`StoreError::Evaluate`] when [`build_fingerprint`] fails.
    pub fn new(
        seed: u64,
        strategy: Strategy,
        population: usize,
        protocol: Protocol,
    ) -> Result<Manifest, StoreError> {
        let mut manifest = Manifest {
            kind: KIND.to_owned(),
            format: STORE_FORMAT,
            measure_version: MEASURE_VERSION,
            build_fingerprint: String::new(),
            seed,
            strategy,
            population,
            protocol,
        };
        manifest.check_settings()?;
        manifest.build_fingerprint = build_fingerprint().map_err(StoreError::Evaluate)?;
        Ok(manifest)
    }

    fn check_settings(&self) -> Result<(), StoreError> {
        if !(1..=MAX_POPULATION).contains(&self.population) {
            return Err(StoreError::Settings(format!(
                "the population is {}; it must be from 1 to {MAX_POPULATION}",
                self.population
            )));
        }
        self.protocol
            .validate()
            .map_err(|error| StoreError::Settings(error.to_string()))
    }

    /// Reads a manifest and checks that this build understands the run.
    fn read(path: &Path) -> Result<(Manifest, String), StoreError> {
        /// The part that is the same in every format.
        #[derive(Deserialize)]
        struct Header {
            kind: String,
            format: u32,
        }
        let text = match fs::read_to_string(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(match path.parent() {
                    Some(dir) if is_unfinished_start(dir) => StoreError::UnfinishedStart {
                        path: dir.to_owned(),
                    },
                    _ => StoreError::NoManifest {
                        path: path.to_owned(),
                    },
                });
            }
            text => text.map_err(|error| StoreError::io("read", path, &error))?,
        };
        let corrupt = |reason| StoreError::corrupt(path, reason);
        let header: Header =
            serde_json::from_str(&text).map_err(|error| corrupt(error.to_string()))?;
        if header.kind != KIND {
            return Err(corrupt(format!(
                "its kind is '{}', not '{KIND}'",
                header.kind
            )));
        }
        if header.format != STORE_FORMAT {
            return Err(StoreError::Format {
                recorded: header.format,
            });
        }
        let manifest: Manifest =
            serde_json::from_str(&text).map_err(|error| corrupt(error.to_string()))?;
        if manifest.measure_version != MEASURE_VERSION {
            return Err(StoreError::MeasureVersion {
                recorded: manifest.measure_version,
            });
        }
        if render(&manifest) != text {
            return Err(corrupt(NOT_AS_WRITTEN.to_owned()));
        }
        // In a file these are no command line of somebody's, but damage.
        manifest.check_settings().map_err(|error| match error {
            StoreError::Settings(reason) => corrupt(reason),
            other => other,
        })?;
        Ok((manifest, text))
    }
}

pub(super) const NOT_AS_WRITTEN: &str = "it is not as this program wrote it";

/// A candidate with everything known about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    /// The candidate, its figures and the verdict on them.
    pub evaluated: Evaluated,
    /// What the archive did with it.
    pub outcome: Outcome,
}

/// A generation file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerationFile {
    /// The hash of the manifest, so that a file of another run, or an edited manifest, is seen.
    run: String,
    generation: u32,
    /// Every place of a generation that came from outside, in index order. Left out in all other
    /// generations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proposals: Option<Vec<Proposal>>,
    /// In index order. After `proposals` only those with a rule set, so there can be fewer than
    /// the population, or none.
    candidates: Vec<Record>,
}

/// One candidate in a generation file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    index: usize,
    operator: Operator,
    parents: Vec<CandidateId>,
    /// The text of a rule file.
    rules: String,
    figures: Vec<SeedFigures>,
    verdict: Verdict,
    outcome: Outcome,
}

impl Record {
    fn of(scored: &Scored) -> Record {
        let Evaluated {
            candidate,
            figures,
            verdict,
        } = &scored.evaluated;
        Record {
            index: candidate.id.index,
            operator: candidate.operator,
            parents: candidate.parents.clone(),
            rules: candidate.rule_text(),
            figures: figures.clone(),
            verdict: *verdict,
            outcome: scored.outcome,
        }
    }
}

/// What a run has found so far.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    /// The hash of the manifest's text, by which the run's other files name it.
    pub run: String,
    /// What the run is.
    pub manifest: Manifest,
    /// The number of finished generations.
    pub generations: u32,
    /// The archive after the last of them.
    pub archive: Archive,
    /// The candidates of the last of them, in index order; empty when there is none. If it came
    /// from outside, a place without a usable rule set has no candidate; see `proposals`.
    pub last: Vec<Scored>,
    /// Every place of the last of them, if it came from outside; otherwise empty.
    pub proposals: Vec<Proposal>,
    /// The simulations recorded in all of them.
    pub simulations: Simulations,
    /// The places of all of them that were used up without a usable rule set, those without a file
    /// included. Always 0 for a run that makes its own candidates.
    pub unusable: u64,
    /// The hash of each generation file.
    pub files: Vec<String>,
}

/// How many simulations were made: the computing a run used, as far as its files tell. The run
/// that panicked in a [`Verdict::Panicked`], and those after it in its stage, are not recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Simulations {
    /// Standard runs.
    pub standard: u64,
    /// Late runs.
    pub late: u64,
}

impl History {
    /// Reads a run to look at it. Nothing is written, and the run may be in progress.
    ///
    /// The checks are those of [`Store::open`], except the two that ask whether this build would
    /// continue the run alike: the fingerprint, and whether it proposes the same candidates, or
    /// reads the same ones from the proposals of an external run.
    ///
    /// # Errors
    ///
    /// As for [`Store::open`], without [`StoreError::Fingerprint`].
    pub fn read(dir: &Path) -> Result<History, StoreError> {
        let (manifest, text) = Manifest::read(&dir.join(MANIFEST))?;
        History::replay(dir, manifest, &text, false)
    }

    /// A run without generations. `text` is that of its manifest.
    fn new(manifest: Manifest, text: &str) -> History {
        History {
            run: hash_of(text),
            manifest,
            generations: 0,
            archive: Archive::new(),
            last: Vec::new(),
            proposals: Vec::new(),
            simulations: Simulations::default(),
            unusable: 0,
            files: Vec::new(),
        }
    }

    fn replay(
        dir: &Path,
        manifest: Manifest,
        text: &str,
        check_proposals: bool,
    ) -> Result<History, StoreError> {
        let mut history = History::new(manifest, text);
        for generation in 1..=count_generations(&dir.join(GENERATIONS))? {
            let path = generation_path(dir, generation);
            let bytes = fs::read(&path).map_err(|error| StoreError::io("read", &path, &error))?;
            history
                .add(&bytes, check_proposals)
                .map_err(|reason| StoreError::corrupt(&path, reason))?;
        }
        Ok(history)
    }

    /// Adds the next generation from the contents of its file, or says what is wrong with it.
    /// Nothing changes on an error.
    fn add(&mut self, bytes: &[u8], check_proposals: bool) -> Result<(), String> {
        let generation = self.generations + 1;
        let file: GenerationFile =
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if file.run != self.run {
            return Err(
                "it belongs to another run, or manifest.json was changed after it was written"
                    .to_owned(),
            );
        }
        if file.generation != generation {
            return Err(format!("it holds generation {}", file.generation));
        }
        let Manifest {
            seed,
            strategy,
            population,
            ref protocol,
            ..
        } = self.manifest;
        let from_outside = strategy == Strategy::External && generation > 1;
        if from_outside && generation > COMPARED_GENERATIONS {
            return Err(format!(
                "an external run has at most {COMPARED_GENERATIONS} generations"
            ));
        }
        if from_outside != file.proposals.is_some() {
            return Err(if from_outside {
                "it has no proposals, and this generation came from outside".to_owned()
            } else {
                "it has proposals, and this generation did not come from outside".to_owned()
            });
        }
        let proposals = file.proposals.clone().unwrap_or_default();
        let places = if from_outside {
            proposals.len()
        } else {
            file.candidates.len()
        };
        if places != population {
            return Err(format!(
                "it holds {places} candidates; the population is {population}"
            ));
        }
        for (index, proposal) in proposals.iter().enumerate() {
            if proposal.index != index {
                return Err(format!("proposal {index}: its index is {}", proposal.index));
            }
            if check_proposals && !proposal.is_as_made() {
                return Err(format!(
                    "proposal {index}: its record does not follow from its text"
                ));
            }
        }
        // The places that have a candidate.
        let indices: Vec<usize> = if from_outside {
            let usable = proposals.iter().filter(|one| one.unusable.is_none());
            usable.map(|one| one.index).collect()
        } else {
            (0..population).collect()
        };
        if file.candidates.len() != indices.len() {
            return Err(format!(
                "it holds {} candidates for {} usable proposals",
                file.candidates.len(),
                indices.len()
            ));
        }
        let proposed: Option<Vec<Candidate>> = if !check_proposals {
            None
        } else if from_outside {
            let made = proposals.iter().filter_map(|one| one.candidate(generation));
            Some(made.collect())
        } else {
            let proposed = propose(&self.archive, strategy, seed, generation, population);
            Some(proposed.map_err(|error| error.to_string())?)
        };

        let mut archive = self.archive.clone();
        let mut last = Vec::with_capacity(population);
        for (at, (&index, record)) in indices.iter().zip(&file.candidates).enumerate() {
            let wrong = |what: &str| format!("candidate {index}: {what}");
            if record.index != index {
                return Err(wrong(&format!("its index is {}", record.index)));
            }
            let rules = gameofme_rules::parse(&record.rules)
                .map_err(|error| wrong(&format!("its rules: {error}")))?
                .rules;
            let candidate = Candidate {
                id: CandidateId { generation, index },
                operator: record.operator,
                parents: record.parents.clone(),
                rules,
            };
            if let Some(proposed) = &proposed
                && (candidate != proposed[at] || candidate.rule_text() != record.rules)
            {
                return Err(wrong(
                    "it is not the one this run proposes at this place; the file, or one before \
                     it, was changed",
                ));
            }
            // Against the archive as it was before the generation, as when it was evaluated.
            let panicked = match record.verdict {
                Verdict::Panicked { run, seed, .. } => Some((run, seed)),
                _ => None,
            };
            let verdict = rejudge(
                &candidate,
                &record.figures,
                panicked,
                &self.archive,
                protocol,
            );
            if verdict != Some(record.verdict) {
                return Err(wrong(
                    "its recorded verdict does not follow from its recorded figures",
                ));
            }
            let evaluated = Evaluated {
                candidate,
                figures: record.figures.clone(),
                verdict: record.verdict,
            };
            let outcome = archive.insert(&evaluated);
            if outcome != record.outcome {
                return Err(wrong(&format!(
                    "its recorded outcome is {:?}, but replaying the run gives {outcome:?}",
                    record.outcome
                )));
            }
            last.push(Scored { evaluated, outcome });
        }
        if all_panicked(file.candidates.iter().map(|record| &record.verdict)) {
            return Err("every candidate panicked, and such a generation is not stored".to_owned());
        }
        let text = render(&file);
        if text.as_bytes() != bytes {
            return Err(NOT_AS_WRITTEN.to_owned());
        }
        self.files.push(hash_of(&text));
        self.generations = generation;
        self.archive = archive;
        self.last = last;
        self.unusable += (places - indices.len()) as u64;
        self.proposals = proposals;
        for figures in file.candidates.iter().flat_map(|record| &record.figures) {
            self.simulations.standard += 1;
            self.simulations.late += u64::from(figures.late.is_some());
        }
        Ok(())
    }
}

/// A run on disk that this build can go on with.
#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    history: History,
}

impl Store {
    /// Starts a run in the new directory `dir`, creating the directories above it as needed. It
    /// has no generations yet.
    ///
    /// # Errors
    ///
    /// [`StoreError::Exists`] when there is anything at `dir`, or [`StoreError::Io`].
    pub fn create(dir: &Path, manifest: Manifest) -> Result<Store, StoreError> {
        let parent = match dir.parent() {
            Some(parent) if parent != Path::new("") => parent,
            _ => Path::new("."),
        };
        fs::create_dir_all(parent).map_err(|error| StoreError::io("create", parent, &error))?;
        fs::create_dir(dir).map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => StoreError::Exists {
                path: dir.to_owned(),
            },
            _ => StoreError::io("create", dir, &error),
        })?;
        let generations = dir.join(GENERATIONS);
        fs::create_dir(&generations)
            .map_err(|error| StoreError::io("create", &generations, &error))?;
        // The manifest comes last, so a directory that has one is complete.
        let text = render(&manifest);
        publish(dir, MANIFEST, text.as_bytes())?;
        sync_dir(parent)?;
        Ok(Store {
            dir: dir.to_owned(),
            history: History::new(manifest, &text),
        })
    }

    /// Opens a run to go on with it: checks that this build is the one that started it, and
    /// replays its generations.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoManifest`], [`StoreError::Format`], [`StoreError::MeasureVersion`] or
    /// [`StoreError::Fingerprint`] when the run is not one of this build, [`StoreError::Gap`]
    /// when a generation is missing, [`StoreError::Corrupt`] for a file that is not as this
    /// program left it, and [`StoreError::Io`].
    pub fn open(dir: &Path) -> Result<Store, StoreError> {
        let (manifest, text) = Manifest::read(&dir.join(MANIFEST))?;
        let current = build_fingerprint().map_err(StoreError::Evaluate)?;
        if manifest.build_fingerprint != current {
            return Err(StoreError::Fingerprint {
                recorded: manifest.build_fingerprint,
                current,
            });
        }
        let history = History::replay(dir, manifest, &text, true)?;
        Ok(Store {
            dir: dir.to_owned(),
            history,
        })
    }

    /// What the run has found so far.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The directory of the run.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The hash of the manifest, by which the run's other files name it.
    pub fn run_id(&self) -> &str {
        &self.history.run
    }

    /// Fails when the generation files on disk are not those that [`history`](Self::history)
    /// was read from: more of them, or others.
    ///
    /// # Errors
    ///
    /// [`StoreError::Changed`], and those of reading the files.
    pub fn check_unchanged(&self) -> Result<(), StoreError> {
        let known = self.history.generations;
        let found = count_generations(&self.dir.join(GENERATIONS))?;
        let changed = |reason| StoreError::Changed {
            path: self.dir.clone(),
            reason,
        };
        if found != known {
            return Err(changed(format!(
                "it had {known} generations, and now it has {found}"
            )));
        }
        for (generation, hash) in (1..=known).zip(&self.history.files) {
            let path = generation_path(&self.dir, generation);
            let text =
                fs::read_to_string(&path).map_err(|error| StoreError::io("read", &path, &error))?;
            if hash_of(&text) != *hash {
                return Err(changed(format!(
                    "the file of generation {generation} is another one"
                )));
            }
        }
        Ok(())
    }

    /// The number of the next generation, if the run may have one.
    fn next_generation(&self) -> Result<u32, StoreError> {
        self.check_open()?;
        let generation = self.history.generations + 1;
        if generation > MAX_GENERATIONS {
            return Err(StoreError::Settings(format!(
                "the run has {MAX_GENERATIONS} generations, the most allowed"
            )));
        }
        Ok(generation)
    }

    /// Fails when the run has been judged.
    fn check_open(&self) -> Result<(), StoreError> {
        for name in JUDGEMENTS {
            let path = self.dir.join(name);
            match path.symlink_metadata() {
                Ok(_) => return Err(StoreError::Judged { path }),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(StoreError::io("read", &path, &error)),
            }
        }
        Ok(())
    }

    /// Makes the next generation on up to `jobs` threads and stores it. `watch` sees each
    /// simulation; see [`evaluate_watched`]. Returns the panics, whose candidates are recorded
    /// as rejected.
    ///
    /// The archive is then taken from the file's contents, by the same code that a later
    /// [`open`](Self::open) uses. So a generation that could not be read back is not stored.
    ///
    /// # Errors
    ///
    /// The run on disk is as before after any error. [`StoreError::Judged`] when the run has been
    /// judged, before or meanwhile; [`StoreError::Propose`] for a later generation of an external
    /// run, which [`step`](Self::step) makes; [`StoreError::Evaluate`] when the runner refuses a
    /// simulation or every candidate panics;
    /// [`StoreError::Exists`] when another process stored this generation first;
    /// [`StoreError::Io`]; [`StoreError::Settings`] past [`MAX_GENERATIONS`].
    pub fn advance(&mut self, jobs: usize, watch: &Watch) -> Result<Vec<Panic>, StoreError> {
        let generation = self.next_generation()?;
        let manifest = &self.history.manifest;
        let candidates = propose(
            &self.history.archive,
            manifest.strategy,
            manifest.seed,
            generation,
            manifest.population,
        )
        .map_err(|error| StoreError::Propose(error.to_string()))?;
        self.make(generation, None, candidates, jobs, watch)
    }

    /// Whether [`step`](Self::step) may make the next generation, and its number.
    ///
    /// # Errors
    ///
    /// [`StoreError::Propose`] when the run is not external, has no generation 1 yet, or has used
    /// its budget of [`COMPARED_GENERATIONS`]; [`StoreError::Judged`]; [`StoreError::Io`].
    pub fn check_step(&self) -> Result<u32, StoreError> {
        let refused = |reason: String| Err(StoreError::Propose(reason));
        let strategy = self.history.manifest.strategy;
        if strategy != Strategy::External {
            return refused(format!(
                "this is a run of strategy {}, which makes its own candidates; proposals are for \
                 external runs only",
                strategy.name()
            ));
        }
        let generation = self.next_generation()?;
        if generation == 1 {
            return refused(
                "the run has no generation 1 yet, which is not made from proposals; make it with \
                 resume --generations 1"
                    .to_owned(),
            );
        }
        if generation > COMPARED_GENERATIONS {
            return refused(format!(
                "the run has its {COMPARED_GENERATIONS} generations, which is the whole budget of \
                 an external run"
            ));
        }
        Ok(generation)
    }

    /// Makes the next generation of an external run from `proposals`, one for each place, and
    /// stores it, as [`advance`](Self::advance) does for the other strategies. Those without a
    /// usable rule set are recorded and not simulated.
    ///
    /// # Errors
    ///
    /// Those of [`check_step`](Self::check_step); [`StoreError::Propose`] when there are more or
    /// fewer proposals than places; and those of [`advance`](Self::advance). Nothing is stored
    /// then, so the generation is not used up.
    pub fn step(
        &mut self,
        proposals: Vec<Proposal>,
        jobs: usize,
        watch: &Watch,
    ) -> Result<Vec<Panic>, StoreError> {
        let generation = self.check_step()?;
        let population = self.history.manifest.population;
        if proposals.len() != population {
            return Err(StoreError::Propose(format!(
                "there are {} proposals for {population} places",
                proposals.len()
            )));
        }
        let candidates = proposals
            .iter()
            .filter_map(|proposal| proposal.candidate(generation))
            .collect();
        self.make(generation, Some(proposals), candidates, jobs, watch)
    }

    /// Evaluates and stores a generation.
    fn make(
        &mut self,
        generation: u32,
        proposals: Option<Vec<Proposal>>,
        candidates: Vec<Candidate>,
        jobs: usize,
        watch: &Watch,
    ) -> Result<Vec<Panic>, StoreError> {
        let manifest = &self.history.manifest;
        let before = &self.history.archive;
        let (evaluated, panics) =
            evaluate_watched(candidates, before, &manifest.protocol, jobs, watch)
                .map_err(StoreError::Evaluate)?;
        let mut archive = before.clone();
        let scored: Vec<Scored> = evaluated
            .into_iter()
            .map(|evaluated| {
                let outcome = archive.insert(&evaluated);
                Scored { evaluated, outcome }
            })
            .collect();
        let text = render(&GenerationFile {
            run: self.history.run.clone(),
            generation,
            proposals,
            candidates: scored.iter().map(Record::of).collect(),
        });

        let path = generation_path(&self.dir, generation);
        let mut history = self.history.clone();
        history
            .add(text.as_bytes(), true)
            .and_then(|()| {
                (history.archive == archive)
                    .then_some(())
                    .ok_or_else(|| "the archive reads back differently".to_owned())
            })
            .map_err(|reason| StoreError::Unreadable {
                path: path.clone(),
                reason,
            })?;
        self.check_open()?;
        publish(
            &self.dir.join(GENERATIONS),
            &generation_name(generation),
            text.as_bytes(),
        )?;
        self.history = history;
        Ok(panics)
    }
}

/// Why a run could not be started, read or continued.
#[derive(Debug, Clone, PartialEq)]
pub enum StoreError {
    /// A size, or the protocol, is outside what is allowed.
    Settings(String),
    /// The name to be created is taken. Nothing is ever replaced.
    Exists {
        /// The directory or file that is there.
        path: PathBuf,
    },
    /// The directory holds no run.
    NoManifest {
        /// Where the manifest should be.
        path: PathBuf,
    },
    /// The directory is what a `start` leaves that was killed before it stored the manifest.
    UnfinishedStart {
        /// The directory.
        path: PathBuf,
    },
    /// The run has been judged, so it gets no more generations.
    Judged {
        /// The judgement.
        path: PathBuf,
    },
    /// The run changed while it was being judged.
    Changed {
        /// The directory of the run.
        path: PathBuf,
        /// In what.
        reason: String,
    },
    /// The files are of another [`STORE_FORMAT`].
    Format {
        /// The version in the manifest.
        recorded: u32,
    },
    /// The run was judged by another [`MEASURE_VERSION`].
    MeasureVersion {
        /// The version in the manifest.
        recorded: u32,
    },
    /// The run was started by a build that computes something else.
    Fingerprint {
        /// The fingerprint in the manifest.
        recorded: String,
        /// That of this build, on this machine.
        current: String,
    },
    /// A generation is missing between others.
    Gap {
        /// The first missing generation.
        missing: u32,
        /// The last one there is.
        last: u32,
    },
    /// A file is not as this program left it.
    Corrupt {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// A new generation would not read back as it was, so it was not stored: a bug.
    Unreadable {
        /// Where it would have been stored.
        path: PathBuf,
        /// What reading it back found.
        reason: String,
    },
    /// There are no candidates for the next generation, or they are refused as a whole.
    Propose(String),
    /// A simulation failed.
    Evaluate(EvaluateError),
    /// The operating system refused something.
    Io {
        /// What was being done, as a verb.
        action: &'static str,
        /// To which file or directory.
        path: PathBuf,
        /// The system's reason.
        reason: String,
    },
}

impl StoreError {
    pub(super) fn io(action: &'static str, path: &Path, error: &io::Error) -> StoreError {
        StoreError::Io {
            action,
            path: path.to_owned(),
            reason: error.to_string(),
        }
    }

    pub(super) fn corrupt(path: &Path, reason: String) -> StoreError {
        StoreError::Corrupt {
            path: path.to_owned(),
            reason,
        }
    }
}

impl fmt::Display for StoreError {
    /// One line, except for a failed simulation, whose rule file follows; see [`EvaluateError`].
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Settings(reason) | StoreError::Propose(reason) => f.write_str(reason),
            StoreError::Exists { path } => write!(
                f,
                "{} already exists, and nothing is ever replaced",
                path.display()
            ),
            StoreError::NoManifest { path } => {
                write!(f, "there is no {}: this is not a run", path.display())
            }
            StoreError::UnfinishedStart { path } => write!(
                f,
                "{} has no manifest: a start was killed while it was creating the run. It holds \
                 no results and can be deleted; then start again",
                path.display()
            ),
            StoreError::Changed { path, reason } => write!(
                f,
                "{} changed while it was being judged: {reason}. Nothing was stored; let every \
                 search on it end, then repeat the command",
                path.display()
            ),
            StoreError::Judged { path } => write!(
                f,
                "{} is there: the run has been judged as it is, so it gets no more generations. \
                 To search further, start a new run in another directory, with another seed",
                path.display()
            ),
            StoreError::Format { recorded } => write!(
                f,
                "the run's files have format {recorded}; this build reads format {STORE_FORMAT}"
            ),
            StoreError::MeasureVersion { recorded } => write!(
                f,
                "the run was judged by measure version {recorded}; this build has version \
                 {MEASURE_VERSION}"
            ),
            StoreError::Fingerprint { recorded, current } => write!(
                f,
                "the run was started by a build with fingerprint {recorded}, and this one has \
                 {current}: they compute different results, so the run needs its own build, on \
                 its own machine"
            ),
            StoreError::Gap { missing, last } => write!(
                f,
                "generation {missing} is missing, but there are files up to generation {last}"
            ),
            StoreError::Corrupt { path, reason } => write!(f, "{}: {reason}", path.display()),
            StoreError::Unreadable { path, reason } => write!(
                f,
                "{} was not stored, because it would not read back: {reason}",
                path.display()
            ),
            StoreError::Evaluate(error) => error.fmt(f),
            StoreError::Io {
                action,
                path,
                reason,
            } => write!(f, "cannot {action} {}: {reason}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {}

/// The contents of a file: indented JSON and a newline.
pub(super) fn render(value: &impl Serialize) -> String {
    let mut text = serde_json::to_string_pretty(value)
        .expect("the records have string keys and stored figures only");
    text.push('\n');
    text
}

/// Whether `dir` is a directory as [`Store::create`] leaves it before it has a manifest: with
/// nothing in it but an empty `generations` and temporary files.
pub(super) fn is_unfinished_start(dir: &Path) -> bool {
    let holds_only = |dir: &Path, expected: &dyn Fn(&fs::DirEntry) -> bool| {
        fs::read_dir(dir)
            .is_ok_and(|entries| entries.into_iter().all(|e| e.is_ok_and(|e| expected(&e))))
    };
    let is_temporary =
        |entry: &fs::DirEntry| entry.file_name().to_string_lossy().starts_with(".tmp-");
    holds_only(dir, &|entry| {
        is_temporary(entry)
            || (entry.file_name() == GENERATIONS && holds_only(&entry.path(), &|_| false))
    })
}

/// The hash by which one file names the contents of another.
pub(super) fn hash_of(text: &str) -> String {
    let mut hash = Hash::new();
    hash.add(text);
    hash.finish()
}

fn generation_name(generation: u32) -> String {
    format!("{generation:04}.json")
}

fn generation_path(dir: &Path, generation: u32) -> PathBuf {
    dir.join(GENERATIONS).join(generation_name(generation))
}

/// The number of generation files in `dir`, which must be 1, 2, 3 and so on. Files whose name is
/// not a number, temporary ones among them, are ignored.
fn count_generations(dir: &Path) -> Result<u32, StoreError> {
    let mut found = BTreeSet::new();
    let entries = fs::read_dir(dir).map_err(|error| StoreError::io("read", dir, &error))?;
    for entry in entries {
        let entry = entry.map_err(|error| StoreError::io("read", dir, &error))?;
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
            continue;
        };
        if stem.is_empty() || !stem.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        match stem.parse() {
            Ok(number)
                if (1..=MAX_GENERATIONS).contains(&number)
                    && name.to_str() == Some(&generation_name(number)) =>
            {
                found.insert(number);
            }
            _ => {
                return Err(StoreError::corrupt(
                    &entry.path(),
                    "this is not how a generation file is named".to_owned(),
                ));
            }
        }
    }
    let last = found.last().copied().unwrap_or(0);
    match (1..=last).find(|number| !found.contains(number)) {
        Some(missing) => Err(StoreError::Gap { missing, last }),
        None => Ok(last),
    }
}

/// Stores a new file, complete or not at all; see the module documentation.
pub(super) fn publish(dir: &Path, name: &str, contents: &[u8]) -> Result<(), StoreError> {
    let (mut file, temporary) = create_temporary(dir, name)?;
    let path = dir.join(name);
    let written = file
        .write_all(contents)
        .and_then(|()| file.sync_all())
        .map_err(|error| StoreError::io("write", &temporary, &error))
        .and_then(|()| {
            fs::hard_link(&temporary, &path).map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => StoreError::Exists { path: path.clone() },
                _ => StoreError::io("create", &path, &error),
            })
        });
    // One that cannot be removed is harmless.
    let _ = fs::remove_file(&temporary);
    written?;
    sync_dir(dir)
}

/// A new file that no other process has.
fn create_temporary(dir: &Path, name: &str) -> Result<(File, PathBuf), StoreError> {
    let mut attempt = 0u32;
    loop {
        // A killed process with the same id may have left one.
        let path = dir.join(format!(".tmp-{}-{attempt}-{name}", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => attempt += 1,
            Err(error) => return Err(StoreError::io("create", &path, &error)),
        }
    }
}

/// Makes new names in `dir` survive a power loss.
pub(super) fn sync_dir(dir: &Path) -> Result<(), StoreError> {
    // Elsewhere a directory cannot be opened as a file.
    if cfg!(unix) {
        File::open(dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|error| StoreError::io("sync", dir, &error))?;
    }
    Ok(())
}

/// 64-bit FNV-1a: enough against accidents, not against intent.
struct Hash(u64);

impl Hash {
    fn new() -> Hash {
        Hash(0xcbf2_9ce4_8422_2325)
    }

    fn add(&mut self, text: &str) {
        for byte in text.bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish(&self) -> String {
        format!("{:016x}", self.0)
    }
}

/// A hash of what this build computes on this machine, in a fixed set of small cases. Two builds
/// with the same fingerprint are taken to continue a run and to judge it alike. It is computed
/// once per process and takes about 2.5 seconds, most of it for the one long run.
///
/// It covers, each as the text that would be stored:
///
/// - the operators of the genome and their random streams, in long lines of mutants and in the
///   proposals from an archive with every cell occupied;
/// - the gates, the cells, the quality, the early exits and the archive, on made-up figures;
/// - two generations of a search with 250 particles, as a run makes them;
/// - short runs at the search's own world and particle count, with the shortest and the longest
///   interaction range;
/// - one standard run as the search makes them, of 2,000 steps with 1,000 particles;
/// - how a cell of the held-out test is won, on made-up figures, and how many must be.
///
/// It does not cover what shows only in longer runs or in states that these cases never reach,
/// the scores of `compare`, or a change of [`Protocol::selection`], which a run does not need: its protocol is in its
/// manifest. A change to the file format shows as far as it changes how a record is written.
///
/// # Errors
///
/// When a simulation fails, which is a bug.
pub fn build_fingerprint() -> Result<String, EvaluateError> {
    static COMPUTED: OnceLock<String> = OnceLock::new();
    if let Some(known) = COMPUTED.get() {
        return Ok(known.clone());
    }
    let (measure, scored) = fingerprint_measure();
    let (search, full_size, standard_run) = thread::scope(|scope| {
        // The longest part, and one simulation, so it gets a thread to itself.
        let standard_run = scope.spawn(fingerprint_standard_run);
        let others = (fingerprint_search(), fingerprint_full_size());
        let standard_run = standard_run
            .join()
            .expect("a panic in the simulation is caught");
        (others.0, others.1, standard_run)
    });
    let mut hash = Hash::new();
    for part in [
        fingerprint_genome(),
        measure,
        search?,
        full_size?,
        standard_run?,
        judge::fingerprint(&complete(&scored)),
    ] {
        hash.add(&part);
    }
    Ok(COMPUTED.get_or_init(|| hash.finish()).clone())
}

/// An archive with a founder in every cell. There are four colour counts, so many have mates.
fn full_archive() -> Archive {
    let mut archive = Archive::new();
    let mut rng = Rng::new(1);
    for index in 0..16 {
        let cell = Cell {
            speed: (index / 4) as u8,
            clustered: (index % 4) as u8,
        };
        let lowest = 0.02 * (index + 1) as f64;
        archive.insert(&Evaluated {
            candidate: Candidate {
                id: CandidateId {
                    generation: 1,
                    index,
                },
                operator: Operator::Founder,
                parents: Vec::new(),
                rules: founder(&mut rng),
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

fn fingerprint_genome() -> String {
    let mut text = String::new();
    let mut add = |candidate: &Candidate| {
        text.push_str(&candidate.rule_text());
        text.push_str(&format!(
            "{:?}{:?}\n",
            candidate.operator, candidate.parents
        ));
    };
    for candidate in propose(&full_archive(), Strategy::Evolve, 1, 2, 300).unwrap_or_default() {
        add(&candidate);
    }
    // Long enough to meet the ends of the ranges and radii that cross.
    let mut rng = Rng::new(2);
    let mut rules = founder(&mut rng);
    for index in 0..200 {
        rules = mutate(&rules, &mut rng);
        add(&Candidate {
            id: CandidateId {
                generation: 1,
                index,
            },
            operator: Operator::Mutation,
            parents: Vec::new(),
            rules: rules.clone(),
        });
    }
    text
}

/// The verdicts on made-up figures and what an archive does with them, as text and as they are.
fn fingerprint_measure() -> (String, Vec<Scored>) {
    let protocol = Protocol::full_size(vec![1, 2, 3]);
    let before = full_archive();
    let mut archive = before.clone();
    let mut rng = Rng::new(3);
    let rules = founder(&mut rng);
    let mut text = String::new();
    let mut all = Vec::new();
    for index in 0..4_000 {
        let candidate = Candidate {
            id: CandidateId {
                generation: 2,
                index,
            },
            operator: Operator::Founder,
            parents: Vec::new(),
            rules: rules.clone(),
        };
        // Each candidate has a level for each figure, and its runs differ from it by more or
        // less, so that the figures fall on both sides of every gate.
        let mut unit = || f64::from(rng.next_f32());
        let level = [(); 6].map(|()| unit());
        let uneven = 1.0 + 3.0 * unit();
        let mut window = || {
            let mut noise = |size: f64| 1.0 + size * uneven * (2.0 * unit() - 1.0);
            Window {
                mean_speed: 4.5 * (1.0 + 43.0 * level[0] * level[0]) * noise(0.2),
                at_speed_cap: 0.04 * level[1] * noise(0.2),
                clustered_fraction: ((0.04 + 0.96 * level[2]) * noise(0.1)).min(1.0),
                cluster_count: (2.8 + 12.0 * level[3]) * noise(0.15),
                largest_cluster_fraction: 0.2 * level[4] * noise(0.2),
                group_motion: (0.6 * level[5] * noise(0.3) - 0.01).max(0.0),
            }
        };
        let figures: Vec<SeedFigures> = protocol
            .seeds
            .iter()
            .map(|&seed| SeedFigures {
                seed,
                standard: window(),
                late: Some(window()),
            })
            .collect();
        // `rejudge` wants the runs that would have been made and no more.
        for (standard, late) in [(1, 0), (3, 0), (3, 1), (3, 3)] {
            let mut seen = figures[..standard].to_vec();
            for figures in &mut seen[late..] {
                figures.late = None;
            }
            if let Some(verdict) = rejudge(&candidate, &seen, None, &before, &protocol) {
                let evaluated = Evaluated {
                    candidate,
                    figures: seen,
                    verdict,
                };
                let outcome = archive.insert(&evaluated);
                text.push_str(&format!("{verdict:?}{outcome:?}\n"));
                all.push(Scored { evaluated, outcome });
                break;
            }
        }
    }
    (text, all)
}

/// The figures of those that went through every stage.
fn complete(scored: &[Scored]) -> Vec<Vec<SeedFigures>> {
    scored
        .iter()
        .map(|one| &one.evaluated.figures)
        .filter(|figures| figures.len() == 3 && figures.iter().all(|f| f.late.is_some()))
        .cloned()
        .collect()
}

fn fingerprint_search() -> Result<String, EvaluateError> {
    let protocol = Protocol {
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
        seeds: vec![1, 2],
    };
    let mut archive = Archive::new();
    let mut text = String::new();
    for (generation, size) in [(1, 7), (2, 5)] {
        let made = propose(&archive, Strategy::Evolve, 1, generation, size).unwrap_or_default();
        text.push_str(&evaluate_as_text(made, &mut archive, &protocol)?);
    }
    Ok(text)
}

fn fingerprint_full_size() -> Result<String, EvaluateError> {
    let protocol = Protocol {
        standard: Length {
            steps: 50,
            burn_in: 0,
        },
        late: Length {
            steps: 100,
            burn_in: 0,
        },
        ..Protocol::full_size(vec![1])
    };
    let mut candidates = Vec::new();
    let mut rng = Rng::new(4);
    for (index, (r_peak, r_attract)) in [(25.0, 25.0), (50.0, 75.0), (80.0, 120.0)]
        .into_iter()
        .enumerate()
    {
        let rules = founder(&mut rng);
        let params = gameofme_sim::Params {
            r_peak,
            r_attract,
            ..*rules.params()
        };
        candidates.push(Candidate {
            id: CandidateId {
                generation: 1,
                index,
            },
            operator: Operator::Founder,
            parents: Vec::new(),
            rules: rules
                .with_params(params)
                .expect("the radii are in order and in range"),
        });
    }
    evaluate_as_text(candidates, &mut Archive::new(), &protocol)
}

/// The seed of the founder in [`fingerprint_standard_run`]: one whose groups form and move.
const FULL_LENGTH_FOUNDER: u64 = 1;

/// One rule set for as long as the search's standard run. Small differences between two builds
/// grow with the steps until they show in every figure.
fn fingerprint_standard_run() -> Result<String, EvaluateError> {
    let protocol = Protocol {
        // `measure_ungated` makes both runs; this one is as good as none.
        late: Length {
            steps: 1,
            burn_in: 0,
        },
        ..Protocol::full_size(vec![1])
    };
    let rules = founder(&mut Rng::new(FULL_LENGTH_FOUNDER));
    let figures = measure_ungated(&[rules], &protocol, 1)?;
    Ok(render(&figures))
}

fn evaluate_as_text(
    candidates: Vec<Candidate>,
    archive: &mut Archive,
    protocol: &Protocol,
) -> Result<String, EvaluateError> {
    let (evaluated, panics) =
        evaluate_watched(candidates, archive, protocol, 4, &|_, _, simulate| {
            simulate()
        })?;
    if let Some(panic) = panics.into_iter().next() {
        return Err(EvaluateError::Panicked(panic));
    }
    let records: Vec<Record> = evaluated
        .into_iter()
        .map(|evaluated| {
            let outcome = archive.insert(&evaluated);
            Record::of(&Scored { evaluated, outcome })
        })
        .collect();
    Ok(render(&records))
}

/// A directory for one test, removed at the end of it, and a small run to work on.
#[cfg(test)]
pub(super) mod testing {
    use super::judge::TARGETS;
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU32, Ordering};

    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new() -> TempDir {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "gameofme-evolve-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            fs::create_dir(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Small, but with run seed 1 some of the first 7 founders pass every gate.
    pub fn small() -> Protocol {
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
            seeds: vec![1, 2],
        }
    }

    pub const POPULATION: usize = 7;

    pub fn unwatched(_: super::super::measure::Run, _: u64, simulate: &mut dyn FnMut()) {
        simulate();
    }

    /// Every file under `dir` with its contents.
    pub fn contents(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut open = vec![dir.to_owned()];
        while let Some(at) = open.pop() {
            for entry in fs::read_dir(at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    let name = path.strip_prefix(dir).unwrap().to_owned();
                    found.insert(name, fs::read(&path).unwrap());
                }
            }
        }
        found
    }

    /// The files of an evolving run of three generations that was never interrupted.
    pub fn finished() -> &'static BTreeMap<PathBuf, Vec<u8>> {
        static FILES: OnceLock<BTreeMap<PathBuf, Vec<u8>>> = OnceLock::new();
        FILES.get_or_init(|| {
            let temp = TempDir::new();
            let dir = temp.0.join("run");
            let manifest = Manifest::new(1, Strategy::Evolve, POPULATION, small()).unwrap();
            let mut store = Store::create(&dir, manifest).unwrap();
            for _ in 0..3 {
                store.advance(4, &unwatched).unwrap();
            }
            contents(&dir)
        })
    }

    /// Figures that pass every gate in `cell` with this quality on every seed.
    pub fn figures_in(cell: Cell, seeds: &[u64], quality: f64) -> Vec<SeedFigures> {
        let window = Window {
            mean_speed: [10.0, 20.0, 40.0, 80.0][usize::from(cell.speed)],
            at_speed_cap: 0.0,
            clustered_fraction: [0.2, 0.4, 0.6, 0.9][usize::from(cell.clustered)],
            cluster_count: 20.0,
            largest_cluster_fraction: 0.1,
            group_motion: quality,
        };
        seeds
            .iter()
            .map(|&seed| SeedFigures {
                seed,
                standard: window,
                late: Some(window),
            })
            .collect()
    }

    /// Writes a run of one generation of [`small`] in which these founders are the elites of
    /// these cells. The founders are real and their figures are made up, so that a test can have
    /// any archive without a simulation. All others are recorded as frozen.
    pub fn made_up_run(
        dir: &Path,
        strategy: Strategy,
        seed: u64,
        population: usize,
        elites: &[(usize, Cell)],
    ) {
        let protocol = small();
        let manifest = Manifest::new(seed, strategy, population, protocol.clone()).unwrap();
        let store = Store::create(dir, manifest).unwrap();
        let before = Archive::new();
        let mut archive = Archive::new();
        let candidates = propose(&before, strategy, seed, 1, population)
            .unwrap()
            .into_iter()
            .map(|candidate| {
                let index = candidate.id.index;
                let figures = match elites.iter().find(|(elite, _)| *elite == index) {
                    Some((_, cell)) => figures_in(*cell, &protocol.seeds, 0.5),
                    None => {
                        let mut frozen = figures_in(TARGETS[0].1, &protocol.seeds[..1], 0.5);
                        frozen[0].standard.mean_speed = 1.0;
                        frozen[0].late = None;
                        frozen
                    }
                };
                let verdict = rejudge(&candidate, &figures, None, &before, &protocol).unwrap();
                let evaluated = Evaluated {
                    candidate,
                    figures,
                    verdict,
                };
                let outcome = archive.insert(&evaluated);
                Record::of(&Scored { evaluated, outcome })
            })
            .collect();
        assert_eq!(archive.elites().count(), elites.len());
        let file = GenerationFile {
            run: store.run_id().to_owned(),
            generation: 1,
            proposals: None,
            candidates,
        };
        publish(
            &dir.join(GENERATIONS),
            &generation_name(1),
            render(&file).as_bytes(),
        )
        .unwrap();
    }

    /// A copy of the first `generations` of [`finished`].
    pub fn copy_of_finished(dir: &Path, generations: u32) {
        fs::create_dir_all(dir.join(GENERATIONS)).unwrap();
        for (name, bytes) in finished() {
            let path = dir.join(name);
            let is_later = (generations + 1..=3).any(|later| path == generation_path(dir, later));
            if !is_later {
                fs::write(path, bytes).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use crate::evolution::archive::Stage;
    use crate::evolution::measure::{Gate, Run};

    fn run_dir(temp: &TempDir, generations: u32) -> PathBuf {
        let dir = temp.0.join("run");
        copy_of_finished(&dir, generations);
        dir
    }

    /// The reason why the changed file is refused, by `open` and, unless only a build that goes
    /// on with the run can tell, by `read`.
    fn refusal(dir: &Path, changed: u32, read_sees_it: bool) -> String {
        let before = contents(dir);
        let Err(StoreError::Corrupt { path, reason }) = Store::open(dir) else {
            panic!("generation {changed} was accepted");
        };
        assert_eq!(path, generation_path(dir, changed));
        assert_eq!(History::read(dir).is_err(), read_sees_it, "{reason}");
        assert_eq!(contents(dir), before);
        reason
    }

    /// Rewrites one generation file through its parsed form.
    fn edit(dir: &Path, generation: u32, change: impl Fn(&mut GenerationFile)) {
        let path = generation_path(dir, generation);
        let mut file = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        change(&mut file);
        fs::write(&path, render(&file)).unwrap();
    }

    #[test]
    fn a_run_stopped_after_every_generation_has_the_bytes_of_one_that_was_not() {
        let temp = TempDir::new();
        let dir = temp.0.join("new/parents/run");
        let manifest = Manifest::new(1, Strategy::Evolve, POPULATION, small()).unwrap();
        drop(Store::create(&dir, manifest).unwrap());
        for (generation, jobs) in [(1, 1), (2, 3), (3, 8)] {
            let mut store = Store::open(&dir).unwrap();
            assert_eq!(store.history().generations, generation - 1);
            store.advance(jobs, &unwatched).unwrap();
            // What is in memory is what the next process will read.
            assert_eq!(store.history(), Store::open(&dir).unwrap().history());
            assert_eq!(store.history(), &History::read(&dir).unwrap());
        }
        assert_eq!(&contents(&dir), finished());

        // The run did something worth comparing.
        let history = History::read(&dir).unwrap();
        assert!(history.archive.elites().next().is_some());
        let has_child = |one: &Scored| !one.evaluated.candidate.parents.is_empty();
        assert!(history.last.iter().any(has_child));
    }

    #[test]
    fn rule_sets_read_back_identical() {
        let temp = TempDir::new();
        let history = History::read(&run_dir(&temp, 1)).unwrap();
        let made = propose(&Archive::new(), Strategy::Evolve, 1, 1, POPULATION).unwrap();
        let read = history.last.into_iter().map(|one| one.evaluated.candidate);
        assert_eq!(read.collect::<Vec<_>>(), made);
    }

    #[test]
    fn an_existing_file_is_never_replaced() {
        let temp = TempDir::new();
        publish(&temp.0, "a.json", b"first").unwrap();
        let path = temp.0.join("a.json");
        assert_eq!(
            publish(&temp.0, "a.json", b"second"),
            Err(StoreError::Exists { path: path.clone() })
        );
        // Nor is there a temporary file left.
        let expected = [(PathBuf::from("a.json"), b"first".to_vec())];
        assert_eq!(contents(&temp.0), expected.into());
    }

    #[test]
    fn two_processes_on_one_run_do_not_damage_it() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 2);
        let mut first = Store::open(&dir).unwrap();
        let mut second = Store::open(&dir).unwrap();
        first.advance(4, &unwatched).unwrap();
        let before = second.history().clone();
        let path = generation_path(&dir, 3);
        assert_eq!(
            second.advance(4, &unwatched),
            Err(StoreError::Exists { path })
        );
        assert_eq!(second.history(), &before);
        assert_eq!(&contents(&dir), finished());
    }

    #[test]
    fn a_judged_run_gets_no_more_generations() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 2);
        let mut store = Store::open(&dir).unwrap();
        for name in JUDGEMENTS {
            let path = dir.join(name);
            fs::write(&path, "").unwrap();
            let before = contents(&dir);
            let refused = store.advance(4, &|_, _, _| panic!("nothing may run"));
            assert_eq!(refused, Err(StoreError::Judged { path: path.clone() }));
            assert_eq!(contents(&dir), before);
            fs::remove_file(path).unwrap();
        }
        // Judged while the generation is being made.
        let path = dir.join(CONFIRMATION);
        let refused = store.advance(4, &|run, seed, simulate| {
            fs::write(&path, "").unwrap();
            unwatched(run, seed, simulate);
        });
        assert_eq!(refused, Err(StoreError::Judged { path: path.clone() }));
        assert!(!generation_path(&dir, 3).exists());
        fs::remove_file(path).unwrap();
        store.advance(4, &unwatched).unwrap();
        assert_eq!(&contents(&dir), finished());
    }

    #[test]
    fn a_leftover_temporary_file_is_ignored_and_kept() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 2);
        // One of this very process id, which a new file must not collide with.
        let name = format!(".tmp-{}-0-0003.json", std::process::id());
        let leftovers = [name.as_str(), ".tmp-1-0-0002.json", ".DS_Store"];
        for name in leftovers {
            fs::write(dir.join(GENERATIONS).join(name), "{ \"half").unwrap();
        }
        let mut store = Store::open(&dir).unwrap();
        store.advance(4, &unwatched).unwrap();
        let mut files = contents(&dir);
        for name in leftovers {
            let left = files.remove(&Path::new(GENERATIONS).join(name));
            assert_eq!(left.unwrap(), b"{ \"half");
        }
        assert_eq!(&files, finished());
    }

    #[test]
    fn a_change_of_the_generations_on_disk_is_seen() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 2);
        let store = Store::open(&dir).unwrap();
        assert_eq!(store.check_unchanged(), Ok(()));
        let reason = || match store.check_unchanged() {
            Err(StoreError::Changed { reason, .. }) => reason,
            other => panic!("{other:?}"),
        };
        let [second, third] = [2, 3].map(|generation| generation_path(&dir, generation));
        fs::write(&third, "").unwrap();
        assert_eq!(reason(), "it had 2 generations, and now it has 3");
        fs::remove_file(&third).unwrap();
        fs::copy(generation_path(&dir, 1), &second).unwrap();
        assert_eq!(reason(), "the file of generation 2 is another one");
        fs::remove_file(&second).unwrap();
        assert_eq!(reason(), "it had 2 generations, and now it has 1");
    }

    #[test]
    fn a_panic_is_recorded_and_replayed_and_the_run_goes_on() {
        let temp = TempDir::new();
        // Some candidates of generation 1 are rejected on the first seed, and the rest panics.
        let made = [1, 4].map(|jobs| {
            let dir = temp.0.join(jobs.to_string());
            copy_of_finished(&dir, 0);
            let mut store = Store::open(&dir).unwrap();
            let panics = store
                .advance(jobs, &|run, seed, simulate| {
                    if (run, seed) == (Run::Standard, 2) {
                        std::panic::resume_unwind(Box::new("not today"));
                    }
                    unwatched(run, seed, simulate);
                })
                .unwrap();
            let expected = Verdict::Panicked {
                stage: Stage::AllStandard,
                run: Run::Standard,
                seed: 2,
            };
            let last = &store.history().last;
            let rejected: Vec<&Scored> = last
                .iter()
                .filter(|one| one.evaluated.verdict == expected)
                .collect();
            assert!((1..POPULATION).contains(&rejected.len()));
            assert_eq!(panics.len(), rejected.len());
            for (one, panic) in rejected.iter().zip(&panics) {
                assert_eq!(one.outcome, Outcome::Panicked);
                assert_eq!(one.evaluated.figures.len(), 1);
                assert_eq!(panic.at.rules, one.evaluated.candidate.rule_text());
            }

            // Replaying makes none of these simulations: this one would not panic.
            let mut again = Store::open(&dir).unwrap();
            assert_eq!(again.history(), store.history());
            assert_eq!(&History::read(&dir).unwrap(), store.history());
            again.advance(jobs, &unwatched).unwrap();
            contents(&dir)
        });
        assert_eq!(made[0], made[1]);

        let dir = temp.0.join("1");
        edit(&dir, 1, |file| {
            for record in &mut file.candidates {
                if let Verdict::Panicked { seed, .. } = &mut record.verdict {
                    *seed = 1;
                }
            }
        });
        assert!(refusal(&dir, 1, true).contains("recorded verdict"));
    }

    #[test]
    fn a_generation_of_panics_leaves_the_run_as_it_was() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 2);
        let before = contents(&dir);
        let mut store = Store::open(&dir).unwrap();
        let error = store
            .advance(4, &|_, _, _| {
                std::panic::resume_unwind(Box::new("no runs today"));
            })
            .unwrap_err();
        let text = error.to_string();
        assert!(text.starts_with("every candidate panicked, 7 in all"));
        assert!(text.contains("panicked: no runs today\n"), "{text}");
        assert!(text.contains("matrix = ["), "{text}");
        assert_eq!(contents(&dir), before);
        // And the same store can go on.
        store.advance(4, &unwatched).unwrap();
        assert_eq!(&contents(&dir), finished());
    }

    #[test]
    fn a_directory_that_is_there_is_refused_and_so_is_one_without_a_run() {
        let temp = TempDir::new();
        let manifest = || Manifest::new(1, Strategy::Evolve, POPULATION, small()).unwrap();
        let file = temp.0.join("file");
        fs::write(&file, "mine").unwrap();
        let empty = temp.0.join("empty");
        fs::create_dir(&empty).unwrap();
        let run = run_dir(&temp, 1);
        for path in [file, empty.clone(), run] {
            let before = contents(&temp.0);
            let made = Store::create(&path, manifest());
            assert_eq!(made.unwrap_err(), StoreError::Exists { path });
            assert_eq!(contents(&temp.0), before);
        }
        let refused = |dir: &Path, expected: StoreError| {
            assert_eq!(Store::open(dir).unwrap_err(), expected);
            assert_eq!(History::read(dir).unwrap_err(), expected);
            expected.to_string()
        };
        let no_manifest = |dir: &Path| StoreError::NoManifest {
            path: dir.join(MANIFEST),
        };
        let unfinished = |dir: &Path| StoreError::UnfinishedStart {
            path: dir.to_owned(),
        };
        let none = temp.0.join("none");
        refused(&none, no_manifest(&none));

        // Killed at each step of `create`: after the directory, after the one in it, and while
        // the manifest was being written.
        let dir = empty;
        refused(&dir, unfinished(&dir));
        fs::create_dir(dir.join(GENERATIONS)).unwrap();
        refused(&dir, unfinished(&dir));
        fs::write(dir.join(".tmp-1-0-manifest.json"), "{ \"half").unwrap();
        let message = refused(&dir, unfinished(&dir));
        assert!(message.contains("holds no results and can be deleted"));
        // With anything else in it, nobody is told to delete it.
        for name in ["generations/0001.json", "notes"] {
            let path = dir.join(name);
            fs::write(&path, "").unwrap();
            refused(&dir, no_manifest(&dir));
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn sizes_out_of_range_are_refused() {
        let new = |population, protocol| Manifest::new(1, Strategy::Evolve, population, protocol);
        for population in [0, MAX_POPULATION + 1] {
            let made = new(population, small());
            assert!(matches!(made, Err(StoreError::Settings(_))), "{made:?}");
        }
        let no_seeds = Protocol {
            seeds: vec![],
            ..small()
        };
        assert!(matches!(new(1, no_seeds), Err(StoreError::Settings(_))));
    }

    #[test]
    fn another_build_measure_or_format_is_refused() {
        let temp = TempDir::new();
        let ours = Manifest::new(1, Strategy::Evolve, POPULATION, small()).unwrap();
        let current = ours.build_fingerprint.clone();
        let created = |name: &str, manifest: Manifest| {
            let dir = temp.0.join(name);
            Store::create(&dir, manifest).unwrap();
            dir
        };

        let other = "0123456789abcdef".to_owned();
        let dir = created(
            "build",
            Manifest {
                build_fingerprint: other.clone(),
                ..ours.clone()
            },
        );
        let refused = StoreError::Fingerprint {
            recorded: other,
            current,
        };
        assert_eq!(Store::open(&dir).unwrap_err(), refused);
        // It can still be looked at.
        assert_eq!(History::read(&dir).unwrap().generations, 0);

        let dir = created(
            "measure",
            Manifest {
                measure_version: MEASURE_VERSION + 1,
                ..ours.clone()
            },
        );
        let refused = StoreError::MeasureVersion {
            recorded: MEASURE_VERSION + 1,
        };
        assert_eq!(Store::open(&dir).unwrap_err(), refused);
        assert_eq!(History::read(&dir).unwrap_err(), refused);

        // A later format may have fields this build does not know.
        let dir = temp.0.join("format");
        fs::create_dir(&dir).unwrap();
        let later = format!(r#"{{"kind": "{KIND}", "format": 2, "new": 1}}"#);
        fs::write(dir.join(MANIFEST), later).unwrap();
        let refused = StoreError::Format { recorded: 2 };
        assert_eq!(Store::open(&dir).unwrap_err(), refused);
        assert_eq!(History::read(&dir).unwrap_err(), refused);
    }

    #[test]
    fn a_changed_manifest_is_refused() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 1);
        let path = dir.join(MANIFEST);
        let text = fs::read_to_string(&path).unwrap();
        for (from, to, needle) in [
            ("\"seed\": 1", "\"seed\": 2", "manifest.json was changed"),
            ("\"evolve\"", "\"random\"", "manifest.json was changed"),
            ("\"particles\": 250", "\"particles\": 251", "was changed"),
            ("\"seed\": 1", "\"seed\": 1, \"more\": 1", "unknown field"),
            ("\"seed\": 1", "\"seed\":  1", NOT_AS_WRITTEN),
            (KIND, "something", "its kind is"),
            ("\"population\": 7", "\"population\": 0", "population is 0"),
            ("\"burn_in\": 200", "\"burn_in\": 401", "manifest.json: "),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{from}");
            fs::write(&path, changed).unwrap();
            let refused = Store::open(&dir).unwrap_err();
            assert!(matches!(refused, StoreError::Corrupt { .. }), "{refused:?}");
            let message = refused.to_string();
            assert!(message.contains(needle), "{to}: {message}");
        }
        fs::write(&path, &text[..text.len() / 2]).unwrap();
        assert!(matches!(
            Store::open(&dir),
            Err(StoreError::Corrupt { path: at, .. }) if at == path
        ));
    }

    #[test]
    fn a_gap_and_a_misnamed_file_are_refused() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 3);
        let second = generation_path(&dir, 2);
        let misnamed = dir.join(GENERATIONS).join("2.json");
        fs::rename(&second, &misnamed).unwrap();
        for result in [
            Store::open(&dir).map(|_| ()),
            History::read(&dir).map(|_| ()),
        ] {
            assert!(matches!(
                result,
                Err(StoreError::Corrupt { path, .. }) if path == misnamed
            ));
        }
        fs::remove_file(&misnamed).unwrap();
        let gap = StoreError::Gap {
            missing: 2,
            last: 3,
        };
        assert_eq!(Store::open(&dir).unwrap_err(), gap);
        assert_eq!(History::read(&dir).unwrap_err(), gap);
    }

    #[test]
    fn a_damaged_or_foreign_generation_file_is_refused() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 3);
        let path = generation_path(&dir, 3);
        let whole = fs::read(&path).unwrap();
        // Truncated anywhere: to nothing, in the middle, and by the last line break.
        for length in [0, whole.len() / 2, whole.len() - 2, whole.len() - 1] {
            fs::write(&path, &whole[..length]).unwrap();
            refusal(&dir, 3, true);
        }
        let text = String::from_utf8(whole.clone()).unwrap();
        let extra = text.replacen("\"index\": 0,", "\"index\": 0, \"time\": 1,", 1);
        fs::write(&path, extra).unwrap();
        assert!(refusal(&dir, 3, true).contains("unknown field `time`"));

        fs::copy(generation_path(&dir, 2), &path).unwrap();
        assert_eq!(refusal(&dir, 3, true), "it holds generation 2");
        fs::write(&path, &whole).unwrap();
        edit(&dir, 3, |file| file.run = "0".repeat(16));
        assert!(refusal(&dir, 3, true).contains("another run"));
        fs::write(&path, &whole).unwrap();
        edit(&dir, 3, |file| {
            file.candidates.pop();
        });
        assert!(refusal(&dir, 3, true).contains("the population is 7"));

        fs::write(&path, &whole).unwrap();
        assert!(Store::open(&dir).is_ok());
    }

    #[test]
    fn altered_records_are_refused() {
        let temp = TempDir::new();
        let dir = run_dir(&temp, 3);
        let entered = |record: &Record| {
            matches!(
                record.outcome,
                Outcome::Filled { .. } | Outcome::Improved { .. }
            )
        };
        let whole = fs::read(generation_path(&dir, 1)).unwrap();
        let file: GenerationFile = serde_json::from_slice(&whole).unwrap();
        let elite = file.candidates.iter().position(entered).unwrap();
        let other = file.candidates.iter().position(|r| !entered(r)).unwrap();

        type Change = Box<dyn Fn(&mut GenerationFile)>;
        let changes: [(&str, bool, Change); 7] = [
            (
                "recorded outcome",
                true,
                Box::new(move |f| f.candidates[elite].outcome = Outcome::NoGroupMotion),
            ),
            (
                "recorded verdict",
                true,
                Box::new(move |f| f.candidates[other].verdict = f.candidates[elite].verdict),
            ),
            (
                "recorded verdict",
                true,
                Box::new(move |f| f.candidates[elite].figures[0].standard.mean_speed = 1.0),
            ),
            (
                "recorded verdict",
                true,
                Box::new(move |f| f.candidates[elite].figures[1].late = None),
            ),
            (
                "its index is 5",
                true,
                Box::new(|f| f.candidates[3].index = 5),
            ),
            (
                "not the one this run proposes",
                false,
                Box::new(move |f| {
                    f.candidates.iter_mut().for_each(|r| {
                        r.operator = Operator::Mutation;
                    })
                }),
            ),
            (
                "not the one this run proposes",
                false,
                Box::new(move |f| {
                    let rules = &mut f.candidates[elite].rules;
                    *rules = rules.replace("force_strength = 100.0", "force_strength = 101.0");
                }),
            ),
        ];
        for (needle, read_sees_it, change) in changes {
            edit(&dir, 1, change);
            let reason = refusal(&dir, 1, read_sees_it);
            assert!(reason.contains(needle), "{reason}");
            fs::write(generation_path(&dir, 1), &whole).unwrap();
        }
        assert!(Store::open(&dir).is_ok());
    }

    /// A new external run with generation 1, and three proposals for its seven places: one that
    /// passes every gate, one out of range, and one that is no rule file.
    fn external_run(dir: &Path) -> (Store, Vec<Proposal>) {
        let manifest = Manifest::new(2, Strategy::External, POPULATION, small()).unwrap();
        let mut store = Store::create(dir, manifest).unwrap();
        store.advance(4, &unwatched).unwrap();
        let founders = propose(&Archive::new(), Strategy::Random, 1, 1, POPULATION).unwrap();
        let good = founders[6].rule_text();
        let fast = good.replace("max_speed = 200.0", "max_speed = 300.0");
        let mut proposals: Vec<Proposal> = [("a.toml", good), ("b.toml", fast)]
            .into_iter()
            .enumerate()
            .map(|(index, (name, text))| Proposal::from_text(index, name, text))
            .collect();
        proposals.push(Proposal::from_text(2, "c.toml", "nothing".to_owned()));
        proposals.extend((3..POPULATION).map(Proposal::missing));
        (store, proposals)
    }

    #[test]
    fn external_generations_replay_to_the_same_archive_and_bytes() {
        let temp = TempDir::new();
        let made = [1, 4].map(|jobs| {
            let dir = temp.0.join(jobs.to_string());
            let (mut store, proposals) = external_run(&dir);
            for generation in 2..=COMPARED_GENERATIONS {
                store.step(proposals.clone(), jobs, &unwatched).unwrap();
                let history = store.history();
                assert_eq!(history.generations, generation);
                assert_eq!((history.last.len(), &history.proposals), (1, &proposals));
                // Two files and four missing ones in each round; generation 1 has none.
                assert_eq!(history.unusable, 6 * u64::from(generation - 1));
                // Its own elite stops it in every round but the first.
                let entered = matches!(
                    history.last[0].outcome,
                    Outcome::Filled { .. } | Outcome::Improved { .. }
                );
                assert_eq!(entered, generation == 2);
            }
            assert_eq!(store.history(), Store::open(&dir).unwrap().history());
            assert_eq!(store.history(), &History::read(&dir).unwrap());

            // That was the budget.
            let before = contents(&dir);
            let refused = store.step(proposals, jobs, &|_, _, _| panic!("nothing may run"));
            assert!(refused.unwrap_err().to_string().contains("whole budget"));
            assert_eq!(contents(&dir), before);
            before
        });
        assert_eq!(made[0], made[1]);

        // Nor is one accepted that got there in another way.
        let dir = temp.0.join("1");
        let text = fs::read_to_string(generation_path(&dir, 10)).unwrap();
        let more = text.replacen("\"generation\": 10", "\"generation\": 11", 1);
        fs::write(generation_path(&dir, 11), more).unwrap();
        assert!(refusal(&dir, 11, true).contains("at most 10 generations"));
    }

    #[test]
    fn a_tampered_external_generation_is_refused() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        let (mut store, proposals) = external_run(&dir);
        store.step(proposals, 4, &unwatched).unwrap();
        let whole = fs::read(generation_path(&dir, 2)).unwrap();

        fn first(file: &mut GenerationFile) -> &mut Proposal {
            &mut file.proposals.as_mut().unwrap()[0]
        }
        fn swap(text: &mut String) {
            let changed = text.replace("force_strength = 100.0", "force_strength = 101.0");
            assert_ne!(changed, *text);
            *text = changed;
        }
        type Change = fn(&mut GenerationFile);
        let changes: [(&str, bool, Change); 13] = [
            ("not the one this run proposes", false, |f| {
                swap(&mut f.candidates[0].rules)
            }),
            ("not the one this run proposes", false, |f| {
                swap(first(f).text.as_mut().unwrap())
            }),
            ("not the one this run proposes", false, |f| {
                f.candidates[0].operator = Operator::Founder
            }),
            ("does not follow from its text", false, |f| {
                first(f).expectation = Some("I knew it.".to_owned())
            }),
            ("does not follow from its text", false, |f| {
                first(f).file = Some("\u{1b}[2J.toml".to_owned())
            }),
            ("does not follow from its text", false, |f| {
                f.proposals.as_mut().unwrap()[4].unusable = Some("lost".to_owned())
            }),
            // Out of range, and passed off as usable.
            ("does not follow from its text", true, |f| {
                f.proposals.as_mut().unwrap()[1].unusable = None
            }),
            ("does not follow from its text", true, |f| {
                first(f).unusable = Some("unwanted".to_owned())
            }),
            ("its index is 1", true, |f| f.candidates[0].index = 1),
            ("recorded verdict", true, |f| {
                f.candidates[0].figures[0].standard.mean_speed = 1.0
            }),
            ("recorded outcome", true, |f| {
                f.candidates[0].outcome = Outcome::NoGroupMotion
            }),
            ("it has no proposals", true, |f| f.proposals = None),
            ("the population is 7", true, |f| {
                f.proposals.as_mut().unwrap().pop();
            }),
        ];
        for (needle, read_sees_it, change) in changes {
            edit(&dir, 2, change);
            let reason = refusal(&dir, 2, read_sees_it);
            assert!(reason.contains(needle), "{needle}: {reason}");
            fs::write(generation_path(&dir, 2), &whole).unwrap();
        }
        let mut spaced = whole.clone();
        spaced.push(b'\n');
        fs::write(generation_path(&dir, 2), spaced).unwrap();
        assert_eq!(refusal(&dir, 2, true), NOT_AS_WRITTEN);
        fs::write(generation_path(&dir, 2), &whole).unwrap();
        assert!(Store::open(&dir).is_ok());

        // A run that makes its own candidates has no proposals.
        let dir = run_dir(&temp, 2);
        edit(&dir, 2, |file| {
            file.proposals = Some((0..POPULATION).map(Proposal::missing).collect());
        });
        assert!(refusal(&dir, 2, true).contains("did not come from outside"));
    }

    #[test]
    fn a_generation_without_one_usable_proposal_is_stored() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        let (mut store, _) = external_run(&dir);
        let archive = store.history().archive.clone();
        let nothing: Vec<Proposal> = (0..POPULATION).map(Proposal::missing).collect();
        let few = store.step(nothing[1..].to_vec(), 4, &unwatched);
        assert!(matches!(few, Err(StoreError::Propose(_))), "{few:?}");
        store.step(nothing, 4, &unwatched).unwrap();
        assert_eq!(store.history(), Store::open(&dir).unwrap().history());
        assert_eq!(store.history().generations, 2);
        assert_eq!(store.history().archive, archive);
    }

    #[test]
    fn a_step_needs_generation_1() {
        let temp = TempDir::new();
        let manifest = Manifest::new(2, Strategy::External, POPULATION, small()).unwrap();
        let store = Store::create(&temp.0.join("run"), manifest).unwrap();
        let refused = store.check_step().unwrap_err().to_string();
        assert!(refused.contains("resume --generations 1"), "{refused}");
    }

    #[test]
    fn figures_that_are_no_numbers_are_stored_and_read_back() {
        let manifest = Manifest::new(1, Strategy::Evolve, 1, small()).unwrap();
        let text = render(&manifest);
        let mut history = History::new(manifest, &text);
        let candidate = propose(&Archive::new(), Strategy::Evolve, 1, 1, 1)
            .unwrap()
            .remove(0);
        let figures = vec![SeedFigures {
            seed: 1,
            standard: Window {
                mean_speed: f64::NAN,
                at_speed_cap: 0.0,
                clustered_fraction: f64::INFINITY,
                cluster_count: 0.0,
                largest_cluster_fraction: 0.0,
                group_motion: 0.0,
            },
            late: None,
        }];
        let verdict = rejudge(&candidate, &figures, None, &Archive::new(), &small()).unwrap();
        let gate = Gate::Unmeasured {
            seed: 1,
            run: Run::Standard,
        };
        assert!(matches!(verdict, Verdict::Rejected { gate: g, .. } if g == gate));
        let file = GenerationFile {
            run: history.run.clone(),
            generation: 1,
            proposals: None,
            candidates: vec![Record::of(&Scored {
                evaluated: Evaluated {
                    candidate,
                    figures,
                    verdict,
                },
                outcome: Outcome::Rejected { gate },
            })],
        };
        assert_eq!(history.add(render(&file).as_bytes(), true), Ok(()));
        let read = &history.last[0].evaluated.figures[0].standard;
        assert!(read.mean_speed.is_nan() && read.clustered_fraction == f64::INFINITY);
    }

    #[test]
    fn the_fingerprint_reaches_what_it_claims_to_cover() {
        let genome = fingerprint_genome();
        for operator in ["Founder[]", "Mutation[CandidateId", "Recombination["] {
            assert!(genome.matches(operator).count() >= 10, "{operator}");
        }

        let (_, scored) = fingerprint_measure();
        assert_eq!(scored.len(), 4_000);
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for one in &scored {
            seen.insert(match one.evaluated.verdict {
                Verdict::Judged(_) => "judged".to_owned(),
                Verdict::NoGroupMotion { .. } => "still".to_owned(),
                Verdict::Outclassed { stage, .. } => format!("outclassed {stage:?}"),
                Verdict::Rejected { gate, .. } => {
                    let gate = format!("{gate:?}");
                    // `Drift` keeps its part.
                    gate.split(' ').next().unwrap().to_owned()
                }
                Verdict::Panicked { .. } => unreachable!("nothing is simulated"),
            });
            seen.insert(match one.outcome {
                Outcome::Improved { .. } => "improved".to_owned(),
                _ => continue,
            });
        }
        let expected = [
            "Drift(ClusterCount)",
            "Drift(ClusteredFraction)",
            "Drift(Speed)",
            "Frozen",
            "Gas",
            "OneClump",
            "SeedSpread",
            "SpeedCap",
            "Unmeasured",
            "improved",
            "judged",
            "outclassed AllStandard",
            "outclassed FirstLate",
            "still",
        ];
        assert!(seen.iter().eq(expected.iter()), "{seen:?}");

        let search = fingerprint_search().unwrap();
        assert_eq!(fingerprint_search().unwrap(), search);
        for part in ["\"filled\"", "\"mutation\"", "\"rejected\"", "\"late\": {"] {
            assert!(search.contains(part), "{part}");
        }
        let full = fingerprint_full_size().unwrap();
        assert!(full.contains("r_attract = 120.0") && full.contains("r_attract = 25.0"));

        // A run in which groups form and move, so that every figure depends on the whole of it.
        let figures: Vec<Vec<SeedFigures>> =
            serde_json::from_str(&fingerprint_standard_run().unwrap()).unwrap();
        let window = figures[0][0].standard;
        assert!(window.group_motion > 0.1, "{window:?}");
        assert!(window.cluster_count > 5.0 && window.clustered_fraction < 0.9);

        let judged = judge::fingerprint(&complete(&scored));
        for result in [
            "Won",
            "NoChallenger",
            "Rejected",
            "WrongCell",
            "NotAbove",
            "NoBar",
        ] {
            let count = judged.matches(&format!(": {result}")).count();
            assert!(count >= 10, "{result}: {count}");
        }
    }

    #[test]
    fn the_hash_is_fnv_1a() {
        for (text, expected) in [
            ("", "cbf29ce484222325"),
            ("a", "af63dc4c8601ec8c"),
            ("foobar", "85944171f73967e8"),
        ] {
            let mut hash = Hash::new();
            hash.add(text);
            assert_eq!(hash.finish(), expected);
        }
    }
}
