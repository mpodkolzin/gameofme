//! Tests added by the verifier of milestone 3 (the spatial grid). Public API only.
//!
//! They follow section 5 of `docs/design/03-spatial-hash.md`: attempts to break the grid that
//! the implementer's own tests do not make. Nothing here pins an exact layout unless the
//! layout is the point of the test, so a change to the cell-size margin is judged by whether a
//! neighbour goes missing and not by whether a cell count moved.

use gameofme_sim::{
    AllPairs, NeighbourSearch, Params, Particles, Rng, RuleSet, Simulation, SpatialGrid, Vec2,
    World,
};

const DT: f32 = 1.0 / 60.0;

// ----- helpers -----

fn candidates(grid: &SpatialGrid, i: usize) -> Vec<usize> {
    let mut seen = Vec::new();
    grid.for_each_candidate(i, |j| seen.push(j));
    seen
}

fn prepared(world: &World, positions: &[Vec2], radius: f32) -> SpatialGrid {
    let mut grid = SpatialGrid::new();
    grid.prepare(world, positions, radius);
    grid
}

/// The distance the step computes for a pair: `World::delta` in `f32`, the length in `f64`.
fn step_distance(world: &World, a: Vec2, b: Vec2) -> f32 {
    let dv = world.delta(a, b);
    let (dx, dy) = (dv.x as f64, dv.y as f64);
    (dx * dx + dy * dy).sqrt() as f32
}

/// Moves a non-negative `x` by `steps` representable values, stopping at zero.
fn nudge(x: f32, steps: i32) -> f32 {
    let mut bits = x.to_bits() as i64 + steps as i64;
    if bits < 0 {
        bits = 0;
    }
    f32::from_bits(bits as u32)
}

fn log_uniform(rng: &mut Rng, low: f32, high: f32) -> f32 {
    (low.ln() + rng.next_f32() * (high.ln() - low.ln())).exp()
}

/// Strictly ascending, in range, never `i`.
fn assert_ordered(seen: &[usize], i: usize, len: usize, label: &str) {
    assert!(
        seen.windows(2).all(|pair| pair[0] < pair[1]),
        "{label}: candidates of {i} are not strictly ascending"
    );
    assert!(
        seen.iter().all(|&j| j < len),
        "{label}: a candidate of {i} is out of range"
    );
    assert!(
        !seen.contains(&i),
        "{label}: particle {i} was offered itself"
    );
}

/// The whole contract against a brute-force search. Returns the number of ordered pairs
/// within the radius and the number of those within one part in 100,000 of it.
fn assert_contract(
    grid: &SpatialGrid,
    world: &World,
    positions: &[Vec2],
    radius: f32,
    label: &str,
) -> (usize, usize) {
    let len = positions.len();
    let (mut near, mut grazing) = (0, 0);
    for i in 0..len {
        let seen = candidates(grid, i);
        assert_ordered(&seen, i, len, label);
        for j in 0..len {
            if j == i {
                continue;
            }
            let d = step_distance(world, positions[i], positions[j]);
            if d < radius {
                near += 1;
                if d >= radius * (1.0 - 1e-5) {
                    grazing += 1;
                }
                assert!(
                    seen.binary_search(&j).is_ok(),
                    "{label}: {j} at {:?} is {d} from {i} at {:?}, inside the radius {radius}, \
                     but was not offered; cells {:?}, world {} x {}",
                    positions[j],
                    positions[i],
                    grid.cells(),
                    world.width(),
                    world.height()
                );
            }
        }
    }
    (near, grazing)
}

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
    assert!(
        bits(a) == bits(b),
        "{label}: grid and all-pairs states differ at step {}",
        a.step_count()
    );
}

fn params_with_radius(radius: f32) -> Params {
    Params {
        r_repel: radius / 3.0,
        r_peak: radius / 3.0 * 2.0,
        r_attract: radius,
        ..Params::default()
    }
}

// ----- the exact-fit failure (design 5, second bullet) -----

/// Coordinates on and around cell boundaries of one axis, with partners one radius away give
/// or take a few representable values. `cells` is the cell count the grid uses on the axis.
/// Both the grid's own boundaries (`k * size / cells`) and the exact-fit ones (`k * radius`)
/// are covered. Values may lie outside the world; the caller wraps them.
fn boundary_family(size: f32, cells: usize, radius: f32, k: usize) -> Vec<f32> {
    let mut out = Vec::new();
    let own = (k as f64 * size as f64 / cells as f64) as f32;
    for base in [k as f32 * radius, own] {
        for step in -2..=2 {
            let v = nudge(base, step);
            out.push(v);
            for reach_step in -3..=1 {
                let reach = nudge(radius, reach_step);
                out.push(v + reach);
                out.push(v - reach);
            }
        }
    }
    out
}

/// Positions built to defeat a grid whose cells are exactly one radius wide: lines of
/// particles along each axis that sit on cell boundaries and one representable value either
/// side, each with partners a hair under one radius away, including across the wrap seam.
/// Padded with a uniform scatter up to `count`.
fn adversarial_positions(world: &World, radius: f32, count: usize, seed: u64) -> Vec<Vec2> {
    let mut rng = Rng::new(seed);
    let (w, h) = (world.width(), world.height());
    let uniform = |rng: &mut Rng| world.wrap(Vec2::new(rng.next_f32() * w, rng.next_f32() * h));

    // The layout depends on sizes only, so a scatter of the same length shows the cell counts.
    let scatter: Vec<Vec2> = (0..count).map(|_| uniform(&mut rng)).collect();
    let (nx, ny) = prepared(world, &scatter, radius).cells();

    let ks = |n: usize| [0, 1, 2, n / 2, n.saturating_sub(1), n];
    let mut positions = Vec::new();
    for k in ks(nx) {
        for fixed in [0.0, nudge(h, -1), rng.next_f32() * h] {
            for x in boundary_family(w, nx, radius, k) {
                positions.push(world.wrap(Vec2::new(x, fixed)));
            }
        }
    }
    for k in ks(ny) {
        for fixed in [0.0, nudge(w, -1), rng.next_f32() * w] {
            for y in boundary_family(h, ny, radius, k) {
                positions.push(world.wrap(Vec2::new(fixed, y)));
            }
        }
    }
    assert!(
        positions.len() <= count,
        "{} structured positions do not fit in {count}",
        positions.len()
    );
    while positions.len() < count {
        positions.push(uniform(&mut rng));
    }
    positions
}

/// World size, radius, and the fewest cells expected on each axis.
type ExactMultiple = ((f32, f32), f32, (usize, usize));

/// Worlds that are exact multiples of the radius, where a cell of exactly one radius would
/// fit. The margin makes the real cells slightly wider; either way no pair inside the radius
/// may be missed. (world, radius, the fewest cells expected per axis.)
const EXACT_MULTIPLES: [ExactMultiple; 7] = [
    // 4096 radii wide: the largest cell count on an axis, where `f32` positions are coarsest.
    ((307_200.0, 80.0), 75.0, (4000, 1)),
    ((80.0, 307_200.0), 75.0, (1, 4000)),
    ((300.0, 300.0), 75.0, (3, 3)),
    ((900.0, 600.0), 75.0, (11, 7)),
    // Powers of two: every boundary and every cell width is exact in binary.
    ((1024.0, 1024.0), 64.0, (15, 15)),
    ((2048.0, 1024.0), 32.0, (60, 30)),
    // A radius with no short binary expansion.
    ((3.0, 2.1), 0.1, (29, 20)),
];

#[test]
fn exact_multiple_worlds_miss_no_neighbour_at_cell_boundaries() {
    for ((width, height), radius, (min_nx, min_ny)) in EXACT_MULTIPLES {
        let world = World::new(width, height).unwrap();
        for seed in [11, 12] {
            let label = format!("{width} x {height}, radius {radius}, seed {seed}");
            let positions = adversarial_positions(&world, radius, 5000, seed);
            let grid = prepared(&world, &positions, radius);
            let (nx, ny) = grid.cells();
            assert!(nx >= min_nx && ny >= min_ny, "{label}: only {nx} x {ny}");

            let (near, grazing) = assert_contract(&grid, &world, &positions, radius, &label);
            assert!(near > 1000, "{label}: only {near} near pairs");
            // The point of the placement: many pairs a hair inside the radius.
            assert!(grazing > 200, "{label}: only {grazing} grazing pairs");
        }
    }
}

/// The same placement through the real step, where a missed neighbour changes the state.
#[test]
fn exact_multiple_worlds_match_the_oracle_from_adversarial_positions() {
    for ((width, height), radius, _) in EXACT_MULTIPLES {
        let world = World::new(width, height).unwrap();
        let label = format!("{width} x {height}, radius {radius}");
        let mut rng = Rng::new(31);
        let positions = adversarial_positions(&world, radius, 5000, 13);
        let colours: Vec<u8> = (0..positions.len())
            .map(|_| rng.next_below(6) as u8)
            .collect();
        let rules = RuleSet::random(6, params_with_radius(radius), &mut rng).unwrap();
        let particles = Particles::new(positions, vec![Vec2::ZERO; 5000], colours).unwrap();

        let mut grid: Simulation<SpatialGrid> =
            Simulation::new(world, rules.clone(), particles.clone(), DT).unwrap();
        let mut oracle: Simulation<AllPairs> =
            Simulation::with_search(world, rules, particles, DT, AllPairs::default()).unwrap();
        // The first step is the one that sees the placement; the second sees it smeared.
        for _ in 0..2 {
            grid.step();
            oracle.step();
            assert_same_state(&grid, &oracle, &label);
        }
        assert!(
            grid.particles()
                .velocities()
                .iter()
                .any(|v| *v != Vec2::ZERO),
            "{label}: nothing moved"
        );
    }
}

// ----- order, duplicates and completeness over random shapes (design 5, third bullet) -----

/// A world, a radius and a particle count, biased towards the awkward ratios: axes of exactly
/// three radii, just over and just under, exact multiples, and radii larger than the world.
fn random_shape(rng: &mut Rng) -> (World, f32, usize) {
    let radius = log_uniform(rng, 1.0, 200.0);
    let axis = |rng: &mut Rng| -> f32 {
        match rng.next_below(9) {
            0 => radius * 3.0,
            1 => radius * 3.004,
            2 => radius * (rng.next_below(12) + 1) as f32,
            3 => radius * (2.0 + rng.next_f32() * 2.0),
            4 => radius * (0.05 + rng.next_f32() * 3.0),
            5 => radius * (3.0 + rng.next_f32() * 0.5),
            _ => log_uniform(rng, 20.0, 4000.0),
        }
    };
    let (width, height) = (axis(rng), axis(rng));
    let count = if rng.next_below(4) == 0 {
        2 + rng.next_below(8) as usize
    } else {
        2 + rng.next_below(300) as usize
    };
    (World::new(width, height).unwrap(), radius, count)
}

/// Uniform positions, or (one time in four) a cluster around the corner seam.
fn random_positions(world: &World, radius: f32, count: usize, rng: &mut Rng) -> Vec<Vec2> {
    let (w, h) = (world.width(), world.height());
    let corner = rng.next_below(4) == 0;
    (0..count)
        .map(|_| {
            let p = if corner {
                Vec2::new(
                    (rng.next_f32() * 2.0 - 1.0) * radius,
                    (rng.next_f32() * 2.0 - 1.0) * radius,
                )
            } else {
                Vec2::new(rng.next_f32() * w, rng.next_f32() * h)
            };
            world.wrap(p)
        })
        .collect()
}

#[test]
fn random_shapes_keep_the_contract_and_match_the_oracle() {
    let mut rng = Rng::new(0x5eed_0003);
    // How many shapes landed in each layout class, to show the sweep reached all of them.
    let (mut fallback, mut wide, mut tall, mut three, mut roomy) = (0, 0, 0, 0, 0);
    let mut stepped = 0;
    for round in 0..1200 {
        let (world, radius, count) = random_shape(&mut rng);
        let positions = random_positions(&world, radius, count, &mut rng);
        let label = format!(
            "round {round}: {} x {}, radius {radius}, {count} particles",
            world.width(),
            world.height()
        );
        let grid = prepared(&world, &positions, radius);
        let (nx, ny) = grid.cells();
        assert!(nx != 2 && ny != 2, "{label}: {nx} x {ny} cells");
        match (nx, ny) {
            (1, 1) => fallback += 1,
            (_, 1) => wide += 1,
            (1, _) => tall += 1,
            _ if nx == 3 || ny == 3 => three += 1,
            _ => roomy += 1,
        }
        assert_contract(&grid, &world, &positions, radius, &label);

        // Through the real step, which also asserts the order in debug builds.
        if round % 6 == 0 || nx == 3 || ny == 3 {
            stepped += 1;
            let colours: Vec<u8> = (0..count).map(|_| rng.next_below(6) as u8).collect();
            let rules = RuleSet::random(6, params_with_radius(radius), &mut rng).unwrap();
            let particles = Particles::new(positions, vec![Vec2::ZERO; count], colours).unwrap();
            let mut sim: Simulation<SpatialGrid> =
                Simulation::new(world, rules.clone(), particles.clone(), DT).unwrap();
            let mut oracle: Simulation<AllPairs> =
                Simulation::with_search(world, rules, particles, DT, AllPairs::default()).unwrap();
            for _ in 0..12 {
                sim.step();
                oracle.step();
                assert_same_state(&sim, &oracle, &label);
            }
        }
    }
    for (name, reached) in [
        ("fallback", fallback),
        ("wide strip", wide),
        ("tall strip", tall),
        ("an axis of exactly 3 cells", three),
        ("more than 3 cells on both axes", roomy),
    ] {
        assert!(reached >= 30, "only {reached} shapes were {name}");
    }
    assert!(stepped >= 200, "only {stepped} shapes were stepped");
}

// ----- hostile `prepare` calls (design 5, fourth bullet) -----

#[test]
fn hostile_prepare_calls_neither_panic_nor_break_the_order() {
    let radii = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        -0.0,
        0.0,
        1e-45, // subnormal
        f32::MIN_POSITIVE,
        1e-30,
        75.0,
        1e30,
        f32::MAX,
    ];
    let (big, small) = (f32::MAX / 4.0, f32::MIN_POSITIVE);
    let worlds = [
        (small, small),
        (big, big),
        (big, small),
        (small, big),
        (1600.0, 900.0),
        (1e-3, 1e-3),
        (1e30, 1e30),
        (225.0, 75.0),
    ];
    let hostile = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        -1e30,
        -f32::MAX,
        f32::MAX,
        1e30,
        -0.0,
        0.0,
        1e-45,
        f32::MIN_POSITIVE,
        74.999_99,
        75.0,
        900.0,
        1600.0,
    ];

    let mut layouts = std::collections::BTreeSet::new();
    for (width, height) in worlds {
        let world = World::new(width, height).unwrap();
        // Every hostile pair, then the same padded with in-world points to 5,000 so that a
        // fine grid is possible, and the 0, 1 and 2 position cases.
        let mut crossed = Vec::new();
        for x in hostile {
            for y in hostile {
                crossed.push(Vec2::new(x, y));
            }
        }
        let mut padded = crossed.clone();
        let mut rng = Rng::new(17);
        while padded.len() < 5000 {
            padded.push(Vec2::new(rng.next_f32() * width, rng.next_f32() * height));
        }
        let sets: [&[Vec2]; 5] = [&[], &crossed[..1], &crossed[..2], &crossed, &padded];

        for radius in radii {
            for positions in sets {
                let len = positions.len();
                let label = format!("{width} x {height}, radius {radius}, {len} positions");
                let grid = prepared(&world, positions, radius);
                let (nx, ny) = grid.cells();
                layouts.insert((nx, ny));
                // The caps of design 1.3, read through the only window the type offers.
                assert!(nx >= 1 && ny >= 1 && nx != 2 && ny != 2, "{label}");
                assert!(nx <= 4096 && ny <= 4096, "{label}: {nx} x {ny}");
                assert!(nx * ny <= len.max(4096), "{label}: {nx} x {ny}");
                if len < 2 {
                    assert_eq!((nx, ny), (1, 1), "{label}");
                }
                // Every particle of the small sets, a sample of the large one.
                let stride = if len > 300 { 53 } else { 1 };
                for i in (0..len).step_by(stride) {
                    assert_ordered(&candidates(&grid, i), i, len, &label);
                }
            }
        }
    }
    // The sweep reached the fallback, a capped strip and ordinary grids.
    assert!(layouts.contains(&(1, 1)));
    assert!(layouts.contains(&(4096, 1)) && layouts.contains(&(1, 4096)));
    assert!(layouts.iter().any(|&(nx, ny)| nx >= 3 && ny >= 3));
}

/// Design 1.3: fewer than 2 particles is the fallback, whatever the world. A long strip is
/// the shape where the cell budget alone would still give one particle several cells.
#[test]
fn fewer_than_two_particles_never_get_a_grid() {
    for (width, height) in [
        (2000.0, 100.0),
        (100.0, 2000.0),
        (1e30, 1.0),
        (500.0, 400.0),
    ] {
        let world = World::new(width, height).unwrap();
        for radius in [0.0, 1.0, 75.0] {
            let none = prepared(&world, &[], radius);
            assert_eq!(none.cells(), (1, 1), "{width} x {height}, no particles");
            assert_eq!(candidates(&none, 0), []);
            let one = prepared(&world, &[Vec2::new(1.0, 1.0)], radius);
            assert_eq!(one.cells(), (1, 1), "{width} x {height}, one particle");
            assert_eq!(candidates(&one, 0), []);
        }
    }
}

// ----- stale state (design 5, fifth bullet) -----

#[test]
fn a_reused_grid_answers_like_a_fresh_one() {
    let mut rng = Rng::new(0x57a1e);
    let mut reused = SpatialGrid::new();
    let mut grids = 0;
    let mut previous = (1, 1);
    let mut layout_changes = 0;
    for round in 0..400 {
        let (shape, radius, count) = random_shape(&mut rng);
        // Jump between scales and between very different particle counts.
        let scale = [1e-6, 1.0, 1.0, 1e6][rng.next_below(4) as usize];
        let world = World::new(shape.width() * scale, shape.height() * scale).unwrap();
        let radius = match rng.next_below(10) {
            0 => 0.0,
            1 => f32::MAX,
            _ => radius * scale,
        };
        let count = match rng.next_below(6) {
            0 => rng.next_below(4) as usize,
            1 => 600 + rng.next_below(600) as usize,
            _ => count,
        };
        let positions = random_positions(&world, radius.min(world.width()), count, &mut rng);

        reused.prepare(&world, &positions, radius);
        let fresh = prepared(&world, &positions, radius);
        let label = format!(
            "round {round}: {} x {}, radius {radius}, {count} particles",
            world.width(),
            world.height()
        );
        assert_eq!(reused.cells(), fresh.cells(), "{label}");
        for i in 0..count {
            assert!(
                candidates(&reused, i) == candidates(&fresh, i),
                "{label}: the reused grid offers particle {i} different candidates"
            );
        }
        if fresh.cells() != (1, 1) {
            grids += 1;
            // A fresh grid is only a fair reference if it is itself right.
            if count <= 300 {
                assert_contract(&fresh, &world, &positions, radius, &label);
            }
        }
        if fresh.cells() != previous {
            layout_changes += 1;
        }
        previous = fresh.cells();
    }
    assert!(grids >= 100, "only {grids} rounds used a real grid");
    assert!(
        layout_changes >= 200,
        "only {layout_changes} layout changes"
    );
}

// ----- long divergence (design 5, seventh bullet) -----

#[test]
fn long_runs_on_fresh_seeds_match_the_oracle() {
    // 700 x 500 with radius 75 and 200 particles is a 9 x 6 grid.
    let world = World::new(700.0, 500.0).unwrap();
    for seed in [9_001, 0xdead_beef] {
        let mut rng = Rng::new(seed);
        let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
        let particles = Particles::spawn_uniform(&world, 200, 6, &mut rng).unwrap();
        assert_eq!(
            prepared(&world, particles.positions(), 75.0).cells(),
            (9, 6)
        );
        let mut grid: Simulation<SpatialGrid> =
            Simulation::new(world, rules.clone(), particles.clone(), DT).unwrap();
        let mut oracle: Simulation<AllPairs> =
            Simulation::with_search(world, rules, particles, DT, AllPairs::default()).unwrap();
        let start = bits(&grid);
        for _ in 0..3000 {
            grid.step();
            oracle.step();
            assert_same_state(&grid, &oracle, &format!("seed {seed}"));
        }
        assert_ne!(bits(&grid), start, "seed {seed}: nothing moved");
    }
}

#[test]
fn long_run_with_changing_radius_and_colour_count_matches_the_oracle() {
    let world = World::new(700.0, 500.0).unwrap();
    let mut rng = Rng::new(77_003);
    // Particles use colours 0 to 2 only, so rule sets of 3 or more colours all fit them.
    let particles = Particles::spawn_uniform(&world, 200, 3, &mut rng).unwrap();
    let rules = RuleSet::random(3, Params::default(), &mut rng).unwrap();
    let mut grid: Simulation<SpatialGrid> =
        Simulation::new(world, rules.clone(), particles.clone(), DT).unwrap();
    let mut oracle: Simulation<AllPairs> =
        Simulation::with_search(world, rules, particles, DT, AllPairs::default()).unwrap();

    let radii = [75.0, 20.0, 140.0, 0.0, 300.0, 50.0, 10.0, 166.0, 167.0];
    let colour_counts = [3, 6, 4, 8, 3, 256];
    let mut layouts = std::collections::BTreeSet::new();
    let mut moved_stages = 0;
    for stage in 0..24 {
        let radius = radii[stage % radii.len()];
        let colours = colour_counts[stage % colour_counts.len()];
        // A fresh random matrix each time, so the weights change along with the size.
        let next = RuleSet::random(colours, params_with_radius(radius), &mut rng).unwrap();
        grid.set_rules(next.clone()).unwrap();
        oracle.set_rules(next).unwrap();
        layouts.insert(prepared(&world, grid.particles().positions(), radius).cells());

        let before = bits(&grid);
        for _ in 0..150 {
            grid.step();
            oracle.step();
            assert_same_state(
                &grid,
                &oracle,
                &format!("stage {stage}, radius {radius}, {colours} colours"),
            );
        }
        if bits(&grid) != before {
            moved_stages += 1;
        }
    }
    assert_eq!(grid.step_count(), 3600);
    assert!(
        moved_stages >= 20,
        "only {moved_stages} stages moved anything"
    );
    // The run crossed the fallback (radius 300), a strip (radius 167 leaves under 3 rows)
    // and several grids.
    assert!(layouts.contains(&(1, 1)), "{layouts:?}");
    assert!(
        layouts.iter().any(|&(nx, ny)| nx >= 3 && ny == 1),
        "{layouts:?}"
    );
    assert!(
        layouts
            .iter()
            .filter(|&&(nx, ny)| nx >= 3 && ny >= 3)
            .count()
            >= 3,
        "{layouts:?}"
    );
}
