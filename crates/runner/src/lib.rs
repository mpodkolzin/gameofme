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

pub mod cli;

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use gameofme_sim::{
    Metrics, MetricsConfig, RuleSet, SimError, Simulation, World, measure, size_histogram,
};
use serde::Serialize;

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
        }
    }

    /// Checks every setting and returns the first failure, in the order: world, particles,
    /// timestep, steps, burn-in, sampling, seeds, link radius, jobs.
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
        Ok(())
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

/// One seed's result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeedRun {
    /// The seed the simulation was spawned from.
    pub seed: u64,
    /// Each metric over this seed's samples.
    pub metrics: SeedMetrics,
    /// The mean count per bin over this seed's samples.
    pub cluster_size_histogram: Histogram,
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
/// [`RunError::InvalidSetting`] when [`RunSettings::validate`] fails, before anything is
/// simulated. [`RunError::Build`] when the core cannot build a simulation.
///
/// # Cost
///
/// A step costs roughly the square of the particle count at a fixed world size, because the
/// number of neighbours of each particle grows with the density. Measured in a 1600x900
/// world: about 12.5 s per step at 100,000 particles, against a millisecond or two at 1,000.
/// The caps ([`MAX_PARTICLES`], [`MAX_STEPS`], [`MAX_SEEDS`], [`MAX_SAMPLES`]) bound each
/// setting separately, not the total work, so settings well inside them can still take days.
///
/// A sample costs about one step when the link radius is small against the world, and an
/// all-pairs pass when it is not; a link radius near the world size with many particles is
/// slow.
pub fn run(rules: &RuleSet, settings: &RunSettings) -> Result<Report, RunError> {
    settings.validate()?;
    let world = World::new(settings.world.0, settings.world.1).map_err(|error| {
        RunError::InvalidSetting {
            setting: Setting::World,
            message: error.to_string(),
        }
    })?;
    let sample_steps = settings.sample_steps();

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
            let result = run_seed(rules, settings, world, &sample_steps, seed);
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
        summary: summarise(&runs),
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

/// Runs one seed: spawn, step, sample at `sample_steps` (increasing, not empty).
fn run_seed(
    rules: &RuleSet,
    settings: &RunSettings,
    world: World,
    sample_steps: &[u64],
    seed: u64,
) -> Result<SeedRun, SimError> {
    let mut sim =
        Simulation::from_seed(world, rules.clone(), settings.particles, settings.dt, seed)?;

    let mut samples: [Vec<f64>; METRICS] =
        std::array::from_fn(|_| Vec::with_capacity(sample_steps.len()));
    let mut bin_totals: Vec<u64> = Vec::new();
    for (index, &at) in sample_steps.iter().enumerate() {
        while sim.step_count() < at {
            sim.step();
        }
        let metrics = measure(&sim, &settings.metrics);
        for (series, value) in samples.iter_mut().zip(values(&metrics)) {
            series.push(value);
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
    })
}

/// The smallest size of each of `bins` histogram bins: 1, 2, 4 and so on.
fn bin_minimums(bins: usize) -> Vec<u64> {
    (0..bins).map(|bin| 1u64 << bin).collect()
}

/// Mean, population standard deviation, minimum and maximum, in two passes. All zeros for
/// no values.
fn spread(values: &[f64]) -> Spread {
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

/// Each metric across seeds, from the per-seed means, and the histogram averaged over seeds.
fn summarise(runs: &[SeedRun]) -> Summary {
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
    }
}
