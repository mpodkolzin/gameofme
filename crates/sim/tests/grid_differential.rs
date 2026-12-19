//! The spatial grid against the all-pairs oracle, through the public API only.
//!
//! Two kinds of test, over the same table of world shapes (design 03, sections 3.2 and 3.3):
//!
//! - **Contract**: `prepare` a `SpatialGrid` directly and check what it offers each particle:
//!   strictly ascending, in range, never the particle itself, and every true neighbour present.
//! - **Differential**: a `Simulation<SpatialGrid>` and a `Simulation<AllPairs>` built from
//!   identical inputs must hold bit-identical state after every step.
//!
//! Every shape also asserts the grid layout it is meant to exercise, so a case cannot silently
//! compare the fallback with itself. `Simulation` does not expose its search, so the layout is
//! read from a second grid prepared with the simulation's own world, positions and radius; the
//! layout is a function of the world size, the particle count and the radius only.
//!
//! The one-cell-per-particle budget means very small counts get no grid even in a roomy world,
//! so the layout is asserted at 97 and 300 particles and not at 0, 1, 2, 3 or 10.

use gameofme_sim::{
    AllPairs, Conversion, ConversionSet, NeighbourSearch, Params, Particles, Rng, RuleSet,
    Simulation, SpatialGrid, Vec2, World, colour_counts,
};

const DT: f32 = 1.0 / 60.0;
const COLOURS: usize = 6;

/// Particle counts for every differential case.
const COUNTS: [usize; 7] = [0, 1, 2, 3, 10, 97, 300];
/// The counts at which the intended layout holds and is asserted.
const LAYOUT_COUNTS: [usize; 2] = [97, 300];
const SEEDS: [u64; 4] = [1, 2, 3, 20_261_210];
const STEPS: usize = 100;

// ----- the table of shapes -----

/// What a case's layout must look like at the counts in `LAYOUT_COUNTS`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Class {
    /// At least 3 cells on both axes.
    Grid,
    /// At least 3 columns, one row.
    WideStrip,
    /// One column, at least 3 rows.
    TallStrip,
    /// 1 x 1: the grid is acting as all-pairs.
    Fallback,
}

impl Class {
    fn holds(self, (nx, ny): (usize, usize)) -> bool {
        match self {
            Class::Grid => nx >= 3 && ny >= 3,
            Class::WideStrip => nx >= 3 && ny == 1,
            Class::TallStrip => nx == 1 && ny >= 3,
            Class::Fallback => (nx, ny) == (1, 1),
        }
    }
}

/// How the particles of a case start out. All start at rest.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Spawn {
    /// Uniform over the world, as the app does.
    Uniform,
    /// Uniform, then the second half of the particles is moved to within one radius of a
    /// particle in the first half. For worlds too sparse for a uniform spawn to interact.
    Paired,
    /// Uniform, then every even-numbered particle is moved into the 300 x 300 square at the
    /// origin. For a world so large that `f32` cannot tell neighbours apart anywhere else.
    NearOrigin,
}

#[derive(Debug, Clone, Copy)]
struct Case {
    name: &'static str,
    width: f32,
    height: f32,
    radius: f32,
    spawn: Spawn,
    /// Multiplies force strength and the speed cap, so a tiny world moves at its own scale.
    speed_scale: f32,
    class: Class,
    /// The exact layout at 97 and at 300 particles.
    cells_97: (usize, usize),
    cells_300: (usize, usize),
    /// Whether particles are expected to exert forces on each other at 97 and 300.
    interacts: bool,
}

impl Case {
    fn world(&self) -> World {
        World::new(self.width, self.height).unwrap()
    }

    /// Radii scale with the case. The order of operations matters: `radius * 2.0` would
    /// overflow for `f32::MAX`.
    fn params(&self) -> Params {
        let base = Params::default();
        Params {
            r_repel: self.radius / 3.0,
            r_peak: self.radius / 3.0 * 2.0,
            r_attract: self.radius,
            force_strength: base.force_strength * self.speed_scale,
            max_speed: base.max_speed * self.speed_scale,
            ..base
        }
    }

    fn expected_cells(&self, count: usize) -> Option<(usize, usize)> {
        match count {
            97 => Some(self.cells_97),
            300 => Some(self.cells_300),
            _ => None,
        }
    }

    /// Rules and particles for a seed. Rules are drawn first, as the app does.
    fn spawn(&self, count: usize, seed: u64) -> (World, RuleSet, Particles) {
        let world = self.world();
        let mut rng = Rng::new(seed);
        let rules = RuleSet::random(COLOURS, self.params(), &mut rng).unwrap();
        let uniform = Particles::spawn_uniform(&world, count, COLOURS, &mut rng).unwrap();
        let mut positions = uniform.positions().to_vec();
        match self.spawn {
            Spawn::Uniform => {}
            Spawn::Paired => {
                let half = count / 2;
                let reach = self.radius * 0.6;
                for i in half..count {
                    if half == 0 {
                        break;
                    }
                    let offset = Vec2::new(
                        (rng.next_f32() * 2.0 - 1.0) * reach,
                        (rng.next_f32() * 2.0 - 1.0) * reach,
                    );
                    positions[i] = world.wrap(positions[i - half] + offset);
                }
            }
            Spawn::NearOrigin => {
                for position in positions.iter_mut().step_by(2) {
                    *position = Vec2::new(rng.next_f32() * 300.0, rng.next_f32() * 300.0);
                }
            }
        }
        let particles = Particles::new(
            positions,
            uniform.velocities().to_vec(),
            uniform.colours().to_vec(),
        )
        .unwrap();
        (world, rules, particles)
    }
}

const fn case(
    name: &'static str,
    (width, height): (f32, f32),
    radius: f32,
    class: Class,
    cells_97: (usize, usize),
    cells_300: (usize, usize),
) -> Case {
    Case {
        name,
        width,
        height,
        radius,
        spawn: Spawn::Uniform,
        speed_scale: 1.0,
        class,
        cells_97,
        cells_300,
        interacts: true,
    }
}

/// Ordinary grid.
const GENERAL: Case = case("general", (500.0, 400.0), 75.0, Class::Grid, (6, 5), (6, 5));

/// 900 is exactly 12 radii, so the margin gives 11 rows at 300 particles. At 97 the cell
/// budget makes the cells wider than the radius.
const APP_DEFAULT: Case = case(
    "app default",
    (1600.0, 900.0),
    75.0,
    Class::Grid,
    (13, 7),
    (21, 11),
);

/// 3 x 3: the nine cells around a particle are the whole world.
const MINIMUM_GRID: Case = case(
    "minimum grid",
    (226.0, 226.0),
    75.0,
    Class::Grid,
    (3, 3),
    (3, 3),
);

/// Exactly three radii: the margin tips each axis under 3 cells, forcing the fallback.
const EXACT_THREE_RADII: Case = case(
    "exact three radii",
    (225.0, 225.0),
    75.0,
    Class::Fallback,
    (1, 1),
    (1, 1),
);

/// Two cells would fit on each axis; a grid that used them would visit a neighbour twice.
const TWO_CELLS_WOULD_FIT: Case = case(
    "two cells would fit",
    (200.0, 200.0),
    75.0,
    Class::Fallback,
    (1, 1),
    (1, 1),
);

const RADIUS_OVER_THE_WORLD: Case = case(
    "radius over the world",
    (50.0, 50.0),
    75.0,
    Class::Fallback,
    (1, 1),
    (1, 1),
);

const WIDE_STRIP: Case = case(
    "wide strip",
    (2000.0, 100.0),
    75.0,
    Class::WideStrip,
    (26, 1),
    (26, 1),
);

const TALL_STRIP: Case = case(
    "tall strip",
    (100.0, 2000.0),
    75.0,
    Class::TallStrip,
    (1, 26),
    (1, 26),
);

/// An axis with exactly 3 cells next to a long one.
const THREE_BY_MANY: Case = case(
    "three by many",
    (300.0, 2000.0),
    75.0,
    Class::Grid,
    (3, 25),
    (3, 26),
);

/// Cells far wider than the radius, because the budget is one cell per particle. A uniform
/// spawn this sparse has about one near pair, so the particles start in pairs.
const BUDGET_LIMITED: Case = Case {
    spawn: Spawn::Paired,
    ..case(
        "budget-limited",
        (1000.0, 1000.0),
        3.0,
        Class::Grid,
        (9, 9),
        (17, 17),
    )
};

/// The cap on cell count. Away from the origin `f32` positions are about 1e23 apart, so half
/// the particles start near the origin, where they can be within a radius of each other.
const HUGE_WORLD: Case = Case {
    spawn: Spawn::NearOrigin,
    ..case(
        "huge world",
        (1e30, 1e30),
        75.0,
        Class::Grid,
        (9, 9),
        (17, 17),
    )
};

/// Small-scale floats. Speeds are scaled down with the world so particles move a fraction of
/// a radius per step, as they do in the general case.
const TINY_WORLD: Case = Case {
    speed_scale: 1e-4 / 75.0,
    ..case(
        "tiny world",
        (1e-3, 1e-3),
        1e-4,
        Class::Grid,
        (9, 9),
        (9, 9),
    )
};

/// Nothing interacts, and the grid is as fine as the budget allows.
const ZERO_RADIUS: Case = Case {
    interacts: false,
    ..case(
        "zero radius",
        (500.0, 400.0),
        0.0,
        Class::Grid,
        (11, 8),
        (19, 15),
    )
};

const MAXIMUM_RADIUS: Case = case(
    "maximum radius",
    (500.0, 400.0),
    f32::MAX,
    Class::Fallback,
    (1, 1),
    (1, 1),
);

const CASES: [Case; 14] = [
    GENERAL,
    APP_DEFAULT,
    MINIMUM_GRID,
    EXACT_THREE_RADII,
    TWO_CELLS_WOULD_FIT,
    RADIUS_OVER_THE_WORLD,
    WIDE_STRIP,
    TALL_STRIP,
    THREE_BY_MANY,
    BUDGET_LIMITED,
    HUGE_WORLD,
    TINY_WORLD,
    ZERO_RADIUS,
    MAXIMUM_RADIUS,
];

// ----- helpers -----

/// Every float of the state as raw bits, so `-0.0` and `0.0` (and any NaN) compare as
/// different rather than by float rules.
fn bits<N: NeighbourSearch>(sim: &Simulation<N>) -> Vec<u32> {
    let p = sim.particles();
    p.positions()
        .iter()
        .chain(p.velocities())
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .collect()
}

fn assert_same_state<A: NeighbourSearch, B: NeighbourSearch>(
    a: &Simulation<A>,
    b: &Simulation<B>,
    label: &str,
) {
    assert_eq!(a.step_count(), b.step_count(), "{label}");
    assert_eq!(a.particles().colours(), b.particles().colours(), "{label}");
    assert_eq!(
        bits(a),
        bits(b),
        "{label}: state differs at step {}",
        a.step_count()
    );
}

/// The layout a `SpatialGrid` takes for this simulation's world, particles and radius.
fn layout_of<N: NeighbourSearch>(sim: &Simulation<N>) -> (usize, usize) {
    let mut probe = SpatialGrid::new();
    probe.prepare(
        sim.world(),
        sim.particles().positions(),
        sim.rules().params().r_attract,
    );
    probe.cells()
}

fn any_moving<N: NeighbourSearch>(sim: &Simulation<N>) -> bool {
    sim.particles()
        .velocities()
        .iter()
        .any(|v| *v != Vec2::ZERO)
}

/// A grid simulation and its all-pairs twin from identical inputs.
fn twins(
    world: World,
    rules: RuleSet,
    particles: Particles,
) -> (Simulation<SpatialGrid>, Simulation<AllPairs>) {
    let grid = Simulation::with_search(
        world,
        rules.clone(),
        particles.clone(),
        DT,
        SpatialGrid::new(),
    )
    .unwrap();
    let oracle = Simulation::with_search(world, rules, particles, DT, AllPairs::default()).unwrap();
    (grid, oracle)
}

/// Steps both, asserting bit-equal state after every step.
fn step_together(
    grid: &mut Simulation<SpatialGrid>,
    oracle: &mut Simulation<AllPairs>,
    steps: usize,
    label: &str,
) {
    assert_same_state(grid, oracle, label);
    for _ in 0..steps {
        grid.step();
        oracle.step();
        assert_same_state(grid, oracle, label);
    }
}

/// One table case: every count, every seed, `STEPS` steps.
fn run_differential(case: &Case) {
    for count in COUNTS {
        for seed in SEEDS {
            let label = format!("{}, {count} particles, seed {seed}", case.name);
            let (world, rules, particles) = case.spawn(count, seed);
            let start = particles.clone();
            let (mut grid, mut oracle) = twins(world, rules, particles);

            if let Some(expected) = case.expected_cells(count) {
                let cells = layout_of(&grid);
                assert!(case.class.holds(cells), "{label}: layout {cells:?}");
                assert_eq!(cells, expected, "{label}");
            }

            step_together(&mut grid, &mut oracle, STEPS, &label);
            assert_eq!(grid.step_count(), STEPS as u64, "{label}");

            if LAYOUT_COUNTS.contains(&count) {
                // The layout depends on sizes only, so it held for the whole run.
                assert_eq!(Some(layout_of(&grid)), case.expected_cells(count));
                if case.interacts {
                    assert!(any_moving(&grid), "{label}: nothing moved");
                } else {
                    assert_eq!(grid.particles(), &start, "{label}: something moved");
                }
            }
        }
    }
}

fn candidates(grid: &SpatialGrid, i: usize) -> Vec<usize> {
    let mut seen = Vec::new();
    grid.for_each_candidate(i, |j| seen.push(j));
    seen
}

/// The distance the step computes for a pair, in `f64` as the step does, so "near" means the
/// same thing here as there.
fn step_distance(world: &World, a: Vec2, b: Vec2) -> f32 {
    let dv = world.delta(a, b);
    let (dx, dy) = (dv.x as f64, dv.y as f64);
    (dx * dx + dy * dy).sqrt() as f32
}

/// The whole contract for a prepared grid. Returns the number of ordered near pairs, so a
/// test can show it was not vacuous.
fn assert_contract(
    grid: &SpatialGrid,
    world: &World,
    positions: &[Vec2],
    radius: f32,
    label: &str,
) -> usize {
    let len = positions.len();
    let mut near = 0;
    for i in 0..len {
        let seen = candidates(grid, i);
        assert!(
            seen.windows(2).all(|pair| pair[0] < pair[1]),
            "{label}: candidates of {i} are not strictly ascending: {seen:?}"
        );
        assert!(
            seen.iter().all(|&j| j < len),
            "{label}: candidate of {i} out of range: {seen:?}"
        );
        assert!(
            !seen.contains(&i),
            "{label}: particle {i} was offered itself"
        );
        for j in 0..len {
            if j != i && step_distance(world, positions[i], positions[j]) < radius {
                near += 1;
                assert!(
                    seen.binary_search(&j).is_ok(),
                    "{label}: {j} is within {radius} of {i} but was not offered; cells {:?}",
                    grid.cells()
                );
            }
        }
    }
    near
}

/// Particles within 50 of the world's corner on each axis, a quarter in each quadrant around
/// it, so every particle is within one radius (75) of the corner seam.
fn corner_cluster(world: &World, count: usize, seed: u64) -> Vec<Vec2> {
    let mut rng = Rng::new(seed);
    (0..count)
        .map(|k| {
            let (dx, dy) = (rng.next_f32() * 50.0, rng.next_f32() * 50.0);
            let x = if k % 2 == 0 { dx } else { world.width() - dx };
            let y = if k % 4 < 2 { dy } else { world.height() - dy };
            world.wrap(Vec2::new(x, y))
        })
        .collect()
}

fn random_colours(count: usize, rng: &mut Rng) -> Vec<u8> {
    (0..count)
        .map(|_| rng.next_below(COLOURS as u32) as u8)
        .collect()
}

// ----- contract tests (design 3.2) -----

#[test]
fn every_shape_offers_ordered_and_complete_candidates() {
    for case in &CASES {
        for count in LAYOUT_COUNTS {
            for seed in SEEDS {
                let label = format!("{}, {count} particles, seed {seed}", case.name);
                let (world, _, particles) = case.spawn(count, seed);
                // What a simulation would hand to `prepare`: positions inside the world.
                let positions: Vec<Vec2> = particles
                    .positions()
                    .iter()
                    .map(|p| world.wrap(*p))
                    .collect();

                let mut grid = SpatialGrid::new();
                grid.prepare(&world, &positions, case.radius);
                let cells = grid.cells();
                assert!(case.class.holds(cells), "{label}: layout {cells:?}");
                assert_eq!(Some(cells), case.expected_cells(count), "{label}");

                let near = assert_contract(&grid, &world, &positions, case.radius, &label);
                if case.interacts {
                    assert!(near > 0, "{label}: no pair is within the radius");
                } else {
                    assert_eq!(near, 0, "{label}");
                }
            }
        }
    }
}

#[test]
fn every_shape_keeps_the_contract_at_small_counts() {
    // No layout is intended at these counts (most are 1 x 1); the contract holds regardless.
    for case in &CASES {
        for count in [0, 1, 2, 3, 10] {
            for seed in SEEDS {
                let label = format!("{}, {count} particles, seed {seed}", case.name);
                let (world, _, particles) = case.spawn(count, seed);
                let positions = particles.positions();
                let mut grid = SpatialGrid::new();
                grid.prepare(&world, positions, case.radius);
                assert_contract(&grid, &world, positions, case.radius, &label);
            }
        }
    }
}

#[test]
fn every_near_pair_across_the_corner_seam_is_offered() {
    let world = GENERAL.world();
    let mut total_crossing = 0;
    for seed in SEEDS {
        let positions = corner_cluster(&world, 200, seed);
        let mut grid = SpatialGrid::new();
        grid.prepare(&world, &positions, 75.0);
        assert_eq!(grid.cells(), (6, 5));

        let near = assert_contract(&grid, &world, &positions, 75.0, "corner seam");
        // Pairs whose shortest path wraps on at least one axis.
        let mut crossing = 0;
        for (i, a) in positions.iter().enumerate() {
            for (j, b) in positions.iter().enumerate() {
                let wraps = (a.x - b.x).abs() > 250.0 || (a.y - b.y).abs() > 200.0;
                if i != j && wraps && step_distance(&world, *a, *b) < 75.0 {
                    crossing += 1;
                }
            }
        }
        // Three quarters of all pairs sit in different quadrants.
        assert!(near > 200 * 150, "seed {seed}: only {near} near pairs");
        assert!(
            crossing * 2 > near,
            "seed {seed}: only {crossing} of {near} near pairs cross a seam"
        );
        total_crossing += crossing;
    }
    assert!(total_crossing > 4 * 200 * 100);
}

// ----- differential tests (design 3.3), one per row of the table -----

#[test]
fn general_matches_all_pairs() {
    run_differential(&GENERAL);
}

#[test]
fn app_default_matches_all_pairs() {
    run_differential(&APP_DEFAULT);
}

#[test]
fn minimum_grid_matches_all_pairs() {
    run_differential(&MINIMUM_GRID);
}

#[test]
fn exact_three_radii_matches_all_pairs() {
    run_differential(&EXACT_THREE_RADII);
}

#[test]
fn two_cells_would_fit_matches_all_pairs() {
    run_differential(&TWO_CELLS_WOULD_FIT);
}

#[test]
fn radius_over_the_world_matches_all_pairs() {
    run_differential(&RADIUS_OVER_THE_WORLD);
}

#[test]
fn wide_strip_matches_all_pairs() {
    run_differential(&WIDE_STRIP);
}

#[test]
fn tall_strip_matches_all_pairs() {
    run_differential(&TALL_STRIP);
}

#[test]
fn three_by_many_matches_all_pairs() {
    run_differential(&THREE_BY_MANY);
}

#[test]
fn budget_limited_matches_all_pairs() {
    run_differential(&BUDGET_LIMITED);
}

#[test]
fn huge_world_matches_all_pairs() {
    run_differential(&HUGE_WORLD);
}

#[test]
fn tiny_world_matches_all_pairs() {
    run_differential(&TINY_WORLD);
}

#[test]
fn zero_radius_matches_all_pairs() {
    run_differential(&ZERO_RADIUS);
}

#[test]
fn maximum_radius_matches_all_pairs() {
    run_differential(&MAXIMUM_RADIUS);
}

#[test]
fn the_table_has_every_design_case_once() {
    let mut names: Vec<&str> = CASES.iter().map(|case| case.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 14);
    // Every layout class is exercised by at least one case.
    for class in [
        Class::Grid,
        Class::WideStrip,
        Class::TallStrip,
        Class::Fallback,
    ] {
        assert!(CASES.iter().any(|case| case.class == class), "{class:?}");
    }
}

// ----- differential tests beyond the table -----

#[test]
fn long_run_matches_all_pairs() {
    let (world, rules, particles) = GENERAL.spawn(300, 7);
    let (mut grid, mut oracle) = twins(world, rules, particles);
    assert_eq!(layout_of(&grid), (6, 5));
    let start = bits(&grid);
    step_together(&mut grid, &mut oracle, 1500, "long run");
    assert_eq!(grid.step_count(), 1500);
    assert_ne!(bits(&grid), start);
    let moving = grid
        .particles()
        .velocities()
        .iter()
        .filter(|v| **v != Vec2::ZERO)
        .count();
    assert!(moving > 250, "only {moving} of 300 particles are moving");
}

#[test]
fn corner_seam_cluster_matches_all_pairs() {
    let world = GENERAL.world();
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        let rules = RuleSet::random(COLOURS, GENERAL.params(), &mut rng).unwrap();
        let positions = corner_cluster(&world, 200, seed);
        let colours = random_colours(200, &mut rng);
        let particles = Particles::new(positions, vec![Vec2::ZERO; 200], colours).unwrap();
        let (mut grid, mut oracle) = twins(world, rules, particles);
        assert_eq!(layout_of(&grid), (6, 5));
        step_together(
            &mut grid,
            &mut oracle,
            STEPS,
            &format!("corner, seed {seed}"),
        );
        assert!(any_moving(&grid), "seed {seed}: nothing moved");
    }
}

#[test]
fn all_particles_at_one_point_at_rest_match_all_pairs() {
    // A pair at distance zero exerts no force, so nothing ever moves; the grid still has to
    // merge one crowded cell with eight empty ones every step.
    let world = GENERAL.world();
    let mut rng = Rng::new(21);
    let rules = RuleSet::random(COLOURS, GENERAL.params(), &mut rng).unwrap();
    let point = Vec2::new(250.0, 200.0);
    let colours = random_colours(300, &mut rng);
    let particles = Particles::new(vec![point; 300], vec![Vec2::ZERO; 300], colours).unwrap();
    let (mut grid, mut oracle) = twins(world, rules, particles.clone());
    assert_eq!(layout_of(&grid), (6, 5));
    step_together(&mut grid, &mut oracle, STEPS, "one point at rest");
    assert_eq!(grid.particles(), &particles);
}

#[test]
fn all_particles_leaving_one_point_match_all_pairs() {
    // The same pile, but each particle has its own velocity, so after one step they are
    // distinct, all in one cell, and all interacting.
    let world = GENERAL.world();
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        let rules = RuleSet::random(COLOURS, GENERAL.params(), &mut rng).unwrap();
        let velocities: Vec<Vec2> = (0..300)
            .map(|_| Vec2::new(rng.next_f32() * 100.0 - 50.0, rng.next_f32() * 100.0 - 50.0))
            .collect();
        let colours = random_colours(300, &mut rng);
        let particles =
            Particles::new(vec![Vec2::new(250.0, 200.0); 300], velocities, colours).unwrap();
        let (mut grid, mut oracle) = twins(world, rules, particles);
        assert_eq!(layout_of(&grid), (6, 5));

        // One step with no forces: every velocity is only damped.
        let damp = (-(GENERAL.params().friction * DT)).exp();
        let before = grid.particles().velocities().to_vec();
        step_together(&mut grid, &mut oracle, 1, "one point, first step");
        for (after, before) in grid.particles().velocities().iter().zip(&before) {
            assert!((after.x - before.x * damp).abs() <= before.x.abs() * 1e-5);
        }

        step_together(
            &mut grid,
            &mut oracle,
            STEPS,
            &format!("one point, seed {seed}"),
        );
        // Forces have acted: the speeds are no longer the damped starting speeds.
        let decayed = (-(GENERAL.params().friction * DT) * (STEPS as f32 + 1.0)).exp();
        let changed = grid
            .particles()
            .velocities()
            .iter()
            .zip(&before)
            .filter(|(after, before)| (after.x - before.x * decayed).abs() > 1.0)
            .count();
        assert!(changed > 150, "only {changed} of 300 felt a force");
    }
}

#[test]
fn all_particles_in_one_cell_match_all_pairs() {
    // 500 x 400 with radius 75 is 6 x 5 cells of 83.3 x 80; this square is inside the cell
    // at column 2, row 2.
    let world = GENERAL.world();
    let (cell_w, cell_h) = (500.0 / 6.0, 400.0 / 5.0);
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        let rules = RuleSet::random(COLOURS, GENERAL.params(), &mut rng).unwrap();
        let positions: Vec<Vec2> = (0..300)
            .map(|_| Vec2::new(170.0 + rng.next_f32() * 70.0, 165.0 + rng.next_f32() * 70.0))
            .collect();
        assert!(positions.iter().all(|p| {
            p.x > 2.0 * cell_w && p.x < 3.0 * cell_w && p.y > 2.0 * cell_h && p.y < 3.0 * cell_h
        }));
        let colours = random_colours(300, &mut rng);
        let particles = Particles::new(positions, vec![Vec2::ZERO; 300], colours).unwrap();
        let (mut grid, mut oracle) = twins(world, rules, particles);
        assert_eq!(layout_of(&grid), (6, 5));
        step_together(
            &mut grid,
            &mut oracle,
            STEPS,
            &format!("one cell, seed {seed}"),
        );
        assert!(any_moving(&grid), "seed {seed}: nothing moved");
    }
}

// ----- conversions (design 07, section 8) -----

/// Steps per conversion case.
const CONVERSION_STEPS: usize = 500;

fn conversion(by: usize, from: usize, to: usize, probability: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain: 0.0,
    }
}

/// `rules` with a three-colour cycle added: 0 converts 1, 1 converts 2 and 2 converts 0, each
/// into its own colour. Colours 3 and up are in no rule.
fn with_cycle(rules: &RuleSet, radius: f32, probability: f32) -> RuleSet {
    let cycle = ConversionSet::new(
        radius,
        vec![
            conversion(0, 1, 0, probability),
            conversion(1, 2, 1, probability),
            conversion(2, 0, 2, probability),
        ],
    )
    .unwrap();
    rules.with_conversions(Some(cycle)).unwrap()
}

/// [`twins`] with the same chance seed on both. Without it both would have chance seed 0,
/// which also agrees; a seed that is not the default shows the seed reaches both searches.
fn twins_with_chance_seed(
    world: World,
    rules: RuleSet,
    particles: Particles,
    chance_seed: u64,
) -> (Simulation<SpatialGrid>, Simulation<AllPairs>) {
    let (grid, oracle) = twins(world, rules, particles);
    let pair = (
        grid.with_chance_seed(chance_seed),
        oracle.with_chance_seed(chance_seed),
    );
    assert_eq!(pair.0.chance_seed(), chance_seed);
    assert_eq!(pair.1.chance_seed(), chance_seed);
    pair
}

/// Steps the twins together and returns how many steps changed at least one colour.
fn step_together_counting_changes(
    grid: &mut Simulation<SpatialGrid>,
    oracle: &mut Simulation<AllPairs>,
    steps: usize,
    label: &str,
) -> usize {
    assert_same_state(grid, oracle, label);
    let mut changed = 0;
    for _ in 0..steps {
        let before = grid.particles().colours().to_vec();
        grid.step();
        oracle.step();
        assert_same_state(grid, oracle, label);
        if grid.particles().colours() != before.as_slice() {
            changed += 1;
        }
    }
    changed
}

#[test]
fn a_three_colour_cycle_matches_all_pairs_at_each_probability() {
    for seed in SEEDS {
        for probability in [1.0, 0.3, 0.0] {
            let label = format!("cycle, seed {seed}, probability {probability}");
            let (world, rules, particles) = GENERAL.spawn(300, seed);
            let rules = with_cycle(&rules, 25.0, probability);
            let start = particles.colours().to_vec();
            let (mut grid, mut oracle) =
                twins_with_chance_seed(world, rules, particles, seed.wrapping_mul(31) + 5);
            assert_eq!(layout_of(&grid), (6, 5), "{label}");

            let changed =
                step_together_counting_changes(&mut grid, &mut oracle, CONVERSION_STEPS, &label);
            assert_eq!(grid.step_count(), CONVERSION_STEPS as u64, "{label}");
            assert_eq!(grid.particles().len(), 300, "{label}");
            if probability == 0.0 {
                assert_eq!(changed, 0, "{label}: a disabled rule converted");
                assert_eq!(grid.particles().colours(), start.as_slice(), "{label}");
            } else {
                // Otherwise the comparison would be of two runs in which nothing converts.
                assert!(changed >= 10, "{label}: colours changed in {changed} steps");
            }
        }
    }
}

#[test]
fn conversions_match_all_pairs_in_every_layout_class() {
    // The strips and the fallback visit candidates through other code paths than the grid.
    for case in [
        &GENERAL,
        &WIDE_STRIP,
        &TALL_STRIP,
        &TINY_WORLD,
        &MINIMUM_GRID,
    ] {
        let seed = 3;
        let label = format!("{} with a cycle", case.name);
        let (world, rules, particles) = case.spawn(97, seed);
        let radius = rules.params().r_attract * 0.5;
        let rules = with_cycle(&rules, radius, 0.3);
        let (mut grid, mut oracle) = twins_with_chance_seed(world, rules, particles, 11);
        step_together_counting_changes(&mut grid, &mut oracle, 200, &label);
    }
}

#[test]
fn a_contact_radius_at_the_search_radius_matches_all_pairs() {
    // The largest contact radius a rule set allows is the radius the search is prepared
    // with, so a converter can sit anywhere the grid offers candidates from. Also a rule
    // whose `by` equals its `from`, and a rule that feeds a colour outside the cycle.
    for seed in SEEDS {
        let label = format!("contact at r_attract, seed {seed}");
        let (world, rules, particles) = GENERAL.spawn(300, seed);
        let r_attract = rules.params().r_attract;
        let set = ConversionSet::new(
            r_attract,
            vec![
                conversion(0, 1, 0, 0.02),
                conversion(1, 2, 1, 0.02),
                conversion(2, 0, 2, 0.02),
                conversion(4, 4, 5, 0.01),
                conversion(3, 5, 4, 0.05),
            ],
        )
        .unwrap();
        let rules = rules.with_conversions(Some(set)).unwrap();
        let (mut grid, mut oracle) = twins_with_chance_seed(world, rules, particles, seed);
        let changed =
            step_together_counting_changes(&mut grid, &mut oracle, CONVERSION_STEPS, &label);
        assert!(changed >= 10, "{label}: colours changed in {changed} steps");
        let counts = colour_counts(grid.particles(), COLOURS);
        assert_eq!(counts.iter().sum::<u32>(), 300, "{label}");
    }
}

#[test]
fn coincident_particles_with_conversions_match_all_pairs() {
    // Every pair is at distance 0 at the start: in contact, and without a force.
    let world = GENERAL.world();
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        let rules = RuleSet::random(COLOURS, GENERAL.params(), &mut rng).unwrap();
        let rules = with_cycle(&rules, 10.0, 0.3);
        let colours = random_colours(60, &mut rng);
        let particles = Particles::new(
            vec![Vec2::new(250.0, 200.0); 60],
            vec![Vec2::ZERO; 60],
            colours,
        )
        .unwrap();
        let (mut grid, mut oracle) = twins_with_chance_seed(world, rules, particles, seed);
        let changed = step_together_counting_changes(
            &mut grid,
            &mut oracle,
            100,
            &format!("coincident with a cycle, seed {seed}"),
        );
        assert!(changed >= 1, "seed {seed}: nothing converted");
    }
}
