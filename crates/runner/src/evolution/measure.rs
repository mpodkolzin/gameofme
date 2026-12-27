//! The measure evolution selects by: six gates, a cell and a quality (design section 2).
//!
//! A candidate is run on several seeds, each in two runs: the standard run (2,000 steps,
//! burn-in 1,000) and the late run (8,000 steps, burn-in 7,000). [`judge`] turns the figures
//! of those runs into a [`Judged`], or into the [`Gate`] that rejects the candidate:
//!
//! | # | Gate | Rejected as |
//! |---|---|---|
//! | 1 | Each seed, both runs: mean speed at least 5 | [`Gate::Frozen`] |
//! | 2 | Each seed, both runs: mean speed at most 0.9 of the cap, at most 0.05 of the particles at the cap | [`Gate::SpeedCap`] |
//! | 3 | Each seed, both runs: clustered fraction at least 0.05, at least 3 clusters | [`Gate::Gas`] |
//! | 4 | Each seed, both runs: largest cluster at most 0.25 of the particles | [`Gate::OneClump`] |
//! | 5 | Each run: standard deviation of speed across seeds at most 0.2 of its mean | [`Gate::SeedSpread`] |
//! | 6 | Means over seeds, late against standard: see [`Drift`] | [`Gate::Drift`] |
//!
//! Every limit is itself allowed.
//!
//! # Partial figures
//!
//! The late runs cost most, so a search wants to reject a candidate before it has them all.
//! [`judge`] is built from [`check_runs`], [`check_spread`], [`ungated_cell`], [`check_drift`] and
//! [`quality_bound`], which can be called on the figures there are. `check_runs` and
//! `quality_bound` hold for any subset of the seeds and runs: a candidate they rule out stays
//! ruled out when figures are added. The other three are about means over seeds, so their
//! answer is final only when every seed has the run they look at.
//!
//! # Figures without a verdict
//!
//! A library entry is the bar that candidates are compared with, also when it fails a gate
//! itself. [`ungated_quality`] and [`ungated_cell`] give its quality and its cell from the
//! figures alone. They say nothing about whether a rule set is acceptable: a frozen or clumped
//! one has a quality too. [`judge`] is the only way to accept a candidate.
//!
//! # Figures that are missing or make no sense
//!
//! Nothing here panics, and no gap passes. No seeds is [`Gate::NoSeeds`]. A figure that is NaN,
//! infinite, negative or a share above 1 is [`Gate::Unmeasured`], from every function. A late
//! run that is needed and absent is [`Gate::MissingLate`]. A ratio to a mean of 0 fails its
//! gate. The seeds are expected to differ; that is not checked.

use std::fmt;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::{SeedRun, Spread, spread};

/// The version of the gates, the cells and the quality. It changes whenever the same figures
/// could be judged differently, so that results of two versions are never mixed.
pub const MEASURE_VERSION: u32 = 1;

/// Gate 1: the lowest mean speed.
pub(super) const MIN_SPEED: f64 = 5.0;
/// Gate 2: the highest mean speed, as a share of the speed cap.
pub(super) const MAX_SPEED_SHARE: f64 = 0.9;
/// Gate 2: the highest share of particles at the speed cap.
pub(super) const MAX_AT_SPEED_CAP: f64 = 0.05;
/// Gate 3: the lowest clustered fraction.
pub(super) const MIN_CLUSTERED: f64 = 0.05;
/// Gate 3: the lowest mean cluster count.
pub(super) const MIN_CLUSTERS: f64 = 3.0;
/// Gate 4: the highest share of particles in the largest cluster.
pub(super) const MAX_LARGEST: f64 = 0.25;
/// Gate 5: the highest standard deviation of speed across seeds, as a share of its mean.
pub(super) const MAX_SPEED_SPREAD: f64 = 0.2;
/// Gate 6: the allowed ratios of a late mean to the standard one.
pub(super) const DRIFT_RATIOS: RangeInclusive<f64> = 0.8..=1.25;
/// Gate 6: the cluster counts are compared when either run's mean is at least this.
const DRIFT_MIN_CLUSTERS: f64 = 5.0;
/// Gate 6: the largest change of the clustered fraction.
pub(super) const MAX_CLUSTERED_CHANGE: f64 = 0.10;

/// The lower edges of the cells' speed bands; the last band ends at [`SPEED_TOP`].
const SPEED_EDGES: [f64; 4] = [5.0, 15.0, 30.0, 60.0];
/// The upper end of the last speed band, inclusive.
const SPEED_TOP: f64 = 180.0;
/// The lower edges of the cells' bands of clustered fraction; the last band ends at 1.
const CLUSTERED_EDGES: [f64; 4] = [0.05, 0.30, 0.55, 0.80];

/// One of the 16 kinds of behaviour the archive keeps a best rule set for: a band of mean
/// speed and a band of clustered fraction, each numbered 0 to 3 from the lowest.
///
/// A band includes its lower edge. The speed bands start at 5, 15, 30 and 60 and end at 180;
/// the clustered bands start at 0.05, 0.30, 0.55 and 0.80 and end at 1. Both ends of the last
/// bands are included. The cell is written as its id, `s0c0` to `s3c3`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Cell {
    /// The speed band, 0 to 3.
    pub speed: u8,
    /// The clustered-fraction band, 0 to 3.
    pub clustered: u8,
}

impl Cell {
    /// The cell of a mean speed and a clustered fraction; `None` when either is outside every
    /// band or NaN.
    pub fn of(mean_speed: f64, clustered_fraction: f64) -> Option<Cell> {
        let band = |value: f64, edges: [f64; 4], top: f64| -> Option<u8> {
            if value <= top {
                // At most 3, so the cast keeps the value.
                edges
                    .iter()
                    .rposition(|&edge| value >= edge)
                    .map(|i| i as u8)
            } else {
                None
            }
        };
        Some(Cell {
            speed: band(mean_speed, SPEED_EDGES, SPEED_TOP)?,
            clustered: band(clustered_fraction, CLUSTERED_EDGES, 1.0)?,
        })
    }
}

impl fmt::Display for Cell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "s{}c{}", self.speed, self.clustered)
    }
}

impl From<Cell> for String {
    fn from(cell: Cell) -> String {
        cell.to_string()
    }
}

impl TryFrom<String> for Cell {
    type Error = String;

    fn try_from(id: String) -> Result<Cell, String> {
        (0..4)
            .flat_map(|speed| (0..4).map(move |clustered| Cell { speed, clustered }))
            .find(|cell| cell.to_string() == id)
            .ok_or_else(|| format!("'{id}' is not a cell; they are s0c0 to s3c3"))
    }
}

/// How a figure is stored: a number, or `"NaN"`, `"inf"` or `"-inf"`, which JSON has no numbers
/// for. A candidate with such a figure is [`Gate::Unmeasured`], and its record must be readable.
mod figure {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        if value.is_finite() {
            serializer.serialize_f64(*value)
        } else {
            serializer.collect_str(value)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stored {
            Number(f64),
            Text(String),
        }
        match Stored::deserialize(deserializer)? {
            Stored::Number(value) => Ok(value),
            Stored::Text(text) => match text.as_str() {
                "NaN" => Ok(f64::NAN),
                "inf" => Ok(f64::INFINITY),
                "-inf" => Ok(f64::NEG_INFINITY),
                _ => Err(D::Error::custom(format!("'{text}' is not a figure"))),
            },
        }
    }
}

/// The figures of one run of one seed, each the mean over the run's samples.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    /// Mean of [`Metrics::mean_speed`](gameofme_sim::Metrics::mean_speed).
    #[serde(with = "figure")]
    pub mean_speed: f64,
    /// Mean of [`GroupMetrics::at_speed_cap`](gameofme_sim::GroupMetrics::at_speed_cap).
    #[serde(with = "figure")]
    pub at_speed_cap: f64,
    /// Mean of [`Metrics::clustered_fraction`](gameofme_sim::Metrics::clustered_fraction).
    #[serde(with = "figure")]
    pub clustered_fraction: f64,
    /// Mean of [`Metrics::cluster_count`](gameofme_sim::Metrics::cluster_count).
    #[serde(with = "figure")]
    pub cluster_count: f64,
    /// Mean of
    /// [`Metrics::largest_cluster_fraction`](gameofme_sim::Metrics::largest_cluster_fraction).
    #[serde(with = "figure")]
    pub largest_cluster_fraction: f64,
    /// Mean of [`GroupMetrics::group_motion`](gameofme_sim::GroupMetrics::group_motion).
    #[serde(with = "figure")]
    pub group_motion: f64,
}

impl Window {
    /// The figures of a run made by [`run`](crate::run). `None` when it was made without
    /// [`RunSettings::group_metrics`](crate::RunSettings::group_metrics), and so lacks two of
    /// them.
    pub fn of(run: &SeedRun) -> Option<Window> {
        let groups = run.groups?;
        let metrics = &run.metrics;
        Some(Window {
            mean_speed: metrics.mean_speed.mean,
            at_speed_cap: groups.at_speed_cap,
            clustered_fraction: metrics.clustered_fraction.mean,
            cluster_count: metrics.cluster_count.mean,
            largest_cluster_fraction: metrics.largest_cluster_fraction.mean,
            group_motion: groups.group_motion,
        })
    }

    /// Whether every figure is one a run can give: finite, not negative, and no share above 1.
    fn is_measured(&self) -> bool {
        let shares = [
            self.at_speed_cap,
            self.clustered_fraction,
            self.largest_cluster_fraction,
            self.group_motion,
        ];
        let amounts = [self.mean_speed, self.cluster_count];
        shares.iter().all(|share| (0.0..=1.0).contains(share))
            && amounts
                .iter()
                .all(|amount| amount.is_finite() && *amount >= 0.0)
    }
}

/// The figures of one seed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedFigures {
    /// The seed both runs were spawned from.
    pub seed: u64,
    /// The standard run.
    pub standard: Window,
    /// The late run; `None` when it has not been done.
    pub late: Option<Window>,
}

impl SeedFigures {
    /// The figures of one of the two runs; `None` for a late run that has not been done.
    pub fn window(&self, run: Run) -> Option<&Window> {
        match run {
            Run::Standard => Some(&self.standard),
            Run::Late => self.late.as_ref(),
        }
    }
}

/// Which of a seed's two runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Run {
    /// 2,000 steps, burn-in 1,000.
    Standard,
    /// 8,000 steps, burn-in 7,000.
    Late,
}

/// The part of gate 6 that failed. Each compares the late run's mean over seeds with the
/// standard run's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Drift {
    /// The ratio of the speeds is outside 0.8 to 1.25.
    Speed,
    /// The ratio of the cluster counts is outside 0.8 to 1.25, and one of them is at least 5.
    ClusterCount,
    /// The clustered fractions differ by more than 0.10.
    ClusteredFraction,
}

/// Why a candidate was rejected. The numbered gates are those of design section 2.3; the
/// others reject figures that cannot be judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Gate {
    /// There are no seeds to judge.
    NoSeeds,
    /// A figure of this run is NaN, infinite, negative, or a share above 1.
    Unmeasured {
        /// The seed at fault.
        seed: u64,
        /// The run at fault.
        run: Run,
    },
    /// The late run is needed and this seed, the first such, has none.
    MissingLate {
        /// The seed without a late run.
        seed: u64,
    },
    /// Gate 1: the particles hardly move.
    Frozen {
        /// The seed at fault.
        seed: u64,
        /// The run at fault.
        run: Run,
    },
    /// Gate 2: the mean speed is close to the cap, or too many particles are at it.
    SpeedCap {
        /// The seed at fault.
        seed: u64,
        /// The run at fault.
        run: Run,
    },
    /// Gate 3: too few particles are in clusters, or there are too few clusters.
    Gas {
        /// The seed at fault.
        seed: u64,
        /// The run at fault.
        run: Run,
    },
    /// Gate 4: one cluster holds too many of the particles.
    OneClump {
        /// The seed at fault.
        seed: u64,
        /// The run at fault.
        run: Run,
    },
    /// Gate 5: the speed differs too much between seeds.
    SeedSpread {
        /// The run at fault.
        run: Run,
    },
    /// Gate 6: the late run differs too much from the standard one.
    Drift(Drift),
    /// The means over seeds are in no cell. It cannot happen after the other gates at the
    /// speed cap of 200 that evolution uses; a higher cap lets speeds above 180 through
    /// gate 2.
    NoCell,
}

/// A candidate that passed every gate.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Judged {
    /// Its cell, from the standard run's means over seeds.
    pub cell: Cell,
    /// The quality of its worst seed, which selection compares. A seed's quality is the lower
    /// `group_motion` of its two runs.
    pub lowest: f64,
    /// The mean quality over seeds.
    pub mean: f64,
}

/// Judges a candidate on the figures of all its seeds. `max_speed` is the speed cap of its
/// rule set.
///
/// # Errors
///
/// The first gate that fails, in the order: gates 1 to 4 (see [`check_runs`]), gate 5 on the
/// standard run, the cell, gate 5 on the late run, gate 6. A missing late run is found after
/// everything that can be said without it.
pub fn judge(seeds: &[SeedFigures], max_speed: f32) -> Result<Judged, Gate> {
    check_runs(seeds, max_speed)?;
    check_spread(seeds, Run::Standard)?;
    let cell = ungated_cell(seeds)?;
    check_spread(seeds, Run::Late)?;
    check_drift(seeds)?;
    let quality = quality(seeds)?;
    Ok(Judged {
        cell,
        lowest: quality.min,
        mean: mean(&quality),
    })
}

/// Gates 1 to 4 on every run there is; a missing late run is not an error here.
///
/// # Errors
///
/// The first failure: the standard runs in the order of `seeds`, then the late runs, and for
/// each run [`Gate::Unmeasured`], then the gates in order. Also [`Gate::NoSeeds`].
pub fn check_runs(seeds: &[SeedFigures], max_speed: f32) -> Result<(), Gate> {
    if seeds.is_empty() {
        return Err(Gate::NoSeeds);
    }
    for run in [Run::Standard, Run::Late] {
        for figures in seeds {
            if let Some(window) = figures.window(run) {
                check_window(figures.seed, run, window, max_speed)?;
            }
        }
    }
    Ok(())
}

/// Gates 1 to 4 on one run.
fn check_window(seed: u64, run: Run, window: &Window, max_speed: f32) -> Result<(), Gate> {
    if !window.is_measured() {
        return Err(Gate::Unmeasured { seed, run });
    }
    if window.mean_speed < MIN_SPEED {
        return Err(Gate::Frozen { seed, run });
    }
    // Written so that a cap of NaN fails; an infinite one is no cap and must not pass either.
    let below_cap = max_speed.is_finite()
        && window.mean_speed <= MAX_SPEED_SHARE * f64::from(max_speed)
        && window.at_speed_cap <= MAX_AT_SPEED_CAP;
    if !below_cap {
        return Err(Gate::SpeedCap { seed, run });
    }
    if window.clustered_fraction < MIN_CLUSTERED || window.cluster_count < MIN_CLUSTERS {
        return Err(Gate::Gas { seed, run });
    }
    if window.largest_cluster_fraction > MAX_LARGEST {
        return Err(Gate::OneClump { seed, run });
    }
    Ok(())
}

/// Gate 5 on one of the two runs: the population standard deviation of the mean speed across
/// `seeds` against its mean. One seed always passes, unless its speed is 0.
///
/// # Errors
///
/// [`Gate::SeedSpread`], or a gate for figures that cannot be judged.
pub fn check_spread(seeds: &[SeedFigures], run: Run) -> Result<(), Gate> {
    let speed = across(seeds, run, |window| window.mean_speed)?;
    // A sum of absurdly large speeds can overflow, and infinity would be within its own limit.
    let has_ratio = speed.mean.is_finite() && speed.mean > 0.0;
    if has_ratio && speed.std <= MAX_SPEED_SPREAD * speed.mean {
        Ok(())
    } else {
        Err(Gate::SeedSpread { run })
    }
}

/// Gate 6: the late run's means over `seeds` against the standard run's.
///
/// # Errors
///
/// [`Gate::Drift`] with the first part that fails, in the order of [`Drift`], or a gate for
/// figures that cannot be judged.
pub fn check_drift(seeds: &[SeedFigures]) -> Result<(), Gate> {
    let means = |pick: fn(&Window) -> f64| -> Result<(f64, f64), Gate> {
        Ok((
            mean(&across(seeds, Run::Standard, pick)?),
            mean(&across(seeds, Run::Late, pick)?),
        ))
    };
    // A standard mean of 0 has no ratio and fails.
    let steady = |(standard, late): (f64, f64)| -> bool {
        standard > 0.0 && DRIFT_RATIOS.contains(&(late / standard))
    };

    if !steady(means(|window| window.mean_speed)?) {
        return Err(Gate::Drift(Drift::Speed));
    }
    let clusters = means(|window| window.cluster_count)?;
    if clusters.0.max(clusters.1) >= DRIFT_MIN_CLUSTERS && !steady(clusters) {
        return Err(Gate::Drift(Drift::ClusterCount));
    }
    let (standard, late) = means(|window| window.clustered_fraction)?;
    if (late - standard).abs() > MAX_CLUSTERED_CHANGE {
        return Err(Gate::Drift(Drift::ClusteredFraction));
    }
    Ok(())
}

/// The cell the figures fall in, **whether or not they pass the gates**: having a cell does not
/// make a candidate acceptable, which only [`judge`] decides. It comes from the means of the
/// standard runs over `seeds`; the late runs are not looked at.
///
/// # Errors
///
/// [`Gate::NoCell`] when the means are in no cell, or a gate for figures that cannot be
/// judged.
pub fn ungated_cell(seeds: &[SeedFigures]) -> Result<Cell, Gate> {
    let speed = across(seeds, Run::Standard, |window| window.mean_speed)?;
    let clustered = across(seeds, Run::Standard, |window| window.clustered_fraction)?;
    Cell::of(mean(&speed), mean(&clustered)).ok_or(Gate::NoCell)
}

/// The highest [`Judged::lowest`] a candidate with these figures can still reach: the lowest
/// `group_motion` of every run there is. More seeds and late runs can only lower it, and with
/// all of them it is `lowest` itself.
///
/// # Errors
///
/// A gate for figures that cannot be judged; a missing late run is not one here.
pub fn quality_bound(seeds: &[SeedFigures]) -> Result<f64, Gate> {
    Ok(quality(seeds)?.min)
}

/// The spread over seeds of each seed's quality, **whether or not the figures pass the gates**:
/// a high quality here does not make a candidate acceptable, which only [`judge`] decides. For
/// figures that do pass, `min` and `mean` are [`Judged::lowest`] and [`Judged::mean`].
///
/// # Errors
///
/// [`Gate::MissingLate`] when a seed has no late run, or another gate for figures that cannot
/// be judged; never one of the numbered gates.
pub fn ungated_quality(seeds: &[SeedFigures]) -> Result<Spread, Gate> {
    // Refuses a seed without a late run, which `quality` takes for an unfinished one.
    across_values(seeds, Run::Late, |window| window.group_motion)?;
    let quality = quality(seeds)?;
    Ok(Spread {
        mean: mean(&quality),
        ..quality
    })
}

/// The spread over seeds of each seed's quality: the lowest `group_motion` of the runs there
/// are.
fn quality(seeds: &[SeedFigures]) -> Result<Spread, Gate> {
    let mut qualities = across_values(seeds, Run::Standard, |window| window.group_motion)?;
    for (figures, quality) in seeds.iter().zip(&mut qualities) {
        if let Some(late) = &figures.late {
            if !late.is_measured() {
                return Err(Gate::Unmeasured {
                    seed: figures.seed,
                    run: Run::Late,
                });
            }
            *quality = quality.min(late.group_motion);
        }
    }
    Ok(spread(&qualities))
}

/// One figure of one run of every seed, in the order of `seeds`: at least one value, and none
/// from a run with a figure that makes no sense.
fn across_values(
    seeds: &[SeedFigures],
    run: Run,
    pick: impl Fn(&Window) -> f64,
) -> Result<Vec<f64>, Gate> {
    if seeds.is_empty() {
        return Err(Gate::NoSeeds);
    }
    seeds
        .iter()
        .map(|figures| {
            let seed = figures.seed;
            let window = figures.window(run).ok_or(Gate::MissingLate { seed })?;
            if window.is_measured() {
                Ok(pick(window))
            } else {
                Err(Gate::Unmeasured { seed, run })
            }
        })
        .collect()
}

/// The spread over seeds of one figure of one run; see [`across_values`].
fn across(seeds: &[SeedFigures], run: Run, pick: impl Fn(&Window) -> f64) -> Result<Spread, Gate> {
    Ok(spread(&across_values(seeds, run, pick)?))
}

/// The mean, kept between the smallest and the largest value. Rounding can put the mean of
/// values just inside a limit a last bit outside it, for example three values of one edge of a
/// cell.
fn mean(spread: &Spread) -> f64 {
    spread.mean.clamp(spread.min, spread.max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAP: f32 = 200.0;
    const BOTH: [Run; 2] = [Run::Standard, Run::Late];

    /// Figures well inside every gate, in cell s1c1.
    const GOOD: Window = Window {
        mean_speed: 20.0,
        at_speed_cap: 0.0,
        clustered_fraction: 0.4,
        cluster_count: 20.0,
        largest_cluster_fraction: 0.1,
        group_motion: 0.3,
    };

    type Set = fn(&mut Window, f64);
    const SPEED: Set = |w, v| w.mean_speed = v;
    const CAPPED: Set = |w, v| w.at_speed_cap = v;
    const CLUSTERED: Set = |w, v| w.clustered_fraction = v;
    const COUNT: Set = |w, v| w.cluster_count = v;
    const LARGEST: Set = |w, v| w.largest_cluster_fraction = v;
    const MOTION: Set = |w, v| w.group_motion = v;
    const ALL: [Set; 6] = [SPEED, CAPPED, CLUSTERED, COUNT, LARGEST, MOTION];

    /// Three seeds, 11 to 13, with [`GOOD`] figures in both runs.
    fn good() -> Vec<SeedFigures> {
        (11..14)
            .map(|seed| SeedFigures {
                seed,
                standard: GOOD,
                late: Some(GOOD),
            })
            .collect()
    }

    fn window(figures: &mut SeedFigures, run: Run) -> &mut Window {
        match run {
            Run::Standard => &mut figures.standard,
            Run::Late => figures.late.as_mut().unwrap(),
        }
    }

    /// [`good`] with one figure of one run set per seed.
    fn with_run(run: Run, set: Set, values: [f64; 3]) -> Vec<SeedFigures> {
        let mut seeds = good();
        for (figures, value) in seeds.iter_mut().zip(values) {
            set(window(figures, run), value);
        }
        seeds
    }

    /// [`good`] with one figure set in every run.
    fn everywhere(set: Set, value: f64) -> Vec<SeedFigures> {
        let mut seeds = good();
        for figures in &mut seeds {
            set(&mut figures.standard, value);
            set(figures.late.as_mut().unwrap(), value);
        }
        seeds
    }

    fn above(value: f64) -> f64 {
        f64::from_bits(value.to_bits() + 1)
    }

    fn below(value: f64) -> f64 {
        f64::from_bits(value.to_bits() - 1)
    }

    #[test]
    fn good_figures_pass_with_their_cell_and_quality() {
        let judged = judge(&good(), CAP).unwrap();
        assert_eq!(judged.cell.to_string(), "s1c1");
        assert_eq!((judged.lowest, judged.mean), (0.3, 0.3));
    }

    #[test]
    fn gates_1_to_4_apply_to_every_seed_in_both_runs() {
        type Reject = fn(u64, Run) -> Gate;
        const FROZEN: Reject = |seed, run| Gate::Frozen { seed, run };
        const AT_CAP: Reject = |seed, run| Gate::SpeedCap { seed, run };
        const GAS: Reject = |seed, run| Gate::Gas { seed, run };
        const CLUMP: Reject = |seed, run| Gate::OneClump { seed, run };
        // (figure, the last value allowed, the first one refused, the gate).
        let limits: [(Set, f64, f64, Reject); 6] = [
            (SPEED, 5.0, below(5.0), FROZEN),
            (SPEED, 180.0, above(180.0), AT_CAP),
            (CAPPED, 0.05, above(0.05), AT_CAP),
            (CLUSTERED, 0.05, below(0.05), GAS),
            (COUNT, 3.0, below(3.0), GAS),
            (LARGEST, 0.25, above(0.25), CLUMP),
        ];
        for (index, (set, allowed, refused, reject)) in limits.into_iter().enumerate() {
            // On the limit in every run, so that gates 5 and 6 have nothing to say.
            let passed = judge(&everywhere(set, allowed), CAP);
            assert!(passed.is_ok(), "limit {index}: {passed:?}");
            for run in BOTH {
                for at in 0..3 {
                    let mut seeds = good();
                    set(window(&mut seeds[at], run), refused);
                    let expected = Err(reject(seeds[at].seed, run));
                    assert_eq!(judge(&seeds, CAP).map(|_| ()), expected, "limit {index}");
                    assert_eq!(check_runs(&seeds, CAP), expected, "limit {index}");
                }
            }
        }
    }

    #[test]
    fn gate_2_follows_the_speed_cap_and_refuses_one_that_is_no_number() {
        let slow_cap = everywhere(SPEED, 45.0);
        assert!(judge(&slow_cap, 50.0).is_ok());
        let refused = Err(Gate::SpeedCap {
            seed: 11,
            run: Run::Standard,
        });
        for cap in [49.9, 0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(judge(&slow_cap, cap), refused, "cap {cap}");
        }
    }

    #[test]
    fn gate_5_compares_the_speeds_of_the_seeds_within_each_run() {
        // Two seeds at 8 and 12: mean 10, deviation 2, on the limit.
        for run in BOTH {
            let two = |a: f64, b: f64| with_run(run, SPEED, [a, b, 0.0])[..2].to_vec();
            assert_eq!(check_spread(&two(8.0, 12.0), run), Ok(()));
            let wide = two(7.99, 12.01);
            assert_eq!(check_spread(&wide, run), Err(Gate::SeedSpread { run }));
        }
        // Through `judge`: the mean stays at 20, so gate 6 does not see it.
        for run in BOTH {
            assert!(judge(&with_run(run, SPEED, [15.5, 20.0, 24.5]), CAP).is_ok());
            assert_eq!(
                judge(&with_run(run, SPEED, [14.5, 20.0, 25.5]), CAP),
                Err(Gate::SeedSpread { run })
            );
        }
    }

    #[test]
    fn gate_6_compares_the_means_of_the_two_runs() {
        let drift = |set: Set, standard: f64, late: f64| {
            let mut seeds = everywhere(set, standard);
            for figures in &mut seeds {
                set(figures.late.as_mut().unwrap(), late);
            }
            assert_eq!(judge(&seeds, CAP).map(|_| ()), check_drift(&seeds));
            check_drift(&seeds)
        };
        let failed = |part| Err(Gate::Drift(part));

        for late in [16.0, 20.0, 25.0] {
            assert_eq!(drift(SPEED, 20.0, late), Ok(()), "{late}");
        }
        for late in [15.99, 25.01] {
            assert_eq!(drift(SPEED, 20.0, late), failed(Drift::Speed), "{late}");
        }

        for late in [16.0, 25.0] {
            assert_eq!(drift(COUNT, 20.0, late), Ok(()), "{late}");
        }
        for late in [15.99, 25.01] {
            assert_eq!(drift(COUNT, 20.0, late), failed(Drift::ClusterCount));
        }
        // Below 5 clusters in both runs the ratio is not taken; 5 in either is enough.
        assert_eq!(drift(COUNT, 3.0, 4.99), Ok(()));
        assert_eq!(drift(COUNT, 3.0, 5.0), failed(Drift::ClusterCount));
        assert_eq!(drift(COUNT, 5.0, 3.0), failed(Drift::ClusterCount));

        for (standard, late) in [(0.25, 0.35), (0.35, 0.25), (0.4, 0.499)] {
            assert_eq!(drift(CLUSTERED, standard, late), Ok(()));
        }
        for (standard, late) in [(0.4, 0.501), (0.4, 0.299)] {
            let expected = failed(Drift::ClusteredFraction);
            assert_eq!(drift(CLUSTERED, standard, late), expected);
        }

        // One seed may move more than that, as long as the mean over seeds does not.
        let one = with_run(Run::Late, CLUSTERED, [0.4, 0.4, 0.65]);
        assert!(judge(&one, CAP).is_ok());
    }

    #[test]
    fn every_cell_edge_belongs_to_the_band_above_it() {
        let speed = |value| Cell::of(value, 0.4).map(|cell| cell.speed);
        let clustered = |value| Cell::of(20.0, value).map(|cell| cell.clustered);
        for (band, edge) in [(0, 5.0), (1, 15.0), (2, 30.0), (3, 60.0)] {
            assert_eq!(speed(edge), Some(band));
            assert_eq!(speed(below(edge)), band.checked_sub(1), "{edge}");
        }
        assert_eq!(speed(180.0), Some(3));
        assert_eq!(speed(above(180.0)), None);
        for (band, edge) in [(0, 0.05), (1, 0.30), (2, 0.55), (3, 0.80)] {
            assert_eq!(clustered(edge), Some(band));
            assert_eq!(clustered(below(edge)), band.checked_sub(1), "{edge}");
        }
        assert_eq!(clustered(1.0), Some(3));
        assert_eq!(clustered(above(1.0)), None);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            assert_eq!((speed(value), clustered(value)), (None, None));
        }
    }

    #[test]
    fn cell_ids_name_the_speed_band_first() {
        assert_eq!(Cell::of(5.0, 0.05).unwrap().to_string(), "s0c0");
        assert_eq!(Cell::of(20.0, 0.9).unwrap().to_string(), "s1c3");
        assert_eq!(Cell::of(180.0, 1.0).unwrap().to_string(), "s3c3");
    }

    #[test]
    fn cells_and_figures_are_stored_so_that_they_read_back() {
        for speed in 0..4 {
            for clustered in 0..4 {
                let cell = Cell { speed, clustered };
                let text = serde_json::to_string(&cell).unwrap();
                assert_eq!(text, format!("\"{cell}\""));
                assert_eq!(serde_json::from_str::<Cell>(&text).unwrap(), cell);
            }
        }
        for id in ["s4c0", "s0c4", "", "s0c0 "] {
            assert!(serde_json::from_str::<Cell>(&format!("\"{id}\"")).is_err());
        }

        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.1, 3.0] {
            let odd = Window {
                group_motion: value,
                ..GOOD
            };
            let text = serde_json::to_string(&odd).unwrap();
            let back: Window = serde_json::from_str(&text).unwrap();
            assert_eq!(back.group_motion.to_bits(), value.to_bits(), "{text}");
            let extra = text.replace("}", ",\"more\":1}");
            assert!(serde_json::from_str::<Window>(&extra).is_err());
        }
    }

    #[test]
    fn the_cell_comes_from_the_means_of_the_standard_run() {
        // Mean 15: two of the three seeds are in band 0, and so is the whole late run.
        let mut seeds = with_run(Run::Standard, SPEED, [14.0, 14.0, 17.0]);
        for figures in &mut seeds {
            figures.late.as_mut().unwrap().mean_speed = 14.0;
        }
        assert_eq!(judge(&seeds, CAP).unwrap().cell.to_string(), "s1c1");
        seeds[2].standard.mean_speed = 16.9;
        assert_eq!(judge(&seeds, CAP).unwrap().cell.to_string(), "s0c1");
    }

    #[test]
    fn equal_seeds_on_an_edge_are_on_that_edge_for_any_number_of_seeds() {
        // The rounded mean of n equal values can miss them by a last bit.
        for count in 1..=64 {
            for (band, edge) in [(0, 0.05), (1, 0.30), (2, 0.55), (3, 0.80)] {
                let mut figures = good()[0];
                figures.standard.clustered_fraction = edge;
                let cell = ungated_cell(&vec![figures; count]).unwrap();
                assert_eq!(cell.clustered, band, "{count} seeds at {edge}");
            }
        }
    }

    #[test]
    fn a_speed_in_no_cell_is_refused_when_a_higher_cap_lets_it_through() {
        assert_eq!(judge(&everywhere(SPEED, 181.0), 400.0), Err(Gate::NoCell));
    }

    #[test]
    fn the_quality_of_a_seed_is_its_worse_run() {
        let mut seeds = with_run(Run::Standard, MOTION, [0.5, 0.25, 0.75]);
        for (figures, late) in seeds.iter_mut().zip([0.375, 0.5, 0.75]) {
            figures.late.as_mut().unwrap().group_motion = late;
        }
        // Per seed 0.375, 0.25 and 0.75.
        let judged = judge(&seeds, CAP).unwrap();
        assert_eq!(judged.lowest, 0.25);
        assert_eq!(judged.mean, 1.375 / 3.0);
        // No group motion at all is a poor quality, not a failure.
        assert_eq!(judge(&everywhere(MOTION, 0.0), CAP).unwrap().lowest, 0.0);
    }

    #[test]
    fn no_seeds_are_refused_by_every_function() {
        assert_eq!(judge(&[], CAP), Err(Gate::NoSeeds));
        assert_eq!(check_runs(&[], CAP), Err(Gate::NoSeeds));
        for run in BOTH {
            assert_eq!(check_spread(&[], run), Err(Gate::NoSeeds));
        }
        assert_eq!(check_drift(&[]), Err(Gate::NoSeeds));
        assert_eq!(ungated_cell(&[]), Err(Gate::NoSeeds));
        assert_eq!(quality_bound(&[]), Err(Gate::NoSeeds));
        assert_eq!(ungated_quality(&[]), Err(Gate::NoSeeds));
    }

    #[test]
    fn a_figure_that_is_no_measurement_is_refused_by_every_function_that_reads_its_run() {
        for (index, set) in ALL.into_iter().enumerate() {
            let is_share = ![0, 3].contains(&index);
            let mut bad = vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.001];
            if is_share {
                bad.push(1.001);
            }
            for value in bad {
                for run in BOTH {
                    let mut seeds = good();
                    set(window(&mut seeds[1], run), value);
                    let gate = Gate::Unmeasured { seed: 12, run };
                    let context = format!("figure {index} at {value}, {run:?}");
                    assert_eq!(judge(&seeds, CAP), Err(gate), "{context}");
                    assert_eq!(check_runs(&seeds, CAP), Err(gate), "{context}");
                    assert_eq!(check_spread(&seeds, run), Err(gate), "{context}");
                    assert_eq!(check_drift(&seeds), Err(gate), "{context}");
                    assert_eq!(quality_bound(&seeds), Err(gate), "{context}");
                    assert_eq!(ungated_quality(&seeds), Err(gate), "{context}");
                    if run == Run::Standard {
                        assert_eq!(ungated_cell(&seeds), Err(gate), "{context}");
                    }
                }
            }
        }
    }

    #[test]
    fn means_of_zero_fail_the_gates_that_divide_by_them() {
        let still = everywhere(SPEED, 0.0);
        for run in BOTH {
            assert_eq!(check_spread(&still, run), Err(Gate::SeedSpread { run }));
        }
        assert_eq!(check_drift(&still), Err(Gate::Drift(Drift::Speed)));
        let appeared = with_run(Run::Standard, COUNT, [0.0; 3]);
        assert_eq!(
            check_drift(&appeared),
            Err(Gate::Drift(Drift::ClusterCount))
        );
    }

    #[test]
    fn huge_figures_do_not_panic() {
        let huge = everywhere(SPEED, f64::MAX);
        assert_eq!(ungated_cell(&huge), Err(Gate::NoCell));
        assert!(check_spread(&huge, Run::Standard).is_err());
        assert!(judge(&huge, f32::MAX).is_err());
    }

    #[test]
    fn a_missing_late_run_is_refused_after_what_the_standard_runs_show() {
        let mut seeds = good();
        seeds[1].late = None;
        assert_eq!(judge(&seeds, CAP), Err(Gate::MissingLate { seed: 12 }));
        assert_eq!(check_drift(&seeds), Err(Gate::MissingLate { seed: 12 }));

        let mut slow = seeds.clone();
        slow[2].standard.mean_speed = 1.0;
        let run = Run::Standard;
        assert_eq!(judge(&slow, CAP), Err(Gate::Frozen { seed: 13, run }));
        seeds[0].standard.mean_speed = 60.0;
        assert_eq!(judge(&seeds, CAP), Err(Gate::SeedSpread { run }));
    }

    #[test]
    fn figures_that_fail_the_gates_still_have_a_quality_and_a_cell() {
        let motion = with_run(Run::Late, MOTION, [0.1, 0.2, 0.6]);
        let judged = judge(&motion, CAP).unwrap();
        let quality = ungated_quality(&motion).unwrap();
        assert_eq!((quality.min, quality.max), (0.1, 0.3));
        assert_eq!((quality.min, quality.mean), (judged.lowest, judged.mean));
        assert_eq!(ungated_cell(&motion), Ok(judged.cell));

        // One change for each numbered gate; none reaches the quality or the cell.
        let changes: [(Run, Set, [f64; 3]); 6] = [
            (Run::Late, SPEED, [1.0, 20.0, 20.0]),
            (Run::Standard, CAPPED, [0.5, 0.0, 0.0]),
            (Run::Standard, COUNT, [1.0, 20.0, 20.0]),
            (Run::Late, LARGEST, [0.9, 0.1, 0.1]),
            (Run::Standard, SPEED, [6.0, 20.0, 40.0]),
            (Run::Late, COUNT, [4.0, 4.0, 4.0]),
        ];
        for (run, set, values) in changes {
            let mut failing = motion.clone();
            for (figures, value) in failing.iter_mut().zip(values) {
                set(window(figures, run), value);
            }
            assert!(judge(&failing, CAP).is_err());
            assert_eq!(ungated_quality(&failing), Ok(quality));
            assert_eq!(ungated_cell(&failing), Ok(judged.cell));
        }

        // Unfinished figures have no quality, and a speed below every band has no cell.
        let mut unfinished = motion.clone();
        unfinished[1].late = None;
        let missing = Err(Gate::MissingLate { seed: 12 });
        assert_eq!(ungated_quality(&unfinished), missing);
        let still = everywhere(SPEED, 1.0);
        assert_eq!(ungated_cell(&still), Err(Gate::NoCell));
        assert!(ungated_quality(&still).is_ok());
    }

    #[test]
    fn partial_figures_give_the_gates_the_cell_and_a_bound_on_the_quality() {
        let mut whole = with_run(Run::Standard, MOTION, [0.5, 0.4, 0.6]);
        for (figures, late) in whole.iter_mut().zip([0.3, 0.7, 0.2]) {
            figures.late.as_mut().unwrap().group_motion = late;
        }
        let judged = judge(&whole, CAP).unwrap();

        // The stages of design section 5.1: standard on seed 1, standard on all, late on
        // seed 1, late on all.
        let mut partial = whole.clone();
        for figures in &mut partial {
            figures.late = None;
        }
        assert_eq!(check_runs(&partial[..1], CAP), Ok(()));
        assert_eq!(quality_bound(&partial[..1]), Ok(0.5));
        assert_eq!(check_runs(&partial, CAP), Ok(()));
        assert_eq!(check_spread(&partial, Run::Standard), Ok(()));
        assert_eq!(ungated_cell(&partial), Ok(judged.cell));
        assert_eq!(quality_bound(&partial), Ok(0.4));
        partial[0].late = whole[0].late;
        assert_eq!(check_runs(&partial, CAP), Ok(()));
        assert_eq!(quality_bound(&partial), Ok(0.3));
        assert_eq!(quality_bound(&whole), Ok(judged.lowest));
        assert_eq!(judged.lowest, 0.2);

        // A late run that fails a gate is seen without the other seeds' late runs.
        partial[0].late.as_mut().unwrap().largest_cluster_fraction = 0.3;
        let run = Run::Late;
        assert_eq!(
            check_runs(&partial, CAP),
            Err(Gate::OneClump { seed: 11, run })
        );
    }
}
