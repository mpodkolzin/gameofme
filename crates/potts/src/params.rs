//! The model's parameters and setup, their limits, and the error that names a bad value.
//!
//! The limits are wide enough for any sensible cell. Together they keep every energy below
//! `2^62`, so the integer arithmetic of the model cannot overflow. With at most `2^22` sites
//! and `2^13` cells (see `model::PITCH`), a strength of at most 1,000, and `x` summed over
//! the cells: the areas add up to at most `2^22` and the perimeters to at most `2^25`, so
//!
//! - area: `1000 * (2^44 + 2^13 * 2^32) < 2^56`
//! - perimeter: `1000 * (2^50 + 2^13 * 2^36) < 2^61`
//! - adhesion: `2^24 pairs * 2^20 = 2^44`

use std::fmt;

/// The shortest side of the grid. `Potts::new` also checks the target areas against the grid,
/// so that a cell stays far narrower than it.
pub(crate) const MIN_SIDE: u32 = 128;
/// The longest side of the grid.
pub(crate) const MAX_SIDE: u32 = 2048;
const MAX_KINDS: usize = 255;
const MAX_TARGET_AREA: i64 = 1 << 16;
const MAX_TARGET_PERIMETER: i64 = 1 << 18;
const MAX_STRENGTH: i64 = 1_000;
const MAX_ADHESION: i64 = 1 << 20;
const MAX_ACT_STRENGTH: f64 = 1e6;
const MAX_ACT_MAX: u32 = 10_000;

/// The parameters of one model: a temperature, the kinds of cell, and the adhesion between
/// them. `Default` gives the published amoeboid values with one kind.
#[derive(Debug, Clone, PartialEq)]
pub struct PottsParams {
    /// How readily a copy that costs energy is accepted: with probability
    /// `exp(-change / temperature)`. A normal number above zero.
    pub temperature: f64,
    /// The kinds of cell, 1 to 255 of them.
    pub kinds: Vec<Kind>,
    /// The energy of one pair of neighbouring sites in different cells, as a symmetric matrix
    /// of `(kinds + 1)^2` values. Index 0 is the medium and index `k + 1` is `kinds[k]`. The
    /// first value (medium against medium) has no effect. Each at most `2^20` in size.
    pub adhesion: Vec<i64>,
}

/// One kind of cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Kind {
    /// The area a cell is pulled towards, in sites. 1 to 65,536, and at most a sixteenth of
    /// the square of the grid's shorter side, which [`Potts::new`](crate::Potts::new) checks.
    pub target_area: i64,
    /// The energy per squared site of area away from the target. 0 to 1,000.
    pub area_strength: i64,
    /// The perimeter a cell is pulled towards: the number of pairs of a site of the cell and
    /// one of its 8 neighbours outside the cell. 0 to 262,144.
    pub target_perimeter: i64,
    /// The energy per squared unit of perimeter away from the target. 0 to 1,000.
    pub perimeter_strength: i64,
    /// How strongly copies out of active regions are favoured. 0 turns Act off; at most 1e6.
    pub act_strength: f64,
    /// The activity of a site just taken, which is also the number of steps it lasts. 1 to
    /// 10,000.
    pub act_max: u32,
}

/// The start of a run: the grid, one entry per cell, and the seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// The grid's width in sites, 128 to 2,048.
    pub width: u32,
    /// The grid's height in sites, 128 to 2,048.
    pub height: u32,
    /// The kind of each cell, as an index into [`PottsParams::kinds`] (so 0 is the first
    /// kind, not the medium). Entry `i` becomes the cell with id `i + 1`.
    pub cells: Vec<u16>,
    /// The seed of every random draw of the run.
    pub seed: u64,
}

impl Default for Kind {
    /// The published values for an amoeboid cell.
    fn default() -> Kind {
        Kind {
            target_area: 500,
            area_strength: 50,
            target_perimeter: 340,
            perimeter_strength: 2,
            act_strength: 200.0,
            act_max: 20,
        }
    }
}

impl Default for PottsParams {
    fn default() -> PottsParams {
        PottsParams {
            temperature: 20.0,
            kinds: vec![Kind::default()],
            adhesion: vec![0, 20, 20, 100],
        }
    }
}

impl PottsParams {
    /// Checks every value against its limits. Whether the target areas fit a grid is left to
    /// [`Potts::new`](crate::Potts::new), which knows the grid.
    ///
    /// Reports the first bad one in this order: `temperature`, the number of kinds, each kind
    /// field by field, the length of `adhesion`, then its values row by row.
    pub fn validate(&self) -> Result<(), PottsError> {
        if !(self.temperature.is_normal() && self.temperature > 0.0) {
            return Err(PottsError::InvalidTemperature {
                value: self.temperature,
            });
        }
        if !(1..=MAX_KINDS).contains(&self.kinds.len()) {
            return Err(PottsError::InvalidKindCount {
                count: self.kinds.len(),
            });
        }
        for (index, kind) in self.kinds.iter().enumerate() {
            kind.validate(index)?;
        }
        let size = self.kinds.len() + 1;
        if self.adhesion.len() != size * size {
            return Err(PottsError::InvalidAdhesionLength {
                kinds: self.kinds.len(),
                len: self.adhesion.len(),
            });
        }
        for row in 0..size {
            for column in 0..size {
                let value = self.adhesion[row * size + column];
                if !(-MAX_ADHESION..=MAX_ADHESION).contains(&value) {
                    return Err(PottsError::InvalidAdhesion { row, column, value });
                }
                if value != self.adhesion[column * size + row] {
                    return Err(PottsError::AsymmetricAdhesion { row, column });
                }
            }
        }
        Ok(())
    }
}

impl Kind {
    fn validate(&self, kind: usize) -> Result<(), PottsError> {
        let whole = [
            ("target_area", self.target_area, 1, MAX_TARGET_AREA),
            ("area_strength", self.area_strength, 0, MAX_STRENGTH),
            (
                "target_perimeter",
                self.target_perimeter,
                0,
                MAX_TARGET_PERIMETER,
            ),
            (
                "perimeter_strength",
                self.perimeter_strength,
                0,
                MAX_STRENGTH,
            ),
        ];
        for (field, value, min, max) in whole {
            if !(min..=max).contains(&value) {
                return Err(PottsError::InvalidKind { kind, field, value });
            }
        }
        if !(0.0..=MAX_ACT_STRENGTH).contains(&self.act_strength) {
            return Err(PottsError::InvalidActStrength {
                kind,
                value: self.act_strength,
            });
        }
        if !(1..=MAX_ACT_MAX).contains(&self.act_max) {
            return Err(PottsError::InvalidKind {
                kind,
                field: "act_max",
                value: i64::from(self.act_max),
            });
        }
        Ok(())
    }
}

/// Why a model could not be built. Stepping itself never fails.
///
/// A payload can be NaN, which is not equal to itself, so match on the variant instead of
/// using `==`.
#[derive(Debug, Clone, PartialEq)]
pub enum PottsError {
    /// The temperature is not a normal number above zero.
    InvalidTemperature {
        /// The rejected value.
        value: f64,
    },
    /// The number of kinds is outside `1..=255`.
    InvalidKindCount {
        /// The rejected count.
        count: usize,
    },
    /// A whole-number field of a kind is outside its limits.
    InvalidKind {
        /// The index of the kind.
        kind: usize,
        /// The name of the [`Kind`] field.
        field: &'static str,
        /// The rejected value.
        value: i64,
    },
    /// The `act_strength` of a kind is negative, above 1e6 or not finite.
    InvalidActStrength {
        /// The index of the kind.
        kind: usize,
        /// The rejected value.
        value: f64,
    },
    /// `adhesion` does not hold `(kinds + 1)^2` values.
    InvalidAdhesionLength {
        /// The number of kinds.
        kinds: usize,
        /// The number of values `adhesion` holds.
        len: usize,
    },
    /// An adhesion value is more than `2^20` away from zero. Index 0 is the medium.
    InvalidAdhesion {
        /// The row of the value.
        row: usize,
        /// The column of the value.
        column: usize,
        /// The rejected value.
        value: i64,
    },
    /// The adhesion of `(row, column)` differs from that of `(column, row)`.
    AsymmetricAdhesion {
        /// The row of the value.
        row: usize,
        /// The column of the value.
        column: usize,
    },
    /// A side of the grid is outside `128..=2048`. `field` is `"width"` or `"height"`.
    InvalidSide {
        /// Which side was rejected.
        field: &'static str,
        /// The rejected value.
        value: u32,
    },
    /// The target area of a kind is too large for the grid: a cell could reach round it and
    /// touch itself.
    TargetAreaTooLarge {
        /// The index of the kind.
        kind: usize,
        /// The rejected value.
        value: i64,
        /// The largest target area that this grid takes.
        max: i64,
    },
    /// The setup has no cells.
    NoCells,
    /// A cell names a kind that does not exist.
    CellKindOutOfRange {
        /// The index in [`Setup::cells`].
        cell: usize,
        /// The kind it names.
        kind: u16,
        /// The number of kinds there are.
        kinds: usize,
    },
    /// So many cells that two of them could touch at the start.
    TooManyCells {
        /// The number of cells asked for.
        cells: usize,
        /// The most that the grid has room for.
        capacity: usize,
    },
}

impl fmt::Display for PottsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PottsError::InvalidTemperature { value } => {
                write!(
                    f,
                    "temperature must be a normal number above 0, got {value}"
                )
            }
            PottsError::InvalidKindCount { count } => {
                write!(f, "kinds must hold 1 to {MAX_KINDS} entries, got {count}")
            }
            PottsError::InvalidKind { kind, field, value } => {
                write!(f, "kinds[{kind}].{field} is out of range: {value}")
            }
            PottsError::InvalidActStrength { kind, value } => write!(
                f,
                "kinds[{kind}].act_strength must be from 0 to {MAX_ACT_STRENGTH}, got {value}"
            ),
            PottsError::InvalidAdhesionLength { kinds, len } => write!(
                f,
                "adhesion must hold (kinds + 1)^2 values; there are {kinds} kinds and {len} values"
            ),
            PottsError::InvalidAdhesion { row, column, value } => write!(
                f,
                "adhesion[{row}][{column}] must be at most {MAX_ADHESION} in size, got {value}"
            ),
            PottsError::AsymmetricAdhesion { row, column } => write!(
                f,
                "adhesion must be symmetric, but [{row}][{column}] and [{column}][{row}] differ"
            ),
            PottsError::InvalidSide { field, value } => write!(
                f,
                "{field} must be from {MIN_SIDE} to {MAX_SIDE} sites, got {value}"
            ),
            PottsError::TargetAreaTooLarge { kind, value, max } => write!(
                f,
                "kinds[{kind}].target_area is {value}, but this grid has room for at most {max}"
            ),
            PottsError::NoCells => write!(f, "cells must hold at least one cell"),
            PottsError::CellKindOutOfRange { cell, kind, kinds } => write!(
                f,
                "cells[{cell}] is of kind {kind}, but there are {kinds} kinds, counted from 0"
            ),
            PottsError::TooManyCells { cells, capacity } => write!(
                f,
                "cells holds {cells} cells, but this grid has room for {capacity}"
            ),
        }
    }
}

impl std::error::Error for PottsError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(edit: impl FnOnce(&mut PottsParams)) -> String {
        let mut params = PottsParams::default();
        edit(&mut params);
        params.validate().unwrap_err().to_string()
    }

    #[test]
    fn the_defaults_are_the_published_values() {
        let params = PottsParams::default();
        assert_eq!(params.validate(), Ok(()));
        assert_eq!(params.temperature, 20.0);
        assert_eq!(params.adhesion, [0, 20, 20, 100]);
        let kind = &params.kinds[0];
        assert_eq!((kind.target_area, kind.area_strength), (500, 50));
        assert_eq!((kind.target_perimeter, kind.perimeter_strength), (340, 2));
        assert_eq!((kind.act_strength, kind.act_max), (200.0, 20));
    }

    #[test]
    fn a_bad_temperature_is_named() {
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e-310] {
            assert!(message(|p| p.temperature = value).starts_with("temperature"));
        }
    }

    #[test]
    fn a_bad_kind_field_is_named() {
        type Edit = fn(&mut Kind, i64);
        let fields: [(&str, Edit, i64, i64); 4] = [
            ("target_area", |k, v| k.target_area = v, 1, 65_536),
            ("area_strength", |k, v| k.area_strength = v, 0, 1_000),
            (
                "target_perimeter",
                |k, v| k.target_perimeter = v,
                0,
                262_144,
            ),
            (
                "perimeter_strength",
                |k, v| k.perimeter_strength = v,
                0,
                1_000,
            ),
        ];
        for (name, edit, min, max) in fields {
            for value in [i64::MIN, min - 1, max + 1, i64::MAX] {
                let text = message(|p| edit(&mut p.kinds[0], value));
                assert_eq!(text, format!("kinds[0].{name} is out of range: {value}"));
            }
            for value in [min, max] {
                let mut params = PottsParams::default();
                edit(&mut params.kinds[0], value);
                assert_eq!(params.validate(), Ok(()), "{name} = {value}");
            }
        }
        for value in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.1e6] {
            let text = message(|p| p.kinds[0].act_strength = value);
            assert!(text.starts_with("kinds[0].act_strength"), "{text}");
        }
        for value in [0, 10_001, u32::MAX] {
            let text = message(|p| p.kinds[0].act_max = value);
            assert!(text.starts_with("kinds[0].act_max"), "{text}");
        }
    }

    #[test]
    fn a_bad_kind_list_or_adhesion_is_named() {
        assert!(message(|p| p.kinds.clear()).starts_with("kinds must"));
        assert!(message(|p| p.kinds = vec![Kind::default(); 256]).starts_with("kinds must"));
        // The second kind is the bad one.
        let text = message(|p| {
            p.kinds.push(Kind {
                target_area: 0,
                ..Kind::default()
            });
        });
        assert!(text.starts_with("kinds[1].target_area"), "{text}");
        assert!(message(|p| p.adhesion.clear()).starts_with("adhesion must hold"));
        assert!(message(|p| p.kinds.push(Kind::default())).starts_with("adhesion must hold"));
        for value in [i64::MIN, i64::MAX, MAX_ADHESION + 1] {
            let text = message(|p| p.adhesion[3] = value);
            assert!(text.starts_with("adhesion[1][1]"), "{text}");
        }
        assert!(message(|p| p.adhesion[1] = 21).starts_with("adhesion must be symmetric"));
    }
}
