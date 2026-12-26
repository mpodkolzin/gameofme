//! Verifier's tests of the population figures (milestone 7, tasks 1 and 2), written from
//! section 6 of `docs/design/07-dynamic-rules.md` without the implementer's tests in view.
//!
//! Every expected value is worked out in the comment beside it. Tests named
//! `by_definition_...` pin an answer that follows from the design's definition and that a
//! reader may not expect; they are a record of what the definition does, not of a defect in
//! the code.

use gameofme_runner::population::{
    ColourFigures, figures, seed_minimums, summarise, survived, up_crossings,
};
use gameofme_runner::{
    Histogram, Population, RunSettings, SeedMetrics, SeedRun, Series, Spread, run,
};
use gameofme_sim::{Params, Rng, RuleSet};

/// A small deterministic generator, independent of the core's.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    /// A whole number in `-range..=range`.
    fn signed(&mut self, range: i64) -> i64 {
        (self.next() % (2 * range as u64 + 1)) as i64 - range
    }
}

/// The complement of `series` in a population of `total`.
fn rest(series: &[u32], total: u32) -> Vec<u32> {
    series.iter().map(|&count| total - count).collect()
}

fn assert_sane(colours: &[ColourFigures]) {
    for colour in colours {
        for value in [
            colour.min_share,
            colour.max_share,
            colour.mean_share,
            colour.amplitude,
            colour.period_steps,
            colour.phase,
        ] {
            assert!(value.is_finite() && value >= 0.0, "{colour:?}");
        }
        assert!(colour.phase < 1.0, "{colour:?}");
    }
}

// ---------------------------------------------------------------------------------------
// An independent reading of the definition, for the differential test below.

fn reference_crossings(series: &[u32]) -> Vec<usize> {
    if series.is_empty() {
        return Vec::new();
    }
    let n = series.len() as f64;
    let mean = series.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let variance = series
        .iter()
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / n;
    let std = variance.sqrt();
    if std == 0.0 {
        return Vec::new();
    }
    let (low, high) = (mean - 0.25 * std, mean + 0.25 * std);
    let mut out = Vec::new();
    let mut armed = false;
    for (k, &v) in series.iter().enumerate() {
        let v = f64::from(v);
        if v < low {
            armed = true;
        }
        if v > high && armed {
            out.push(k);
            armed = false;
        }
    }
    out
}

fn reference_period(crossings: &[usize], every: u64) -> f64 {
    if crossings.len() < 2 {
        return 0.0;
    }
    let gaps: Vec<f64> = crossings
        .windows(2)
        .map(|pair| (pair[1] - pair[0]) as f64 * every as f64)
        .collect();
    gaps.iter().sum::<f64>() / gaps.len() as f64
}

// ---------------------------------------------------------------------------------------
// Hand-worked series.

#[test]
fn a_square_wave_and_its_antiphase() {
    // Colour 0 is 10,10,30,30 five times (20 records, every 5 steps); colour 1 is the rest of
    // 40. Mean 20, deviation 10, band 17.5 to 22.5.
    // Colour 0 is below at 0 and first above at 2, then 6, 10, 14, 18: 5 up-crossings, so 4
    // cycles, 4 records = 20 steps apart.
    // Colour 1 starts above, is below at 2 and above at 4, 8, 12, 16: 4 up-crossings, 3
    // cycles. Each comes 2 records = 10 steps after one of colour 0's: phase 10 / 20.
    let first: Vec<u32> = [10, 10, 30, 30].repeat(5);
    let second = rest(&first, 40);
    assert_eq!(up_crossings(&first), [2, 6, 10, 14, 18]);
    assert_eq!(up_crossings(&second), [4, 8, 12, 16]);
    let result = figures(&[first, second], 5, 0);
    assert_sane(&result.colours);
    assert!(result.survived);
    let [a, b] = result.colours[..] else {
        panic!("two colours")
    };
    assert_eq!(
        (a.min_share, a.max_share, a.mean_share, a.amplitude),
        (0.25, 0.75, 0.5, 0.5)
    );
    assert_eq!((a.cycles, a.period_steps, a.phase), (4, 20.0, 0.0));
    assert_eq!(
        (b.min_share, b.max_share, b.mean_share, b.amplitude),
        (0.25, 0.75, 0.5, 0.5)
    );
    assert_eq!((b.cycles, b.period_steps, b.phase), (3, 20.0, 0.5));
}

#[test]
fn a_series_that_starts_above_the_band_needs_a_dip_first() {
    // 30,30,10,10,30,30: mean 23.3, deviation 9.43, band 20.98 to 25.69. The opening 30s are
    // above with nothing below before them; the one up-crossing is at record 4.
    let series = vec![30, 30, 10, 10, 30, 30];
    assert_eq!(up_crossings(&series), [4]);
    let result = figures(&[series.clone(), rest(&series, 40)], 10, 0);
    assert_eq!(result.colours[0].cycles, 0);
    assert_eq!(result.colours[0].period_steps, 0.0);
    assert_eq!(result.colours[0].phase, 0.0);
}

#[test]
fn a_sine_with_a_non_integer_number_of_periods() {
    // 1000 + 400 sin(2 pi k / 13.7), k in 0..120, every 3 steps: 8.76 periods of 41.1 steps.
    // The band is about 1000 +- 71, which the sine passes about 0.39 records after each
    // rising zero at 13.7 m. The rise at m = 0 has nothing below before it. Those at
    // m = 1..=8 (the last near record 110) each give one up-crossing: 8 crossings, 7 cycles.
    // First crossing at record 14 or 15, last at 110 or 111: the period is between
    // 95 * 3 / 7 = 40.7 and 97 * 3 / 7 = 41.6 steps.
    let first: Vec<u32> = (0..120)
        .map(|k| (1000.0 + 400.0 * (std::f64::consts::TAU * k as f64 / 13.7).sin()).round() as u32)
        .collect();
    let second = rest(&first, 2000);
    let result = figures(&[first.clone(), second], 3, 0);
    assert_sane(&result.colours);
    let a = result.colours[0];
    assert_eq!(a.cycles, 7, "{:?}", up_crossings(&first));
    assert!((a.period_steps - 41.1).abs() < 0.55, "{}", a.period_steps);
    assert_eq!(a.phase, 0.0);
    // The antiphase colour trails by half a period, to within a record (3 steps of 41.1).
    let b = result.colours[1];
    assert!((b.period_steps - 41.1).abs() < 0.55, "{}", b.period_steps);
    assert!((b.phase - 0.5).abs() < 0.08, "{}", b.phase);
}

#[test]
fn noise_narrower_than_the_band_does_not_add_or_remove_a_cycle() {
    // 1000 + 300 sin(2 pi k / 20) for k in 0..200, every 10 steps, plus noise of at most 40
    // either way. The deviation is about 213, so the band is about 106 wide. A false
    // up-crossing on the way down needs a record below the band and a later one above it,
    // which noise of 80 peak to peak cannot give. Clean crossings: 21, 41, ..., 181, which
    // is 9, so 8 cycles of 200 steps. Noise moves an end crossing by a record or two.
    let mut noise = Lcg(7);
    let first: Vec<u32> = (0..200)
        .map(|k| {
            let clean = 1000.0 + 300.0 * (std::f64::consts::TAU * k as f64 / 20.0).sin();
            (clean.round() as i64 + noise.signed(40)) as u32
        })
        .collect();
    let result = figures(&[first.clone(), rest(&first, 2000)], 10, 0);
    assert_sane(&result.colours);
    let a = result.colours[0];
    assert_eq!(a.cycles, 8, "{:?}", up_crossings(&first));
    assert!((a.period_steps - 200.0).abs() <= 5.0, "{}", a.period_steps);
}

#[test]
fn a_colour_that_dies_and_returns_has_survived() {
    // Colour 0: 5, 0, 0, 3 of 10. Mean 2, deviation 2.12, band 1.47 to 2.53: the 5 is above
    // with nothing below before it, the 3 is an up-crossing. One crossing: no cycle.
    let counts = vec![vec![5, 0, 0, 3], vec![5, 10, 10, 7]];
    assert!(survived(&counts));
    let result = figures(&counts, 10, 0);
    assert!(result.survived);
    let a = result.colours[0];
    assert_eq!((a.min_share, a.max_share, a.mean_share), (0.0, 0.5, 0.2));
    assert_eq!(a.amplitude, 0.5);
    assert_eq!((a.cycles, a.period_steps, a.phase), (0, 0.0, 0.0));
    assert_eq!(up_crossings(&counts[0]), [3]);
    // The same colour ending at 0 has not survived, whatever the window.
    let dead = vec![vec![5, 0, 3, 0], vec![5, 10, 7, 10]];
    for burn_in in [0, 10, 30, 31, 1_000] {
        assert!(!figures(&dead, 10, burn_in).survived, "{burn_in}");
    }
}

#[test]
fn all_zero_series_and_a_colour_absent_throughout() {
    let result = figures(&[vec![0; 9], vec![0; 9]], 4, 8);
    assert!(result.survived);
    for colour in &result.colours {
        assert_eq!(
            (colour.min_share, colour.max_share, colour.mean_share),
            (0.0, 0.0, 0.0)
        );
        assert_eq!((colour.amplitude, colour.cycles), (0.0, 0));
        assert_eq!((colour.period_steps, colour.phase), (0.0, 0.0));
    }
    // A colour with no particles beside one that cycles: zeros, and it survives.
    let wave: Vec<u32> = [10, 10, 30, 30].repeat(5);
    let result = figures(&[vec![0; 20], wave.clone(), rest(&wave, 40)], 5, 0);
    assert_sane(&result.colours);
    assert!(result.survived);
    assert_eq!(result.colours[0].amplitude, 0.0);
    assert_eq!(result.colours[0].cycles, 0);
    assert_eq!(result.colours[0].phase, 0.0);
    // The minimum over all three colours is then 0, although two colours cycle.
    assert_eq!(seed_minimums(&result.colours, &[0, 1, 2]), (0.0, 0.0));
    assert_eq!(seed_minimums(&result.colours, &[1, 2]), (0.5, 3.0));
}

#[test]
fn a_single_spike_is_not_a_cycle() {
    // 10 everywhere and one 60 at record 25 of 50. Mean 11, deviation 7, band 9.25 to
    // 12.75: 10 is inside the band, so nothing is ever below it and there is no up-crossing.
    let mut series = vec![10u32; 50];
    series[25] = 60;
    assert_eq!(up_crossings(&series), Vec::<usize>::new());
    let result = figures(&[series.clone(), rest(&series, 100)], 10, 0);
    let a = result.colours[0];
    assert_eq!((a.cycles, a.period_steps), (0, 0.0));
    assert_eq!(a.amplitude, 0.6 - 0.1);
    // In a short window the same spike is one up-crossing: 10 records, mean 15, deviation
    // 15, band 11.25 to 18.75, so 10 is below. Still no cycle.
    let mut short = vec![10u32; 10];
    short[5] = 60;
    assert_eq!(up_crossings(&short), [5]);
    assert_eq!(
        figures(&[short.clone(), rest(&short, 100)], 10, 0).colours[0].cycles,
        0
    );
}

// ---------------------------------------------------------------------------------------
// Answers that follow from the definition and may surprise.

#[test]
fn by_definition_regular_spikes_under_a_seventeenth_of_the_time_have_no_cycles() {
    // Baseline 100 with a spike to 400 once every 20 records, 200 records: ten identical,
    // evenly spaced booms. Mean 115, deviation 300 * sqrt(0.05 * 0.95) = 65.4, so the band
    // starts at 115 - 16.3 = 98.7 and the baseline of 100 is inside it. Nothing is ever
    // below the band: no up-crossing, 0 cycles, period 0, with an amplitude of 0.3.
    // In general a spike train with duty cycle p has its baseline below the band only when
    // p > 1 / 17.
    let sparse: Vec<u32> = (0..200)
        .map(|k| if k % 20 == 10 { 400 } else { 100 })
        .collect();
    assert_eq!(up_crossings(&sparse), Vec::<usize>::new());
    let a = figures(&[sparse.clone(), rest(&sparse, 1000)], 10, 0).colours[0];
    assert_eq!((a.cycles, a.period_steps), (0, 0.0));
    assert!((a.amplitude - 0.3).abs() < 1e-12);

    // The same spikes every 10 records: mean 130, deviation 90, band from 107.5, baseline
    // below. Twenty up-crossings, 19 cycles of 100 steps.
    let dense: Vec<u32> = (0..200)
        .map(|k| if k % 10 == 5 { 400 } else { 100 })
        .collect();
    let a = figures(&[dense.clone(), rest(&dense, 1000)], 10, 0).colours[0];
    assert_eq!((a.cycles, a.period_steps), (19, 100.0));
}

#[test]
fn by_definition_an_oscillation_on_a_trend_has_no_cycles() {
    // 1000 + 20 k + 100 sin(2 pi k / 10) for k in 0..100: ten clear swings on a climb of
    // 2000. The band is set by the whole window's mean and deviation (about 580), so it is
    // crossed once, by the trend. One up-crossing at most: 0 cycles.
    let series: Vec<u32> = (0..100)
        .map(|k| {
            let k = k as f64;
            (1000.0 + 20.0 * k + 100.0 * (std::f64::consts::TAU * k / 10.0).sin()).round() as u32
        })
        .collect();
    assert!(
        series.windows(2).any(|pair| pair[1] < pair[0]),
        "it does swing"
    );
    assert_eq!(up_crossings(&series).len(), 1);
    assert_eq!(
        figures(&[series.clone(), rest(&series, 4000)], 10, 0).colours[0].cycles,
        0
    );
}

#[test]
fn a_colour_in_step_with_the_reference_but_a_record_early_is_near_the_wrap_and_not_half() {
    // Colour 0 is a square wave of 10 records: 0 for five, 100 for five; up-crossings at
    // 5, 15, 25, 35, 45, 55. Colour 1 rises with it in even cycles and one record earlier in
    // odd ones: up-crossings at 5, 14, 25, 34, 45, 54. Colour 2 is the rest of 300.
    // Delays from colour 0's previous up-crossing: 0, 9, 0, 9, 0, 9 records of a 10-record
    // period: fractions 0 and 0.9. The phase is their circular mean. On the circle 0.9 is
    // 36 degrees before 0, and the mean of two unit vectors of equal weight points half way
    // between them, 18 degrees before 0: phase 1 - 18 / 360 = 0.95, a twentieth of a period
    // from the reference. (The plain mean of the delays, the earlier definition, gave 0.45.)
    let first: Vec<u32> = (0..60).map(|k| if k % 10 >= 5 { 100 } else { 0 }).collect();
    let second: Vec<u32> = (0..60)
        .map(|k| {
            let rise = if (k / 10) % 2 == 0 { 5 } else { 4 };
            if k % 10 >= rise { 100 } else { 0 }
        })
        .collect();
    let third: Vec<u32> = first
        .iter()
        .zip(&second)
        .map(|(a, b)| 300 - a - b)
        .collect();
    assert_eq!(up_crossings(&first), [5, 15, 25, 35, 45, 55]);
    assert_eq!(up_crossings(&second), [5, 14, 25, 34, 45, 54]);
    let result = figures(&[first, second, third], 1, 0);
    assert_sane(&result.colours);
    assert_eq!(result.colours[0].phase, 0.0);
    let phase = result.colours[1].phase;
    assert!((phase - 0.95).abs() < 1e-12, "{phase}");
}

#[test]
fn by_definition_survival_reads_the_last_record_and_not_the_last_step() {
    // With a record interval above `steps` the only record is the spawn, which is both the
    // first and the last: a run reports `survived` without having looked at its end.
    let rules = RuleSet::random(3, Params::default(), &mut Rng::new(3)).unwrap();
    let mut settings = RunSettings::defaults_for(&rules);
    settings.world = (300.0, 200.0);
    settings.particles = 60;
    settings.steps = 40;
    settings.burn_in = 10;
    settings.sample_every = 10;
    settings.seeds = vec![1, 2];
    settings.jobs = 1;
    for every in [41, u64::MAX] {
        settings.population_every = Some(every);
        let report = run(&rules, &settings).unwrap();
        for seed in &report.runs {
            let population = seed.population.as_ref().unwrap();
            assert_eq!(population.every, every);
            assert!(population.counts.iter().all(|series| series.len() == 1));
            assert_eq!(population.counts.iter().map(|s| s[0]).sum::<u32>(), 60);
            assert!(population.survived);
            // The one record is at step 0, before the burn-in of 10: an empty window.
            for colour in &population.colours {
                assert_eq!(colour.max_share, 0.0);
                assert_eq!(colour.amplitude, 0.0);
            }
        }
        let json = report.to_json("x", false);
        assert!(!json.contains("null") && !json.contains("NaN"), "{json}");
    }
}

#[test]
fn the_reference_is_colour_0_even_when_only_a_later_colour_cycles() {
    // Colour 0 is constant, colours 1 and 2 are a square wave and its antiphase (4 and 3
    // cycles, as in the first test). Colour 0 has no up-crossing, so there is no period to
    // measure against and every phase is 0: no other colour stands in as the reference.
    let wave: Vec<u32> = [10, 10, 30, 30].repeat(5);
    let result = figures(&[vec![60; 20], wave.clone(), rest(&wave, 40)], 5, 0);
    assert_sane(&result.colours);
    let cycles: Vec<u64> = result.colours.iter().map(|colour| colour.cycles).collect();
    assert_eq!(cycles, [0, 4, 3]);
    for colour in &result.colours {
        assert_eq!(colour.phase, 0.0);
    }
}

// ---------------------------------------------------------------------------------------
// The window.

#[test]
fn the_window_starts_at_the_first_record_at_or_after_burn_in() {
    // Records every 10 steps. Colour 0 is 90 for records 0..=4 and 10,10,30,30 after.
    // With burn-in 41..=50 the window starts at record 5 and never sees a 90.
    let mut first = vec![90u32; 5];
    first.extend([10, 10, 30, 30].repeat(4));
    let counts = [first.clone(), rest(&first, 100)];
    for burn_in in 41..=50 {
        let a = figures(&counts, 10, burn_in).colours[0];
        assert_eq!((a.min_share, a.max_share), (0.1, 0.3), "{burn_in}");
        // Window: 10,10,30,30 four times; crossings at window records 2, 6, 10, 14.
        assert_eq!((a.cycles, a.period_steps), (3, 40.0), "{burn_in}");
    }
    // Burn-in 40 is the record at step 40 itself, which is a 90: `>=`, not `>`.
    assert_eq!(figures(&counts, 10, 40).colours[0].max_share, 0.9);
    // Burn-in 51 drops the record at step 50 (a 10) and starts at step 60 (a 10).
    let a = figures(&counts, 10, 51).colours[0];
    assert_eq!((a.min_share, a.max_share), (0.1, 0.3));
    // 15 records left: 10,30,30 then 10,10,30,30 three times; crossings at 1, 5, 9, 13.
    assert_eq!(a.cycles, 3);
    // The last record alone, and then nothing.
    let last = figures(&counts, 10, 200).colours[0];
    assert_eq!(
        (last.min_share, last.max_share, last.mean_share),
        (0.3, 0.3, 0.3)
    );
    assert_eq!(last.amplitude, 0.0);
    let none = figures(&counts, 10, 201).colours[0];
    assert_eq!(
        (none.min_share, none.max_share, none.mean_share),
        (0.0, 0.0, 0.0)
    );
}

// ---------------------------------------------------------------------------------------
// Differential: the code against the independent reading above, on random walks.

#[test]
fn random_walks_agree_with_an_independent_reading_of_the_definition() {
    let mut rng = Lcg(2026);
    let mut with_cycles = 0;
    for case in 0..400 {
        let records = 1 + (rng.next() % 120) as usize;
        let every = 1 + rng.next() % 9;
        let burn_in = rng.next() % (records as u64 * every + 3);
        let step = 1 + (rng.next() % 30) as i64;
        let mut walk = |start: i64| -> Vec<u32> {
            let mut value = start;
            (0..records)
                .map(|_| {
                    value = (value + rng.signed(step)).clamp(0, 400);
                    value as u32
                })
                .collect()
        };
        let first = walk(200);
        let second = walk(100);
        let third: Vec<u32> = first
            .iter()
            .zip(&second)
            .map(|(a, b)| 1000 - a - b)
            .collect();
        let counts = [first, second, third];
        let result = figures(&counts, every, burn_in);
        assert_sane(&result.colours);

        let start = (burn_in.div_ceil(every) as usize).min(records);
        let crossings: Vec<Vec<usize>> = counts
            .iter()
            .map(|series| reference_crossings(&series[start..]))
            .collect();
        // The reference is colour 0, or nothing when it has no period.
        let reference = crossings.first().filter(|c| c.len() >= 2);
        for (c, colour) in result.colours.iter().enumerate() {
            let window = &counts[c][start..];
            assert_eq!(up_crossings(window), crossings[c], "case {case} colour {c}");
            let expected_cycles = crossings[c].len().saturating_sub(1) as u64;
            assert_eq!(colour.cycles, expected_cycles, "case {case} colour {c}");
            let period = reference_period(&crossings[c], every);
            assert!((colour.period_steps - period).abs() < 1e-9, "case {case}");
            if window.is_empty() {
                assert_eq!(colour.max_share, 0.0);
                continue;
            }
            let min = f64::from(*window.iter().min().unwrap()) / 1000.0;
            let max = f64::from(*window.iter().max().unwrap()) / 1000.0;
            let mean =
                window.iter().map(|&v| f64::from(v)).sum::<f64>() / window.len() as f64 / 1000.0;
            assert_eq!((colour.min_share, colour.max_share), (min, max));
            assert!((colour.mean_share - mean).abs() < 1e-12);
            assert_eq!(colour.amplitude, max - min);

            // Phase: each of this colour's up-crossings gives the delay from the reference's
            // latest up-crossing at or before it, as a fraction of the reference's period
            // less whole turns; the phase is the direction of the mean of the unit vectors
            // at those fractions, in turns, and 0 when that mean has no length.
            let expected_phase = match reference {
                None => 0.0,
                Some(reference) => {
                    let period = reference_period(reference, every);
                    let fractions: Vec<f64> = crossings[c]
                        .iter()
                        .filter_map(|&at| {
                            reference
                                .iter()
                                .rev()
                                .find(|&&other| other <= at)
                                .map(|&other| {
                                    (((at - other) as u64 * every) as f64 / period).fract()
                                })
                        })
                        .collect();
                    let count = fractions.len().max(1) as f64;
                    let angle = |f: &f64| std::f64::consts::TAU * f;
                    let x = fractions.iter().map(|f| angle(f).cos()).sum::<f64>() / count;
                    let y = fractions.iter().map(|f| angle(f).sin()).sum::<f64>() / count;
                    let length = (x * x + y * y).sqrt();
                    // A mean vector this short but not zero would make the answer depend on
                    // the threshold; no walk here produces one.
                    assert!(
                        fractions.is_empty() || !(1e-12..1e-6).contains(&length),
                        "case {case} colour {c}: mean vector of length {length}"
                    );
                    if length < 1e-12 {
                        0.0
                    } else {
                        (y.atan2(x) / std::f64::consts::TAU).rem_euclid(1.0)
                    }
                }
            };
            // Round the circle: just under 1 and just over 0 are the same phase.
            let apart = (colour.phase - expected_phase).abs();
            assert!(
                apart.min(1.0 - apart) < 1e-9,
                "case {case} colour {c}: {} against {expected_phase}",
                colour.phase
            );
            if c == 0 {
                assert_eq!(colour.phase, 0.0, "case {case}");
            }
        }
        if result.colours.iter().any(|colour| colour.cycles > 0) {
            with_cycles += 1;
        }
        let present_first = counts.iter().map(|s| s[0] > 0);
        let expected_survival = present_first
            .zip(&counts)
            .all(|(present, series)| !present || *series.last().unwrap() > 0);
        assert_eq!(result.survived, expected_survival, "case {case}");
    }
    // The walks are not all trivial.
    assert!(with_cycles > 100, "{with_cycles}");
}

// ---------------------------------------------------------------------------------------
// The summary across seeds, which no run can exercise until colours change.

fn all_colours(count: usize) -> Vec<usize> {
    (0..count).collect()
}

fn seed_run(seed: u64, survived: bool, colours: &[(f64, u64)]) -> SeedRun {
    let series = Series {
        mean: 0.0,
        std: 0.0,
        min: 0.0,
        max: 0.0,
        last: 0.0,
    };
    let figure = |&(amplitude, cycles): &(f64, u64)| ColourFigures {
        min_share: 0.0,
        max_share: amplitude,
        mean_share: amplitude / 2.0,
        amplitude,
        cycles,
        period_steps: 0.0,
        phase: 0.0,
    };
    let colours: Vec<ColourFigures> = colours.iter().map(figure).collect();
    // The two per-run minimums, here over every colour. `summarise` does not read them: it
    // works from `colours` and the set it is given.
    let (min_amplitude, min_cycles) = seed_minimums(&colours, &all_colours(colours.len()));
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
fn the_summary_is_the_survival_fraction_and_the_spread_of_each_seeds_minimums() {
    // Four seeds, three colours each as (amplitude, cycles); three seeds survived.
    // Minimum amplitude per seed: 0.25, 0.5, 0.25, 0.5: mean 0.375, deviation 0.125.
    // Minimum cycles per seed: 2, 4, 2, 4: mean 3, deviation 1. The two minimums of a seed
    // come from different colours.
    let runs = [
        seed_run(1, true, &[(0.25, 9), (0.75, 2), (0.5, 5)]),
        seed_run(2, false, &[(0.5, 6), (0.75, 4), (1.0, 8)]),
        seed_run(3, true, &[(0.75, 2), (0.25, 3), (0.5, 7)]),
        seed_run(4, true, &[(1.0, 4), (0.5, 5), (0.75, 6)]),
    ];
    let summary = summarise(&runs, &[0, 1, 2]).unwrap();
    assert_eq!(summary.survival_fraction, 0.75);
    assert_eq!(
        summary.min_amplitude,
        Spread {
            mean: 0.375,
            std: 0.125,
            min: 0.25,
            max: 0.5
        }
    );
    assert_eq!(
        summary.min_cycles,
        Spread {
            mean: 3.0,
            std: 1.0,
            min: 2.0,
            max: 4.0
        }
    );

    // Only colours 1 and 2 participating: amplitudes 0.5, 0.75, 0.25, 0.5 and cycles
    // 2, 4, 3, 5.
    let summary = summarise(&runs, &[1, 2]).unwrap();
    assert_eq!(summary.survival_fraction, 0.75);
    assert_eq!(
        (summary.min_amplitude.mean, summary.min_amplitude.min),
        (0.5, 0.25)
    );
    assert_eq!(summary.min_amplitude.max, 0.75);
    assert_eq!(
        (summary.min_cycles.mean, summary.min_cycles.min),
        (3.5, 2.0)
    );
    assert_eq!(summary.min_cycles.max, 5.0);

    // No seed survived, and one seed alone.
    let dead = [
        seed_run(1, false, &[(0.5, 1)]),
        seed_run(2, false, &[(0.5, 1)]),
    ];
    assert_eq!(summarise(&dead, &[0]).unwrap().survival_fraction, 0.0);
    let one = summarise(&runs[1..2], &[0, 1, 2]).unwrap();
    assert_eq!(one.survival_fraction, 0.0);
    assert_eq!((one.min_amplitude.mean, one.min_amplitude.std), (0.5, 0.0));

    // Runs without a population give no summary.
    let mut bare = seed_run(1, true, &[(0.5, 1)]);
    bare.population = None;
    assert_eq!(summarise(&[bare], &[0]), None);
    assert_eq!(summarise(&[], &[0]), None);
}

// ---------------------------------------------------------------------------------------
// The band's edges.

#[test]
fn a_record_exactly_on_the_edge_of_the_band_is_neither_below_nor_above() {
    // Two 9s, two 31s, fourteen 19s and fourteen 21s: mean 20, variance
    // (4 * 121 + 28 * 1) / 32 = 16, deviation exactly 4, so the band is exactly 19 to 21 and
    // every 19 and 21 sits on an edge.
    // 9 (below), 31 (up-crossing at record 1), then 19s and 21s (on the edge: nothing),
    // 31 (above, but nothing below since the last crossing), 9 (below), then 19s and 21s
    // (nothing). One up-crossing. If an edge counted as below, the second 31 would be a
    // crossing; if it counted as above, the first 21 after the second 9 would be.
    let mut series = vec![9u32, 31];
    series.extend([19, 21].repeat(6));
    series.extend([31, 9]);
    series.extend([19, 21].repeat(8));
    assert_eq!(series.len(), 32);
    assert_eq!(series.iter().sum::<u32>(), 640);
    assert_eq!(up_crossings(&series), [1]);
    let a = figures(&[series.clone(), rest(&series, 100)], 10, 0).colours[0];
    assert_eq!((a.cycles, a.period_steps), (0, 0.0));
}
