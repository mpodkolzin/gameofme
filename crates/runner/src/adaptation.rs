//! Figures derived from the readings of an adaptation controller: when the run reached the
//! band, how much of the time it held it, and what the bias did. [`score`] judges one
//! controller by those figures over several starting rule sets.
//!
//! Except for [`score`], which calls [`run`], everything here is a pure function over
//! readings that were already recorded. A [`Trace`] has one entry per reading. The controller
//! reads at the steps that are multiples of [`Adaptation::every`] and never at step 0, so
//! entry `k` belongs to step `(k + 1) * every`.
//!
//! The reading is the controller's own: the clustered share under the default cluster
//! definition for the rule set's parameters, whatever [`RunSettings::metrics`] is.
//!
//! "In the band" is [`Adaptation::contains`]. No figure is ever NaN: a share of no readings
//! is 0, and so is the bias of a run without readings.
//!
//! [`RunSettings::metrics`]: crate::RunSettings::metrics

use gameofme_sim::{Adaptation, MetricsConfig, RuleSet};
use serde::Serialize;

use crate::{RunError, RunSettings, SCHEMA_VERSION, Setting, run};

/// How many consecutive readings must be in the band for the band to count as reached.
pub const REACH_READINGS: usize = 10;

/// The smallest [`held`](AdaptationFigures::held) of any seed with which a controller passes.
pub const PASS_MIN_HELD: f64 = 0.8;

/// The largest [`held`](AdaptationFigures::held) of any control run with which a controller
/// passes. A start that holds the band without a controller proves nothing about one.
pub const PASS_MAX_CONTROL_HELD: f64 = 0.2;

/// The value of the `kind` key in the JSON of a [`ScoreReport`]. The document of a
/// [`Report`](crate::Report) has no such key.
pub const SCORE_KIND: &str = "adaptation-score";

/// Every reading of one run and the bias that followed it, in step order. The two series
/// have the same length.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Trace {
    /// The measured share of clustered particles.
    pub reading: Vec<f64>,
    /// The bias in force after the reading.
    pub bias: Vec<f32>,
}

/// How well the controller of one run reached and held its band.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AdaptationFigures {
    /// The step of the first of [`REACH_READINGS`] consecutive readings in the band, or
    /// `None` when there is no such stretch.
    pub reached_at: Option<u64>,
    /// The share of the readings at a step of at least `burn_in` that are in the band; 0
    /// when there are none. A reading exactly at `burn_in` counts, as a sample there does.
    pub held: f64,
    /// The share of all readings that are in the band; 0 when there are none.
    pub in_band: f64,
    /// The share of all readings after which the bias is at its limit, on either side; 0
    /// when there are none or `bias_limit` is 0.
    pub saturated: f64,
    /// The bias after the last reading, and so at the end of the run; 0 without readings.
    pub bias_last: f32,
    /// The smallest bias after a reading; 0 without readings. The bias of 0 that a run
    /// starts with does not count.
    pub bias_min: f32,
    /// The largest bias after a reading; 0 without readings.
    pub bias_max: f32,
    /// The readings themselves; `None`, and absent from the JSON, unless
    /// [`RunSettings::adaptation_trace`](crate::RunSettings::adaptation_trace) is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<Trace>,
}

/// The figures of one run under `adaptation`, with [`AdaptationFigures::trace`] left `None`.
/// See the [module](self) for the step each entry of `trace` belongs to.
pub fn figures(adaptation: &Adaptation, trace: &Trace, burn_in: u64) -> AdaptationFigures {
    let in_band: Vec<bool> = trace
        .reading
        .iter()
        .map(|&reading| adaptation.contains(reading))
        .collect();
    let step = |index: usize| (index as u64 + 1) * u64::from(adaptation.every);
    let limit = adaptation.bias_limit;
    let extreme = |pick: fn(f32, f32) -> f32| trace.bias.iter().copied().reduce(pick);
    AdaptationFigures {
        reached_at: in_band
            .windows(REACH_READINGS)
            .position(|stretch| stretch.iter().all(|&inside| inside))
            .map(step),
        held: share(
            in_band
                .iter()
                .enumerate()
                .filter(|&(index, _)| step(index) >= burn_in)
                .map(|(_, &inside)| inside),
        ),
        in_band: share(in_band.iter().copied()),
        saturated: share(
            trace
                .bias
                .iter()
                .map(|bias| limit > 0.0 && bias.abs() >= limit),
        ),
        bias_last: trace.bias.last().copied().unwrap_or(0.0),
        bias_min: extreme(f32::min).unwrap_or(0.0),
        bias_max: extreme(f32::max).unwrap_or(0.0),
        trace: None,
    }
}

/// The share of `true` among `flags`; 0 when there are none.
fn share(flags: impl Iterator<Item = bool>) -> f64 {
    let (mut hits, mut count) = (0u64, 0u64);
    for flag in flags {
        hits += u64::from(flag);
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        hits as f64 / count as f64
    }
}

/// The figures of one start over all seeds, each the worst one except the mean.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StartScore {
    /// The name the start was given under.
    pub name: String,
    /// The lowest [`held`](AdaptationFigures::held) of any seed.
    pub min_held: f64,
    /// The mean [`in_band`](AdaptationFigures::in_band) over the seeds.
    pub mean_in_band: f64,
    /// The latest [`reached_at`](AdaptationFigures::reached_at) of any seed, or `None` (null
    /// in the JSON) when at least one seed never reached the band.
    pub latest_reached_at: Option<u64>,
    /// The highest [`held`](AdaptationFigures::held) of any seed's control run.
    pub max_control_held: f64,
    /// The highest [`saturated`](AdaptationFigures::saturated) of any seed.
    pub max_saturated: f64,
}

impl StartScore {
    /// `controlled` and `control` have one entry per seed and are not empty.
    fn new(name: &str, controlled: &[AdaptationFigures], control: &[AdaptationFigures]) -> Self {
        StartScore {
            name: name.to_owned(),
            min_held: controlled.iter().map(|run| run.held).fold(1.0, f64::min),
            mean_in_band: mean_in_band(controlled),
            // `None` sorts below every step, so a plain maximum would hide it.
            latest_reached_at: controlled
                .iter()
                .map(|run| run.reached_at)
                .collect::<Option<Vec<u64>>>()
                .and_then(|steps| steps.into_iter().max()),
            max_control_held: control.iter().map(|run| run.held).fold(0.0, f64::max),
            max_saturated: controlled
                .iter()
                .map(|run| run.saturated)
                .fold(0.0, f64::max),
        }
    }

    /// Whether every seed of this start meets the three conditions of
    /// [`ScoreReport::passed`]. The worst seed decides each of them.
    fn passes(&self, burn_in: u64) -> bool {
        self.min_held >= PASS_MIN_HELD
            && self.latest_reached_at.is_some_and(|step| step <= burn_in)
            && self.max_control_held <= PASS_MAX_CONTROL_HELD
    }
}

/// The mean [`in_band`](AdaptationFigures::in_band) of `runs`, summed in order.
fn mean_in_band<'a>(runs: impl IntoIterator<Item = &'a AdaptationFigures>) -> f64 {
    let (mut sum, mut count) = (0.0, 0u64);
    for run in runs {
        sum += run.in_band;
        count += 1;
    }
    sum / count as f64
}

/// The settings a score was measured under, as echoed in the JSON: those of
/// [`RunSettings`] that affect it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScoreSettings {
    /// World width and height.
    pub world: [f32; 2],
    /// Particles per seed.
    pub particles: usize,
    /// The timestep.
    pub dt: f32,
    /// Steps per seed.
    pub steps: u64,
    /// The step by which the band must be reached, and from which it must be held.
    pub burn_in: u64,
    /// The seeds every start was run with.
    pub seeds: Vec<u64>,
}

/// The result of [`score`].
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreReport {
    /// The controller that was scored.
    pub controller: Adaptation,
    /// The settings of every run.
    pub settings: ScoreSettings,
    /// The mean [`in_band`](AdaptationFigures::in_band) over all starts and seeds: higher
    /// for reaching the band early and for staying in it.
    pub score: f64,
    /// Whether, for every start and seed, `held` is at least [`PASS_MIN_HELD`],
    /// `reached_at` is a step not after the burn-in, and the control's `held` is at most
    /// [`PASS_MAX_CONTROL_HELD`]. A passing controller ranks above a failing one whatever
    /// their scores.
    pub passed: bool,
    /// One entry per start, in the order given.
    pub starts: Vec<StartScore>,
}

/// The JSON document: key order is the declaration order here and in the score types.
#[derive(Serialize)]
struct ScoreDocument<'a> {
    schema: u32,
    kind: &'a str,
    controller: DocumentController<'a>,
    settings: &'a ScoreSettings,
    score: f64,
    passed: bool,
    starts: &'a [StartScore],
}

/// The controller under the keys of a rule file's `[adaptation]` table.
#[derive(Serialize)]
struct DocumentController<'a> {
    name: &'a str,
    clustered_fraction: [f32; 2],
    every: u32,
    integral_gain: f32,
    proportional_gain: f32,
    bias_limit: f32,
}

impl ScoreReport {
    /// The report as one JSON document, without a trailing newline. `name` is the
    /// controller's name. `pretty` indents it; the content is the same. The same report
    /// always gives the same bytes.
    pub fn to_json(&self, name: &str, pretty: bool) -> String {
        let document = ScoreDocument {
            schema: SCHEMA_VERSION,
            kind: SCORE_KIND,
            controller: DocumentController {
                name,
                clustered_fraction: [self.controller.low, self.controller.high],
                every: self.controller.every,
                integral_gain: self.controller.integral_gain,
                proportional_gain: self.controller.proportional_gain,
                bias_limit: self.controller.bias_limit,
            },
            settings: &self.settings,
            score: self.score,
            passed: self.passed,
            starts: &self.starts,
        };
        let json = if pretty {
            serde_json::to_string_pretty(&document)
        } else {
            serde_json::to_string(&document)
        };
        json.expect("a score report is plain structs, numbers and strings")
    }
}

/// `settings` with everything that does not affect a score set to a cheap, valid value:
/// sampling, the cluster definition of the metrics, population records, the trace and the
/// group metrics.
pub(crate) fn score_settings(settings: &RunSettings) -> RunSettings {
    RunSettings {
        sample_every: settings.steps.max(1),
        metrics: MetricsConfig {
            link_radius: 0.0,
            min_cluster_size: 10,
        },
        population_every: None,
        adaptation_trace: false,
        group_metrics: false,
        ..settings.clone()
    }
}

/// The number of readings at a step in `burn_in..=steps`, which are those
/// [`held`](AdaptationFigures::held) is a share of. There is none at step 0.
fn readings_from(burn_in: u64, steps: u64, every: u32) -> u64 {
    let every = u64::from(every);
    (steps / every).saturating_sub(burn_in.saturating_sub(1) / every)
}

/// Scores `controller` over `starts`, each a name and a rule set. The names must differ,
/// because the report identifies the starts by them.
///
/// Every start is run twice through [`run`] with the same seeds: with `controller` in place
/// of any adaptation of its own, and as the control with the same band and interval but both
/// gains at 0, so that the weights never move. [`ScoreReport`] says how the runs are judged.
///
/// Of `settings`, [`sample_every`](RunSettings::sample_every),
/// [`metrics`](RunSettings::metrics), [`population_every`](RunSettings::population_every),
/// [`adaptation_trace`](RunSettings::adaptation_trace) and
/// [`group_metrics`](RunSettings::group_metrics) are ignored, because the score reads only the
/// controller's figures. The runs follow one another and each spreads its seeds over
/// [`jobs`](RunSettings::jobs) threads, which does not affect the result.
///
/// # Errors
///
/// [`RunError::InvalidSetting`], before anything is simulated, when `starts` is empty or has
/// a name twice, when the controller or the settings are invalid, or when fewer than
/// [`REACH_READINGS`] readings fall on or after the burn-in: `held` would then be judged on
/// too little to mean anything. [`RunError::Build`] as for [`run`].
pub fn score(
    controller: &Adaptation,
    starts: &[(String, RuleSet)],
    settings: &RunSettings,
) -> Result<ScoreReport, RunError> {
    if starts.is_empty() {
        return Err(RunError::InvalidSetting {
            setting: Setting::ScoreStarts,
            message: "there are no starts; at least one is needed".to_owned(),
        });
    }
    for (index, (name, _)) in starts.iter().enumerate() {
        if starts[..index].iter().any(|(earlier, _)| earlier == name) {
            return Err(RunError::InvalidSetting {
                setting: Setting::ScoreStarts,
                message: format!(
                    "two starts are named '{name}'; the names must differ, because the \
                     report identifies the starts by them"
                ),
            });
        }
    }
    let invalid_controller = |error: gameofme_sim::SimError| RunError::InvalidSetting {
        setting: Setting::Controller,
        message: error.to_string(),
    };
    controller.validate().map_err(invalid_controller)?;
    let settings = score_settings(settings);
    settings.validate()?;
    let readings = readings_from(settings.burn_in, settings.steps, controller.every);
    if readings < REACH_READINGS as u64 {
        return Err(RunError::InvalidSetting {
            setting: Setting::BurnIn,
            message: format!(
                "steps {}, burn_in {} and the controller's every {} give too few readings \
                 from the burn-in on ({readings}); at least {REACH_READINGS} are needed, so \
                 lower burn_in or raise steps",
                settings.steps, settings.burn_in, controller.every
            ),
        });
    }

    let idle = Adaptation {
        integral_gain: 0.0,
        proportional_gain: 0.0,
        ..*controller
    };
    let figures_with = |rules: &RuleSet, adaptation: Adaptation| {
        let rules = rules
            .with_adaptation(Some(adaptation))
            .map_err(invalid_controller)?;
        let runs = run(&rules, &settings)?.runs;
        Ok(runs
            .into_iter()
            .map(|run| run.adaptation.expect("the rule set has an adaptation"))
            .collect::<Vec<_>>())
    };
    let mut results = Vec::with_capacity(starts.len());
    for (name, rules) in starts {
        results.push(StartRuns {
            name,
            controlled: figures_with(rules, *controller)?,
            control: figures_with(rules, idle)?,
        });
    }

    let (score, passed, starts) = judge(&results, settings.burn_in);
    Ok(ScoreReport {
        controller: *controller,
        settings: ScoreSettings {
            world: [settings.world.0, settings.world.1],
            particles: settings.particles,
            dt: settings.dt,
            steps: settings.steps,
            burn_in: settings.burn_in,
            seeds: settings.seeds,
        },
        score,
        passed,
        starts,
    })
}

/// The figures of one start's runs, one per seed in both lists.
struct StartRuns<'a> {
    name: &'a str,
    controlled: Vec<AdaptationFigures>,
    control: Vec<AdaptationFigures>,
}

/// The score, whether it passed, and the figures per start; see [`ScoreReport`].
fn judge(results: &[StartRuns], burn_in: u64) -> (f64, bool, Vec<StartScore>) {
    let starts: Vec<StartScore> = results
        .iter()
        .map(|start| StartScore::new(start.name, &start.controlled, &start.control))
        .collect();
    let score = mean_in_band(results.iter().flat_map(|start| &start.controlled));
    let passed = starts.iter().all(|start| start.passes(burn_in));
    (score, passed, starts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IN: f64 = 0.5;
    const OUT: f64 = 0.1;

    /// Band 0.4 to 0.6, a reading every 20 steps, limit 2.
    fn band() -> Adaptation {
        Adaptation {
            low: 0.4,
            high: 0.6,
            every: 20,
            integral_gain: 0.06,
            proportional_gain: 0.1,
            bias_limit: 2.0,
        }
    }

    /// A trace of `readings` under a bias that stays 0.
    fn readings(readings: &[f64]) -> Trace {
        Trace {
            reading: readings.to_vec(),
            bias: vec![0.0; readings.len()],
        }
    }

    /// A trace of `biases` whose readings are all in the band.
    fn biases(biases: &[f32]) -> Trace {
        Trace {
            reading: vec![IN; biases.len()],
            bias: biases.to_vec(),
        }
    }

    #[test]
    fn no_readings_give_null_and_zeros() {
        let expected = AdaptationFigures {
            reached_at: None,
            held: 0.0,
            in_band: 0.0,
            saturated: 0.0,
            bias_last: 0.0,
            bias_min: 0.0,
            bias_max: 0.0,
            trace: None,
        };
        assert_eq!(figures(&band(), &Trace::default(), 0), expected);
        assert_eq!(figures(&band(), &Trace::default(), 100), expected);
    }

    #[test]
    fn a_run_that_is_never_in_the_band_reaches_and_holds_nothing() {
        let result = figures(&band(), &readings(&[OUT; 30]), 0);
        assert_eq!(result.reached_at, None);
        assert_eq!((result.held, result.in_band), (0.0, 0.0));
    }

    #[test]
    fn nine_consecutive_readings_do_not_reach_the_band_and_ten_do() {
        assert_eq!(
            figures(&band(), &readings(&[IN; 9]), 0),
            AdaptationFigures {
                reached_at: None,
                held: 1.0,
                in_band: 1.0,
                saturated: 0.0,
                bias_last: 0.0,
                bias_min: 0.0,
                bias_max: 0.0,
                trace: None,
            }
        );
        // The first reading is at step 20, not at step 0.
        assert_eq!(
            figures(&band(), &readings(&[IN; 10]), 0).reached_at,
            Some(20)
        );

        // Nine, a miss, nine: 18 readings in the band and never ten in a row.
        let mut series = vec![IN; 9];
        series.push(OUT);
        series.extend([IN; 9]);
        assert_eq!(figures(&band(), &readings(&series), 0).reached_at, None);
        // One more completes the second stretch, whose first reading is the 11th.
        series.push(IN);
        assert_eq!(
            figures(&band(), &readings(&series), 0).reached_at,
            Some(220)
        );
        // What comes later does not move it.
        series.extend([OUT; 5]);
        series.extend([IN; 15]);
        assert_eq!(
            figures(&band(), &readings(&series), 0).reached_at,
            Some(220)
        );
    }

    #[test]
    fn reached_at_does_not_depend_on_the_burn_in() {
        assert_eq!(
            figures(&band(), &readings(&[IN; 10]), 1_000).reached_at,
            Some(20)
        );
    }

    #[test]
    fn held_counts_from_the_reading_at_the_burn_in() {
        // Steps 20, 40, 60, 80; only the one at 40 is in the band.
        let trace = readings(&[OUT, IN, OUT, OUT]);
        let held = |burn_in| figures(&band(), &trace, burn_in).held;
        assert_eq!(held(0), 0.25);
        assert_eq!(held(20), 0.25);
        assert_eq!(held(21), 1.0 / 3.0);
        assert_eq!(held(40), 1.0 / 3.0);
        assert_eq!(held(41), 0.0);
        assert_eq!(held(80), 0.0);
        // No reading that late.
        assert_eq!(held(81), 0.0);
        // The whole-run share ignores the burn-in.
        assert_eq!(figures(&band(), &trace, 81).in_band, 0.25);
    }

    #[test]
    fn the_ends_of_the_band_are_inside_as_contains_has_them() {
        // 0.4 as f64 is below 0.4 as f32, so a comparison in f64 would leave it out.
        let result = figures(&band(), &readings(&[0.4, 0.6, 0.399, 0.601]), 0);
        assert_eq!(result.in_band, 0.5);
    }

    #[test]
    fn saturated_counts_both_limits_and_nothing_near_them() {
        let limited = Adaptation {
            bias_limit: 0.1,
            ..band()
        };
        let trace = biases(&[0.1, -0.1, 0.1_f32.next_down(), 0.0]);
        let result = figures(&limited, &trace, 0);
        assert_eq!(result.saturated, 0.5);
        // It covers all readings, whatever the burn-in is.
        assert_eq!(figures(&limited, &trace, 80).saturated, 0.5);
    }

    #[test]
    fn a_limit_of_zero_is_never_saturated() {
        let held = Adaptation {
            bias_limit: 0.0,
            ..band()
        };
        assert_eq!(figures(&held, &biases(&[0.0; 5]), 0).saturated, 0.0);
    }

    #[test]
    fn the_bias_figures_cover_every_reading_and_not_the_start() {
        let result = figures(&band(), &biases(&[0.25, 0.75, 0.5]), 60);
        assert_eq!(
            (result.bias_last, result.bias_min, result.bias_max),
            (0.5, 0.25, 0.75)
        );
        let result = figures(&band(), &biases(&[-0.25, -0.75]), 0);
        assert_eq!(
            (result.bias_last, result.bias_min, result.bias_max),
            (-0.75, -0.75, -0.25)
        );
    }

    /// The figures of a run that passes with a burn-in of 1,000, exactly on two thresholds.
    fn good() -> AdaptationFigures {
        AdaptationFigures {
            reached_at: Some(1_000),
            held: 0.8,
            in_band: 0.75,
            saturated: 0.0,
            bias_last: 0.0,
            bias_min: 0.0,
            bias_max: 0.0,
            trace: None,
        }
    }

    /// The figures of a control run that passes, exactly on the threshold.
    fn idle() -> AdaptationFigures {
        AdaptationFigures {
            reached_at: None,
            held: 0.2,
            in_band: 0.9,
            saturated: 1.0,
            ..good()
        }
    }

    /// Two starts of two seeds that pass on every threshold.
    fn passing() -> [StartRuns<'static>; 2] {
        ["a", "b"].map(|name| StartRuns {
            name,
            controlled: vec![good(), good()],
            control: vec![idle(), idle()],
        })
    }

    #[test]
    fn the_readings_judged_are_counted_as_held_counts_them() {
        for every in [1, 7, 20, 300] {
            for steps in [0, 1, 19, 20, 21, 140, 200] {
                for burn_in in 0..=steps {
                    let counted = (1..=steps)
                        .filter(|step| step % u64::from(every) == 0 && *step >= burn_in)
                        .count();
                    assert_eq!(
                        readings_from(burn_in, steps, every),
                        counted as u64,
                        "every {every}, steps {steps}, burn_in {burn_in}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_score_passes_on_the_thresholds_and_each_condition_fails_alone() {
        assert!(judge(&passing(), 1_000).1);
        let bad_runs = [
            AdaptationFigures {
                held: PASS_MIN_HELD.next_down(),
                ..good()
            },
            AdaptationFigures {
                reached_at: Some(1_001),
                ..good()
            },
            // Holding the band without ever having reached it still fails.
            AdaptationFigures {
                reached_at: None,
                held: 1.0,
                ..good()
            },
        ];
        // One bad seed of one start is enough, whichever it is.
        for start in 0..2 {
            for seed in 0..2 {
                for bad in &bad_runs {
                    let mut results = passing();
                    results[start].controlled[seed] = bad.clone();
                    assert!(!judge(&results, 1_000).1, "{start} {seed} {bad:?}");
                }
                let mut results = passing();
                results[start].control[seed].held = PASS_MAX_CONTROL_HELD.next_up();
                assert!(!judge(&results, 1_000).1, "control {start} {seed}");
            }
        }
    }

    #[test]
    fn the_score_is_the_mean_share_in_the_band_and_ignores_the_control() {
        let mut results = passing();
        results[0].controlled[0].in_band = 0.25;
        results[0].controlled[1].in_band = 0.5;
        results[1].controlled[0].in_band = 1.0;
        results[1].controlled[1].in_band = 0.25;
        let (score, passed, starts) = judge(&results, 1_000);
        assert_eq!(score, 0.5);
        assert_eq!(starts[0].mean_in_band, 0.375);
        assert_eq!(starts[1].mean_in_band, 0.625);
        // The share over the whole run is not a pass condition.
        assert!(passed);
    }

    #[test]
    fn a_start_reports_its_worst_seeds() {
        let mut results = passing();
        let start = &mut results[0];
        start.controlled[0] = AdaptationFigures {
            reached_at: Some(400),
            held: 0.9,
            in_band: 0.5,
            saturated: 0.125,
            ..good()
        };
        start.controlled[1] = AdaptationFigures {
            reached_at: Some(200),
            held: 0.85,
            in_band: 1.0,
            saturated: 0.0,
            ..good()
        };
        start.control[0].held = 0.0;
        start.control[1].held = 0.1;
        let expected = StartScore {
            name: "a".to_owned(),
            min_held: 0.85,
            mean_in_band: 0.75,
            latest_reached_at: Some(400),
            max_control_held: 0.1,
            max_saturated: 0.125,
        };
        assert_eq!(judge(&results, 1_000).2[0], expected);

        // One seed that never reached the band is not hidden by the one that did.
        results[0].controlled[1].reached_at = None;
        assert_eq!(judge(&results, 1_000).2[0].latest_reached_at, None);
    }
}
