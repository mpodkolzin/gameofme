//! The genome of evolution and the operators that make new ones (design section 3).
//!
//! The genome is a [`RuleSet`]: its matrix and four of its parameters evolve, inside the
//! ranges below. The colour count is fixed at birth. `r_repel` and `max_speed` stay at
//! [`R_REPEL`] and [`MAX_SPEED`], because the measure depends on both, and there are no
//! conversions, energy rules or adaptation.
//!
//! Every operator is a function of its arguments and the [`Rng`] it is given: the same
//! generator state gives the same rule set. They use no `exp` or `ln`, whose results may differ
//! between platforms. Whatever the parents, the result passes [`check`], except that a child
//! keeps the colour count of its parents.
//!
//! Weights are rounded to 0.01, friction to 0.01, and `force_strength` and the two radii to
//! 0.1, so a rule file holds the exact value in a few digits.

use std::fmt;
use std::ops::RangeInclusive;

use gameofme_sim::{Params, Rng, RuleSet};

/// The colour counts a founder may have.
pub const COLOURS: RangeInclusive<usize> = 3..=6;
/// The range of a matrix weight. Weights are multiples of 0.01.
pub const WEIGHT: RangeInclusive<f32> = -1.0..=1.0;
/// The range of `friction`.
pub const FRICTION: RangeInclusive<f32> = 0.5..=8.0;
/// The range of `force_strength`.
pub const FORCE_STRENGTH: RangeInclusive<f32> = 25.0..=200.0;
/// The range of `r_peak`, which is also at most `r_attract`.
pub const R_PEAK: RangeInclusive<f32> = 25.0..=120.0;
/// The range of `r_attract`, which is also at least `r_peak`. The upper end bounds the cost of
/// a step.
pub const R_ATTRACT: RangeInclusive<f32> = 25.0..=120.0;
/// The one value of `r_repel`. It sets the cluster link radius, so changing it would change
/// how clusters are measured.
pub const R_REPEL: f32 = 25.0;
/// The one value of `max_speed`. Raising it would loosen a gate of the measure.
pub const MAX_SPEED: f32 = 200.0;

/// Steps per unit of a weight and of friction.
const HUNDREDTHS: f64 = 100.0;
/// Steps per unit of the force strength and the radii.
const TENTHS: f64 = 10.0;

/// Each weight of a mutant changes with the larger of this probability and
/// [`WEIGHT_CHANGES`] over the number of weights.
const WEIGHT_RATE: f64 = 0.15;
/// The mean number of changed weights in a matrix too small for [`WEIGHT_RATE`] to give it.
const WEIGHT_CHANGES: f64 = 3.0;
/// The standard deviation of a change to a weight.
const WEIGHT_STEP: f64 = 0.25;
/// Each parameter of a mutant changes with this probability.
const PARAM_RATE: f64 = 0.3;
/// The standard deviation of the relative change to friction and force strength.
const RELATIVE_STEP: f64 = 0.3;
/// The standard deviation of a change to `r_peak`.
const R_PEAK_STEP: f64 = 8.0;
/// The standard deviation of a change to `r_attract`.
const R_ATTRACT_STEP: f64 = 10.0;

/// A random rule set: a colour count drawn from [`COLOURS`], weights drawn uniformly from
/// [`WEIGHT`], and friction drawn from [`FRICTION`]. The other parameters have the core's
/// defaults.
///
/// Friction acts by its ratio, so each doubling from 0.5 to 8 is equally likely, and the value
/// is uniform within it.
pub fn founder(rng: &mut Rng) -> RuleSet {
    let counts = (COLOURS.end() - COLOURS.start() + 1) as u32;
    let colours = COLOURS.start() + rng.next_below(counts) as usize;
    let doubling = f64::from(1u32 << rng.next_below(4));
    let friction = f64::from(*FRICTION.start()) * doubling * (1.0 + f64::from(rng.next_f32()));
    let matrix = (0..colours * colours)
        .map(|_| rng.next_f32() * 2.0 - 1.0)
        .collect();
    let params = Params {
        friction: friction as f32,
        ..Params::default()
    };
    build(colours, matrix, params, None, rng)
}

/// A changed copy of `parent`.
///
/// Each weight changes with probability `max(0.15, 3 / number of weights)`, by a bell-shaped
/// step of standard deviation 0.25. Each of the four evolving parameters changes with
/// probability 0.3: friction and force strength by a factor of about 1.3 up or down, `r_peak`
/// by a step of 8 and `r_attract` by a step of 10 (standard deviations). If that puts `r_peak`
/// above `r_attract`, the one that changed is set to the other; if both changed, a fair draw
/// picks which.
///
/// The result can equal the parent, when nothing was drawn to change or every change was
/// rounded or clamped away. A parent outside the ranges gives a child inside them; tables of a
/// parent that do not belong to the genome (conversions, energy, adaptation) are dropped.
pub fn mutate(parent: &RuleSet, rng: &mut Rng) -> RuleSet {
    let mut matrix = parent.matrix().to_vec();
    let rate = (WEIGHT_CHANGES / matrix.len() as f64).max(WEIGHT_RATE);
    for weight in &mut matrix {
        if happens(rate, rng) {
            *weight = (f64::from(*weight) + WEIGHT_STEP * bell(rng)) as f32;
        }
    }
    let mut params = *parent.params();
    for value in [&mut params.friction, &mut params.force_strength] {
        if happens(PARAM_RATE, rng) {
            *value = (f64::from(*value) * factor(RELATIVE_STEP * bell(rng))) as f32;
        }
    }
    let mut changed = [false; 2];
    for ((value, step), changed) in [
        (&mut params.r_peak, R_PEAK_STEP),
        (&mut params.r_attract, R_ATTRACT_STEP),
    ]
    .into_iter()
    .zip(&mut changed)
    {
        if happens(PARAM_RATE, rng) {
            *value = (f64::from(*value) + step * bell(rng)) as f32;
            *changed = true;
        }
    }
    let gives_way = match changed {
        [true, false] => Some(Radius::Peak),
        [false, true] => Some(Radius::Attract),
        _ => None,
    };
    build(parent.colours(), matrix, params, gives_way, rng)
}

/// A child of two parents, then mutated as by [`mutate`]. `None`, with nothing drawn, when the
/// parents have different colour counts.
///
/// Each matrix row comes whole from one parent or the other with equal chance, because a row
/// is how one colour behaves; so does each of the four evolving parameters. If that puts
/// `r_peak` above `r_attract`, a fair draw picks which of them is set to the other, before the
/// mutation.
pub fn recombine(a: &RuleSet, b: &RuleSet, rng: &mut Rng) -> Option<RuleSet> {
    cross(a, b, rng).map(|child| mutate(&child, rng))
}

/// [`recombine`] without the mutation.
fn cross(a: &RuleSet, b: &RuleSet, rng: &mut Rng) -> Option<RuleSet> {
    let colours = a.colours();
    if colours != b.colours() {
        return None;
    }
    let rows = a.matrix().chunks(colours).zip(b.matrix().chunks(colours));
    let mut matrix = Vec::with_capacity(colours * colours);
    for (from_a, from_b) in rows {
        matrix.extend_from_slice(if coin(rng) { from_a } else { from_b });
    }
    let (from_a, from_b) = (a.params(), b.params());
    let mut pick = |a: f32, b: f32| if coin(rng) { a } else { b };
    let params = Params {
        friction: pick(from_a.friction, from_b.friction),
        force_strength: pick(from_a.force_strength, from_b.force_strength),
        r_peak: pick(from_a.r_peak, from_b.r_peak),
        r_attract: pick(from_a.r_attract, from_b.r_attract),
        ..Params::default()
    };
    Some(build(colours, matrix, params, None, rng))
}

/// One of the two radii that evolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Radius {
    Peak,
    Attract,
}

/// The rule set of these genes, each clamped to its range and rounded. The ends of the ranges
/// are multiples of the rounding steps, so rounding cannot leave a range. The fixed parameters
/// are set whatever `params` holds.
///
/// If `r_peak` is then above `r_attract`, the radius that `gives_way` takes the value of the
/// other; with `None` one draw picks it, and nothing is drawn when the radii are in order.
/// Always moving the same one would push every line of descent the same way.
fn build(
    colours: usize,
    mut matrix: Vec<f32>,
    params: Params,
    gives_way: Option<Radius>,
    rng: &mut Rng,
) -> RuleSet {
    for weight in &mut matrix {
        *weight = settle(*weight, &WEIGHT, HUNDREDTHS);
    }
    // Both radii have the same range and rounding, so either value suits the other.
    let mut r_peak = settle(params.r_peak, &R_PEAK, TENTHS);
    let mut r_attract = settle(params.r_attract, &R_ATTRACT, TENTHS);
    if r_peak > r_attract {
        let gives_way = gives_way.unwrap_or_else(|| {
            if coin(rng) {
                Radius::Peak
            } else {
                Radius::Attract
            }
        });
        match gives_way {
            Radius::Peak => r_peak = r_attract,
            Radius::Attract => r_attract = r_peak,
        }
    }
    let params = Params {
        r_repel: R_REPEL,
        r_peak,
        r_attract,
        force_strength: settle(params.force_strength, &FORCE_STRENGTH, TENTHS),
        friction: settle(params.friction, &FRICTION, HUNDREDTHS),
        max_speed: MAX_SPEED,
    };
    RuleSet::new(colours, matrix, params)
        .expect("clamped weights and parameters with ordered radii are a valid rule set")
}

/// `value` clamped to `range` and rounded.
fn settle(value: f32, range: &RangeInclusive<f32>, steps_per_unit: f64) -> f32 {
    round(value.clamp(*range.start(), *range.end()), steps_per_unit)
}

/// `value` rounded to a whole number of steps: the `f32` nearest to that decimal, which is
/// what reading the decimal from a rule file gives.
fn round(value: f32, steps_per_unit: f64) -> f32 {
    // Adding 0 turns -0 into 0, which would be written as `-0.0`.
    ((f64::from(value) * steps_per_unit).round() / steps_per_unit + 0.0) as f32
}

/// True with this probability; one draw.
fn happens(probability: f64, rng: &mut Rng) -> bool {
    f64::from(rng.next_f32()) < probability
}

/// True half of the time; one draw.
fn coin(rng: &mut Rng) -> bool {
    rng.next_below(2) == 0
}

/// A bell-shaped value with mean 0 and standard deviation 1, between -6 and 6: the sum of 12
/// uniform draws less its mean.
fn bell(rng: &mut Rng) -> f64 {
    (0..12).map(|_| f64::from(rng.next_f32())).sum::<f64>() - 6.0
}

/// The factor `1 + change` for a change upwards and its inverse for the same change downwards,
/// so that steps up and down cancel out and no factor is 0 or negative.
fn factor(change: f64) -> f64 {
    if change >= 0.0 {
        1.0 + change
    } else {
        1.0 / (1.0 - change)
    }
}

/// Why a rule set is not a genome; see [`check`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutOfRange {
    /// The colour count is outside [`COLOURS`].
    Colours {
        /// The colour count.
        colours: usize,
    },
    /// A weight is not a multiple of 0.01. One outside [`WEIGHT`] cannot be in a [`RuleSet`].
    Weight {
        /// The colour the force acts on: the row.
        subject: usize,
        /// The colour of the neighbour: the column.
        other: usize,
        /// The weight.
        value: f32,
    },
    /// A parameter is outside its range.
    Param {
        /// The parameter's name in [`Params`].
        field: &'static str,
        /// Its value.
        value: f32,
        /// The lowest value allowed.
        low: f32,
        /// The highest value allowed; equal to `low` for a parameter that does not evolve.
        high: f32,
    },
    /// The rule set has a table that is not part of the genome.
    Table {
        /// The table's name in a rule file.
        table: &'static str,
    },
}

impl fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OutOfRange::Colours { colours } => write!(
                f,
                "there are {colours} colours; {} to {} are allowed",
                COLOURS.start(),
                COLOURS.end()
            ),
            OutOfRange::Weight {
                subject,
                other,
                value,
            } => write!(
                f,
                "matrix[{subject}][{other}] is {value}; weights must be multiples of 0.01"
            ),
            OutOfRange::Param {
                field,
                value,
                low,
                high,
            } if low == high => write!(f, "{field} is {value}; it must be {low}"),
            OutOfRange::Param {
                field,
                value,
                low,
                high,
            } => write!(f, "{field} is {value}; it must be from {low} to {high}"),
            OutOfRange::Table { table } => {
                write!(f, "there is a table [{table}]; evolution allows none")
            }
        }
    }
}

impl std::error::Error for OutOfRange {}

/// Checks that `rules` is a genome: one the operators here could have made, but for the
/// rounding of its parameters, which is not checked. For rule sets that come from elsewhere.
///
/// # Errors
///
/// The first failure, in the order: colour count, weights in row order, parameters in the
/// order of [`Params`], tables. That `r_peak` is at most `r_attract` holds for every
/// [`RuleSet`].
pub fn check(rules: &RuleSet) -> Result<(), OutOfRange> {
    let colours = rules.colours();
    if !COLOURS.contains(&colours) {
        return Err(OutOfRange::Colours { colours });
    }
    for (index, &value) in rules.matrix().iter().enumerate() {
        if value != round(value, HUNDREDTHS) {
            return Err(OutOfRange::Weight {
                subject: index / colours,
                other: index % colours,
                value,
            });
        }
    }
    let params = rules.params();
    for (field, value, range) in [
        ("r_repel", params.r_repel, R_REPEL..=R_REPEL),
        ("r_peak", params.r_peak, R_PEAK),
        ("r_attract", params.r_attract, R_ATTRACT),
        ("force_strength", params.force_strength, FORCE_STRENGTH),
        ("friction", params.friction, FRICTION),
        ("max_speed", params.max_speed, MAX_SPEED..=MAX_SPEED),
    ] {
        if !range.contains(&value) {
            return Err(OutOfRange::Param {
                field,
                value,
                low: *range.start(),
                high: *range.end(),
            });
        }
    }
    for (table, present) in [
        ("conversion", rules.conversions().is_some()),
        ("energy", rules.energy().is_some()),
        ("adaptation", rules.adaptation().is_some()),
    ] {
        if present {
            return Err(OutOfRange::Table { table });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gameofme_rules::{RuleFile, parse, to_toml};
    use gameofme_sim::{Adaptation, Conversion, ConversionSet, EnergySet};

    const COUNT: usize = 10_000;

    /// Asserts that `rules` is a genome with rounded parameters which a rule file holds
    /// exactly.
    fn assert_genome(rules: &RuleSet) {
        assert_eq!(check(rules), Ok(()), "{rules:?}");
        let params = rules.params();
        for (value, steps) in [
            (params.friction, HUNDREDTHS),
            (params.force_strength, TENTHS),
            (params.r_peak, TENTHS),
            (params.r_attract, TENTHS),
        ] {
            assert_eq!(value, round(value, steps), "{params:?}");
        }
        let file = RuleFile {
            name: "candidate".to_owned(),
            description: String::new(),
            rules: rules.clone(),
        };
        let text = to_toml(&file);
        assert!(text.contains("\nformat = 1\n") && !text.contains("-0.0,"));
        assert_eq!(parse(&text).unwrap(), file);
    }

    /// `colours` colours, every weight `weight`, default parameters.
    fn uniform(colours: usize, weight: f32) -> RuleSet {
        RuleSet::new(colours, vec![weight; colours * colours], Params::default()).unwrap()
    }

    /// The mean and the population standard deviation.
    fn mean_and_deviation(values: &[f64]) -> (f64, f64) {
        let spread = crate::spread(values);
        (spread.mean, spread.std)
    }

    fn assert_near(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} is not within {tolerance} of {expected}"
        );
    }

    #[test]
    fn founders_are_genomes_that_cover_the_ranges_and_survive_a_rule_file() {
        let mut rng = Rng::new(1);
        let mut colours = [0usize; 7];
        let mut doublings = [0usize; 4];
        let (mut low, mut high) = (0usize, 0usize);
        for _ in 0..COUNT {
            let rules = founder(&mut rng);
            assert_genome(&rules);
            colours[rules.colours()] += 1;
            let params = rules.params();
            let friction = params.friction;
            doublings[[1.0, 2.0, 4.0].iter().filter(|&&f| friction >= f).count()] += 1;
            low += rules.matrix().iter().filter(|&&w| w < -0.9).count();
            high += rules.matrix().iter().filter(|&&w| w > 0.9).count();
            let others = Params {
                friction: Params::default().friction,
                ..*params
            };
            assert_eq!(others, Params::default());
        }
        assert_eq!(colours[..3], [0; 3]);
        for count in colours[3..].iter().chain(&doublings) {
            assert_near(*count as f64 / COUNT as f64, 0.25, 0.02);
        }
        assert!(low > 0 && high > 0);
    }

    #[test]
    fn long_lines_of_mutants_are_genomes_and_reach_the_ends_of_the_ranges() {
        let mut rng = Rng::new(2);
        let mut reached = [false; 10];
        for _ in 0..COUNT / 100 {
            let mut rules = founder(&mut rng);
            let colours = rules.colours();
            for _ in 0..100 {
                rules = mutate(&rules, &mut rng);
                assert_genome(&rules);
                assert_eq!(rules.colours(), colours);
                let params = rules.params();
                let ends = [
                    (params.friction, &FRICTION),
                    (params.force_strength, &FORCE_STRENGTH),
                    (params.r_peak, &R_PEAK),
                    (params.r_attract, &R_ATTRACT),
                ];
                for (index, (value, range)) in ends.into_iter().enumerate() {
                    reached[2 * index] |= value == *range.start();
                    reached[2 * index + 1] |= value == *range.end();
                }
                reached[8] |= rules.matrix().contains(&-1.0);
                reached[9] |= rules.matrix().contains(&1.0);
            }
        }
        assert_eq!(reached, [true; 10]);
    }

    #[test]
    fn recombinants_are_genomes() {
        let mut rng = Rng::new(3);
        // Parents far from the founders, so that their radii differ and can cross over.
        let mut parents = Vec::new();
        for _ in 0..40 {
            let mut rules = founder(&mut rng);
            for _ in 0..50 {
                rules = mutate(&rules, &mut rng);
            }
            parents.push(rules);
        }
        let (mut made, mut crossed) = (0, 0);
        while made < COUNT {
            let a = &parents[rng.next_below(40) as usize];
            let b = &parents[rng.next_below(40) as usize];
            let Some(child) = recombine(a, b, &mut rng) else {
                assert_ne!(a.colours(), b.colours());
                continue;
            };
            assert_genome(&child);
            assert_eq!((child.colours(), a.colours()), (b.colours(), b.colours()));
            made += 1;
            crossed += usize::from(a.params().r_peak > b.params().r_attract);
        }
        assert!(
            crossed > 100,
            "only {crossed} pairs could cross their radii"
        );
    }

    #[test]
    fn the_same_seed_gives_the_same_rule_sets_and_another_seed_others() {
        let line = |seed: u64| -> Vec<RuleSet> {
            let mut rng = Rng::new(seed);
            let first = founder(&mut rng);
            let second = mutate(&first, &mut rng);
            let third = recombine(&first, &second, &mut rng).unwrap();
            vec![first, second, third, founder(&mut rng)]
        };
        assert_eq!(line(7), line(7));
        for (a, b) in line(7).iter().zip(&line(8)) {
            assert_ne!(a, b);
        }
    }

    #[test]
    fn parents_with_different_colour_counts_have_no_child_and_use_no_draw() {
        let mut rng = Rng::new(4);
        let untouched = rng.clone();
        assert_eq!(
            recombine(&uniform(3, 0.5), &uniform(4, 0.5), &mut rng),
            None
        );
        assert_eq!(rng, untouched);
    }

    #[test]
    fn a_cross_takes_whole_rows_and_whole_parameters_from_both_parents() {
        let params = |friction, force_strength, r_peak, r_attract| Params {
            friction,
            force_strength,
            r_peak,
            r_attract,
            ..Params::default()
        };
        // Different in every weight, and within each row.
        let weights = |sign: f32| (1..=25).map(|k| sign * k as f32 / 100.0).collect();
        let a = RuleSet::new(5, weights(1.0), params(1.0, 50.0, 40.0, 60.0)).unwrap();
        let b = RuleSet::new(5, weights(-1.0), params(4.0, 150.0, 80.0, 100.0)).unwrap();
        let mut rng = Rng::new(5);
        let mut rows_from_a = [0usize; 5];
        let mut params_from_a = [0usize; 2];
        let mut radii = [0usize; 5];
        for _ in 0..2_000 {
            let child = cross(&a, &b, &mut rng).unwrap();
            for (row, taken) in child.matrix().chunks(5).enumerate() {
                let at = row * 5..row * 5 + 5;
                let from_a = taken == &a.matrix()[at.clone()];
                assert!(from_a || taken == &b.matrix()[at], "row {row}: {taken:?}");
                rows_from_a[row] += usize::from(from_a);
            }
            let p = child.params();
            for (index, (value, of_a, of_b)) in
                [(p.friction, 1.0, 4.0), (p.force_strength, 50.0, 150.0)]
                    .into_iter()
                    .enumerate()
            {
                assert!(value == of_a || value == of_b, "{p:?}");
                params_from_a[index] += usize::from(value == of_a);
            }
            // The peak of 80 from `b` with the reach of 60 from `a` is out of order, and
            // either radius may give way.
            let pairs = [(40, 60), (40, 100), (80, 100), (60, 60), (80, 80)];
            let pair = (p.r_peak as i32, p.r_attract as i32);
            radii[pairs.iter().position(|&known| known == pair).unwrap()] += 1;
        }
        for (count, share) in radii.into_iter().zip([0.25, 0.25, 0.25, 0.125, 0.125]) {
            assert_near(count as f64 / 2_000.0, share, 0.04);
        }
        for count in rows_from_a.into_iter().chain(params_from_a) {
            assert_near(count as f64 / 2_000.0, 0.5, 0.05);
        }
    }

    #[test]
    fn of_two_crossed_radii_the_mutated_one_gives_way() {
        // So close together that most changes towards the other radius cross it.
        let (r_peak, r_attract) = (70.0, 70.5);
        let params = Params {
            r_peak,
            r_attract,
            ..Params::default()
        };
        let parent = RuleSet::new(3, vec![0.0; 9], params).unwrap();
        let mut rng = Rng::new(11);
        let (mut peak_gave_way, mut attract_gave_way, mut both) = (0, 0, 0);
        let mut met_above = 0;
        for _ in 0..COUNT {
            let child = mutate(&parent, &mut rng);
            let new = child.params();
            if new.r_peak != new.r_attract {
                continue;
            }
            if new.r_attract == r_attract {
                peak_gave_way += 1;
            } else if new.r_peak == r_peak {
                attract_gave_way += 1;
            } else {
                both += 1;
                met_above += usize::from(new.r_peak > r_attract);
            }
        }
        // Each alone: 0.3 * 0.7 of the children change it, and half of those cross.
        for count in [peak_gave_way, attract_gave_way] {
            assert_near(f64::from(count) / COUNT as f64, 0.1, 0.02);
        }
        // Both: 0.3 * 0.3 change, and half of those cross.
        assert_near(f64::from(both) / COUNT as f64, 0.045, 0.01);
        assert_near(met_above as f64 / f64::from(both), 0.5, 0.1);
    }

    #[test]
    fn the_radii_give_way_as_asked_and_by_a_fair_draw_otherwise() {
        let crossed = Params {
            r_peak: 90.04,
            r_attract: 60.0,
            ..Params::default()
        };
        let mut rng = Rng::new(12);
        let mut radii = |params, gives_way| {
            let rules = build(3, vec![0.0; 9], params, gives_way, &mut rng);
            (rules.params().r_peak, rules.params().r_attract)
        };
        assert_eq!(radii(crossed, Some(Radius::Peak)), (60.0, 60.0));
        assert_eq!(radii(crossed, Some(Radius::Attract)), (90.0, 90.0));
        let lowered = (0..2_000)
            .filter(|_| radii(crossed, None) == (60.0, 60.0))
            .count();
        assert_near(lowered as f64 / 2_000.0, 0.5, 0.05);

        // Beyond the range the limit is what the other radius takes.
        let far = Params {
            r_peak: 500.0,
            r_attract: 3.0,
            ..Params::default()
        };
        assert_eq!(radii(far, Some(Radius::Peak)), (25.0, 25.0));
        assert_eq!(radii(far, Some(Radius::Attract)), (120.0, 120.0));

        // In order, nothing is drawn.
        let before = rng.clone();
        build(3, vec![0.0; 9], Params::default(), None, &mut rng);
        assert_eq!(rng, before);
    }

    #[test]
    fn a_recombinant_is_a_cross_that_was_then_mutated() {
        let (a, b) = (uniform(6, 0.5), uniform(6, -0.5));
        let mut rng = Rng::new(6);
        let mut by_hand = rng.clone();
        let mut mutated = 0;
        for _ in 0..100 {
            let child = recombine(&a, &b, &mut rng).unwrap();
            let crossed = cross(&a, &b, &mut by_hand).unwrap();
            mutated += usize::from(child != crossed);
            assert_eq!(child, mutate(&crossed, &mut by_hand));
        }
        assert!(mutated > 90, "only {mutated} of 100 were mutated");
    }

    #[test]
    fn weights_change_at_the_stated_rate_by_the_stated_step() {
        // A step below half a hundredth is rounded away: 1.6% of a bell of deviation 0.25.
        let kept = 0.984;
        for (colours, rate) in [(3, 1.0 / 3.0), (4, 0.1875), (5, 0.15), (6, 0.15)] {
            let parent = uniform(colours, 0.0);
            let mut rng = Rng::new(40 + colours as u64);
            let mut changes = Vec::new();
            let mut weights = 0usize;
            while weights < 200_000 {
                let child = mutate(&parent, &mut rng);
                weights += child.matrix().len();
                let changed = child.matrix().iter().filter(|&&w| w != 0.0);
                changes.extend(changed.map(|&w| f64::from(w)));
            }
            assert_near(changes.len() as f64 / weights as f64, rate * kept, 0.005);
            let (mean, deviation) = mean_and_deviation(&changes);
            assert_near(mean, 0.0, 0.01);
            assert_near(deviation, WEIGHT_STEP, 0.01);
        }
    }

    #[test]
    fn parameters_change_at_the_stated_rate_by_the_stated_step() {
        // Radii far enough apart, and from their limits, that a step seldom meets either.
        let params = Params {
            r_peak: 55.0,
            r_attract: 90.0,
            ..Params::default()
        };
        let parent = RuleSet::new(3, vec![0.0; 9], params).unwrap();
        let mut rng = Rng::new(9);
        let mut changes: [Vec<f64>; 4] = Default::default();
        for _ in 0..COUNT {
            let child = mutate(&parent, &mut rng);
            let new = child.params();
            for (index, (old, new)) in [
                (params.friction, new.friction),
                (params.force_strength, new.force_strength),
                (params.r_peak, new.r_peak),
                (params.r_attract, new.r_attract),
            ]
            .into_iter()
            .enumerate()
            {
                if new != old {
                    let (old, new) = (f64::from(old), f64::from(new));
                    // For the first two, the change that `factor` was given.
                    changes[index].push(match index {
                        0 | 1 if new > old => new / old - 1.0,
                        0 | 1 => 1.0 - old / new,
                        _ => new - old,
                    });
                }
            }
        }
        let steps = [RELATIVE_STEP, RELATIVE_STEP, R_PEAK_STEP, R_ATTRACT_STEP];
        for (changes, step) in changes.iter().zip(steps) {
            assert_near(changes.len() as f64 / COUNT as f64, PARAM_RATE, 0.02);
            let (mean, deviation) = mean_and_deviation(changes);
            assert_near(mean, 0.0, 0.05 * step);
            assert_near(deviation, step, 0.06 * step);
        }
    }

    #[test]
    fn a_parent_outside_the_genome_gives_a_child_inside_it() {
        let params = Params {
            r_repel: 5.0,
            r_peak: 10.0,
            r_attract: 500.0,
            force_strength: 9000.0,
            friction: 0.0,
            max_speed: 7.0,
        };
        let parent = RuleSet::new(3, vec![0.12345; 9], params)
            .unwrap()
            .with_adaptation(Some(ADAPTATION))
            .unwrap();
        let mut rng = Rng::new(10);
        for _ in 0..100 {
            assert_genome(&mutate(&parent, &mut rng));
            assert_genome(&recombine(&parent, &uniform(3, 1.0), &mut rng).unwrap());
        }
    }

    const ADAPTATION: Adaptation = Adaptation {
        low: 0.4,
        high: 0.6,
        every: 20,
        integral_gain: 0.1,
        proportional_gain: 0.1,
        bias_limit: 1.0,
    };

    #[test]
    fn check_accepts_the_ends_of_every_range_and_names_what_is_beyond_them() {
        type Set = fn(&mut Params, f32);
        let ranges: [(&str, Set, RangeInclusive<f32>); 6] = [
            ("r_repel", |p, v| p.r_repel = v, R_REPEL..=R_REPEL),
            ("r_peak", |p, v| p.r_peak = v, R_PEAK),
            ("r_attract", |p, v| p.r_attract = v, R_ATTRACT),
            (
                "force_strength",
                |p, v| p.force_strength = v,
                FORCE_STRENGTH,
            ),
            ("friction", |p, v| p.friction = v, FRICTION),
            ("max_speed", |p, v| p.max_speed = v, MAX_SPEED..=MAX_SPEED),
        ];
        for (field, set, range) in ranges {
            let with = |value: f32| {
                let mut params = Params::default();
                set(&mut params, value);
                // Keep the radii in order round the one under test.
                match field {
                    "r_repel" | "r_peak" => params.r_attract = params.r_attract.max(value),
                    "r_attract" => params.r_peak = params.r_peak.min(value),
                    _ => {}
                }
                params.r_repel = params.r_repel.min(params.r_peak);
                RuleSet::new(3, vec![0.0; 9], params).unwrap()
            };
            let (low, high) = (*range.start(), *range.end());
            assert_eq!(check(&with(low)), Ok(()), "{field}");
            assert_eq!(check(&with(high)), Ok(()), "{field}");
            let above = f32::from_bits(high.to_bits() + 1);
            let below = f32::from_bits(low.to_bits() - 1);
            let refused = |value| {
                Err(OutOfRange::Param {
                    field,
                    value,
                    low,
                    high,
                })
            };
            assert_eq!(check(&with(above)), refused(above));
            // With `r_peak` or `r_attract` below 25, `r_repel` is too, and is named first.
            if field == "r_peak" || field == "r_attract" {
                assert!(check(&with(below)).is_err(), "{field}");
            } else {
                assert_eq!(check(&with(below)), refused(below));
            }
        }
    }

    #[test]
    fn check_refuses_other_colour_counts_unrounded_weights_and_tables() {
        for (colours, ok) in [(2, false), (3, true), (6, true), (7, false)] {
            let expected = if ok {
                Ok(())
            } else {
                Err(OutOfRange::Colours { colours })
            };
            assert_eq!(check(&uniform(colours, 0.0)), expected);
        }

        let mut matrix = vec![0.29; 9];
        matrix[5] = 0.125;
        let fine = RuleSet::new(3, matrix, Params::default()).unwrap();
        let refused = OutOfRange::Weight {
            subject: 1,
            other: 2,
            value: 0.125,
        };
        assert_eq!(check(&fine), Err(refused));
        assert_eq!(
            refused.to_string(),
            "matrix[1][2] is 0.125; weights must be multiples of 0.01"
        );

        let plain = uniform(3, 0.29);
        let conversion = Conversion {
            by: 0,
            from: 1,
            to: 0,
            probability: 0.5,
            gain: 0.0,
        };
        let conversions = ConversionSet::new(20.0, vec![conversion]).unwrap();
        let energy = EnergySet::new(vec![1.0; 3], vec![0.0; 3], vec![0, 1, 2]).unwrap();
        for (table, rules) in [
            ("conversion", plain.with_conversions(Some(conversions))),
            ("energy", plain.with_energy(Some(energy))),
            ("adaptation", plain.with_adaptation(Some(ADAPTATION))),
        ] {
            assert_eq!(check(&rules.unwrap()), Err(OutOfRange::Table { table }));
        }
    }
}
