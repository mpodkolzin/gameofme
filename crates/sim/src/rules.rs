//! Rule sets: the interaction matrix, the shared parameters, and the force curve.

use std::collections::BTreeMap;

use crate::{Rng, SimError};

/// The parameters shared by every colour pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Below this distance particles repel regardless of the matrix.
    pub r_repel: f32,
    /// The distance at which the matrix weight applies in full.
    pub r_peak: f32,
    /// At and beyond this distance there is no interaction.
    pub r_attract: f32,
    /// Multiplies the summed force before it changes the velocity.
    pub force_strength: f32,
    /// Velocity decays by `exp(-friction * dt)` every step.
    pub friction: f32,
    /// Cap on a particle's speed. After a step, speed is at most `max_speed * (1.0 + 1e-6)`:
    /// rounding in the final cast to `f32` can leave it about 6e-8 (relative) over.
    pub max_speed: f32,
}

impl Default for Params {
    fn default() -> Params {
        Params {
            r_repel: 25.0,
            r_peak: 50.0,
            r_attract: 75.0,
            force_strength: 100.0,
            friction: 2.0,
            max_speed: 200.0,
        }
    }
}

impl Params {
    /// Checks that all six values are finite, not negative, and either zero or a normal
    /// number, and that `r_repel <= r_peak <= r_attract`. Zero is allowed everywhere.
    ///
    /// Subnormal values are rejected because arithmetic on them loses too much precision for
    /// the step to keep its promises: a subnormal `max_speed`, for example, cannot be honoured.
    ///
    /// The first failure is reported: the six values in declaration order as `InvalidParam`
    /// with the field's name, then the ordering of the radii as `UnorderedRadii`.
    pub fn validate(&self) -> Result<(), SimError> {
        let all = [
            ("r_repel", self.r_repel),
            ("r_peak", self.r_peak),
            ("r_attract", self.r_attract),
            ("force_strength", self.force_strength),
            ("friction", self.friction),
            ("max_speed", self.max_speed),
        ];
        for (field, value) in all {
            if !is_valid_value(value) {
                return Err(SimError::InvalidParam { field, value });
            }
        }
        if self.r_repel <= self.r_peak && self.r_peak <= self.r_attract {
            Ok(())
        } else {
            Err(SimError::UnorderedRadii {
                r_repel: self.r_repel,
                r_peak: self.r_peak,
                r_attract: self.r_attract,
            })
        }
    }
}

/// One conversion rule: a particle of colour `by`, in contact with one of colour `from`, turns
/// it into `to` with this `probability` per step and per pair. `1.0` is certain and `0.0`
/// never converts.
///
/// `by` may equal `from` (a colour converts its own kind) and `by` may equal `to` (the usual
/// "eaten by" rule). `from` must differ from `to`. The fields are public because a rule is
/// only checked when it enters a [`ConversionSet`] and then a [`RuleSet`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conversion {
    /// The colour that converts.
    pub by: usize,
    /// The colour that is converted.
    pub from: usize,
    /// The colour it becomes.
    pub to: usize,
    /// The chance per step and per pair in contact, in `[0, 1]`.
    pub probability: f32,
}

/// A contact radius and at least one conversion rule. A `ConversionSet` that exists has
/// passed the checks of [`ConversionSet::new`]; the checks that need a colour count and
/// `r_attract` are made when it enters a [`RuleSet`].
#[derive(Debug, Clone, PartialEq)]
pub struct ConversionSet {
    radius: f32,
    rules: Vec<Conversion>,
}

impl ConversionSet {
    /// Builds a conversion set. Two particles are in contact when they are closer than
    /// `radius`.
    ///
    /// The first failure is reported, in this order:
    ///
    /// 1. the radius, by the rule of a [`Params`] value (finite, not negative, zero or a
    ///    normal number): [`SimError::InvalidContactRadius`] with `r_attract: None`;
    /// 2. an empty list: [`SimError::NoConversions`];
    /// 3. each rule in list order, and for one rule in this order: `from == to`
    ///    ([`SimError::ConversionWithoutEffect`]), a probability outside `[0, 1]` or NaN
    ///    ([`SimError::InvalidProbability`]), and a `(by, from)` pair that an earlier rule
    ///    already has ([`SimError::DuplicateConversion`]).
    ///
    /// The colours are not checked against a colour count here; a [`RuleSet`] does that.
    pub fn new(radius: f32, rules: Vec<Conversion>) -> Result<ConversionSet, SimError> {
        if !is_valid_value(radius) {
            return Err(SimError::InvalidContactRadius {
                value: radius,
                r_attract: None,
            });
        }
        if rules.is_empty() {
            return Err(SimError::NoConversions);
        }
        // Only looked up, never iterated, so the map's order cannot reach a result.
        let mut seen: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for (index, rule) in rules.iter().enumerate() {
            if rule.from == rule.to {
                return Err(SimError::ConversionWithoutEffect { rule: index });
            }
            // `contains` is false for NaN.
            if !(0.0..=1.0).contains(&rule.probability) {
                return Err(SimError::InvalidProbability {
                    rule: index,
                    value: rule.probability,
                });
            }
            if let Some(&first) = seen.get(&(rule.by, rule.from)) {
                return Err(SimError::DuplicateConversion { rule: index, first });
            }
            seen.insert((rule.by, rule.from), index);
        }
        Ok(ConversionSet { radius, rules })
    }

    /// The contact radius: a conversion needs a distance strictly below it.
    pub fn radius(&self) -> f32 {
        self.radius
    }

    /// The rules, in the order they were given. Never empty.
    pub fn rules(&self) -> &[Conversion] {
        &self.rules
    }
}

/// What a conversion rule does to its target, as the step reads it from the lookup table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ConversionOutcome {
    /// The colour the target becomes.
    pub(crate) to: u8,
    /// The chance per step and per pair, in `[0, 1]`.
    pub(crate) probability: f32,
}

/// The conversion rules of a rule set as a dense table, derived from its conversion set and
/// `colours` and from nothing else. Both vectors are empty only before `RuleSet::validated`
/// has filled them.
#[derive(Debug, Clone, PartialEq, Default)]
struct ConversionTable {
    /// Indexed `[from * colours + by]`.
    cells: Vec<Option<ConversionOutcome>>,
    /// Indexed by colour: whether any rule has it as `from`.
    convertible: Vec<bool>,
}

impl ConversionTable {
    /// The table for rules whose colours are all below `colours`.
    fn build(conversions: &ConversionSet, colours: usize) -> ConversionTable {
        let mut cells = vec![None; colours * colours];
        let mut convertible = vec![false; colours];
        for rule in conversions.rules() {
            cells[rule.from * colours + rule.by] = Some(ConversionOutcome {
                // `to < colours <= 256`, checked by the caller.
                to: rule.to as u8,
                probability: rule.probability,
            });
            convertible[rule.from] = true;
        }
        ConversionTable { cells, convertible }
    }
}

/// A rule set's conversions with their lookup table. The two sit behind one pointer in
/// [`RuleSet`], so a rule set without conversions is one word larger than it was before
/// conversions existed, and the step's "no conversions" test is a null check.
#[derive(Debug, Clone, PartialEq)]
struct IndexedConversions {
    set: ConversionSet,
    /// Derived from `set` and the colour count by `RuleSet::validated`; never set anywhere
    /// else.
    table: ConversionTable,
}

/// The rule of a [`Params`] value: finite, not negative, and zero or a normal number.
fn is_valid_value(value: f32) -> bool {
    value.is_finite() && value >= 0.0 && (value == 0.0 || value.is_normal())
}

/// An interaction matrix with its parameters and, optionally, conversion rules. A `RuleSet`
/// that exists is valid: the fields are private and every constructor validates.
///
/// Every way of building one ends in the private `validated`, and the `with_*` methods copy
/// the parts they do not replace with struct-update syntax. A field added later is therefore
/// carried by all of them without a change there.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleSet {
    colours: usize,
    matrix: Vec<f32>,
    params: Params,
    conversions: Option<Box<IndexedConversions>>,
}

impl RuleSet {
    /// The largest colour count, set by particle colours being `u8` indices.
    pub const MAX_COLOURS: usize = 256;

    /// Builds a rule set from a row-major matrix, without conversions.
    ///
    /// Requires `1 <= colours <= 256`, `matrix.len() == colours * colours`, every weight
    /// finite and in `[-1, 1]`, and valid `params`.
    ///
    /// The first failure is reported, in this order: the colour count, the matrix length, the
    /// first bad weight in row-major order (row = subject, column = other, both from zero),
    /// then the parameters in the order of [`Params::validate`].
    pub fn new(colours: usize, matrix: Vec<f32>, params: Params) -> Result<RuleSet, SimError> {
        RuleSet {
            colours,
            matrix,
            params,
            conversions: None,
        }
        .validated()
    }

    /// Checks every part and the relations between them, and rebuilds the lookup table. The
    /// one place a `RuleSet` becomes valid.
    ///
    /// The first failure is reported: the checks of [`RuleSet::new`] in its order, then for
    /// each conversion rule in list order its `by`, `from` and `to` against the colour count
    /// ([`SimError::ConversionColourOutOfRange`]), then the contact radius against
    /// `r_attract` ([`SimError::InvalidContactRadius`] with `r_attract: Some(..)`). The
    /// search is prepared with `r_attract`, so a larger contact radius could not be honoured.
    fn validated(mut self) -> Result<RuleSet, SimError> {
        let colours = self.colours;
        if !(1..=Self::MAX_COLOURS).contains(&colours) {
            return Err(SimError::InvalidColourCount { colours });
        }
        if self.matrix.len() != colours * colours {
            return Err(SimError::InvalidMatrixLength {
                colours,
                len: self.matrix.len(),
            });
        }
        // `contains` is false for NaN, so this also rejects non-finite weights.
        if let Some(index) = self.matrix.iter().position(|w| !(-1.0..=1.0).contains(w)) {
            return Err(SimError::InvalidWeight {
                subject: index / colours,
                other: index % colours,
                value: self.matrix[index],
            });
        }
        self.params.validate()?;
        if let Some(indexed) = &mut self.conversions {
            let conversions = &indexed.set;
            for (rule, conversion) in conversions.rules().iter().enumerate() {
                let named = [
                    ("by", conversion.by),
                    ("from", conversion.from),
                    ("to", conversion.to),
                ];
                for (field, value) in named {
                    if value >= colours {
                        return Err(SimError::ConversionColourOutOfRange {
                            rule,
                            field,
                            value,
                            colours,
                        });
                    }
                }
            }
            if conversions.radius() > self.params.r_attract {
                return Err(SimError::InvalidContactRadius {
                    value: conversions.radius(),
                    r_attract: Some(self.params.r_attract),
                });
            }
            indexed.table = ConversionTable::build(conversions, colours);
        }
        Ok(self)
    }

    /// A copy with the matrix replaced and every other part kept, conversions included.
    /// The colour count is kept, so `matrix` must hold `colours() * colours()` weights.
    ///
    /// Fails as [`RuleSet::new`] would for this matrix.
    pub fn with_matrix(&self, matrix: Vec<f32>) -> Result<RuleSet, SimError> {
        RuleSet {
            matrix,
            ..self.clone()
        }
        .validated()
    }

    /// A copy with the parameters replaced and every other part kept, conversions included.
    ///
    /// Fails as [`RuleSet::new`] would for these parameters, and with
    /// [`SimError::InvalidContactRadius`] when the new `r_attract` is below the contact
    /// radius of the conversions.
    pub fn with_params(&self, params: Params) -> Result<RuleSet, SimError> {
        RuleSet {
            params,
            ..self.clone()
        }
        .validated()
    }

    /// A copy with the conversions replaced and every other part kept. `None` removes them.
    ///
    /// Fails with [`SimError::ConversionColourOutOfRange`] for the first rule, in list
    /// order, that names a colour not below `colours()` (`by`, then `from`, then `to`), and
    /// otherwise with [`SimError::InvalidContactRadius`] when the contact radius is above
    /// `r_attract`.
    pub fn with_conversions(
        &self,
        conversions: Option<ConversionSet>,
    ) -> Result<RuleSet, SimError> {
        // The table is filled by `validated`, once the colours are known to be in range.
        let conversions = conversions.map(|set| {
            Box::new(IndexedConversions {
                set,
                table: ConversionTable::default(),
            })
        });
        RuleSet {
            conversions,
            ..self.clone()
        }
        .validated()
    }

    /// Builds a rule set with random weights, drawn in row-major order as
    /// `next_f32() * 2.0 - 1.0`. Nothing is drawn if `colours` or `params` is invalid.
    pub fn random(colours: usize, params: Params, rng: &mut Rng) -> Result<RuleSet, SimError> {
        if !(1..=Self::MAX_COLOURS).contains(&colours) {
            return Err(SimError::InvalidColourCount { colours });
        }
        params.validate()?;
        let matrix = (0..colours * colours)
            .map(|_| rng.next_f32() * 2.0 - 1.0)
            .collect();
        RuleSet::new(colours, matrix, params)
    }

    /// The number of colours.
    pub fn colours(&self) -> usize {
        self.colours
    }

    /// The shared parameters.
    pub fn params(&self) -> &Params {
        &self.params
    }

    /// The weights in row-major order; the length is `colours * colours`.
    pub fn matrix(&self) -> &[f32] {
        &self.matrix
    }

    /// The conversion rules, or `None` when the rule set has none. `None` is the only form
    /// of "no conversions": a [`ConversionSet`] is never empty.
    pub fn conversions(&self) -> Option<&ConversionSet> {
        self.conversions.as_deref().map(|indexed| &indexed.set)
    }

    /// The colours whose populations the conversions act on, ascending and without repeats:
    /// those named as `from` or `to` in a rule. Every colour when there are no conversions.
    ///
    /// A colour that appears only as `by` converts others but its own count never changes
    /// through that rule, so it is left out.
    pub fn participating_colours(&self) -> Vec<usize> {
        let Some(conversions) = self.conversions() else {
            return (0..self.colours).collect();
        };
        let mut named = vec![false; self.colours];
        for rule in conversions.rules() {
            named[rule.from] = true;
            named[rule.to] = true;
        }
        (0..self.colours).filter(|&colour| named[colour]).collect()
    }

    /// The rule for a particle of colour `by` in contact with one of colour `from`, or
    /// `None` when there is no such rule, no conversions, or either colour does not exist.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the step reads whole rows with conversion_row")
    )]
    pub(crate) fn conversion_for(&self, by: u8, from: u8) -> Option<ConversionOutcome> {
        let (by, from) = (by as usize, from as usize);
        if by >= self.colours {
            // Without this, an out-of-range `by` would alias into the next row.
            return None;
        }
        let table = &self.conversions.as_deref()?.table;
        *table.cells.get(from * self.colours + by)?
    }

    /// The rules that convert a particle of colour `from`, indexed by the converter's colour
    /// (`by`); the length is `colours()`. `None` when nothing converts that colour: no
    /// conversions, no rule with this `from`, or a colour that does not exist. The step
    /// fetches this once per particle, like [`RuleSet::row`], and skips the conversion test
    /// for the particle when it is `None`.
    pub(crate) fn conversion_row(&self, from: u8) -> Option<&[Option<ConversionOutcome>]> {
        let from = from as usize;
        let table = &self.conversions.as_deref()?.table;
        if !*table.convertible.get(from)? {
            return None;
        }
        let start = from * self.colours;
        Some(&table.cells[start..start + self.colours])
    }

    /// The weight for the force **on** a particle of colour `subject` **from** a neighbour of
    /// colour `other`. Positive means the subject is pulled toward the other.
    ///
    /// Panics if either colour is not below `colours()`.
    pub fn weight(&self, subject: u8, other: u8) -> f32 {
        let (subject, other) = (subject as usize, other as usize);
        assert!(
            subject < self.colours && other < self.colours,
            "colour out of range"
        );
        self.matrix[subject * self.colours + other]
    }

    /// The weights for the force on a particle of colour `subject`, indexed by the other
    /// particle's colour. The step fetches this once per particle instead of calling
    /// [`RuleSet::weight`] once per pair.
    ///
    /// Panics if `subject` is not below `colours()`.
    pub(crate) fn row(&self, subject: u8) -> &[f32] {
        let start = subject as usize * self.colours;
        &self.matrix[start..start + self.colours]
    }
}

/// Signed force magnitude at distance `d`. Positive pulls the subject toward the other
/// particle.
///
/// The parenthesisation is fixed by the design (section 1.3): every denominator is greater
/// than zero because of the branch that guards it, and `weight * (a / a)` is exactly
/// `weight`.
pub fn force(d: f32, weight: f32, p: &Params) -> f32 {
    if d >= p.r_attract {
        0.0
    } else if d < p.r_repel {
        d / p.r_repel - 1.0
    } else if d < p.r_peak {
        weight * ((d - p.r_repel) / (p.r_peak - p.r_repel))
    } else {
        weight * ((p.r_attract - d) / (p.r_attract - p.r_peak))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEIGHTS: [f32; 2] = [0.5, -0.5];

    fn radii(r_repel: f32, r_peak: f32, r_attract: f32) -> Params {
        Params {
            r_repel,
            r_peak,
            r_attract,
            ..Params::default()
        }
    }

    #[test]
    fn default_params_match_the_reference_values() {
        let p = Params::default();
        assert_eq!(p.r_repel, 25.0);
        assert_eq!(p.r_peak, 50.0);
        assert_eq!(p.r_attract, 75.0);
        assert_eq!(p.force_strength, 100.0);
        assert_eq!(p.friction, 2.0);
        assert_eq!(p.max_speed, 200.0);
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn force_at_each_radius_boundary() {
        let p = Params::default();
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(25.0, w, &p), 0.0);
            assert_eq!(force(50.0, w, &p), w);
            assert_eq!(force(75.0, w, &p), 0.0);
            assert_eq!(force(75.001, w, &p), 0.0);
            assert_eq!(force(1e6, w, &p), 0.0);
            assert_eq!(force(f32::MAX, w, &p), 0.0);
        }
    }

    #[test]
    fn force_at_segment_midpoints() {
        let p = Params::default();
        for w in WEIGHTS {
            assert_eq!(force(12.5, w, &p), -0.5);
            assert_eq!(force(37.5, w, &p), w / 2.0);
            assert_eq!(force(62.5, w, &p), w / 2.0);
        }
    }

    #[test]
    fn repulsion_below_r_repel_ignores_the_weight() {
        let p = Params::default();
        for d in [0.0, 1.0, 12.5, 24.0, 24.999] {
            let reference = force(d, 0.0, &p);
            assert!((-1.0..0.0).contains(&reference), "d = {d}: {reference}");
            for w in [-1.0, -0.5, 0.5, 1.0] {
                assert_eq!(force(d, w, &p), reference);
            }
        }
    }

    #[test]
    fn force_with_full_weight_peaks_at_r_peak() {
        let p = Params::default();
        assert_eq!(force(50.0, 1.0, &p), 1.0);
        assert_eq!(force(50.0, -1.0, &p), -1.0);
        for d in [26.0, 40.0, 49.0, 51.0, 60.0, 74.0] {
            let f = force(d, 1.0, &p);
            assert!(f > 0.0 && f < 1.0, "d = {d}: {f}");
        }
    }

    #[test]
    fn force_with_all_radii_zero_is_zero() {
        let p = radii(0.0, 0.0, 0.0);
        for w in WEIGHTS {
            for d in [0.0, 10.0, 20.0] {
                assert_eq!(force(d, w, &p), 0.0);
            }
        }
    }

    #[test]
    fn force_with_r_repel_equal_to_r_peak() {
        let p = radii(10.0, 10.0, 20.0);
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(10.0, w, &p), w);
            assert_eq!(force(15.0, w, &p), w / 2.0);
            assert_eq!(force(20.0, w, &p), 0.0);
        }
    }

    #[test]
    fn force_with_r_peak_equal_to_r_attract() {
        let p = radii(5.0, 10.0, 10.0);
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(7.5, w, &p), w / 2.0);
            assert_eq!(force(10.0, w, &p), 0.0);
            assert_eq!(force(20.0, w, &p), 0.0);
        }
    }

    #[test]
    fn force_with_all_radii_equal() {
        let p = radii(10.0, 10.0, 10.0);
        for w in WEIGHTS {
            assert_eq!(force(0.0, w, &p), -1.0);
            assert_eq!(force(5.0, w, &p), -0.5);
            assert_eq!(force(10.0, w, &p), 0.0);
            assert_eq!(force(20.0, w, &p), 0.0);
        }
    }

    #[test]
    fn force_is_finite_for_every_degenerate_shape() {
        for r in [0.0_f32, 1e-30, 10.0, 1e30, f32::MAX] {
            let shapes = [
                radii(0.0, 0.0, 0.0),
                radii(0.0, 0.0, r),
                radii(0.0, r, r),
                radii(r, r, r),
                radii(r / 2.0, r, r),
                radii(r / 2.0, r / 2.0, r),
            ];
            for p in shapes {
                assert_eq!(p.validate(), Ok(()));
                for w in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                    for d in [0.0, r / 2.0, r, r * 2.0] {
                        let f = force(d, w, &p);
                        assert!(f.is_finite(), "d = {d}, w = {w}, {p:?}: {f}");
                        assert!((-1.0..=1.0).contains(&f), "d = {d}, w = {w}, {p:?}: {f}");
                    }
                }
            }
        }
    }

    /// One setter per parameter, in declaration order.
    type Setter = fn(&mut Params, f32);

    const SETTERS: [(&str, Setter); 6] = [
        ("r_repel", |p, v| p.r_repel = v),
        ("r_peak", |p, v| p.r_peak = v),
        ("r_attract", |p, v| p.r_attract = v),
        ("force_strength", |p, v| p.force_strength = v),
        ("friction", |p, v| p.friction = v),
        ("max_speed", |p, v| p.max_speed = v),
    ];

    /// Default parameters with one field replaced. The radii below the replaced one are set
    /// to zero, so the radii stay ordered and the value under test is the only possible
    /// reason for a rejection.
    fn with_one(name: &str, set: Setter, value: f32) -> Params {
        let mut p = Params::default();
        if name == "r_peak" || name == "r_attract" {
            p.r_repel = 0.0;
        }
        if name == "r_attract" {
            p.r_peak = 0.0;
        }
        set(&mut p, value);
        assert!(p.r_repel <= p.r_peak && p.r_peak <= p.r_attract, "{p:?}");
        p
    }

    fn all_at(fill: f32) -> Params {
        Params {
            r_repel: fill,
            r_peak: fill,
            r_attract: fill,
            force_strength: fill,
            friction: fill,
            max_speed: fill,
        }
    }

    #[test]
    fn validate_rejects_a_subnormal_value_in_every_field() {
        let largest_subnormal = f32::from_bits(0x007F_FFFF);
        assert!(largest_subnormal > 0.0 && !largest_subnormal.is_normal());
        for (name, set) in SETTERS {
            for bad in [f32::from_bits(1), 1e-40, largest_subnormal] {
                let p = with_one(name, set, bad);
                assert_eq!(
                    p.validate(),
                    Err(SimError::InvalidParam {
                        field: name,
                        value: bad
                    }),
                    "{name} = {bad:e}"
                );
            }
        }
        assert_eq!(
            all_at(f32::from_bits(1)).validate(),
            Err(SimError::InvalidParam {
                field: "r_repel",
                value: f32::from_bits(1)
            })
        );
    }

    #[test]
    fn validate_accepts_zero_and_the_smallest_normal_in_every_field() {
        for (name, set) in SETTERS {
            for good in [0.0, f32::MIN_POSITIVE] {
                let p = with_one(name, set, good);
                assert_eq!(p.validate(), Ok(()), "{name} = {good:e}");
            }
        }
        assert_eq!(all_at(0.0).validate(), Ok(()));
        assert_eq!(all_at(f32::MIN_POSITIVE).validate(), Ok(()));
    }

    #[test]
    fn rule_set_constructors_reject_subnormal_params() {
        let bad = Params {
            max_speed: f32::from_bits(1),
            ..Params::default()
        };
        let expected = SimError::InvalidParam {
            field: "max_speed",
            value: f32::from_bits(1),
        };
        assert_eq!(RuleSet::new(1, vec![0.0], bad), Err(expected.clone()));
        assert_eq!(RuleSet::random(1, bad, &mut Rng::new(1)), Err(expected));
    }

    #[test]
    fn validate_accepts_zero_everywhere() {
        let p = Params {
            r_repel: 0.0,
            r_peak: 0.0,
            r_attract: 0.0,
            force_strength: 0.0,
            friction: 0.0,
            max_speed: 0.0,
        };
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_nan_infinite_and_negative_in_every_field() {
        for (name, set) in SETTERS {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
                let mut p = Params::default();
                set(&mut p, bad);
                // The payload can be NaN, which is not equal to itself, so compare by bits.
                assert!(
                    matches!(
                        p.validate(),
                        Err(SimError::InvalidParam { field, value })
                            if field == name && value.to_bits() == bad.to_bits()
                    ),
                    "{p:?}: {:?}",
                    p.validate()
                );
            }
        }
    }

    #[test]
    fn validate_rejects_unordered_radii() {
        for (r_repel, r_peak, r_attract) in
            [(60.0, 50.0, 75.0), (25.0, 80.0, 75.0), (75.0, 50.0, 25.0)]
        {
            assert_eq!(
                radii(r_repel, r_peak, r_attract).validate(),
                Err(SimError::UnorderedRadii {
                    r_repel,
                    r_peak,
                    r_attract
                })
            );
        }
    }

    #[test]
    fn new_stores_matrix_row_major() {
        let rules = RuleSet::new(2, vec![0.1, 0.2, 0.3, 0.4], Params::default()).unwrap();
        assert_eq!(rules.colours(), 2);
        assert_eq!(rules.matrix(), &[0.1, 0.2, 0.3, 0.4]);
        assert_eq!(rules.params(), &Params::default());
        assert_eq!(rules.weight(0, 0), 0.1);
        assert_eq!(rules.weight(0, 1), 0.2);
        assert_eq!(rules.weight(1, 0), 0.3);
        assert_eq!(rules.weight(1, 1), 0.4);
    }

    #[test]
    fn new_accepts_the_weight_limits_and_the_colour_limits() {
        assert!(RuleSet::new(1, vec![-1.0], Params::default()).is_ok());
        assert!(RuleSet::new(1, vec![1.0], Params::default()).is_ok());
        let big = RuleSet::new(256, vec![0.0; 256 * 256], Params::default()).unwrap();
        assert_eq!(big.weight(255, 255), 0.0);
    }

    #[test]
    fn new_rejects_bad_colour_counts() {
        assert_eq!(
            RuleSet::new(0, vec![], Params::default()),
            Err(SimError::InvalidColourCount { colours: 0 })
        );
        assert_eq!(
            RuleSet::new(257, vec![0.0; 257 * 257], Params::default()),
            Err(SimError::InvalidColourCount { colours: 257 })
        );
    }

    #[test]
    fn new_rejects_wrong_matrix_length() {
        for len in [0, 3, 5] {
            assert_eq!(
                RuleSet::new(2, vec![0.0; len], Params::default()),
                Err(SimError::InvalidMatrixLength { colours: 2, len })
            );
        }
    }

    #[test]
    fn new_rejects_out_of_range_and_non_finite_weights() {
        for bad in [
            1.5,
            -1.5,
            1.000_000_1,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            // The payload can be NaN, which is not equal to itself, so compare by bits.
            let result = RuleSet::new(2, vec![0.0, bad, 0.0, 0.0], Params::default());
            assert!(
                matches!(
                    result,
                    Err(SimError::InvalidWeight { subject: 0, other: 1, value })
                        if value.to_bits() == bad.to_bits()
                ),
                "weight {bad}: {result:?}"
            );
        }
    }

    #[test]
    fn new_rejects_invalid_params() {
        let bad = Params {
            friction: f32::NAN,
            ..Params::default()
        };
        assert!(matches!(
            RuleSet::new(1, vec![0.0], bad),
            Err(SimError::InvalidParam { field: "friction", value }) if value.is_nan()
        ));
    }

    #[test]
    #[should_panic(expected = "colour out of range")]
    fn weight_panics_on_a_colour_that_does_not_exist() {
        let rules = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
        // Without the check, (0, 2) would silently alias to (1, 0).
        rules.weight(0, 2);
    }

    #[test]
    fn row_holds_the_same_weights_as_weight() {
        let rules = RuleSet::random(5, Params::default(), &mut Rng::new(9)).unwrap();
        for subject in 0..5u8 {
            let row = rules.row(subject);
            assert_eq!(row.len(), 5);
            for other in 0..5u8 {
                assert_eq!(
                    row[other as usize].to_bits(),
                    rules.weight(subject, other).to_bits(),
                    "subject {subject}, other {other}"
                );
            }
        }
        let big = RuleSet::new(256, vec![0.5; 256 * 256], Params::default()).unwrap();
        assert_eq!(big.row(255), &[0.5; 256]);
    }

    #[test]
    #[should_panic]
    fn row_panics_on_a_colour_that_does_not_exist() {
        let rules = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
        rules.row(2);
    }

    #[test]
    fn random_is_reproducible_and_in_range() {
        let a = RuleSet::random(6, Params::default(), &mut Rng::new(77)).unwrap();
        let b = RuleSet::random(6, Params::default(), &mut Rng::new(77)).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.colours(), 6);
        assert_eq!(a.matrix().len(), 36);
        assert!(a.matrix().iter().all(|w| (-1.0..=1.0).contains(w)));
        // Both signs must appear, or the matrix is not really spanning [-1, 1].
        assert!(a.matrix().iter().any(|w| *w < 0.0));
        assert!(a.matrix().iter().any(|w| *w > 0.0));

        let c = RuleSet::random(6, Params::default(), &mut Rng::new(78)).unwrap();
        assert_ne!(a, c);
    }

    #[test]
    fn random_draws_weights_in_row_major_order() {
        let rules = RuleSet::random(3, Params::default(), &mut Rng::new(5)).unwrap();
        let mut rng = Rng::new(5);
        for subject in 0..3u8 {
            for other in 0..3u8 {
                assert_eq!(rules.weight(subject, other), rng.next_f32() * 2.0 - 1.0);
            }
        }
    }

    #[test]
    fn random_rejects_bad_input_without_drawing() {
        let mut rng = Rng::new(1);
        let untouched = rng.clone();
        assert_eq!(
            RuleSet::random(0, Params::default(), &mut rng),
            Err(SimError::InvalidColourCount { colours: 0 })
        );
        assert_eq!(
            RuleSet::random(257, Params::default(), &mut rng),
            Err(SimError::InvalidColourCount { colours: 257 })
        );
        let bad = Params {
            max_speed: -1.0,
            ..Params::default()
        };
        assert_eq!(
            RuleSet::random(6, bad, &mut rng),
            Err(SimError::InvalidParam {
                field: "max_speed",
                value: -1.0
            })
        );
        assert_eq!(rng, untouched);
    }

    // --- which value an error names, and which failure is reported first ---

    #[test]
    fn each_parameter_reports_its_own_name_for_every_kind_of_bad_value() {
        let largest_subnormal = f32::from_bits(0x007F_FFFF);
        let bad_values = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            -f32::MIN_POSITIVE,
            f32::from_bits(1),
            largest_subnormal,
        ];
        for (name, set) in SETTERS {
            for bad in bad_values {
                // Every other field keeps its default, so the radii may also be out of order;
                // the named field must still be the one reported.
                let mut p = Params::default();
                set(&mut p, bad);
                for result in [p.validate(), RuleSet::new(1, vec![0.0], p).map(|_| ())] {
                    assert!(
                        matches!(
                            result,
                            Err(SimError::InvalidParam { field, value })
                                if field == name && value.to_bits() == bad.to_bits()
                        ),
                        "{name} = {bad:e}: {result:?}"
                    );
                    let message = result.unwrap_err().to_string();
                    assert!(message.contains(name), "{message:?}");
                }
            }
        }
    }

    #[test]
    fn the_first_bad_parameter_in_declaration_order_is_reported() {
        for first in 0..SETTERS.len() {
            // Every field from `first` onward is bad; the earlier ones are zero, which is valid.
            let mut p = all_at(0.0);
            for (_, set) in &SETTERS[first..] {
                set(&mut p, -1.0);
            }
            assert_eq!(
                p.validate(),
                Err(SimError::InvalidParam {
                    field: SETTERS[first].0,
                    value: -1.0
                })
            );
        }
    }

    #[test]
    fn a_bad_parameter_is_reported_before_unordered_radii() {
        let p = Params {
            friction: -1.0,
            ..radii(75.0, 50.0, 25.0)
        };
        assert_eq!(
            p.validate(),
            Err(SimError::InvalidParam {
                field: "friction",
                value: -1.0
            })
        );
    }

    #[test]
    fn unordered_radii_report_all_three_values() {
        let error = radii(60.0, 50.0, 75.0).validate().unwrap_err();
        assert_eq!(
            error,
            SimError::UnorderedRadii {
                r_repel: 60.0,
                r_peak: 50.0,
                r_attract: 75.0
            }
        );
        let message = error.to_string();
        for part in ["60.0", "50.0", "75.0"] {
            assert!(message.contains(part), "{message:?}");
        }
    }

    #[test]
    fn a_bad_weight_reports_its_row_and_column() {
        let colours = 5;
        for subject in 0..colours {
            for other in 0..colours {
                let mut matrix = vec![0.25; colours * colours];
                matrix[subject * colours + other] = 1.5;
                let error = RuleSet::new(colours, matrix, Params::default()).unwrap_err();
                assert_eq!(
                    error,
                    SimError::InvalidWeight {
                        subject,
                        other,
                        value: 1.5
                    }
                );
                assert_eq!(
                    error.to_string(),
                    format!(
                        "matrix row {subject}, column {other} is 1.5; weights must be in [-1, 1]"
                    )
                );
            }
        }
    }

    #[test]
    fn the_reported_weight_is_the_one_weight_reads_at_that_row_and_column() {
        // Row 1, column 2 of a 3-colour matrix is index 5, not index 7.
        let mut matrix = vec![0.0; 9];
        matrix[5] = -2.0;
        assert_eq!(
            RuleSet::new(3, matrix, Params::default()),
            Err(SimError::InvalidWeight {
                subject: 1,
                other: 2,
                value: -2.0
            })
        );
    }

    #[test]
    fn with_two_bad_weights_the_row_major_first_is_reported() {
        // (2, 0) is index 6 and (0, 2) is index 2: the later row comes second even though its
        // column is smaller.
        let mut matrix = vec![0.0; 9];
        matrix[6] = 3.0;
        matrix[2] = -4.0;
        assert_eq!(
            RuleSet::new(3, matrix, Params::default()),
            Err(SimError::InvalidWeight {
                subject: 0,
                other: 2,
                value: -4.0
            })
        );

        // Same row: the smaller column wins.
        let mut matrix = vec![0.0; 9];
        matrix[5] = f32::INFINITY;
        matrix[4] = 1.25;
        assert_eq!(
            RuleSet::new(3, matrix, Params::default()),
            Err(SimError::InvalidWeight {
                subject: 1,
                other: 1,
                value: 1.25
            })
        );
    }

    #[test]
    fn new_reports_colour_count_then_length_then_weight_then_params() {
        let bad_params = Params {
            friction: -1.0,
            ..Params::default()
        };
        // Everything is wrong: the colour count is reported.
        assert_eq!(
            RuleSet::new(0, vec![9.0], bad_params),
            Err(SimError::InvalidColourCount { colours: 0 })
        );
        // Length, weight and parameters are wrong: the length is reported.
        assert_eq!(
            RuleSet::new(2, vec![9.0; 3], bad_params),
            Err(SimError::InvalidMatrixLength { colours: 2, len: 3 })
        );
        // Weight and parameters are wrong: the weight is reported.
        assert_eq!(
            RuleSet::new(2, vec![0.0, 0.0, 0.0, 9.0], bad_params),
            Err(SimError::InvalidWeight {
                subject: 1,
                other: 1,
                value: 9.0
            })
        );
        // Only the parameters are wrong.
        assert_eq!(
            RuleSet::new(2, vec![0.0; 4], bad_params),
            Err(SimError::InvalidParam {
                field: "friction",
                value: -1.0
            })
        );
    }

    // --- conversions ---

    fn rule(by: usize, from: usize, to: usize, probability: f32) -> Conversion {
        Conversion {
            by,
            from,
            to,
            probability,
        }
    }

    /// Three colours, each converting the next, contact radius 20.
    fn cycle() -> ConversionSet {
        ConversionSet::new(
            20.0,
            vec![rule(0, 1, 0, 0.25), rule(1, 2, 1, 0.5), rule(2, 0, 2, 1.0)],
        )
        .unwrap()
    }

    /// `colours` colours with distinct weights and the default parameters, no conversions.
    fn plain(colours: usize) -> RuleSet {
        let matrix = (0..colours * colours)
            .map(|i| i as f32 / (colours * colours) as f32 - 0.5)
            .collect();
        RuleSet::new(colours, matrix, Params::default()).unwrap()
    }

    fn bits(values: &[f32]) -> Vec<u32> {
        values.iter().map(|v| v.to_bits()).collect()
    }

    #[test]
    fn conversion_set_keeps_its_radius_and_rules_in_order() {
        let set = cycle();
        assert_eq!(set.radius(), 20.0);
        assert_eq!(
            set.rules(),
            &[rule(0, 1, 0, 0.25), rule(1, 2, 1, 0.5), rule(2, 0, 2, 1.0)]
        );
    }

    #[test]
    fn conversion_set_accepts_the_probability_limits_and_rejects_outside_them() {
        for good in [0.0, -0.0, f32::from_bits(1), 0.5, 1.0] {
            let set = ConversionSet::new(20.0, vec![rule(0, 1, 0, good)]).unwrap();
            assert_eq!(set.rules()[0].probability.to_bits(), good.to_bits());
        }
        let just_above = f32::from_bits(1.0_f32.to_bits() + 1);
        let just_below = -f32::from_bits(1);
        for bad in [
            just_above,
            just_below,
            1.5,
            -0.5,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            let result = ConversionSet::new(20.0, vec![rule(0, 1, 2, 0.5), rule(0, 2, 0, bad)]);
            assert!(
                matches!(
                    result,
                    Err(SimError::InvalidProbability { rule: 1, value })
                        if value.to_bits() == bad.to_bits()
                ),
                "probability {bad:e}: {result:?}"
            );
        }
    }

    #[test]
    fn conversion_set_checks_the_radius_by_the_rule_of_a_parameter() {
        for good in [0.0, f32::MIN_POSITIVE, 20.0, 1e30, f32::MAX] {
            let set = ConversionSet::new(good, vec![rule(0, 1, 0, 0.5)]).unwrap();
            assert_eq!(set.radius(), good);
        }
        let largest_subnormal = f32::from_bits(0x007F_FFFF);
        for bad in [
            -1.0,
            -f32::MIN_POSITIVE,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::from_bits(1),
            largest_subnormal,
        ] {
            let result = ConversionSet::new(bad, vec![rule(0, 1, 0, 0.5)]);
            assert!(
                matches!(
                    result,
                    Err(SimError::InvalidContactRadius { value, r_attract: None })
                        if value.to_bits() == bad.to_bits()
                ),
                "radius {bad:e}: {result:?}"
            );
            // The same value is refused as a parameter, so the two rules agree.
            let as_param = Params {
                r_attract: bad,
                ..Params::default()
            };
            assert!(matches!(
                as_param.validate(),
                Err(SimError::InvalidParam {
                    field: "r_attract",
                    ..
                })
            ));
        }
    }

    #[test]
    fn conversion_set_rejects_an_empty_list() {
        assert_eq!(
            ConversionSet::new(20.0, vec![]),
            Err(SimError::NoConversions)
        );
    }

    #[test]
    fn conversion_set_rejects_a_rule_without_effect() {
        for (by, colour) in [(0, 1), (1, 1), (2, 0)] {
            assert_eq!(
                ConversionSet::new(
                    20.0,
                    vec![rule(0, 1, 0, 0.5), rule(by, colour, colour, 0.5)]
                ),
                Err(SimError::ConversionWithoutEffect { rule: 1 }),
                "by {by}, from and to {colour}"
            );
        }
    }

    #[test]
    fn conversion_set_allows_by_equal_to_from_and_by_equal_to_to() {
        // A colour converting its own kind, and the usual "eaten by" rule.
        let set = ConversionSet::new(20.0, vec![rule(1, 1, 0, 0.5), rule(0, 1, 0, 0.5)]).unwrap();
        let rules = plain(2).with_conversions(Some(set.clone())).unwrap();
        assert_eq!(rules.conversions(), Some(&set));
        assert_eq!(rules.conversion_for(1, 1).unwrap().to, 0);
        assert_eq!(rules.conversion_for(0, 1).unwrap().to, 0);
    }

    #[test]
    fn conversion_set_rejects_a_repeated_by_and_from() {
        // Rule 3 repeats rule 1, whatever its `to` and probability.
        let rules = vec![
            rule(0, 1, 0, 0.5),
            rule(1, 2, 1, 0.5),
            rule(2, 0, 2, 0.5),
            rule(1, 2, 0, 0.25),
        ];
        assert_eq!(
            ConversionSet::new(20.0, rules),
            Err(SimError::DuplicateConversion { rule: 3, first: 1 })
        );
        // An exact copy is a duplicate too.
        assert_eq!(
            ConversionSet::new(20.0, vec![rule(0, 1, 0, 0.5), rule(0, 1, 0, 0.5)]),
            Err(SimError::DuplicateConversion { rule: 1, first: 0 })
        );
        // The same two colours the other way round are a different pair.
        assert!(ConversionSet::new(20.0, vec![rule(0, 1, 0, 0.5), rule(1, 0, 1, 0.5)]).is_ok());
        // With three copies, the second is reported against the first.
        assert_eq!(
            ConversionSet::new(20.0, vec![rule(4, 5, 0, 0.5); 3]),
            Err(SimError::DuplicateConversion { rule: 1, first: 0 })
        );
    }

    #[test]
    fn conversion_set_does_not_check_colours_against_a_count() {
        // 300 is past any colour count; only a rule set can know that.
        assert!(ConversionSet::new(20.0, vec![rule(300, 301, 302, 0.5)]).is_ok());
    }

    #[test]
    fn conversion_set_reports_radius_then_empty_list_then_rules_in_order() {
        // Everything is wrong: the radius is reported.
        assert_eq!(
            ConversionSet::new(-1.0, vec![]),
            Err(SimError::InvalidContactRadius {
                value: -1.0,
                r_attract: None
            })
        );
        assert_eq!(
            ConversionSet::new(-1.0, vec![rule(0, 1, 1, 9.0)]),
            Err(SimError::InvalidContactRadius {
                value: -1.0,
                r_attract: None
            })
        );
        // One rule with all three faults: no effect, then probability, then duplicate.
        let first = rule(0, 1, 0, 0.5);
        assert_eq!(
            ConversionSet::new(20.0, vec![first, rule(0, 1, 1, 9.0)]),
            Err(SimError::ConversionWithoutEffect { rule: 1 })
        );
        assert_eq!(
            ConversionSet::new(20.0, vec![first, rule(0, 1, 2, 9.0)]),
            Err(SimError::InvalidProbability {
                rule: 1,
                value: 9.0
            })
        );
        assert_eq!(
            ConversionSet::new(20.0, vec![first, rule(0, 1, 2, 0.5)]),
            Err(SimError::DuplicateConversion { rule: 1, first: 0 })
        );
        // An earlier rule's later kind of fault comes before a later rule's earlier kind.
        assert_eq!(
            ConversionSet::new(20.0, vec![first, first, rule(2, 3, 3, 0.5)]),
            Err(SimError::DuplicateConversion { rule: 1, first: 0 })
        );
        assert_eq!(
            ConversionSet::new(20.0, vec![rule(0, 1, 0, 2.0), rule(2, 3, 3, 0.5)]),
            Err(SimError::InvalidProbability {
                rule: 0,
                value: 2.0
            })
        );
    }

    #[test]
    fn new_and_random_have_no_conversions() {
        let built = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
        assert_eq!(built.conversions(), None);
        let drawn = RuleSet::random(6, Params::default(), &mut Rng::new(3)).unwrap();
        assert_eq!(drawn.conversions(), None);
        for from in 0..=255u8 {
            assert!(drawn.conversion_row(from).is_none());
            for by in 0..=255u8 {
                assert_eq!(drawn.conversion_for(by, from), None);
            }
        }
    }

    #[test]
    fn with_conversions_stores_them_and_none_clears_them() {
        let base = plain(3);
        let with = base.with_conversions(Some(cycle())).unwrap();
        assert_eq!(with.conversions(), Some(&cycle()));
        assert_eq!(with.colours(), 3);
        assert_eq!(bits(with.matrix()), bits(base.matrix()));
        assert_eq!(with.params(), base.params());
        // The original is untouched.
        assert_eq!(base.conversions(), None);

        let cleared = with.with_conversions(None).unwrap();
        assert_eq!(cleared.conversions(), None);
        assert_eq!(cleared, base);
        assert!(cleared.conversion_row(1).is_none());
        assert_eq!(cleared.conversion_for(0, 1), None);
    }

    #[test]
    fn equality_distinguishes_rule_sets_that_differ_only_in_conversions() {
        let base = plain(3);
        let a = base.with_conversions(Some(cycle())).unwrap();
        assert_ne!(a, base);
        assert_eq!(a, base.with_conversions(Some(cycle())).unwrap());

        let other_radius = ConversionSet::new(21.0, cycle().rules().to_vec()).unwrap();
        assert_ne!(a, base.with_conversions(Some(other_radius)).unwrap());

        let mut changed = cycle().rules().to_vec();
        changed[1].probability = 0.75;
        let other_probability = ConversionSet::new(20.0, changed).unwrap();
        assert_ne!(a, base.with_conversions(Some(other_probability)).unwrap());

        // The same rules in another order are another value: the list is data.
        let mut reordered = cycle().rules().to_vec();
        reordered.swap(0, 2);
        let other_order = ConversionSet::new(20.0, reordered).unwrap();
        assert_ne!(a, base.with_conversions(Some(other_order)).unwrap());
    }

    #[test]
    fn with_matrix_keeps_the_conversions_and_every_other_part() {
        let params = Params {
            friction: 3.5,
            max_speed: 123.0,
            ..Params::default()
        };
        let base = RuleSet::new(3, vec![0.125; 9], params)
            .unwrap()
            .with_conversions(Some(cycle()))
            .unwrap();
        let matrix = vec![-1.0, -0.75, -0.5, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0];
        let changed = base.with_matrix(matrix.clone()).unwrap();
        assert_eq!(bits(changed.matrix()), bits(&matrix));
        assert_eq!(changed.colours(), 3);
        assert_eq!(changed.params(), &params);
        assert_eq!(changed.conversions(), Some(&cycle()));
        assert_eq!(changed.conversions(), base.conversions());
        for from in 0..3u8 {
            for by in 0..3u8 {
                assert_eq!(
                    changed.conversion_for(by, from),
                    base.conversion_for(by, from)
                );
            }
        }
        // Putting the old matrix back gives the original, bit for bit.
        assert_eq!(changed.with_matrix(base.matrix().to_vec()).unwrap(), base);
        // The original is untouched.
        assert_eq!(base.matrix(), &[0.125; 9]);
    }

    #[test]
    fn with_matrix_validates_as_new_does() {
        let base = plain(3).with_conversions(Some(cycle())).unwrap();
        for len in [0, 4, 8, 10, 16] {
            assert_eq!(
                base.with_matrix(vec![0.0; len]),
                Err(SimError::InvalidMatrixLength { colours: 3, len })
            );
        }
        let mut matrix = vec![0.0; 9];
        matrix[5] = 1.5;
        assert_eq!(
            base.with_matrix(matrix),
            Err(SimError::InvalidWeight {
                subject: 1,
                other: 2,
                value: 1.5
            })
        );
    }

    #[test]
    fn with_params_keeps_the_conversions_and_every_other_part() {
        let base = plain(3).with_conversions(Some(cycle())).unwrap();
        let params = Params {
            r_repel: 20.0,
            r_peak: 40.0,
            r_attract: 60.0,
            force_strength: 50.0,
            friction: 1.5,
            max_speed: 300.0,
        };
        let changed = base.with_params(params).unwrap();
        assert_eq!(changed.params(), &params);
        assert_eq!(changed.colours(), 3);
        assert_eq!(bits(changed.matrix()), bits(base.matrix()));
        assert_eq!(changed.conversions(), Some(&cycle()));
        for from in 0..3u8 {
            for by in 0..3u8 {
                assert_eq!(
                    changed.conversion_for(by, from),
                    base.conversion_for(by, from)
                );
            }
        }
        assert_eq!(changed.with_params(Params::default()).unwrap(), base);
        assert_eq!(base.params(), &Params::default());
    }

    #[test]
    fn with_params_validates_as_new_does() {
        let base = plain(3).with_conversions(Some(cycle())).unwrap();
        let bad = Params {
            friction: -1.0,
            ..Params::default()
        };
        assert_eq!(
            base.with_params(bad),
            Err(SimError::InvalidParam {
                field: "friction",
                value: -1.0
            })
        );
        assert_eq!(
            base.with_params(radii(60.0, 50.0, 75.0)),
            Err(SimError::UnorderedRadii {
                r_repel: 60.0,
                r_peak: 50.0,
                r_attract: 75.0
            })
        );
    }

    #[test]
    fn the_contact_radius_may_equal_r_attract_but_not_exceed_it() {
        let set = |radius: f32| ConversionSet::new(radius, vec![rule(0, 1, 0, 0.5)]).unwrap();
        let base = plain(2);
        for good in [0.0, 20.0, 74.999, 75.0] {
            let rules = base.with_conversions(Some(set(good))).unwrap();
            assert_eq!(rules.conversions().unwrap().radius(), good);
        }
        let just_above = f32::from_bits(75.0_f32.to_bits() + 1);
        for bad in [just_above, 80.0, f32::MAX] {
            assert_eq!(
                base.with_conversions(Some(set(bad))),
                Err(SimError::InvalidContactRadius {
                    value: bad,
                    r_attract: Some(75.0)
                }),
                "radius {bad:?}"
            );
        }
        // With every radius zero, only a zero contact radius fits.
        let flat = base.with_params(radii(0.0, 0.0, 0.0)).unwrap();
        assert!(flat.with_conversions(Some(set(0.0))).is_ok());
        assert_eq!(
            flat.with_conversions(Some(set(f32::MIN_POSITIVE))),
            Err(SimError::InvalidContactRadius {
                value: f32::MIN_POSITIVE,
                r_attract: Some(0.0)
            })
        );
    }

    #[test]
    fn with_params_cannot_lower_r_attract_below_the_contact_radius() {
        let base = plain(3).with_conversions(Some(cycle())).unwrap();
        // Down to the contact radius is fine.
        let at = base.with_params(radii(5.0, 10.0, 20.0)).unwrap();
        assert_eq!(at.conversions(), Some(&cycle()));
        // Below it is refused, and the original still holds its conversions.
        let below = f32::from_bits(20.0_f32.to_bits() - 1);
        for r_attract in [below, 19.0, 0.0] {
            assert_eq!(
                base.with_params(radii(0.0, 0.0, r_attract)),
                Err(SimError::InvalidContactRadius {
                    value: 20.0,
                    r_attract: Some(r_attract)
                }),
                "r_attract {r_attract:?}"
            );
        }
        assert_eq!(base.conversions(), Some(&cycle()));
        // Without conversions the same parameters are accepted.
        assert!(plain(3).with_params(radii(0.0, 0.0, 19.0)).is_ok());
        // And so they are once the conversions are cleared.
        let cleared = base.with_conversions(None).unwrap();
        assert!(cleared.with_params(radii(0.0, 0.0, 19.0)).is_ok());
    }

    #[test]
    fn a_conversion_colour_must_be_below_the_colour_count() {
        let base = plain(3);
        // 2 is the last colour of three; 3 is the count itself.
        let good = ConversionSet::new(20.0, vec![rule(2, 2, 1, 0.5), rule(0, 1, 2, 0.5)]).unwrap();
        assert!(base.with_conversions(Some(good)).is_ok());
        let cases = [
            ("by", rule(3, 1, 0, 0.5), 3),
            ("from", rule(0, 3, 1, 0.5), 3),
            ("to", rule(0, 1, 3, 0.5), 3),
            ("by", rule(300, 1, 0, 0.5), 300),
            ("from", rule(0, usize::MAX, 1, 0.5), usize::MAX),
        ];
        for (field, bad, value) in cases {
            let set = ConversionSet::new(20.0, vec![rule(2, 2, 0, 0.5), bad]).unwrap();
            assert_eq!(
                base.with_conversions(Some(set)),
                Err(SimError::ConversionColourOutOfRange {
                    rule: 1,
                    field,
                    value,
                    colours: 3
                }),
                "{bad:?}"
            );
        }
        // At the largest colour count, 255 is a colour and 256 is not.
        let big = RuleSet::new(256, vec![0.0; 256 * 256], Params::default()).unwrap();
        let last = ConversionSet::new(20.0, vec![rule(255, 254, 255, 1.0)]).unwrap();
        let big_with = big.with_conversions(Some(last)).unwrap();
        assert_eq!(
            big_with.conversion_for(255, 254),
            Some(ConversionOutcome {
                to: 255,
                probability: 1.0
            })
        );
        let past = ConversionSet::new(20.0, vec![rule(0, 1, 256, 1.0)]).unwrap();
        assert_eq!(
            big.with_conversions(Some(past)),
            Err(SimError::ConversionColourOutOfRange {
                rule: 0,
                field: "to",
                value: 256,
                colours: 256
            })
        );
    }

    #[test]
    fn cross_checks_report_colours_in_rule_order_then_the_radius() {
        let base = plain(3);
        // One rule with all three colours bad: by, then from, then to.
        let all_bad = ConversionSet::new(99.0, vec![rule(7, 8, 9, 0.5)]).unwrap();
        assert_eq!(
            base.with_conversions(Some(all_bad)),
            Err(SimError::ConversionColourOutOfRange {
                rule: 0,
                field: "by",
                value: 7,
                colours: 3
            })
        );
        let from_and_to = ConversionSet::new(99.0, vec![rule(0, 8, 9, 0.5)]).unwrap();
        assert_eq!(
            base.with_conversions(Some(from_and_to)),
            Err(SimError::ConversionColourOutOfRange {
                rule: 0,
                field: "from",
                value: 8,
                colours: 3
            })
        );
        // Rule 0's `to` comes before rule 1's `by`.
        let two = ConversionSet::new(99.0, vec![rule(0, 1, 9, 0.5), rule(7, 2, 0, 0.5)]).unwrap();
        assert_eq!(
            base.with_conversions(Some(two)),
            Err(SimError::ConversionColourOutOfRange {
                rule: 0,
                field: "to",
                value: 9,
                colours: 3
            })
        );
        // A bad colour in the last rule still comes before the radius.
        let late = ConversionSet::new(99.0, vec![rule(0, 1, 2, 0.5), rule(1, 2, 5, 0.5)]).unwrap();
        assert_eq!(
            base.with_conversions(Some(late)),
            Err(SimError::ConversionColourOutOfRange {
                rule: 1,
                field: "to",
                value: 5,
                colours: 3
            })
        );
        // Only the radius is wrong.
        let wide = ConversionSet::new(99.0, cycle().rules().to_vec()).unwrap();
        assert_eq!(
            base.with_conversions(Some(wide)),
            Err(SimError::InvalidContactRadius {
                value: 99.0,
                r_attract: Some(75.0)
            })
        );
    }

    #[test]
    fn the_checks_of_new_come_before_the_cross_checks() {
        let base = plain(3).with_conversions(Some(cycle())).unwrap();
        // Bad parameters that would also put r_attract below the contact radius.
        let bad = Params {
            friction: -1.0,
            ..radii(0.0, 0.0, 1.0)
        };
        assert_eq!(
            base.with_params(bad),
            Err(SimError::InvalidParam {
                field: "friction",
                value: -1.0
            })
        );
        assert_eq!(
            base.with_params(radii(5.0, 2.0, 1.0)),
            Err(SimError::UnorderedRadii {
                r_repel: 5.0,
                r_peak: 2.0,
                r_attract: 1.0
            })
        );
    }

    #[test]
    fn no_sequence_of_with_calls_escapes_the_cross_checks() {
        // Conversions first, then parameters; and parameters first, then conversions.
        let wide = ConversionSet::new(60.0, cycle().rules().to_vec()).unwrap();
        let narrow = radii(10.0, 20.0, 50.0);
        let a = plain(3).with_conversions(Some(wide.clone())).unwrap();
        assert!(a.with_params(narrow).is_err());
        let b = plain(3).with_params(narrow).unwrap();
        assert!(b.with_conversions(Some(wide.clone())).is_err());
        // Through a matrix change in between as well.
        let c = a.with_matrix(vec![0.0; 9]).unwrap();
        assert_eq!(c.conversions(), Some(&wide));
        assert!(c.with_params(narrow).is_err());
        // The same rules cannot enter a rule set with fewer colours.
        assert!(plain(2).with_conversions(Some(cycle())).is_err());
    }

    #[test]
    fn the_lookup_table_holds_each_rule_at_its_pair_and_nothing_elsewhere() {
        // Four colours; colour 3 is a bystander. The rules are not in table order.
        let listed = vec![
            rule(2, 0, 1, 0.75),
            rule(0, 1, 0, 0.25),
            rule(1, 1, 2, 0.0),
            rule(1, 2, 0, 1.0),
        ];
        let set = ConversionSet::new(30.0, listed.clone()).unwrap();
        let rules = plain(4).with_conversions(Some(set)).unwrap();
        for from in 0..4usize {
            for by in 0..4usize {
                let expected = listed
                    .iter()
                    .find(|r| r.by == by && r.from == from)
                    .map(|r| ConversionOutcome {
                        to: r.to as u8,
                        probability: r.probability,
                    });
                assert_eq!(
                    rules.conversion_for(by as u8, from as u8),
                    expected,
                    "by {by}, from {from}"
                );
            }
        }
        // (by 2, from 0) is not (by 0, from 2): the table is indexed from-major.
        assert_eq!(rules.conversion_for(2, 0).unwrap().to, 1);
        assert_eq!(rules.conversion_for(0, 2), None);
        let table = &rules.conversions.as_deref().unwrap().table;
        assert_eq!(table.cells.len(), 16);
        assert_eq!(table.cells[2], rules.conversion_for(2, 0));
        assert_eq!(table.cells[4], rules.conversion_for(0, 1));
        assert_eq!(table.cells.iter().flatten().count(), 4);
        assert_eq!(table.convertible, [true, true, true, false]);

        // Colours that do not exist have no rule, and do not alias into another row.
        for by in 4..=255u8 {
            for from in 0..=255u8 {
                assert_eq!(rules.conversion_for(by, from), None);
                assert_eq!(rules.conversion_for(from, by), None);
            }
        }
    }

    #[test]
    fn conversion_row_is_the_table_row_for_a_convertible_colour_only() {
        let listed = vec![
            rule(2, 0, 1, 0.75),
            rule(0, 1, 0, 0.25),
            rule(1, 1, 2, 0.0),
            rule(1, 2, 0, 1.0),
        ];
        let set = ConversionSet::new(30.0, listed).unwrap();
        let rules = plain(4).with_conversions(Some(set)).unwrap();
        for from in 0..3u8 {
            let row = rules.conversion_row(from).unwrap();
            assert_eq!(row.len(), 4);
            for by in 0..4u8 {
                assert_eq!(row[by as usize], rules.conversion_for(by, from));
            }
            assert!(row.iter().any(Option::is_some));
        }
        // Nothing converts colour 3, and colours past the count do not exist.
        for from in 3..=255u8 {
            assert!(rules.conversion_row(from).is_none(), "from {from}");
        }
        // A rule with probability 0 is still a rule: its row exists.
        assert_eq!(
            rules.conversion_row(1).unwrap()[1],
            Some(ConversionOutcome {
                to: 2,
                probability: 0.0
            })
        );
    }

    #[test]
    fn the_lookup_table_follows_a_change_of_conversions() {
        let base = plain(3).with_conversions(Some(cycle())).unwrap();
        assert_eq!(base.conversion_for(0, 1).unwrap().probability, 0.25);
        let other = ConversionSet::new(20.0, vec![rule(2, 1, 0, 0.5)]).unwrap();
        let changed = base.with_conversions(Some(other)).unwrap();
        assert_eq!(changed.conversion_for(0, 1), None);
        assert_eq!(
            changed.conversion_for(2, 1),
            Some(ConversionOutcome {
                to: 0,
                probability: 0.5
            })
        );
        assert!(changed.conversion_row(0).is_none());
        assert!(changed.conversion_row(2).is_none());
    }

    #[test]
    fn participating_colours_are_those_named_as_from_or_to() {
        // No conversions: every colour.
        assert_eq!(plain(4).participating_colours(), vec![0, 1, 2, 3]);
        assert_eq!(plain(1).participating_colours(), vec![0]);

        // A full cycle names every colour.
        let cyclic = plain(3).with_conversions(Some(cycle())).unwrap();
        assert_eq!(cyclic.participating_colours(), vec![0, 1, 2]);

        // Colour 5 only converts (by), so its own count never changes; 0 and 2 are untouched.
        let set = ConversionSet::new(20.0, vec![rule(5, 4, 1, 0.5), rule(5, 3, 4, 0.5)]).unwrap();
        let some = plain(6).with_conversions(Some(set)).unwrap();
        assert_eq!(some.participating_colours(), vec![1, 3, 4]);

        // Ascending and without repeats, whatever the rule order.
        let set = ConversionSet::new(
            20.0,
            vec![rule(0, 5, 3, 0.5), rule(1, 3, 5, 0.5), rule(2, 5, 3, 0.5)],
        )
        .unwrap();
        let repeated = plain(6).with_conversions(Some(set)).unwrap();
        assert_eq!(repeated.participating_colours(), vec![3, 5]);

        // Clearing the conversions brings every colour back.
        let cleared = repeated.with_conversions(None).unwrap();
        assert_eq!(cleared.participating_colours(), vec![0, 1, 2, 3, 4, 5]);
    }
}
