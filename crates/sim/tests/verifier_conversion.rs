//! Verifier checks of conversion on contact (design 07, sections 3 and 4), through the public
//! API only.
//!
//! The core of this file is a second implementation of the conversion decision, written from
//! the design text and not from `Simulation::step`: `reference_chance` is section 3.2 and
//! `predict_colours` is section 3.1 as a plain loop over every ordered pair. The simulation
//! is compared with it on hand-placed and on random states.

use gameofme_sim::{
    AllPairs, Conversion, ConversionSet, Params, Particles, Rng, RuleSet, SimError, Simulation,
    SpatialGrid, Vec2, World, colour_counts,
};

const DT: f32 = 1.0 / 60.0;

// ----- the design's draw, written out independently -----

fn reference_round(z: u64) -> u64 {
    let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The top 24 bits behind the draw of section 3.2.
fn reference_draw(seed: u64, step: u64, target: usize, source: usize) -> u32 {
    let mut h = reference_round(seed ^ 0x636F_6E76_6572_7431);
    h = reference_round(h ^ step);
    h = reference_round(h ^ target as u64);
    h = reference_round(h ^ source as u64);
    (h >> 40) as u32
}

fn reference_chance(seed: u64, step: u64, target: usize, source: usize) -> f32 {
    reference_draw(seed, step, target, source) as f32 * (1.0 / 16_777_216.0)
}

/// Section 3.1 as a loop over every ordered pair: the colours after the step that starts from
/// this state at step count `step`.
fn predict_colours(
    world: &World,
    rules: &RuleSet,
    particles: &Particles,
    chance_seed: u64,
    step: u64,
) -> Vec<u8> {
    let colours = particles.colours();
    let positions = particles.positions();
    let mut next = colours.to_vec();
    let Some(set) = rules.conversions() else {
        return next;
    };
    for i in 0..colours.len() {
        let mut best: Option<(f32, usize)> = None;
        for j in 0..colours.len() {
            if j == i {
                continue;
            }
            let Some(rule) = set
                .rules()
                .iter()
                .find(|r| r.by == colours[j] as usize && r.from == colours[i] as usize)
            else {
                continue;
            };
            let dv = world.delta(positions[i], positions[j]);
            let d = ((dv.x as f64).powi(2) + (dv.y as f64).powi(2)).sqrt() as f32;
            if d < set.radius()
                && reference_chance(chance_seed, step, i, j) < rule.probability
                && best.is_none_or(|(nearest, _)| d < nearest)
            {
                best = Some((d, rule.to));
            }
        }
        if let Some((_, to)) = best {
            next[i] = to as u8;
        }
    }
    next
}

// ----- helpers -----

fn rule(by: usize, from: usize, to: usize, probability: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain: 0.0,
    }
}

/// No repulsion zone and a reach of 10: with a zero matrix nothing moves.
fn quiet_params() -> Params {
    Params {
        r_repel: 0.0,
        r_peak: 2.0,
        r_attract: 10.0,
        friction: 0.0,
        ..Params::default()
    }
}

fn forceless(colours: usize, radius: f32, rules: Vec<Conversion>) -> RuleSet {
    RuleSet::new(colours, vec![0.0; colours * colours], quiet_params())
        .unwrap()
        .with_conversions(Some(ConversionSet::new(radius, rules).unwrap()))
        .unwrap()
}

fn at_rest(positions: Vec<Vec2>, colours: &[u8]) -> Particles {
    let velocities = vec![Vec2::ZERO; positions.len()];
    Particles::new(positions, velocities, colours.to_vec()).unwrap()
}

fn square() -> World {
    World::new(100.0, 100.0).unwrap()
}

/// Positions, velocities (as bits) and colours.
fn snapshot<N: gameofme_sim::NeighbourSearch>(sim: &Simulation<N>) -> (Vec<u32>, Vec<u8>) {
    let p = sim.particles();
    let bits = p
        .positions()
        .iter()
        .chain(p.velocities())
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .collect();
    (bits, p.colours().to_vec())
}

fn all_finite<N: gameofme_sim::NeighbourSearch>(sim: &Simulation<N>) -> bool {
    let p = sim.particles();
    p.positions()
        .iter()
        .chain(p.velocities())
        .all(|v| v.x.is_finite() && v.y.is_finite())
}

/// What a twin run did.
struct Outcome {
    /// Steps in which at least one colour changed.
    changed_steps: usize,
    /// Colour changes in total.
    conversions: usize,
    last: (Vec<u32>, Vec<u8>),
}

/// Runs the grid and the all-pairs search side by side from one state, asserting after every
/// step that the two agree bit for bit, that the colours are the ones `predict_colours` gives
/// (when `predict`), that the count holds and that everything is finite.
fn run_twins(
    world: World,
    rules: &RuleSet,
    particles: &Particles,
    chance_seed: u64,
    steps: usize,
    predict: bool,
    label: &str,
) -> Outcome {
    let n = particles.len();
    let mut grid = Simulation::with_search(
        world,
        rules.clone(),
        particles.clone(),
        DT,
        SpatialGrid::new(),
    )
    .unwrap()
    .with_chance_seed(chance_seed);
    let mut oracle = Simulation::with_search(
        world,
        rules.clone(),
        particles.clone(),
        DT,
        AllPairs::default(),
    )
    .unwrap()
    .with_chance_seed(chance_seed);
    let (mut changed_steps, mut conversions) = (0, 0);
    for step in 0..steps {
        let before = grid.particles().colours().to_vec();
        let expected = predict.then(|| {
            predict_colours(
                &world,
                rules,
                grid.particles(),
                chance_seed,
                grid.step_count(),
            )
        });
        grid.step();
        oracle.step();
        assert_eq!(
            snapshot(&grid),
            snapshot(&oracle),
            "{label}: grid and all-pairs differ after step {step}"
        );
        assert!(all_finite(&grid), "{label}: non-finite after step {step}");
        assert_eq!(grid.particles().len(), n, "{label}");
        assert_eq!(grid.particles().colours().len(), n, "{label}");
        let after = grid.particles().colours();
        if let Some(expected) = expected {
            assert_eq!(
                after,
                expected.as_slice(),
                "{label}: colours after step {step} are not the design's"
            );
        }
        let flips = before.iter().zip(after).filter(|(a, b)| a != b).count();
        conversions += flips;
        changed_steps += usize::from(flips > 0);
    }
    Outcome {
        changed_steps,
        conversions,
        last: snapshot(&grid),
    }
}

fn spawn(world: &World, count: usize, colours: usize, seed: u64) -> Particles {
    Particles::spawn_uniform(world, count, colours, &mut Rng::new(seed)).unwrap()
}

fn random_rules(colours: usize, params: Params, seed: u64) -> RuleSet {
    RuleSet::random(colours, params, &mut Rng::new(seed ^ 0xABCD)).unwrap()
}

fn with_set(rules: &RuleSet, radius: f32, list: Vec<Conversion>) -> RuleSet {
    rules
        .with_conversions(Some(ConversionSet::new(radius, list).unwrap()))
        .unwrap()
}

fn cycle3(p: f32) -> Vec<Conversion> {
    vec![rule(0, 1, 0, p), rule(1, 2, 1, p), rule(2, 0, 2, p)]
}

/// Six colours with a rule for 32 of the 36 ordered pairs, mixed probabilities, `by == from`
/// included.
fn dense_six() -> Vec<Conversion> {
    let mut list = Vec::new();
    let mut rng = Rng::new(99);
    for by in 0..6 {
        for from in 0..6 {
            if (by + 2 * from) % 9 == 0 {
                continue;
            }
            let to = if by == from { (from + 1) % 6 } else { by };
            let probability = match rng.next_below(5) {
                0 => 1.0,
                1 => 0.0,
                2 => 1e-6,
                _ => rng.next_f32() * 0.2,
            };
            list.push(rule(by, from, to, probability));
        }
    }
    assert!(list.len() >= 30, "{}", list.len());
    list
}

// ----- 3. determinism and the twin property -----

const SEEDS: [u64; 8] = [1, 2, 3, 5, 8, 13, 0xDEAD_BEEF, u64::MAX];

/// About 3.5 minutes; run with `-- --ignored`. It passed on 2026-12-16.
#[test]
#[ignore = "about 3.5 minutes"]
fn twins_agree_over_long_runs_in_several_rule_shapes() {
    let world = World::new(500.0, 400.0).unwrap();
    let shapes: Vec<(&str, usize, f32, Vec<Conversion>)> = vec![
        ("one-way", 2, 25.0, vec![rule(0, 1, 0, 0.05)]),
        ("cycle", 3, 25.0, cycle3(0.1)),
        ("dense six", 6, 30.0, dense_six()),
        (
            "own kind",
            3,
            25.0,
            vec![
                rule(0, 0, 1, 0.02),
                rule(1, 1, 2, 0.02),
                rule(2, 2, 0, 0.02),
            ],
        ),
        ("certain", 3, 25.0, cycle3(1.0)),
        ("tiny", 3, 75.0, cycle3(1e-6)),
        ("at r_attract", 3, 75.0, cycle3(0.01)),
        ("smallest radius", 3, f32::MIN_POSITIVE, cycle3(1.0)),
        ("zero radius", 3, 0.0, cycle3(1.0)),
    ];
    for (name, colours, radius, list) in shapes {
        let mut total = 0;
        for seed in SEEDS {
            let label = format!("{name}, seed {seed}");
            let rules = with_set(
                &random_rules(colours, Params::default(), seed),
                radius,
                list.clone(),
            );
            let particles = spawn(&world, 200, colours, seed);
            let a = run_twins(world, &rules, &particles, seed, 1500, true, &label);
            total += a.conversions;
            // The same again gives the same bits.
            let b = run_twins(world, &rules, &particles, seed, 1500, false, &label);
            assert_eq!(a.last, b.last, "{label}: a second run differs");
            match name {
                // Separate particles are never at distance 0, so nothing is in contact.
                "smallest radius" | "zero radius" => assert_eq!(a.conversions, 0, "{label}"),
                "tiny" => {}
                _ => assert!(a.changed_steps >= 20, "{label}: {}", a.changed_steps),
            }
            // Another chance seed gives another history, where there are draws to differ.
            if !matches!(name, "smallest radius" | "zero radius" | "tiny" | "certain") {
                let c = run_twins(world, &rules, &particles, seed ^ 1, 1500, false, &label);
                assert_ne!(a.last, c.last, "{label}: chance seed had no effect");
            }
        }
        println!("{name}: {total} conversions over {} seeds", SEEDS.len());
    }
}

#[test]
fn twins_agree_in_worlds_that_collapse_the_grid() {
    // r_attract is 75: a world below 225 on an axis has one cell there, and below that the
    // grid falls back to the direct search. A world narrower than the contact radius makes a
    // particle its own nearest image on that axis.
    for (w, h) in [
        (30.0, 30.0),
        (76.0, 76.0),
        (224.0, 224.0),
        (226.0, 226.0),
        (2000.0, 40.0),
        (40.0, 2000.0),
        (1000.0, 150.0),
        (1.0, 1.0),
        (0.001, 5000.0),
    ] {
        let world = World::new(w, h).unwrap();
        for seed in [1_u64, 7, 23] {
            for (colours, radius, list) in [
                (3, 75.0, cycle3(0.05)),
                (3, 10.0, cycle3(1.0)),
                (6, 40.0, dense_six()),
            ] {
                let label = format!("{w}x{h}, seed {seed}, radius {radius}");
                let rules = with_set(
                    &random_rules(colours, Params::default(), seed),
                    radius,
                    list,
                );
                let particles = spawn(&world, 120, colours, seed);
                run_twins(world, &rules, &particles, seed + 100, 400, true, &label);
            }
        }
    }
}

#[test]
fn twins_agree_with_many_coincident_particles() {
    let world = World::new(500.0, 400.0).unwrap();
    for seed in [1_u64, 2, 3, 4] {
        let mut rng = Rng::new(seed);
        // Five heaps of 40 particles each, every heap at one point; two heaps 5 apart.
        let centres = [
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(250.0, 200.0),
            Vec2::new(499.99997, 399.99997),
            Vec2::new(120.0, 300.0),
        ];
        let positions: Vec<Vec2> = (0..200).map(|k| centres[k % 5]).collect();
        let colours: Vec<u8> = (0..200).map(|_| rng.next_below(6) as u8).collect();
        let particles = at_rest(positions, &colours);
        for (radius, list) in [
            (f32::MIN_POSITIVE, dense_six()),
            (6.0, dense_six()),
            (75.0, dense_six()),
        ] {
            let label = format!("heaps, seed {seed}, radius {radius}");
            let rules = with_set(&random_rules(6, Params::default(), seed), radius, list);
            let out = run_twins(world, &rules, &particles, seed, 300, true, &label);
            assert!(out.conversions > 0, "{label}: nothing converted");
        }
    }
}

#[test]
fn the_smallest_valid_radius_converts_coincident_particles_only() {
    let rules = forceless(2, f32::MIN_POSITIVE, vec![rule(0, 1, 0, 1.0)]);
    let particles = at_rest(
        vec![
            Vec2::new(50.0, 50.0),
            Vec2::new(50.0, 50.0),
            Vec2::new(60.0, 50.0),
            Vec2::new(60.0, 50.000004),
        ],
        &[0, 1, 0, 1],
    );
    let mut sim = Simulation::new(square(), rules, particles, DT).unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), &[0, 0, 0, 1]);
}

#[test]
fn zero_one_and_two_particles_step_with_conversions() {
    let world = World::new(50.0, 50.0).unwrap();
    let rules = with_set(&random_rules(3, Params::default(), 4), 75.0, cycle3(1.0));
    for count in [0_usize, 1, 2] {
        for seed in 0..20 {
            let particles = spawn(&world, count, 3, seed);
            let label = format!("{count} particles, seed {seed}");
            let out = run_twins(world, &rules, &particles, seed, 200, true, &label);
            if count < 2 {
                assert_eq!(out.conversions, 0, "{label}");
            }
        }
    }
}

#[test]
fn a_cycle_over_256_colours_matches_the_design_and_all_pairs() {
    let colours = 256;
    let list: Vec<Conversion> = (0..colours)
        .map(|c| rule(c, (c + 1) % colours, c, 0.5))
        .collect();
    let world = World::new(120.0, 120.0).unwrap();
    for seed in [1_u64, 2] {
        let rules = with_set(
            &random_rules(colours, Params::default(), seed),
            75.0,
            list.clone(),
        );
        assert_eq!(rules.participating_colours().len(), 256);
        let particles = spawn(&world, 400, colours, seed);
        let out = run_twins(world, &rules, &particles, seed, 300, true, "256 colours");
        assert!(out.conversions > 50, "{}", out.conversions);
    }
    // The top colour as every field.
    let top = forceless(
        256,
        3.0,
        vec![rule(255, 254, 255, 1.0), rule(255, 255, 0, 1.0)],
    );
    let particles = at_rest(
        vec![Vec2::new(50.0, 50.0), Vec2::new(51.0, 50.0)],
        &[255, 254],
    );
    let mut sim = Simulation::new(square(), top, particles, DT).unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), &[255, 255]);
    sim.step();
    assert_eq!(sim.particles().colours(), &[0, 0]);
}

#[test]
fn extreme_parameters_stay_finite_and_keep_the_twins_equal() {
    let world = World::new(300.0, 200.0).unwrap();
    let base = Params::default();
    let cases = [
        (
            "zero radii",
            Params {
                r_repel: 0.0,
                r_peak: 0.0,
                r_attract: 0.0,
                ..base
            },
            0.0,
        ),
        (
            "zero friction",
            Params {
                friction: 0.0,
                ..base
            },
            75.0,
        ),
        (
            "huge force",
            Params {
                force_strength: 1e30,
                max_speed: 1e30,
                ..base
            },
            75.0,
        ),
        (
            "no speed",
            Params {
                max_speed: 0.0,
                ..base
            },
            75.0,
        ),
        (
            "equal radii",
            Params {
                r_repel: 75.0,
                r_peak: 75.0,
                ..base
            },
            75.0,
        ),
    ];
    for (name, params, radius) in cases {
        let rules = with_set(&random_rules(3, params, 6), radius, cycle3(0.3));
        let particles = spawn(&world, 150, 3, 6);
        run_twins(world, &rules, &particles, 6, 300, true, name);
    }
    // A very large timestep.
    let rules = with_set(&random_rules(3, base, 6), 75.0, cycle3(0.3));
    let mut sim = Simulation::new(world, rules.clone(), spawn(&world, 150, 3, 6), 1.0e6).unwrap();
    for step in 0..200 {
        let expected = predict_colours(&world, &rules, sim.particles(), 0, step);
        sim.step();
        assert!(all_finite(&sim));
        assert_eq!(sim.particles().colours(), expected.as_slice());
    }
}

// ----- 4. semantics, hand-placed -----

/// Whether `source` (colour 0) converts `target` (colour 1) at step count `step` under a
/// rule with this probability. The two sit 1 apart; every other index holds an inert
/// particle of colour 2 far away. `via_set_rules` reaches the step count under other rules
/// (probability 0) and swaps the real ones in just before the step.
fn pair_converts(
    chance_seed: u64,
    step: u64,
    target: usize,
    source: usize,
    probability: f32,
    via_set_rules: bool,
) -> bool {
    let n = target.max(source) + 1;
    let mut positions = vec![Vec2::new(10.0, 10.0); n];
    let mut colours = vec![2_u8; n];
    positions[target] = Vec2::new(50.0, 50.0);
    positions[source] = Vec2::new(51.0, 50.0);
    colours[target] = 1;
    colours[source] = 0;
    let real = forceless(3, 3.0, vec![rule(0, 1, 0, probability)]);
    let waiting = if via_set_rules {
        forceless(3, 3.0, vec![rule(0, 1, 0, 0.0)])
    } else {
        // The same rule set, but a target that is not convertible until the last step would
        // be needed; without set_rules only step 0 can be probed.
        assert_eq!(step, 0);
        real.clone()
    };
    let mut sim = Simulation::new(square(), waiting, at_rest(positions, &colours), DT)
        .unwrap()
        .with_chance_seed(chance_seed);
    for _ in 0..step {
        sim.step();
    }
    assert_eq!(sim.step_count(), step);
    assert_eq!(sim.particles().colours()[target], 1);
    sim.set_rules(real).unwrap();
    assert_eq!(sim.step_count(), step, "set_rules moved the step count");
    assert_eq!(sim.chance_seed(), chance_seed);
    sim.step();
    sim.particles().colours()[target] == 0
}

/// The 24-bit draw of a pair, recovered through the public API by bisecting the probability:
/// the pair converts at probability `m / 2^24` exactly when the draw is below `m`.
fn probed_draw(chance_seed: u64, step: u64, target: usize, source: usize, via: bool) -> u32 {
    let p = |m: u32| m as f32 / 16_777_216.0;
    assert!(pair_converts(
        chance_seed,
        step,
        target,
        source,
        p(1 << 24),
        via
    ));
    assert!(!pair_converts(chance_seed, step, target, source, p(0), via));
    // Invariant: converts at `hi`, not at `lo`.
    let (mut lo, mut hi) = (0_u32, 1_u32 << 24);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if pair_converts(chance_seed, step, target, source, p(mid), via) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lo
}

#[test]
fn the_draw_seen_through_the_step_is_the_designs_bit_for_bit() {
    // Step 0 directly, later step counts through set_rules: the draw uses the step count of
    // the simulation, whatever rules were in force on the way there.
    for seed in [0_u64, 1, 42, u64::MAX] {
        for (target, source) in [(0, 1), (1, 0), (5, 2), (2, 5), (17, 40)] {
            for step in [0_u64, 1, 2, 7, 33] {
                let seen = probed_draw(seed, step, target, source, true);
                assert_eq!(
                    seen,
                    reference_draw(seed, step, target, source),
                    "seed {seed}, step {step}, target {target}, source {source}"
                );
            }
            assert_eq!(
                probed_draw(seed, 0, target, source, false),
                reference_draw(seed, 0, target, source),
            );
        }
    }
}

#[test]
fn the_nearest_successful_converter_wins_for_every_outcome_of_the_two_draws() {
    // Target 0 of colour 0; a near converter of colour 1 (to 3) and a far one of colour 2
    // (to 4), both at probability one half. Over many chance seeds all four outcomes of the
    // two draws occur, and each is predicted from the reference draw.
    let rules = forceless(5, 5.0, vec![rule(1, 0, 3, 0.5), rule(2, 0, 4, 0.5)]);
    for (near, far) in [(1_usize, 2_usize), (2, 1)] {
        let mut positions = vec![Vec2::new(50.0, 50.0); 3];
        positions[near] = Vec2::new(51.0, 50.0);
        positions[far] = Vec2::new(50.0, 46.5);
        let mut colours = [0_u8; 3];
        colours[near] = 1;
        colours[far] = 2;
        let mut seen = [0_usize; 4];
        for seed in 0..400_u64 {
            let mut sim = Simulation::new(
                square(),
                rules.clone(),
                at_rest(positions.clone(), &colours),
                DT,
            )
            .unwrap()
            .with_chance_seed(seed);
            sim.step();
            let near_ok = reference_chance(seed, 0, 0, near) < 0.5;
            let far_ok = reference_chance(seed, 0, 0, far) < 0.5;
            let expected = match (near_ok, far_ok) {
                (true, _) => 3,
                (false, true) => 4,
                (false, false) => 0,
            };
            seen[usize::from(near_ok) * 2 + usize::from(far_ok)] += 1;
            assert_eq!(
                sim.particles().colours()[0],
                expected,
                "seed {seed}: near index {near} ok {near_ok}, far index {far} ok {far_ok}"
            );
            // The converters are no one's target.
            assert_eq!(sim.particles().colours()[near], 1);
            assert_eq!(sim.particles().colours()[far], 2);
        }
        assert!(seen.iter().all(|&count| count >= 60), "{seen:?}");
    }
}

#[test]
fn an_exact_tie_goes_to_the_lower_index_among_those_whose_draw_succeeded() {
    // Four converters at exactly distance 2 from the target (left, right, below, above),
    // each of its own colour with its own `to`.
    let list = vec![
        rule(1, 0, 5, 0.5),
        rule(2, 0, 6, 0.5),
        rule(3, 0, 7, 0.5),
        rule(4, 0, 8, 0.5),
    ];
    let rules = forceless(9, 3.0, list);
    let around = [
        Vec2::new(48.0, 50.0),
        Vec2::new(52.0, 50.0),
        Vec2::new(50.0, 48.0),
        Vec2::new(50.0, 52.0),
    ];
    // The target at index 0, 2 and 4, so converters sit on both sides of it in index order.
    for target in [0_usize, 2, 4] {
        let mut positions = Vec::new();
        let mut colours = Vec::new();
        let mut ring = around.iter().zip(1_u8..);
        for index in 0..5 {
            if index == target {
                positions.push(Vec2::new(50.0, 50.0));
                colours.push(0);
            } else {
                let (&p, c) = ring.next().unwrap();
                positions.push(p);
                colours.push(c);
            }
        }
        let mut winners = [0_usize; 5];
        for seed in 0..300_u64 {
            let mut sim = Simulation::new(
                square(),
                rules.clone(),
                at_rest(positions.clone(), &colours),
                DT,
            )
            .unwrap()
            .with_chance_seed(seed);
            sim.step();
            let first = (0..5)
                .filter(|&j| j != target)
                .find(|&j| reference_chance(seed, 0, target, j) < 0.5);
            let expected = first.map_or(0, |j| colours[j] + 4);
            winners[first.unwrap_or(target)] += 1;
            assert_eq!(sim.particles().colours()[target], expected, "seed {seed}");
        }
        // Every converter won sometimes, and sometimes nobody did.
        assert!(winners.iter().all(|&count| count > 0), "{winners:?}");
    }
}

#[test]
fn contact_reaches_across_each_edge_and_the_corner() {
    let rules = forceless(2, 2.0, vec![rule(0, 1, 0, 1.0)]);
    let target = Vec2::new(0.5, 0.5);
    for (converter, within) in [
        (Vec2::new(99.5, 0.5), true),   // across the left edge, distance 1
        (Vec2::new(0.5, 99.5), true),   // across the bottom edge, distance 1
        (Vec2::new(99.5, 99.5), true),  // across the corner, distance sqrt(2)
        (Vec2::new(98.5, 99.5), false), // across the corner, distance sqrt(5)
        (Vec2::new(98.5, 0.5), false),  // across the edge at exactly the radius
        (Vec2::new(98.75, 0.5), true),
    ] {
        for order in [false, true] {
            let (positions, colours, at) = if order {
                (vec![converter, target], [0, 1], 1)
            } else {
                (vec![target, converter], [1, 0], 0)
            };
            let mut sim =
                Simulation::new(square(), rules.clone(), at_rest(positions, &colours), DT).unwrap();
            sim.step();
            assert_eq!(
                sim.particles().colours()[at] == 0,
                within,
                "converter at {converter:?}"
            );
        }
    }
}

#[test]
fn a_target_with_rules_from_two_converters_and_chains_follow_the_old_colours() {
    // A line with spacing 1 and a radius of 1.5: each particle touches its two neighbours.
    // 0 turns 1 into 2, 1 turns 2 into 3, 2 turns 1 into 4, 3 turns 0 into 1.
    let rules = forceless(
        5,
        1.5,
        vec![
            rule(0, 1, 2, 1.0),
            rule(1, 2, 3, 1.0),
            rule(2, 1, 4, 1.0),
            rule(3, 0, 1, 1.0),
        ],
    );
    let line = |colours: &[u8]| {
        let positions = (0..colours.len())
            .map(|k| Vec2::new(40.0 + k as f32, 50.0))
            .collect();
        at_rest(positions, colours)
    };
    let step = |colours: &[u8]| {
        let mut sim = Simulation::new(square(), rules.clone(), line(colours), DT).unwrap();
        sim.step();
        sim.particles().colours().to_vec()
    };
    // The middle 1 has a 0 on the left (to 2) and a 2 on the right (to 4), both at distance
    // 1: an exact tie between two different rules, to the lower index. The 2 is converted by
    // the old 1 in the same step.
    assert_eq!(step(&[0, 1, 2]), vec![0, 2, 3]);
    assert_eq!(step(&[2, 1, 0]), vec![3, 4, 0]);
    // A chain: nothing here sees a colour made in this step. If it did, the new 2 at index 1
    // would be turned into 3 by nobody, but the 3 made at index 2 would turn the 0... no 0 is
    // next to it; instead check the second step separately.
    assert_eq!(step(&[0, 1, 2, 2]), vec![0, 2, 3, 2]);
    // From [0, 2, 3, 2]: no rule applies to (by 0, from 2), (by 2, from 3), (by 3, from 2).
    assert_eq!(step(&[0, 2, 3, 2]), vec![0, 2, 3, 2]);
    // A 3 next to a 0 converts it, and the old 0 still converts its 1 in the same step.
    assert_eq!(step(&[3, 0, 1]), vec![3, 1, 2]);
}

#[test]
fn random_dense_states_follow_the_design_step_by_step() {
    // Lattice positions with a spacing that makes many pairs sit exactly at the radius and
    // many converters exactly tie; a zero matrix keeps them there. Then the same with forces.
    let world = World::new(60.0, 40.0).unwrap();
    let mut total = 0;
    for seed in 0..30_u64 {
        let mut rng = Rng::new(seed);
        let n = 150;
        let positions: Vec<Vec2> = (0..n)
            .map(|_| {
                Vec2::new(
                    rng.next_below(30) as f32 * 2.0,
                    rng.next_below(20) as f32 * 2.0,
                )
            })
            .collect();
        let colours: Vec<u8> = (0..n).map(|_| rng.next_below(4) as u8).collect();
        let mut list = Vec::new();
        for by in 0..4 {
            for from in 0..4 {
                if rng.next_below(4) == 0 {
                    continue;
                }
                let to = (from + 1 + rng.next_below(3) as usize) % 4;
                let probability = [0.0, 1.0, 0.5, 0.1][rng.next_below(4) as usize];
                list.push(rule(by, from, to, probability));
            }
        }
        // 4.0 is two lattice steps: pairs at exactly the radius exist and must not convert.
        let quiet = forceless(4, 4.0, list.clone());
        let label = format!("lattice, seed {seed}");
        let particles = at_rest(positions, &colours);
        let out = run_twins(world, &quiet, &particles, seed, 40, true, &label);
        total += out.conversions;

        let moving = with_set(&random_rules(4, Params::default(), seed), 40.0, list);
        let out = run_twins(world, &moving, &particles, seed, 40, true, &label);
        total += out.conversions;
    }
    assert!(total > 5_000, "{total}");
}

#[test]
fn a_permutation_of_the_particles_permutes_the_result_when_draws_and_ties_are_out() {
    // How the two are kept out: every probability is 0 or 1, so no draw decides anything
    // (a draw is below 1 and never below 0); and all converters of one target that tie
    // exactly would have to give different colours to matter, which the assertion below
    // rules out by comparing with the unpermuted run for 20 steps. Forces are off, so the
    // order of the force sum cannot enter either.
    let world = World::new(80.0, 60.0).unwrap();
    for seed in 0..20_u64 {
        let mut rng = Rng::new(seed);
        let n = 200;
        let particles = spawn(&world, n, 4, seed);
        let rules = forceless(
            4,
            6.0,
            vec![
                rule(0, 1, 0, 1.0),
                rule(1, 2, 1, 1.0),
                rule(2, 3, 2, 1.0),
                rule(3, 0, 3, 1.0),
                rule(0, 2, 3, 1.0),
                rule(1, 1, 2, 0.0),
                rule(2, 2, 0, 1.0),
            ],
        );
        // A Fisher-Yates shuffle: `order[k]` is the old index of the particle now at `k`.
        let mut order: Vec<usize> = (0..n).collect();
        for k in (1..n).rev() {
            order.swap(k, rng.next_below(k as u32 + 1) as usize);
        }
        let shuffled = Particles::new(
            order.iter().map(|&o| particles.positions()[o]).collect(),
            order.iter().map(|&o| particles.velocities()[o]).collect(),
            order.iter().map(|&o| particles.colours()[o]).collect(),
        )
        .unwrap();
        let mut a = Simulation::new(world, rules.clone(), particles, DT).unwrap();
        let mut b = Simulation::new(world, rules, shuffled, DT)
            .unwrap()
            .with_chance_seed(77);
        let mut changes = 0;
        for step in 0..20 {
            let before = a.particles().colours().to_vec();
            a.step();
            b.step();
            changes += usize::from(before != a.particles().colours());
            let back: Vec<u8> = {
                let mut back = vec![0; n];
                for (k, &o) in order.iter().enumerate() {
                    back[o] = b.particles().colours()[k];
                }
                back
            };
            assert_eq!(
                a.particles().colours(),
                back.as_slice(),
                "seed {seed}, step {step}"
            );
        }
        assert!(changes >= 5, "seed {seed}: {changes}");
    }
}

#[test]
fn a_conversion_changes_nothing_but_colours_within_its_step() {
    // Before every step a copy gets the same rules without conversions. After the step the
    // two must have the same positions and velocities, bit for bit, however many particles
    // converted; the colours of the copy must not have changed.
    let world = World::new(400.0, 300.0).unwrap();
    for seed in [1_u64, 2, 3] {
        let plain = random_rules(6, Params::default(), seed);
        let rules = with_set(&plain, 60.0, dense_six());
        let mut sim = Simulation::from_seed(world, rules, 300, DT, seed).unwrap();
        let mut conversions = 0;
        for step in 0..400 {
            let mut copy = sim.clone();
            copy.set_rules(plain.clone()).unwrap();
            let before = sim.particles().colours().to_vec();
            sim.step();
            copy.step();
            assert_eq!(
                snapshot(&sim).0,
                snapshot(&copy).0,
                "seed {seed}, step {step}"
            );
            assert_eq!(copy.particles().colours(), before.as_slice());
            assert_eq!(sim.particles().len(), 300);
            assert_eq!(sim.step_count(), step + 1);
            conversions += before
                .iter()
                .zip(sim.particles().colours())
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(colour_counts(sim.particles(), 6).iter().sum::<u32>(), 300);
        }
        assert!(conversions > 300, "seed {seed}: {conversions}");
    }
}

#[test]
fn rules_swapped_in_mid_run_draw_as_if_they_had_always_been_there() {
    // A runs the cycle throughout. B is a clone of A at step 150 that spends no step under
    // other rules but has them set and set back. C runs disabled rules to step 150 from the
    // same start and then gets the real ones: its draws from there on must be those of step
    // 150 onwards, which `predict_colours` checks with the absolute step count.
    let world = World::new(300.0, 300.0).unwrap();
    let plain = random_rules(3, Params::default(), 5);
    let real = with_set(&plain, 30.0, cycle3(0.2));
    let off = with_set(&plain, 30.0, cycle3(0.0));
    let mut a = Simulation::from_seed(world, real.clone(), 200, DT, 9).unwrap();
    for _ in 0..150 {
        a.step();
    }
    let mut b = a.clone();
    b.set_rules(plain.clone()).unwrap();
    b.set_rules(real.clone()).unwrap();
    let mut c = Simulation::from_seed(world, off, 200, DT, 9).unwrap();
    for _ in 0..150 {
        c.step();
    }
    c.set_rules(real.clone()).unwrap();
    for _ in 0..150 {
        let expected = predict_colours(&world, &real, c.particles(), 9, c.step_count());
        a.step();
        b.step();
        c.step();
        assert_eq!(snapshot(&a), snapshot(&b));
        assert_eq!(c.particles().colours(), expected.as_slice());
    }
}

// ----- 5. statistics of the draw -----

/// `pairs` isolated target-converter pairs on a lattice, the target of pair `k` at index
/// `2k` (colour 1) and its converter at `2k + 1` (colour 0), 1 apart.
fn isolated_pairs(side: usize) -> (World, Particles) {
    let world = World::new(side as f32 * 25.0, side as f32 * 25.0).unwrap();
    let mut positions = Vec::new();
    let mut colours = Vec::new();
    for k in 0..side * side {
        let (x, y) = (
            (k % side) as f32 * 25.0 + 5.0,
            (k / side) as f32 * 25.0 + 5.0,
        );
        positions.extend([Vec2::new(x, y), Vec2::new(x + 1.0, y)]);
        colours.extend([1_u8, 0]);
    }
    (world, at_rest(positions, &colours))
}

#[test]
fn the_observed_conversion_rate_matches_the_probability() {
    // 40 x 40 pairs and 25 chance seeds: 40,000 independent draws per probability. The
    // tolerance is five standard deviations of the binomial share (at most 0.0125).
    let (world, particles) = isolated_pairs(40);
    for probability in [0.1_f32, 0.5, 0.9, 0.01, 0.99] {
        let rules = forceless(2, 3.0, vec![rule(0, 1, 0, probability)]);
        let mut converted = 0_usize;
        let mut draws = 0_usize;
        for seed in 0..25_u64 {
            let mut sim = Simulation::new(world, rules.clone(), particles.clone(), DT)
                .unwrap()
                .with_chance_seed(seed);
            sim.step();
            let counts = colour_counts(sim.particles(), 2);
            converted += counts[0] as usize - 1600;
            draws += 1600;
        }
        let share = converted as f64 / draws as f64;
        let p = probability as f64;
        let tolerance = 5.0 * (p * (1.0 - p) / draws as f64).sqrt();
        println!("probability {probability}: observed {share:.5}, tolerance {tolerance:.5}");
        assert!((share - p).abs() <= tolerance, "{probability}: {share}");
    }
}

#[test]
fn successive_steps_and_neighbouring_pairs_are_not_correlated_in_the_step() {
    // The target flips between colours 1 and 2 each time its converter succeeds, so it is
    // convertible at every step and "the colour changed" is the outcome of that step's draw.
    let (world, particles) = isolated_pairs(30);
    let pairs = 900;
    let steps = 400;
    let rules = forceless(3, 3.0, vec![rule(0, 1, 2, 0.5), rule(0, 2, 1, 0.5)]);
    let mut sim = Simulation::new(world, rules, particles, DT)
        .unwrap()
        .with_chance_seed(2026);
    let mut history: Vec<Vec<bool>> = Vec::new();
    for _ in 0..steps {
        let before = sim.particles().colours().to_vec();
        sim.step();
        let after = sim.particles().colours();
        history.push((0..pairs).map(|k| before[2 * k] != after[2 * k]).collect());
    }
    // Share of agreeing outcomes between a draw and (a) the same pair one step later, (b)
    // the next pair in the same step. Independent fair draws agree half the time; with
    // about 359,000 comparisons the standard deviation of the share is 0.00083.
    let (mut same_next_step, mut same_next_pair, mut total, mut ones) =
        (0_u64, 0_u64, 0_u64, 0_u64);
    for s in 0..steps - 1 {
        for k in 0..pairs - 1 {
            total += 1;
            ones += u64::from(history[s][k]);
            same_next_step += u64::from(history[s][k] == history[s + 1][k]);
            same_next_pair += u64::from(history[s][k] == history[s][k + 1]);
        }
    }
    let share = |count: u64| count as f64 / total as f64;
    println!(
        "rate {:.5}, agreement with next step {:.5}, with next pair {:.5}",
        share(ones),
        share(same_next_step),
        share(same_next_pair)
    );
    for value in [share(ones), share(same_next_step), share(same_next_pair)] {
        assert!((value - 0.5).abs() < 0.005, "{value}");
    }
}

#[test]
fn the_reference_draw_is_in_range_uniform_and_uncorrelated_over_a_large_sample() {
    // On the written-out arithmetic, which the bisection test above ties to the step bit
    // for bit on 120 argument tuples. Four million draws.
    let mut buckets = [0_u32; 16];
    let (mut max, mut min) = (0.0_f32, 1.0_f32);
    let (mut sum, mut sum_step, mut sum_source, mut sum_swap) =
        (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut count = 0_u64;
    for seed in [0_u64, 1, 2, u64::MAX] {
        for step in 0..100_u64 {
            for target in 0..100_usize {
                for source in 0..100_usize {
                    let x = reference_chance(seed, step, target, source);
                    assert!((0.0..1.0).contains(&x), "{x}");
                    max = max.max(x);
                    min = min.min(x);
                    buckets[(x * 16.0) as usize] += 1;
                    let c = x as f64 - 0.5;
                    sum += c;
                    sum_step += c * (reference_chance(seed, step + 1, target, source) as f64 - 0.5);
                    sum_source +=
                        c * (reference_chance(seed, step, target, source + 1) as f64 - 0.5);
                    sum_swap += c * (reference_chance(seed, step, source, target) as f64 - 0.5);
                    count += 1;
                }
            }
        }
    }
    let n = count as f64;
    // Variance of a uniform value is 1/12: these are correlation coefficients. With four
    // million samples the standard deviation of each is 0.0005. `sum_swap` includes the
    // 40,000 diagonal terms where the two draws are the same one, worth 0.01.
    let corr = |s: f64| s / n * 12.0;
    println!(
        "min {min}, max {max}, mean {:.6}, corr step {:.5}, source {:.5}, swap {:.5}",
        0.5 + sum / n,
        corr(sum_step),
        corr(sum_source),
        corr(sum_swap) - 0.01
    );
    assert!(max < 1.0 && min >= 0.0);
    assert!((sum / n).abs() < 0.001);
    assert!(corr(sum_step).abs() < 0.003);
    assert!(corr(sum_source).abs() < 0.003);
    assert!((corr(sum_swap) - 0.01).abs() < 0.003);
    for (index, &bucket) in buckets.iter().enumerate() {
        // 250,000 expected, standard deviation 484.
        assert!(
            (bucket as i64 - 250_000).abs() < 2_500,
            "bucket {index}: {bucket}"
        );
    }
    // The largest value the arithmetic can give is below 1.
    assert!(((1_u32 << 24) - 1) as f32 * (1.0 / 16_777_216.0) < 1.0);
}

// ----- 6. the data types -----

fn base(colours: usize) -> RuleSet {
    RuleSet::new(colours, vec![0.25; colours * colours], Params::default()).unwrap()
}

/// Every invariant a rule set with conversions promises, read back through the public API.
fn assert_invariants(rules: &RuleSet) {
    let Some(set) = rules.conversions() else {
        return;
    };
    assert!(!set.rules().is_empty());
    assert!(set.radius() >= 0.0 && set.radius() <= rules.params().r_attract);
    assert!(set.radius() == 0.0 || set.radius().is_normal());
    for (k, r) in set.rules().iter().enumerate() {
        assert!(r.by < rules.colours() && r.from < rules.colours() && r.to < rules.colours());
        assert_ne!(r.from, r.to);
        assert!((0.0..=1.0).contains(&r.probability));
        assert!(
            !set.rules()[..k]
                .iter()
                .any(|e| e.by == r.by && e.from == r.from)
        );
    }
}

#[test]
fn no_sequence_of_with_calls_yields_an_invalid_rule_set() {
    let set = |radius: f32, list: Vec<Conversion>| ConversionSet::new(radius, list).unwrap();
    let three = base(3)
        .with_conversions(Some(set(75.0, cycle3(0.5))))
        .unwrap();
    assert_invariants(&three);

    // Lowering r_attract below the contact radius, by any amount, is refused; equal is fine.
    let lower = |r_attract: f32| Params {
        r_repel: 0.0,
        r_peak: 0.0,
        r_attract,
        ..Params::default()
    };
    assert_eq!(
        three.with_params(lower(74.99999)),
        Err(SimError::InvalidContactRadius {
            value: 75.0,
            r_attract: Some(74.99999)
        })
    );
    assert_eq!(
        three.with_params(lower(0.0)),
        Err(SimError::InvalidContactRadius {
            value: 75.0,
            r_attract: Some(0.0)
        })
    );
    assert_invariants(&three.with_params(lower(75.0)).unwrap());
    // Dropping the conversions first makes the same parameters acceptable, and then the old
    // set no longer fits.
    let small = three
        .with_conversions(None)
        .unwrap()
        .with_params(lower(10.0))
        .unwrap();
    assert_eq!(small.conversions(), None);
    assert_eq!(
        small.with_conversions(Some(set(75.0, cycle3(0.5)))),
        Err(SimError::InvalidContactRadius {
            value: 75.0,
            r_attract: Some(10.0)
        })
    );
    assert_eq!(
        small
            .with_conversions(Some(set(10.000001, cycle3(0.5))))
            .map(|_| ()),
        Err(SimError::InvalidContactRadius {
            value: 10.000001,
            r_attract: Some(10.0)
        })
    );
    assert_invariants(
        &small
            .with_conversions(Some(set(10.0, cycle3(0.5))))
            .unwrap(),
    );

    // A failed with_* leaves the receiver as it was (it takes &self) and a bad part never
    // gets in through another part's method.
    let before = three.clone();
    assert!(three.with_matrix(vec![0.0; 4]).is_err());
    assert!(three.with_matrix(vec![f32::NAN; 9]).is_err());
    assert!(
        three
            .with_params(Params {
                friction: f32::NAN,
                ..Params::default()
            })
            .is_err()
    );
    assert_eq!(three, before);

    // Colours out of range, in each field, and at the 256 limit.
    for (field, r) in [
        ("by", rule(3, 0, 1, 0.5)),
        ("from", rule(0, 3, 1, 0.5)),
        ("to", rule(0, 1, 3, 0.5)),
        ("by", rule(usize::MAX, 0, 1, 0.5)),
        ("from", rule(0, usize::MAX, 1, 0.5)),
        ("to", rule(0, 1, usize::MAX, 0.5)),
    ] {
        let value = [r.by, r.from, r.to].into_iter().max().unwrap();
        assert_eq!(
            base(3).with_conversions(Some(set(1.0, vec![r]))),
            Err(SimError::ConversionColourOutOfRange {
                rule: 0,
                field,
                value,
                colours: 3
            })
        );
        // Also behind a good rule, and when replacing an existing set.
        assert!(
            three
                .with_conversions(Some(set(1.0, vec![rule(2, 0, 2, 0.5), r])))
                .is_err()
        );
    }
    assert!(
        base(256)
            .with_conversions(Some(set(1.0, vec![rule(255, 254, 255, 1.0)])))
            .is_ok()
    );
    assert!(
        base(256)
            .with_conversions(Some(set(1.0, vec![rule(256, 254, 255, 1.0)])))
            .is_err()
    );
    // A set valid for 256 colours does not fit 255.
    let wide = set(1.0, vec![rule(0, 1, 255, 1.0)]);
    assert!(base(255).with_conversions(Some(wide)).is_err());

    // Every order of the three calls ends in the same, equal value.
    let m = vec![-0.5; 9];
    let p = Params {
        friction: 1.0,
        ..Params::default()
    };
    let c = || Some(set(20.0, cycle3(0.25)));
    let orders = [
        base(3)
            .with_matrix(m.clone())
            .unwrap()
            .with_params(p)
            .unwrap()
            .with_conversions(c())
            .unwrap(),
        base(3)
            .with_conversions(c())
            .unwrap()
            .with_matrix(m.clone())
            .unwrap()
            .with_params(p)
            .unwrap(),
        base(3)
            .with_params(p)
            .unwrap()
            .with_conversions(c())
            .unwrap()
            .with_matrix(m.clone())
            .unwrap(),
        three
            .with_conversions(None)
            .unwrap()
            .with_conversions(c())
            .unwrap()
            .with_params(p)
            .unwrap()
            .with_matrix(m.clone())
            .unwrap(),
    ];
    for candidate in &orders {
        assert_eq!(candidate, &orders[0]);
        assert_eq!(&candidate.clone(), candidate);
        assert_invariants(candidate);
        assert_eq!(candidate.matrix(), m.as_slice());
        assert_eq!(candidate.params(), &p);
        assert_eq!(candidate.participating_colours(), vec![0, 1, 2]);
    }
    // And they behave the same, not only compare equal: the lookup table was rebuilt.
    let world = World::new(200.0, 200.0).unwrap();
    let particles = spawn(&world, 100, 3, 1);
    let run = |rules: &RuleSet| run_twins(world, rules, &particles, 3, 100, true, "orders").last;
    let first = run(&orders[0]);
    for candidate in &orders[1..] {
        assert_eq!(run(candidate), first);
    }
    // Removing conversions gives back exactly the rule set without them.
    assert_eq!(
        orders[0].with_conversions(None).unwrap(),
        RuleSet::new(3, m, p).unwrap()
    );
}

#[test]
fn replacing_the_conversions_replaces_the_behaviour_and_leaves_no_old_rule_behind() {
    // An old rule (0 converts 1) must not survive in the lookup table after the set is
    // replaced by one without it, in any order of calls.
    let old = ConversionSet::new(3.0, vec![rule(0, 1, 0, 1.0)]).unwrap();
    let new = ConversionSet::new(3.0, vec![rule(1, 0, 1, 1.0)]).unwrap();
    let quiet = RuleSet::new(2, vec![0.0; 4], quiet_params()).unwrap();
    let rules = quiet
        .with_conversions(Some(old))
        .unwrap()
        .with_matrix(vec![0.0; 4])
        .unwrap()
        .with_conversions(Some(new))
        .unwrap()
        .with_params(quiet_params())
        .unwrap();
    let particles = at_rest(vec![Vec2::new(50.0, 50.0), Vec2::new(51.0, 50.0)], &[0, 1]);
    let mut sim = Simulation::new(square(), rules, particles, DT).unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), &[1, 1]);
}

#[test]
fn special_floats_in_radius_and_probability() {
    let one = || vec![rule(0, 1, 0, 0.5)];
    for radius in [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        -f32::MIN_POSITIVE,
        f32::MIN_POSITIVE / 2.0,
        f32::from_bits(1),
        -f32::from_bits(1),
    ] {
        match ConversionSet::new(radius, one()) {
            Err(SimError::InvalidContactRadius {
                value,
                r_attract: None,
            }) => {
                assert_eq!(value.to_bits(), radius.to_bits());
            }
            other => panic!("radius {radius}: {other:?}"),
        }
    }
    for radius in [0.0, -0.0, f32::MIN_POSITIVE, 75.0, f32::MAX] {
        assert!(ConversionSet::new(radius, one()).is_ok(), "{radius}");
    }
    // f32::MAX passes the set and is refused by the rule set.
    assert!(
        base(2)
            .with_conversions(Some(ConversionSet::new(f32::MAX, one()).unwrap()))
            .is_err()
    );

    for probability in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -f32::from_bits(1),
        -f32::MIN_POSITIVE,
        1.000_000_1,
        -0.1,
        2.0,
    ] {
        match ConversionSet::new(1.0, vec![rule(0, 1, 0, probability)]) {
            Err(SimError::InvalidProbability { rule: 0, value }) => {
                assert_eq!(value.to_bits(), probability.to_bits());
            }
            other => panic!("probability {probability}: {other:?}"),
        }
    }
    for probability in [
        0.0,
        -0.0,
        f32::from_bits(1),
        f32::MIN_POSITIVE,
        0.999_999_94,
        1.0,
    ] {
        assert!(ConversionSet::new(1.0, vec![rule(0, 1, 0, probability)]).is_ok());
    }
}

#[test]
fn negative_zero_behaves_as_zero_and_compares_equal_to_it() {
    // -0.0 is accepted for the radius and the probability. Both behave as 0: nothing
    // converts. Equality holds with the +0.0 forms although the bits differ, so a writer
    // that prints the sign would give two texts for two equal rule sets.
    let positive = ConversionSet::new(0.0, vec![rule(0, 1, 0, 0.0)]).unwrap();
    let negative = ConversionSet::new(-0.0, vec![rule(0, 1, 0, -0.0)]).unwrap();
    assert_eq!(positive, negative);
    assert!(negative.radius().is_sign_negative());

    let coincident = || at_rest(vec![Vec2::new(50.0, 50.0); 2], &[0, 1]);
    let radius = forceless(2, -0.0, vec![rule(0, 1, 0, 1.0)]);
    let mut sim = Simulation::new(square(), radius, coincident(), DT).unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), &[0, 1]);

    let near = || at_rest(vec![Vec2::new(50.0, 50.0), Vec2::new(51.0, 50.0)], &[0, 1]);
    for probability in [-0.0_f32, 0.0] {
        let rules = forceless(2, 3.0, vec![rule(0, 1, 0, probability)]);
        for seed in 0..2_000 {
            let mut sim = Simulation::new(square(), rules.clone(), near(), DT)
                .unwrap()
                .with_chance_seed(seed);
            sim.step();
            assert_eq!(sim.particles().colours(), &[0, 1]);
        }
    }
}

#[test]
fn conversion_set_errors_come_in_the_documented_order_for_awkward_lists() {
    let new = ConversionSet::new;
    assert_eq!(
        new(f32::NAN, vec![])
            .map(|_| ())
            .map_err(|e| matches!(e, SimError::InvalidContactRadius { .. })),
        Err(true)
    );
    assert_eq!(new(1.0, vec![]), Err(SimError::NoConversions));
    // A duplicate whose second copy is also without effect or has a bad probability.
    assert_eq!(
        new(1.0, vec![rule(0, 1, 0, 0.5), rule(0, 1, 1, 0.5)]),
        Err(SimError::ConversionWithoutEffect { rule: 1 })
    );
    assert!(matches!(
        new(1.0, vec![rule(0, 1, 0, 0.5), rule(0, 1, 2, 7.0)]),
        Err(SimError::InvalidProbability { rule: 1, .. })
    ));
    assert_eq!(
        new(
            1.0,
            vec![rule(0, 1, 0, 0.5), rule(1, 0, 1, 0.5), rule(0, 1, 2, 0.1)]
        ),
        Err(SimError::DuplicateConversion { rule: 2, first: 0 })
    );
    // The same pair with huge colour numbers is still a duplicate; no overflow.
    assert_eq!(
        new(
            1.0,
            vec![
                rule(usize::MAX, usize::MAX - 1, 0, 0.5),
                rule(usize::MAX, usize::MAX - 1, 1, 0.5)
            ]
        ),
        Err(SimError::DuplicateConversion { rule: 1, first: 0 })
    );
    // Same `from` and `to` but another `by` is not a duplicate; neither is the reverse pair.
    assert!(
        new(
            1.0,
            vec![rule(0, 1, 0, 0.5), rule(2, 1, 0, 0.5), rule(1, 0, 1, 0.5)]
        )
        .is_ok()
    );
    // Many rules: all 256 * 255 pairs with by != from... the full table for 256 colours.
    let mut all = Vec::new();
    for by in 0..256 {
        for from in 0..256 {
            all.push(rule(by, from, (from + 1) % 256, 0.5));
        }
    }
    let full = base(256)
        .with_conversions(Some(new(1.0, all).unwrap()))
        .unwrap();
    assert_eq!(full.participating_colours().len(), 256);
    assert_eq!(full.conversions().unwrap().rules().len(), 65_536);
}

#[test]
fn equality_is_by_rule_order_and_participating_colours_ignore_by() {
    let a = ConversionSet::new(1.0, vec![rule(0, 1, 0, 0.5), rule(1, 2, 1, 0.5)]).unwrap();
    let b = ConversionSet::new(1.0, vec![rule(1, 2, 1, 0.5), rule(0, 1, 0, 0.5)]).unwrap();
    // The two behave the same but do not compare equal: the list order is part of the value.
    assert_ne!(a, b);
    assert_eq!(a.clone(), a);
    let rules = base(6)
        .with_conversions(Some(
            ConversionSet::new(1.0, vec![rule(5, 1, 3, 0.0)]).unwrap(),
        ))
        .unwrap();
    // Colour 5 only converts; a disabled rule (probability 0) still names its colours.
    assert_eq!(rules.participating_colours(), vec![1, 3]);
    assert_eq!(base(4).participating_colours(), vec![0, 1, 2, 3]);
}

#[test]
fn a_repeated_pair_whose_by_equals_its_from_is_a_duplicate() {
    // Found by mutation: no other test repeats a pair with `by == from`, and a duplicate
    // check that skipped such pairs passed the whole suite.
    assert_eq!(
        ConversionSet::new(1.0, vec![rule(1, 1, 2, 0.5), rule(1, 1, 0, 0.5)]),
        Err(SimError::DuplicateConversion { rule: 1, first: 0 })
    );
}
