//! Verifier checks of energy and starvation (design 07, section 12), through the public API
//! only.
//!
//! The core of this file is a second implementation of a step's colour and energy outcome,
//! written from the text of sections 3.1 and 12.1 and not from `Simulation::step`:
//! `predict` is a plain loop over every ordered pair followed by the three passes (credit,
//! drain and starve, convert). The simulation is compared with it after every step, on the
//! grid and on all-pairs, over random runs in several rule shapes.

use gameofme_sim::{
    AllPairs, Conversion, ConversionSet, EnergySet, NeighbourSearch, Params, Particles, Rng,
    RuleSet, SimError, Simulation, SpatialGrid, Vec2, World, mean_energy,
};

const DT: f32 = 1.0 / 60.0;

// ----- the design's draws, written out independently -----

fn reference_round(z: u64) -> u64 {
    let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn reference_chance(seed: u64, step: u64, target: usize, source: usize) -> f32 {
    let mut h = reference_round(seed ^ 0x636F_6E76_6572_7431);
    h = reference_round(h ^ step);
    h = reference_round(h ^ target as u64);
    h = reference_round(h ^ source as u64);
    (h >> 40) as f32 * (1.0 / 16_777_216.0)
}

/// Section 12.1's spawn stagger.
fn reference_spawn_fraction(index: usize) -> f32 {
    1.0 - (reference_round(0x656E_6572_6779_3031 ^ index as u64) >> 40) as f32
        * (1.0 / 16_777_216.0)
}

/// What the design says a step leaves behind.
#[derive(Debug, Default, Clone, PartialEq)]
struct Predicted {
    colours: Vec<u8>,
    energy: Vec<f32>,
    converted: u64,
    starved: u64,
}

/// How often each consequence of section 12.1 occurred in the predicted steps.
#[derive(Debug, Default)]
struct Seen {
    /// One converter credited for two or more targets in a step.
    several_credits: u64,
    /// A converted particle that the drain alone would have starved.
    converted_while_due: u64,
    /// A converter that the drain alone would have starved, and that lived on its credit.
    saved_by_credit: u64,
    /// A particle that starved in the step in which it converted another.
    starving_converter: u64,
    /// A gain credited to a particle that was itself converted.
    discarded_gain: u64,
    /// A starvation into the particle's own colour.
    refill: u64,
    /// A starvation of a particle whose colour's `initial` is zero.
    zero_initial_starved: u64,
    /// A credit that hit the `f32::MAX` clamp.
    clamped: u64,
    starved: u64,
    converted: u64,
}

/// Sections 3.1 and 12.1 from the start-of-step state.
fn predict(
    world: &World,
    rules: &RuleSet,
    particles: &Particles,
    chance_seed: u64,
    step: u64,
    dt: f32,
    seen: &mut Seen,
) -> Predicted {
    let old = particles.colours();
    let positions = particles.positions();
    let n = old.len();
    let mut colours = old.to_vec();
    let mut energy = particles.energy().to_vec();

    // Section 3.1: pending, in ascending target order, with the winner and its rule.
    let mut pending: Vec<(usize, Conversion, usize)> = Vec::new();
    if let Some(set) = rules.conversions() {
        for i in 0..n {
            let mut best: Option<(f32, usize, Conversion)> = None;
            for j in 0..n {
                if j == i {
                    continue;
                }
                let Some(rule) = set
                    .rules()
                    .iter()
                    .find(|r| r.by == old[j] as usize && r.from == old[i] as usize)
                else {
                    continue;
                };
                let dv = world.delta(positions[i], positions[j]);
                let d = ((dv.x as f64).powi(2) + (dv.y as f64).powi(2)).sqrt() as f32;
                if d < set.radius()
                    && reference_chance(chance_seed, step, i, j) < rule.probability
                    && best.is_none_or(|(nearest, _, _)| d < nearest)
                {
                    best = Some((d, j, *rule));
                }
            }
            if let Some((_, j, rule)) = best {
                pending.push((i, rule, j));
            }
        }
    }
    let converted = pending.len() as u64;
    seen.converted += converted;

    let Some(table) = rules.energy() else {
        for (i, rule, _) in &pending {
            colours[*i] = rule.to as u8;
        }
        return Predicted {
            colours,
            energy,
            converted,
            starved: 0,
        };
    };
    let is_target = |i: usize| pending.iter().any(|(t, _, _)| *t == i);

    // Credit.
    let before_credit = energy.clone();
    let mut credits = vec![0u32; n];
    for (_, rule, j) in &pending {
        let sum = energy[*j] + rule.gain;
        if sum > f32::MAX {
            seen.clamped += 1;
        }
        energy[*j] = sum.min(f32::MAX);
        credits[*j] += 1;
        if is_target(*j) {
            seen.discarded_gain += 1;
        }
    }
    seen.several_credits += credits.iter().filter(|c| **c >= 2).count() as u64;

    // Drain and starve.
    let mut starved = 0;
    for i in 0..n {
        let c = old[i] as usize;
        let loss = table.drain()[c];
        let due_without_credit = loss > 0.0 && before_credit[i] - loss * dt <= 0.0;
        if is_target(i) {
            seen.converted_while_due += u64::from(due_without_credit);
            continue;
        }
        if loss > 0.0 {
            energy[i] -= loss * dt;
            if energy[i] <= 0.0 {
                let next = table.starve_to()[c];
                colours[i] = next as u8;
                energy[i] = table.initial()[next];
                starved += 1;
                seen.refill += u64::from(next == c);
                seen.zero_initial_starved += u64::from(table.initial()[c] == 0.0);
                seen.starving_converter += u64::from(credits[i] > 0);
            } else if due_without_credit {
                seen.saved_by_credit += 1;
            }
        }
    }
    seen.starved += starved;

    // Convert.
    for (i, rule, _) in &pending {
        colours[*i] = rule.to as u8;
        energy[*i] = table.initial()[rule.to];
    }
    Predicted {
        colours,
        energy,
        converted,
        starved,
    }
}

// ----- helpers -----

fn rule(by: usize, from: usize, to: usize, probability: f32, gain: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain,
    }
}

fn bits(values: &[f32]) -> Vec<u32> {
    values.iter().map(|v| v.to_bits()).collect()
}

type Snapshot = (Vec<u32>, Vec<u8>, Vec<u32>, u64, u64);

/// Every field of the state as bits, and the counters.
fn snapshot<N: NeighbourSearch>(sim: &Simulation<N>) -> Snapshot {
    let p = sim.particles();
    let moving = p
        .positions()
        .iter()
        .chain(p.velocities())
        .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
        .collect();
    (
        moving,
        p.colours().to_vec(),
        bits(p.energy()),
        sim.converted(),
        sim.starved(),
    )
}

fn build<N: NeighbourSearch>(
    world: World,
    rules: &RuleSet,
    particles: &Particles,
    dt: f32,
    chance_seed: u64,
    search: N,
) -> Simulation<N> {
    Simulation::with_search(world, rules.clone(), particles.clone(), dt, search)
        .unwrap()
        .with_chance_seed(chance_seed)
}

/// A run to check: the state it starts from and how long it goes.
struct Case<'a> {
    world: World,
    rules: &'a RuleSet,
    particles: &'a Particles,
    dt: f32,
    chance_seed: u64,
    steps: usize,
}

/// Steps the grid and the all-pairs search side by side, comparing them bit for bit with
/// each other and with `predict` after every step.
fn run_checked(case: &Case, seen: &mut Seen, label: &str) {
    let Case {
        world,
        rules,
        particles,
        dt,
        chance_seed,
        steps,
    } = *case;
    let mut grid = build(world, rules, particles, dt, chance_seed, SpatialGrid::new());
    let mut oracle = build(
        world,
        rules,
        particles,
        dt,
        chance_seed,
        AllPairs::default(),
    );
    let n = particles.len();

    // Spawn energy: initial times the index hash, or empty.
    match rules.energy() {
        None => assert!(grid.particles().energy().is_empty(), "{label}"),
        Some(table) => {
            let expected: Vec<f32> = (0..n)
                .map(|i| {
                    table.initial()[grid.particles().colours()[i] as usize]
                        * reference_spawn_fraction(i)
                })
                .collect();
            assert_eq!(
                bits(grid.particles().energy()),
                bits(&expected),
                "{label}: spawn energy"
            );
        }
    }

    for step in 0..steps {
        let expected = predict(
            &world,
            rules,
            grid.particles(),
            chance_seed,
            grid.step_count(),
            dt,
            seen,
        );
        let (converted, starved) = (grid.converted(), grid.starved());
        grid.step();
        oracle.step();
        assert_eq!(
            snapshot(&grid),
            snapshot(&oracle),
            "{label}: grid and all-pairs differ after step {step}"
        );
        let p = grid.particles();
        assert_eq!(
            p.colours(),
            expected.colours.as_slice(),
            "{label}: colours after step {step}"
        );
        assert_eq!(
            bits(p.energy()),
            bits(&expected.energy),
            "{label}: energy after step {step}"
        );
        assert_eq!(
            grid.converted() - converted,
            expected.converted,
            "{label}: converted counter in step {step}"
        );
        assert_eq!(
            grid.starved() - starved,
            expected.starved,
            "{label}: starved counter in step {step}"
        );
        assert_eq!(p.len(), n, "{label}");
        assert!(
            p.energy().iter().all(|e| e.is_finite() && *e >= 0.0),
            "{label}: an energy is not finite or negative after step {step}"
        );
        assert!(
            p.positions()
                .iter()
                .chain(p.velocities())
                .all(|v| v.x.is_finite() && v.y.is_finite()),
            "{label}: non-finite state after step {step}"
        );
        if rules.energy().is_some() {
            assert_eq!(p.energy().len(), n, "{label}");
        } else {
            assert!(p.energy().is_empty(), "{label}");
        }
    }
}

fn spawn(world: &World, count: usize, colours: usize, seed: u64) -> Particles {
    Particles::spawn_uniform(world, count, colours, &mut Rng::new(seed)).unwrap()
}

fn params() -> Params {
    Params {
        r_repel: 6.0,
        r_peak: 12.0,
        r_attract: 20.0,
        ..Params::default()
    }
}

fn pick(rng: &mut Rng, values: &[f32]) -> f32 {
    values[rng.next_below(values.len() as u32) as usize]
}

/// A random rule set over `colours` colours: random weights, up to `max_rules` conversion
/// rules with mixed probabilities and gains, and an energy table with zero and positive
/// drains, zero and positive `initial`, and `starve_to` that may name the colour itself.
fn random_energy_rules(colours: usize, max_rules: usize, rng: &mut Rng) -> RuleSet {
    let base = RuleSet::random(colours, params(), rng).unwrap();
    let mut initial = Vec::new();
    let mut drain = Vec::new();
    let mut starve_to = Vec::new();
    for c in 0..colours {
        initial.push(pick(rng, &[0.0, 0.0, 0.05, 0.3, 1.0, 2.5]));
        drain.push(pick(rng, &[0.0, 0.5, 1.0, 3.0, 20.0]));
        starve_to.push(if rng.next_below(5) == 0 {
            c
        } else {
            rng.next_below(colours as u32) as usize
        });
    }
    let with_energy = base
        .with_energy(Some(EnergySet::new(initial, drain, starve_to).unwrap()))
        .unwrap();
    if colours < 2 || max_rules == 0 {
        return with_energy;
    }
    let mut list: Vec<Conversion> = Vec::new();
    for _ in 0..max_rules {
        let by = rng.next_below(colours as u32) as usize;
        let from = rng.next_below(colours as u32) as usize;
        let to = (from + 1 + rng.next_below(colours as u32 - 1) as usize) % colours;
        if list.iter().any(|r| r.by == by && r.from == from) {
            continue;
        }
        let probability = pick(rng, &[1.0, 1.0, 0.0, 0.3, 0.05]);
        let gain = pick(rng, &[0.0, 0.01, 0.4, 1.5, 7.0, f32::MAX]);
        list.push(rule(by, from, to, probability, gain));
    }
    with_energy
        .with_conversions(Some(ConversionSet::new(15.0, list).unwrap()))
        .unwrap()
}

// ----- 2. the step against the second implementation -----

/// Random rule shapes with several converters, starvation chains, zero `initial`,
/// `starve_to == self` and gains up to `f32::MAX`, in a dense world, compared with the
/// design after every step on both searches. Every consequence listed in section 12.1 must
/// have occurred at least once, so the comparison is known to have covered it.
#[test]
fn random_runs_follow_section_12_1_step_by_step_on_both_searches() {
    let mut seen = Seen::default();
    let mut rng = Rng::new(0x0E4E_126A);
    for case in 0..40u64 {
        let colours = 2 + rng.next_below(5) as usize;
        let rules = random_energy_rules(colours, 8, &mut rng);
        let side = 60.0 + rng.next_f32() * 60.0;
        let world = World::new(side, side * 0.8).unwrap();
        let count = 60 + rng.next_below(80) as usize;
        let particles = spawn(&world, count, colours, case + 100);
        let dt = pick(&mut rng, &[DT, DT, 1.0 / 30.0, 0.1]);
        run_checked(
            &Case {
                world,
                rules: &rules,
                particles: &particles,
                dt,
                chance_seed: case * 7 + 1,
                steps: 120,
            },
            &mut seen,
            &format!("case {case}"),
        );
    }
    eprintln!("{seen:?}");
    assert!(seen.converted > 1000, "{seen:?}");
    assert!(seen.starved > 1000, "{seen:?}");
    assert!(seen.several_credits > 0, "{seen:?}");
    assert!(seen.converted_while_due > 0, "{seen:?}");
    assert!(seen.saved_by_credit > 0, "{seen:?}");
    assert!(seen.starving_converter > 0, "{seen:?}");
    assert!(seen.discarded_gain > 0, "{seen:?}");
    assert!(seen.refill > 0, "{seen:?}");
    assert!(seen.zero_initial_starved > 0, "{seen:?}");
    assert!(seen.clamped > 0, "{seen:?}");
}

/// The three kinds of rule set around the energy table: energy without conversions (a pure
/// decay chain), conversions without energy (stage 1), and neither.
#[test]
fn the_shapes_without_one_of_the_two_tables_follow_the_design() {
    let mut seen = Seen::default();
    let world = World::new(90.0, 70.0).unwrap();
    let mut rng = Rng::new(77);
    for case in 0..6u64 {
        let colours = 3 + case as usize % 3;
        let particles = spawn(&world, 100, colours, case);
        let of = |rules, steps| Case {
            world,
            rules,
            particles: &particles,
            dt: DT,
            chance_seed: 3,
            steps,
        };
        let decay = random_energy_rules(colours, 0, &mut rng);
        assert!(decay.conversions().is_none());
        run_checked(&of(&decay, 150), &mut seen, "decay");

        let full = random_energy_rules(colours, 6, &mut rng);
        let zeroed: Vec<Conversion> = full
            .conversions()
            .unwrap()
            .rules()
            .iter()
            .map(|r| Conversion { gain: 0.0, ..*r })
            .collect();
        let stage1 = full
            .with_conversions(Some(ConversionSet::new(15.0, zeroed).unwrap()))
            .unwrap()
            .with_energy(None)
            .unwrap();
        run_checked(&of(&stage1, 150), &mut seen, "stage 1");
        let plain = stage1.with_conversions(None).unwrap();
        run_checked(&of(&plain, 60), &mut seen, "plain");
    }
    assert!(seen.starved > 0 && seen.converted > 0, "{seen:?}");
}

/// 256 colours: a ring of conversions with gains and a starvation chain that walks the other
/// way round, with every third `initial` zero.
#[test]
fn a_ring_over_256_colours_follows_the_design() {
    let colours = 256;
    let list: Vec<Conversion> = (0..colours)
        .map(|c| rule(c, (c + 1) % colours, c, 1.0, (c % 4) as f32 * 0.25))
        .collect();
    let initial: Vec<f32> = (0..colours)
        .map(|c| {
            if c % 3 == 0 {
                0.0
            } else {
                0.1 + (c % 5) as f32 * 0.1
            }
        })
        .collect();
    let drain: Vec<f32> = (0..colours)
        .map(|c| {
            if c % 7 == 0 {
                0.0
            } else {
                1.0 + (c % 2) as f32
            }
        })
        .collect();
    let starve_to: Vec<usize> = (0..colours).map(|c| (c + 255) % colours).collect();
    let rules = RuleSet::new(colours, vec![0.0; colours * colours], params())
        .unwrap()
        .with_energy(Some(EnergySet::new(initial, drain, starve_to).unwrap()))
        .unwrap()
        .with_conversions(Some(ConversionSet::new(20.0, list).unwrap()))
        .unwrap();
    let world = World::new(120.0, 120.0).unwrap();
    // Narrow the spawned colours to a band of 12 that crosses 255 -> 0, so that ring
    // neighbours meet.
    let spawned = spawn(&world, 300, colours, 9);
    let band: Vec<u8> = spawned
        .colours()
        .iter()
        .map(|c| 250u8.wrapping_add(c % 12))
        .collect();
    let particles = Particles::new(
        spawned.positions().to_vec(),
        spawned.velocities().to_vec(),
        band,
    )
    .unwrap();
    let mut seen = Seen::default();
    run_checked(
        &Case {
            world,
            rules: &rules,
            particles: &particles,
            dt: DT,
            chance_seed: 5,
            steps: 200,
        },
        &mut seen,
        "256",
    );
    assert!(seen.converted > 100 && seen.starved > 100, "{seen:?}");
    assert!(seen.zero_initial_starved > 0, "{seen:?}");
}

/// A chain of colours that all have `initial = 0` and a positive drain: each lasts one step,
/// so a particle walks one link per step and ends on the colour without a drain.
#[test]
fn a_chain_of_zero_initial_colours_moves_one_link_per_step() {
    let colours = 6;
    let table = EnergySet::new(
        vec![0.0; colours],
        vec![1.0, 1.0, 1.0, 1.0, 1.0, 0.0],
        vec![1, 2, 3, 4, 5, 5],
    )
    .unwrap();
    let rules = RuleSet::new(colours, vec![0.0; colours * colours], params())
        .unwrap()
        .with_energy(Some(table))
        .unwrap();
    let world = World::new(100.0, 100.0).unwrap();
    let positions: Vec<Vec2> = (0..4)
        .map(|i| Vec2::new(10.0 + 20.0 * i as f32, 50.0))
        .collect();
    let particles = Particles::new(positions, vec![Vec2::ZERO; 4], vec![0, 0, 2, 5]).unwrap();
    let mut sim = Simulation::new(world, rules, particles, DT).unwrap();
    assert_eq!(bits(sim.particles().energy()), bits(&[0.0; 4]));
    let expected: [[u8; 4]; 6] = [
        [1, 1, 3, 5],
        [2, 2, 4, 5],
        [3, 3, 5, 5],
        [4, 4, 5, 5],
        [5, 5, 5, 5],
        [5, 5, 5, 5],
    ];
    let starved_total = [3, 6, 9, 11, 13, 13];
    for (step, (want, count)) in expected.iter().zip(starved_total).enumerate() {
        sim.step();
        assert_eq!(sim.particles().colours(), want, "after step {}", step + 1);
        assert_eq!(sim.starved(), count, "after step {}", step + 1);
        assert_eq!(bits(sim.particles().energy()), bits(&[0.0; 4]));
    }
    assert_eq!(sim.converted(), 0);
}

/// A gain of `f32::MAX` credited twice in a step, and again in later steps, leaves a finite
/// energy of exactly `f32::MAX`.
#[test]
fn a_gain_of_f32_max_clamps_and_stays_finite() {
    let table = EnergySet::new(vec![1.0, 0.0, 0.0], vec![1.0, 0.0, 1.0], vec![2, 1, 1]).unwrap();
    let rules = RuleSet::new(3, vec![0.0; 9], params())
        .unwrap()
        .with_energy(Some(table))
        .unwrap()
        .with_conversions(Some(
            ConversionSet::new(10.0, vec![rule(0, 1, 2, 1.0, f32::MAX)]).unwrap(),
        ))
        .unwrap();
    let world = World::new(100.0, 100.0).unwrap();
    // One predator between two prey, both in contact and too far apart to push each other
    // out of it within the run.
    let positions = vec![
        Vec2::new(50.0, 50.0),
        Vec2::new(42.0, 50.0),
        Vec2::new(58.0, 50.0),
    ];
    let quiet = Params {
        r_repel: 0.0,
        r_peak: 12.0,
        r_attract: 20.0,
        ..Params::default()
    };
    let rules = rules.with_params(quiet).unwrap();
    let particles = Particles::new(positions, vec![Vec2::ZERO; 3], vec![0, 1, 1]).unwrap();
    let mut sim = Simulation::new(world, rules, particles, DT).unwrap();
    sim.step();
    assert_eq!(sim.particles().colours(), &[0, 2, 2]);
    assert_eq!(sim.converted(), 2);
    // MAX + MAX clamps to MAX; one step of drain 1/60 is far below MAX's spacing.
    assert_eq!(sim.particles().energy()[0].to_bits(), f32::MAX.to_bits());
    // The two converted particles are grass with initial 0 and drain 1: they starve to prey
    // on the next step and are eaten again on the one after.
    for _ in 0..50 {
        sim.step();
        assert!(sim.particles().energy().iter().all(|e| e.is_finite()));
    }
    assert_eq!(sim.particles().energy()[0].to_bits(), f32::MAX.to_bits());
    assert_eq!(sim.starved(), 50);
    assert_eq!(sim.converted(), 2 + 50);
}

/// A large timestep and a drain large enough for `drain * dt` to overflow: the particle
/// starves and its energy is the new colour's `initial`, not an infinity or a NaN.
#[test]
fn a_drain_that_overflows_in_one_step_starves_cleanly() {
    let table = EnergySet::new(vec![f32::MAX, 2.0], vec![f32::MAX, 0.0], vec![1, 1]).unwrap();
    let rules = RuleSet::new(2, vec![0.0; 4], params())
        .unwrap()
        .with_energy(Some(table))
        .unwrap();
    let world = World::new(100.0, 100.0).unwrap();
    let particles = Particles::new(vec![Vec2::new(5.0, 5.0)], vec![Vec2::ZERO], vec![0]).unwrap();
    let mut sim = Simulation::new(world, rules, particles, 1000.0).unwrap();
    assert!(sim.particles().energy()[0].is_finite());
    sim.step();
    assert_eq!(sim.particles().colours(), &[1]);
    assert_eq!(sim.particles().energy()[0].to_bits(), 2.0f32.to_bits());
    assert_eq!(sim.starved(), 1);
}

/// Zero, one and two particles step with an energy table and keep an array of their own
/// length.
#[test]
fn zero_and_one_particle_step_with_energy() {
    let mut rng = Rng::new(5);
    let rules = random_energy_rules(4, 6, &mut rng);
    let world = World::new(50.0, 50.0).unwrap();
    for count in [0usize, 1, 2] {
        let mut seen = Seen::default();
        let particles = spawn(&world, count, 4, 1);
        run_checked(
            &Case {
                world,
                rules: &rules,
                particles: &particles,
                dt: DT,
                chance_seed: 1,
                steps: 100,
            },
            &mut seen,
            "small",
        );
    }
    // set_rules on an empty simulation, both ways.
    let mut empty = Simulation::new(world, rules.clone(), spawn(&world, 0, 4, 1), DT).unwrap();
    let plain = RuleSet::new(4, vec![0.0; 16], params()).unwrap();
    empty.set_rules(plain).unwrap();
    empty.set_rules(rules).unwrap();
    empty.step();
    assert!(empty.particles().energy().is_empty());
}

// ----- determinism and the particle order -----

/// The same build twice gives the same bits, energies and counters included.
#[test]
fn two_runs_from_one_seed_are_identical_with_energy() {
    let mut rng = Rng::new(11);
    let rules = random_energy_rules(5, 8, &mut rng);
    let world = World::new(200.0, 150.0).unwrap();
    let run = |seed: u64| {
        let mut sim = Simulation::from_seed(world, rules.clone(), 300, DT, seed).unwrap();
        for _ in 0..300 {
            sim.step();
        }
        snapshot(&sim)
    };
    let a = run(4);
    assert_eq!(a, run(4));
    assert_ne!(a, run(5));
    assert!(a.3 > 0 && a.4 > 0, "nothing happened: {} {}", a.3, a.4);
}

/// Section 12.8 expects a permutation of the particle order to change only the rounding of
/// gain sums, ties and the spawn stagger. With those three taken out (gains and drains that
/// are exact in binary, random positions, spawn energy flattened to zero by a first table
/// whose `initial` is all zero) and the draws taken out (probabilities 0 and 1, no forces),
/// a permuted run is the permutation of the original run, bit for bit, at every step.
#[test]
fn a_permutation_permutes_the_result_when_stagger_draws_and_rounding_are_out() {
    let colours = 3;
    let quiet = Params {
        r_repel: 0.0,
        r_peak: 2.0,
        r_attract: 30.0,
        friction: 0.0,
        ..Params::default()
    };
    let flat = EnergySet::new(vec![0.0; 3], vec![0.0; 3], vec![0, 1, 2]).unwrap();
    let chain = EnergySet::new(vec![0.5, 0.0, 0.25], vec![1.0, 0.0, 2.0], vec![2, 1, 1]).unwrap();
    let base = RuleSet::new(colours, vec![0.0; 9], quiet).unwrap();
    let first = base.with_energy(Some(flat)).unwrap();
    let real = base
        .with_energy(Some(chain))
        .unwrap()
        .with_conversions(Some(
            ConversionSet::new(
                12.0,
                vec![rule(0, 1, 0, 1.0, 0.125), rule(2, 0, 1, 0.0, 4.0)],
            )
            .unwrap(),
        ))
        .unwrap();
    let world = World::new(150.0, 150.0).unwrap();
    let dt = 1.0 / 64.0;
    let original = spawn(&world, 250, colours, 21);
    let n = original.len();

    // A fixed shuffle.
    let mut order: Vec<usize> = (0..n).collect();
    let mut rng = Rng::new(3);
    for i in (1..n).rev() {
        order.swap(i, rng.next_below(i as u32 + 1) as usize);
    }
    let permuted = Particles::new(
        order.iter().map(|&k| original.positions()[k]).collect(),
        order.iter().map(|&k| original.velocities()[k]).collect(),
        order.iter().map(|&k| original.colours()[k]).collect(),
    )
    .unwrap();

    let start = |particles: Particles| {
        let mut sim = Simulation::new(world, first.clone(), particles, dt).unwrap();
        assert!(sim.particles().energy().iter().all(|e| *e == 0.0));
        sim.set_rules(real.clone()).unwrap();
        sim
    };
    let mut a = start(original);
    let mut b = start(permuted);
    let mut events = (0, 0);
    for step in 0..400 {
        a.step();
        b.step();
        let (pa, pb) = (a.particles(), b.particles());
        for (slot, &k) in order.iter().enumerate() {
            assert_eq!(pb.colours()[slot], pa.colours()[k], "colour, step {step}");
            assert_eq!(
                pb.energy()[slot].to_bits(),
                pa.energy()[k].to_bits(),
                "energy, step {step}"
            );
            assert_eq!(pb.positions()[slot], pa.positions()[k], "step {step}");
        }
        assert_eq!((a.converted(), a.starved()), (b.converted(), b.starved()));
        events = (a.converted(), a.starved());
    }
    assert!(events.0 > 200 && events.1 > 200, "too quiet: {events:?}");
}

/// The stagger alone: spawn energy is `initial` times a hash of the index, for every seed.
#[test]
fn the_spawn_stagger_depends_on_the_index_and_nothing_else() {
    let table = EnergySet::new(vec![3.0, 0.0, 6.0], vec![1.0, 0.0, 1.0], vec![2, 1, 1]).unwrap();
    let rules = RuleSet::new(3, vec![0.0; 9], Params::default())
        .unwrap()
        .with_energy(Some(table))
        .unwrap();
    let world = World::new(300.0, 300.0).unwrap();
    for seed in [1u64, 2, 99] {
        let sim = Simulation::from_seed(world, rules.clone(), 500, DT, seed).unwrap();
        let p = sim.particles();
        let initial = [3.0f32, 0.0, 6.0];
        let mut least = f32::MAX;
        for i in 0..p.len() {
            let fraction = reference_spawn_fraction(i);
            least = least.min(fraction);
            assert_eq!(
                p.energy()[i].to_bits(),
                (initial[p.colours()[i] as usize] * fraction).to_bits()
            );
        }
        assert!(least < 0.02, "the stagger does not spread: {least}");
    }
    // The range over many indices, the largest index included.
    for index in (0..200_000).chain([usize::MAX, usize::MAX - 1]) {
        let f = reference_spawn_fraction(index);
        assert!(f > 0.0 && f <= 1.0, "{index}: {f}");
    }
}

// ----- 3. set_rules -----

fn chain_rules() -> RuleSet {
    let table = EnergySet::new(vec![0.6, 0.0, 0.9], vec![1.0, 0.0, 1.0], vec![2, 1, 1]).unwrap();
    RuleSet::new(
        3,
        vec![0.1, -0.2, 0.3, 0.0, 0.2, -0.4, 0.5, 0.1, 0.0],
        params(),
    )
    .unwrap()
    .with_energy(Some(table))
    .unwrap()
    .with_conversions(Some(
        ConversionSet::new(15.0, vec![rule(0, 1, 0, 0.2, 0.5)]).unwrap(),
    ))
    .unwrap()
}

/// Removing the table mid-run empties the energies and leaves a stage 1 run that follows the
/// design; adding it back fills them as at spawn from the colours of that moment, and the
/// run then follows the design again. The counters, the step count and the chance seed are
/// kept throughout, and the two searches stay equal across both swaps.
#[test]
fn the_table_removed_and_added_mid_run_follows_the_design_on_both_searches() {
    let with = chain_rules();
    let zeroed = ConversionSet::new(15.0, vec![rule(0, 1, 0, 0.2, 0.0)]).unwrap();
    let without = with
        .with_conversions(Some(zeroed))
        .unwrap()
        .with_energy(None)
        .unwrap();
    let world = World::new(110.0, 90.0).unwrap();
    let particles = spawn(&world, 150, 3, 8);
    let mut grid = build(world, &with, &particles, DT, 17, SpatialGrid::new());
    let mut oracle = build(world, &with, &particles, DT, 17, AllPairs::default());
    let mut seen = Seen::default();
    let phases = [&with, &without, &with, &without, &with];
    for (phase, rules) in phases.iter().enumerate() {
        if phase > 0 {
            let before = snapshot(&grid);
            let steps = grid.step_count();
            grid.set_rules((*rules).clone()).unwrap();
            oracle.set_rules((*rules).clone()).unwrap();
            let after = snapshot(&grid);
            assert_eq!(before.0, after.0, "positions and velocities");
            assert_eq!(before.1, after.1, "colours");
            assert_eq!((before.3, before.4), (after.3, after.4), "counters");
            assert_eq!(grid.step_count(), steps);
            assert_eq!(grid.chance_seed(), 17);
            match rules.energy() {
                None => assert!(grid.particles().energy().is_empty()),
                Some(table) => {
                    let expected: Vec<f32> = (0..150)
                        .map(|i| {
                            table.initial()[grid.particles().colours()[i] as usize]
                                * reference_spawn_fraction(i)
                        })
                        .collect();
                    assert_eq!(bits(grid.particles().energy()), bits(&expected), "refill");
                }
            }
        }
        for step in 0..70 {
            let expected = predict(
                &world,
                rules,
                grid.particles(),
                17,
                grid.step_count(),
                DT,
                &mut seen,
            );
            let starved = grid.starved();
            grid.step();
            oracle.step();
            assert_eq!(
                snapshot(&grid),
                snapshot(&oracle),
                "phase {phase} step {step}"
            );
            assert_eq!(grid.particles().colours(), expected.colours.as_slice());
            assert_eq!(bits(grid.particles().energy()), bits(&expected.energy));
            assert_eq!(grid.starved() - starved, expected.starved);
            if rules.energy().is_none() {
                assert_eq!(expected.starved, 0);
            }
        }
    }
    assert_eq!(grid.step_count(), 350);
    assert_eq!(grid.converted(), seen.converted);
    assert_eq!(grid.starved(), seen.starved);
    assert!(seen.converted > 20 && seen.starved > 20, "{seen:?}");
}

/// A table swapped for another table keeps the energies as they are, whatever the new table
/// says; the new table rules from the next step.
#[test]
fn a_table_replaced_by_another_keeps_the_energies() {
    let world = World::new(110.0, 90.0).unwrap();
    let particles = spawn(&world, 100, 3, 2);
    let mut sim = build(world, &chain_rules(), &particles, DT, 1, SpatialGrid::new());
    for _ in 0..40 {
        sim.step();
    }
    let before = snapshot(&sim);
    let other = EnergySet::new(vec![9.0, 9.0, 9.0], vec![0.0, 5.0, 0.0], vec![0, 0, 0]).unwrap();
    let swapped = chain_rules().with_energy(Some(other)).unwrap();
    sim.set_rules(swapped.clone()).unwrap();
    assert_eq!(snapshot(&sim), before);
    let mut seen = Seen::default();
    let expected = predict(&world, &swapped, sim.particles(), 1, 40, DT, &mut seen);
    sim.step();
    assert_eq!(bits(sim.particles().energy()), bits(&expected.energy));
    assert_eq!(sim.particles().colours(), expected.colours.as_slice());
}

/// A refused `set_rules` (a particle colour the new rules do not have) changes nothing: not
/// the rules, the energies, the counters, the step count or the next steps.
#[test]
fn a_refused_set_rules_changes_nothing() {
    let world = World::new(110.0, 90.0).unwrap();
    let particles = spawn(&world, 120, 3, 6);
    let mut sim = build(world, &chain_rules(), &particles, DT, 9, SpatialGrid::new());
    let mut twin = build(world, &chain_rules(), &particles, DT, 9, SpatialGrid::new());
    for _ in 0..50 {
        sim.step();
        twin.step();
    }
    assert!(sim.particles().colours().contains(&2));
    let before = snapshot(&sim);

    // Two colours only, once without and once with an energy table.
    let small = RuleSet::new(2, vec![0.0; 4], params()).unwrap();
    let small_energy = small
        .with_energy(Some(
            EnergySet::new(vec![1.0, 1.0], vec![1.0, 1.0], vec![1, 0]).unwrap(),
        ))
        .unwrap();
    for refused in [small, small_energy.clone()] {
        let error = sim.set_rules(refused).unwrap_err();
        assert!(matches!(error, SimError::ColourOutOfRange), "{error:?}");
        assert_eq!(snapshot(&sim), before);
        assert_eq!(sim.rules(), &chain_rules());
        assert_eq!(sim.step_count(), 50);
    }
    for _ in 0..50 {
        sim.step();
        twin.step();
    }
    assert_eq!(snapshot(&sim), snapshot(&twin));

    // The same from a simulation without a table: a refused table must not fill the array.
    let plain = chain_rules()
        .with_conversions(None)
        .unwrap()
        .with_energy(None)
        .unwrap();
    let mut bare = build(world, &plain, &particles, DT, 9, SpatialGrid::new());
    assert!(bare.set_rules(small_energy).is_err());
    assert!(bare.particles().energy().is_empty());
    assert_eq!(bare.rules(), &plain);
}

/// Particles handed from a running simulation to a new one start with spawn energy again
/// (or none), whatever they carried.
#[test]
fn a_new_simulation_overwrites_the_energy_its_particles_carried() {
    let world = World::new(110.0, 90.0).unwrap();
    let particles = spawn(&world, 80, 3, 6);
    let mut sim = build(world, &chain_rules(), &particles, DT, 9, SpatialGrid::new());
    for _ in 0..60 {
        sim.step();
    }
    let carried = sim.particles().clone();
    assert_eq!(carried.energy().len(), 80);
    let plain = RuleSet::new(3, vec![0.0; 9], params()).unwrap();
    let bare = Simulation::new(world, plain, carried.clone(), DT).unwrap();
    assert!(bare.particles().energy().is_empty());
    let again = Simulation::new(world, chain_rules(), carried.clone(), DT).unwrap();
    let initial = [0.6f32, 0.0, 0.9];
    for i in 0..80 {
        assert_eq!(
            again.particles().energy()[i].to_bits(),
            (initial[carried.colours()[i] as usize] * reference_spawn_fraction(i)).to_bits()
        );
    }
    assert_eq!((again.converted(), again.starved()), (0, 0));
}

// ----- validation -----

/// The order rules of 12.3: gains need the table first, the table cannot leave under gains,
/// and `with_matrix` and `with_params` keep both tables.
#[test]
fn the_order_rules_of_12_3_hold() {
    let base = RuleSet::new(3, vec![0.0; 9], params()).unwrap();
    let gains = ConversionSet::new(10.0, vec![rule(0, 1, 0, 0.5, 1.5)]).unwrap();
    let table = EnergySet::new(vec![3.0, 0.0, 6.0], vec![1.0, 0.0, 1.0], vec![2, 1, 1]).unwrap();

    let error = base.with_conversions(Some(gains.clone())).unwrap_err();
    assert_eq!(
        error,
        SimError::GainWithoutEnergy {
            rule: 0,
            value: 1.5
        }
    );
    let full = base
        .with_energy(Some(table.clone()))
        .unwrap()
        .with_conversions(Some(gains))
        .unwrap();
    assert_eq!(
        full.with_energy(None).unwrap_err(),
        SimError::GainWithoutEnergy {
            rule: 0,
            value: 1.5
        }
    );

    let far = EnergySet::new(vec![1.0; 3], vec![0.0; 3], vec![0, 3, 1]).unwrap();
    assert_eq!(
        base.with_energy(Some(far)).unwrap_err(),
        SimError::StarveColourOutOfRange {
            colour: 1,
            value: 3,
            colours: 3
        }
    );
    let short = EnergySet::new(vec![1.0; 2], vec![1.0; 2], vec![0, 1]).unwrap();
    assert!(matches!(
        base.with_energy(Some(short)).unwrap_err(),
        SimError::InvalidEnergyLength {
            len: 2,
            expected: 3,
            ..
        }
    ));
    for bad in [
        f32::NAN,
        f32::INFINITY,
        -1.0,
        f32::MIN_POSITIVE / 2.0,
        -f32::MIN_POSITIVE,
    ] {
        assert!(matches!(
            EnergySet::new(vec![1.0, bad], vec![1.0, 1.0], vec![0, 0]),
            Err(SimError::InvalidEnergyValue {
                field: "initial",
                colour: 1,
                ..
            })
        ));
        assert!(matches!(
            EnergySet::new(vec![1.0, 1.0], vec![bad, 1.0], vec![0, 0]),
            Err(SimError::InvalidEnergyValue {
                field: "drain",
                colour: 0,
                ..
            })
        ));
        assert!(matches!(
            ConversionSet::new(1.0, vec![rule(0, 1, 0, 0.5, bad)]),
            Err(SimError::InvalidGain { rule: 0, .. })
        ));
    }
    let nudged = full
        .with_matrix(vec![0.5; 9])
        .unwrap()
        .with_params(Params {
            friction: 1.0,
            ..params()
        })
        .unwrap();
    assert_eq!(nudged.energy(), Some(&table));
    assert_eq!(nudged.conversions(), full.conversions());
}

/// `mean_energy` is the per-colour mean of the array, zero for an absent colour and all
/// zeros without a table.
#[test]
fn mean_energy_is_the_mean_per_colour() {
    let world = World::new(110.0, 90.0).unwrap();
    let particles = spawn(&world, 90, 3, 3);
    let mut sim = build(world, &chain_rules(), &particles, DT, 2, SpatialGrid::new());
    for _ in 0..30 {
        sim.step();
    }
    let p = sim.particles();
    let means = mean_energy(p, 5);
    assert_eq!(means.len(), 5);
    for (c, mean) in means.iter().enumerate().take(3) {
        let of: Vec<f64> = (0..p.len())
            .filter(|&i| p.colours()[i] as usize == c)
            .map(|i| f64::from(p.energy()[i]))
            .collect();
        let want = if of.is_empty() {
            0.0
        } else {
            of.iter().sum::<f64>() / of.len() as f64
        };
        assert!(
            (mean - want).abs() <= 1e-12 * want.abs().max(1.0),
            "{c}: {mean} {want}"
        );
    }
    assert_eq!(&means[3..], &[0.0, 0.0]);
    let plain = RuleSet::new(3, vec![0.0; 9], params()).unwrap();
    let bare = Simulation::new(world, plain, particles, DT).unwrap();
    assert_eq!(mean_energy(bare.particles(), 3), vec![0.0; 3]);
}

/// The boundary of "the result is `<= 0`": a colour whose `initial` is exactly one step of
/// drain refills itself to that value and so lands on exactly zero every step, which is a
/// starvation every step.
#[test]
fn an_energy_of_exactly_zero_after_the_drain_starves() {
    let dt = 1.0 / 64.0;
    let table = EnergySet::new(vec![dt, 5.0], vec![1.0, 0.0], vec![0, 1]).unwrap();
    let rules = RuleSet::new(2, vec![0.0; 4], params())
        .unwrap()
        .with_energy(Some(table))
        .unwrap();
    let world = World::new(100.0, 100.0).unwrap();
    let particles = Particles::new(
        vec![Vec2::new(10.0, 10.0), Vec2::new(60.0, 60.0)],
        vec![Vec2::ZERO; 2],
        vec![0, 0],
    )
    .unwrap();
    let mut sim = Simulation::new(world, rules, particles, dt).unwrap();
    for step in 1..=20u64 {
        sim.step();
        assert_eq!(sim.starved(), 2 * step, "after step {step}");
        assert_eq!(bits(sim.particles().energy()), bits(&[dt, dt]));
        assert_eq!(sim.particles().colours(), &[0, 0]);
    }
}
