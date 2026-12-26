//! The headless runner: steps a rule set over several seeds and reports numeric metrics.
//!
//! This is how behaviour is judged without a window. [`run`] is the in-process entry point
//! (evolution will call it directly); the `gameofme-run` binary in [`cli`] wraps it and
//! prints the [`Report`] as one JSON document.
//!
//! The report is a pure function of the rule set and the settings:
//!
//! - Each seed is an independent simulation built by [`Simulation::from_seed`], so the result
//!   does not depend on [`RunSettings::jobs`] or on which thread ran which seed.
//! - Nothing reads a clock, and no timing appears in the report.
//!
//! # Example
//!
//! ```
//! use gameofme_runner::{RunSettings, run};
//! use gameofme_sim::{Params, RuleSet};
//!
//! let rules = RuleSet::new(1, vec![0.5], Params::default()).unwrap();
//! let settings = RunSettings {
//!     world: (400.0, 300.0),
//!     particles: 100,
//!     steps: 20,
//!     burn_in: 10,
//!     sample_every: 5,
//!     seeds: vec![1, 2],
//!     ..RunSettings::defaults_for(&rules)
//! };
//! let report = run(&rules, &settings).unwrap();
//! assert_eq!(report.settings.samples, 3); // after steps 10, 15 and 20
//! assert_eq!(report.runs.len(), 2);
//! assert!(report.to_json("example", false).starts_with("{\"schema\":1,"));
//! ```

pub mod adaptation;
pub mod cli;
pub mod evolution;
pub mod population;

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use gameofme_sim::{
    Metrics, MetricsConfig, RuleSet, SimError, Simulation, World, colour_counts, mean_energy,
    measure, measure_groups, size_histogram,
};
use serde::Serialize;

use adaptation::{AdaptationFigures, Trace};
use population::{ColourFigures, PopulationSummary};

/// The largest particle count [`run`] accepts.
///
/// The core refuses a count it cannot reserve memory for, but an operating system that grants
/// memory lazily would let a far larger count through; this cap is the guard against that.
pub const MAX_PARTICLES: usize = 1_000_000;

/// The largest step count per seed [`run`] accepts.
///
/// Nothing useful needs more, and without a cap a mistyped count runs silently for hours: at
/// the default 1,000 particles this many steps is already hours of work per seed.
pub const MAX_STEPS: u64 = 10_000_000;

/// The largest number of seeds in one run.
pub const MAX_SEEDS: usize = 1_000;

/// The largest number of samples taken per seed.
pub const MAX_SAMPLES: u64 = 10_000;

/// The largest number of population records per seed; see
/// [`RunSettings::population_every`].
pub const MAX_POPULATION_RECORDS: u64 = 100_000;

/// The largest number of adaptation readings per seed that can be reported one by one; see
/// [`RunSettings::adaptation_trace`]. The figures alone have no such cap.
pub const MAX_ADAPTATION_READINGS: u64 = 100_000;

/// The value of the `schema` key in the JSON. It changes only when a key is removed or
/// changes meaning; consumers must ignore keys they do not know.
pub const SCHEMA_VERSION: u32 = 1;

/// Everything about a run that is not the rule set.
///
/// Two defaults from [`defaults_for`](RunSettings::defaults_for) need care when [`run`] is
/// called from other code and not from the command line:
///
/// - `jobs` defaults to several threads per call (one per seed, up to the available cores). A
///   caller that parallelises over rule sets itself, as evolution will, should set
///   `jobs = 1`, or every one of its own threads starts that many more.
/// - `burn_in` defaults to 1000 and is not adjusted to `steps`. A caller that lowers `steps`
///   below 1000 must lower `burn_in` as well, or [`validate`](RunSettings::validate) rejects
///   the settings. The command line does this automatically (it uses the smaller of 1000 and
///   `--steps` when `--burn-in` is absent); the library does not.
#[derive(Debug, Clone, PartialEq)]
pub struct RunSettings {
    /// World width and height. Default 1600 x 900.
    pub world: (f32, f32),
    /// Particles spawned per seed, at most [`MAX_PARTICLES`]. Default 1000.
    pub particles: usize,
    /// The fixed timestep. Default 1/60.
    pub dt: f32,
    /// Steps taken per seed, at most [`MAX_STEPS`]. Default 2000.
    pub steps: u64,
    /// Steps before the first sample; must not be above `steps`. Default 1000, whatever
    /// `steps` is: a caller that lowers `steps` below 1000 must lower this too.
    pub burn_in: u64,
    /// Steps between samples, counted back from the last step; at least 1. Default 100.
    pub sample_every: u64,
    /// One independent simulation per seed, reported in this order. Not empty, no repeats,
    /// at most [`MAX_SEEDS`]. Default 1 to 5.
    pub seeds: Vec<u64>,
    /// How clusters are defined. Default [`MetricsConfig::for_params`]. The link radius must
    /// be finite and not negative.
    pub metrics: MetricsConfig,
    /// Worker threads, at least 1; never more than one per seed is used. It changes how long
    /// a run takes and nothing else. Default: one per seed, up to the available cores, so
    /// several threads per call; a caller that already runs calls in parallel should set 1.
    pub jobs: usize,
    /// Steps between records of the per-colour particle counts, or `None` for no records.
    /// When set, a record is taken at steps 0, N, 2N and so on up to `steps`, whatever
    /// `burn_in` and `sample_every` are, and each run reports them as
    /// [`SeedRun::population`]. At least 1, and at most [`MAX_POPULATION_RECORDS`] records
    /// per seed. Default `None`, which leaves the report and its JSON as they are without
    /// this setting.
    pub population_every: Option<u64>,
    /// Whether each run reports every reading of its adaptation controller, as
    /// [`AdaptationFigures::trace`]. [`run`] then refuses a rule set whose controller would
    /// take more than [`MAX_ADAPTATION_READINGS`] readings per seed;
    /// [`validate`](RunSettings::validate) cannot check that, because the interval is in the
    /// rule set. No effect on a rule set without an adaptation. Default `false`.
    pub adaptation_trace: bool,
    /// Whether each run also reports its group motion and the share of particles at the
    /// speed cap, as [`SeedRun::groups`]. They are measured at the same samples and with the
    /// same cluster definition as the other metrics, at the cost of one more neighbour
    /// search per sample. Default `false`, which leaves the report and its JSON as they are
    /// without this setting.
    pub group_metrics: bool,
}

impl RunSettings {
    /// The default settings, with the default cluster definition for `rules`' parameters.
    ///
    /// `burn_in` is 1000 and `jobs` is one thread per seed up to the available cores; see
    /// [`RunSettings`] for when a caller must change them.
    pub fn defaults_for(rules: &RuleSet) -> RunSettings {
        RunSettings::with_metrics(MetricsConfig::for_params(rules.params()))
    }

    /// The default settings around a given cluster definition.
    pub(crate) fn with_metrics(metrics: MetricsConfig) -> RunSettings {
        let seeds: Vec<u64> = (1..=5).collect();
        let jobs = default_jobs(seeds.len());
        RunSettings {
            world: (1600.0, 900.0),
            particles: 1000,
            dt: 1.0 / 60.0,
            steps: 2000,
            burn_in: 1000,
            sample_every: 100,
            seeds,
            metrics,
            jobs,
            population_every: None,
            adaptation_trace: false,
            group_metrics: false,
        }
    }

    /// Checks every setting and returns the first failure, in the order: world, particles,
    /// timestep, steps, burn-in, sampling, seeds, link radius, jobs, population records.
    pub fn validate(&self) -> Result<(), RunError> {
        let invalid = |setting: Setting, message: String| -> Result<(), RunError> {
            Err(RunError::InvalidSetting { setting, message })
        };

        if let Err(error) = World::new(self.world.0, self.world.1) {
            return invalid(Setting::World, error.to_string());
        }
        if self.particles > MAX_PARTICLES {
            return invalid(
                Setting::Particles,
                format!(
                    "particles is {}; at most {MAX_PARTICLES} are allowed",
                    self.particles
                ),
            );
        }
        // The same rule as the core's, checked here so a bad value never reaches a worker.
        if !(self.dt.is_normal() && self.dt > 0.0) {
            return invalid(
                Setting::Dt,
                SimError::InvalidTimestep { value: self.dt }.to_string(),
            );
        }
        if self.steps > MAX_STEPS {
            return invalid(
                Setting::Steps,
                format!("steps is {}; at most {MAX_STEPS} are allowed", self.steps),
            );
        }
        if self.burn_in > self.steps {
            return invalid(
                Setting::BurnIn,
                format!(
                    "burn_in is {} but steps is {}; burn_in must not be above steps",
                    self.burn_in, self.steps
                ),
            );
        }
        if self.sample_every == 0 {
            return invalid(
                Setting::SampleEvery,
                "sample_every is 0; it must be at least 1".to_owned(),
            );
        }
        let samples = self.sample_count();
        if samples > MAX_SAMPLES {
            return invalid(
                Setting::SampleEvery,
                format!(
                    "steps {}, burn_in {} and sample_every {} give {samples} samples; at most \
                     {MAX_SAMPLES} are allowed, so raise sample_every or burn_in",
                    self.steps, self.burn_in, self.sample_every
                ),
            );
        }
        if self.seeds.is_empty() {
            return invalid(
                Setting::Seeds,
                "seeds is empty; at least one seed is needed".to_owned(),
            );
        }
        if self.seeds.len() > MAX_SEEDS {
            return invalid(
                Setting::Seeds,
                format!(
                    "seeds holds {} seeds; at most {MAX_SEEDS} are allowed",
                    self.seeds.len()
                ),
            );
        }
        let mut sorted = self.seeds.clone();
        sorted.sort_unstable();
        if let Some(pair) = sorted.windows(2).find(|pair| pair[0] == pair[1]) {
            return invalid(
                Setting::Seeds,
                format!("seed {} is listed more than once", pair[0]),
            );
        }
        let link_radius = self.metrics.link_radius;
        if !(link_radius.is_finite() && link_radius >= 0.0) {
            return invalid(
                Setting::LinkRadius,
                format!("link_radius is {link_radius:?}; it must be finite and not negative"),
            );
        }
        if self.jobs == 0 {
            return invalid(Setting::Jobs, "jobs is 0; it must be at least 1".to_owned());
        }
        if let Some(every) = self.population_every {
            if every == 0 {
                return invalid(
                    Setting::PopulationEvery,
                    "population_every is 0; it must be at least 1".to_owned(),
                );
            }
            let records = self.population_record_count();
            if records > MAX_POPULATION_RECORDS {
                return invalid(
                    Setting::PopulationEvery,
                    format!(
                        "steps {} and population_every {every} give {records} population \
                         records; at most {MAX_POPULATION_RECORDS} are allowed, so raise \
                         population_every",
                        self.steps
                    ),
                );
            }
        }
        Ok(())
    }

    /// Checks the one setting whose limit depends on the rule set: the number of readings
    /// [`adaptation_trace`](Self::adaptation_trace) would report.
    fn validate_trace(&self, rules: &RuleSet) -> Result<(), RunError> {
        let Some(adaptation) = rules.adaptation().filter(|_| self.adaptation_trace) else {
            return Ok(());
        };
        // A rule set that exists has an `every` of at least 1.
        let every = adaptation.every;
        let readings = self.steps / u64::from(every);
        if readings > MAX_ADAPTATION_READINGS {
            return Err(RunError::InvalidSetting {
                setting: Setting::AdaptationTrace,
                message: format!(
                    "steps {} and the rule set's adaptation every {every} give {readings} \
                     readings; at most {MAX_ADAPTATION_READINGS} are allowed in a trace, so \
                     lower steps, raise every or leave the trace out",
                    self.steps
                ),
            });
        }
        Ok(())
    }

    /// The step counts at which the per-colour counts are recorded, in increasing order:
    /// 0, N, 2N and so on up to `steps`, where N is
    /// [`population_every`](Self::population_every). The first entry is always 0, the spawn;
    /// the last is `steps` only when `steps` is a multiple of N.
    ///
    /// Empty when `population_every` is `None`, or 0, which
    /// [`validate`](RunSettings::validate) rejects. The length is not capped here.
    pub fn population_steps(&self) -> Vec<u64> {
        match self.population_every {
            Some(every) if every > 0 => (0..=self.steps / every).map(|k| k * every).collect(),
            _ => Vec::new(),
        }
    }

    /// The number of population records per seed; the length of
    /// [`population_steps`](Self::population_steps) without building it.
    fn population_record_count(&self) -> u64 {
        match self.population_every {
            Some(every) if every > 0 => (self.steps / every).saturating_add(1),
            _ => 0,
        }
    }

    /// The step counts after which a sample is taken, in increasing order: every `s` in
    /// `burn_in..=steps` with `(steps - s) % sample_every == 0`. The last entry is always
    /// `steps`; step 0 is the spawn.
    ///
    /// Empty when `burn_in` is above `steps` or `sample_every` is 0, which
    /// [`validate`](RunSettings::validate) rejects. The length is not capped here.
    pub fn sample_steps(&self) -> Vec<u64> {
        if self.burn_in > self.steps || self.sample_every == 0 {
            return Vec::new();
        }
        let mut at = self.burn_in + (self.steps - self.burn_in) % self.sample_every;
        let mut steps = Vec::new();
        loop {
            steps.push(at);
            if self.steps - at < self.sample_every {
                return steps;
            }
            at += self.sample_every;
        }
    }

    /// The number of samples per seed; the length of [`sample_steps`](Self::sample_steps)
    /// without building it.
    fn sample_count(&self) -> u64 {
        if self.burn_in > self.steps || self.sample_every == 0 {
            return 0;
        }
        // At least 1, and at most u64::MAX only for a run from step 0 to u64::MAX sampled
        // every step, where the true count is one more; that is far above the cap either way.
        ((self.steps - self.burn_in) / self.sample_every).saturating_add(1)
    }
}

/// The default for [`RunSettings::jobs`]: one worker per seed, up to the available cores.
pub fn default_jobs(seeds: usize) -> usize {
    let cores = thread::available_parallelism().map_or(1, |cores| cores.get());
    seeds.clamp(1, cores)
}

/// The setting a [`RunError::InvalidSetting`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// [`RunSettings::world`].
    World,
    /// [`RunSettings::particles`].
    Particles,
    /// [`RunSettings::dt`].
    Dt,
    /// [`RunSettings::steps`].
    Steps,
    /// [`RunSettings::burn_in`].
    BurnIn,
    /// [`RunSettings::sample_every`], or the number of samples it leads to.
    SampleEvery,
    /// [`RunSettings::seeds`].
    Seeds,
    /// The link radius in [`RunSettings::metrics`].
    LinkRadius,
    /// [`RunSettings::jobs`].
    Jobs,
    /// [`RunSettings::population_every`], or the number of records it leads to.
    PopulationEvery,
    /// [`RunSettings::adaptation_trace`], or the number of readings it would report.
    AdaptationTrace,
    /// The controller given to [`adaptation::score`].
    Controller,
    /// The starts given to [`adaptation::score`].
    ScoreStarts,
}

/// Why a run did not produce a report.
#[derive(Debug, Clone, PartialEq)]
pub enum RunError {
    /// A setting is outside what the runner accepts. Nothing was simulated.
    InvalidSetting {
        /// The setting at fault.
        setting: Setting,
        /// The setting's name, its value and what is allowed.
        message: String,
    },
    /// The simulation for one seed could not be built.
    Build {
        /// The first seed, in the order of [`RunSettings::seeds`], that failed.
        seed: u64,
        /// The core's reason.
        source: SimError,
    },
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::InvalidSetting { message, .. } => f.write_str(message),
            RunError::Build { seed, source } => {
                write!(f, "cannot build the simulation for seed {seed}: {source}")
            }
        }
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RunError::InvalidSetting { .. } => None,
            RunError::Build { source, .. } => Some(source),
        }
    }
}

/// A metric across seeds: the statistics of the per-seed means.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Spread {
    /// Mean of the per-seed means.
    pub mean: f64,
    /// Population standard deviation of the per-seed means; 0 for one seed.
    pub std: f64,
    /// Smallest per-seed mean.
    pub min: f64,
    /// Largest per-seed mean.
    pub max: f64,
}

/// A metric over one seed's samples.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Series {
    /// Mean over the samples.
    pub mean: f64,
    /// Population standard deviation over the samples; 0 for one sample.
    pub std: f64,
    /// Smallest sample.
    pub min: f64,
    /// Largest sample.
    pub max: f64,
    /// The sample of the final state.
    pub last: f64,
}

/// Component counts by size. Bin `k` covers sizes in `[2^k, 2^(k+1))`; see
/// [`size_histogram`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Histogram {
    /// The smallest size of each bin: 1, 2, 4 and so on.
    pub bin_min: Vec<u64>,
    /// The mean number of components in each bin.
    pub mean_count: Vec<f64>,
}

/// The six metrics of one seed. The definitions are those of [`Metrics`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeedMetrics {
    /// See [`Metrics::mean_speed`].
    pub mean_speed: Series,
    /// See [`Metrics::mean_kinetic_energy`].
    pub mean_kinetic_energy: Series,
    /// See [`Metrics::cluster_count`].
    pub cluster_count: Series,
    /// See [`Metrics::largest_cluster_fraction`].
    pub largest_cluster_fraction: Series,
    /// See [`Metrics::clustered_fraction`].
    pub clustered_fraction: Series,
    /// See [`Metrics::mean_cluster_size`].
    pub mean_cluster_size: Series,
}

/// The number of particles of each colour over one seed's run, recorded every
/// [`every`](Population::every) steps from step 0, and the figures the [`population`] module
/// derives from them. See [`RunSettings::population_every`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Population {
    /// Steps between records: record `k` is the state after `k * every` steps, and record 0
    /// is the spawn.
    pub every: u64,
    /// One series per colour, in colour order: `counts[c][k]` is the number of particles of
    /// colour `c` at record `k`. Every series has one entry per record, and the entries of
    /// one record sum to the particle count.
    pub counts: Vec<Vec<u32>>,
    /// Whether every colour present at step 0 is present at the last record; see
    /// [`population::survived`].
    pub survived: bool,
    /// The figures of each colour, in colour order, over the records at a step of at least
    /// [`RunSettings::burn_in`]; see [`population::figures`].
    pub colours: Vec<ColourFigures>,
    /// The smallest [`amplitude`](ColourFigures::amplitude) among the participating colours
    /// (see [`population::seed_minimums`]); 0 when there are none. This is the seed's entry
    /// in [`PopulationSummary::min_amplitude`].
    pub min_amplitude: f64,
    /// The smallest [`cycles`](ColourFigures::cycles) among the participating colours; 0
    /// when there are none. This is the seed's entry in [`PopulationSummary::min_cycles`].
    pub min_cycles: u64,
    /// The energy figures of the run; `None`, and absent from the JSON, unless the rule set
    /// has energy rules ([`RuleSet::energy`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub energy: Option<PopulationEnergy>,
}

/// The energy figures of one seed's run under a rule set with energy rules: how often
/// particles starved and were converted, and the mean energy of each colour over time.
///
/// The two counts cover the steps after the burn-in and the series covers every record, as
/// [`Population::counts`] does.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PopulationEnergy {
    /// The starvations during steps `burn_in..steps`: [`Simulation::starved`] at the end of
    /// the run less its value after `burn_in` steps. A particle whose energy ran out and
    /// which took its colour's `starve_to` colour counts once, also when that is its own
    /// colour.
    pub starved: u64,
    /// The conversions applied during steps `burn_in..steps`, from
    /// [`Simulation::converted`] in the same way.
    pub converted: u64,
    /// One series per colour, in colour order: `mean[c][k]` is the mean energy of the
    /// particles of colour `c` at record `k` ([`mean_energy`]), and 0 when there are none.
    /// Every series has one entry per record, like [`Population::counts`].
    pub mean: Vec<Vec<f64>>,
}

/// The group figures of one seed's run: the mean of each over the run's samples. See
/// [`RunSettings::group_metrics`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct GroupFigures {
    /// Mean over the samples of [`GroupMetrics::group_motion`](gameofme_sim::GroupMetrics):
    /// the share of all kinetic energy carried by clusters moving as wholes.
    pub group_motion: f64,
    /// Mean over the samples of [`GroupMetrics::at_speed_cap`](gameofme_sim::GroupMetrics):
    /// the share of particles at 0.99 of the speed cap or faster.
    pub at_speed_cap: f64,
}

/// One seed's result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeedRun {
    /// The seed the simulation was spawned from.
    pub seed: u64,
    /// Each metric over this seed's samples.
    pub metrics: SeedMetrics,
    /// The mean count per bin over this seed's samples.
    pub cluster_size_histogram: Histogram,
    /// The per-colour counts over the run; `None`, and absent from the JSON, unless
    /// [`RunSettings::population_every`] is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub population: Option<Population>,
    /// How the adaptation controller did; `None`, and absent from the JSON, unless the rule
    /// set has an adaptation ([`RuleSet::adaptation`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adaptation: Option<AdaptationFigures>,
    /// The group motion and speed-cap figures; `None`, and absent from the JSON, unless
    /// [`RunSettings::group_metrics`] is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<GroupFigures>,
}

/// The six metrics across seeds, and the histogram averaged over seeds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    /// See [`Metrics::mean_speed`].
    pub mean_speed: Spread,
    /// See [`Metrics::mean_kinetic_energy`].
    pub mean_kinetic_energy: Spread,
    /// See [`Metrics::cluster_count`].
    pub cluster_count: Spread,
    /// See [`Metrics::largest_cluster_fraction`].
    pub largest_cluster_fraction: Spread,
    /// See [`Metrics::clustered_fraction`].
    pub clustered_fraction: Spread,
    /// See [`Metrics::mean_cluster_size`].
    pub mean_cluster_size: Spread,
    /// The mean over seeds of each seed's mean count per bin.
    pub cluster_size_histogram: Histogram,
    /// The population figures across seeds; `None`, and absent from the JSON, unless
    /// [`RunSettings::population_every`] is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub population: Option<PopulationSummary>,
}

/// The settings a report was measured under, as echoed in the JSON. `jobs` is left out
/// because it does not affect the result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReportSettings {
    /// World width and height.
    pub world: [f32; 2],
    /// Particles per seed.
    pub particles: usize,
    /// The timestep.
    pub dt: f32,
    /// Steps per seed.
    pub steps: u64,
    /// Steps before the first sample.
    pub burn_in: u64,
    /// Steps between samples.
    pub sample_every: u64,
    /// Samples taken per seed.
    pub samples: u64,
    /// The cluster link radius.
    pub link_radius: f32,
    /// The smallest component counted as a cluster.
    pub min_cluster_size: usize,
    /// The seeds, in the order of `runs`.
    pub seeds: Vec<u64>,
}

/// The result of [`run`].
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The rule set's colour count.
    pub colours: usize,
    /// The settings the run used.
    pub settings: ReportSettings,
    /// Each metric across seeds.
    pub summary: Summary,
    /// One entry per seed, in the order of [`RunSettings::seeds`].
    pub runs: Vec<SeedRun>,
}

/// The JSON document: key order is the declaration order here and in the report types.
#[derive(Serialize)]
struct Document<'a> {
    schema: u32,
    rules: DocumentRules<'a>,
    settings: &'a ReportSettings,
    summary: &'a Summary,
    runs: &'a [SeedRun],
}

#[derive(Serialize)]
struct DocumentRules<'a> {
    name: &'a str,
    colours: usize,
}

impl Report {
    /// The report as one JSON document, without a trailing newline. `name` is the rule set's
    /// name, echoed under `rules`. `pretty` indents it; the content is the same.
    ///
    /// Floats are written as the shortest decimal text that reads back as the same value.
    /// The same report always gives the same bytes.
    pub fn to_json(&self, name: &str, pretty: bool) -> String {
        let document = Document {
            schema: SCHEMA_VERSION,
            rules: DocumentRules {
                name,
                colours: self.colours,
            },
            settings: &self.settings,
            summary: &self.summary,
            runs: &self.runs,
        };
        let json = if pretty {
            serde_json::to_string_pretty(&document)
        } else {
            serde_json::to_string(&document)
        };
        // Serializing fails only for a map with non-string keys or a failing `Serialize`
        // implementation, and the document has neither.
        json.expect("a report is plain structs, numbers and strings")
    }
}

/// Steps `rules` for every seed in `settings` and aggregates the metrics.
///
/// For each seed a simulation is built with [`Simulation::from_seed`] and stepped
/// `settings.steps` times; a sample is taken with [`measure`] after each step count in
/// [`RunSettings::sample_steps`].
///
/// - Per seed and metric: mean, population standard deviation, minimum and maximum over the
///   samples, and the final state's value.
/// - Across seeds, per metric: the same statistics of the per-seed means.
/// - Histogram: the mean count per bin over a seed's samples, then the mean over seeds.
/// - Population, only when [`RunSettings::population_every`] is set: per seed, the number of
///   particles of each colour at the step counts in [`RunSettings::population_steps`], and
///   the figures of [`population::figures`] over the records at a step of at least
///   `burn_in`, with the seed's smallest amplitude and cycle count among the participating
///   colours. Across seeds, [`population::summarise`]: the fraction of seeds that kept
///   every colour, and the spread of those two per-seed minimums. The participating
///   colours are [`RuleSet::participating_colours`].
/// - Energy, only when the population is recorded and the rule set has energy rules
///   ([`RuleSet::energy`]): per seed, [`PopulationEnergy`], the starvations and conversions
///   after the burn-in and the mean energy of each colour at each record. Nothing is added
///   across seeds.
/// - Adaptation, only when the rule set has one ([`RuleSet::adaptation`]): per seed, the
///   figures of [`adaptation::figures`] over the controller's readings, and the readings
///   themselves when [`RunSettings::adaptation_trace`] is set. Nothing is added across seeds.
/// - Groups, only when [`RunSettings::group_metrics`] is set: per seed, [`GroupFigures`], the
///   means of [`measure_groups`] over the same samples. Nothing is added across seeds.
///
/// Means are a sum in index order divided by the count, and deviations a second pass over
/// the squared differences, so one sample or one seed gives a deviation of exactly 0.
///
/// The seeds run on up to `settings.jobs` threads, the calling thread included. The report
/// does not depend on `jobs`. The default `jobs` is several threads per call, so a caller
/// that runs many rule sets in parallel itself (evolution) should set `jobs = 1` to avoid
/// starting more threads than there are cores.
///
/// [`RunSettings::defaults_for`] gives `burn_in = 1000`; a caller that lowers `steps` below
/// 1000 must lower `burn_in` too, or the settings are rejected. The command line does this
/// automatically.
///
/// # Errors
///
/// [`RunError::InvalidSetting`] when [`RunSettings::validate`] fails or an adaptation trace
/// would be longer than [`MAX_ADAPTATION_READINGS`], before anything is simulated.
/// [`RunError::Build`] when the core cannot build a simulation.
///
/// # Cost
///
/// A step costs roughly the square of the particle count at a fixed world size, because the
/// number of neighbours of each particle grows with the density. Measured in a 1600x900
/// world: about 12.5 s per step at 100,000 particles, against a millisecond or two at 1,000.
/// The caps ([`MAX_PARTICLES`], [`MAX_STEPS`], [`MAX_SEEDS`], [`MAX_SAMPLES`],
/// [`MAX_POPULATION_RECORDS`]) bound each
/// setting separately, not the total work, so settings well inside them can still take days.
///
/// A sample costs about one step when the link radius is small against the world, and an
/// all-pairs pass when it is not; a link radius near the world size with many particles is
/// slow.
pub fn run(rules: &RuleSet, settings: &RunSettings) -> Result<Report, RunError> {
    settings.validate()?;
    settings.validate_trace(rules)?;
    let world = World::new(settings.world.0, settings.world.1).map_err(|error| {
        RunError::InvalidSetting {
            setting: Setting::World,
            message: error.to_string(),
        }
    })?;
    let sample_steps = settings.sample_steps();
    // One set for the per-seed minimums and for the summary built from them.
    let participating = participating_colours(rules);

    // One slot per seed. A worker takes the next free index and writes only that slot, so
    // the order of the results is the order of the seeds whatever the scheduling.
    let slots: Vec<Mutex<Option<Result<SeedRun, SimError>>>> =
        settings.seeds.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(&seed) = settings.seeds.get(index) else {
                break;
            };
            let result = run_seed(rules, settings, world, &sample_steps, &participating, seed);
            *slots[index].lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        }
    };
    let workers = settings.jobs.min(settings.seeds.len());
    thread::scope(|scope| {
        for _ in 1..workers {
            // A thread the system refuses to start is not needed for the result: the
            // workers that did start, and this thread, take its seeds.
            if thread::Builder::new().spawn_scoped(scope, work).is_err() {
                break;
            }
        }
        work();
    });

    let mut runs = Vec::with_capacity(slots.len());
    for (slot, &seed) in slots.into_iter().zip(&settings.seeds) {
        let result = slot
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .expect("every seed is taken by a worker before the scope ends");
        runs.push(result.map_err(|source| RunError::Build { seed, source })?);
    }

    Ok(Report {
        colours: rules.colours(),
        settings: ReportSettings {
            world: [settings.world.0, settings.world.1],
            particles: settings.particles,
            dt: settings.dt,
            steps: settings.steps,
            burn_in: settings.burn_in,
            sample_every: settings.sample_every,
            samples: sample_steps.len() as u64,
            link_radius: settings.metrics.link_radius,
            min_cluster_size: settings.metrics.min_cluster_size,
            seeds: settings.seeds.clone(),
        },
        summary: summarise(&runs, &participating),
        runs,
    })
}

/// The number of metrics reported per sample.
const METRICS: usize = 6;

/// The reported metrics of one state, in the order of [`SeedMetrics`]' fields.
fn values(metrics: &Metrics) -> [f64; METRICS] {
    [
        metrics.mean_speed,
        metrics.mean_kinetic_energy,
        metrics.cluster_count as f64,
        metrics.largest_cluster_fraction,
        metrics.clustered_fraction,
        metrics.mean_cluster_size,
    ]
}

/// Runs one seed: spawn, step, sample at `sample_steps` (increasing, not empty, ending at
/// `settings.steps`), and record the per-colour counts when the settings ask for them.
/// `participating` is the set of colours for the population's two minimums.
fn run_seed(
    rules: &RuleSet,
    settings: &RunSettings,
    world: World,
    sample_steps: &[u64],
    participating: &[usize],
    seed: u64,
) -> Result<SeedRun, SimError> {
    let mut sim =
        Simulation::from_seed(world, rules.clone(), settings.particles, settings.dt, seed)?;

    let mut samples: [Vec<f64>; METRICS] =
        std::array::from_fn(|_| Vec::with_capacity(sample_steps.len()));
    let mut bin_totals: Vec<u64> = Vec::new();
    // One value per sample, and empty unless the settings ask for the group figures.
    let mut group_motion: Vec<f64> = Vec::new();
    let mut at_speed_cap: Vec<f64> = Vec::new();
    let mut population = settings.population_every.map(|every| {
        let records = settings.population_record_count() as usize;
        Population {
            every,
            // Built one by one: cloning an empty vector would not keep its reservation.
            counts: (0..rules.colours())
                .map(|_| Vec::with_capacity(records))
                .collect(),
            // The rest is filled in from the whole series once the run is over.
            survived: true,
            colours: Vec::new(),
            min_amplitude: 0.0,
            min_cycles: 0,
            // Only a rule set with energy rules has energy to report.
            energy: rules.energy().map(|_| PopulationEnergy {
                starved: 0,
                converted: 0,
                mean: (0..rules.colours())
                    .map(|_| Vec::with_capacity(records))
                    .collect(),
            }),
        }
    });
    // Reading the counts does not touch the simulation, so the state and the samples are the
    // same with and without records.
    let record = |sim: &Simulation, population: &mut Option<Population>| {
        if let Some(population) = population
            && sim.step_count() % population.every == 0
        {
            let colours = population.counts.len();
            let counts = colour_counts(sim.particles(), colours);
            for (series, count) in population.counts.iter_mut().zip(counts) {
                series.push(count);
            }
            if let Some(energy) = &mut population.energy {
                let means = mean_energy(sim.particles(), colours);
                for (series, mean) in energy.mean.iter_mut().zip(means) {
                    series.push(mean);
                }
            }
        }
    };
    record(&sim, &mut population);
    // The controller's readings, empty without an adaptation. They are taken by the core
    // during `step`; this only copies them out, so it does not touch the simulation either.
    let mut trace = Trace::default();
    // The core's two event counters as they stand after `burn_in` steps. They start at 0, so
    // this is already right for a burn-in of 0. `burn_in` is at most `steps` and the last
    // sample is at `steps`, so the loop below passes through it.
    let mut events_at_burn_in = (sim.starved(), sim.converted());
    for (index, &at) in sample_steps.iter().enumerate() {
        while sim.step_count() < at {
            sim.step();
            if sim.step_count() == settings.burn_in {
                events_at_burn_in = (sim.starved(), sim.converted());
            }
            record(&sim, &mut population);
            // The status outlives the step that made it, so the step count says whether it
            // is new.
            if let Some(adaptation) = rules.adaptation()
                && sim.step_count() % u64::from(adaptation.every) == 0
                && let Some(status) = sim.adaptation()
                && let Some(reading) = status.reading
            {
                trace.reading.push(reading);
                // Adding 0 turns a bias of -0 into 0, which would be written as `-0.0`.
                trace.bias.push(status.bias + 0.0);
            }
        }
        let metrics = measure(&sim, &settings.metrics);
        for (series, value) in samples.iter_mut().zip(values(&metrics)) {
            series.push(value);
        }
        if settings.group_metrics {
            let groups = measure_groups(&sim, &settings.metrics);
            group_motion.push(groups.group_motion);
            at_speed_cap.push(groups.at_speed_cap);
        }
        // The histogram's length depends only on the particle count, so the bins line up.
        let bins = size_histogram(&metrics.component_sizes, metrics.particles);
        if index == 0 {
            bin_totals = vec![0; bins.len()];
        }
        for (total, count) in bin_totals.iter_mut().zip(bins) {
            *total += u64::from(count);
        }
    }

    if let Some(population) = &mut population {
        let figures = population::figures(&population.counts, population.every, settings.burn_in);
        let (min_amplitude, min_cycles) =
            population::seed_minimums(&figures.colours, participating);
        population.survived = figures.survived;
        population.colours = figures.colours;
        population.min_amplitude = min_amplitude;
        // A minimum of whole cycle counts, far below 2^53: the conversion back is exact.
        population.min_cycles = min_cycles as u64;
        if let Some(energy) = &mut population.energy {
            // The counters only rise, so the differences cannot go below 0.
            energy.starved = sim.starved() - events_at_burn_in.0;
            energy.converted = sim.converted() - events_at_burn_in.1;
        }
    }

    let adaptation = rules.adaptation().map(|adaptation| {
        let mut figures = adaptation::figures(adaptation, &trace, settings.burn_in);
        figures.trace = settings.adaptation_trace.then_some(trace);
        figures
    });

    let groups = settings.group_metrics.then(|| GroupFigures {
        group_motion: spread(&group_motion).mean,
        at_speed_cap: spread(&at_speed_cap).mean,
    });

    let count = sample_steps.len() as f64;
    let series = |index: usize| -> Series {
        let values = &samples[index];
        let spread = spread(values);
        Series {
            mean: spread.mean,
            std: spread.std,
            min: spread.min,
            max: spread.max,
            last: values.last().copied().unwrap_or(0.0),
        }
    };
    Ok(SeedRun {
        seed,
        metrics: SeedMetrics {
            mean_speed: series(0),
            mean_kinetic_energy: series(1),
            cluster_count: series(2),
            largest_cluster_fraction: series(3),
            clustered_fraction: series(4),
            mean_cluster_size: series(5),
        },
        cluster_size_histogram: Histogram {
            bin_min: bin_minimums(bin_totals.len()),
            mean_count: bin_totals
                .iter()
                .map(|&total| total as f64 / count)
                .collect(),
        },
        population,
        adaptation,
        groups,
    })
}

/// The smallest size of each of `bins` histogram bins: 1, 2, 4 and so on.
fn bin_minimums(bins: usize) -> Vec<u64> {
    (0..bins).map(|bin| 1u64 << bin).collect()
}

/// Mean, population standard deviation, minimum and maximum, in two passes. All zeros for
/// no values.
pub(crate) fn spread(values: &[f64]) -> Spread {
    let Some(&first) = values.first() else {
        return Spread {
            mean: 0.0,
            std: 0.0,
            min: 0.0,
            max: 0.0,
        };
    };
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let squares: f64 = values
        .iter()
        .map(|value| (value - mean) * (value - mean))
        .sum();
    let (min, max) = values.iter().fold((first, first), |(min, max), &value| {
        (min.min(value), max.max(value))
    });
    Spread {
        mean,
        std: (squares / count).sqrt(),
        min,
        max,
    }
}

/// The colours whose populations a rule set's dynamics act on, for
/// [`population::seed_minimums`]: [`RuleSet::participating_colours`], the colours named as
/// `from` or `to` in a conversion rule, and every colour when there are none.
fn participating_colours(rules: &RuleSet) -> Vec<usize> {
    rules.participating_colours()
}

/// Each metric across seeds, from the per-seed means, the histogram averaged over seeds, and
/// the population figures when the runs have them. `participating` is the set of colours for
/// [`population::summarise`].
fn summarise(runs: &[SeedRun], participating: &[usize]) -> Summary {
    let across = |pick: fn(&SeedMetrics) -> &Series| -> Spread {
        let means: Vec<f64> = runs.iter().map(|run| pick(&run.metrics).mean).collect();
        spread(&means)
    };
    let bins = runs
        .first()
        .map_or(0, |run| run.cluster_size_histogram.mean_count.len());
    let count = runs.len() as f64;
    let mean_count = (0..bins)
        .map(|bin| {
            let total: f64 = runs
                .iter()
                .map(|run| run.cluster_size_histogram.mean_count[bin])
                .sum();
            total / count
        })
        .collect();
    Summary {
        mean_speed: across(|metrics| &metrics.mean_speed),
        mean_kinetic_energy: across(|metrics| &metrics.mean_kinetic_energy),
        cluster_count: across(|metrics| &metrics.cluster_count),
        largest_cluster_fraction: across(|metrics| &metrics.largest_cluster_fraction),
        clustered_fraction: across(|metrics| &metrics.clustered_fraction),
        mean_cluster_size: across(|metrics| &metrics.mean_cluster_size),
        cluster_size_histogram: Histogram {
            bin_min: bin_minimums(bins),
            mean_count,
        },
        population: population::summarise(runs, participating),
    }
}
