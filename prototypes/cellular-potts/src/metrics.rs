//! What a run looks like in numbers, and the pass criteria of section 4 of the design.
//!
//! A [`Tracker`] samples a running model every [`SAMPLE_EVERY`] steps. Its figures are held
//! against one of two sets of [`Gates`]: one for crawling cells, one for the control without
//! Act. The thresholds were fixed before any tuning and must not be moved to fit a result.

use std::ops::RangeInclusive;

use crate::{Lattice, MEDIUM, Potts, PottsError, PottsParams, Setup};

/// Steps discarded before the first sample.
pub const BURN_IN: u64 = 1_000;
/// Steps from one sample to the next.
pub const SAMPLE_EVERY: u64 = 10;
/// Steps measured for a cell alone.
pub const LONE_STEPS: u64 = 10_000;
/// Steps measured for several cells.
pub const CROWD_STEPS: u64 = 3_000;
/// Seeds kept for one final run. Not for tuning, tests or trials.
pub const HELD_OUT_SEEDS: RangeInclusive<u64> = 101..=116;

/// The most that any cell's area may be away from its target in any sample, in percent.
pub const MAX_AREA_ERROR_PERCENT: f64 = 10.0;
/// The most copies refused by the tearing rule, in percent of the accepted ones. Act only.
pub const MAX_REFUSED_PERCENT: f64 = 2.0;
/// The least `d500`, in sites. Act only.
pub const MIN_CRAWL: f64 = 20.0;
/// The most `d500`, in sites, for the control.
pub const CONTROL_MAX_CRAWL: f64 = 4.0;
/// The least `d100 / d10`. Act only.
pub const MIN_PERSISTENCE: f64 = 6.0;
/// The most `d100 / d10` for the control.
pub const CONTROL_MAX_PERSISTENCE: f64 = 4.0;
/// The least mean elongation. Act only.
pub const MIN_ELONGATION: f64 = 1.5;
/// The least standard deviation of elongation in each half of the run. Act only.
pub const MIN_ELONGATION_CHANGE: f64 = 0.35;
/// The most standard deviation of elongation in each half of the run, for the control.
pub const CONTROL_MAX_ELONGATION_CHANGE: f64 = 0.3;

/// Which pass criteria a run is held against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gates {
    /// For cells with Act: they must crawl.
    Act,
    /// For cells with an Act strength of 0: they must stay put.
    Control,
}

impl Gates {
    /// The gates that belong to an Act strength: 0 is the control.
    pub fn for_act_strength(act_strength: f64) -> Gates {
        if act_strength == 0.0 {
            Gates::Control
        } else {
            Gates::Act
        }
    }
}

/// What a figure must satisfy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Limit {
    /// At least this value.
    AtLeast(f64),
    /// At most this value.
    AtMost(f64),
    /// Nothing: the figure is reported only.
    Reported,
}

/// One figure and what is asked of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    /// What was measured, with its unit.
    pub name: &'static str,
    /// The measured value. NaN when the run was too short to give one.
    pub value: f64,
    /// What it must satisfy.
    pub limit: Limit,
}

impl Check {
    /// Whether the value is within the limit, or `None` for a figure that is only reported.
    /// NaN is within no limit.
    pub fn passes(&self) -> Option<bool> {
        match self.limit {
            Limit::AtLeast(least) => Some(self.value >= least),
            Limit::AtMost(most) => Some(self.value <= most),
            Limit::Reported => None,
        }
    }
}

/// The crawl and shape of one cell over a run, or the mean of these over cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellFigures {
    /// `d500`: the root-mean-square displacement of the centroid over 500 steps, in sites.
    pub crawl: f64,
    /// `d100 / d10`: 10 for a straight line, 3.16 for a random walk.
    pub persistence: f64,
    /// The mean elongation: 1 for a disc, 2 for a rectangle twice as long as it is wide.
    pub elongation: f64,
    /// The standard deviation of the elongation over time, in each half of the run.
    pub elongation_change: [f64; 2],
}

/// Everything measured in one run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunFigures {
    /// The number of samples taken.
    pub samples: usize,
    /// Samples in which some cell was not exactly one piece.
    pub broken_samples: usize,
    /// Cells that had no site in some sample.
    pub lost_cells: usize,
    /// The largest distance of any cell's area from its target in any sample, in percent.
    pub area_error_percent: f64,
    /// Copies refused by the tearing rule, in percent of the accepted ones, since the first sample.
    pub refused_percent: f64,
    /// Each cell's own figures. Entry `i` belongs to the id `i + 1`.
    pub cells: Vec<CellFigures>,
    /// The mean of each figure over the cells.
    pub mean: CellFigures,
}

impl RunFigures {
    /// Every figure of section 4 with its limit, always in the same order.
    pub fn checks(&self, gates: Gates) -> [Check; 9] {
        use Limit::{AtLeast, AtMost, Reported};
        let act = gates == Gates::Act;
        let pick = |with_act, control| if act { with_act } else { control };
        let change = pick(
            AtLeast(MIN_ELONGATION_CHANGE),
            AtMost(CONTROL_MAX_ELONGATION_CHANGE),
        );
        let rows = [
            (
                "samples with a broken cell",
                self.broken_samples as f64,
                AtMost(0.0),
            ),
            ("cells lost", self.lost_cells as f64, AtMost(0.0)),
            (
                "worst area error, %",
                self.area_error_percent,
                AtMost(MAX_AREA_ERROR_PERCENT),
            ),
            (
                "refused / accepted, %",
                self.refused_percent,
                pick(AtMost(MAX_REFUSED_PERCENT), Reported),
            ),
            (
                "crawl d500, sites",
                self.mean.crawl,
                pick(AtLeast(MIN_CRAWL), AtMost(CONTROL_MAX_CRAWL)),
            ),
            (
                "persistence d100/d10",
                self.mean.persistence,
                pick(AtLeast(MIN_PERSISTENCE), AtMost(CONTROL_MAX_PERSISTENCE)),
            ),
            (
                "mean elongation",
                self.mean.elongation,
                pick(AtLeast(MIN_ELONGATION), Reported),
            ),
            (
                "elongation sd, 1st half",
                self.mean.elongation_change[0],
                change,
            ),
            (
                "elongation sd, 2nd half",
                self.mean.elongation_change[1],
                change,
            ),
        ];
        rows.map(|(name, value, limit)| Check { name, value, limit })
    }
}

/// Follows every cell of a run: its centroid across the edges, its shape, and its wholeness.
#[derive(Debug, Clone)]
pub struct Tracker {
    tracks: Vec<Track>,
    broken_samples: usize,
    area_error_percent: f64,
    /// The model's `(accepted, refused)` at the first and at the latest sample.
    first_copies: (u64, u64),
    copies: (u64, u64),
}

#[derive(Debug, Clone)]
struct Track {
    target_area: i64,
    /// The centroid at every sample. It is not wrapped: it goes on counting past an edge.
    path: Vec<[f64; 2]>,
    elongation: Vec<f64>,
    lost: bool,
}

/// Sums over the sites of one cell, as offsets from a reference point.
#[derive(Clone, Default)]
struct Sums {
    reference: Option<[f64; 2]>,
    count: i64,
    x: f64,
    y: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}

impl Tracker {
    /// Starts following the cells of `potts`, with its present state as the first sample.
    ///
    /// Each cell must be narrower than half the grid, or its first centroid is wrong.
    pub fn new(potts: &Potts) -> Tracker {
        let kinds = &potts.params().kinds;
        let targets = (1..=potts.cell_count())
            .filter_map(|id| potts.kind(id as u16))
            .map(|kind| kinds[kind].target_area);
        let mut tracker = Tracker::empty(targets);
        tracker.sample(potts);
        tracker.first_copies = tracker.copies;
        tracker
    }

    fn empty(targets: impl IntoIterator<Item = i64>) -> Tracker {
        let track = |target_area| Track {
            target_area,
            path: Vec::new(),
            elongation: Vec::new(),
            lost: false,
        };
        Tracker {
            tracks: targets.into_iter().map(track).collect(),
            broken_samples: 0,
            area_error_percent: 0.0,
            first_copies: (0, 0),
            copies: (0, 0),
        }
    }

    /// Adds a sample. Call it every [`SAMPLE_EVERY`] steps of the same model.
    pub fn sample(&mut self, potts: &Potts) {
        self.copies = (potts.accepted(), potts.refused());
        self.record(potts.lattice());
    }

    fn record(&mut self, lattice: &Lattice) {
        let (width, height) = (lattice.width() as f64, lattice.height() as f64);
        // Coordinates jump at the edges, so sum offsets from the previous centroid instead. A
        // cell seen for the first time is measured from the first of its sites.
        let mut sums: Vec<Sums> = self
            .tracks
            .iter()
            .map(|track| Sums {
                reference: track.path.last().copied(),
                ..Sums::default()
            })
            .collect();
        for (site, &id) in lattice.ids().iter().enumerate() {
            if id == MEDIUM {
                continue;
            }
            let x = (site % lattice.width()) as f64;
            let y = (site / lattice.width()) as f64;
            let sum = &mut sums[usize::from(id) - 1];
            let [from_x, from_y] = *sum.reference.get_or_insert([x, y]);
            let (dx, dy) = (
                shortest_offset(x - from_x, width),
                shortest_offset(y - from_y, height),
            );
            sum.count += 1;
            sum.x += dx;
            sum.y += dy;
            sum.xx += dx * dx;
            sum.yy += dy * dy;
            sum.xy += dx * dy;
        }

        for (track, sum) in self.tracks.iter_mut().zip(&sums) {
            let error = (sum.count - track.target_area).abs() as f64;
            let percent = 100.0 * error / track.target_area as f64;
            self.area_error_percent = self.area_error_percent.max(percent);
            let reference = sum.reference.unwrap_or([f64::NAN; 2]);
            if sum.count == 0 {
                track.lost = true;
                track.path.push(reference);
                track.elongation.push(f64::NAN);
                continue;
            }
            let n = sum.count as f64;
            let (x, y) = (sum.x / n, sum.y / n);
            track.path.push([reference[0] + x, reference[1] + y]);
            track.elongation.push(elongation(
                sum.xx / n - x * x,
                sum.yy / n - y * y,
                sum.xy / n - x * y,
            ));
        }
        let pieces = lattice.pieces(self.tracks.len() + 1);
        self.broken_samples += usize::from(pieces[1..].iter().any(|&count| count != 1));
    }

    /// The figures of the samples so far.
    pub fn figures(&self) -> RunFigures {
        let cells: Vec<CellFigures> = self
            .tracks
            .iter()
            .map(|track| cell_figures(&track.path, &track.elongation))
            .collect();
        let over_cells = |figure: fn(&CellFigures) -> f64| mean(cells.iter().map(figure));
        let accepted = self.copies.0 - self.first_copies.0;
        let refused = self.copies.1 - self.first_copies.1;
        RunFigures {
            samples: self.tracks.first().map_or(0, |track| track.path.len()),
            broken_samples: self.broken_samples,
            lost_cells: self.tracks.iter().filter(|track| track.lost).count(),
            area_error_percent: self.area_error_percent,
            refused_percent: 100.0 * refused as f64 / accepted as f64,
            mean: CellFigures {
                crawl: over_cells(|cell| cell.crawl),
                persistence: over_cells(|cell| cell.persistence),
                elongation: over_cells(|cell| cell.elongation),
                elongation_change: [
                    over_cells(|cell| cell.elongation_change[0]),
                    over_cells(|cell| cell.elongation_change[1]),
                ],
            },
            cells,
        }
    }
}

/// The offset by the shorter way round an axis of this length.
fn shortest_offset(offset: f64, length: f64) -> f64 {
    let ahead = offset.rem_euclid(length);
    if ahead > length / 2.0 {
        ahead - length
    } else {
        ahead
    }
}

/// The square root of the ratio of the principal moments, from the variances of the site
/// centres. Sites count as unit squares, so a single row of sites has a finite width.
fn elongation(xx: f64, yy: f64, xy: f64) -> f64 {
    const UNIT_SQUARE: f64 = 1.0 / 12.0;
    let middle = (xx + yy) / 2.0 + UNIT_SQUARE;
    let spread = ((xx - yy) / 2.0).hypot(xy);
    ((middle + spread) / (middle - spread)).sqrt()
}

fn cell_figures(path: &[[f64; 2]], elongation: &[f64]) -> CellFigures {
    // With an odd number of samples the middle one goes to the second half.
    let (first, second) = elongation.split_at(elongation.len() / 2);
    CellFigures {
        crawl: displacement(path, 500),
        persistence: displacement(path, 100) / displacement(path, 10),
        elongation: mean(elongation.iter().copied()),
        elongation_change: [standard_deviation(first), standard_deviation(second)],
    }
}

/// The root-mean-square displacement over `steps` steps, from every sample that has one that
/// much later. NaN when none has.
fn displacement(path: &[[f64; 2]], steps: u64) -> f64 {
    let lag = (steps / SAMPLE_EVERY) as usize;
    let later = path.iter().skip(lag);
    mean(
        path.iter()
            .zip(later)
            .map(|(a, b)| (b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)),
    )
    .sqrt()
}

fn standard_deviation(values: &[f64]) -> f64 {
    let middle = mean(values.iter().copied());
    mean(values.iter().map(|value| (value - middle).powi(2))).sqrt()
}

/// NaN for no values.
fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values.fold((0.0, 0u32), |(sum, count), value| (sum + value, count + 1));
    sum / f64::from(count)
}

/// The start that section 4 measures: cells of the first kind, on a 200x200 grid for one cell
/// and on 256x256 for more.
pub fn standard_setup(cells: usize, seed: u64) -> Setup {
    let side = if cells == 1 { 200 } else { 256 };
    Setup {
        width: side,
        height: side,
        cells: vec![0; cells],
        seed,
    }
}

/// The number of steps that section 4 measures for this many cells.
pub fn measured_steps(cells: usize) -> u64 {
    if cells == 1 { LONE_STEPS } else { CROWD_STEPS }
}

/// Runs a model for `burn_in` steps, then follows it for `steps` more.
pub fn run_figures(
    params: PottsParams,
    setup: &Setup,
    burn_in: u64,
    steps: u64,
) -> Result<RunFigures, PottsError> {
    let mut potts = Potts::new(params, setup)?;
    for _ in 0..burn_in {
        potts.step();
    }
    let mut tracker = Tracker::new(&potts);
    for step in 1..=steps {
        potts.step();
        if step % SAMPLE_EVERY == 0 {
            tracker.sample(&potts);
        }
    }
    Ok(tracker.figures())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Rng};

    fn assert_near(value: f64, expected: f64, within: f64) {
        assert!((value - expected).abs() <= within, "{value} not {expected}");
    }

    /// A grid with one cell: the sites whose offset from the anchor is in the shape.
    fn grid(anchor: (i64, i64), shape: impl Fn(i64, i64) -> bool) -> Lattice {
        let mut lattice = Lattice::new(60, 50);
        for dy in -15..=15 {
            for dx in -15..=15 {
                if shape(dx, dy) {
                    let site = lattice.site(anchor.0 + dx, anchor.1 + dy);
                    lattice.set(site, 1);
                }
            }
        }
        lattice
    }

    fn elongation_of(shape: impl Fn(i64, i64) -> bool) -> f64 {
        // Across the corner of the grid, so that wrapping is tested too.
        let mut tracker = Tracker::empty([100]);
        tracker.record(&grid((0, 0), shape));
        tracker.tracks[0].elongation[0]
    }

    #[test]
    fn a_straight_line_has_a_persistence_of_ten() {
        let path: Vec<_> = (0..301)
            .map(|i| [3.0 + 0.3 * f64::from(i), 7.0 - 0.4 * f64::from(i)])
            .collect();
        let figures = cell_figures(&path, &[1.0; 301]);
        assert_near(figures.crawl, 25.0, 1e-9);
        assert_near(figures.persistence, 10.0, 1e-9);
    }

    #[test]
    fn a_random_walk_has_a_persistence_of_the_root_of_ten() {
        let mut rng = Rng::new(1);
        let mut at = [0.0; 2];
        let path: Vec<_> = (0..100_000)
            .map(|_| {
                at = at.map(|x| x + rng.next_f64() - 0.5);
                at
            })
            .collect();
        let figures = cell_figures(&path, &[1.0]);
        assert_near(figures.persistence, 10f64.sqrt(), 0.1);
        // Each move has a variance of 1/12 along each axis, and d500 spans 50 moves.
        assert_near(figures.crawl, (50.0f64 / 6.0).sqrt(), 0.15);
    }

    #[test]
    fn a_track_shorter_than_the_time_span_passes_no_gate() {
        let path: Vec<_> = (0..50).map(|i| [f64::from(i), 0.0]).collect();
        assert!(displacement(&path, 500).is_nan());
        assert_near(displacement(&path, 490), 49.0, 1e-9);
        for limit in [Limit::AtLeast(0.0), Limit::AtMost(1e9)] {
            let check = Check {
                name: "",
                value: f64::NAN,
                limit,
            };
            assert_eq!(check.passes(), Some(false));
        }
    }

    #[test]
    fn a_cell_that_crosses_the_edges_does_not_jump() {
        // A lopsided cell goes several times round the grid, across all four edges.
        let shape = |dx: i64, dy: i64| (-6..=5).contains(&dx) && (0..=4).contains(&dy) || dx == dy;
        for (vx, vy) in [(7, -4), (-7, 4), (1, 9)] {
            let mut tracker = Tracker::empty([75]);
            for i in 0..60 {
                tracker.record(&grid((10 + vx * i, 10 + vy * i), shape));
            }
            let track = &tracker.tracks[0];
            for (i, at) in track.path.iter().enumerate() {
                assert_near(at[0] - track.path[0][0], (vx * i as i64) as f64, 1e-9);
                assert_near(at[1] - track.path[0][1], (vy * i as i64) as f64, 1e-9);
            }
            let spread = standard_deviation(&track.elongation);
            assert_near(spread, 0.0, 1e-9);
            assert_near(tracker.figures().mean.persistence, 10.0, 1e-9);
        }
    }

    #[test]
    fn the_elongation_of_known_shapes() {
        let block = |w: i64, h: i64| {
            elongation_of(move |dx, dy| (0..w).contains(&dx) && (0..h).contains(&dy))
        };
        assert_near(block(1, 1), 1.0, 1e-9);
        assert_near(block(8, 8), 1.0, 1e-9);
        assert_near(block(12, 4), 3.0, 1e-9);
        assert_near(block(4, 12), 3.0, 1e-9);
        assert_near(block(9, 1), 9.0, 1e-9);
        assert_near(elongation_of(|x, y| x * x + y * y <= 144), 1.0, 1e-9);
        // An ellipse twice as long as wide, along an axis and along a diagonal.
        let ellipse = elongation_of(|x, y| x * x + 4 * y * y <= 196);
        assert_near(ellipse, 2.0, 0.05);
        let tilted = elongation_of(|x, y| (x + y).pow(2) + 4 * (x - y).pow(2) <= 392);
        assert_near(tilted, 2.0, 0.05);
    }

    #[test]
    fn the_change_of_shape_is_measured_in_each_half() {
        // Changes by 1 either way at first, then freezes in a long shape.
        let mut elongation: Vec<f64> = (0..100).map(|i| f64::from(2 + 2 * (i % 2))).collect();
        elongation.extend([5.0; 101]);
        let figures = cell_figures(&[[0.0; 2]; 201], &elongation);
        assert_near(figures.elongation_change[0], 1.0, 1e-9);
        assert_near(figures.elongation_change[1], 0.0, 1e-9);
    }

    #[test]
    fn broken_lost_and_misshapen_cells_are_counted() {
        let mut lattice = Lattice::new(60, 50);
        for x in 0..10 {
            lattice.set(x, 1);
            lattice.set(300 + x, 2);
        }
        let mut tracker = Tracker::empty([10, 10]);
        tracker.record(&lattice);
        let good = tracker.figures();
        assert_eq!((good.samples, good.broken_samples), (1, 0));
        assert_eq!((good.lost_cells, good.area_error_percent), (0, 0.0));

        // Cell 1 loses a site in its middle, then cell 2 vanishes.
        lattice.set(5, MEDIUM);
        tracker.record(&lattice);
        let torn = tracker.figures();
        assert_eq!((torn.samples, torn.broken_samples), (2, 1));
        assert_eq!((torn.lost_cells, torn.area_error_percent), (0, 10.0));
        for x in 0..10 {
            lattice.set(300 + x, MEDIUM);
        }
        tracker.record(&lattice);
        let gone = tracker.figures();
        assert_eq!((gone.broken_samples, gone.lost_cells), (2, 1));
        assert_eq!(gone.area_error_percent, 100.0);
        let checks = gone.checks(Gates::Control);
        assert!(checks[..3].iter().all(|c| c.passes() == Some(false)));
    }

    #[test]
    fn figures_are_averaged_over_cells() {
        // Each cell is a row of sites, whose elongation is its length. The length alternates
        // between two values, other ones in each half of the run. Cell 1 moves in a straight
        // line. Cell 2 zigzags: 3 sites on and 4 to the side make 5 per sample, but 30 per 10.
        let mut tracker = Tracker::empty([1, 1]);
        for i in 0..100 {
            let odd = i % 2;
            let (length_1, length_2) = if i < 50 {
                (3 + 2 * odd, 1 + 6 * odd)
            } else {
                (5 + 4 * odd, 3 + 10 * odd)
            };
            let mut lattice = Lattice::new(60, 50);
            for (id, x, y, length) in [(1, 2 * i, 0, length_1), (2, 3 * i, 20 + 4 * odd, length_2)]
            {
                for dx in -(length / 2)..=length / 2 {
                    lattice.set(lattice.site(x + dx, y), id);
                }
            }
            tracker.record(&lattice);
        }

        let assert_figures = |value: &CellFigures, expected: CellFigures| {
            assert_near(value.crawl, expected.crawl, 1e-9);
            assert_near(value.persistence, expected.persistence, 1e-9);
            assert_near(value.elongation, expected.elongation, 1e-9);
            for half in 0..2 {
                let change = expected.elongation_change[half];
                assert_near(value.elongation_change[half], change, 1e-9);
            }
        };
        let figures = tracker.figures();
        assert_eq!((figures.samples, figures.cells.len()), (100, 2));
        assert_figures(
            &figures.cells[0],
            CellFigures {
                crawl: 100.0,
                persistence: 10.0,
                elongation: 5.5,
                elongation_change: [1.0, 2.0],
            },
        );
        assert_figures(
            &figures.cells[1],
            CellFigures {
                crawl: 150.0,
                persistence: 6.0,
                elongation: 6.0,
                elongation_change: [3.0, 5.0],
            },
        );
        assert_figures(
            &figures.mean,
            CellFigures {
                crawl: 125.0,
                persistence: 8.0,
                elongation: 5.75,
                elongation_change: [2.0, 3.5],
            },
        );
    }

    #[test]
    fn a_run_is_measured_after_its_burn_in() {
        let setup = standard_setup(1, 1);
        let mut potts = Potts::new(PottsParams::default(), &setup).unwrap();
        for _ in 0..100 {
            potts.step();
        }
        let mut tracker = Tracker::new(&potts);
        for _ in 0..50 {
            for _ in 0..10 {
                potts.step();
            }
            tracker.sample(&potts);
        }
        // The 5 steps after the last sample are not measured.
        let figures = run_figures(PottsParams::default(), &setup, 100, 505).unwrap();
        assert_eq!(figures.samples, 51);
        assert_eq!(figures, tracker.figures());
    }

    #[test]
    fn the_gates_are_those_of_the_design() {
        let cell = CellFigures {
            crawl: 20.0,
            persistence: 6.0,
            elongation: 1.5,
            elongation_change: [0.35, 0.35],
        };
        let mut figures = RunFigures {
            samples: 1,
            broken_samples: 0,
            lost_cells: 0,
            area_error_percent: 10.0,
            refused_percent: 2.0,
            cells: vec![cell],
            mean: cell,
        };
        let verdicts = |figures: &RunFigures, gates| figures.checks(gates).map(|c| c.passes());
        let (yes, no) = (Some(true), Some(false));
        // Exactly on every threshold.
        assert_eq!(verdicts(&figures, Gates::Act), [yes; 9]);
        assert_eq!(
            verdicts(&figures, Gates::Control),
            [yes, yes, yes, None, no, no, None, no, no]
        );
        figures.mean = CellFigures {
            crawl: 4.0,
            persistence: 4.0,
            elongation: 1.49,
            elongation_change: [0.3, 0.3],
        };
        figures.refused_percent = 2.01;
        assert_eq!(
            verdicts(&figures, Gates::Act),
            [yes, yes, yes, no, no, no, no, no, no]
        );
        assert_eq!(
            verdicts(&figures, Gates::Control),
            [yes, yes, yes, None, yes, yes, None, yes, yes]
        );
        // One bad half is enough to fail.
        figures.mean.elongation_change = [0.3, 0.31];
        assert_eq!(verdicts(&figures, Gates::Control)[7..], [yes, no]);
        assert_eq!(Gates::for_act_strength(0.0), Gates::Control);
        assert_eq!(Gates::for_act_strength(0.1), Gates::Act);
    }

    #[test]
    fn copies_made_before_the_first_sample_do_not_count() {
        let mut potts = Potts::new(PottsParams::default(), &standard_setup(1, 1)).unwrap();
        for _ in 0..100 {
            potts.step();
        }
        let before = (potts.accepted(), potts.refused());
        let mut tracker = Tracker::new(&potts);
        for _ in 0..200 {
            potts.step();
        }
        tracker.sample(&potts);
        let accepted = (potts.accepted() - before.0) as f64;
        let refused = (potts.refused() - before.1) as f64;
        assert!(before.0 > 0 && refused > 0.0);
        let percent = tracker.figures().refused_percent;
        assert_near(percent, 100.0 * refused / accepted, 1e-9);
    }

    #[test]
    fn a_short_crawl_against_its_control() {
        let run = |act_strength| {
            let kind = Kind {
                act_strength,
                ..Kind::default()
            };
            let params = PottsParams {
                kinds: vec![kind],
                ..PottsParams::default()
            };
            run_figures(params, &standard_setup(1, 1), 500, 2_000).unwrap()
        };
        let (act, control) = (run(200.0), run(0.0));
        assert_eq!((act.samples, control.samples), (201, 201));
        assert_eq!((act.broken_samples, control.broken_samples), (0, 0));
        assert!(act.mean.crawl >= MIN_CRAWL, "{act:?}");
        assert!(control.mean.crawl <= CONTROL_MAX_CRAWL, "{control:?}");
        assert!(act.mean.persistence > control.mean.persistence + 2.0);
    }
}
