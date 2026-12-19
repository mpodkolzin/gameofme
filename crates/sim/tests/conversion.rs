//! Conversion on contact (design 07, section 3), through the public API only.
//!
//! The hand-placed cases use a zero matrix with `r_repel = 0`, so no particle feels a force
//! unless the test says so, and every distance is the one written in the test. The comparison
//! of the two neighbour searches under conversions is in `grid_differential.rs`.

use gameofme_sim::{
    Conversion, ConversionSet, Params, Particles, Rng, RuleSet, Simulation, Vec2, World,
    colour_counts,
};

const DT: f32 = 1.0 / 60.0;

fn rule(by: usize, from: usize, to: usize, probability: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain: 0.0,
    }
}

/// No repulsion zone, a peak at 2 and a reach of 10, without friction.
fn quiet_params() -> Params {
    Params {
        r_repel: 0.0,
        r_peak: 2.0,
        r_attract: 10.0,
        friction: 0.0,
        ..Params::default()
    }
}

/// `colours` colours that exert no force on each other, with these conversions.
fn forceless(colours: usize, radius: f32, rules: Vec<Conversion>) -> RuleSet {
    RuleSet::new(colours, vec![0.0; colours * colours], quiet_params())
        .unwrap()
        .with_conversions(Some(ConversionSet::new(radius, rules).unwrap()))
        .unwrap()
}

/// A 100 x 100 world.
fn world() -> World {
    World::new(100.0, 100.0).unwrap()
}

/// Particles at rest on the line `y = 50` at these `x`, with these colours.
fn on_a_line(xs: &[f32], colours: &[u8]) -> Particles {
    let positions: Vec<Vec2> = xs.iter().map(|&x| Vec2::new(x, 50.0)).collect();
    at_rest(positions, colours)
}

fn at_rest(positions: Vec<Vec2>, colours: &[u8]) -> Particles {
    let velocities = vec![Vec2::ZERO; positions.len()];
    Particles::new(positions, velocities, colours.to_vec()).unwrap()
}

/// The colours after one step from these particles under these rules and chance seed.
fn colours_after_one_step(rules: &RuleSet, particles: Particles, chance_seed: u64) -> Vec<u8> {
    let mut sim = Simulation::new(world(), rules.clone(), particles, DT)
        .unwrap()
        .with_chance_seed(chance_seed);
    sim.step();
    sim.particles().colours().to_vec()
}

fn bits(particles: &Particles) -> Vec<u32> {
    particles
        .positions()
        .iter()
        .chain(particles.velocities())
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .collect()
}

/// The three-colour cycle on top of a random 3 x 3 matrix: 0 converts 1, 1 converts 2 and 2
/// converts 0, each into its own colour.
fn cycle_rules(matrix_seed: u64, radius: f32, probability: f32) -> RuleSet {
    let cycle = ConversionSet::new(
        radius,
        vec![
            rule(0, 1, 0, probability),
            rule(1, 2, 1, probability),
            rule(2, 0, 2, probability),
        ],
    )
    .unwrap();
    RuleSet::random(3, Params::default(), &mut Rng::new(matrix_seed))
        .unwrap()
        .with_conversions(Some(cycle))
        .unwrap()
}

/// 300 particles of a three-colour cycle in a 500 x 400 world, from a seed.
fn cycle_sim(seed: u64, probability: f32) -> Simulation {
    let world = World::new(500.0, 400.0).unwrap();
    Simulation::from_seed(world, cycle_rules(seed, 25.0, probability), 300, DT, seed).unwrap()
}

// ----- the chance seed -----

#[test]
fn from_seed_sets_the_chance_seed_and_the_other_constructors_set_zero() {
    let rules = cycle_rules(1, 25.0, 0.3);
    let world = World::new(500.0, 400.0).unwrap();
    for seed in [0, 1, 42, u64::MAX] {
        let sim = Simulation::from_seed(world, rules.clone(), 10, DT, seed).unwrap();
        assert_eq!(sim.chance_seed(), seed);
    }
    let particles = on_a_line(&[10.0, 20.0], &[0, 1]);
    let built = Simulation::new(world, rules.clone(), particles.clone(), DT).unwrap();
    assert_eq!(built.chance_seed(), 0);
    let with_search = Simulation::with_search(
        world,
        rules,
        particles,
        DT,
        gameofme_sim::AllPairs::default(),
    )
    .unwrap();
    assert_eq!(with_search.chance_seed(), 0);
    assert_eq!(with_search.with_chance_seed(9).chance_seed(), 9);
}

#[test]
fn with_chance_seed_changes_nothing_but_the_chance_seed() {
    let sim = cycle_sim(4, 0.3);
    let reseeded = sim.clone().with_chance_seed(1234);
    assert_eq!(reseeded.chance_seed(), 1234);
    assert_eq!(reseeded.particles(), sim.particles());
    assert_eq!(reseeded.rules(), sim.rules());
    assert_eq!(reseeded.world(), sim.world());
    assert_eq!(reseeded.dt().to_bits(), sim.dt().to_bits());
    assert_eq!(reseeded.step_count(), sim.step_count());
}

#[test]
fn set_rules_and_clone_keep_the_chance_seed() {
    let mut sim = cycle_sim(77, 0.3);
    assert_eq!(sim.chance_seed(), 77);
    for _ in 0..20 {
        sim.step();
    }
    assert_eq!(sim.chance_seed(), 77, "stepping must not advance it");

    // Other rules, with and without conversions, and a rejected rule set.
    sim.set_rules(cycle_rules(5, 10.0, 1.0)).unwrap();
    assert_eq!(sim.chance_seed(), 77);
    let without = sim.rules().with_conversions(None).unwrap();
    sim.set_rules(without).unwrap();
    assert_eq!(sim.chance_seed(), 77);
    let too_few = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
    assert!(sim.set_rules(too_few).is_err());
    assert_eq!(sim.chance_seed(), 77);
    assert_eq!(sim.clone().chance_seed(), 77);
}

#[test]
fn set_rules_with_the_same_rules_mid_run_changes_no_later_draw() {
    // If `set_rules` reset the chance seed, the draws after it would be those of seed 0.
    let mut plain = cycle_sim(77, 0.3);
    let mut swapped = plain.clone();
    for step in 0..200 {
        if step == 60 {
            let same = swapped.rules().clone();
            swapped.set_rules(same).unwrap();
        }
        plain.step();
        swapped.step();
    }
    assert_eq!(plain.particles().colours(), swapped.particles().colours());
    assert_eq!(bits(plain.particles()), bits(swapped.particles()));

    // And the comparison can fail: chance seed 0 from step 60 on gives other colours.
    let mut reset = cycle_sim(77, 0.3);
    for _ in 0..60 {
        reset.step();
    }
    let mut reset = reset.with_chance_seed(0);
    for _ in 60..200 {
        reset.step();
    }
    assert_ne!(reset.particles().colours(), plain.particles().colours());
}

// ----- determinism -----

#[test]
fn the_same_seed_gives_the_same_state_with_conversions() {
    for seed in [1, 2, 3] {
        let mut a = cycle_sim(seed, 0.3);
        let mut b = cycle_sim(seed, 0.3);
        let start = a.particles().colours().to_vec();
        for step in 1..=300 {
            a.step();
            b.step();
            assert_eq!(
                a.particles().colours(),
                b.particles().colours(),
                "seed {seed}, step {step}"
            );
            assert_eq!(
                bits(a.particles()),
                bits(b.particles()),
                "seed {seed}, step {step}"
            );
        }
        assert_ne!(
            a.particles().colours(),
            start.as_slice(),
            "seed {seed}: nothing converted, so the comparison shows nothing"
        );
    }
}

#[test]
fn a_different_chance_seed_gives_a_different_state() {
    for seed in [1, 2, 3] {
        // The same spawn and rules; only the draws differ.
        let mut a = cycle_sim(seed, 0.3);
        let mut b = cycle_sim(seed, 0.3).with_chance_seed(seed + 1_000);
        assert_eq!(a.particles(), b.particles());
        for _ in 0..300 {
            a.step();
            b.step();
        }
        assert_ne!(
            a.particles().colours(),
            b.particles().colours(),
            "seed {seed}: colours"
        );
        // Colours feed the forces, so the motion parts ways too.
        assert_ne!(
            bits(a.particles()),
            bits(b.particles()),
            "seed {seed}: motion"
        );
    }
}

#[test]
fn the_chance_seed_changes_nothing_without_conversions_or_at_the_probability_limits() {
    for probability in [None, Some(0.0), Some(1.0)] {
        let build = |chance_seed: u64| {
            let rules = match probability {
                Some(p) => cycle_rules(8, 25.0, p),
                None => cycle_rules(8, 25.0, 0.5).with_conversions(None).unwrap(),
            };
            let world = World::new(500.0, 400.0).unwrap();
            Simulation::from_seed(world, rules, 300, DT, 8)
                .unwrap()
                .with_chance_seed(chance_seed)
        };
        let (mut a, mut b) = (build(1), build(2));
        for _ in 0..150 {
            a.step();
            b.step();
        }
        assert_eq!(
            a.particles().colours(),
            b.particles().colours(),
            "{probability:?}"
        );
        assert_eq!(bits(a.particles()), bits(b.particles()), "{probability:?}");
    }
}

// ----- the particle count -----

#[test]
fn the_particle_count_and_the_array_lengths_stay_constant() {
    let mut sim = cycle_sim(6, 1.0);
    let mut converted_steps = 0;
    for step in 1..=300 {
        let before = sim.particles().colours().to_vec();
        sim.step();
        let particles = sim.particles();
        assert_eq!(particles.len(), 300, "step {step}");
        assert_eq!(particles.positions().len(), 300, "step {step}");
        assert_eq!(particles.velocities().len(), 300, "step {step}");
        assert_eq!(particles.colours().len(), 300, "step {step}");
        assert!(particles.colours().iter().all(|&c| c < 3), "step {step}");
        let counts = colour_counts(particles, 3);
        assert_eq!(counts.iter().sum::<u32>(), 300, "step {step}: {counts:?}");
        if particles.colours() != before.as_slice() {
            converted_steps += 1;
        }
    }
    assert!(
        converted_steps >= 10,
        "only {converted_steps} steps converted"
    );
}

// ----- probability 1 and 0 -----

#[test]
fn probability_one_always_converts_a_particle_in_contact() {
    let rules = forceless(2, 3.0, vec![rule(0, 1, 0, 1.0)]);
    // 200 chance seeds are 200 different draws, at either index order of the pair.
    for chance_seed in 0..200 {
        let after = colours_after_one_step(&rules, on_a_line(&[50.0, 52.0], &[0, 1]), chance_seed);
        assert_eq!(after, [0, 0], "chance seed {chance_seed}");
        let after = colours_after_one_step(&rules, on_a_line(&[50.0, 52.0], &[1, 0]), chance_seed);
        assert_eq!(after, [0, 0], "chance seed {chance_seed}, target first");
    }
}

#[test]
fn probability_one_converts_at_every_step_count() {
    // Each step is another draw. The pair flips between the two colours for ever: 0 converts
    // 1 into 2, and 2 is converted back by 0.
    let rules = forceless(3, 3.0, vec![rule(0, 1, 2, 1.0), rule(0, 2, 1, 1.0)]);
    let mut sim = Simulation::new(world(), rules, on_a_line(&[50.0, 52.0], &[0, 1]), DT)
        .unwrap()
        .with_chance_seed(5);
    for step in 1..=500 {
        sim.step();
        let expected = if step % 2 == 1 { 2 } else { 1 };
        assert_eq!(sim.particles().colours(), [0, expected], "step {step}");
    }
}

#[test]
fn probability_zero_never_converts() {
    let rules = forceless(2, 3.0, vec![rule(0, 1, 0, 0.0)]);
    for chance_seed in 0..20 {
        let mut sim = Simulation::new(
            world(),
            rules.clone(),
            on_a_line(&[50.0, 52.0], &[0, 1]),
            DT,
        )
        .unwrap()
        .with_chance_seed(chance_seed);
        for step in 1..=200 {
            sim.step();
            assert_eq!(
                sim.particles().colours(),
                [0, 1],
                "chance seed {chance_seed}, step {step}"
            );
        }
    }
}

#[test]
fn a_probability_between_the_limits_converts_about_that_share_of_pairs() {
    // 1,000 separate pairs, each a converter and a target 2 apart, pairs 20 apart: every
    // target has exactly one converter in contact, so one step is 1,000 independent draws.
    let world = World::new(2_000.0, 200.0).unwrap();
    let mut positions = Vec::new();
    let mut colours = Vec::new();
    for pair in 0..1_000 {
        let (column, line) = (pair % 100, pair / 100);
        let x = 10.0 + 20.0 * column as f32;
        let y = 10.0 + 20.0 * line as f32;
        positions.extend([Vec2::new(x, y), Vec2::new(x + 2.0, y)]);
        colours.extend([0u8, 1]);
    }
    for (probability, chance_seed) in [(0.3_f32, 1), (0.3, 2), (0.05, 3), (0.9, 4)] {
        let rules = forceless(2, 3.0, vec![rule(0, 1, 0, probability)]);
        let particles = at_rest(positions.clone(), &colours);
        let mut sim = Simulation::new(world, rules, particles, DT)
            .unwrap()
            .with_chance_seed(chance_seed);
        sim.step();
        let converted = 1_000 - colour_counts(sim.particles(), 2)[1];
        let expected = probability * 1_000.0;
        // Four standard deviations of a binomial count at these probabilities is at most 58.
        assert!(
            (converted as f32 - expected).abs() < 60.0,
            "probability {probability}, chance seed {chance_seed}: {converted} of 1000 converted"
        );
    }
}

// ----- contact -----

#[test]
fn a_particle_exactly_at_the_contact_radius_is_not_converted_and_one_just_inside_is() {
    // 50 and 53 are exact in f32 and so is their difference: the distance is exactly 3.
    let pair = || on_a_line(&[50.0, 53.0], &[0, 1]);
    let just_above_three = f32::from_bits(3.0_f32.to_bits() + 1);
    let just_below_three = f32::from_bits(3.0_f32.to_bits() - 1);

    let at = forceless(2, 3.0, vec![rule(0, 1, 0, 1.0)]);
    assert_eq!(
        colours_after_one_step(&at, pair(), 0),
        [0, 1],
        "d == radius"
    );

    let inside = forceless(2, just_above_three, vec![rule(0, 1, 0, 1.0)]);
    assert_eq!(
        colours_after_one_step(&inside, pair(), 0),
        [0, 0],
        "d one ulp below the radius"
    );

    let outside = forceless(2, just_below_three, vec![rule(0, 1, 0, 1.0)]);
    assert_eq!(
        colours_after_one_step(&outside, pair(), 0),
        [0, 1],
        "d one ulp above the radius"
    );

    // The same with the particle moved and the radius fixed at 3.
    let near = on_a_line(&[50.0, 52.5], &[0, 1]);
    assert_eq!(colours_after_one_step(&at, near, 0), [0, 0], "d = 2.5");
    let far = on_a_line(&[50.0, 53.5], &[0, 1]);
    assert_eq!(colours_after_one_step(&at, far, 0), [0, 1], "d = 3.5");
}

#[test]
fn a_contact_radius_of_zero_converts_nothing_not_even_coincident_particles() {
    let rules = forceless(2, 0.0, vec![rule(0, 1, 0, 1.0)]);
    let stacked = at_rest(vec![Vec2::new(50.0, 50.0); 2], &[0, 1]);
    assert_eq!(colours_after_one_step(&rules, stacked, 0), [0, 1]);
    let apart = on_a_line(&[50.0, 50.5], &[0, 1]);
    assert_eq!(colours_after_one_step(&rules, apart, 0), [0, 1]);
}

#[test]
fn a_contact_radius_equal_to_r_attract_reaches_up_to_but_not_including_it() {
    // r_attract is 10.
    let rules = forceless(2, 10.0, vec![rule(0, 1, 0, 1.0)]);
    let inside = on_a_line(&[50.0, 59.5], &[0, 1]);
    assert_eq!(colours_after_one_step(&rules, inside, 0), [0, 0]);
    let at = on_a_line(&[50.0, 60.0], &[0, 1]);
    assert_eq!(colours_after_one_step(&rules, at, 0), [0, 1]);
}

#[test]
fn coincident_particles_convert() {
    // Distance 0 is in contact, although such a pair exerts no force.
    let rules = forceless(2, 3.0, vec![rule(0, 1, 0, 1.0)]);
    for colours in [[0u8, 1], [1, 0]] {
        let particles = at_rest(vec![Vec2::new(50.0, 50.0); 2], &colours);
        let mut sim = Simulation::new(world(), rules.clone(), particles, DT).unwrap();
        sim.step();
        assert_eq!(sim.particles().colours(), [0, 0], "start {colours:?}");
        assert_eq!(sim.particles().velocities(), [Vec2::ZERO; 2]);
        assert_eq!(sim.particles().positions(), [Vec2::new(50.0, 50.0); 2]);
    }
}

#[test]
fn coincident_particles_convert_when_the_matrix_would_pull_them() {
    // With default radii and a full weight the force code returns early for d == 0; the
    // conversion test comes before that return.
    let cycle = ConversionSet::new(25.0, vec![rule(0, 1, 0, 1.0)]).unwrap();
    let rules = RuleSet::new(2, vec![1.0; 4], Params::default())
        .unwrap()
        .with_conversions(Some(cycle))
        .unwrap();
    let particles = at_rest(vec![Vec2::new(50.0, 50.0); 2], &[1, 0]);
    assert_eq!(colours_after_one_step(&rules, particles, 3), [0, 0]);
}

#[test]
fn contact_across_the_toroidal_wrap_converts() {
    let rules = forceless(2, 3.0, vec![rule(0, 1, 0, 1.0)]);
    // 2 apart through the left and right edge; 98 apart the long way.
    let across_x = on_a_line(&[1.0, 99.0], &[0, 1]);
    assert_eq!(colours_after_one_step(&rules, across_x, 0), [0, 0]);
    // Through the top and bottom edge.
    let across_y = at_rest(vec![Vec2::new(50.0, 99.0), Vec2::new(50.0, 1.0)], &[1, 0]);
    assert_eq!(colours_after_one_step(&rules, across_y, 0), [0, 0]);
    // Through the corner: 2 on each axis, 2.83 in all.
    let corner = at_rest(vec![Vec2::new(1.0, 1.0), Vec2::new(99.0, 99.0)], &[0, 1]);
    assert_eq!(colours_after_one_step(&rules, corner, 0), [0, 0]);
    // 4 apart through the edge is out of contact.
    let too_far = on_a_line(&[2.0, 98.0], &[0, 1]);
    assert_eq!(colours_after_one_step(&rules, too_far, 0), [0, 1]);
}

// ----- which converter wins -----

/// Colour 0 is the target. Colour 1 turns it into 3 and colour 2 turns it into 4, both
/// certainly.
fn two_converters() -> RuleSet {
    forceless(5, 4.0, vec![rule(1, 0, 3, 1.0), rule(2, 0, 4, 1.0)])
}

#[test]
fn the_nearest_of_two_converters_wins_whatever_its_index() {
    let rules = two_converters();
    // The target at 50. The converter of colour 2 is nearer (2 against 3).
    let near_has_higher_index = on_a_line(&[50.0, 53.0, 48.0], &[0, 1, 2]);
    assert_eq!(
        colours_after_one_step(&rules, near_has_higher_index, 0),
        [4, 1, 2]
    );
    let near_has_lower_index = on_a_line(&[50.0, 48.0, 53.0], &[0, 2, 1]);
    assert_eq!(
        colours_after_one_step(&rules, near_has_lower_index, 0),
        [4, 2, 1]
    );
    // Now the converter of colour 1 is nearer, again at both index orders.
    let near_has_lower_index = on_a_line(&[50.0, 52.0, 47.0], &[0, 1, 2]);
    assert_eq!(
        colours_after_one_step(&rules, near_has_lower_index, 0),
        [3, 1, 2]
    );
    let near_has_higher_index = on_a_line(&[50.0, 47.0, 52.0], &[0, 2, 1]);
    assert_eq!(
        colours_after_one_step(&rules, near_has_higher_index, 0),
        [3, 2, 1]
    );
    // The target need not have the lowest index.
    let target_last = on_a_line(&[53.0, 48.0, 50.0], &[1, 2, 0]);
    assert_eq!(colours_after_one_step(&rules, target_last, 0), [1, 2, 4]);
    let target_in_the_middle = on_a_line(&[53.0, 50.0, 48.0], &[1, 0, 2]);
    assert_eq!(
        colours_after_one_step(&rules, target_in_the_middle, 0),
        [1, 4, 2]
    );
}

#[test]
fn two_converters_at_exactly_the_same_distance_give_the_lower_index() {
    let rules = two_converters();
    // 48 and 52 are both exactly 2 from 50.
    let colour_1_first = on_a_line(&[50.0, 48.0, 52.0], &[0, 1, 2]);
    assert_eq!(colours_after_one_step(&rules, colour_1_first, 0), [3, 1, 2]);
    let colour_2_first = on_a_line(&[50.0, 48.0, 52.0], &[0, 2, 1]);
    assert_eq!(colours_after_one_step(&rules, colour_2_first, 0), [4, 2, 1]);
    // The side each stands on does not matter, only the index.
    let mirrored = on_a_line(&[50.0, 52.0, 48.0], &[0, 1, 2]);
    assert_eq!(colours_after_one_step(&rules, mirrored, 0), [3, 1, 2]);
    // With the target after both converters, and between them.
    let target_last = on_a_line(&[48.0, 52.0, 50.0], &[2, 1, 0]);
    assert_eq!(colours_after_one_step(&rules, target_last, 0), [2, 1, 4]);
    let target_between = on_a_line(&[48.0, 50.0, 52.0], &[1, 0, 2]);
    assert_eq!(colours_after_one_step(&rules, target_between, 0), [1, 3, 2]);
    // Both coincident with the target is a tie at distance 0.
    let stacked = at_rest(vec![Vec2::new(50.0, 50.0); 3], &[0, 2, 1]);
    assert_eq!(colours_after_one_step(&rules, stacked, 0), [4, 2, 1]);
}

#[test]
fn a_nearer_converter_that_fails_its_draw_does_not_block_a_farther_one() {
    // Colour 1 is nearer but never succeeds; colour 2 is farther and always does.
    let rules = forceless(5, 4.0, vec![rule(1, 0, 3, 0.0), rule(2, 0, 4, 1.0)]);
    for xs in [[50.0, 51.0, 53.0], [50.0, 51.0, 47.0]] {
        assert_eq!(
            colours_after_one_step(&rules, on_a_line(&xs, &[0, 1, 2]), 0),
            [4, 1, 2]
        );
        assert_eq!(
            colours_after_one_step(&rules, on_a_line(&[xs[0], xs[2], xs[1]], &[0, 2, 1]), 0),
            [4, 2, 1]
        );
    }
}

#[test]
fn a_neighbour_without_a_rule_for_the_pair_converts_nothing() {
    // Only colour 1 converts colour 0. A nearer particle of colour 2, and one of the
    // target's own colour, change nothing, and are not converted either.
    let rules = forceless(4, 4.0, vec![rule(1, 0, 3, 1.0)]);
    let particles = on_a_line(&[50.0, 51.0, 49.5, 53.0], &[0, 2, 0, 1]);
    assert_eq!(colours_after_one_step(&rules, particles, 0), [3, 2, 3, 1]);
    // The rule is for the ordered pair: colour 0 does not convert colour 1.
    let reverse = forceless(4, 4.0, vec![rule(0, 1, 3, 1.0)]);
    let particles = on_a_line(&[50.0, 51.0], &[0, 1]);
    assert_eq!(colours_after_one_step(&reverse, particles, 0), [0, 3]);
}

#[test]
fn a_colour_may_convert_its_own_kind() {
    // `by == from`: two particles of colour 0 in contact turn each other into 1, at once.
    let rules = forceless(2, 3.0, vec![rule(0, 0, 1, 1.0)]);
    assert_eq!(
        colours_after_one_step(&rules, on_a_line(&[50.0, 52.0], &[0, 0]), 0),
        [1, 1]
    );
    // One alone has nothing to be converted by: a particle is never its own converter.
    assert_eq!(
        colours_after_one_step(&rules, on_a_line(&[50.0], &[0]), 0),
        [0]
    );
}

// ----- simultaneity -----

#[test]
fn a_chain_converts_in_one_step_from_the_old_colours() {
    // A (colour 0), B (colour 1), C (colour 2) in a row, 2 apart, contact radius 3: A touches
    // B and B touches C, but A does not touch C. Colour 0 turns 1 into 0, and colour 1 turns
    // 2 into 1. B becomes A's product while C is converted by B's old colour.
    let rules = forceless(3, 3.0, vec![rule(0, 1, 0, 1.0), rule(1, 2, 1, 1.0)]);

    // If B's new colour were visible to C within the step, C would meet colour 0, for which
    // there is no rule, and stay 2. Both index orders, so neither visiting order hides it.
    let abc = on_a_line(&[50.0, 52.0, 54.0], &[0, 1, 2]);
    assert_eq!(colours_after_one_step(&rules, abc, 0), [0, 0, 1]);
    let cba = on_a_line(&[54.0, 52.0, 50.0], &[2, 1, 0]);
    assert_eq!(colours_after_one_step(&rules, cba, 0), [1, 0, 0]);
    let bca = on_a_line(&[52.0, 54.0, 50.0], &[1, 2, 0]);
    assert_eq!(colours_after_one_step(&rules, bca, 0), [0, 1, 0]);

    // The next step reads the new colours: the middle one (now 0) has nothing to convert the
    // last one (now 1) with but the rule 0 converts 1.
    let mut sim = Simulation::new(
        world(),
        rules,
        on_a_line(&[50.0, 52.0, 54.0], &[0, 1, 2]),
        DT,
    )
    .unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), [0, 0, 1]);
    sim.step();
    assert_eq!(sim.particles().colours(), [0, 0, 0]);
}

#[test]
fn two_particles_that_convert_each_other_swap_in_one_step() {
    // 0 turns 1 into 0 and 1 turns 0 into 1. From the old colours each converts the other.
    let rules = forceless(2, 3.0, vec![rule(0, 1, 0, 1.0), rule(1, 0, 1, 1.0)]);
    let mut sim = Simulation::new(world(), rules, on_a_line(&[50.0, 52.0], &[0, 1]), DT).unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), [1, 0]);
    sim.step();
    assert_eq!(sim.particles().colours(), [0, 1]);
}

// ----- conversion and motion -----

#[test]
fn within_a_step_a_conversion_changes_only_the_colour() {
    // Each step of a converting run is compared with the same step taken from the same state
    // without the conversions: positions and velocities must be the same bits.
    for (seed, probability) in [(1, 1.0), (2, 0.3), (3, 1.0)] {
        let mut sim = cycle_sim(seed, probability);
        let without = sim.rules().with_conversions(None).unwrap();
        let mut converted = 0;
        for step in 1..=150 {
            let mut plain = sim.clone();
            plain.set_rules(without.clone()).unwrap();
            let before = sim.particles().colours().to_vec();

            sim.step();
            plain.step();

            assert_eq!(
                bits(sim.particles()),
                bits(plain.particles()),
                "seed {seed}, step {step}: a conversion moved a particle"
            );
            assert_eq!(
                plain.particles().colours(),
                before.as_slice(),
                "seed {seed}, step {step}: colours changed without conversions"
            );
            converted += sim
                .particles()
                .colours()
                .iter()
                .zip(&before)
                .filter(|(now, was)| now != was)
                .count();
        }
        assert!(
            converted >= 50,
            "seed {seed}: only {converted} conversions, so the comparison shows little"
        );
    }
}

#[test]
fn a_converted_particle_keeps_its_velocity() {
    // Two particles moving together, 2 apart, with no force between them.
    let rules = forceless(2, 3.0, vec![rule(0, 1, 0, 1.0)]);
    let v = Vec2::new(12.0, -7.0);
    let particles = Particles::new(
        vec![Vec2::new(50.0, 50.0), Vec2::new(52.0, 50.0)],
        vec![v, v],
        vec![0, 1],
    )
    .unwrap();
    let mut sim = Simulation::new(world(), rules, particles, DT).unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), [0, 0]);
    assert_eq!(sim.particles().velocities(), [v, v]);
    let moved = Vec2::new(52.0 + 12.0 * DT, 50.0 - 7.0 * DT);
    assert_eq!(sim.particles().positions()[1], moved);
}

#[test]
fn forces_follow_the_new_colour_from_the_next_step_on() {
    // Colour 0 attracts its own kind with full weight; colour 1 feels nothing and is felt by
    // nothing. Colour 0 turns 1 into 0. The pair is 2 apart, which is r_peak.
    let conversions = ConversionSet::new(3.0, vec![rule(0, 1, 0, 1.0)]).unwrap();
    let rules = RuleSet::new(2, vec![1.0, 0.0, 0.0, 0.0], quiet_params())
        .unwrap()
        .with_conversions(Some(conversions))
        .unwrap();
    let mut sim = Simulation::new(world(), rules, on_a_line(&[50.0, 52.0], &[0, 1]), DT).unwrap();

    // Step 1: forces use the old colours, so nothing moves; the target is converted.
    sim.step();
    assert_eq!(sim.particles().colours(), [0, 0]);
    assert_eq!(sim.particles().velocities(), [Vec2::ZERO; 2]);
    assert_eq!(
        sim.particles().positions(),
        [Vec2::new(50.0, 50.0), Vec2::new(52.0, 50.0)]
    );

    // Step 2: both are colour 0 and pull each other with force 1 at strength 100.
    sim.step();
    let v = sim.particles().velocities();
    let expected = 100.0 * DT;
    assert!((v[0].x - expected).abs() < 1e-5, "converter: {}", v[0].x);
    assert!((v[1].x + expected).abs() < 1e-5, "converted: {}", v[1].x);
    assert_eq!((v[0].y, v[1].y), (0.0, 0.0));

    // Without the conversion the same two steps leave both at rest.
    let plain = RuleSet::new(2, vec![1.0, 0.0, 0.0, 0.0], quiet_params()).unwrap();
    let mut still = Simulation::new(world(), plain, on_a_line(&[50.0, 52.0], &[0, 1]), DT).unwrap();
    still.step();
    still.step();
    assert_eq!(still.particles().velocities(), [Vec2::ZERO; 2]);
}

// ----- the population is live -----

#[test]
fn a_three_colour_cycle_changes_the_colour_counts_over_time() {
    for seed in [1, 2, 3] {
        let mut sim = cycle_sim(seed, 0.05);
        let start = colour_counts(sim.particles(), 3);
        assert_eq!(start.iter().sum::<u32>(), 300);
        let mut series = vec![start.clone()];
        for _ in 0..30 {
            for _ in 0..10 {
                sim.step();
            }
            let counts = colour_counts(sim.particles(), 3);
            assert_eq!(counts.iter().sum::<u32>(), 300, "seed {seed}: {counts:?}");
            series.push(counts);
        }
        let mut distinct = series.clone();
        distinct.sort();
        distinct.dedup();
        assert!(
            distinct.len() >= 10,
            "seed {seed}: only {} different records of 31: {series:?}",
            distinct.len()
        );
        // Every colour's count moved, not only one pair's.
        for colour in 0..3 {
            let (min, max) = series.iter().fold((u32::MAX, 0), |(lo, hi), record| {
                (lo.min(record[colour]), hi.max(record[colour]))
            });
            assert!(
                max - min >= 10,
                "seed {seed}, colour {colour}: stayed within {min}..={max}"
            );
        }
    }
}

#[test]
fn a_colour_named_in_no_rule_keeps_its_particles() {
    // Six colours; the cycle is over 0, 1 and 2. Colours 3, 4 and 5 are bystanders: the same
    // particles hold them at the end as at the start.
    let world = World::new(500.0, 400.0).unwrap();
    let cycle = ConversionSet::new(
        25.0,
        vec![rule(0, 1, 0, 0.5), rule(1, 2, 1, 0.5), rule(2, 0, 2, 0.5)],
    )
    .unwrap();
    let rules = RuleSet::random(6, Params::default(), &mut Rng::new(9))
        .unwrap()
        .with_conversions(Some(cycle))
        .unwrap();
    let mut sim = Simulation::from_seed(world, rules, 300, DT, 9).unwrap();
    let start = sim.particles().colours().to_vec();
    for _ in 0..300 {
        sim.step();
    }
    let end = sim.particles().colours();
    let mut converted = 0;
    for (i, (&was, &now)) in start.iter().zip(end).enumerate() {
        if was >= 3 {
            assert_eq!(now, was, "particle {i}: a bystander changed colour");
        } else {
            assert!(now < 3, "particle {i} left the cycle: {was} to {now}");
            converted += usize::from(now != was);
        }
    }
    assert!(converted >= 10, "only {converted} particles changed colour");
}
