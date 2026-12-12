//! Verifier checks of `measure` and `size_histogram` (milestone 4, design section 1.5).
//!
//! Everything here is recomputed independently of the code under test: the toroidal distance
//! is computed in this file from the raw coordinates (no `World::delta`), components come
//! from a breadth-first search over an all-pairs adjacency list (no grid, no union-find),
//! and every derived figure is rebuilt from the component sizes.

use gameofme_sim::{
    AllPairs, Metrics, MetricsConfig, Params, Particles, Rng, RuleSet, Simulation, Vec2, World,
    measure, size_histogram,
};

const DT: f32 = 1.0 / 60.0;

/// Shortest distance on one axis of a torus, in `f64`, from coordinates inside `[0, w)`.
fn axis_distance(a: f32, b: f32, w: f32) -> f64 {
    let direct = (a as f64 - b as f64).abs();
    let around = w as f64 - direct;
    if around < direct { around } else { direct }
}

fn squared_distance(world: &World, a: Vec2, b: Vec2) -> f64 {
    let dx = axis_distance(a.x, b.x, world.width());
    let dy = axis_distance(a.y, b.y, world.height());
    dx * dx + dy * dy
}

/// Component sizes, largest first, by an adjacency list and a breadth-first search.
///
/// The second value is true when some pair sits so close to the link radius that the `f32`
/// rounding inside `World::delta` could legitimately decide it either way; such a state is
/// not a fair comparison and the caller counts it instead of comparing.
fn independent_sizes(sim: &Simulation, link_radius: f32) -> (Vec<u32>, bool) {
    let world = sim.world();
    let positions = sim.particles().positions();
    let n = positions.len();
    let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut borderline = false;
    let positive = link_radius > 0.0;
    let link_squared = link_radius as f64 * link_radius as f64;
    let largest = world.width().max(world.height()) as f64;
    let slack = (largest / 4_194_304.0).max(8.0 * f32::from_bits(1) as f64);
    if positive {
        for i in 0..n {
            for j in (i + 1)..n {
                let squared = squared_distance(world, positions[i], positions[j]);
                if squared < link_squared {
                    neighbours[i].push(j);
                    neighbours[j].push(i);
                }
                // `World::delta` rounds a coordinate difference to `f32`, so it can be off by
                // about one unit in the last place of the largest coordinate.
                if link_squared.is_finite() && (squared.sqrt() - link_radius as f64).abs() <= slack
                {
                    borderline = true;
                }
            }
        }
    }
    let mut seen = vec![false; n];
    let mut sizes = Vec::new();
    for start in 0..n {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut queue = std::collections::VecDeque::from([start]);
        let mut size = 0u32;
        while let Some(i) = queue.pop_front() {
            size += 1;
            for &j in &neighbours[i] {
                if !seen[j] {
                    seen[j] = true;
                    queue.push_back(j);
                }
            }
        }
        sizes.push(size);
    }
    sizes.sort_unstable();
    sizes.reverse();
    (sizes, borderline)
}

/// Checks every field of `metrics` against the definitions in the design, given the
/// component sizes the caller trusts.
fn assert_matches_definitions(
    sim: &Simulation,
    config: &MetricsConfig,
    metrics: &Metrics,
    sizes: &[u32],
    context: &str,
) {
    let n = sim.particles().len();
    assert_eq!(metrics.particles, n, "{context}");
    assert_eq!(metrics.component_sizes, sizes, "{context}");

    let mut speed = 0.0f64;
    let mut energy = 0.0f64;
    for v in sim.particles().velocities() {
        let squared = v.x as f64 * v.x as f64 + v.y as f64 * v.y as f64;
        speed += squared.sqrt();
        energy += 0.5 * squared;
    }
    let (mean_speed, mean_energy) = if n == 0 {
        (0.0, 0.0)
    } else {
        (speed / n as f64, energy / n as f64)
    };
    assert_eq!(
        metrics.mean_speed.to_bits(),
        mean_speed.to_bits(),
        "{context}"
    );
    assert_eq!(
        metrics.mean_kinetic_energy.to_bits(),
        mean_energy.to_bits(),
        "{context}"
    );

    let clusters: Vec<u64> = sizes
        .iter()
        .map(|&s| s as u64)
        .filter(|&s| s as u128 >= config.min_cluster_size as u128)
        .collect();
    let clustered: u64 = clusters.iter().sum();
    let largest = sizes.iter().copied().max().unwrap_or(0);
    assert_eq!(metrics.cluster_count, clusters.len(), "{context}");
    if n == 0 {
        assert_eq!(metrics.largest_cluster_fraction, 0.0, "{context}");
        assert_eq!(metrics.clustered_fraction, 0.0, "{context}");
    } else {
        assert_eq!(
            metrics.largest_cluster_fraction,
            largest as f64 / n as f64,
            "{context}"
        );
        assert_eq!(
            metrics.clustered_fraction,
            clustered as f64 / n as f64,
            "{context}"
        );
    }
    let mean_cluster = if clusters.is_empty() {
        0.0
    } else {
        clustered as f64 / clusters.len() as f64
    };
    assert_eq!(metrics.mean_cluster_size, mean_cluster, "{context}");

    for value in [
        metrics.mean_speed,
        metrics.mean_kinetic_energy,
        metrics.largest_cluster_fraction,
        metrics.clustered_fraction,
        metrics.mean_cluster_size,
    ] {
        assert!(value.is_finite() && value >= 0.0, "{context}: {metrics:?}");
    }
    assert!(metrics.largest_cluster_fraction <= 1.0, "{context}");
    assert!(metrics.clustered_fraction <= 1.0, "{context}");
    assert_eq!(
        metrics
            .component_sizes
            .iter()
            .map(|&s| s as usize)
            .sum::<usize>(),
        n,
        "{context}"
    );
    assert!(
        metrics.component_sizes.windows(2).all(|w| w[0] >= w[1]),
        "{context}"
    );
    assert!(metrics.component_sizes.iter().all(|&s| s > 0), "{context}");
}

fn seeded(width: f32, height: f32, count: usize, steps: usize, seed: u64) -> Simulation {
    let world = World::new(width, height).unwrap();
    let mut rng = Rng::new(seed);
    let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
    let particles = Particles::spawn_uniform(&world, count, 6, &mut rng).unwrap();
    let mut sim = Simulation::new(world, rules, particles, DT).unwrap();
    for _ in 0..steps {
        sim.step();
    }
    sim
}

fn hand_built(width: f32, height: f32, positions: Vec<Vec2>, velocities: Vec<Vec2>) -> Simulation {
    let world = World::new(width, height).unwrap();
    let rules = RuleSet::new(1, vec![0.0], Params::default()).unwrap();
    let colours = vec![0; positions.len()];
    let particles = Particles::new(positions, velocities, colours).unwrap();
    Simulation::new(world, rules, particles, DT).unwrap()
}

fn shuffled(sim: &Simulation, seed: u64) -> Simulation {
    let n = sim.particles().len();
    let mut order: Vec<usize> = (0..n).collect();
    let mut rng = Rng::new(seed);
    for k in (1..n).rev() {
        order.swap(k, rng.next_below(k as u32 + 1) as usize);
    }
    let p = sim.particles();
    let particles = Particles::new(
        order.iter().map(|&k| p.positions()[k]).collect(),
        order.iter().map(|&k| p.velocities()[k]).collect(),
        order.iter().map(|&k| p.colours()[k]).collect(),
    )
    .unwrap();
    Simulation::new(*sim.world(), sim.rules().clone(), particles, DT).unwrap()
}

/// Compares `measure` against the independent clustering over world shapes, counts, step
/// counts and radii. Returns (cases compared, cases skipped as borderline, distinct results).
fn compare_over(
    worlds: &[(f32, f32)],
    counts: &[usize],
    step_counts: &[usize],
    seeds: std::ops::Range<u64>,
    fractions: &[f32],
) -> (usize, usize, usize) {
    let mut compared = 0;
    let mut skipped = 0;
    let mut distinct = std::collections::BTreeSet::new();
    for &(width, height) in worlds {
        for &count in counts {
            for &steps in step_counts {
                for seed in seeds.clone() {
                    let sim = seeded(width, height, count, steps, seed);
                    let twin = shuffled(&sim, seed + 1000);
                    let smaller = width.min(height);
                    let larger = width.max(height);
                    let mut radii: Vec<f32> = fractions.iter().map(|f| f * smaller).collect();
                    radii.extend(fractions.iter().map(|f| f * larger));
                    radii.extend([18.75, 25.0, 75.0]);
                    for link_radius in radii {
                        for min_cluster_size in [1, 2, 10] {
                            let config = MetricsConfig {
                                link_radius,
                                min_cluster_size,
                            };
                            let context = format!(
                                "world {width}x{height}, n {count}, steps {steps}, seed {seed}, \
                                 link {link_radius:e}, min {min_cluster_size}"
                            );
                            let (expected, borderline) = independent_sizes(&sim, link_radius);
                            let metrics = measure(&sim, &config);
                            if borderline {
                                skipped += 1;
                                continue;
                            }
                            assert_matches_definitions(
                                &sim, &config, &metrics, &expected, &context,
                            );
                            // Particle order must not change any integer figure.
                            let permuted = measure(&twin, &config);
                            assert_eq!(permuted.component_sizes, expected, "shuffled: {context}");
                            assert_eq!(permuted.cluster_count, metrics.cluster_count);
                            assert_eq!(permuted.clustered_fraction, metrics.clustered_fraction);
                            assert_eq!(permuted.mean_cluster_size, metrics.mean_cluster_size);
                            let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs();
                            assert!(close(permuted.mean_speed, metrics.mean_speed), "{context}");
                            assert!(
                                close(permuted.mean_kinetic_energy, metrics.mean_kinetic_energy),
                                "{context}"
                            );
                            compared += 1;
                            distinct.insert(expected);
                        }
                    }
                }
            }
        }
    }
    println!(
        "compared {compared}, skipped as borderline {skipped}, distinct {}",
        distinct.len()
    );
    (compared, skipped, distinct.len())
}

const FRACTIONS: [f32; 12] = [
    0.001, 0.01, 0.03, 0.06, 0.1, 0.2, 0.3, 0.34, 0.45, 0.5, 0.71, 1.5,
];

#[test]
fn measure_matches_an_independent_clustering_on_ordinary_worlds() {
    let (compared, skipped, distinct) = compare_over(
        &[(400.0, 300.0), (1600.0, 900.0), (97.0, 61.0)],
        &[2, 3, 17, 150, 300],
        &[0, 60, 200],
        1..7,
        &FRACTIONS,
    );
    assert!(compared > 15_000, "only {compared} cases compared");
    assert!(skipped * 100 < compared, "{skipped} borderline cases");
    assert!(distinct > 500, "only {distinct} distinct results");
}

#[test]
fn measure_matches_an_independent_clustering_on_strips() {
    let (compared, skipped, distinct) = compare_over(
        &[
            (10_000.0, 3.0),
            (3.0, 10_000.0),
            (1.0e6, 1.0e-3),
            (50.0, 2_000.0),
            (2_000.0, 76.0),
        ],
        &[2, 40, 250],
        &[0, 40],
        1..5,
        &FRACTIONS,
    );
    assert!(compared > 5_000, "only {compared} cases compared");
    assert!(skipped * 50 < compared, "{skipped} borderline cases");
    assert!(distinct > 100, "only {distinct} distinct results");
}

#[test]
fn measure_matches_an_independent_clustering_on_tiny_and_huge_worlds() {
    let huge = f32::MAX / 4.0;
    let (compared, skipped, distinct) = compare_over(
        &[
            (f32::MIN_POSITIVE, f32::MIN_POSITIVE),
            (1.0e-30, 1.0e-30),
            (1.0e-3, 2.0e-3),
            (1.0, 1.0),
            (huge, huge),
            (huge, 1.0),
            (1.0e30, 1.0e20),
        ],
        &[2, 30, 200],
        &[0, 5],
        1..5,
        &FRACTIONS,
    );
    assert!(compared > 4_000, "only {compared} cases compared");
    assert!(skipped * 5 < compared, "{skipped} borderline cases");
    assert!(distinct > 50, "only {distinct} distinct results");
}

#[test]
fn all_particles_at_one_point_are_one_component_under_any_positive_radius() {
    for &(width, height) in &[
        (400.0f32, 300.0f32),
        (f32::MIN_POSITIVE, 5.0),
        (f32::MAX / 4.0, f32::MAX / 4.0),
    ] {
        for point in [
            Vec2::new(0.0, 0.0),
            Vec2::new(width * 0.5, height * 0.5),
            Vec2::new(width * 0.999, height * 0.999),
        ] {
            for n in [1usize, 2, 9, 10, 11, 500] {
                let sim = hand_built(width, height, vec![point; n], vec![Vec2::ZERO; n]);
                for link_radius in [
                    f32::from_bits(1),
                    f32::MIN_POSITIVE,
                    1.0e-20,
                    1.0,
                    18.75,
                    1.0e30,
                    f32::MAX,
                    f32::INFINITY,
                ] {
                    let config = MetricsConfig {
                        link_radius,
                        min_cluster_size: 10,
                    };
                    let metrics = measure(&sim, &config);
                    let context = format!("{width}x{height} n {n} link {link_radius:e}");
                    assert_matches_definitions(&sim, &config, &metrics, &[n as u32], &context);
                    assert_eq!(metrics.cluster_count, usize::from(n >= 10), "{context}");
                    assert_eq!(metrics.largest_cluster_fraction, 1.0, "{context}");
                }
                for link_radius in [0.0, -0.0, -1.0, f32::NEG_INFINITY, f32::NAN, -f32::NAN] {
                    let config = MetricsConfig {
                        link_radius,
                        min_cluster_size: 10,
                    };
                    let metrics = measure(&sim, &config);
                    let context = format!("{width}x{height} n {n} link {link_radius:e}");
                    assert_matches_definitions(&sim, &config, &metrics, &vec![1; n], &context);
                    assert_eq!(metrics.cluster_count, 0, "{context}");
                }
            }
        }
    }
}

#[test]
fn hostile_configs_never_panic_and_never_give_a_non_finite_metric() {
    let radii = [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        -0.0,
        0.0,
        f32::from_bits(1),
        f32::from_bits(0x007F_FFFF),
        f32::MIN_POSITIVE,
        1.0e-30,
        f32::EPSILON,
        18.75,
        1.0e30,
        f32::MAX,
    ];
    let minimums = [0, 1, 2, 10, usize::MAX - 1, usize::MAX];
    let huge = f32::MAX / 4.0;
    let fast = Params {
        max_speed: f32::MAX,
        force_strength: 1.0e30,
        friction: 0.0,
        ..Params::default()
    };
    let mut sims = vec![
        seeded(400.0, 300.0, 0, 0, 1),
        seeded(400.0, 300.0, 1, 3, 1),
        seeded(400.0, 300.0, 2, 3, 1),
        seeded(400.0, 300.0, 300, 50, 1),
        seeded(huge, huge, 300, 3, 2),
        seeded(f32::MIN_POSITIVE, f32::MIN_POSITIVE, 300, 3, 3),
        seeded(1.0e6, 1.0e-3, 300, 3, 4),
    ];
    // Extreme but legal parameters, stepped so the velocities are extreme too.
    for (width, height) in [(400.0, 300.0), (huge, huge)] {
        let world = World::new(width, height).unwrap();
        let mut rng = Rng::new(9);
        let rules = RuleSet::random(6, fast, &mut rng).unwrap();
        let particles = Particles::spawn_uniform(&world, 200, 6, &mut rng).unwrap();
        let mut sim = Simulation::new(world, rules, particles, 1.0e30).unwrap();
        for _ in 0..20 {
            sim.step();
        }
        sims.push(sim);
    }
    for (index, sim) in sims.iter().enumerate() {
        for link_radius in radii {
            let (expected, borderline) = independent_sizes(sim, link_radius);
            for min_cluster_size in minimums {
                let config = MetricsConfig {
                    link_radius,
                    min_cluster_size,
                };
                let context = format!("sim {index}, link {link_radius:e}, min {min_cluster_size}");
                let metrics = measure(sim, &config);
                assert_eq!(metrics, measure(sim, &config), "{context}");
                if borderline {
                    // Still must be self-consistent with whatever sizes it reports.
                    let own = metrics.component_sizes.clone();
                    assert_matches_definitions(sim, &config, &metrics, &own, &context);
                } else {
                    assert_matches_definitions(sim, &config, &metrics, &expected, &context);
                }
                if min_cluster_size == 0 {
                    assert_eq!(metrics.cluster_count, metrics.component_sizes.len());
                }
                if min_cluster_size >= usize::MAX - 1 {
                    assert_eq!(metrics.cluster_count, 0, "{context}");
                    assert_eq!(metrics.clustered_fraction, 0.0, "{context}");
                    assert_eq!(metrics.mean_cluster_size, 0.0, "{context}");
                }
                let histogram = size_histogram(&metrics.component_sizes, metrics.particles);
                assert_eq!(
                    histogram.iter().map(|&c| c as usize).sum::<usize>(),
                    metrics.component_sizes.len(),
                    "{context}"
                );
            }
        }
    }
}

#[test]
fn velocity_means_are_exact_and_finite_at_the_extremes() {
    let max = f32::MAX;
    let tiny = f32::from_bits(1);
    let cases: [&[(f32, f32)]; 7] = [
        &[(max, max), (-max, -max), (max, -max), (-max, max)],
        &[(max, 0.0); 64],
        &[(tiny, tiny), (-tiny, 0.0)],
        &[(0.0, 0.0), (-0.0, -0.0)],
        &[(3.0, 4.0), (0.0, 0.0), (-5.0, 12.0), (8.0, -15.0)],
        &[(max, tiny), (tiny, max), (1.0e-20, 1.0e20)],
        &[(6.0, 8.0)],
    ];
    for velocities in cases {
        let n = velocities.len();
        let positions: Vec<Vec2> = (0..n).map(|k| Vec2::new(k as f32, 1.0)).collect();
        let velocities: Vec<Vec2> = velocities.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        let sim = hand_built(1000.0, 1000.0, positions, velocities.clone());
        let config = MetricsConfig {
            link_radius: 0.5,
            min_cluster_size: 10,
        };
        let metrics = measure(&sim, &config);
        assert_matches_definitions(
            &sim,
            &config,
            &metrics,
            &vec![1; n],
            &format!("{velocities:?}"),
        );
    }

    // Hand-computed values, so the check does not share a formula with the code.
    let sim = hand_built(
        1000.0,
        1000.0,
        (0..4).map(|k| Vec2::new(k as f32 * 100.0, 1.0)).collect(),
        vec![
            Vec2::new(3.0, 4.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(-5.0, 12.0),
            Vec2::new(8.0, -15.0),
        ],
    );
    let metrics = measure(
        &sim,
        &MetricsConfig {
            link_radius: 1.0,
            min_cluster_size: 10,
        },
    );
    // Speeds 5, 0, 13, 17; energies 12.5, 0, 84.5, 144.5.
    assert_eq!(metrics.mean_speed, 8.75);
    assert_eq!(metrics.mean_kinetic_energy, 60.375);

    // One particle: the mean is over one, not zero or two.
    let sim = hand_built(
        10.0,
        10.0,
        vec![Vec2::new(1.0, 1.0)],
        vec![Vec2::new(6.0, 8.0)],
    );
    let metrics = measure(
        &sim,
        &MetricsConfig {
            link_radius: 1.0,
            min_cluster_size: 1,
        },
    );
    assert_eq!(metrics.mean_speed, 10.0);
    assert_eq!(metrics.mean_kinetic_energy, 50.0);
    assert_eq!(metrics.largest_cluster_fraction, 1.0);
    assert_eq!(metrics.clustered_fraction, 1.0);
}

#[test]
fn hand_built_figures_with_three_components() {
    // Components of 12, 10 and 3 plus 2 singletons: 27 particles. All spacing is 4, link 5.
    let mut positions = Vec::new();
    for (count, y) in [(12, 100.0), (10, 300.0), (3, 500.0)] {
        for k in 0..count {
            positions.push(Vec2::new(100.0 + 4.0 * k as f32, y));
        }
    }
    positions.push(Vec2::new(700.0, 700.0));
    positions.push(Vec2::new(900.0, 900.0));
    let n = positions.len();
    let sim = hand_built(1000.0, 1000.0, positions, vec![Vec2::ZERO; n]);
    let at = |min_cluster_size| {
        measure(
            &sim,
            &MetricsConfig {
                link_radius: 5.0,
                min_cluster_size,
            },
        )
    };
    let m = at(10);
    assert_eq!(m.component_sizes, [12, 10, 3, 1, 1]);
    assert_eq!(m.cluster_count, 2);
    assert_eq!(m.clustered_fraction, 22.0 / 27.0);
    assert_eq!(m.largest_cluster_fraction, 12.0 / 27.0);
    assert_eq!(m.mean_cluster_size, 11.0);
    let m = at(11);
    assert_eq!(m.cluster_count, 1);
    assert_eq!(m.clustered_fraction, 12.0 / 27.0);
    assert_eq!(m.mean_cluster_size, 12.0);
    let m = at(12);
    assert_eq!(m.cluster_count, 1);
    let m = at(13);
    assert_eq!(m.cluster_count, 0);
    assert_eq!(m.clustered_fraction, 0.0);
    assert_eq!(m.mean_cluster_size, 0.0);
    assert_eq!(m.largest_cluster_fraction, 12.0 / 27.0);
    let m = at(3);
    assert_eq!(m.cluster_count, 3);
    assert_eq!(m.clustered_fraction, 25.0 / 27.0);
    assert_eq!(m.mean_cluster_size, 25.0 / 3.0);
    let m = at(1);
    assert_eq!(m.cluster_count, 5);
    assert_eq!(m.clustered_fraction, 1.0);
    assert_eq!(m.mean_cluster_size, 27.0 / 5.0);
    assert_eq!(at(0), Metrics { ..at(1) });
    assert_eq!(size_histogram(&m.component_sizes, n), [2, 1, 0, 2, 0]);
}

#[test]
fn links_are_strict_and_wrap_on_both_axes_for_adjacent_and_distant_indices() {
    // Pairs exactly 10 apart, directly and across each seam, placed at adjacent indices and
    // with bystanders between them.
    let far = |k: usize| Vec2::new(250.0 + 37.0 * k as f32, 500.0);
    let pairs = [
        (Vec2::new(100.0, 100.0), Vec2::new(110.0, 100.0)),
        (Vec2::new(100.0, 100.0), Vec2::new(100.0, 110.0)),
        (Vec2::new(100.0, 100.0), Vec2::new(106.0, 108.0)),
        (Vec2::new(4.0, 200.0), Vec2::new(994.0, 200.0)),
        (Vec2::new(200.0, 4.0), Vec2::new(200.0, 994.0)),
        (Vec2::new(3.0, 4.0), Vec2::new(997.0, 996.0)),
        (Vec2::new(997.0, 4.0), Vec2::new(3.0, 996.0)),
    ];
    let above = f32::from_bits(10.0f32.to_bits() + 1);
    for (a, b) in pairs {
        for between in [0usize, 1, 2, 15] {
            for swap in [false, true] {
                let (first, second) = if swap { (b, a) } else { (a, b) };
                let mut positions = vec![first];
                positions.extend((0..between).map(far));
                positions.push(second);
                positions.extend((between..between + 3).map(far));
                let n = positions.len();
                let sim = hand_built(1000.0, 1000.0, positions, vec![Vec2::ZERO; n]);
                let sizes = |link_radius| {
                    measure(
                        &sim,
                        &MetricsConfig {
                            link_radius,
                            min_cluster_size: 2,
                        },
                    )
                    .component_sizes
                };
                let context = format!("{a:?} {b:?} between {between} swap {swap}");
                assert_eq!(sizes(10.0), vec![1; n], "at the radius: {context}");
                let mut linked = vec![2];
                linked.extend(vec![1; n - 2]);
                assert_eq!(sizes(above), linked, "just above: {context}");
            }
        }
    }
}

#[test]
fn a_radius_above_the_world_links_through_the_seam_only_as_far_as_the_torus_allows() {
    // In a 100 x 100 torus no two points are further apart than sqrt(50² + 50²) = 70.71...
    let sim = hand_built(
        100.0,
        100.0,
        vec![Vec2::new(0.0, 0.0), Vec2::new(50.0, 50.0)],
        vec![Vec2::ZERO; 2],
    );
    let sizes = |link_radius| {
        measure(
            &sim,
            &MetricsConfig {
                link_radius,
                min_cluster_size: 2,
            },
        )
        .component_sizes
    };
    assert_eq!(sizes(70.7), [1, 1]);
    assert_eq!(sizes(70.72), [2]);
    assert_eq!(sizes(1.0e6), [2]);
}

#[test]
fn measure_is_repeatable_and_independent_of_the_search_and_the_build_path() {
    for seed in 1..6 {
        let config = MetricsConfig {
            link_radius: 18.75,
            min_cluster_size: 10,
        };
        let a = seeded(400.0, 300.0, 300, 150, seed);
        let b = seeded(400.0, 300.0, 300, 150, seed);
        let first = measure(&a, &config);
        assert_eq!(first, measure(&b, &config));
        assert_eq!(first, measure(&a, &config));
        assert_eq!(
            first.mean_speed.to_bits(),
            measure(&b, &config).mean_speed.to_bits()
        );
        let all_pairs = Simulation::with_search(
            *a.world(),
            a.rules().clone(),
            a.particles().clone(),
            DT,
            AllPairs::default(),
        )
        .unwrap();
        assert_eq!(first, measure(&all_pairs, &config));
        assert_eq!(a.particles(), b.particles(), "measure changed the state");
        assert_eq!(a.step_count(), 150);
    }
}

#[test]
fn size_histogram_matches_its_definition_for_every_size() {
    for particles in [1usize, 2, 3, 4, 5, 7, 8, 9, 255, 256, 257, 1000, 4096] {
        let expected_len = (0..).take_while(|k| (1usize << k) <= particles).count();
        for size in 1..=particles as u32 {
            let histogram = size_histogram(&[size], particles);
            assert_eq!(histogram.len(), expected_len, "particles {particles}");
            let bin = histogram.iter().position(|&c| c == 1).unwrap();
            assert_eq!(histogram.iter().sum::<u32>(), 1);
            assert!(
                (1u64 << bin) <= size as u64 && (size as u64) < (1u64 << (bin + 1)),
                "size {size} landed in bin {bin}"
            );
        }
    }
    // Boundaries, both sides, in one call.
    assert_eq!(
        size_histogram(&[1, 2, 3, 4, 7, 8, 15, 16, 31, 32], 63),
        [1, 2, 2, 2, 2, 1]
    );
}

#[test]
fn size_histogram_survives_hostile_input() {
    assert_eq!(size_histogram(&[], 0), Vec::<u32>::new());
    assert_eq!(size_histogram(&[1, 2, 3], 0), Vec::<u32>::new());
    assert_eq!(size_histogram(&[0, 0, 0], 3), [0, 0]);
    assert_eq!(size_histogram(&[u32::MAX, 0, 1], 1), [1]);
    let widest = size_histogram(&[u32::MAX, 1, 1 << 31], usize::MAX);
    assert_eq!(widest.len(), usize::BITS as usize);
    assert_eq!(widest[0], 1);
    assert_eq!(widest[31], 2);
    assert_eq!(widest.iter().sum::<u32>(), 3);
    // More entries than particles: counted, not trusted, and no overflow panic.
    let many = vec![1u32; 100_000];
    assert_eq!(size_histogram(&many, 2), [100_000, 0]);
}

#[test]
fn default_config_follows_r_repel() {
    for r_repel in [0.0, f32::MIN_POSITIVE, 1.0, 25.0, 40.0, 1.0e30] {
        let params = Params {
            r_repel,
            r_peak: r_repel,
            r_attract: r_repel,
            ..Params::default()
        };
        params.validate().unwrap();
        let config = MetricsConfig::for_params(&params);
        assert_eq!(config.link_radius, 0.75 * r_repel);
        assert_eq!(config.min_cluster_size, 10);
        assert!(config.link_radius.is_finite());
    }
}
