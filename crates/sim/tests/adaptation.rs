//! The adaptation loop of the step (design 08, sections 3 and 4), through the public API only.
//!
//! The control law is written a second time here, in [`Shadow`], and compared with the
//! simulation from outside. Every test whose point is an adapting run also asserts that the
//! bias moved, since with a bias of 0 most of them would pass without a controller.

use gameofme_sim::{
    Adaptation, AdaptationStatus, AllPairs, Conversion, ConversionSet, EnergySet, MetricsConfig,
    NeighbourSearch, Params, Particles, Rng, RuleSet, SimError, Simulation, Vec2, World, measure,
};

const DT: f32 = 1.0 / 60.0;
const COUNT: usize = 300;

/// The density of the default app setup, at 300 particles.
fn world() -> World {
    World::new(876.0, 493.0).unwrap()
}

fn hold() -> Adaptation {
    Adaptation {
        low: 0.4,
        high: 0.6,
        every: 20,
        integral_gain: 0.06,
        proportional_gain: 0.1,
        bias_limit: 2.0,
    }
}

/// `hold()` with gains large enough to saturate within a few readings.
fn strong() -> Adaptation {
    Adaptation {
        every: 5,
        integral_gain: 20.0,
        proportional_gain: 1.0,
        ..hold()
    }
}

fn idle(every: u32) -> Adaptation {
    Adaptation {
        every,
        integral_gain: 0.0,
        proportional_gain: 0.0,
        ..hold()
    }
}

/// Three colours with random weights and no other rules.
fn plain(seed: u64) -> RuleSet {
    RuleSet::random(3, Params::default(), &mut Rng::new(seed)).unwrap()
}

fn cycle(gain: f32) -> ConversionSet {
    let rule = |by, from| Conversion {
        by,
        from,
        to: by,
        probability: 0.3,
        gain,
    };
    ConversionSet::new(25.0, vec![rule(0, 1), rule(1, 2), rule(2, 0)]).unwrap()
}

/// `plain` with the three-colour conversion ring.
fn converting(seed: u64) -> RuleSet {
    plain(seed).with_conversions(Some(cycle(0.0))).unwrap()
}

/// `converting` with energy: every colour starves into the next.
fn fed(seed: u64) -> RuleSet {
    let energy = EnergySet::new(vec![2.0; 3], vec![1.0; 3], vec![1, 2, 0]).unwrap();
    plain(seed)
        .with_energy(Some(energy))
        .unwrap()
        .with_conversions(Some(cycle(0.5)))
        .unwrap()
}

fn with(rules: &RuleSet, adaptation: Adaptation) -> RuleSet {
    rules.with_adaptation(Some(adaptation)).unwrap()
}

fn start(rules: &RuleSet, seed: u64) -> Simulation {
    Simulation::from_seed(world(), rules.clone(), COUNT, DT, seed).unwrap()
}

/// The same start as `start`, on the slow search.
fn start_all_pairs(rules: &RuleSet, seed: u64) -> Simulation<AllPairs> {
    let particles =
        Particles::spawn_uniform(&world(), COUNT, rules.colours(), &mut Rng::new(seed)).unwrap();
    Simulation::with_search(world(), rules.clone(), particles, DT, AllPairs::default())
        .unwrap()
        .with_chance_seed(seed)
}

fn run<N: NeighbourSearch>(sim: &mut Simulation<N>, steps: u32) {
    for _ in 0..steps {
        sim.step();
    }
}

fn status<N: NeighbourSearch>(sim: &Simulation<N>) -> AdaptationStatus {
    sim.adaptation().expect("the rules have an adaptation")
}

fn weight_bits(weights: &[f32]) -> Vec<u32> {
    weights.iter().map(|w| w.to_bits()).collect()
}

/// Every bit of the particles' state.
fn bits(particles: &Particles) -> Vec<u32> {
    particles
        .positions()
        .iter()
        .chain(particles.velocities())
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .chain(particles.energy().iter().map(|e| e.to_bits()))
        .chain(particles.colours().iter().map(|&c| u32::from(c)))
        .collect()
}

/// Asserts equal particles, controller status and weights, bit for bit.
fn assert_same<A: NeighbourSearch, B: NeighbourSearch>(
    a: &Simulation<A>,
    b: &Simulation<B>,
    context: &str,
) {
    assert_eq!(bits(a.particles()), bits(b.particles()), "{context}");
    let key = |s: AdaptationStatus| (s.reading.map(f64::to_bits), s.bias.to_bits());
    assert_eq!(
        a.adaptation().map(key),
        b.adaptation().map(key),
        "{context}"
    );
    assert_eq!(
        weight_bits(a.matrix_in_force()),
        weight_bits(b.matrix_in_force()),
        "{context}"
    );
}

/// The weights the design asks for, written out: authored plus bias, clamped.
fn expected_weights(authored: &RuleSet, bias: f32) -> Vec<f32> {
    let weights = authored.matrix().iter();
    weights.map(|w| (w + bias).clamp(-1.0, 1.0)).collect()
}

/// The controller of section 3, kept outside the simulation.
#[derive(Default)]
struct Shadow {
    integral: f64,
    bias: f64,
}

impl Shadow {
    fn read(&mut self, adaptation: &Adaptation, reading: f64) {
        let limit = f64::from(adaptation.bias_limit);
        let period = f64::from(adaptation.every) * f64::from(DT);
        let error = (f64::from(adaptation.low) + f64::from(adaptation.high)) / 2.0 - reading;
        self.integral = (self.integral + f64::from(adaptation.integral_gain) * period * error)
            .clamp(-limit, limit);
        self.bias =
            (self.integral + f64::from(adaptation.proportional_gain) * error).clamp(-limit, limit);
    }
}

// ----- the loop -----

#[test]
fn a_run_starts_unbiased_and_without_a_reading() {
    let rules = with(&plain(1), hold());
    let fresh = AdaptationStatus {
        reading: None,
        bias: 0.0,
    };
    let particles = Particles::spawn_uniform(&world(), 10, 3, &mut Rng::new(1)).unwrap();
    let new = Simulation::new(world(), rules.clone(), particles, DT).unwrap();
    for sim in [start(&rules, 1), new, start(&rules, 1).with_chance_seed(9)] {
        assert_eq!(sim.adaptation(), Some(fresh));
        assert_eq!(sim.matrix_in_force(), rules.matrix());
    }
    assert_eq!(start_all_pairs(&rules, 1).adaptation(), Some(fresh));
}

#[test]
fn without_an_adaptation_there_is_no_status_and_the_authored_matrix_applies() {
    let rules = plain(1);
    let mut sim = start(&rules, 1);
    for _ in 0..50 {
        assert_eq!(sim.adaptation(), None);
        assert_eq!(sim.matrix_in_force(), rules.matrix());
        sim.step();
    }
}

/// The strongest check here: a simulation without an adaptation, given
/// `authored.adapted(bias)` by hand after each reading, goes through the same states. So the
/// readings, the law, the weights and the step they start to apply at are all as designed,
/// and conversions and energy are carried along.
#[test]
fn the_loop_equals_a_controller_outside_the_simulation() {
    for (name, base) in [
        ("plain", plain(2)),
        ("converting", converting(2)),
        ("fed", fed(2)),
    ] {
        for adaptation in [hold(), strong(), Adaptation { every: 7, ..hold() }] {
            let authored = with(&base, adaptation);
            let mut sim = start(&authored, 2);
            let mut outside = start(&base, 2);
            let mut shadow = Shadow::default();
            let config = MetricsConfig::for_params(base.params());
            let mut largest = 0.0_f32;
            for step in 1..=300 {
                sim.step();
                outside.step();
                let context = format!("{name}, every {}, step {step}", adaptation.every);
                if step % adaptation.every == 0 {
                    let reading = measure(&outside, &config).clustered_fraction;
                    shadow.read(&adaptation, reading);
                    outside
                        .set_rules(base.adapted(shadow.bias as f32).unwrap())
                        .unwrap();
                    assert_eq!(status(&sim).reading, Some(reading), "{context}");
                }
                assert_eq!(status(&sim).bias, shadow.bias as f32, "{context}");
                assert_eq!(
                    sim.matrix_in_force(),
                    outside.matrix_in_force(),
                    "{context}"
                );
                assert_eq!(
                    bits(sim.particles()),
                    bits(outside.particles()),
                    "{context}"
                );
                largest = largest.max(status(&sim).bias.abs());
            }
            assert!(largest > 0.01, "{name}: the bias never moved");
            assert_eq!(sim.converted(), outside.converted());
            assert_eq!(sim.starved(), outside.starved());
            assert_eq!(sim.converted() > 0, name != "plain");
            assert_eq!(sim.starved() > 0, name == "fed");

            // And the bias matters: without it the particles end up elsewhere.
            let mut unbiased = start(&base, 2);
            run(&mut unbiased, 300);
            assert_ne!(bits(sim.particles()), bits(unbiased.particles()), "{name}");
        }
    }
}

#[test]
fn zero_gains_give_the_same_particles_as_no_adaptation() {
    for base in [plain(3), converting(3), fed(3)] {
        for every in [1, 20] {
            let mut measuring = start(&with(&base, idle(every)), 3);
            let mut without = start(&base, 3);
            for step in 1..=200 {
                measuring.step();
                without.step();
                assert_eq!(
                    bits(measuring.particles()),
                    bits(without.particles()),
                    "every {every}, step {step}"
                );
            }
            assert_eq!(status(&measuring).bias, 0.0);
            assert!(status(&measuring).reading.is_some(), "it never measured");
        }
    }
}

/// Zero gains stop the controller; they do not undo it. The proportional part goes with its
/// gain at the next reading, and the integral stays as the bias.
#[test]
fn switching_to_zero_gains_holds_the_bias_reached_so_far() {
    let base = plain(3);
    let mut sim = start(&with(&base, strong()), 3);
    run(&mut sim, 200);
    sim.set_rules(with(&base, idle(1))).unwrap();
    sim.step();
    let held = status(&sim).bias;
    assert_ne!(held, 0.0, "the bias never moved");
    for _ in 0..50 {
        sim.step();
        assert_eq!(status(&sim).bias, held);
    }
}

/// `-0.0 + 0.0` is `+0.0`, so the weights in force can differ from the authored ones in the
/// sign of a zero. The particles must not notice.
#[test]
fn an_authored_weight_of_negative_zero_changes_no_particle_bit() {
    let no_repulsion = Params {
        r_repel: 0.0,
        ..Params::default()
    };
    for params in [Params::default(), no_repulsion] {
        for matrix in [vec![-0.0; 4], vec![-0.0, 0.7, -0.4, -0.0]] {
            let base = RuleSet::new(2, matrix, params).unwrap();
            let mut measuring = start(&with(&base, idle(1)), 4);
            let mut without = start(&base, 4);
            for step in 1..=100 {
                measuring.step();
                without.step();
                assert_eq!(
                    bits(measuring.particles()),
                    bits(without.particles()),
                    "step {step}"
                );
            }
        }
    }
}

#[test]
fn the_same_seed_gives_the_same_state_and_bias() {
    for base in [plain(5), fed(5)] {
        let rules = with(&base, hold());
        let (mut a, mut b) = (start(&rules, 5), start(&rules, 5));
        for step in 1..=300 {
            a.step();
            b.step();
            assert_same(&a, &b, &format!("step {step}"));
        }
        assert_ne!(status(&a).bias, 0.0);

        // A clone taken mid-run carries the controller with it, and is independent.
        let mut c = a.clone();
        run(&mut a, 100);
        assert_eq!(c.step_count(), 300);
        run(&mut c, 100);
        assert_same(&a, &c, "clone");
    }
}

#[test]
fn the_grid_equals_all_pairs_while_adapting() {
    for base in [plain(6), converting(6), fed(6)] {
        for adaptation in [hold(), strong()] {
            let rules = with(&base, adaptation);
            let mut grid = start(&rules, 6);
            let mut pairs = start_all_pairs(&rules, 6);
            let mut largest = 0.0_f32;
            for step in 1..=300 {
                grid.step();
                pairs.step();
                assert_same(&grid, &pairs, &format!("step {step}"));
                largest = largest.max(status(&grid).bias.abs());
            }
            assert!(largest > 0.01, "the bias never moved");
            assert_eq!(grid.converted(), pairs.converted());
            assert_eq!(grid.converted() > 0, base.conversions().is_some());
        }
    }
}

#[test]
fn readings_happen_only_at_multiples_of_every() {
    for every in [1, 7, 20] {
        // A constant push: the target is out of reach, so every reading moves the integral.
        let push = Adaptation {
            low: 0.98,
            high: 1.0,
            every,
            integral_gain: 0.01,
            proportional_gain: 0.0,
            bias_limit: 2.0,
        };
        let mut sim = start(&with(&plain(7), push), 7);
        let mut before = status(&sim);
        for step in 1..=100_u32 {
            sim.step();
            let after = status(&sim);
            if step.is_multiple_of(every) {
                assert!(after.reading.is_some(), "every {every}, step {step}");
                assert!(after.bias > before.bias, "every {every}, step {step}");
            } else {
                assert_eq!(after, before, "every {every}, step {step}");
            }
            before = after;
        }
    }
}

#[test]
fn the_reading_uses_the_link_radius_of_the_authored_parameters() {
    let wide = Params {
        r_repel: 40.0,
        r_peak: 60.0,
        r_attract: 80.0,
        ..Params::default()
    };
    let rules = with(&plain(8).with_params(wide).unwrap(), hold());
    let mut sim = start(&rules, 8);
    let mut told_apart = false;
    for _ in 0..10 {
        run(&mut sim, 20);
        let share =
            |params: &Params| measure(&sim, &MetricsConfig::for_params(params)).clustered_fraction;
        assert_eq!(status(&sim).reading, Some(share(&wide)));
        told_apart |= share(&wide) != share(&Params::default());
    }
    assert!(told_apart, "the default radius gives the same readings");
}

#[test]
fn the_rules_never_change_by_themselves() {
    let rules = with(&fed(9), strong());
    let mut sim = start(&rules, 9);
    let mut differed = false;
    for step in 1..=200 {
        sim.step();
        assert_eq!(sim.rules(), &rules, "step {step}");
        assert_eq!(
            weight_bits(sim.rules().matrix()),
            weight_bits(rules.matrix()),
            "step {step}"
        );
        differed |= sim.matrix_in_force() != rules.matrix();
    }
    assert!(differed, "the bias never reached the weights");
}

/// The bias saturates every weight at +1, then is driven back down through 0. If it were
/// added to the weights in force, the authored differences would be lost at the first clamp.
#[test]
fn the_bias_is_added_to_the_authored_weights_and_survives_saturation() {
    let up = Adaptation {
        low: 0.98,
        high: 1.0,
        ..strong()
    };
    let down = Adaptation {
        low: 0.0,
        high: 0.01,
        integral_gain: 2.0,
        ..up
    };
    let base = plain(10);
    let mut sim = start(&with(&base, up), 10);
    let check = |sim: &mut Simulation, steps: u32, done: fn(f32) -> bool| {
        for _ in 0..steps {
            sim.step();
            let bias = status(sim).bias;
            assert_eq!(sim.matrix_in_force(), expected_weights(&base, bias));
            if done(bias) {
                return;
            }
        }
        panic!("the bias stopped at {:?}", status(sim));
    };
    check(&mut sim, 500, |bias| bias == 2.0);
    assert_eq!(sim.matrix_in_force(), [1.0; 9]);

    sim.set_rules(with(&base, down)).unwrap();
    assert_eq!(status(&sim).bias, 2.0);
    check(&mut sim, 3_000, |bias| bias < 0.0);
    let distinct = |weights: &[f32]| {
        let mut bits = weight_bits(weights);
        bits.sort_unstable();
        bits.dedup();
        bits.len()
    };
    assert!(distinct(sim.matrix_in_force()) > 1, "still saturated");

    // At a bias of exactly 0 the authored matrix is back.
    let released = Adaptation {
        bias_limit: 0.0,
        ..down
    };
    sim.set_rules(with(&base, released)).unwrap();
    assert_eq!(status(&sim).bias, 0.0);
    assert_eq!(sim.matrix_in_force(), base.matrix());
}

#[test]
fn a_simulation_without_particles_reads_zero() {
    let rules = with(&plain(1), hold());
    let mut sim = Simulation::from_seed(world(), rules, 0, DT, 1).unwrap();
    run(&mut sim, 20);
    assert_eq!(status(&sim).reading, Some(0.0));
    assert!(status(&sim).bias > 0.0);
}

// ----- set_rules -----

/// 110 steps with a tenfold integral gain: between two readings, with a bias well away from 0.
fn mid_run(base: &RuleSet) -> (Simulation, Shadow, Adaptation) {
    let adaptation = Adaptation {
        integral_gain: 0.6,
        ..hold()
    };
    let mut sim = start(&with(base, adaptation), 11);
    let mut shadow = Shadow::default();
    for step in 1..=110 {
        sim.step();
        if step % 20 == 0 {
            shadow.read(&adaptation, status(&sim).reading.unwrap());
        }
    }
    assert_eq!(status(&sim).bias, shadow.bias as f32);
    assert!(shadow.bias.abs() > 0.2, "bias {}", shadow.bias);
    assert_ne!(shadow.bias, shadow.integral);
    (sim, shadow, adaptation)
}

#[test]
fn set_rules_from_adapting_to_adapting_keeps_the_controller() {
    let (mut sim, mut shadow, adaptation) = mid_run(&plain(11));
    let before = status(&sim);
    // Other weights, other parameters and a conversion set, all at once.
    let other = converting(12)
        .with_params(Params {
            r_repel: 30.0,
            ..Params::default()
        })
        .unwrap();
    let other = with(&other, adaptation);
    sim.set_rules(other.clone()).unwrap();
    assert_eq!(sim.rules(), &other);
    assert_eq!(status(&sim), before);
    // The weights change at once, not at the next reading.
    assert_eq!(sim.matrix_in_force(), expected_weights(&other, before.bias));

    // The integral was kept too: the next bias, at step 120, follows from it. The new
    // conversions are in force meanwhile.
    run(&mut sim, 9);
    assert_eq!(status(&sim), before);
    sim.step();
    shadow.read(&adaptation, status(&sim).reading.unwrap());
    assert_eq!(status(&sim).bias, shadow.bias as f32);
    assert!(sim.converted() > 0);
}

#[test]
fn set_rules_clamps_integral_and_bias_to_the_new_limit() {
    let base = plain(11);
    let (mut sim, mut shadow, adaptation) = mid_run(&base);
    let before = status(&sim);
    let tight = Adaptation {
        bias_limit: 0.05,
        proportional_gain: 0.0,
        ..adaptation
    };
    sim.set_rules(with(&base, tight)).unwrap();
    let clamped = 0.05_f32.copysign(before.bias);
    assert_eq!(status(&sim).bias, clamped);
    assert_eq!(status(&sim).reading, before.reading);
    assert_eq!(sim.matrix_in_force(), expected_weights(&base, clamped));

    // A wide limit again, before any reading: only a clamped integral explains the next bias.
    let wide = Adaptation {
        bias_limit: 2.0,
        ..tight
    };
    sim.set_rules(with(&base, wide)).unwrap();
    assert_eq!(status(&sim).bias, clamped);
    let limit = f64::from(0.05_f32);
    shadow.integral = shadow.integral.clamp(-limit, limit);
    run(&mut sim, 10);
    shadow.read(&wide, status(&sim).reading.unwrap());
    assert_eq!(status(&sim).bias, shadow.bias as f32);
}

#[test]
fn set_rules_to_rules_without_adaptation_drops_the_controller() {
    let base = plain(11);
    let (mut sim, _, adaptation) = mid_run(&base);
    sim.set_rules(base.clone()).unwrap();
    assert_eq!(sim.adaptation(), None);
    assert_eq!(sim.matrix_in_force(), base.matrix());
    run(&mut sim, 30);
    assert_eq!(sim.adaptation(), None);

    // Nothing is remembered when an adaptation comes back.
    sim.set_rules(with(&base, adaptation)).unwrap();
    assert_eq!(
        sim.adaptation(),
        Some(AdaptationStatus {
            reading: None,
            bias: 0.0
        })
    );
    assert_eq!(sim.matrix_in_force(), base.matrix());

    // From not adapting to not adapting there is still nothing.
    let mut plain_run = start(&base, 1);
    plain_run.set_rules(plain(12)).unwrap();
    assert_eq!(plain_run.adaptation(), None);
    assert_eq!(plain_run.matrix_in_force(), plain(12).matrix());
}

#[test]
fn set_rules_to_adapting_mid_run_starts_from_zero_and_reads_at_the_next_multiple() {
    let base = plain(13);
    let mut sim = start(&base, 13);
    run(&mut sim, 30);
    sim.set_rules(with(&base, hold())).unwrap();
    assert_eq!(status(&sim).bias, 0.0);
    assert_eq!(status(&sim).reading, None);
    run(&mut sim, 9);
    assert_eq!(status(&sim).reading, None);
    sim.step();
    assert_eq!(sim.step_count(), 40);
    let mut shadow = Shadow::default();
    shadow.read(&hold(), status(&sim).reading.unwrap());
    assert_eq!(status(&sim).bias, shadow.bias as f32);
    assert_ne!(shadow.bias, 0.0);
}

#[test]
fn set_rules_works_with_another_colour_count() {
    let (mut sim, _, adaptation) = mid_run(&plain(11));
    let bias = status(&sim).bias;
    let five = RuleSet::random(5, Params::default(), &mut Rng::new(1)).unwrap();
    sim.set_rules(with(&five, adaptation)).unwrap();
    assert_eq!(sim.matrix_in_force(), expected_weights(&five, bias));
    run(&mut sim, 10);
    let bias = status(&sim).bias;
    assert_eq!(sim.matrix_in_force(), expected_weights(&five, bias));
}

#[test]
fn a_refused_rule_set_leaves_the_controller_alone() {
    let (mut sim, _, adaptation) = mid_run(&fed(11));
    let untouched = sim.clone();
    let one = RuleSet::new(1, vec![0.0], Params::default()).unwrap();
    for refused in [one.clone(), with(&one, adaptation)] {
        assert_eq!(sim.set_rules(refused), Err(SimError::ColourOutOfRange));
        assert_eq!(sim.rules(), untouched.rules());
        assert_same(&sim, &untouched, "refused");
    }
    let mut untouched = untouched;
    run(&mut sim, 50);
    run(&mut untouched, 50);
    assert_same(&sim, &untouched, "after 50 more steps");
}

#[test]
fn setting_the_same_rules_mid_run_changes_nothing() {
    let (mut swapped, _, _) = mid_run(&fed(11));
    let mut kept = swapped.clone();
    let same = swapped.rules().clone();
    swapped.set_rules(same).unwrap();
    run(&mut swapped, 100);
    run(&mut kept, 100);
    assert_same(&swapped, &kept, "same rules");
}

/// A hand-placed pair: the bias is felt from the step after the reading, and not before.
#[test]
fn a_new_bias_applies_from_the_next_step() {
    let params = Params {
        friction: 0.0,
        ..Params::default()
    };
    let rules = RuleSet::new(1, vec![0.0], params).unwrap();
    // Two particles never cluster, so the reading is 0 and the bias 0.5 * 0.5.
    let push = Adaptation {
        low: 0.25,
        high: 0.75,
        every: 3,
        integral_gain: 0.0,
        proportional_gain: 0.5,
        bias_limit: 2.0,
    };
    let positions = vec![Vec2::new(100.0, 50.0), Vec2::new(150.0, 50.0)];
    let particles = Particles::new(positions, vec![Vec2::ZERO; 2], vec![0; 2]).unwrap();
    let mut sim = Simulation::new(world(), with(&rules, push), particles, DT).unwrap();
    run(&mut sim, 3);
    assert_eq!(status(&sim).bias, 0.25);
    assert_eq!(sim.matrix_in_force(), [0.25]);
    assert_eq!(sim.particles().velocities(), [Vec2::ZERO; 2]);
    sim.step();
    // At `r_peak` the force is the weight itself.
    let speed = 0.25 * params.force_strength * DT;
    assert_eq!(
        sim.particles().velocities(),
        [Vec2::new(speed, 0.0), Vec2::new(-speed, 0.0)]
    );
}
