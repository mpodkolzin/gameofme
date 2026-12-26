//! Figures derived from a population series: whether every colour survived, how far each
//! colour's share swings, and whether it cycles.
//!
//! Everything here is a pure function over counts that were already recorded; nothing steps
//! a simulation. A series is `counts[c][k]`, the number of particles of colour `c` at record
//! `k`, and record `k` is the state after `k * every` steps (see
//! [`Population`](crate::Population)).
//!
//! # The window
//!
//! The per-colour figures use only the records at a step of at least `burn_in`: those with
//! `k * every >= burn_in`. [`survived`] is the one figure that ignores the window.
//!
//! # Shares
//!
//! A share is a count divided by the particle count, and the particle count is the sum of
//! record 0 over all colours (it is fixed for a run). With no particles every share is 0.
//!
//! # Cycles
//!
//! A cycle is counted from up-crossings of a band around the colour's mean count over the
//! window, `mean - 0.25 * std` to `mean + 0.25 * std` (population standard deviation). The
//! series makes an up-crossing at the first record strictly above the band after a record
//! strictly below it; see [`up_crossings`]. The band keeps noise around the mean from
//! counting as a swing.
//!
//! # Phase
//!
//! The phase reference is colour 0, always, so that phases from different seeds and rule
//! sets are measured against the same colour. Each of a colour's up-crossings at or after
//! colour 0's first gives a delay: the steps since colour 0's latest up-crossing at or before
//! it, over colour 0's period, with whole periods dropped. That is a fraction of a turn in
//! `[0, 1)`, and the phase is the circular mean of those fractions (the direction of the
//! mean of their unit vectors), so delays that jitter around a whole period average to about
//! 0 and not to about a half. See [`figures`] for when it is 0.
//!
//! The circular mean uses `sin`, `cos` and `atan2` from the platform's maths library, so a
//! phase is the same for the same build and machine, and may differ in its last digits on
//! another.
//!
//! # Undefined is 0
//!
//! No figure is ever NaN or infinite. Where a figure has no meaning it is 0:
//!
//! - An empty window (`burn_in` beyond the last record) gives 0 for every per-colour figure.
//! - One record in the window gives the three shares of that record, and 0 for the rest.
//! - A constant series has a deviation of exactly 0, so the band is a point, nothing is
//!   strictly below it, and amplitude, cycles, period and phase are exactly 0.
//! - Fewer than two up-crossings give a period of 0.
//! - When colour 0 has fewer than two up-crossings there is no period to measure against,
//!   and every colour's phase is 0, whatever the other colours do.
//! - A colour with no up-crossing at or after colour 0's first, or whose delays point in no
//!   direction (see [`PHASE_MIN_RESULTANT`]), has a phase of 0.
//!
//! Series of unequal length are read up to the shortest, and an `every` of 0 is read as 1;
//! the runner produces neither.

use serde::Serialize;

use crate::{SeedRun, Spread, spread};

/// Half the width of the band an up-crossing must cross, in standard deviations.
pub const BAND: f64 = 0.25;

/// The shortest mean vector that still has a direction, for the circular mean behind a
/// [phase](ColourFigures::phase). Each delay is a unit vector; when the mean of those
/// vectors is shorter than this (delays spread evenly round the period, for example
/// alternating between in phase and half a period late), its direction is rounding error
/// and the phase is reported as 0.
///
/// The rounding error of the mean of up to 100,000 unit vectors (the cap on records) is at
/// most about 1e-11, a hundred times below this, and delays with any real agreement give a
/// length far above it.
pub const PHASE_MIN_RESULTANT: f64 = 1e-9;

/// The figures of one colour over the window. See the [module](self) for the definitions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ColourFigures {
    /// The smallest share of the particles this colour held.
    pub min_share: f64,
    /// The largest share.
    pub max_share: f64,
    /// The mean share over the window's records.
    pub mean_share: f64,
    /// `max_share - min_share`; exactly 0 for a constant series.
    pub amplitude: f64,
    /// The number of up-crossings minus one, and 0 when there are none: the number of whole
    /// swings seen from one up-crossing to the next.
    pub cycles: u64,
    /// The mean number of steps between consecutive up-crossings; 0 when there are fewer
    /// than two.
    pub period_steps: f64,
    /// How far this colour's up-crossings trail colour 0's, as a fraction of colour 0's
    /// period, in `[0, 1)`: the circular mean of the delays. 0 when undefined, and always 0
    /// for colour 0. See [`figures`].
    pub phase: f64,
}

impl ColourFigures {
    /// The figures of a colour with nothing to measure.
    const ZERO: ColourFigures = ColourFigures {
        min_share: 0.0,
        max_share: 0.0,
        mean_share: 0.0,
        amplitude: 0.0,
        cycles: 0,
        period_steps: 0.0,
        phase: 0.0,
    };
}

/// The figures of one run's series.
#[derive(Debug, Clone, PartialEq)]
pub struct Figures {
    /// See [`survived`].
    pub survived: bool,
    /// One entry per colour, in colour order.
    pub colours: Vec<ColourFigures>,
}

/// The population figures across seeds, reported as `summary.population`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PopulationSummary {
    /// The fraction of the seeds whose run [`survived`].
    pub survival_fraction: f64,
    /// Across all seeds, surviving or not: each seed's smallest amplitude among the
    /// participating colours.
    pub min_amplitude: Spread,
    /// Across all seeds, surviving or not: each seed's smallest cycle count among the
    /// participating colours.
    pub min_cycles: Spread,
}

/// The index of the first record in the window: the first `k` with `k * every >= burn_in`.
/// It may be past the last record, which means an empty window.
pub fn window_start(every: u64, burn_in: u64) -> usize {
    usize::try_from(burn_in.div_ceil(every.max(1))).unwrap_or(usize::MAX)
}

/// Whether every colour present at step 0 is present at the last record.
///
/// - Only the first and the last record are read, whatever the window is: a colour that
///   reaches 0 in between and is back at the last record has survived.
/// - A colour with no particles at step 0 cannot die, so it is not looked at.
/// - With no records, no colours or no particles there is nothing to lose, and the answer is
///   `true`.
pub fn survived(counts: &[Vec<u32>]) -> bool {
    counts
        .iter()
        .all(|series| match (series.first(), series.last()) {
            (Some(&first), Some(&last)) => first == 0 || last > 0,
            _ => true,
        })
}

/// The records at which `series` makes an up-crossing, as indices into `series`, increasing.
///
/// With `mean` and `std` the mean and population standard deviation of the whole slice, a
/// record is an up-crossing when it is strictly above `mean + 0.25 * std` and, since the
/// previous up-crossing (or the start), some record was strictly below `mean - 0.25 * std`.
/// A series that starts above the band therefore has to dip below it before its first
/// up-crossing counts, and one steady climb from below to above is one up-crossing.
///
/// Empty for an empty or a constant slice.
pub fn up_crossings(series: &[u32]) -> Vec<usize> {
    let (Some(&min), Some(&max)) = (series.iter().min(), series.iter().max()) else {
        return Vec::new();
    };
    // A constant series has no swing. Its deviation is exactly 0 anyway (the sum of equal
    // whole numbers divides back exactly); this states it without leaning on that.
    if min == max {
        return Vec::new();
    }
    let values: Vec<f64> = series.iter().map(|&count| f64::from(count)).collect();
    let stats = spread(&values);
    let low = stats.mean - BAND * stats.std;
    let high = stats.mean + BAND * stats.std;

    let mut crossings = Vec::new();
    let mut was_below = false;
    for (index, &value) in values.iter().enumerate() {
        if value < low {
            was_below = true;
        } else if value > high && was_below {
            crossings.push(index);
            was_below = false;
        }
    }
    crossings
}

/// The mean spacing of `crossings` (record indices, increasing) in steps; 0 when there are
/// fewer than two.
fn period_steps(crossings: &[usize], every: u64) -> f64 {
    match (crossings.first(), crossings.last()) {
        (Some(&first), Some(&last)) if crossings.len() >= 2 => {
            (last - first) as f64 * every as f64 / (crossings.len() - 1) as f64
        }
        _ => 0.0,
    }
}

/// The phase of a colour with up-crossings `crossings` against a reference colour with
/// up-crossings `reference` and period `reference_period` (in steps, above 0).
///
/// Each of the colour's up-crossings that has a reference up-crossing at or before it gives
/// a delay, the steps since the latest such one, and from it a fraction `f` in `[0, 1)`: the
/// delay over the reference's period, with whole periods dropped. The phase is the circular
/// mean of the fractions, `atan2(mean sin 2 pi f, mean cos 2 pi f) / 2 pi`, moved into
/// `[0, 1)`.
///
/// 0 when no up-crossing has a reference before it, and when the mean vector is shorter than
/// [`PHASE_MIN_RESULTANT`]. Never NaN: every term is a sine or cosine of a finite angle.
fn phase(crossings: &[usize], reference: &[usize], reference_period: f64, every: u64) -> f64 {
    let mut sines = 0.0;
    let mut cosines = 0.0;
    let mut delays = 0u64;
    for &at in crossings {
        // `reference` is increasing, so this is the number of entries at or before `at`.
        let before = reference.partition_point(|&other| other <= at);
        if before > 0 {
            let delay = (at - reference[before - 1]) as f64 * every as f64;
            let turns = delay / reference_period;
            let angle = std::f64::consts::TAU * (turns - turns.floor());
            sines += angle.sin();
            cosines += angle.cos();
            delays += 1;
        }
    }
    if delays == 0 {
        return 0.0;
    }
    let sine = sines / delays as f64;
    let cosine = cosines / delays as f64;
    let length = sine.hypot(cosine);
    // The NaN arm is for a period of 0, which the caller does not pass.
    if length.is_nan() || length < PHASE_MIN_RESULTANT {
        return 0.0;
    }
    // `atan2` gives -0.5 to 0.5 of a turn; the negative half is the late half.
    let turn = sine.atan2(cosine) / std::f64::consts::TAU;
    let fraction = if turn < 0.0 { turn + 1.0 } else { turn };
    // Guards the half-open range: a turn just below 0 rounds up to 1 when 1 is added.
    if (0.0..1.0).contains(&fraction) {
        fraction
    } else {
        0.0
    }
}

/// The figures of one run's series. `every` is the number of steps between records and
/// `burn_in` sets the window; see the [module](self) for the window, the shares and the
/// cycle definition.
///
/// The phase reference is colour 0, always, and its own phase is 0. When colour 0 has fewer
/// than two up-crossings in the window there is no period to measure against, and every
/// colour's phase is 0, however the other colours cycle. See the [module](self) for how a
/// phase is averaged.
pub fn figures(counts: &[Vec<u32>], every: u64, burn_in: u64) -> Figures {
    let every = every.max(1);
    let records = counts.iter().map(Vec::len).min().unwrap_or(0);
    let start = window_start(every, burn_in).min(records);
    let particles: u64 = if records == 0 {
        0
    } else {
        counts.iter().map(|series| u64::from(series[0])).sum()
    };
    let share = |count: f64| -> f64 {
        if particles == 0 {
            0.0
        } else {
            count / particles as f64
        }
    };

    let windows: Vec<&[u32]> = counts
        .iter()
        .map(|series| &series[start..records])
        .collect();
    let crossings: Vec<Vec<usize>> = windows.iter().map(|window| up_crossings(window)).collect();
    let reference = crossings.first().filter(|crossings| crossings.len() >= 2);
    let reference_period = reference.map_or(0.0, |crossings| period_steps(crossings, every));

    let colours = windows
        .iter()
        .zip(&crossings)
        .enumerate()
        .map(|(colour, (window, crossings))| {
            let (Some(&min), Some(&max)) = (window.iter().min(), window.iter().max()) else {
                return ColourFigures::ZERO;
            };
            let total: u64 = window.iter().map(|&count| u64::from(count)).sum();
            let min_share = share(f64::from(min));
            let max_share = share(f64::from(max));
            ColourFigures {
                min_share,
                max_share,
                // A constant series gives exactly its one share: the sum of equal whole
                // numbers divides back exactly.
                mean_share: share(total as f64 / window.len() as f64),
                amplitude: max_share - min_share,
                cycles: crossings.len().saturating_sub(1) as u64,
                period_steps: period_steps(crossings, every),
                phase: match reference {
                    // Colour 0 is the reference: 0 by definition, not by arithmetic.
                    Some(reference) if colour > 0 => {
                        phase(crossings, reference, reference_period, every)
                    }
                    _ => 0.0,
                },
            }
        })
        .collect();

    Figures {
        survived: survived(counts),
        colours,
    }
}

/// One seed's two summary figures: the smallest amplitude and the smallest cycle count among
/// the colours in `participating` (colour indices). The colours a rule set's dynamics act on
/// are the ones worth asking "did they all swing"; a bystander colour is constant and would
/// pin both minimums at 0.
///
/// Indices past the end of `colours` are ignored. `(0.0, 0.0)` when no listed colour exists.
/// A participating colour that has no particles counts like any other, so it gives 0.
///
/// The runner stores the pair in [`Population::min_amplitude`](crate::Population) and
/// [`Population::min_cycles`](crate::Population), from the same set of colours it gives
/// [`summarise`].
pub fn seed_minimums(colours: &[ColourFigures], participating: &[usize]) -> (f64, f64) {
    let mut listed = participating
        .iter()
        .filter_map(|&colour| colours.get(colour));
    let Some(first) = listed.next() else {
        return (0.0, 0.0);
    };
    let (amplitude, cycles) = listed.fold((first.amplitude, first.cycles), |(a, c), colour| {
        (a.min(colour.amplitude), c.min(colour.cycles))
    });
    (amplitude, cycles as f64)
}

/// The population figures across `runs`, or `None` when no run has a population (the series
/// was not asked for). Runs without a population are left out; [`run`](crate::run) gives
/// either all or none.
///
/// `participating` is the set of colours for [`seed_minimums`]. The spreads are over every
/// seed, surviving or not.
pub fn summarise(runs: &[SeedRun], participating: &[usize]) -> Option<PopulationSummary> {
    let populations: Vec<_> = runs
        .iter()
        .filter_map(|run| run.population.as_ref())
        .collect();
    if populations.is_empty() {
        return None;
    }
    let survivors = populations
        .iter()
        .filter(|population| population.survived)
        .count();
    let (amplitudes, cycles): (Vec<f64>, Vec<f64>) = populations
        .iter()
        .map(|population| seed_minimums(&population.colours, participating))
        .unzip();
    Some(PopulationSummary {
        survival_fraction: survivors as f64 / populations.len() as f64,
        min_amplitude: spread(&amplitudes),
        min_cycles: spread(&cycles),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Histogram, Population, SeedMetrics, Series};

    /// The distance between two phases round the circle: 0.98 and 0.01 are 0.03 apart.
    fn turn_distance(a: f64, b: f64) -> f64 {
        let apart = (a - b).abs();
        apart.min(1.0 - apart)
    }

    /// A square wave of 100 over a period of 10 records, `cycles` of them: in cycle `c` it
    /// is 0 until record `10 c + rise(c)` and 100 from there to the cycle's end. With every
    /// rise at 1 or later, its up-crossings are exactly those records.
    fn square(cycles: usize, rise: impl Fn(usize) -> usize) -> Vec<u32> {
        (0..10 * cycles)
            .map(|k| if k % 10 >= rise(k / 10) { 100 } else { 0 })
            .collect()
    }

    /// What is left of 300 particles beside two series.
    fn rest_of_300(first: &[u32], second: &[u32]) -> Vec<u32> {
        first.iter().zip(second).map(|(a, b)| 300 - a - b).collect()
    }

    /// `mean + swing * sin(2 pi (k - shift) / period)` for records `k` in `0..records`,
    /// rounded to a whole count.
    fn sine(mean: f64, swing: f64, period: f64, shift: f64, records: usize) -> Vec<u32> {
        (0..records)
            .map(|k| {
                let angle = std::f64::consts::TAU * (k as f64 - shift) / period;
                (mean + swing * angle.sin()).round() as u32
            })
            .collect()
    }

    fn assert_finite(figures: &Figures) {
        for colour in &figures.colours {
            for value in [
                colour.min_share,
                colour.max_share,
                colour.mean_share,
                colour.amplitude,
                colour.period_steps,
                colour.phase,
            ] {
                assert!(value.is_finite(), "{colour:?}");
            }
            assert!((0.0..1.0).contains(&colour.phase), "{colour:?}");
        }
    }

    #[test]
    fn a_constant_series_has_amplitude_cycles_period_and_phase_of_exactly_zero() {
        // 30, 70 and 0 of 100 particles; 0.3 and 0.7 are not exact in binary, so this also
        // checks that the mean of equal shares is that share and not one bit off.
        let counts = vec![vec![30; 7], vec![70; 7], vec![0; 7]];
        let result = figures(&counts, 10, 20);
        assert!(result.survived);
        let expected = |share: f64| ColourFigures {
            min_share: share,
            max_share: share,
            mean_share: share,
            amplitude: 0.0,
            cycles: 0,
            period_steps: 0.0,
            phase: 0.0,
        };
        assert_eq!(
            result.colours,
            vec![
                expected(30.0 / 100.0),
                expected(70.0 / 100.0),
                expected(0.0)
            ]
        );
        for series in &counts {
            assert_eq!(up_crossings(series), Vec::<usize>::new());
        }
        // Awkward counts: thirds and sevenths of the total.
        for (count, total) in [(1u32, 3u32), (3, 7), (333, 1000), (1, 1_000_000)] {
            for records in [1, 2, 3, 7, 10, 601] {
                let counts = vec![vec![count; records], vec![total - count; records]];
                let result = figures(&counts, 1, 0);
                let share = f64::from(count) / f64::from(total);
                assert_eq!(result.colours[0], expected(share), "{count}/{total}");
            }
        }
    }

    #[test]
    fn a_sampled_sine_gives_its_period_cycles_and_amplitude() {
        // Colour 0 is 500 + 300 sin(2 pi k / 20) of 1000 particles, recorded every 10 steps
        // for k = 0..=100: five periods of 200 steps. Colour 1 is the rest, so it is the
        // same sine half a period late.
        //
        // The deviation is about 212, so the band is about 447 to 553.
        // Colour 0 starts in the band at 500 and rises, which is not an up-crossing: it has
        // not been below yet. It is first below at k = 11 (407) and first above after that
        // at k = 21 (593), then at 41, 61 and 81. The rise at k = 101 is not recorded.
        // That is 4 up-crossings: 3 cycles, 200 steps apart.
        // Colour 1 is below at k = 1 (407) and above at k = 11 (593), then 31, 51, 71, 91:
        // 5 up-crossings, 4 cycles, 200 steps apart.
        let first = sine(500.0, 300.0, 20.0, 0.0, 101);
        let second: Vec<u32> = first.iter().map(|&count| 1000 - count).collect();
        assert_eq!(first[..6], [500, 593, 676, 743, 785, 800]);
        assert_eq!(up_crossings(&first), [21, 41, 61, 81]);
        assert_eq!(up_crossings(&second), [11, 31, 51, 71, 91]);

        let result = figures(&[first, second], 10, 0);
        assert_finite(&result);
        assert!(result.survived);
        let [a, b] = result.colours[..] else {
            panic!("two colours")
        };
        assert_eq!((a.min_share, a.max_share), (0.2, 0.8));
        assert_eq!(a.amplitude, 0.8 - 0.2);
        assert!((a.amplitude - 0.6).abs() < 1e-12);
        // 101 records: five whole periods, whose mean is 500, and one more record of 500.
        assert!((a.mean_share - 0.5).abs() < 1e-12, "{}", a.mean_share);
        assert_eq!((a.cycles, a.period_steps, a.phase), (3, 200.0, 0.0));

        assert_eq!((b.min_share, b.max_share), (0.2, 0.8));
        assert_eq!((b.cycles, b.period_steps), (4, 200.0));
        // Colour 1's crossing at 11 has no crossing of colour 0 before it. The other four
        // each come 10 records, 100 steps, after one: half of the 200-step period. Four
        // equal delays have a mean vector of length 1, and its direction is half a turn.
        assert!((b.phase - 0.5).abs() < 1e-12, "{}", b.phase);
    }

    #[test]
    fn the_window_drops_the_records_before_burn_in() {
        let first = sine(500.0, 300.0, 20.0, 0.0, 101);
        let second: Vec<u32> = first.iter().map(|&count| 1000 - count).collect();
        let counts = [first.clone(), second];
        // Burn-in 300 with records every 10 steps: the window starts at record 30, where the
        // sine is at 500 going down. Indices below are within the window. Colour 0 is below
        // from record 31 and above at 41, 61 and 81: window indices 11, 31 and 51.
        assert_eq!(window_start(10, 300), 30);
        assert_eq!(window_start(10, 291), 30);
        assert_eq!(window_start(10, 301), 31);
        assert_eq!(window_start(10, 0), 0);
        assert_eq!(up_crossings(&first[30..]), [11, 31, 51]);
        let result = figures(&counts, 10, 300);
        assert_eq!(result.colours[0].cycles, 2);
        assert_eq!(result.colours[0].period_steps, 200.0);
        // A window of a quarter period at the end (records 95..=100: 200 rising to 500) is a
        // climb with no dip before it.
        let tail = figures(&counts, 10, 950);
        assert_eq!(tail.colours[0].min_share, 0.2);
        assert_eq!(tail.colours[0].max_share, 0.5);
        assert_eq!(tail.colours[0].cycles, 0);
        assert_eq!(tail.colours[0].period_steps, 0.0);
    }

    #[test]
    fn three_sines_a_third_of_a_period_apart_have_phases_0_a_third_and_two_thirds() {
        // 1000 + 300 sin(2 pi (k - shift) / 30) with shifts 0, 10 and 20 records, recorded
        // every 10 steps for k = 0..=150: a period of 300 steps.
        //
        // The band is about 947 to 1053, and one record from the mean the sine is at 62.
        // Colour 0 starts at the mean, is first below at k = 16 and above at 31, 61, 91
        // and 121: 4 up-crossings. Colour 1 starts below and is above at 11, 41, 71, 101
        // and 131. Colour 2 starts above, is below at k = 6 and above at 21, 51, 81, 111
        // and 141.
        let counts: Vec<Vec<u32>> = [0.0, 10.0, 20.0]
            .iter()
            .map(|&shift| sine(1000.0, 300.0, 30.0, shift, 151))
            .collect();
        assert_eq!(up_crossings(&counts[0]), [31, 61, 91, 121]);
        assert_eq!(up_crossings(&counts[1]), [11, 41, 71, 101, 131]);
        assert_eq!(up_crossings(&counts[2]), [21, 51, 81, 111, 141]);

        let result = figures(&counts, 10, 0);
        assert_finite(&result);
        let cycles: Vec<u64> = result.colours.iter().map(|colour| colour.cycles).collect();
        assert_eq!(cycles, [3, 4, 4]);
        for colour in &result.colours {
            assert_eq!(colour.period_steps, 300.0);
            // The peak falls between two records: the nearest are at sin(84 degrees), 298
            // above and below the mean of 1000, of 3000 particles.
            assert!(
                (colour.amplitude - 596.0 / 3000.0).abs() < 1e-12,
                "{colour:?}"
            );
        }
        // Colour 1's crossings at 41, 71, 101 and 131 each come 10 records after one of
        // colour 0's, and colour 2's at 51, 81, 111 and 141 each 20 records after: 100 and
        // 200 steps of 300. The circular mean goes through sin, cos and atan2, so a third is
        // met to rounding and not to the bit; colour 0 is exactly 0.
        assert_eq!(result.colours[0].phase, 0.0);
        let (second, third) = (result.colours[1].phase, result.colours[2].phase);
        assert!((second - 1.0 / 3.0).abs() < 1e-12, "{second}");
        assert!((third - 2.0 / 3.0).abs() < 1e-12, "{third}");

        // All three participate, so the seed's minimums are colour 0's 3 cycles and the
        // smallest amplitude.
        let (amplitude, cycles) = seed_minimums(&result.colours, &[0, 1, 2]);
        assert_eq!(cycles, 3.0);
        assert!((amplitude - 596.0 / 3000.0).abs() < 1e-12);
    }

    #[test]
    fn the_phase_reference_is_colour_0_and_without_its_period_every_phase_is_zero() {
        let sines = [0.0, 10.0, 20.0].map(|shift| sine(1000.0, 300.0, 30.0, shift, 151));

        // The three sines behind a constant colour 0. Colours 1 to 3 each have four or five
        // up-crossings, but colour 0 has none, so there is nothing to measure against. No
        // other colour stands in as the reference.
        let mut counts = vec![vec![500; 151]];
        counts.extend(sines.clone());
        let result = figures(&counts, 10, 0);
        assert_finite(&result);
        let cycles: Vec<u64> = result.colours.iter().map(|colour| colour.cycles).collect();
        assert_eq!(cycles, [0, 3, 4, 4]);
        let phases: Vec<f64> = result.colours.iter().map(|colour| colour.phase).collect();
        assert_eq!(phases, [0.0; 4]);

        // Colour 0 with one up-crossing, a step from 400 to 600 at record 75, while colours
        // 1 and 2 cycle. One up-crossing is not a period: every phase is 0.
        let step: Vec<u32> = (0..151).map(|k| if k < 75 { 400 } else { 600 }).collect();
        assert_eq!(up_crossings(&step), [75]);
        let counts = vec![step, sines[1].clone(), sines[2].clone()];
        let result = figures(&counts, 10, 0);
        assert_finite(&result);
        let cycles: Vec<u64> = result.colours.iter().map(|colour| colour.cycles).collect();
        assert_eq!(cycles, [0, 4, 4]);
        let phases: Vec<f64> = result.colours.iter().map(|colour| colour.phase).collect();
        assert_eq!(phases, [0.0; 3]);

        // With a single climb in every colour it is the same.
        let climb = vec![vec![10, 20, 30, 40], vec![40, 30, 20, 10]];
        let result = figures(&climb, 5, 0);
        assert!(result.colours.iter().all(|colour| colour.phase == 0.0));

        // Colour 0 cycling is the reference even when a later colour has more up-crossings,
        // and its own phase is exactly 0.
        let counts = vec![sines[0].clone(), sines[1].clone(), sines[2].clone()];
        let result = figures(&counts, 10, 0);
        assert_eq!(result.colours[0].phase, 0.0);
        assert!(result.colours[1].phase > 0.3);
    }

    #[test]
    fn a_nearly_in_phase_colour_with_jittering_delays_has_a_phase_near_zero() {
        // Colour 0 rises at record 5 of every 10: up-crossings at 5, 15, ..., 115, a period
        // of 10 records. Colour 1 rises with it, a record late in even cycles and a record
        // early in odd ones: 6, 14, 26, 34, ..., 106, 114.
        //
        // A late rise comes 1 record after colour 0's: a fraction of 0.1. An early one comes
        // 9 records after colour 0's previous rise: 0.9. Six of each. Their plain mean is
        // 0.5, the opposite of the truth; on the circle 0.1 and 0.9 are 36 degrees either
        // side of 0, and their mean points at 0. It may land a rounding error on either
        // side of the wrap, so the distance is measured round the circle.
        let first = square(12, |_| 5);
        let second = square(12, |cycle| if cycle % 2 == 0 { 6 } else { 4 });
        let third = rest_of_300(&first, &second);
        assert_eq!(up_crossings(&first)[..4], [5, 15, 25, 35]);
        assert_eq!(up_crossings(&first).len(), 12);
        assert_eq!(up_crossings(&second)[..4], [6, 14, 26, 34]);
        assert_eq!(up_crossings(&second).len(), 12);
        let result = figures(&[first.clone(), second, third], 7, 0);
        assert_finite(&result);
        assert_eq!(result.colours[0].period_steps, 70.0);
        assert_eq!(result.colours[0].phase, 0.0);
        let phase = result.colours[1].phase;
        assert!(turn_distance(phase, 0.0) < 1e-9, "{phase}");

        // Uneven jitter: on time, late, early, early, repeated. Fractions 0, 0.1, 0.9, 0.9.
        // The mean vector is (1 + 3 cos 36, sin 36 - 2 sin 36) / 4 = (0.857, -0.147), which
        // points 9.7 degrees before 0: a phase of 0.973, just under the wrap. Within a
        // tenth of a turn (one record) of 0; the plain mean would say 0.475.
        let second = square(12, |cycle| [5, 6, 4, 4][cycle % 4]);
        let third = rest_of_300(&first, &second);
        let result = figures(&[first.clone(), second, third], 7, 0);
        assert_finite(&result);
        let phase = result.colours[1].phase;
        assert!(turn_distance(phase, 0.0) < 0.1, "{phase}");
        let degrees = 36f64.to_radians();
        let expected =
            1.0 + (-degrees.sin()).atan2(1.0 + 3.0 * degrees.cos()) / std::f64::consts::TAU;
        assert!((expected - 0.973).abs() < 1e-3, "{expected}");
        assert!(
            (phase - expected).abs() < 1e-12,
            "{phase} against {expected}"
        );

        // Late only, by one record: the other side of the wrap, 0.1.
        let second = square(12, |_| 6);
        let third = rest_of_300(&first, &second);
        let phase = figures(&[first, second, third], 7, 0).colours[1].phase;
        assert!((phase - 0.1).abs() < 1e-12, "{phase}");
    }

    #[test]
    fn delays_with_no_direction_give_a_phase_of_zero() {
        // Colour 1 rises with colour 0 in even cycles and half a period late in odd ones:
        // fractions 0 and 0.5, six of each. The unit vectors cancel to a length of about
        // 1e-16, below PHASE_MIN_RESULTANT, so there is no direction to report.
        let first = square(12, |_| 3);
        let second = square(12, |cycle| if cycle % 2 == 0 { 3 } else { 8 });
        let third = rest_of_300(&first, &second);
        assert_eq!(up_crossings(&second)[..4], [3, 18, 23, 38]);
        let result = figures(&[first.clone(), second, third], 1, 0);
        assert_finite(&result);
        assert_eq!(result.colours[1].cycles, 11);
        assert_eq!(result.colours[1].phase, 0.0);

        // A colour whose only up-crossing comes before colour 0's first has no delay at all.
        // It is 0 at record 0, 100 up to record 59 and 0 from there on.
        let mut early = vec![0u32; 120];
        early[1..60].fill(100);
        assert_eq!(up_crossings(&early), [1]);
        let third = rest_of_300(&first, &early);
        let result = figures(&[first, early, third], 1, 0);
        assert_eq!(result.colours[1].phase, 0.0);
    }

    #[test]
    fn a_collapse_to_zero_has_not_survived() {
        // Colour 0 falls from 50 to 0 of 100; colour 1 takes its particles.
        let counts = vec![
            vec![50, 40, 30, 20, 10, 0, 0],
            vec![50, 60, 70, 80, 90, 100, 100],
        ];
        let result = figures(&counts, 10, 0);
        assert_finite(&result);
        assert!(!result.survived);
        assert!(!survived(&counts));
        let [gone, winner] = result.colours[..] else {
            panic!("two colours")
        };
        assert_eq!((gone.min_share, gone.max_share), (0.0, 0.5));
        assert_eq!(gone.amplitude, 0.5);
        // (50 + 40 + 30 + 20 + 10) / 7 = 150 / 7 particles of 100.
        assert_eq!(gone.mean_share, 150.0 / 7.0 / 100.0);
        // A fall never goes from below the band to above it.
        assert_eq!((gone.cycles, gone.period_steps, gone.phase), (0, 0.0, 0.0));
        assert_eq!((winner.min_share, winner.max_share), (0.5, 1.0));
        // A climb is one up-crossing, which is no cycle and no period.
        assert_eq!(up_crossings(&counts[1]).len(), 1);
        assert_eq!(
            (winner.cycles, winner.period_steps, winner.phase),
            (0, 0.0, 0.0)
        );
        // The window does not hide a collapse: survival reads the first and last record.
        assert!(!figures(&counts, 10, 60).survived);
        assert_eq!(figures(&counts, 10, 60).colours[0].max_share, 0.0);
    }

    #[test]
    fn survival_reads_only_the_first_and_the_last_record() {
        // Gone in the middle and back at the end: survived.
        assert!(survived(&[vec![5, 0, 0, 3], vec![5, 10, 10, 7]]));
        // Absent at step 0: it cannot die, whatever it does later.
        assert!(survived(&[vec![0, 4, 0], vec![10, 6, 10]]));
        assert!(survived(&[vec![0, 0, 0], vec![10, 10, 10]]));
        // Present at step 0 and absent at the end.
        assert!(!survived(&[vec![1, 1, 0], vec![9, 9, 10]]));
        // One record is both the first and the last.
        assert!(survived(&[vec![3], vec![0]]));
        // Nothing to lose.
        assert!(survived(&[]));
        assert!(survived(&[vec![], vec![]]));
        assert!(survived(&[vec![0, 0], vec![0, 0]]));
    }

    #[test]
    fn a_monotone_drift_has_no_cycles() {
        let up: Vec<u32> = (0..50).map(|k| 100 + 4 * k).collect();
        let down: Vec<u32> = up.iter().map(|&count| 500 - count).collect();
        assert_eq!(up_crossings(&up).len(), 1);
        assert_eq!(up_crossings(&down), Vec::<usize>::new());
        let result = figures(&[up, down], 10, 0);
        assert_finite(&result);
        assert!(result.survived);
        for colour in &result.colours {
            assert_eq!(
                (colour.cycles, colour.period_steps, colour.phase),
                (0, 0.0, 0.0)
            );
            assert_eq!(colour.amplitude, colour.max_share - colour.min_share);
        }
        assert_eq!(result.colours[0].min_share, 100.0 / 500.0);
        assert_eq!(result.colours[0].max_share, 296.0 / 500.0);
        assert_eq!(seed_minimums(&result.colours, &[0, 1]).1, 0.0);
    }

    #[test]
    fn noise_inside_the_band_is_not_a_crossing() {
        // Two swings of 100 around 500, with a wobble of 1 near the mean on the way: mean
        // 500, band about 480 to 520. 499 and 501 are inside it.
        let series = [
            400, 400, 499, 501, 499, 501, 600, 600, 501, 499, 501, 400, 400, 600, 600,
        ];
        assert_eq!(up_crossings(&series), [6, 13]);
    }

    #[test]
    fn an_empty_window_gives_zero_for_every_figure() {
        let counts = vec![vec![30, 20, 10], vec![70, 80, 90]];
        // Records at steps 0, 25 and 50; a burn-in of 51 is past the last one.
        for burn_in in [51, 60, 1_000_000, u64::MAX] {
            let result = figures(&counts, 25, burn_in);
            assert!(result.survived);
            assert_eq!(result.colours, vec![ColourFigures::ZERO; 2], "{burn_in}");
        }
        // No records at all, and no colours at all.
        let none = figures(&[vec![], vec![]], 10, 0);
        assert!(none.survived);
        assert_eq!(none.colours, vec![ColourFigures::ZERO; 2]);
        let empty = figures(&[], 10, 0);
        assert!(empty.survived && empty.colours.is_empty());
    }

    #[test]
    fn one_record_in_the_window_gives_its_shares_and_nothing_else() {
        let counts = vec![vec![30, 20, 10], vec![70, 80, 90]];
        // Burn-in 50 leaves only the record at step 50.
        let result = figures(&counts, 25, 50);
        let expected = |share: f64| ColourFigures {
            min_share: share,
            max_share: share,
            mean_share: share,
            ..ColourFigures::ZERO
        };
        assert_eq!(result.colours, vec![expected(0.1), expected(0.9)]);
        // The spawn alone.
        let spawn = figures(&[vec![1], vec![3]], 7, 0);
        assert!(spawn.survived);
        assert_eq!(spawn.colours, vec![expected(0.25), expected(0.75)]);
    }

    #[test]
    fn no_particles_give_shares_of_zero_and_not_nan() {
        let result = figures(&[vec![0; 4], vec![0; 4], vec![0; 4]], 10, 0);
        assert!(result.survived);
        assert_eq!(result.colours, vec![ColourFigures::ZERO; 3]);
        assert_eq!(seed_minimums(&result.colours, &[0, 1, 2]), (0.0, 0.0));
    }

    #[test]
    fn an_interval_of_zero_is_read_as_one_and_ragged_series_up_to_the_shortest() {
        let counts = vec![vec![1, 2, 3, 4], vec![3, 2, 1, 0]];
        assert_eq!(figures(&counts, 0, 2), figures(&counts, 1, 2));
        let ragged = vec![vec![1, 2, 3, 4], vec![3, 2]];
        let result = figures(&ragged, 1, 0);
        assert_eq!(result.colours[0].max_share, 0.5);
        assert_eq!(result.colours[1].min_share, 0.5);
    }

    #[test]
    fn the_seed_minimums_are_over_the_participating_colours_only() {
        let with = |amplitude: f64, cycles: u64| ColourFigures {
            amplitude,
            cycles,
            ..ColourFigures::ZERO
        };
        let colours = [with(0.0, 0), with(0.3, 5), with(0.2, 7), with(0.4, 4)];
        // Colour 0 is a bystander: with it, both minimums are 0.
        assert_eq!(seed_minimums(&colours, &[0, 1, 2, 3]), (0.0, 0.0));
        // Without it: the smallest amplitude is colour 2's, the fewest cycles colour 3's.
        assert_eq!(seed_minimums(&colours, &[1, 2, 3]), (0.2, 4.0));
        assert_eq!(seed_minimums(&colours, &[3, 1]), (0.3, 4.0));
        assert_eq!(seed_minimums(&colours, &[2]), (0.2, 7.0));
        // Nothing participating, and indices that do not exist.
        assert_eq!(seed_minimums(&colours, &[]), (0.0, 0.0));
        assert_eq!(seed_minimums(&colours, &[9]), (0.0, 0.0));
        assert_eq!(seed_minimums(&colours, &[9, 1]), (0.3, 5.0));
    }

    /// A run with a hand-built population: one `(amplitude, cycles)` pair per colour, and
    /// the two minimums over `participating`, as the runner fills them in.
    fn seed_run(
        seed: u64,
        survived: bool,
        colours: &[(f64, u64)],
        participating: &[usize],
    ) -> SeedRun {
        let series = Series {
            mean: 0.0,
            std: 0.0,
            min: 0.0,
            max: 0.0,
            last: 0.0,
        };
        let colours: Vec<ColourFigures> = colours
            .iter()
            .map(|&(amplitude, cycles)| ColourFigures {
                max_share: amplitude,
                amplitude,
                cycles,
                ..ColourFigures::ZERO
            })
            .collect();
        let (min_amplitude, min_cycles) = seed_minimums(&colours, participating);
        SeedRun {
            seed,
            metrics: SeedMetrics {
                mean_speed: series,
                mean_kinetic_energy: series,
                cluster_count: series,
                largest_cluster_fraction: series,
                clustered_fraction: series,
                mean_cluster_size: series,
            },
            cluster_size_histogram: Histogram {
                bin_min: vec![1],
                mean_count: vec![0.0],
            },
            population: Some(Population {
                every: 10,
                counts: vec![vec![1, 1]; colours.len()],
                survived,
                colours,
                min_amplitude,
                min_cycles: min_cycles as u64,
                energy: None,
            }),
            adaptation: None,
            groups: None,
        }
    }

    #[test]
    fn the_summary_of_three_runs_one_not_survived_is_two_thirds_and_the_two_spreads() {
        // Three seeds, two colours each as (amplitude, cycles); the second did not survive.
        // Smallest amplitude per seed: 0.25, 0.5, 0.75. Mean 0.5; deviation
        // sqrt((0.0625 + 0 + 0.0625) / 3) = sqrt(1 / 24).
        // Fewest cycles per seed: 3, 1, 8. Mean 4; deviation sqrt((1 + 9 + 16) / 3).
        // In each seed the two minimums come from different colours, and the seed that did
        // not survive counts in both spreads.
        let all = [0, 1];
        let runs = [
            seed_run(1, true, &[(0.25, 6), (0.5, 3)], &all),
            seed_run(2, false, &[(0.875, 1), (0.5, 2)], &all),
            seed_run(3, true, &[(1.0, 8), (0.75, 9)], &all),
        ];
        let summary = summarise(&runs, &all).unwrap();
        assert_eq!(summary.survival_fraction, 2.0 / 3.0);
        assert_eq!(
            summary.min_amplitude,
            Spread {
                mean: 0.5,
                std: (1.0f64 / 24.0).sqrt(),
                min: 0.25,
                max: 0.75,
            }
        );
        assert_eq!(
            summary.min_cycles,
            Spread {
                mean: 4.0,
                std: (26.0f64 / 3.0).sqrt(),
                min: 1.0,
                max: 8.0,
            }
        );

        // The per-run fields are the values the spreads are built from.
        let stored = |pick: fn(&Population) -> f64| -> Vec<f64> {
            runs.iter()
                .map(|run| pick(run.population.as_ref().unwrap()))
                .collect()
        };
        let amplitudes = stored(|population| population.min_amplitude);
        let cycles = stored(|population| population.min_cycles as f64);
        assert_eq!(amplitudes, [0.25, 0.5, 0.75]);
        assert_eq!(cycles, [3.0, 1.0, 8.0]);
        assert_eq!(summary.min_amplitude, spread(&amplitudes));
        assert_eq!(summary.min_cycles, spread(&cycles));

        // Runs without a population give no summary.
        let mut bare = runs[0].clone();
        bare.population = None;
        assert_eq!(summarise(&[bare], &all), None);
    }
}
