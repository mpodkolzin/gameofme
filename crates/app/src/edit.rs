//! Edits to a rule set, as pure functions from one rule set to the next. No Bevy.
//!
//! This module decides step sizes and limits, which is UI policy. Whether a value is legal is
//! decided by the core alone: every result is a revalidated copy made by
//! `RuleSet::with_matrix` or `RuleSet::with_params`, which keep every part of the rule set
//! that the edit does not replace (the conversions among them).

use gameofme_sim::{Params, Rng, RuleSet, SimError};

/// One of the six shared parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamField {
    RRepel,
    RPeak,
    RAttract,
    ForceStrength,
    Friction,
    MaxSpeed,
}

impl ParamField {
    /// The six parameters in the order of the rule file.
    pub const ALL: [ParamField; 6] = [
        ParamField::RRepel,
        ParamField::RPeak,
        ParamField::RAttract,
        ParamField::ForceStrength,
        ParamField::Friction,
        ParamField::MaxSpeed,
    ];

    /// The parameter's name in the rule file.
    pub fn name(self) -> &'static str {
        match self {
            ParamField::RRepel => "r_repel",
            ParamField::RPeak => "r_peak",
            ParamField::RAttract => "r_attract",
            ParamField::ForceStrength => "force_strength",
            ParamField::Friction => "friction",
            ParamField::MaxSpeed => "max_speed",
        }
    }

    /// This parameter's value in `params`.
    pub fn get(self, params: &Params) -> f32 {
        match self {
            ParamField::RRepel => params.r_repel,
            ParamField::RPeak => params.r_peak,
            ParamField::RAttract => params.r_attract,
            ParamField::ForceStrength => params.force_strength,
            ParamField::Friction => params.friction,
            ParamField::MaxSpeed => params.max_speed,
        }
    }

    fn set(self, params: &mut Params, value: f32) {
        match self {
            ParamField::RRepel => params.r_repel = value,
            ParamField::RPeak => params.r_peak = value,
            ParamField::RAttract => params.r_attract = value,
            ParamField::ForceStrength => params.force_strength = value,
            ParamField::Friction => params.friction = value,
            ParamField::MaxSpeed => params.max_speed = value,
        }
    }
}

/// The value an edit applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The force on colour `subject` (the matrix row) from colour `other` (the column).
    Weight {
        subject: usize,
        other: usize,
    },
    Param(ParamField),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Coarse,
    Fine,
}

/// The largest radius an edit raises `r_attract` to.
const RADIUS_CAP: f32 = 300.0;

/// How one kind of value is edited: the two step sizes in thousandths, the range an edit
/// stays in, and the fixed upper limit of the row.
struct Rule {
    coarse: i64,
    fine: i64,
    lower: f32,
    upper: f32,
    /// The upper limit that does not depend on another value. For most rows it is `upper`.
    cap: f32,
}

/// The row of the step table for `target`, with the radii limited by their neighbours.
///
/// The core requires the contact radius of the conversions to be at most `r_attract`, so with
/// conversions the lower limit of `r_attract` is the larger of `r_peak` and that radius.
fn rule(target: Target, rules: &RuleSet) -> Rule {
    let params = rules.params();
    let contact_radius = rules
        .conversions()
        .map_or(0.0, |conversions| conversions.radius());
    let fixed = |coarse, fine, lower, upper| Rule {
        coarse,
        fine,
        lower,
        upper,
        cap: upper,
    };
    let radius = |lower, upper| Rule {
        coarse: 5_000,
        fine: 1_000,
        lower,
        upper,
        cap: RADIUS_CAP,
    };
    match target {
        Target::Weight { .. } => fixed(100, 10, -1.0, 1.0),
        Target::Param(ParamField::RRepel) => radius(0.0, params.r_peak),
        Target::Param(ParamField::RPeak) => radius(params.r_repel, params.r_attract),
        Target::Param(ParamField::RAttract) => {
            radius(params.r_peak.max(contact_radius), RADIUS_CAP)
        }
        Target::Param(ParamField::ForceStrength) => fixed(10_000, 1_000, 0.0, 1000.0),
        Target::Param(ParamField::Friction) => fixed(500, 100, 0.0, 10.0),
        Target::Param(ParamField::MaxSpeed) => fixed(50_000, 10_000, 0.0, 2000.0),
    }
}

/// `value` moved to the next multiple of `step` thousandths in `direction`, kept inside the
/// rule's range without ever moving against `direction`.
fn moved(value: f32, direction: Direction, step: i64, rule: &Rule) -> f32 {
    // Whole thousandths. The cast saturates for a value too large for an `i64`.
    let units = (f64::from(value) * 1000.0).round() as i64;
    let from_units = |units: i64| (units as f64 / 1000.0) as f32;
    match direction {
        Direction::Up => {
            if value >= rule.upper {
                // Already at or above the limit: an edit never moves a value further out.
                return value;
            }
            let above = (units.div_euclid(step) + 1).saturating_mul(step);
            from_units(above).min(rule.upper).max(value)
        }
        Direction::Down => {
            let below = (units.saturating_sub(1)).div_euclid(step) * step;
            let mut candidate = from_units(below);
            // A loaded value can be so far above the limit that one grid step is smaller
            // than the gap between neighbouring `f32`s, or too large to count in
            // thousandths at all. Such a value comes straight down to the limit; without
            // this it could never be lowered.
            let stuck = units == i64::MAX || candidate >= value;
            if stuck && value > rule.cap {
                candidate = rule.cap;
            }
            candidate.max(rule.lower).min(value)
        }
    }
}

/// The rule set with one value moved to the next grid point in `direction`.
///
/// The grid is the step itself: 0.1 or 0.01 for a weight, 5 or 1 for a radius, 10 or 1 for
/// `force_strength`, 0.5 or 0.1 for `friction`, 50 or 10 for `max_speed` (coarse or fine).
/// The arithmetic is in whole thousandths, so a value on the grid is the `f32` nearest to
/// its short decimal and a saved file reads `0.7`, not `0.70000005`. A value off the grid
/// lands on it at the first press.
///
/// A weight stays in `[-1, 1]`. A radius stays between its neighbours, so
/// `r_repel <= r_peak <= r_attract` holds afterwards, and `r_attract` stops at 300. With
/// conversions, `r_attract` also stops on the way down at their contact radius, which the
/// core requires to be at most `r_attract`.
/// `force_strength` stops at 1000, `friction` at 10 and `max_speed` at 2000; all four stop
/// at 0 on the way down. An edit never moves a value further out of range: one loaded above
/// its upper limit stays where it is on `Up` and comes down on `Down`. At a limit the result
/// equals `rules`.
///
/// The colour count and the conversions never change. The candidate is made by
/// `RuleSet::with_matrix` or `RuleSet::with_params` and their result is returned unchanged;
/// the limits make `Err` unexpected. A weight target outside the matrix is
/// `SimError::ColourOutOfRange`.
pub fn nudge(
    rules: &RuleSet,
    target: Target,
    direction: Direction,
    step: Step,
) -> Result<RuleSet, SimError> {
    let colours = rules.colours();
    let rule = rule(target, rules);
    let size = match step {
        Step::Coarse => rule.coarse,
        Step::Fine => rule.fine,
    };
    match target {
        Target::Weight { subject, other } => {
            if subject >= colours || other >= colours {
                return Err(SimError::ColourOutOfRange);
            }
            let mut matrix = rules.matrix().to_vec();
            let weight = &mut matrix[subject * colours + other];
            *weight = moved(*weight, direction, size, &rule);
            rules.with_matrix(matrix)
        }
        Target::Param(field) => {
            let mut params = *rules.params();
            let value = moved(field.get(&params), direction, size, &rule);
            field.set(&mut params, value);
            rules.with_params(params)
        }
    }
}

/// Why a nudge of `target` in `direction` that changes nothing stopped, when the limit it
/// stopped at is not one the panel's parameter rows explain: `Some("the conversion radius")`
/// when `r_attract` cannot go down because it is at the contact radius of the conversions
/// and that radius is above `r_peak`. `None` for every other limit, and whenever the nudge
/// would move the value.
///
/// The limit itself is [`nudge`]'s; this only names it, for the status line.
pub fn limit_reason(rules: &RuleSet, target: Target, direction: Direction) -> Option<&'static str> {
    let conversions = rules.conversions()?;
    let params = rules.params();
    let held_by_contact_radius = target == Target::Param(ParamField::RAttract)
        && direction == Direction::Down
        && conversions.radius() > params.r_peak
        && params.r_attract <= conversions.radius();
    held_by_contact_radius.then_some("the conversion radius")
}

/// New random weights, with everything else kept: the colour count, the parameters, the
/// conversions, the energy rules and the adaptation.
///
/// The weights are those of
/// `RuleSet::random(rules.colours(), *rules.params(), &mut Rng::new(rule_seed))`, so for a
/// rule set without conversions, energy rules and adaptation the result equals that rule set.
pub fn randomised(rules: &RuleSet, rule_seed: u64) -> Result<RuleSet, SimError> {
    let drawn = RuleSet::random(rules.colours(), *rules.params(), &mut Rng::new(rule_seed))?;
    rules.with_matrix(drawn.matrix().to_vec())
}

#[cfg(test)]
mod tests {
    use gameofme_sim::{Conversion, ConversionSet, EnergySet};

    use super::*;
    use crate::simulation::{SimConfig, build_simulation};

    use Direction::{Down, Up};
    use Step::{Coarse, Fine};

    const PARAMS: [ParamField; 6] = ParamField::ALL;

    fn params() -> Params {
        Params {
            r_repel: 25.0,
            r_peak: 50.0,
            r_attract: 75.0,
            force_strength: 100.0,
            friction: 2.0,
            max_speed: 200.0,
        }
    }

    /// Three colours with every weight 0.4 and the given parameters.
    fn rules_with(params: Params) -> RuleSet {
        RuleSet::new(3, vec![0.4; 9], params).unwrap()
    }

    /// One colour pair of a 3-colour rule set holding `weight`, nudged once.
    fn weight_after(weight: f32, direction: Direction, step: Step) -> f32 {
        let mut matrix = vec![0.4; 9];
        matrix[5] = weight;
        let rules = RuleSet::new(3, matrix, params()).unwrap();
        let target = Target::Weight {
            subject: 1,
            other: 2,
        };
        let after = nudge(&rules, target, direction, step).unwrap();
        // Nothing else moved.
        assert_eq!(after.colours(), 3);
        assert_eq!(after.params(), rules.params());
        for index in (0..9).filter(|index| *index != 5) {
            assert_eq!(after.matrix()[index].to_bits(), 0.4_f32.to_bits());
        }
        after.matrix()[5]
    }

    /// One parameter of `params`, nudged once; every other value must stay.
    fn param_after(params: Params, field: ParamField, direction: Direction, step: Step) -> f32 {
        let rules = rules_with(params);
        let after = nudge(&rules, Target::Param(field), direction, step).unwrap();
        assert_eq!(after.matrix(), rules.matrix());
        for other in PARAMS.into_iter().filter(|other| *other != field) {
            assert_eq!(other.get(after.params()), other.get(&params), "{other:?}");
        }
        field.get(after.params())
    }

    #[test]
    fn a_weight_moves_by_a_tenth_or_a_hundredth() {
        assert_eq!(weight_after(0.4, Up, Coarse), 0.5);
        assert_eq!(weight_after(0.4, Down, Coarse), 0.3);
        assert_eq!(weight_after(0.4, Up, Fine), 0.41);
        assert_eq!(weight_after(0.4, Down, Fine), 0.39);
        assert_eq!(weight_after(0.0, Down, Coarse), -0.1);
        assert_eq!(weight_after(-0.1, Up, Coarse), 0.0);
        assert_eq!(weight_after(-0.7, Down, Fine), -0.71);
        assert_eq!(weight_after(-0.7, Up, Fine), -0.69);
    }

    #[test]
    fn each_radius_moves_by_five_or_one() {
        // Wide apart, so no neighbour is in the way.
        let wide = Params {
            r_repel: 20.0,
            r_peak: 50.0,
            r_attract: 80.0,
            ..params()
        };
        for (field, value) in [
            (ParamField::RRepel, 20.0),
            (ParamField::RPeak, 50.0),
            (ParamField::RAttract, 80.0),
        ] {
            assert_eq!(param_after(wide, field, Up, Coarse), value + 5.0);
            assert_eq!(param_after(wide, field, Down, Coarse), value - 5.0);
            assert_eq!(param_after(wide, field, Up, Fine), value + 1.0);
            assert_eq!(param_after(wide, field, Down, Fine), value - 1.0);
        }
    }

    #[test]
    fn force_strength_friction_and_max_speed_move_by_their_steps() {
        let p = params();
        let field = ParamField::ForceStrength;
        assert_eq!(param_after(p, field, Up, Coarse), 110.0);
        assert_eq!(param_after(p, field, Down, Coarse), 90.0);
        assert_eq!(param_after(p, field, Up, Fine), 101.0);
        assert_eq!(param_after(p, field, Down, Fine), 99.0);
        let field = ParamField::Friction;
        assert_eq!(param_after(p, field, Up, Coarse), 2.5);
        assert_eq!(param_after(p, field, Down, Coarse), 1.5);
        assert_eq!(param_after(p, field, Up, Fine), 2.1);
        assert_eq!(param_after(p, field, Down, Fine), 1.9);
        let field = ParamField::MaxSpeed;
        assert_eq!(param_after(p, field, Up, Coarse), 250.0);
        assert_eq!(param_after(p, field, Down, Coarse), 150.0);
        assert_eq!(param_after(p, field, Up, Fine), 210.0);
        assert_eq!(param_after(p, field, Down, Fine), 190.0);
    }

    #[test]
    fn a_value_off_the_grid_lands_on_it_at_the_first_press() {
        assert_eq!(weight_after(0.4375, Up, Coarse), 0.5);
        assert_eq!(weight_after(0.4375, Down, Coarse), 0.4);
        assert_eq!(weight_after(0.4375, Up, Fine), 0.44);
        assert_eq!(weight_after(0.4375, Down, Fine), 0.43);
        assert_eq!(weight_after(-0.4375, Up, Coarse), -0.4);
        assert_eq!(weight_after(-0.4375, Down, Coarse), -0.5);
        let odd = Params {
            friction: 0.15,
            ..params()
        };
        assert_eq!(param_after(odd, ParamField::Friction, Up, Fine), 0.2);
        assert_eq!(param_after(odd, ParamField::Friction, Down, Fine), 0.1);
        assert_eq!(param_after(odd, ParamField::Friction, Up, Coarse), 0.5);
        assert_eq!(param_after(odd, ParamField::Friction, Down, Coarse), 0.0);
        let odd = Params {
            force_strength: 66.0,
            ..params()
        };
        assert_eq!(
            param_after(odd, ParamField::ForceStrength, Up, Coarse),
            70.0
        );
        assert_eq!(
            param_after(odd, ParamField::ForceStrength, Down, Coarse),
            60.0
        );
    }

    #[test]
    fn a_weight_stops_at_one_and_at_minus_one() {
        for step in [Coarse, Fine] {
            assert_eq!(weight_after(1.0, Up, step), 1.0);
            assert_eq!(weight_after(-1.0, Down, step), -1.0);
        }
        assert_eq!(weight_after(0.95, Up, Coarse), 1.0);
        assert_eq!(weight_after(-0.95, Down, Coarse), -1.0);
        assert_eq!(weight_after(0.999, Up, Fine), 1.0);
        assert_eq!(weight_after(1.0, Down, Coarse), 0.9);
        assert_eq!(weight_after(-1.0, Up, Fine), -0.99);
    }

    #[test]
    fn at_a_limit_the_rule_set_comes_back_unchanged() {
        let mut matrix = vec![0.4; 9];
        matrix[0] = 1.0;
        let rules = RuleSet::new(3, matrix, params()).unwrap();
        let target = Target::Weight {
            subject: 0,
            other: 0,
        };
        assert_eq!(nudge(&rules, target, Up, Coarse).unwrap(), rules);
    }

    #[test]
    fn the_radii_stop_at_their_neighbours() {
        let p = Params {
            r_repel: 25.0,
            r_peak: 28.0,
            r_attract: 30.0,
            ..params()
        };
        assert_eq!(param_after(p, ParamField::RPeak, Up, Coarse), 30.0);
        assert_eq!(param_after(p, ParamField::RPeak, Down, Coarse), 25.0);
        assert_eq!(param_after(p, ParamField::RRepel, Up, Coarse), 28.0);
        assert_eq!(param_after(p, ParamField::RAttract, Down, Coarse), 28.0);

        let touching = Params {
            r_repel: 30.0,
            r_peak: 30.0,
            r_attract: 30.0,
            ..params()
        };
        for step in [Coarse, Fine] {
            assert_eq!(param_after(touching, ParamField::RPeak, Up, step), 30.0);
            assert_eq!(param_after(touching, ParamField::RPeak, Down, step), 30.0);
            assert_eq!(param_after(touching, ParamField::RRepel, Up, step), 30.0);
            assert_eq!(
                param_after(touching, ParamField::RAttract, Down, step),
                30.0
            );
        }
        // The outer two are free on their open side.
        assert_eq!(param_after(touching, ParamField::RRepel, Down, Fine), 29.0);
        assert_eq!(param_after(touching, ParamField::RAttract, Up, Fine), 31.0);
    }

    #[test]
    fn the_fixed_limits_hold() {
        let low = Params {
            r_repel: 0.0,
            r_peak: 0.0,
            r_attract: 0.0,
            force_strength: 0.0,
            friction: 0.0,
            max_speed: 0.0,
        };
        for field in PARAMS {
            for step in [Coarse, Fine] {
                assert_eq!(param_after(low, field, Down, step), 0.0, "{field:?}");
            }
        }
        let high = Params {
            r_repel: 300.0,
            r_peak: 300.0,
            r_attract: 300.0,
            force_strength: 1000.0,
            friction: 10.0,
            max_speed: 2000.0,
        };
        for field in PARAMS {
            for step in [Coarse, Fine] {
                let value = field.get(&high);
                assert_eq!(param_after(high, field, Up, step), value, "{field:?}");
            }
        }
        let near = Params {
            r_attract: 298.0,
            force_strength: 995.0,
            friction: 9.8,
            max_speed: 1990.0,
            ..params()
        };
        assert_eq!(param_after(near, ParamField::RAttract, Up, Coarse), 300.0);
        assert_eq!(
            param_after(near, ParamField::ForceStrength, Up, Coarse),
            1000.0
        );
        assert_eq!(param_after(near, ParamField::Friction, Up, Coarse), 10.0);
        assert_eq!(param_after(near, ParamField::MaxSpeed, Up, Coarse), 2000.0);
    }

    #[test]
    fn a_value_loaded_above_its_limit_stays_on_up_and_comes_down_on_down() {
        let fast = Params {
            max_speed: 5000.0,
            ..params()
        };
        assert_eq!(param_after(fast, ParamField::MaxSpeed, Up, Coarse), 5000.0);
        assert_eq!(param_after(fast, ParamField::MaxSpeed, Up, Fine), 5000.0);
        assert_eq!(
            param_after(fast, ParamField::MaxSpeed, Down, Coarse),
            4950.0
        );
        assert_eq!(param_after(fast, ParamField::MaxSpeed, Down, Fine), 4990.0);

        // Radii above 300: each still moves, and still only between its neighbours.
        let wide = Params {
            r_repel: 400.0,
            r_peak: 500.0,
            r_attract: 600.0,
            ..params()
        };
        assert_eq!(param_after(wide, ParamField::RAttract, Up, Coarse), 600.0);
        assert_eq!(param_after(wide, ParamField::RAttract, Down, Coarse), 595.0);
        assert_eq!(param_after(wide, ParamField::RPeak, Up, Coarse), 505.0);
        assert_eq!(param_after(wide, ParamField::RRepel, Down, Fine), 399.0);
    }

    #[test]
    fn a_value_too_large_for_the_grid_comes_down_to_the_limit() {
        // At 1e12 neighbouring `f32`s are 65536 apart, so no grid step can lower the value;
        // `f32::MAX` does not fit in an `i64` of thousandths at all.
        for huge in [1.0e12_f32, 1.0e20, f32::MAX] {
            let p = Params {
                max_speed: huge,
                ..params()
            };
            assert_eq!(param_after(p, ParamField::MaxSpeed, Up, Coarse), huge);
            assert_eq!(param_after(p, ParamField::MaxSpeed, Down, Coarse), 2000.0);
            assert_eq!(param_after(p, ParamField::MaxSpeed, Down, Fine), 2000.0);

            let all = Params {
                r_repel: huge,
                r_peak: huge,
                r_attract: huge,
                force_strength: huge,
                friction: huge,
                max_speed: huge,
            };
            assert_eq!(param_after(all, ParamField::Friction, Down, Fine), 10.0);
            assert_eq!(
                param_after(all, ParamField::ForceStrength, Down, Fine),
                1000.0
            );
            // The radii come down from the inside out, each past the next one's old place.
            assert_eq!(param_after(all, ParamField::RAttract, Down, Fine), huge);
            assert_eq!(param_after(all, ParamField::RPeak, Down, Fine), huge);
            assert_eq!(param_after(all, ParamField::RRepel, Down, Fine), 300.0);
            let mut rules = rules_with(all);
            for field in [ParamField::RRepel, ParamField::RPeak, ParamField::RAttract] {
                rules = nudge(&rules, Target::Param(field), Down, Coarse).unwrap();
            }
            assert_eq!(rules.params().r_repel, 300.0);
            assert_eq!(rules.params().r_peak, 300.0);
            assert_eq!(rules.params().r_attract, 300.0);
        }
    }

    #[test]
    fn tiny_values_move_onto_the_grid() {
        // A subnormal weight is legal; a parameter this small is the smallest legal one.
        let subnormal = f32::from_bits(1);
        assert_eq!(weight_after(subnormal, Up, Coarse), 0.1);
        assert_eq!(weight_after(subnormal, Down, Coarse), -0.1);
        assert_eq!(weight_after(-subnormal, Up, Fine), 0.01);
        assert_eq!(weight_after(-0.0, Up, Fine), 0.01);
        let tiny = Params {
            friction: f32::MIN_POSITIVE,
            ..params()
        };
        assert_eq!(param_after(tiny, ParamField::Friction, Down, Fine), 0.0);
        assert_eq!(param_after(tiny, ParamField::Friction, Up, Fine), 0.1);
    }

    /// The short decimal text of `units` thousandths, as `{:?}` writes an `f32`.
    fn decimal(units: i64) -> String {
        let sign = if units < 0 { "-" } else { "" };
        let whole = units.abs() / 1000;
        let fraction = format!("{:03}", units.abs() % 1000);
        let fraction = fraction.trim_end_matches('0');
        let fraction = if fraction.is_empty() { "0" } else { fraction };
        format!("{sign}{whole}.{fraction}")
    }

    #[test]
    fn every_grid_value_prints_as_its_short_decimal() {
        assert_eq!(decimal(700), "0.7");
        assert_eq!(decimal(-1000), "-1.0");
        assert_eq!(decimal(25_000), "25.0");
        assert_eq!(decimal(-10), "-0.01");

        // Walk each row of the table from its lower limit to its upper limit with the fine
        // step, then back down, and compare every value's text.
        let rows: [(Target, Params, i64, i64, i64); 7] = [
            (
                Target::Weight {
                    subject: 0,
                    other: 0,
                },
                params(),
                -1_000,
                1_000,
                10,
            ),
            (
                Target::Param(ParamField::RRepel),
                Params {
                    r_peak: 300.0,
                    r_attract: 300.0,
                    ..params()
                },
                0,
                300_000,
                1_000,
            ),
            (
                Target::Param(ParamField::RPeak),
                Params {
                    r_repel: 0.0,
                    r_attract: 300.0,
                    ..params()
                },
                0,
                300_000,
                1_000,
            ),
            (
                Target::Param(ParamField::RAttract),
                Params {
                    r_repel: 0.0,
                    r_peak: 0.0,
                    ..params()
                },
                0,
                300_000,
                1_000,
            ),
            (
                Target::Param(ParamField::ForceStrength),
                params(),
                0,
                1_000_000,
                1_000,
            ),
            (
                Target::Param(ParamField::Friction),
                params(),
                0,
                10_000,
                100,
            ),
            (
                Target::Param(ParamField::MaxSpeed),
                params(),
                0,
                2_000_000,
                10_000,
            ),
        ];
        let read = |rules: &RuleSet, target: Target| match target {
            Target::Weight { .. } => rules.matrix()[0],
            Target::Param(field) => field.get(rules.params()),
        };
        for (target, params, lower, upper, fine) in rows {
            let mut rules = RuleSet::new(1, vec![0.0], params).unwrap();
            // Down to the lower limit first.
            loop {
                let next = nudge(&rules, target, Down, Coarse).unwrap();
                if next == rules {
                    break;
                }
                rules = next;
            }
            assert_eq!(format!("{:?}", read(&rules, target)), decimal(lower));
            let mut units = lower;
            while units < upper {
                units += fine;
                rules = nudge(&rules, target, Up, Fine).unwrap();
                let value = read(&rules, target);
                assert_eq!(format!("{value:?}"), decimal(units), "{target:?} going up");
            }
            assert_eq!(nudge(&rules, target, Up, Fine).unwrap(), rules);
            while units > lower {
                units -= fine;
                rules = nudge(&rules, target, Down, Fine).unwrap();
                let value = read(&rules, target);
                assert_eq!(
                    format!("{value:?}"),
                    decimal(units),
                    "{target:?} going down"
                );
            }
            assert_eq!(nudge(&rules, target, Down, Fine).unwrap(), rules);
        }
    }

    #[test]
    fn coarse_presses_stay_on_the_coarse_grid() {
        // Twenty coarse presses cross the whole weight range, each on a tenth.
        let mut rules = RuleSet::new(1, vec![-1.0], params()).unwrap();
        let target = Target::Weight {
            subject: 0,
            other: 0,
        };
        for press in 1..=20 {
            rules = nudge(&rules, target, Up, Coarse).unwrap();
            assert_eq!(
                format!("{:?}", rules.matrix()[0]),
                decimal(-1000 + press * 100)
            );
        }
        assert_eq!(rules.matrix()[0], 1.0);
    }

    #[test]
    fn ten_thousand_random_nudges_never_fail() {
        let mut rng = Rng::new(20261215);
        let mut pick = |n: u32| rng.next_below(n) as usize;
        let mut changed = 0;
        let mut rules = RuleSet::random(6, params(), &mut Rng::new(1)).unwrap();
        for round in 0..10_000 {
            if round % 500 == 0 {
                // A fresh valid rule set: another colour count, weights and parameters,
                // some of them off the grid and some above the limits.
                let colours = [1, 2, 3, 6, 17][pick(5)];
                let r_repel = pick(4000) as f32 * 0.137;
                let r_peak = r_repel + pick(4000) as f32 * 0.091;
                let r_attract = r_peak + pick(4000) as f32 * 0.113;
                let fresh = Params {
                    r_repel,
                    r_peak,
                    r_attract,
                    force_strength: pick(30_000) as f32 * 0.07,
                    friction: pick(3000) as f32 * 0.0077,
                    max_speed: pick(60_000) as f32 * 0.09,
                };
                let seed = round as u64 + 3;
                rules = RuleSet::random(colours, fresh, &mut Rng::new(seed)).unwrap();
            }
            let colours = rules.colours();
            let target = if pick(2) == 0 {
                Target::Weight {
                    subject: pick(colours as u32),
                    other: pick(colours as u32),
                }
            } else {
                Target::Param(PARAMS[pick(6)])
            };
            let direction = [Up, Down][pick(2)];
            let step = [Coarse, Fine][pick(2)];
            let next = nudge(&rules, target, direction, step)
                .unwrap_or_else(|error| panic!("round {round}: {target:?} {error} in {rules:?}"));
            assert_eq!(next.colours(), colours);
            if next != rules {
                changed += 1;
            }
            rules = next;
        }
        assert!(changed > 8_000, "only {changed} nudges changed a value");
    }

    #[test]
    fn a_weight_target_outside_the_matrix_is_an_error() {
        let rules = rules_with(params());
        for (subject, other) in [(3, 0), (0, 3), (usize::MAX, 0)] {
            let target = Target::Weight { subject, other };
            assert_eq!(
                nudge(&rules, target, Up, Coarse),
                Err(SimError::ColourOutOfRange)
            );
        }
    }

    #[test]
    fn nudge_never_changes_the_colour_count() {
        for colours in [1, 3, 6, 256] {
            let rules = RuleSet::random(colours, params(), &mut Rng::new(4)).unwrap();
            let last = colours - 1;
            let target = Target::Weight {
                subject: last,
                other: last,
            };
            let after = nudge(&rules, target, Up, Fine).unwrap();
            assert_eq!(after.colours(), colours);
            assert_eq!(after.matrix().len(), colours * colours);
            assert_ne!(after, rules);
            let differing = after
                .matrix()
                .iter()
                .zip(rules.matrix())
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(differing, 1);
        }
    }

    #[test]
    fn randomised_is_the_core_s_random_rule_set_for_that_seed() {
        let odd = Params {
            friction: 0.15,
            force_strength: 66.0,
            ..params()
        };
        let rules = rules_with(odd);
        for rule_seed in [0, 1, 8, u64::MAX] {
            let random = randomised(&rules, rule_seed).unwrap();
            let expected = RuleSet::random(3, odd, &mut Rng::new(rule_seed)).unwrap();
            assert_eq!(random, expected);
            assert_eq!(random.colours(), 3);
            assert_eq!(random.params(), &odd);
        }
        assert_ne!(randomised(&rules, 1), randomised(&rules, 2));
    }

    #[test]
    fn randomised_draws_the_matrix_the_app_draws_for_that_seed() {
        let config = SimConfig {
            particles: 10,
            ..SimConfig::default()
        };
        let six = RuleSet::new(6, vec![0.0; 36], Params::default()).unwrap();
        for rule_seed in [1, 7, 8] {
            let random = randomised(&six, rule_seed).unwrap();
            let built = build_simulation(&config, rule_seed).unwrap();
            assert_eq!(&random, built.rules());
        }
    }

    // --- conversions ---

    /// Three colours in a cycle, each converting the next, with the given contact radius.
    fn converting(params: Params, radius: f32) -> RuleSet {
        let rule = |by, from, to| Conversion {
            by,
            from,
            to,
            probability: 0.2,
            gain: 0.0,
        };
        let conversions =
            ConversionSet::new(radius, vec![rule(0, 1, 0), rule(1, 2, 1), rule(2, 0, 2)]).unwrap();
        rules_with(params)
            .with_conversions(Some(conversions))
            .unwrap()
    }

    #[test]
    fn the_only_limit_with_a_reason_is_r_attract_held_down_by_a_contact_radius_above_r_peak() {
        let converting = |r_peak: f32, r_attract: f32, radius: f32| {
            let params = Params {
                r_peak,
                r_attract,
                ..Params::default()
            };
            let rule = Conversion {
                by: 0,
                from: 1,
                to: 0,
                probability: 0.5,
                gain: 0.0,
            };
            RuleSet::new(2, vec![0.0; 4], params)
                .unwrap()
                .with_conversions(Some(ConversionSet::new(radius, vec![rule]).unwrap()))
                .unwrap()
        };
        let r_attract = Target::Param(ParamField::RAttract);
        let reason = Some("the conversion radius");

        // At the contact radius, which is above `r_peak`: the one case.
        let held = converting(30.0, 40.0, 40.0);
        assert_eq!(limit_reason(&held, r_attract, Direction::Down), reason);
        for step in [Step::Coarse, Step::Fine] {
            assert_eq!(
                nudge(&held, r_attract, Direction::Down, step).unwrap(),
                held
            );
        }
        // Upwards it is free, so there is nothing to explain.
        assert_eq!(limit_reason(&held, r_attract, Direction::Up), None);

        // Above the contact radius the nudge moves, whatever the size of the step.
        let free = converting(30.0, 41.0, 40.0);
        assert_eq!(limit_reason(&free, r_attract, Direction::Down), None);
        assert_ne!(
            nudge(&free, r_attract, Direction::Down, Step::Fine).unwrap(),
            free
        );

        // Held by `r_peak`: the contact radius is below it, or equal to it.
        for radius in [20.0, 50.0] {
            let at_peak = converting(50.0, 50.0, radius);
            assert_eq!(limit_reason(&at_peak, r_attract, Direction::Down), None);
            assert_eq!(
                nudge(&at_peak, r_attract, Direction::Down, Step::Coarse).unwrap(),
                at_peak
            );
        }

        // No conversions, and every other target of a converting rule set.
        let plain = held.with_conversions(None).unwrap();
        assert_eq!(limit_reason(&plain, r_attract, Direction::Down), None);
        let others = ParamField::ALL
            .into_iter()
            .filter(|field| *field != ParamField::RAttract)
            .map(Target::Param)
            .chain([Target::Weight {
                subject: 0,
                other: 1,
            }]);
        for target in others {
            for direction in [Direction::Up, Direction::Down] {
                assert_eq!(limit_reason(&held, target, direction), None, "{target:?}");
            }
        }
    }

    #[test]
    fn every_nudge_keeps_the_conversions() {
        let rules = converting(params(), 20.0);
        let conversions = rules.conversions().unwrap().clone();
        let mut targets: Vec<Target> = PARAMS.into_iter().map(Target::Param).collect();
        targets.push(Target::Weight {
            subject: 1,
            other: 2,
        });
        for target in targets {
            for direction in [Up, Down] {
                for step in [Coarse, Fine] {
                    let after = nudge(&rules, target, direction, step).unwrap();
                    assert_ne!(after, rules, "{target:?} {direction:?} {step:?}");
                    assert_eq!(after.conversions(), Some(&conversions), "{target:?}");
                    // The same nudge without conversions moves the same value the same way.
                    let plain = nudge(&rules_with(params()), target, direction, step).unwrap();
                    assert_eq!(after.matrix(), plain.matrix());
                    assert_eq!(after.params(), plain.params());
                    assert_eq!(
                        after,
                        plain.with_conversions(Some(conversions.clone())).unwrap()
                    );
                }
            }
        }
    }

    #[test]
    fn r_attract_stops_at_the_contact_radius_on_the_way_down() {
        // The contact radius (40) is above `r_peak` (30): it is the limit.
        let p = Params {
            r_repel: 25.0,
            r_peak: 30.0,
            r_attract: 43.0,
            ..params()
        };
        let rules = converting(p, 40.0);
        let target = Target::Param(ParamField::RAttract);
        let down = |rules: &RuleSet, step| nudge(rules, target, Down, step).unwrap();
        assert_eq!(down(&rules, Fine).params().r_attract, 42.0);
        let at_limit = down(&rules, Coarse);
        assert_eq!(at_limit.params().r_attract, 40.0);
        for step in [Coarse, Fine] {
            assert_eq!(
                down(&at_limit, step),
                at_limit,
                "at the limit nothing changes"
            );
        }
        assert_eq!(at_limit.conversions(), rules.conversions());
        // Without conversions the same value goes on down to `r_peak`.
        assert_eq!(param_after(p, ParamField::RAttract, Down, Coarse), 40.0);
        let plain_at_40 = Params {
            r_attract: 40.0,
            ..p
        };
        assert_eq!(
            param_after(plain_at_40, ParamField::RAttract, Down, Coarse),
            35.0
        );

        // A contact radius off the grid is still the limit, exactly.
        let rules = converting(p, 40.5);
        let stopped = down(&down(&rules, Coarse), Coarse);
        assert_eq!(stopped.params().r_attract, 40.5);
        assert_eq!(down(&stopped, Fine), stopped);

        // A contact radius below `r_peak` changes nothing: `r_peak` is the limit as before.
        let rules = converting(p, 20.0);
        let mut low = rules.clone();
        for _ in 0..10 {
            low = down(&low, Coarse);
        }
        assert_eq!(low.params().r_attract, 30.0);

        // A contact radius equal to `r_attract`: no way down, and up is free.
        let rules = converting(p, 43.0);
        assert_eq!(down(&rules, Fine), rules);
        let up = nudge(&rules, target, Up, Fine).unwrap();
        assert_eq!(up.params().r_attract, 44.0);
    }

    #[test]
    fn the_core_refuses_what_the_limit_prevents() {
        // The limit is not decoration: the candidate one step below it is a refused rule set.
        let p = Params {
            r_peak: 30.0,
            r_attract: 40.0,
            ..params()
        };
        let rules = converting(p, 40.0);
        let below = Params {
            r_attract: 39.0,
            ..p
        };
        assert_eq!(
            rules.with_params(below),
            Err(SimError::InvalidContactRadius {
                value: 40.0,
                r_attract: Some(39.0)
            })
        );
    }

    #[test]
    fn ten_thousand_random_nudges_of_converting_rules_never_fail_and_keep_the_conversions() {
        let mut rng = Rng::new(20261216);
        let mut pick = |n: u32| rng.next_below(n) as usize;
        let mut rules = converting(params(), 20.0);
        let mut conversions = rules.conversions().unwrap().clone();
        let mut changed = 0;
        for round in 0..10_000 {
            if round % 500 == 0 {
                let r_repel = pick(400) as f32 * 0.137;
                let r_peak = r_repel + pick(400) as f32 * 0.091;
                let r_attract = r_peak + pick(400) as f32 * 0.113;
                let fresh = Params {
                    r_repel,
                    r_peak,
                    r_attract,
                    ..params()
                };
                // Anywhere from 0 to `r_attract` itself.
                let radius = r_attract * pick(5) as f32 / 4.0;
                rules = converting(fresh, radius);
                conversions = rules.conversions().unwrap().clone();
            }
            let target = if pick(4) == 0 {
                Target::Weight {
                    subject: pick(3),
                    other: pick(3),
                }
            } else {
                Target::Param(PARAMS[pick(3)])
            };
            let direction = [Up, Down][pick(2)];
            let step = [Coarse, Fine][pick(2)];
            let next = nudge(&rules, target, direction, step)
                .unwrap_or_else(|error| panic!("round {round}: {target:?} {error} in {rules:?}"));
            assert_eq!(next.conversions(), Some(&conversions), "round {round}");
            assert!(next.params().r_attract >= conversions.radius());
            if next != rules {
                changed += 1;
            }
            rules = next;
        }
        assert!(changed > 5_000, "only {changed} nudges changed a value");
    }

    #[test]
    fn randomised_keeps_the_conversions_and_draws_the_same_weights_as_without_them() {
        let odd = Params {
            friction: 0.15,
            ..params()
        };
        let rules = converting(odd, 20.0);
        for rule_seed in [0, 1, 8, u64::MAX] {
            let random = randomised(&rules, rule_seed).unwrap();
            let plain = RuleSet::random(3, odd, &mut Rng::new(rule_seed)).unwrap();
            assert_eq!(random.matrix(), plain.matrix());
            assert_eq!(random.params(), &odd);
            assert_eq!(random.colours(), 3);
            assert_eq!(random.conversions(), rules.conversions());
            assert_ne!(random.matrix(), rules.matrix());
        }
    }

    // --- energy (milestone 7, stage 2) ---

    /// [`converting`] with an energy table and a different gain on each rule.
    fn with_energy(params: Params, radius: f32) -> RuleSet {
        let energy =
            EnergySet::new(vec![3.0, 0.0, 6.0], vec![1.0, 0.0, 0.5], vec![2, 1, 1]).unwrap();
        let rule = |by, from, to, gain| Conversion {
            by,
            from,
            to,
            probability: 0.2,
            gain,
        };
        let rules = vec![rule(0, 1, 0, 1.5), rule(1, 2, 1, 0.0), rule(2, 0, 2, 0.25)];
        rules_with(params)
            .with_energy(Some(energy))
            .unwrap()
            .with_conversions(Some(ConversionSet::new(radius, rules).unwrap()))
            .unwrap()
    }

    /// The gains of a rule set's conversion rules, in list order.
    fn gains(rules: &RuleSet) -> Vec<f32> {
        let conversions = rules.conversions().unwrap();
        conversions.rules().iter().map(|rule| rule.gain).collect()
    }

    #[test]
    fn every_nudge_keeps_the_energy_table_and_the_gains() {
        let rules = with_energy(params(), 20.0);
        let energy = rules.energy().unwrap().clone();
        assert_eq!(energy.initial(), [3.0, 0.0, 6.0]);
        assert_eq!(energy.drain(), [1.0, 0.0, 0.5]);
        assert_eq!(energy.starve_to(), [2, 1, 1]);
        let mut targets: Vec<Target> = PARAMS.into_iter().map(Target::Param).collect();
        targets.push(Target::Weight {
            subject: 1,
            other: 2,
        });
        for target in targets {
            for direction in [Up, Down] {
                for step in [Coarse, Fine] {
                    let after = nudge(&rules, target, direction, step).unwrap();
                    assert_ne!(after, rules, "{target:?} {direction:?} {step:?}");
                    assert_eq!(after.energy(), Some(&energy), "{target:?}");
                    assert_eq!(after.conversions(), rules.conversions(), "{target:?}");
                    assert_eq!(gains(&after), [1.5, 0.0, 0.25], "{target:?}");
                    // The same nudge without energy moves the same value the same way.
                    let plain = nudge(&converting(params(), 20.0), target, direction, step);
                    let plain = plain.unwrap();
                    assert_eq!(after.matrix(), plain.matrix());
                    assert_eq!(after.params(), plain.params());
                }
            }
        }
    }

    #[test]
    fn energy_changes_no_limit_and_no_reason() {
        // The contact radius (40) is above `r_peak` (30): `r_attract` stops there with an
        // energy table exactly as without one, for the same reason.
        let p = Params {
            r_peak: 30.0,
            r_attract: 43.0,
            ..params()
        };
        let target = Target::Param(ParamField::RAttract);
        let mut rules = with_energy(p, 40.0);
        let mut plain = converting(p, 40.0);
        for _ in 0..4 {
            assert_eq!(
                limit_reason(&rules, target, Down),
                limit_reason(&plain, target, Down)
            );
            rules = nudge(&rules, target, Down, Coarse).unwrap();
            plain = nudge(&plain, target, Down, Coarse).unwrap();
            assert_eq!(rules.params(), plain.params());
            assert_eq!(gains(&rules), [1.5, 0.0, 0.25]);
        }
        assert_eq!(rules.params().r_attract, 40.0);
        assert_eq!(
            limit_reason(&rules, target, Down),
            Some("the conversion radius")
        );

        // Energy without conversions has no contact radius: `r_peak` is the limit, and no
        // limit has a reason.
        let decay = with_energy(p, 40.0).with_conversions(None).unwrap();
        assert!(decay.energy().is_some());
        let mut low = decay.clone();
        for _ in 0..4 {
            assert_eq!(limit_reason(&low, target, Down), None);
            low = nudge(&low, target, Down, Coarse).unwrap();
        }
        assert_eq!(low.params().r_attract, 30.0);
        assert_eq!(low.energy(), decay.energy());
    }

    #[test]
    fn randomised_keeps_the_energy_table_and_the_gains_and_draws_the_same_weights() {
        let odd = Params {
            friction: 0.15,
            ..params()
        };
        let rules = with_energy(odd, 20.0);
        for rule_seed in [0, 1, 8, u64::MAX] {
            let random = randomised(&rules, rule_seed).unwrap();
            let plain = RuleSet::random(3, odd, &mut Rng::new(rule_seed)).unwrap();
            assert_eq!(random.matrix(), plain.matrix());
            assert_eq!(random.params(), &odd);
            assert_eq!(random.energy(), rules.energy());
            assert_eq!(random.conversions(), rules.conversions());
            assert_eq!(gains(&random), [1.5, 0.0, 0.25]);
            assert_ne!(random.matrix(), rules.matrix());
        }

        // Energy alone is kept too.
        let decay = rules.with_conversions(None).unwrap();
        let random = randomised(&decay, 8).unwrap();
        assert_eq!(random.energy(), decay.energy());
        assert_eq!(random.conversions(), None);
    }

    #[test]
    fn parameter_names_are_the_rule_file_s() {
        let names: Vec<&str> = PARAMS.into_iter().map(ParamField::name).collect();
        assert_eq!(
            names,
            [
                "r_repel",
                "r_peak",
                "r_attract",
                "force_strength",
                "friction",
                "max_speed"
            ]
        );
    }
}
