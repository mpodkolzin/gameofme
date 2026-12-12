//! A wrapped spatial grid: the fast neighbour search.
//!
//! The world is bounded, so a cell index addresses an array directly and nothing is hashed.
//! Particle indices are filed into cells with a counting sort, which leaves every cell's list
//! in ascending index order. Candidates are then handed out by merging the lists of the 1, 3
//! or 9 cells around a particle, which keeps the strictly ascending order the
//! [`NeighbourSearch`] contract asks for.
//!
//! Any input the grid cannot use (a radius too large for the world, too few particles, a
//! radius that is not a number) degrades to a literal all-pairs loop.

use crate::{NeighbourSearch, Vec2, World};

/// The cell side is at least the radius times this. The margin covers the rounding of the
/// `f32` subtraction in `World::delta`, which can report a separation slightly shorter than
/// the true one.
const CELL_MARGIN: f64 = 1.001;

/// The most cells the grid uses along one axis.
const MAX_CELLS_PER_AXIS: usize = 4096;

/// The most cells the grid aims for in total; it also bounds the cell budget.
const MAX_CELLS: usize = 1 << 20;

/// How the grid is acting after a `prepare`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Layout {
    /// No cells: every other particle is a candidate, as in `AllPairs`.
    #[default]
    Direct,
    /// `nx` by `ny` cells. Each axis has either 1 cell or at least 3, never 2, so the cells
    /// around a particle are always distinct.
    Cells { nx: usize, ny: usize },
}

/// Decides the layout from sizes only. All arithmetic is in `f64`, where every ratio and
/// product of legal world sizes is an ordinary number.
fn layout(width: f32, height: f32, len: usize, radius: f32) -> Layout {
    if len < 2 || len as u64 > u32::MAX as u64 {
        return Layout::Direct;
    }
    // A NaN or negative radius has no neighbours to find, and `max` below would ignore it.
    if radius.is_nan() || radius < 0.0 {
        return Layout::Direct;
    }
    let (width, height) = (width as f64, height as f64);
    let budget = len.min(MAX_CELLS) as f64;
    let side = (radius as f64 * CELL_MARGIN).max((width * height / budget).sqrt());
    let axis = |size: f64| -> usize {
        let want = size / side;
        // Fewer than 3 cells collapses to 1. A NaN fails the comparison and does the same.
        if want >= 3.0 {
            want.min(MAX_CELLS_PER_AXIS as f64) as usize
        } else {
            1
        }
    };
    let (nx, ny) = (axis(width), axis(height));
    if nx * ny == 1 {
        Layout::Direct
    } else {
        Layout::Cells { nx, ny }
    }
}

/// A neighbour search over a grid of cells at least one radius wide, wrapped at the world's
/// edges. It offers every particle within the radius, plus some further ones from the
/// surrounding cells, in ascending order, so a simulation using it matches one using
/// [`AllPairs`](crate::AllPairs) bit for bit.
///
/// The vectors are reused between calls to `prepare`; they allocate only when the particle
/// count or the cell count exceeds anything seen before.
#[derive(Debug, Clone, Default)]
pub struct SpatialGrid {
    /// `Direct` until the first `prepare`.
    layout: Layout,
    /// `positions.len()` at the last `prepare`.
    len: usize,
    /// Cells per world unit on each axis: `nx / width` and `ny / height`.
    inv_x: f64,
    inv_y: f64,
    /// The cell index of each particle, `cy * nx + cx`.
    cell_of: Vec<u32>,
    /// Offsets into `entries`: cell `c` is `entries[starts[c]..starts[c + 1]]`. It holds one
    /// more slot than that needs, used as scratch space by the counting sort.
    starts: Vec<u32>,
    /// Particle indices grouped by cell, ascending within a cell.
    entries: Vec<u32>,
}

impl SpatialGrid {
    /// An empty grid. Until the first `prepare` it has no candidates to offer.
    pub fn new() -> SpatialGrid {
        SpatialGrid::default()
    }

    /// Cells per axis after the last `prepare`; `(1, 1)` when it is acting as all-pairs.
    pub fn cells(&self) -> (usize, usize) {
        match self.layout {
            Layout::Direct => (1, 1),
            Layout::Cells { nx, ny } => (nx, ny),
        }
    }
}

/// The cell coordinate of `x` on an axis of `n` cells. Float-to-integer `as` saturates (NaN
/// and negatives become 0, huge values become `usize::MAX`), so with the clamp every possible
/// `f32` lands in a valid cell.
fn cell_coord(x: f32, inv: f64, n: usize) -> usize {
    ((x as f64 * inv) as usize).min(n - 1)
}

/// The cell coordinates to search around coordinate `c` on an axis of `n` cells, and how many
/// of them are in use: the cell itself when the axis has one cell, otherwise the cell and its
/// two wrapped neighbours. An axis never has 2 cells, so these are distinct.
fn around(c: usize, n: usize) -> ([usize; 3], usize) {
    if n == 1 {
        ([c, c, c], 1)
    } else {
        ([(c + n - 1) % n, c, (c + 1) % n], 3)
    }
}

impl NeighbourSearch for SpatialGrid {
    fn prepare(&mut self, world: &World, positions: &[Vec2], radius: f32) {
        let len = positions.len();
        self.len = len;
        self.layout = layout(world.width(), world.height(), len, radius);
        let Layout::Cells { nx, ny } = self.layout else {
            return;
        };
        self.inv_x = nx as f64 / world.width() as f64;
        self.inv_y = ny as f64 / world.height() as f64;
        let cells = nx * ny;

        // Count each cell's particles into `starts[c + 2]`.
        self.cell_of.clear();
        self.starts.clear();
        self.starts.resize(cells + 2, 0);
        for p in positions {
            let cx = cell_coord(p.x, self.inv_x, nx);
            let cy = cell_coord(p.y, self.inv_y, ny);
            let c = cy * nx + cx;
            self.cell_of.push(c as u32);
            self.starts[c + 2] += 1;
        }

        // Prefix sum: now `starts[c + 1]` is where cell `c` begins.
        for k in 2..cells + 2 {
            self.starts[k] += self.starts[k - 1];
        }

        // Fill in ascending particle index, using `starts[c + 1]` as cell `c`'s write cursor.
        // Each cell's list comes out ascending, and afterwards `starts[c + 1]` is where cell
        // `c` ends, so cell `c` is `entries[starts[c]..starts[c + 1]]`.
        self.entries.clear();
        self.entries.resize(len, 0);
        for (i, &c) in self.cell_of.iter().enumerate() {
            let cursor = &mut self.starts[c as usize + 1];
            self.entries[*cursor as usize] = i as u32;
            *cursor += 1;
        }
    }

    fn for_each_candidate<F: FnMut(usize)>(&self, i: usize, mut visit: F) {
        let Layout::Cells { nx, ny } = self.layout else {
            for j in 0..self.len {
                if j != i {
                    visit(j);
                }
            }
            return;
        };

        let c = self.cell_of[i] as usize;
        let (cols, col_count) = around(c % nx, nx);
        let (rows, row_count) = around(c / nx, ny);

        // One cursor per non-empty cell: where it is in `entries`, where its list ends, and
        // the particle index it is pointing at.
        let mut cursor = [0usize; 9];
        let mut end = [0usize; 9];
        let mut head = [0u32; 9];
        let mut live = 0;
        for &row in &rows[..row_count] {
            for &col in &cols[..col_count] {
                let cell = row * nx + col;
                let first = self.starts[cell] as usize;
                let last = self.starts[cell + 1] as usize;
                if first < last {
                    cursor[live] = first;
                    end[live] = last;
                    head[live] = self.entries[first];
                    live += 1;
                }
            }
        }

        // Merge: take the smallest head each time. A particle is in exactly one cell and the
        // cells are distinct, so heads never tie and the output is strictly ascending.
        while live > 0 {
            let mut best = 0;
            for k in 1..live {
                if head[k] < head[best] {
                    best = k;
                }
            }
            let j = head[best] as usize;
            cursor[best] += 1;
            if cursor[best] < end[best] {
                head[best] = self.entries[cursor[best]];
            } else {
                // This list has run out: move the last live list into its slot.
                live -= 1;
                cursor[best] = cursor[live];
                end[best] = end[live];
                head[best] = head[live];
            }
            if j != i {
                visit(j);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;

    fn world(width: f32, height: f32) -> World {
        World::new(width, height).unwrap()
    }

    fn cells(nx: usize, ny: usize) -> Layout {
        Layout::Cells { nx, ny }
    }

    fn candidates(grid: &SpatialGrid, i: usize) -> Vec<usize> {
        let mut seen = Vec::new();
        grid.for_each_candidate(i, |j| seen.push(j));
        seen
    }

    /// `count` uniform positions inside `world`, reproducible from `seed`.
    fn scatter(world: &World, count: usize, seed: u64) -> Vec<Vec2> {
        let mut rng = Rng::new(seed);
        (0..count)
            .map(|_| {
                let x = rng.next_f32() * world.width();
                let y = rng.next_f32() * world.height();
                world.wrap(Vec2::new(x, y))
            })
            .collect()
    }

    fn prepared(world: &World, positions: &[Vec2], radius: f32) -> SpatialGrid {
        let mut grid = SpatialGrid::new();
        grid.prepare(world, positions, radius);
        grid
    }

    /// The distance the step computes for a pair (`sim.rs`, the force loop).
    fn step_distance(world: &World, a: Vec2, b: Vec2) -> f32 {
        let dv = world.delta(a, b);
        let (dx, dy) = (dv.x as f64, dv.y as f64);
        (dx * dx + dy * dy).sqrt() as f32
    }

    /// The order half of the contract: strictly ascending (so unique), below `len`, never `i`.
    fn assert_ordered(grid: &SpatialGrid, len: usize) {
        for i in 0..len {
            let seen = candidates(grid, i);
            assert!(
                seen.windows(2).all(|pair| pair[0] < pair[1]),
                "candidates of {i} are not strictly ascending: {seen:?}"
            );
            assert!(
                seen.iter().all(|&j| j < len),
                "candidate out of range: {seen:?}"
            );
            assert!(!seen.contains(&i), "particle {i} was offered itself");
        }
    }

    /// The whole contract: ordered, and every particle within `radius` is offered. Returns the
    /// number of true neighbour pairs, so a test can show it was not vacuous.
    fn assert_contract(
        grid: &SpatialGrid,
        world: &World,
        positions: &[Vec2],
        radius: f32,
    ) -> usize {
        assert_ordered(grid, positions.len());
        let mut near = 0;
        for i in 0..positions.len() {
            let seen = candidates(grid, i);
            for j in 0..positions.len() {
                if j != i && step_distance(world, positions[i], positions[j]) < radius {
                    near += 1;
                    assert!(
                        seen.binary_search(&j).is_ok(),
                        "{j} is within {radius} of {i} but was not offered; cells {:?}",
                        grid.cells()
                    );
                }
            }
        }
        near
    }

    /// The counting sort's result: every particle once, each list ascending, `cell_of` true.
    fn assert_bookkeeping(grid: &SpatialGrid) {
        let Layout::Cells { nx, ny } = grid.layout else {
            panic!("expected a real grid, got {:?}", grid.layout);
        };
        let cell_count = nx * ny;
        assert_eq!(grid.cell_of.len(), grid.len);
        assert_eq!(grid.entries.len(), grid.len);
        assert!(grid.starts.len() > cell_count);
        assert_eq!(grid.starts[0], 0);
        assert_eq!(grid.starts[cell_count] as usize, grid.len);

        let mut times_seen = vec![0u32; grid.len];
        for c in 0..cell_count {
            let (first, last) = (grid.starts[c] as usize, grid.starts[c + 1] as usize);
            assert!(first <= last, "cell {c} has a negative range");
            let list = &grid.entries[first..last];
            assert!(
                list.windows(2).all(|pair| pair[0] < pair[1]),
                "cell {c} is not strictly ascending: {list:?}"
            );
            for &j in list {
                times_seen[j as usize] += 1;
                assert_eq!(grid.cell_of[j as usize] as usize, c, "particle {j}");
            }
        }
        assert!(
            times_seen.iter().all(|&times| times == 1),
            "some particle is not in exactly one cell"
        );
    }

    /// The largest `f32` below a positive `x`.
    fn just_below(x: f32) -> f32 {
        f32::from_bits(x.to_bits() - 1)
    }

    // ----- layout -----

    #[test]
    fn layout_matches_the_design_table() {
        let table: [(f32, f32, f32, Layout); 12] = [
            (1600.0, 900.0, 75.0, cells(21, 11)),
            (500.0, 400.0, 75.0, cells(6, 5)),
            (226.0, 226.0, 75.0, cells(3, 3)),
            (225.0, 225.0, 75.0, Layout::Direct),
            (200.0, 200.0, 75.0, Layout::Direct),
            (2000.0, 100.0, 75.0, cells(26, 1)),
            (100.0, 2000.0, 75.0, cells(1, 26)),
            (1000.0, 1000.0, 3.0, cells(20, 20)),
            (1e30, 1e30, 75.0, cells(20, 20)),
            (500.0, 400.0, 0.0, cells(22, 17)),
            (500.0, 400.0, f32::MAX, Layout::Direct),
            (307_200.0, 300.0, 75.0, cells(640, 1)),
        ];
        for (width, height, radius, expected) in table {
            assert_eq!(
                layout(width, height, 400, radius),
                expected,
                "{width} x {height}, radius {radius}"
            );
        }
    }

    #[test]
    fn layout_is_direct_for_fewer_than_two_particles() {
        assert_eq!(layout(500.0, 400.0, 0, 75.0), Layout::Direct);
        assert_eq!(layout(500.0, 400.0, 1, 75.0), Layout::Direct);
        assert_eq!(layout(500.0, 400.0, 400, 75.0), cells(6, 5));
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn layout_is_direct_for_more_particles_than_u32_can_index() {
        assert_eq!(
            layout(1e6, 1e6, u32::MAX as usize + 1, 75.0),
            Layout::Direct
        );
        // One fewer is still a grid, so the line above tests the count and nothing else.
        assert_ne!(layout(1e6, 1e6, u32::MAX as usize, 75.0), Layout::Direct);
    }

    #[test]
    fn layout_is_direct_for_unusable_radii() {
        for radius in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            -f32::MIN_POSITIVE,
            f32::MAX,
        ] {
            assert_eq!(
                layout(500.0, 400.0, 400, radius),
                Layout::Direct,
                "radius {radius}"
            );
        }
    }

    #[test]
    fn layout_of_a_tiny_world_is_a_real_grid() {
        // 1e-3 / (1e-4 * 1.001) is 9.99, so 9 cells of slightly more than one radius.
        assert_eq!(layout(1e-3, 1e-3, 400, 1e-4), cells(9, 9));
    }

    #[test]
    fn layout_survives_the_smallest_and_largest_world_sizes() {
        let (big, small) = (f32::MAX / 4.0, f32::MIN_POSITIVE);
        // A square world is budget-limited whatever its scale.
        assert_eq!(layout(big, big, 400, 75.0), cells(20, 20));
        assert_eq!(layout(small, small, 400, 0.0), cells(20, 20));
        // A radius of 75 dwarfs the smallest world.
        assert_eq!(layout(small, small, 400, 75.0), Layout::Direct);
        // The most lopsided legal world: the long axis hits the per-axis cap.
        assert_eq!(layout(big, small, 400, 0.0), cells(4096, 1));
        assert_eq!(layout(small, big, 400, 0.0), cells(1, 4096));
        assert_eq!(layout(big, small, 400, 75.0), cells(4096, 1));
    }

    #[test]
    fn layout_never_exceeds_its_caps() {
        let sizes = [
            f32::MIN_POSITIVE,
            1e-20,
            1e-3,
            1.0,
            75.0,
            226.0,
            1600.0,
            307_200.0,
            1e7,
            1e30,
            f32::MAX / 4.0,
        ];
        let radii = [
            0.0,
            f32::MIN_POSITIVE,
            1e-4,
            1.0,
            75.0,
            1e6,
            f32::MAX,
            f32::INFINITY,
            f32::NAN,
            -1.0,
        ];
        let counts = [
            0,
            1,
            2,
            3,
            9,
            400,
            4096,
            20_000,
            MAX_CELLS - 1,
            MAX_CELLS,
            MAX_CELLS + 1,
            10_000_000,
            u32::MAX as usize,
        ];
        let mut grids = 0;
        for width in sizes {
            for height in sizes {
                for radius in radii {
                    for len in counts {
                        let case = format!("{width} x {height}, radius {radius}, {len}");
                        let Layout::Cells { nx, ny } = layout(width, height, len, radius) else {
                            continue;
                        };
                        grids += 1;
                        assert!(nx <= MAX_CELLS_PER_AXIS, "{case}: nx = {nx}");
                        assert!(ny <= MAX_CELLS_PER_AXIS, "{case}: ny = {ny}");
                        assert!(nx * ny <= MAX_CELLS, "{case}: {nx} x {ny}");
                        assert!(nx * ny > 1, "{case}: a 1 x 1 grid must be Direct");
                        assert!(nx == 1 || nx >= 3, "{case}: nx = {nx}");
                        assert!(ny == 1 || ny >= 3, "{case}: ny = {ny}");
                        // Cells are at least one radius wide, with the margin.
                        let floor = radius as f64 * CELL_MARGIN;
                        assert!(nx == 1 || width as f64 / nx as f64 >= floor, "{case}");
                        assert!(ny == 1 || height as f64 / ny as f64 >= floor, "{case}");
                    }
                }
            }
        }
        assert!(grids > 1000, "only {grids} cases produced a grid");
    }

    // ----- prepare -----

    #[test]
    fn prepare_files_every_particle_once_in_ascending_lists() {
        for (width, height, radius, expected) in [
            (500.0, 400.0, 75.0, (6, 5)),
            (1600.0, 900.0, 75.0, (21, 11)),
            (2000.0, 100.0, 75.0, (26, 1)),
            (100.0, 2000.0, 75.0, (1, 26)),
            (226.0, 226.0, 75.0, (3, 3)),
            (500.0, 400.0, 0.0, (22, 17)),
        ] {
            let world = world(width, height);
            let positions = scatter(&world, 400, 3);
            let grid = prepared(&world, &positions, radius);
            assert_eq!(grid.cells(), expected);
            assert_bookkeeping(&grid);
        }
    }

    #[test]
    fn prepare_puts_each_particle_in_the_cell_that_contains_it() {
        let world = world(500.0, 400.0);
        let positions = scatter(&world, 400, 4);
        let grid = prepared(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        let (cell_w, cell_h) = (500.0 / 6.0, 400.0 / 5.0);
        for (i, p) in positions.iter().enumerate() {
            let c = grid.cell_of[i] as usize;
            let (cx, cy) = (c % 6, c / 6);
            // A little slack for points that sit on a boundary.
            assert!(
                (p.x / cell_w - cx as f32 - 0.5).abs() <= 0.5001,
                "x = {} is not in column {cx}",
                p.x
            );
            assert!(
                (p.y / cell_h - cy as f32 - 0.5).abs() <= 0.5001,
                "y = {} is not in row {cy}",
                p.y
            );
        }
    }

    #[test]
    fn edge_positions_get_a_valid_cell() {
        // 16 particles in 300 x 300 with a small radius: budget-limited to 4 x 4 cells of 75.
        let world = world(300.0, 300.0);
        let top = just_below(300.0);
        assert!(top < 300.0 && top > 299.99);
        let mut positions = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(top, top),
            Vec2::new(top, 0.0),
            Vec2::new(0.0, top),
        ];
        // Points exactly on the interior cell boundaries.
        for row in 1..4 {
            for col in 1..4 {
                positions.push(Vec2::new(col as f32 * 75.0, row as f32 * 75.0));
            }
        }
        positions.extend([
            Vec2::new(just_below(75.0), just_below(150.0)),
            Vec2::new(10.0, 290.0),
            Vec2::new(290.0, 10.0),
        ]);
        assert_eq!(positions.len(), 16);

        let grid = prepared(&world, &positions, 10.0);
        assert_eq!(grid.cells(), (4, 4));
        assert_bookkeeping(&grid);

        let cell = |i: usize| (grid.cell_of[i] as usize % 4, grid.cell_of[i] as usize / 4);
        assert_eq!(cell(0), (0, 0));
        assert_eq!(cell(1), (3, 3));
        assert_eq!(cell(2), (3, 0));
        assert_eq!(cell(3), (0, 3));
        // A boundary point belongs to the cell on either side of it.
        for row in 1..4 {
            for col in 1..4 {
                let (cx, cy) = cell(4 + (row - 1) * 3 + (col - 1));
                assert!(cx == col || cx == col - 1, "column {cx} for boundary {col}");
                assert!(cy == row || cy == row - 1, "row {cy} for boundary {row}");
            }
        }
        assert_eq!(cell(13), (0, 1));

        // The corner particles are neighbours across both seams.
        let near = assert_contract(&grid, &world, &positions, 10.0);
        assert!(near >= 12, "only {near} near pairs");
        assert!(candidates(&grid, 0).contains(&1));
        assert!(candidates(&grid, 1).contains(&0));
    }

    #[test]
    fn hostile_positions_do_not_panic_and_stay_ordered() {
        let world = world(500.0, 400.0);
        let hostile = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            -1e30,
            -f32::MAX,
            1e30,
            f32::MAX,
            500.0,
            400.0,
            -0.0,
            f32::MIN_POSITIVE,
        ];
        let mut positions = scatter(&world, 300, 5);
        for x in hostile {
            for y in hostile {
                positions.push(Vec2::new(x, y));
            }
            positions.push(Vec2::new(x, 200.0));
            positions.push(Vec2::new(250.0, x));
        }
        // 468 positions, so a zero radius is budget-limited to cells about 20.7 wide.
        assert_eq!(positions.len(), 468);
        for (radius, expected) in [(75.0, (6, 5)), (0.0, (24, 19)), (400.0, (1, 1))] {
            let grid = prepared(&world, &positions, radius);
            assert_eq!(grid.cells(), expected);
            if expected != (1, 1) {
                assert_bookkeeping(&grid);
            }
            assert_ordered(&grid, positions.len());
        }
    }

    #[test]
    fn hostile_radii_do_not_panic_and_stay_ordered() {
        let world = world(500.0, 400.0);
        let positions = scatter(&world, 50, 6);
        for radius in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -75.0,
            f32::MAX,
            f32::MIN_POSITIVE,
            1e-45,
        ] {
            let grid = prepared(&world, &positions, radius);
            assert_ordered(&grid, positions.len());
        }
    }

    #[test]
    fn repeated_prepare_does_not_reallocate() {
        let world = world(500.0, 400.0);
        let mut positions = scatter(&world, 400, 7);
        let mut grid = prepared(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        let footprint = |grid: &SpatialGrid| {
            [
                (grid.cell_of.as_ptr(), grid.cell_of.capacity()),
                (grid.starts.as_ptr(), grid.starts.capacity()),
                (grid.entries.as_ptr(), grid.entries.capacity()),
            ]
        };
        let before = footprint(&grid);

        let mut rng = Rng::new(8);
        for _ in 0..100 {
            // Move everything, as a step would, so the cell contents really change.
            for p in positions.iter_mut() {
                let jump = Vec2::new(rng.next_f32() * 40.0 - 20.0, rng.next_f32() * 40.0 - 20.0);
                *p = world.wrap(*p + jump);
            }
            grid.prepare(&world, &positions, 75.0);
            assert_eq!(footprint(&grid), before);
        }
        assert_bookkeeping(&grid);
        assert!(assert_contract(&grid, &world, &positions, 75.0) > 0);
    }

    #[test]
    fn prepare_follows_changes_of_size_and_layout() {
        let world = world(500.0, 400.0);
        let many = scatter(&world, 500, 9);
        let few = [
            Vec2::new(1.0, 1.0),
            Vec2::new(499.0, 399.0),
            Vec2::new(250.0, 200.0),
        ];
        let mut grid = SpatialGrid::new();

        grid.prepare(&world, &many, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        assert_bookkeeping(&grid);
        assert!(assert_contract(&grid, &world, &many, 75.0) > 1000);

        // Three particles: the budget of one cell per particle leaves no grid.
        grid.prepare(&world, &few, 75.0);
        assert_eq!(grid.cells(), (1, 1));
        assert_eq!(candidates(&grid, 0), [1, 2]);
        assert_eq!(candidates(&grid, 1), [0, 2]);
        assert_eq!(candidates(&grid, 2), [0, 1]);

        grid.prepare(&world, &many, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        assert_bookkeeping(&grid);
        assert!(assert_contract(&grid, &world, &many, 75.0) > 1000);

        // A radius above a third of both axes flips the layout to the fallback...
        grid.prepare(&world, &many, 400.0);
        assert_eq!(grid.cells(), (1, 1));
        assert_eq!(candidates(&grid, 7).len(), 499);
        assert_eq!(assert_contract(&grid, &world, &many, 400.0), 500 * 499);

        // ...and back, then to a finer grid, a strip of the same count, and fewer particles.
        grid.prepare(&world, &many, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        assert_bookkeeping(&grid);
        assert!(assert_contract(&grid, &world, &many, 75.0) > 1000);

        grid.prepare(&world, &many, 20.0);
        assert_eq!(grid.cells(), (24, 19));
        assert_bookkeeping(&grid);
        assert!(assert_contract(&grid, &world, &many, 20.0) > 100);

        grid.prepare(&world, &many[..40], 75.0);
        assert_eq!(grid.cells(), (6, 5));
        assert_bookkeeping(&grid);
        assert!(assert_contract(&grid, &world, &many[..40], 75.0) > 10);

        // The result never depends on what the grid held before.
        let fresh = prepared(&world, &many[..40], 75.0);
        for i in 0..40 {
            assert_eq!(candidates(&grid, i), candidates(&fresh, i));
        }
    }

    // ----- for_each_candidate -----

    #[test]
    fn grid_before_prepare_visits_nothing() {
        assert_eq!(candidates(&SpatialGrid::new(), 0), []);
        assert_eq!(candidates(&SpatialGrid::default(), 3), []);
        assert_eq!(SpatialGrid::new().cells(), (1, 1));
    }

    #[test]
    fn grid_with_no_or_one_position_visits_nothing() {
        let world = world(500.0, 400.0);
        assert_eq!(candidates(&prepared(&world, &[], 75.0), 0), []);
        assert_eq!(candidates(&prepared(&world, &[Vec2::ZERO], 75.0), 0), []);
    }

    #[test]
    fn fallback_visits_everyone_else_in_ascending_order() {
        let world = world(100.0, 100.0);
        let positions: Vec<Vec2> = (0..5).map(|k| Vec2::new(k as f32, 0.0)).collect();
        let grid = prepared(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (1, 1));
        assert_eq!(candidates(&grid, 0), [1, 2, 3, 4]);
        assert_eq!(candidates(&grid, 2), [0, 1, 3, 4]);
        assert_eq!(candidates(&grid, 4), [0, 1, 2, 3]);
    }

    #[test]
    fn candidates_are_ascending_unique_and_complete_in_each_layout_class() {
        // 3 x 3 (the nine cells are the whole world), a strip, and an ordinary grid.
        for (width, height, expected) in [
            (226.0, 226.0, (3, 3)),
            (2000.0, 100.0, (26, 1)),
            (100.0, 2000.0, (1, 26)),
            (500.0, 400.0, (6, 5)),
        ] {
            let world = world(width, height);
            for seed in 1..=4 {
                let positions = scatter(&world, 400, seed);
                let grid = prepared(&world, &positions, 75.0);
                assert_eq!(grid.cells(), expected);
                let near = assert_contract(&grid, &world, &positions, 75.0);
                assert!(near > 1000, "{width} x {height}: only {near} near pairs");
            }
        }
    }

    #[test]
    fn three_by_three_offers_everyone_else() {
        let world = world(226.0, 226.0);
        let positions = scatter(&world, 400, 10);
        let grid = prepared(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (3, 3));
        for i in 0..400 {
            let expected: Vec<usize> = (0..400).filter(|&j| j != i).collect();
            assert_eq!(candidates(&grid, i), expected);
        }
    }

    #[test]
    fn an_ordinary_grid_offers_fewer_candidates_than_all_pairs() {
        let world = world(1600.0, 900.0);
        let positions = scatter(&world, 400, 11);
        let grid = prepared(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (21, 11));
        let offered: usize = (0..400).map(|i| candidates(&grid, i).len()).sum();
        // Nine of 231 cells is about 4% of the world; all-pairs would offer 159,600.
        assert!(offered < 400 * 399 / 10, "offered {offered}");
        assert!(assert_contract(&grid, &world, &positions, 75.0) > 0);
    }

    #[test]
    fn neighbours_across_the_corner_seam_are_found() {
        // Every particle is within 30 of the corner, a quarter in each quadrant around it, so
        // most near pairs cross a wrap on one axis or both.
        let world = world(500.0, 400.0);
        let mut rng = Rng::new(12);
        let mut positions = Vec::new();
        for k in 0..200 {
            let (dx, dy) = (rng.next_f32() * 30.0, rng.next_f32() * 30.0);
            let x = if k % 2 == 0 { dx } else { 500.0 - dx };
            let y = if k % 4 < 2 { dy } else { 400.0 - dy };
            positions.push(world.wrap(Vec2::new(x, y)));
        }
        let grid = prepared(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        let near = assert_contract(&grid, &world, &positions, 75.0);
        assert!(near > 200 * 150, "only {near} near pairs");
    }

    #[test]
    fn crowded_and_empty_cells_are_merged_correctly() {
        // Everything at one point, then everything in one cell: eight of nine lists are empty.
        let world = world(500.0, 400.0);
        let stacked = vec![Vec2::new(250.0, 200.0); 60];
        let grid = prepared(&world, &stacked, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        // Distance 0 is below the radius, so every ordered pair counts as near.
        assert_eq!(assert_contract(&grid, &world, &stacked, 75.0), 60 * 59);
        for i in 0..60 {
            let expected: Vec<usize> = (0..60).filter(|&j| j != i).collect();
            assert_eq!(candidates(&grid, i), expected);
        }

        let mut rng = Rng::new(13);
        let one_cell: Vec<Vec2> = (0..60)
            .map(|_| Vec2::new(170.0 + rng.next_f32() * 70.0, 165.0 + rng.next_f32() * 70.0))
            .collect();
        let grid = prepared(&world, &one_cell, 75.0);
        assert_eq!(grid.cells(), (6, 5));
        assert!(grid.cell_of.iter().all(|&c| c == grid.cell_of[0]));
        assert!(assert_contract(&grid, &world, &one_cell, 75.0) > 0);
    }

    #[test]
    fn a_particle_far_from_the_rest_is_offered_nothing() {
        let world = world(1600.0, 900.0);
        let mut positions = vec![Vec2::new(800.0, 450.0)];
        positions
            .extend((0..399).map(|k| Vec2::new(10.0 + (k % 20) as f32, 10.0 + k as f32 / 20.0)));
        let grid = prepared(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (21, 11));
        assert_eq!(candidates(&grid, 0), []);
        assert!(!candidates(&grid, 1).contains(&0));
        assert_eq!(candidates(&grid, 1).len(), 398);
    }
}
